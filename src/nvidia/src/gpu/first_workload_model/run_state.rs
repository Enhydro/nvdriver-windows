use super::constants::{RING_VA_BASE, STAGE_VA, UPLOAD_ALLOC_ID, UPLOAD_BYTES, UPLOAD_VA};
use super::types::{RollbackReport, WorkloadError, WorkloadStage};
use crate::gpu::channel_alloc_model::{
    AdapterFacts, ChannelBringupPlan, ChannelRequest, EngineCapMask, GpuArchFamily, TargetEngine,
    TeardownPlan, NV_VASPACE_BIG_PAGE_SIZE_64K,
};
use crate::gpu::dma_sg_iommu_model::{unmap_sg_spans, CoalescedSpan, MAX_COALESCED_SPANS};
use crate::gpu::gmmu_ga10x::{EntryWrite, MapAttr, PageSize, PageTableBuilder, PteAperture};
use crate::gpu::gmmu_v1_model::Gm107PageTableBuilder;
use crate::gpu::gmmu_v3_model::V3PageTableBuilder;
use crate::gpu::hw_queue_model::HwQueueScheduler;
use crate::gpu::irq_demux_model::IrqRing;
use crate::gpu::pre_gsp_exec_model::PreGspProfile;
use crate::gpu::sim_gpu_model::{FakeGspRm, SimGpuDevice};
use crate::gpu::submit_model::{ContextRingModel, FenceWidth, SchedulerModel};
use crate::gpu::vidmm_model::VidMmModel;
use crate::gpu::vram_vaspace_model::{PhysicalMemory, PhysicalSegmentKind};

// ---------------------------------------------------------------------------
// Fixture builders (shared by the happy path, fault injection, and TDR)
// ---------------------------------------------------------------------------

pub(super) fn make_facts() -> AdapterFacts {
    AdapterFacts {
        arch: GpuArchFamily::AmpereGa10x,
        engines: EngineCapMask::ga10x_typical(),
        vram_bytes: 64 * 1024,
        small_page_size: 4096,
        big_page_size: NV_VASPACE_BIG_PAGE_SIZE_64K,
        va_size: 1u64 << 40,
        device_id: 0,
        subdevice_id: 0,
    }
}

pub(super) fn make_channel_req() -> ChannelRequest {
    ChannelRequest {
        target_engine: TargetEngine::Copy(0),
        handle_seed: 0xD100_0001,
        existing_client: None,
        process_id: 77,
        va_alloc_base: RING_VA_BASE,
        gpfifo_entries: 16,
        pushbuffer_bytes: 4096,
        fence_width: FenceWidth::Bits64,
        prefer_sysmem_ring: true,
        node_ordinal: 0,
        engine_ordinal: 0,
        host_subchannel: 0,
    }
}

pub(super) fn sysmem_coherent_k4() -> MapAttr {
    let mut attr = MapAttr::default_vram(PageSize::K4);
    attr.aperture = PteAperture::SystemCoherent;
    attr
}

pub(super) fn check_fault(
    fault_at: Option<WorkloadStage>,
    stage: WorkloadStage,
) -> Result<(), WorkloadError> {
    if fault_at == Some(stage) {
        return Err(WorkloadError::FaultInjected(stage));
    }
    Ok(())
}

/// Internal per-run state: every model instance plus the handles needed to
/// tear each stage back down in reverse order.
/// Lifetime-free owned portion of [`Run`]: everything that does not
/// borrow the caller's arena buffers. Lives in
/// `WorkloadBuffers::run_owned` scratch so no stack frame carries it
/// by value (the aggregate is tens of KiB). None of these field types
/// implement `Drop`, so scratch reuse by overwrite is sound.
pub(super) struct RunOwned {
    pub(super) phys: PhysicalMemory,
    pub(super) phys_handle: Option<crate::gpu::vram_vaspace_model::AllocationHandle>,
    pub(super) vidmm: VidMmModel,
    pub(super) vidmm_alloc: bool,
    pub(super) upload_offset: u64,
    pub(super) gsp: FakeGspRm,
    pub(super) bringup: ChannelBringupPlan,
    pub(super) channel_live: bool,
    pub(super) ring: ContextRingModel,
    pub(super) sched: SchedulerModel,
    pub(super) mapped: [(u64, u64, PageSize); 3],
    pub(super) mapped_len: usize,
    pub(super) sim_upload_mapped: bool,
    pub(super) irq: IrqRing,
    pub(super) hw: HwQueueScheduler,
    pub(super) hw_live: bool,
    pub(super) hw_queue: u32,
    pub(super) hw_context: u32,
    pub(super) chid: u16,
    pub(super) use_gsp: bool,
    pub(super) pre_gsp_profile: Option<PreGspProfile>,
    pub(super) v1_mapped: bool,
    pub(super) v3_mapped: bool,
    pub(super) staging_spans: [CoalescedSpan; MAX_COALESCED_SPANS],
    pub(super) staging_span_count: usize,
    pub(super) staging_mapped: bool,
}

