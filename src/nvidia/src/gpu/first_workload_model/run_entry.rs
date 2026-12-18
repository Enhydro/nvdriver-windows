use super::constants::{
    PT_ARENA_BASE_PA, STAGING_PT_PA, SYSMEM_BASE_PA, UPLOAD_BYTES, UPLOAD_SYS_OFF, V1_PT_PA,
    V3_PT_PA, VRAM_BASE_PA,
};
use super::run_pipeline::run_workload_inner;
use super::run_state::{Run, RunOwned};
use super::types::{
    arch_capability, FirmwarePath, RollbackReport, WorkloadBuffers, WorkloadError, WorkloadOutcome,
    WorkloadReport, WorkloadStage,
};
use crate::gpu::channel_alloc_model::ChannelBringupPlan;
use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::dma_sg_iommu_model::{CoalescedSpan, MAX_COALESCED_SPANS};
use crate::gpu::engine_push_model::{
    emit_graphics_sync_arch, GraphicsSyncDesc, MethodStreamWriter,
};
use crate::gpu::gmmu_ga10x::{PageSize, PageTableBuilder, PdeAperture, PAGE_SIZE_4K};
use crate::gpu::gmmu_v1_model::Gm107PageTableBuilder;
use crate::gpu::gmmu_v3_model::V3PageTableBuilder;
use crate::gpu::hw_queue_model::HwQueueScheduler;
use crate::gpu::irq_demux_model::IrqRing;
use crate::gpu::pre_gsp_exec_model::PreGspProfile;
use crate::gpu::sim_gpu_model::{FakeGspRm, SimGpuDevice};
use crate::gpu::submit_model::{ContextRingModel, SchedulerModel};
use crate::gpu::vidmm_model::VidMmModel;
use crate::gpu::vram_vaspace_model::PhysicalMemory;

/// Execute the deterministic `first_workload` pipeline on the GSP-RM path
/// (Ampere; byte-copy verified).
///
/// `fault_at = Some(stage)` injects a failure at the start of `stage` (before
/// it executes) and rolls back every completed stage in reverse order,
/// returning [`WorkloadOutcome::FaultRolledBack`].
pub fn run_workload(
    buf: &mut WorkloadBuffers,
    fault_at: Option<WorkloadStage>,
) -> Result<WorkloadOutcome, WorkloadError> {
    run_with_path(buf, FirmwarePath::GspRm, fault_at)
}

/// Execute the `first_workload` pipeline on the GSP-RM path for a
/// non-Ampere GSP architecture (Ada, Hopper, Blackwell): same 10-stage
/// ordering as [`run_workload`], with per-arch page tables (v2 sim
/// transport for Ada, v3 builder for Hopper/Blackwell), VA window, and
/// engine classes.
pub fn first_workload_gsp_arch(
    buf: &mut WorkloadBuffers,
    arch: ArchFamily,
    fault_at: Option<WorkloadStage>,
) -> Result<WorkloadOutcome, WorkloadError> {
    let cap = arch_capability(arch);
    if !cap.gsp_viable {
        return Err(WorkloadError::UnsupportedPath(
            WorkloadStage::ChannelBringup,
        ));
    }
    run_with_path(buf, FirmwarePath::GspArch { arch }, fault_at)
}

/// Execute the `first_workload` pipeline on the Pre-GSP direct-channel path
/// for `arch` (Maxwell/Pascal/Volta/Turing; Pascal is the GTX 1070 priority
/// target): same 10-stage ordering, fault-injection rollback, and TDR path as
/// [`run_workload`], but the channel comes from a `pre_gsp_exec_model` plan
/// (no GSP-RM), the pushbuffer is an engine-neutral NOP/WFI/fence stream (no
/// arch-specific Copy Engine transfer), and MMU-v1 arches fail closed at map
/// time ([`WorkloadError::UnsupportedPath`]).
pub fn first_workload_pre_gsp(
    buf: &mut WorkloadBuffers,
    arch: ArchFamily,
    fault_at: Option<WorkloadStage>,
) -> Result<WorkloadOutcome, WorkloadError> {
    if PreGspProfile::from_arch_family(arch).is_err() {
        return Err(WorkloadError::UnsupportedPath(
            WorkloadStage::ChannelBringup,
        ));
    }
    run_with_path(buf, FirmwarePath::PreGsp { arch }, fault_at)
}