/// One workload execution: the arena-borrowing builders/sim plus a mutable
/// borrow of the caller-owned [`RunOwned`] scratch. Field access to owned
/// state goes through `DerefMut`, keeping the stage code unchanged.
pub(super) struct Run<'x> {
    pub(super) sim: SimGpuDevice<'x>,
    pub(super) v1: Gm107PageTableBuilder<'x>,
    pub(super) v3: V3PageTableBuilder<'x>,
    pub(super) staging: PageTableBuilder<'x>,
    pub(super) owned: &'x mut RunOwned,
}

impl core::ops::Deref for Run<'_> {
    type Target = RunOwned;
    fn deref(&self) -> &RunOwned {
        self.owned
    }
}

impl core::ops::DerefMut for Run<'_> {
    fn deref_mut(&mut self) -> &mut RunOwned {
        self.owned
    }
}

impl<'x> Run<'x> {
    /// Reverse-teardown for stages `[0, done)` in reverse order, recording
    /// what was undone. Persistent state (RM handles, queues, allocations,
    /// GMMU maps) is really released; sim-local transient state is dropped
    /// with the context.
    pub(super) fn rollback(&mut self, done: usize, rep: &mut RollbackReport) {
        for i in (0..done).rev() {
            let stage = WorkloadStage::ORDER
                .get(i)
                .copied()
                .unwrap_or(WorkloadStage::SegmentPlan);
            match stage {
                WorkloadStage::DmaUpload => {
                    if self.staging_mapped {
                        let mut w = [EntryWrite {
                            offset: 0,
                            value: 0,
                        }; 64];
                        let spans = self
                            .owned
                            .staging_spans
                            .get(..self.owned.staging_span_count)
                            .unwrap_or(&[]);
                        let _ = unmap_sg_spans(&mut self.staging, STAGE_VA, spans, &mut w);
                        self.staging_mapped = false;
                    }
                }
                WorkloadStage::HwQueueSignal => {
                    if self.hw_live {
                        let (q, c) = (self.hw_queue, self.hw_context);
                        let _ = self.hw.destroy_queue(q);
                        let _ = self.hw.destroy_context(c);
                        self.hw_live = false;
                    }
                }
                WorkloadStage::IrqDispatch => while self.irq.dequeue_dpc().is_some() {},
                WorkloadStage::GpfifoSubmit | WorkloadStage::GpuStep | WorkloadStage::PushBuild => {
                }
                WorkloadStage::GmmuMap => {
                    let mut w = [EntryWrite {
                        offset: 0,
                        value: 0,
                    }; 64];
                    for k in (0..self.mapped_len).rev() {
                        if let Some((va, size, ps)) = self.mapped.get(k).copied() {
                            let _ = self.sim.unmap_va(va, size, ps, &mut w);
                        }
                    }
                    self.mapped_len = 0;
                    if self.sim_upload_mapped {
                        let mut uw = [EntryWrite {
                            offset: 0,
                            value: 0,
                        }; 64];
                        let _ = self
                            .sim
                            .unmap_va(UPLOAD_VA, UPLOAD_BYTES, PageSize::K4, &mut uw);
                        self.sim_upload_mapped = false;
                    }
                    if self.v1_mapped {
                        let mut vw = [EntryWrite {
                            offset: 0,
                            value: 0,
                        }; 64];
                        let _ = self.v1.unmap_range(
                            UPLOAD_VA,
                            UPLOAD_BYTES,
                            crate::gpu::gmmu_v1_model::V1PageSize::K4,
                            &mut vw,
                        );
                        self.v1_mapped = false;
                    }
                    if self.v3_mapped {
                        let mut vw = [EntryWrite {
                            offset: 0,
                            value: 0,
                        }; 64];
                        let _ = self.v3.unmap_range(
                            UPLOAD_VA,
                            UPLOAD_BYTES,
                            crate::gpu::gmmu_v3_model::V3PageSize::K4,
                            &mut vw,
                        );
                        self.v3_mapped = false;
                    }
                }
                WorkloadStage::ChannelBringup => {
                    if self.channel_live {
                        if self.use_gsp {
                            let mut td = TeardownPlan::empty();
                            if self.bringup.build_teardown(&mut td).is_ok() {
                                let _ = self.gsp.execute_teardown(&td);
                            }
                        }
                        // Pre-GSP plans are pure descriptors: no RM handles to
                        // release, only the sim channel registration.
                        let _ = self.sim.unregister_channel(self.ring_cfg_chid());
                        self.channel_live = false;
                    }
                }
                WorkloadStage::VidmmAlloc => {
                    if self.vidmm_alloc {
                        let _ = self.vidmm.free(UPLOAD_ALLOC_ID);
                        self.vidmm_alloc = false;
                    }
                }
                WorkloadStage::SegmentPlan => {
                    if let Some(h) = self.phys_handle {
                        if let Some(seg) = self.phys.segment_mut(PhysicalSegmentKind::VramVisible) {
                            let _ = seg.free(h);
                        }
                        self.phys_handle = None;
                    }
                }
            }
            if let Some(slot) = rep.undone.get_mut(rep.undone_len) {
                *slot = stage;
                rep.undone_len += 1;
            }
        }
        rep.gsp_handles_left = self.gsp.active_handle_count();
        rep.hw_queues_left = self.hw.queue_count();
        rep.vidmm_alloc_live = self.vidmm.allocation(UPLOAD_ALLOC_ID).is_some();
    }

    pub(super) fn ring_cfg_chid(&self) -> u16 {
        self.chid
    }
}