fn run_with_path(
    buf: &mut WorkloadBuffers,
    path: FirmwarePath,
    fault_at: Option<WorkloadStage>,
) -> Result<WorkloadOutcome, WorkloadError> {
    let mut report = WorkloadReport::empty();
    let mut done = 0usize;

    // Seed the simulated Sysmem source payload (fixture setup, not a stage).
    for (i, b) in buf.sysmem.iter_mut().enumerate() {
        *b = 0;
        let _ = i;
    }
    for i in 0..UPLOAD_BYTES as usize {
        if let Some(slot) = buf.sysmem.get_mut(UPLOAD_SYS_OFF as usize + i) {
            *slot = ((i * 7) & 0xff) as u8;
        }
    }

    // Arena-borrowing components first (disjoint field borrows), then
    // the owned state is written into caller-owned scratch so this
    // frame never carries the full Run by value.
    let sim = SimGpuDevice::new(
        &mut buf.vram,
        VRAM_BASE_PA,
        &mut buf.sysmem,
        SYSMEM_BASE_PA,
        &mut buf.pt_arena,
        PT_ARENA_BASE_PA,
        PdeAperture::SystemCoherent,
    )?;
    let v1 = Gm107PageTableBuilder::new(&mut buf.v1_pt_arena, V1_PT_PA)?;
    let v3 = V3PageTableBuilder::new(&mut buf.v3_pt_arena, V3_PT_PA)?;
    let staging = PageTableBuilder::new(
        &mut buf.staging_pt,
        STAGING_PT_PA,
        PdeAperture::SystemCoherent,
    )?;
    let owned = buf.run_owned.write(RunOwned {
        phys: PhysicalMemory::new(0, 65536, 16384, SYSMEM_BASE_PA, 65536)?,
        phys_handle: None,
        vidmm: VidMmModel::empty(),
        vidmm_alloc: false,
        upload_offset: 0,
        gsp: FakeGspRm::new(),
        bringup: ChannelBringupPlan::empty(),
        channel_live: false,
        ring: ContextRingModel::empty(),
        sched: SchedulerModel::new(),
        mapped: [(0, 0, PageSize::K4); 3],
        mapped_len: 0,
        sim_upload_mapped: false,
        irq: IrqRing::new(),
        hw: HwQueueScheduler::new(),
        hw_live: false,
        hw_queue: 0,
        hw_context: 0,
        chid: 0,
        use_gsp: path.is_gsp(),
        pre_gsp_profile: None,
        v1_mapped: false,
        v3_mapped: false,
        staging_spans: [CoalescedSpan::new(0, PAGE_SIZE_4K, PageSize::K4); MAX_COALESCED_SPANS],
        staging_span_count: 0,
        staging_mapped: false,
    });
    let mut run = Run {
        sim,
        v1,
        v3,
        staging,
        owned,
    };
    // NOTE: an injected fault below converts into a rollback outcome in the
    // match; real model errors propagate as `Err`.
    let outcome = run_workload_inner(&mut run, &mut report, &mut done, fault_at, path);
    match outcome {
        Err(WorkloadError::FaultInjected(stage)) => {
            let mut rb = RollbackReport::empty();
            run.rollback(done, &mut rb);
            Ok(WorkloadOutcome::FaultRolledBack {
                stage,
                rollback: rb,
            })
        }
        Err(e) => Err(e),
        Ok(()) => {
            report.stage_count = done;
            Ok(WorkloadOutcome::Completed(report))
        }
    }
}

pub(super) fn pin_graphics_encoding_arch(
    report: &mut WorkloadReport,
    graphics_class: u16,
) -> Result<(), WorkloadError> {
    let mut g_words = [0u32; 32];
    let graphics_words = {
        let mut gw = MethodStreamWriter::new(&mut g_words);
        emit_graphics_sync_arch(
            &mut gw,
            2,
            0,
            graphics_class,
            &GraphicsSyncDesc::minimal_nop_wfi(true),
            None,
        )?
    };
    report.graphics_words = graphics_words;
    if graphics_words == 0 {
        return Err(WorkloadError::ByteMismatch);
    }
    Ok(())
}
