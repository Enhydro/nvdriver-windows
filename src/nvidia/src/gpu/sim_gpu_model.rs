//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` Deterministic Offline Fake-GPU /
//! Fake-GSP Execution Oracle (`SimGpuPlatform`).
//!
//! Composes [`super::gmmu_ga10x`], [`super::vidmm_model`], [`super::submit_model`],
//! [`super::channel_alloc_model`], and [`super::engine_push_model`] over caller-owned
//! VRAM, sysmem, and page-table buffers to simulate end-to-end GA10x work execution,
//! fault injection (`MMU_FAULT`, write-protect, stalled engine -> TDR recovery), and
//! capacity bounds offline with zero WDK/MMIO/heap/unsafe dependencies.

#[cfg(test)]
mod tests;

use super::channel_alloc_model::{
    decode_channel_alloc_reply, decode_work_submit_token_reply, BringupOpKind, ChannelBringupPlan,
    ChannelReplyState, TeardownOpKind, TeardownPlan, AMPERE_A, AMPERE_CHANNEL_GPFIFO_A,
    AMPERE_COMPUTE_A, AMPERE_DMA_COPY_A, FERMI_VASPACE_A, KEPLER_CHANNEL_GROUP_A, NV01_DEVICE_0,
    NV01_MEMORY_LOCAL_USER, NV01_MEMORY_SYSTEM, NV01_NULL_OBJECT, NV01_ROOT_CLIENT,
    NV20_SUBDEVICE_0, NVC36F_CTRL_CMD_GPFIFO_GET_WORK_SUBMIT_TOKEN,
};
use super::engine_push_model::{
    ADA_A, BLACKWELL_COMPUTE_A, HOPPER_A, HOPPER_DMA_COPY_A, MAXWELL_A, MAXWELL_COMPUTE_A,
    MAXWELL_DMA_COPY_A, METHOD_HOST_MEM_OP_A, METHOD_HOST_SEM_ADDR_LO, METHOD_HOST_WFI,
    METHOD_SET_OBJECT, NVC697_INVALIDATE_SHADER_CACHES_NO_WFI,
    NVC697_INVALIDATE_TEXTURE_DATA_CACHE_NO_WFI, NVC697_NO_OPERATION, NVC697_WAIT_FOR_IDLE,
    NVC6C0_LOAD_INLINE_QMD_DATA_BASE, NVC6C0_NO_OPERATION, NVC6C0_SEND_PCAS_A, NVC6C0_SEND_PCAS_B,
    NVC6C0_SEND_SIGNALING_PCAS2_B, NVC6C0_SET_INLINE_QMD_ADDRESS_A,
    NVC6C0_SET_INLINE_QMD_ADDRESS_B, NVC6C0_WAIT_FOR_IDLE, PASCAL_A, PASCAL_COMPUTE_A,
    PASCAL_DMA_COPY_A, TURING_A, TURING_COMPUTE_A, TURING_DMA_COPY_A, VOLTA_A, VOLTA_COMPUTE_A,
    VOLTA_DMA_COPY_A,
};
use super::gmmu_ga10x::{
    EntryWrite, MapAttr, MmuLevel, PageTableBuilder, PageWalk, PdeAperture, PteAperture, WalkLeaf,
    PAGE_SIZE_4K,
};
use super::submit_model::{
    decode_dma_header, decode_gp_entry, ContextRingModel, DmaHeader, EngineProgressSnapshot,
    FenceObservation, FenceWidth, GpEntryDesc, HangVerdict, NotificationList, RingConfig,
    RingWrite, SchedulerModel, SubmitError, SubmitPlan, TdrResetPlan, TdrResetStep,
    NV_VF_DOORBELL_BAR0_OFFSET, USERD_GP_PUT_OFFSET,
};
use super::vidmm_model::{
    NVC6B5_LAUNCH_DMA, NVC6B5_LINE_COUNT, NVC6B5_LINE_LENGTH_IN, NVC6B5_OFFSET_IN_LOWER,
    NVC6B5_OFFSET_IN_UPPER, NVC6B5_OFFSET_OUT_LOWER, NVC6B5_OFFSET_OUT_UPPER, NVC6B5_PITCH_IN,
    NVC6B5_PITCH_OUT, NVC6B5_SET_DST_PHYS_MODE, NVC6B5_SET_REMAP_COMPONENTS,
    NVC6B5_SET_REMAP_CONST_A, NVC6B5_SET_SRC_PHYS_MODE,
};

pub const MAX_SIM_HANDLES: usize = 32;
pub const MAX_SIM_CHANNELS: usize = 4;
pub const MAX_SIM_SUBCHANNELS: usize = 8;
pub const MAX_PARAM_SCRATCH_BYTES: usize = 600;
pub const MAX_CE_BYTES_PER_STEP: usize = 256 * 1024;

// Additional NVC6B5 semaphore methods (`clc6b5.h:39-44`)
const NVC6B5_NOP: u32 = 0x0100;
const NVC6B5_SET_SEMAPHORE_A: u32 = 0x0240;
const NVC6B5_SET_SEMAPHORE_B: u32 = 0x0244;
const NVC6B5_SET_SEMAPHORE_PAYLOAD: u32 = 0x0248;

// NVC56F SEM & MEM_OP methods (`clc56f.h:76-97, 119-234`)
const NVC56F_NOP: u32 = 0x0008;
const NVC56F_SEMAPHOREA: u32 = 0x0010;
const NVC56F_SEMAPHOREB: u32 = 0x0014;
const NVC56F_SEMAPHOREC: u32 = 0x0018;
const NVC56F_SEMAPHORED: u32 = 0x001c;
const NVC56F_MEM_OP_B: u32 = 0x002c;
const NVC56F_MEM_OP_C: u32 = 0x0030;
const NVC56F_MEM_OP_D: u32 = 0x0034;
const NVC56F_SEM_ADDR_LO: u32 = METHOD_HOST_SEM_ADDR_LO as u32; // 0x005c
const NVC56F_SEM_ADDR_HI: u32 = 0x0060;
const NVC56F_SEM_PAYLOAD_LO: u32 = 0x0064;
const NVC56F_SEM_PAYLOAD_HI: u32 = 0x0068;
const NVC56F_SEM_EXECUTE: u32 = 0x006c;

// ---------------------------------------------------------------------------
// Errors & Fault Records
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimError {
    InvalidArgument,
    HandleTableFull,
    DuplicateHandle,
    ParentNotFound,
    ObjectNotFound,
    InvalidStepSequence,
    ChannelTableFull,
    ChannelNotFound,
    BufferTooSmall,
    PhysicalOutOfBounds,
    MmuFault(SimFault),
    UnsupportedClass(u32),
    UnsupportedMethod { subchannel: u8, method: u32 },
    UnsupportedCtrlCmd(u32),
    EngineStalled,
    SubmitModelError(SubmitError),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultAccess {
    GpFifoFetch,
    PushbufferFetch,
    DmaRead,
    DmaWrite,
    SemaphoreWrite,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SimFault {
    None,
    UnmappedVa {
        va: u64,
        stopped_at: MmuLevel,
        access: FaultAccess,
    },
    WriteProtectedVa {
        va: u64,
        access: FaultAccess,
    },
    UnsupportedAperture {
        va: u64,
        access: FaultAccess,
    },
    BadGpEntry {
        gp_index: u32,
        raw: u64,
    },
}

// ---------------------------------------------------------------------------
// Fake GSP-RM Object Registry (`ChannelBringupPlan` & `TeardownPlan` Oracle)
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SimRmObject {
    active: bool,
    h_client: u32,
    h_parent: u32,
    h_object: u32,
    class_id: u32,
    scheduled: bool,
}

impl SimRmObject {
    const fn empty() -> Self {
        Self {
            active: false,
            h_client: 0,
            h_parent: 0,
            h_object: 0,
            class_id: 0,
            scheduled: false,
        }
    }
}

pub struct FakeGspRm {
    objects: [SimRmObject; MAX_SIM_HANDLES],
    active_count: usize,
    next_cid: u16,
    next_token_seq: u16,
    default_runlist_id: u16,
}

impl Default for FakeGspRm {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeGspRm {
    pub const fn new() -> Self {
        Self {
            objects: [SimRmObject::empty(); MAX_SIM_HANDLES],
            active_count: 0,
            next_cid: 1,
            next_token_seq: 1,
            default_runlist_id: 2,
        }
    }

    pub fn reset(&mut self) {
        for obj in &mut self.objects {
            *obj = SimRmObject::empty();
        }
        self.active_count = 0;
        self.next_cid = 1;
        self.next_token_seq = 1;
    }

    pub fn active_handle_count(&self) -> usize {
        self.active_count
    }

    pub fn contains_handle(&self, h_client: u32, h_object: u32) -> bool {
        self.objects
            .iter()
            .any(|o| o.active && o.h_client == h_client && o.h_object == h_object)
    }

    fn find_obj_mut(&mut self, h_client: u32, h_object: u32) -> Option<&mut SimRmObject> {
        self.objects
            .iter_mut()
            .find(|o| o.active && o.h_client == h_client && o.h_object == h_object)
    }

    fn alloc_obj(
        &mut self,
        h_client: u32,
        h_parent: u32,
        h_object: u32,
        class_id: u32,
    ) -> Result<(), SimError> {
        if h_object == NV01_NULL_OBJECT {
            return Err(SimError::InvalidArgument);
        }
        if self.contains_handle(h_client, h_object) {
            return Err(SimError::DuplicateHandle);
        }
        if h_parent != NV01_NULL_OBJECT && !self.contains_handle(h_client, h_parent) {
            return Err(SimError::ParentNotFound);
        }
        let slot = self
            .objects
            .iter_mut()
            .find(|o| !o.active)
            .ok_or(SimError::HandleTableFull)?;
        *slot = SimRmObject {
            active: true,
            h_client,
            h_parent,
            h_object,
            class_id,
            scheduled: false,
        };
        self.active_count += 1;
        Ok(())
    }

    fn free_obj(&mut self, h_client: u32, h_object: u32) -> Result<(), SimError> {
        // Enforce leaf-first teardown: disallow freeing while any child still exists.
        let has_child = self
            .objects
            .iter()
            .any(|o| o.active && o.h_client == h_client && o.h_parent == h_object);
        if has_child {
            return Err(SimError::InvalidStepSequence);
        }
        let obj = self
            .find_obj_mut(h_client, h_object)
            .ok_or(SimError::ObjectNotFound)?;
        *obj = SimRmObject::empty();
        self.active_count = self.active_count.saturating_sub(1);
        Ok(())
    }

    /// Executes an entire `ChannelBringupPlan` step-by-step against Fake GSP-RM,
    /// validating every parameter payload encoder and returning populated `ChannelReplyState`.
    pub fn execute_bringup(
        &mut self,
        plan: &ChannelBringupPlan,
    ) -> Result<ChannelReplyState, SimError> {
        let mut replies = ChannelReplyState::empty();
        let mut param_scratch = [0u8; MAX_PARAM_SCRATCH_BYTES];

        for (step_idx, op) in plan.ops_slice().iter().enumerate() {
            let encoded_len = plan
                .encode_step_params(step_idx, &mut param_scratch)
                .map_err(|_| SimError::InvalidStepSequence)?;
            if encoded_len != usize::from(op.param_bytes_len) {
                return Err(SimError::InvalidStepSequence);
            }

            match op.kind {
                BringupOpKind::None => return Err(SimError::InvalidStepSequence),
                BringupOpKind::AllocObject => {
                    match op.class_or_cmd {
                        NV01_ROOT_CLIENT
                        | NV01_DEVICE_0
                        | NV20_SUBDEVICE_0
                        | FERMI_VASPACE_A
                        | NV01_MEMORY_LOCAL_USER
                        | NV01_MEMORY_SYSTEM
                        | KEPLER_CHANNEL_GROUP_A
                        | AMPERE_DMA_COPY_A
                        | AMPERE_COMPUTE_A
                        | AMPERE_A => {
                            self.alloc_obj(op.h_client, op.h_parent, op.h_object, op.class_or_cmd)?;
                        }
                        AMPERE_CHANNEL_GPFIFO_A => {
                            self.alloc_obj(op.h_client, op.h_parent, op.h_object, op.class_or_cmd)?;
                            let cid = u32::from(self.next_cid);
                            self.next_cid = self.next_cid.wrapping_add(1).max(1);
                            // Simulate GSP-RM writing assigned `cid` at offset +0x8c
                            let cid_slot = param_scratch
                                .get_mut(0x8c..0x90)
                                .ok_or(SimError::BufferTooSmall)?;
                            cid_slot.copy_from_slice(&cid.to_le_bytes());
                            let reply = decode_channel_alloc_reply(
                                param_scratch
                                    .get(..encoded_len)
                                    .ok_or(SimError::BufferTooSmall)?,
                            )
                            .map_err(|_| SimError::InvalidStepSequence)?;
                            replies
                                .record_channel_alloc(&reply)
                                .map_err(|_| SimError::InvalidStepSequence)?;
                            replies.record_runlist_id(self.default_runlist_id);
                        }
                        other => return Err(SimError::UnsupportedClass(other)),
                    }
                }
                BringupOpKind::ControlCall => {
                    if !self.contains_handle(op.h_client, op.h_object) {
                        return Err(SimError::ObjectNotFound);
                    }
                    match op.class_or_cmd {
                        NVC36F_CTRL_CMD_GPFIFO_GET_WORK_SUBMIT_TOKEN => {
                            let cid = replies.cid.unwrap_or(self.next_cid);
                            let token = (u32::from(self.default_runlist_id) << 16)
                                | (u32::from(self.next_token_seq) << 12)
                                | u32::from(cid & 0x0fff);
                            self.next_token_seq = (self.next_token_seq + 1) & 0xf;
                            let tok_bytes =
                                param_scratch.get_mut(..4).ok_or(SimError::BufferTooSmall)?;
                            tok_bytes.copy_from_slice(&token.to_le_bytes());
                            let decoded = decode_work_submit_token_reply(
                                param_scratch.get(..4).ok_or(SimError::BufferTooSmall)?,
                            )
                            .map_err(|_| SimError::InvalidStepSequence)?;
                            replies.record_work_submit_token(decoded);
                        }
                        0x2080_0170 | 0x2080_1108 | 0x2080_0a32 | 0x2080_012b | 0x2080_1208 => {}
                        other => return Err(SimError::UnsupportedCtrlCmd(other)),
                    }
                }
                BringupOpKind::ScheduleEnable => {
                    let obj = self
                        .find_obj_mut(op.h_client, op.h_object)
                        .ok_or(SimError::ObjectNotFound)?;
                    let en = param_scratch.first().copied().unwrap_or(0) != 0;
                    obj.scheduled = en;
                }
            }
        }

        Ok(replies)
    }

    /// Executes a `TeardownPlan` (reverse shutdown or partial-failure rollback).
    pub fn execute_teardown(&mut self, teardown: &TeardownPlan) -> Result<(), SimError> {
        for op in teardown.as_slice() {
            match op.kind {
                TeardownOpKind::None => return Err(SimError::InvalidStepSequence),
                TeardownOpKind::ScheduleDisable => {
                    if let Some(obj) = self.find_obj_mut(op.h_client, op.h_object) {
                        obj.scheduled = false;
                    } else {
                        return Err(SimError::ObjectNotFound);
                    }
                }
                TeardownOpKind::FreeObject => {
                    self.free_obj(op.h_client, op.h_object)?;
                }
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Simulated Hardware Channel & Engine State
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CopyEngineState {
    bound_class: u32,
    src_offset: u64,
    dst_offset: u64,
    pitch_in: u32,
    pitch_out: u32,
    line_length_in: u32,
    line_count: u32,
    src_phys_mode: u32,
    dst_phys_mode: u32,
    remap_const_a: u32,
    remap_components: u32,
    sem_addr: u64,
    sem_payload: u32,
}

impl CopyEngineState {
    const fn new() -> Self {
        Self {
            bound_class: 0,
            src_offset: 0,
            dst_offset: 0,
            pitch_in: 0,
            pitch_out: 0,
            line_length_in: 0,
            line_count: 1,
            src_phys_mode: 0,
            dst_phys_mode: 0,
            remap_const_a: 0,
            remap_components: 0,
            sem_addr: 0,
            sem_payload: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SimChannel {
    active: bool,
    chid: u16,
    runlist_id: u16,
    node_ordinal: u16,
    engine_ordinal: u16,
    gpfifo_gpu_va: u64,
    ring_entries: u32,
    sem_gpu_va: u64,
    fence_width: FenceWidth,
    gp_get: u32,
    gp_put: u32,
    doorbell_kicks: u64,
    last_written_fence: u64,
    has_written_fence: bool,
    stalled: bool,
    faulted: Option<SimFault>,
    subchannels: [u32; MAX_SIM_SUBCHANNELS],
    // Host PBDMA latched state
    host_sem_addr: u64,
    host_sem_payload: u64,
    host_mem_op: [u32; 4],
    // Subchannel engine state
    ce: CopyEngineState,
    qmd_inline_addr: u64,
    qmd_inline_dwords: u32,
    pcas_a: u32,
    pcas_b: u32,
    pcas_launches: u64,
    gr_sync_count: u64,
    ce_transfers: u64,
    ce_fills: u64,
    tlb_invalidations: u64,
}

impl SimChannel {
    const fn empty() -> Self {
        Self {
            active: false,
            chid: 0,
            runlist_id: 0,
            node_ordinal: 0,
            engine_ordinal: 0,
            gpfifo_gpu_va: 0,
            ring_entries: 0,
            sem_gpu_va: 0,
            fence_width: FenceWidth::Bits32,
            gp_get: 0,
            gp_put: 0,
            doorbell_kicks: 0,
            last_written_fence: 0,
            has_written_fence: false,
            stalled: false,
            faulted: None,
            subchannels: [0; MAX_SIM_SUBCHANNELS],
            host_sem_addr: 0,
            host_sem_payload: 0,
            host_mem_op: [0; 4],
            ce: CopyEngineState::new(),
            qmd_inline_addr: 0,
            qmd_inline_dwords: 0,
            pcas_a: 0,
            pcas_b: 0,
            pcas_launches: 0,
            gr_sync_count: 0,
            ce_transfers: 0,
            ce_fills: 0,
            tlb_invalidations: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepReport {
    pub gp_entries_executed: usize,
    pub ce_transfers: u64,
    pub ce_fills: u64,
    pub tlb_invalidations: u64,
    pub pcas_launches: u64,
    pub gr_syncs: u64,
    pub stalled_channels: usize,
}

// ---------------------------------------------------------------------------
// Simulated Physical Bus + 5-Level GMMU Translator + Engine Interpreter
// ---------------------------------------------------------------------------
pub struct SimGpuDevice<'a> {
    vram: &'a mut [u8],
    vram_base_pa: u64,
    sysmem: &'a mut [u8],
    sysmem_base_pa: u64,
    mmu: PageTableBuilder<'a>,
    channels: [SimChannel; MAX_SIM_CHANNELS],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PhysTarget {
    Vram(usize),
    Sysmem(usize),
}

impl<'a> SimGpuDevice<'a> {
    pub fn new(
        vram: &'a mut [u8],
        vram_base_pa: u64,
        sysmem: &'a mut [u8],
        sysmem_base_pa: u64,
        pt_arena: &'a mut [u64],
        pt_base_pa: u64,
        pt_aperture: PdeAperture,
    ) -> Result<Self, SimError> {
        let mmu = PageTableBuilder::new(pt_arena, pt_base_pa, pt_aperture)
            .map_err(|_| SimError::InvalidArgument)?;
        Ok(Self {
            vram,
            vram_base_pa,
            sysmem,
            sysmem_base_pa,
            mmu,
            channels: [SimChannel::empty(); MAX_SIM_CHANNELS],
        })
    }

    pub fn map_va(
        &mut self,
        va_start: u64,
        pa_start: u64,
        size_bytes: u64,
        attr: MapAttr,
        out_writes: &mut [EntryWrite],
    ) -> Result<usize, SimError> {
        self.mmu
            .map_range(va_start, pa_start, size_bytes, attr, out_writes)
            .map_err(|_| SimError::BufferTooSmall)
    }

    pub fn unmap_va(
        &mut self,
        va_start: u64,
        size_bytes: u64,
        page_size: super::gmmu_ga10x::PageSize,
        out_writes: &mut [EntryWrite],
    ) -> Result<usize, SimError> {
        self.mmu
            .unmap_range(va_start, size_bytes, page_size, out_writes)
            .map_err(|_| SimError::BufferTooSmall)
    }

    pub fn walk_va(&self, va: u64) -> Result<PageWalk, SimError> {
        self.mmu.walk(va).map_err(|_| SimError::InvalidArgument)
    }

    pub fn register_channel(&mut self, cfg: &RingConfig) -> Result<(), SimError> {
        if self.find_channel(cfg.chid).is_some() {
            return Err(SimError::DuplicateHandle);
        }
        let slot = self
            .channels
            .iter_mut()
            .find(|c| !c.active)
            .ok_or(SimError::ChannelTableFull)?;
        *slot = SimChannel {
            active: true,
            chid: cfg.chid,
            runlist_id: cfg.runlist_id,
            node_ordinal: cfg.node_ordinal,
            engine_ordinal: cfg.engine_ordinal,
            gpfifo_gpu_va: cfg.gpfifo_gpu_va,
            ring_entries: cfg.ring_entries,
            sem_gpu_va: cfg.sem_gpu_va,
            fence_width: cfg.fence_width,
            ..SimChannel::empty()
        };
        Ok(())
    }

    pub fn unregister_channel(&mut self, chid: u16) -> Result<(), SimError> {
        let idx = self.find_channel(chid).ok_or(SimError::ChannelNotFound)?;
        let slot = self
            .channels
            .get_mut(idx)
            .ok_or(SimError::ChannelNotFound)?;
        *slot = SimChannel::empty();
        Ok(())
    }

    pub fn set_channel_stalled(&mut self, chid: u16, stalled: bool) -> Result<(), SimError> {
        let idx = self.find_channel(chid).ok_or(SimError::ChannelNotFound)?;
        let slot = self
            .channels
            .get_mut(idx)
            .ok_or(SimError::ChannelNotFound)?;
        slot.stalled = stalled;
        Ok(())
    }

    pub fn channel_gp_pointers(&self, chid: u16) -> Result<(u32, u32), SimError> {
        let idx = self.find_channel(chid).ok_or(SimError::ChannelNotFound)?;
        let ch = self.channels.get(idx).ok_or(SimError::ChannelNotFound)?;
        Ok((ch.gp_get, ch.gp_put))
    }

    pub fn channel_fault(&self, chid: u16) -> Result<Option<SimFault>, SimError> {
        let idx = self.find_channel(chid).ok_or(SimError::ChannelNotFound)?;
        let ch = self.channels.get(idx).ok_or(SimError::ChannelNotFound)?;
        Ok(ch.faulted)
    }

    pub fn engine_snapshot(
        &self,
        chid: u16,
        submitted_fence: u64,
    ) -> Result<EngineProgressSnapshot, SimError> {
        let idx = self.find_channel(chid).ok_or(SimError::ChannelNotFound)?;
        let ch = self.channels.get(idx).ok_or(SimError::ChannelNotFound)?;
        Ok(EngineProgressSnapshot {
            node_ordinal: ch.node_ordinal,
            engine_ordinal: ch.engine_ordinal,
            chid: ch.chid,
            runlist_id: ch.runlist_id,
            gp_get: ch.gp_get,
            gp_put: ch.gp_put,
            submitted_fence,
            completed_fence: if ch.has_written_fence {
                ch.last_written_fence
            } else {
                0
            },
        })
    }

    fn find_channel(&self, chid: u16) -> Option<usize> {
        self.channels
            .iter()
            .position(|c| c.active && c.chid == chid)
    }

    // -----------------------------------------------------------------------
    // Physical & Virtual Bus Helpers (Zero Unchecked Indexing)
    // -----------------------------------------------------------------------
    fn resolve_phys(&self, pa: u64, size: usize, is_sysmem: bool) -> Result<PhysTarget, SimError> {
        let (base, len) = if is_sysmem {
            (self.sysmem_base_pa, self.sysmem.len())
        } else {
            (self.vram_base_pa, self.vram.len())
        };
        let off_u64 = pa.checked_sub(base).ok_or(SimError::PhysicalOutOfBounds)?;
        let off = usize::try_from(off_u64).map_err(|_| SimError::PhysicalOutOfBounds)?;
        let end = off.checked_add(size).ok_or(SimError::PhysicalOutOfBounds)?;
        if end > len {
            return Err(SimError::PhysicalOutOfBounds);
        }
        Ok(if is_sysmem {
            PhysTarget::Sysmem(off)
        } else {
            PhysTarget::Vram(off)
        })
    }

    pub fn read_phys_u8(&self, pa: u64, is_sysmem: bool) -> Result<u8, SimError> {
        let val = match self.resolve_phys(pa, 1, is_sysmem)? {
            PhysTarget::Vram(off) => self
                .vram
                .get(off)
                .copied()
                .ok_or(SimError::PhysicalOutOfBounds)?,
            PhysTarget::Sysmem(off) => self
                .sysmem
                .get(off)
                .copied()
                .ok_or(SimError::PhysicalOutOfBounds)?,
        };
        Ok(val)
    }

    pub fn write_phys_u8(&mut self, pa: u64, is_sysmem: bool, val: u8) -> Result<(), SimError> {
        match self.resolve_phys(pa, 1, is_sysmem)? {
            PhysTarget::Vram(off) => {
                let slot = self
                    .vram
                    .get_mut(off)
                    .ok_or(SimError::PhysicalOutOfBounds)?;
                *slot = val;
            }
            PhysTarget::Sysmem(off) => {
                let slot = self
                    .sysmem
                    .get_mut(off)
                    .ok_or(SimError::PhysicalOutOfBounds)?;
                *slot = val;
            }
        }
        Ok(())
    }

    pub fn read_phys_u32(&self, pa: u64, is_sysmem: bool) -> Result<u32, SimError> {
        let mut b = [0u8; 4];
        for (i, byte) in b.iter_mut().enumerate() {
            *byte = self.read_phys_u8(pa + (i as u64), is_sysmem)?;
        }
        Ok(u32::from_le_bytes(b))
    }

    pub fn write_phys_u32(&mut self, pa: u64, is_sysmem: bool, val: u32) -> Result<(), SimError> {
        for (i, byte) in val.to_le_bytes().iter().enumerate() {
            self.write_phys_u8(pa + (i as u64), is_sysmem, *byte)?;
        }
        Ok(())
    }

    /// Translates `va` through the 5-level `gmmu_ga10x` page tables and returns `(pa, is_sysmem, read_only)`.
    pub fn translate_va(
        &self,
        va: u64,
        write: bool,
        access: FaultAccess,
    ) -> Result<(u64, bool), SimError> {
        let walk = self.mmu.walk(va).map_err(|_| SimError::InvalidArgument)?;
        match walk.leaf {
            WalkLeaf::Unmapped { stopped_at } => Err(SimError::MmuFault(SimFault::UnmappedVa {
                va,
                stopped_at,
                access,
            })),
            WalkLeaf::Mapped(mapped) => {
                if write && mapped.pte.read_only {
                    return Err(SimError::MmuFault(SimFault::WriteProtectedVa {
                        va,
                        access,
                    }));
                }
                let is_sysmem = match mapped.pte.aperture {
                    PteAperture::Video => false,
                    PteAperture::SystemCoherent | PteAperture::SystemNonCoherent => true,
                    PteAperture::Peer(_) => {
                        return Err(SimError::MmuFault(SimFault::UnsupportedAperture {
                            va,
                            access,
                        }));
                    }
                };
                let page_mask = mapped.page_size.align_mask();
                let pa = (mapped.pte.address & !page_mask) | (va & page_mask);
                Ok((pa, is_sysmem))
            }
        }
    }

    pub fn read_va_u8(&self, va: u64, access: FaultAccess) -> Result<u8, SimError> {
        let (pa, is_sys) = self.translate_va(va, false, access)?;
        self.read_phys_u8(pa, is_sys)
    }

    pub fn write_va_u8(&mut self, va: u64, val: u8, access: FaultAccess) -> Result<(), SimError> {
        let (pa, is_sys) = self.translate_va(va, true, access)?;
        self.write_phys_u8(pa, is_sys, val)
    }

    pub fn read_va_u32(&self, va: u64, access: FaultAccess) -> Result<u32, SimError> {
        let (pa, is_sys) = self.translate_va(va, false, access)?;
        self.read_phys_u32(pa, is_sys)
    }

    pub fn write_va_u32(&mut self, va: u64, val: u32, access: FaultAccess) -> Result<(), SimError> {
        let (pa, is_sys) = self.translate_va(va, true, access)?;
        self.write_phys_u32(pa, is_sys, val)
    }

    pub fn write_va_u64(&mut self, va: u64, val: u64, access: FaultAccess) -> Result<(), SimError> {
        let (pa, is_sys) = self.translate_va(va, true, access)?;
        self.write_phys_u32(pa, is_sys, val as u32)?;
        self.write_phys_u32(pa + 4, is_sys, (val >> 32) as u32)
    }

    pub fn read_va_u64(&self, va: u64, access: FaultAccess) -> Result<u64, SimError> {
        let (pa, is_sys) = self.translate_va(va, false, access)?;
        let lo = self.read_phys_u32(pa, is_sys)?;
        let hi = self.read_phys_u32(pa + 4, is_sys)?;
        Ok(u64::from(lo) | (u64::from(hi) << 32))
    }

    /// Writes host-generated pushbuffer dwords into simulated backing memory via MMU translation.
    pub fn write_pushbuffer_words(
        &mut self,
        pb_gpu_va: u64,
        words: &[u32],
    ) -> Result<(), SimError> {
        for (i, &w) in words.iter().enumerate() {
            let va = pb_gpu_va
                .checked_add((i as u64) * 4)
                .ok_or(SimError::PhysicalOutOfBounds)?;
            self.write_va_u32(va, w, FaultAccess::DmaWrite)?;
        }
        Ok(())
    }

    /// Applies `SubmitPlan` (`PushbufferWord`, `GpEntry`, `UserdGpPut`, `Doorbell`) onto simulated GPU memory.
    pub fn apply_submit_plan(
        &mut self,
        chid: u16,
        cfg: &RingConfig,
        plan: &SubmitPlan,
    ) -> Result<(), SimError> {
        let ch_idx = self.find_channel(chid).ok_or(SimError::ChannelNotFound)?;
        for write in plan.as_slice() {
            match *write {
                RingWrite::None => {}
                RingWrite::PushbufferWord {
                    byte_offset, value, ..
                } => {
                    let va = cfg
                        .pb_arena_gpu_va
                        .checked_add(byte_offset)
                        .ok_or(SimError::PhysicalOutOfBounds)?;
                    self.write_va_u32(va, value, FaultAccess::PushbufferFetch)?;
                }
                RingWrite::GpEntry {
                    byte_offset, entry, ..
                } => {
                    let va = cfg
                        .gpfifo_gpu_va
                        .checked_add(byte_offset)
                        .ok_or(SimError::PhysicalOutOfBounds)?;
                    self.write_va_u64(va, entry, FaultAccess::GpFifoFetch)?;
                }
                RingWrite::UserdGpPut { reg_offset, value } => {
                    if reg_offset == USERD_GP_PUT_OFFSET {
                        let ch = self
                            .channels
                            .get_mut(ch_idx)
                            .ok_or(SimError::ChannelNotFound)?;
                        ch.gp_put = value;
                    }
                }
                RingWrite::Doorbell { reg_offset, token } => {
                    if reg_offset == NV_VF_DOORBELL_BAR0_OFFSET
                        && (token & 0x0fff) == u32::from(chid)
                    {
                        let ch = self
                            .channels
                            .get_mut(ch_idx)
                            .ok_or(SimError::ChannelNotFound)?;
                        ch.doorbell_kicks += 1;
                    }
                }
            }
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Step / PBDMA + 0xC6B5 Copy Engine + Host Method Execution
    // -----------------------------------------------------------------------
    pub fn step(&mut self, max_gp_entries: usize) -> Result<StepReport, SimError> {
        let mut report = StepReport {
            gp_entries_executed: 0,
            ce_transfers: 0,
            ce_fills: 0,
            tlb_invalidations: 0,
            pcas_launches: 0,
            gr_syncs: 0,
            stalled_channels: 0,
        };

        for ch_idx in 0..MAX_SIM_CHANNELS {
            let is_active = self.channels.get(ch_idx).is_some_and(|c| c.active);
            if !is_active {
                continue;
            }
            let stalled = self.channels.get(ch_idx).is_some_and(|c| c.stalled);
            if stalled {
                report.stalled_channels += 1;
                continue;
            }

            while report.gp_entries_executed < max_gp_entries {
                let (gp_get, gp_put, gpfifo_va, ring_entries) = {
                    let ch = self.channels.get(ch_idx).ok_or(SimError::ChannelNotFound)?;
                    if ch.faulted.is_some() || ch.gp_get == ch.gp_put {
                        break;
                    }
                    (ch.gp_get, ch.gp_put, ch.gpfifo_gpu_va, ch.ring_entries)
                };
                if ring_entries == 0 || !ring_entries.is_power_of_two() {
                    return Err(SimError::InvalidArgument);
                }

                let gp_va = gpfifo_va + u64::from(gp_get) * 8;
                let raw_gp = self.read_va_u64(gp_va, FaultAccess::GpFifoFetch)?;
                let gp_desc = decode_gp_entry(raw_gp).map_err(|_| {
                    let fault = SimFault::BadGpEntry {
                        gp_index: gp_get,
                        raw: raw_gp,
                    };
                    if let Some(ch) = self.channels.get_mut(ch_idx) {
                        ch.faulted = Some(fault);
                    }
                    SimError::MmuFault(fault)
                })?;

                match gp_desc {
                    GpEntryDesc::Fetch {
                        address,
                        dword_count,
                        ..
                    } => {
                        if let Err(err) =
                            self.exec_pushbuffer(ch_idx, address, dword_count, &mut report)
                        {
                            if let SimError::MmuFault(fault) = err {
                                if let Some(ch) = self.channels.get_mut(ch_idx) {
                                    ch.faulted = Some(fault);
                                }
                            }
                            return Err(err);
                        }
                    }
                    GpEntryDesc::Control { .. } => {}
                }

                let next_get = (gp_get + 1) & (ring_entries - 1);
                if let Some(ch) = self.channels.get_mut(ch_idx) {
                    ch.gp_get = next_get;
                    let _ = gp_put;
                }
                report.gp_entries_executed += 1;
            }
        }

        Ok(report)
    }

    fn exec_pushbuffer(
        &mut self,
        ch_idx: usize,
        pb_va: u64,
        dword_count: u32,
        report: &mut StepReport,
    ) -> Result<(), SimError> {
        let mut cursor = 0u32;
        while cursor < dword_count {
            let hdr_word =
                self.read_va_u32(pb_va + u64::from(cursor) * 4, FaultAccess::PushbufferFetch)?;
            cursor += 1;
            let hdr = decode_dma_header(hdr_word).map_err(SimError::SubmitModelError)?;
            match hdr {
                DmaHeader::Nop => {}
                DmaHeader::EndPbSegment => break,
                DmaHeader::Immd {
                    method_offset,
                    subchannel,
                    data,
                } => {
                    self.dispatch_method(
                        ch_idx,
                        subchannel,
                        method_offset,
                        u32::from(data),
                        report,
                    )?;
                }
                DmaHeader::Incr {
                    method_offset,
                    subchannel,
                    count,
                } => {
                    for i in 0..count {
                        if cursor >= dword_count {
                            return Err(SimError::BufferTooSmall);
                        }
                        let val = self.read_va_u32(
                            pb_va + u64::from(cursor) * 4,
                            FaultAccess::PushbufferFetch,
                        )?;
                        cursor += 1;
                        let m = method_offset.saturating_add(u32::from(i) * 4);
                        self.dispatch_method(ch_idx, subchannel, m, val, report)?;
                    }
                }
                DmaHeader::NonIncr {
                    method_offset,
                    subchannel,
                    count,
                } => {
                    for _ in 0..count {
                        if cursor >= dword_count {
                            return Err(SimError::BufferTooSmall);
                        }
                        let val = self.read_va_u32(
                            pb_va + u64::from(cursor) * 4,
                            FaultAccess::PushbufferFetch,
                        )?;
                        cursor += 1;
                        self.dispatch_method(ch_idx, subchannel, method_offset, val, report)?;
                    }
                }
                DmaHeader::OneInc {
                    method_offset,
                    subchannel,
                    count,
                } => {
                    for i in 0..count {
                        if cursor >= dword_count {
                            return Err(SimError::BufferTooSmall);
                        }
                        let val = self.read_va_u32(
                            pb_va + u64::from(cursor) * 4,
                            FaultAccess::PushbufferFetch,
                        )?;
                        cursor += 1;
                        let m = if i == 0 {
                            method_offset
                        } else {
                            method_offset.saturating_add(4)
                        };
                        self.dispatch_method(ch_idx, subchannel, m, val, report)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn dispatch_method(
        &mut self,
        ch_idx: usize,
        subchannel: u8,
        method: u32,
        data: u32,
        report: &mut StepReport,
    ) -> Result<(), SimError> {
        let sub_usize = usize::from(subchannel);
        if sub_usize >= MAX_SIM_SUBCHANNELS {
            return Err(SimError::InvalidArgument);
        }

        // Host channel methods (`NVC56F_*`) shared across subchannels
        if method < 0x0100 {
            return self.dispatch_host_method(ch_idx, sub_usize, method, data, report);
        }

        let bound_class = self
            .channels
            .get(ch_idx)
            .and_then(|c| c.subchannels.get(sub_usize).copied())
            .unwrap_or(0);

        // Copy/Compute/3D method layouts are verified identical across the
        // listed generations (only the bound class ID differs), so every
        // verified generation shares one handler per engine kind. Classes
        // whose offsets are UNVERIFIED (Ada/Hopper compute, Ada/Blackwell
        // copy, Blackwell 3D) are deliberately absent and fail closed.
        match bound_class {
            AMPERE_DMA_COPY_A | MAXWELL_DMA_COPY_A | PASCAL_DMA_COPY_A | VOLTA_DMA_COPY_A
            | TURING_DMA_COPY_A | HOPPER_DMA_COPY_A => {
                self.dispatch_ce_method(ch_idx, subchannel, method, data, report)
            }
            AMPERE_COMPUTE_A | MAXWELL_COMPUTE_A | PASCAL_COMPUTE_A | VOLTA_COMPUTE_A
            | TURING_COMPUTE_A | BLACKWELL_COMPUTE_A => {
                self.dispatch_compute_method(ch_idx, subchannel, method, data, report)
            }
            AMPERE_A | MAXWELL_A | PASCAL_A | VOLTA_A | TURING_A | HOPPER_A | ADA_A => {
                self.dispatch_graphics_method(ch_idx, subchannel, method, data, report)
            }
            other => Err(SimError::UnsupportedClass(other)),
        }
    }

    fn dispatch_host_method(
        &mut self,
        ch_idx: usize,
        sub_usize: usize,
        method: u32,
        data: u32,
        report: &mut StepReport,
    ) -> Result<(), SimError> {
        let m_set_obj = u32::from(METHOD_SET_OBJECT);
        let m_mem_a = u32::from(METHOD_HOST_MEM_OP_A);
        let m_wfi = u32::from(METHOD_HOST_WFI);

        let ch = self
            .channels
            .get_mut(ch_idx)
            .ok_or(SimError::ChannelNotFound)?;
        match method {
            m if m == m_set_obj => {
                let class_id = data & 0xffff;
                if let Some(slot) = ch.subchannels.get_mut(sub_usize) {
                    *slot = class_id;
                }
                if matches!(
                    class_id,
                    AMPERE_DMA_COPY_A
                        | MAXWELL_DMA_COPY_A
                        | PASCAL_DMA_COPY_A
                        | VOLTA_DMA_COPY_A
                        | TURING_DMA_COPY_A
                        | HOPPER_DMA_COPY_A
                ) {
                    ch.ce.bound_class = class_id;
                }
                Ok(())
            }
            NVC56F_NOP => Ok(()),
            NVC56F_SEMAPHOREA => {
                ch.host_sem_addr =
                    (ch.host_sem_addr & 0xffff_ffff) | (u64::from(data & 0xff) << 32);
                Ok(())
            }
            NVC56F_SEMAPHOREB => {
                ch.host_sem_addr = (ch.host_sem_addr & 0xff_0000_0000) | u64::from(data & !3u32);
                Ok(())
            }
            NVC56F_SEMAPHOREC => {
                ch.host_sem_payload = u64::from(data);
                Ok(())
            }
            NVC56F_SEMAPHORED => {
                let sem_va = ch.host_sem_addr;
                let payload = ch.host_sem_payload as u32;
                let op = data & 0x1f;
                if op == 0x2 {
                    self.write_va_u32(sem_va, payload, FaultAccess::SemaphoreWrite)?;
                    if let Some(ch_mut) = self.channels.get_mut(ch_idx) {
                        ch_mut.last_written_fence = u64::from(payload);
                        ch_mut.has_written_fence = true;
                    }
                }
                Ok(())
            }
            m if m == m_wfi => Ok(()),
            m if m == m_mem_a => {
                ch.host_mem_op[0] = data;
                Ok(())
            }
            NVC56F_MEM_OP_B => {
                ch.host_mem_op[1] = data;
                Ok(())
            }
            NVC56F_MEM_OP_C => {
                ch.host_mem_op[2] = data;
                Ok(())
            }
            NVC56F_MEM_OP_D => {
                ch.host_mem_op[3] = data;
                let op = (data >> 27) & 0x1f;
                if op == 0x9 || op == 0xa {
                    ch.tlb_invalidations += 1;
                    report.tlb_invalidations += 1;
                }
                Ok(())
            }
            NVC56F_SEM_ADDR_LO => {
                ch.host_sem_addr = (ch.host_sem_addr & 0xff_0000_0000) | u64::from(data);
                Ok(())
            }
            NVC56F_SEM_ADDR_HI => {
                ch.host_sem_addr =
                    (ch.host_sem_addr & 0xffff_ffff) | (u64::from(data & 0xff) << 32);
                Ok(())
            }
            NVC56F_SEM_PAYLOAD_LO => {
                ch.host_sem_payload =
                    (ch.host_sem_payload & 0xffff_ffff_0000_0000) | u64::from(data);
                Ok(())
            }
            NVC56F_SEM_PAYLOAD_HI => {
                ch.host_sem_payload = (ch.host_sem_payload & 0xffff_ffff) | (u64::from(data) << 32);
                Ok(())
            }
            NVC56F_SEM_EXECUTE => {
                let sem_va = ch.host_sem_addr;
                let payload = ch.host_sem_payload;
                let op = data & 0x7;
                let is_64 = (data & (1 << 24)) != 0;
                if op == 0x1 {
                    if is_64 {
                        self.write_va_u64(sem_va, payload, FaultAccess::SemaphoreWrite)?;
                    } else {
                        self.write_va_u32(sem_va, payload as u32, FaultAccess::SemaphoreWrite)?;
                    }
                    if let Some(ch_mut) = self.channels.get_mut(ch_idx) {
                        ch_mut.last_written_fence = if is_64 {
                            payload
                        } else {
                            u64::from(payload as u32)
                        };
                        ch_mut.has_written_fence = true;
                    }
                }
                Ok(())
            }
            other => Err(SimError::UnsupportedMethod {
                subchannel: sub_usize as u8,
                method: other,
            }),
        }
    }

    fn dispatch_ce_method(
        &mut self,
        ch_idx: usize,
        subchannel: u8,
        method: u32,
        data: u32,
        report: &mut StepReport,
    ) -> Result<(), SimError> {
        let launch_dma_opt = {
            let ch = self
                .channels
                .get_mut(ch_idx)
                .ok_or(SimError::ChannelNotFound)?;
            let mut launch = None;
            match method {
                NVC6B5_NOP => {}
                NVC6B5_SET_SEMAPHORE_A => {
                    ch.ce.sem_addr =
                        (ch.ce.sem_addr & 0xffff_ffff) | (u64::from(data & 0x1_ffff) << 32);
                }
                NVC6B5_SET_SEMAPHORE_B => {
                    ch.ce.sem_addr = (ch.ce.sem_addr & 0x1_ffff_0000_0000) | u64::from(data);
                }
                NVC6B5_SET_SEMAPHORE_PAYLOAD => {
                    ch.ce.sem_payload = data;
                }
                NVC6B5_SET_SRC_PHYS_MODE => ch.ce.src_phys_mode = data,
                NVC6B5_SET_DST_PHYS_MODE => ch.ce.dst_phys_mode = data,
                NVC6B5_OFFSET_IN_UPPER => {
                    ch.ce.src_offset =
                        (ch.ce.src_offset & 0xffff_ffff) | (u64::from(data & 0x1_ffff) << 32);
                }
                NVC6B5_OFFSET_IN_LOWER => {
                    ch.ce.src_offset = (ch.ce.src_offset & 0x1_ffff_0000_0000) | u64::from(data);
                }
                NVC6B5_OFFSET_OUT_UPPER => {
                    ch.ce.dst_offset =
                        (ch.ce.dst_offset & 0xffff_ffff) | (u64::from(data & 0x1_ffff) << 32);
                }
                NVC6B5_OFFSET_OUT_LOWER => {
                    ch.ce.dst_offset = (ch.ce.dst_offset & 0x1_ffff_0000_0000) | u64::from(data);
                }
                NVC6B5_PITCH_IN => ch.ce.pitch_in = data,
                NVC6B5_PITCH_OUT => ch.ce.pitch_out = data,
                NVC6B5_LINE_LENGTH_IN => ch.ce.line_length_in = data,
                NVC6B5_LINE_COUNT => ch.ce.line_count = data,
                NVC6B5_SET_REMAP_CONST_A => ch.ce.remap_const_a = data,
                NVC6B5_SET_REMAP_COMPONENTS => ch.ce.remap_components = data,
                NVC6B5_LAUNCH_DMA => {
                    launch = Some(ch.ce);
                }
                other => {
                    return Err(SimError::UnsupportedMethod {
                        subchannel,
                        method: other,
                    })
                }
            }
            launch
        };

        if let Some(ce) = launch_dma_opt {
            self.execute_ce_launch(ch_idx, ce, data, report)?;
        }
        Ok(())
    }

    fn execute_ce_launch(
        &mut self,
        ch_idx: usize,
        ce: CopyEngineState,
        launch_word: u32,
        report: &mut StepReport,
    ) -> Result<(), SimError> {
        let transfer_type = launch_word & 0x3;
        if transfer_type == 0 {
            return Ok(());
        }
        let remap_enable = (launch_word & (1 << 10)) != 0;
        let src_is_phys = (launch_word & (1 << 12)) != 0;
        let dst_is_phys = (launch_word & (1 << 13)) != 0;
        let line_count = ce.line_count.max(1);
        let bytes_per_line = if remap_enable {
            ce.line_length_in
                .checked_mul(4)
                .ok_or(SimError::PhysicalOutOfBounds)?
        } else {
            ce.line_length_in
        };
        let total_bytes = (bytes_per_line as usize)
            .checked_mul(line_count as usize)
            .ok_or(SimError::PhysicalOutOfBounds)?;
        if total_bytes > MAX_CE_BYTES_PER_STEP {
            return Err(SimError::BufferTooSmall);
        }

        let src_sys = (ce.src_phys_mode & 0x3) != 0;
        let dst_sys = (ce.dst_phys_mode & 0x3) != 0;

        if remap_enable {
            // Fill 32-bit `remap_const_a` across destination
            let pattern_bytes = ce.remap_const_a.to_le_bytes();
            for line in 0..u64::from(line_count) {
                let dst_line = ce.dst_offset + line * u64::from(ce.pitch_out);
                for byte_idx in 0..u64::from(bytes_per_line) {
                    let b = *pattern_bytes
                        .get((byte_idx as usize) & 3)
                        .ok_or(SimError::InvalidArgument)?;
                    let dst_addr = dst_line + byte_idx;
                    if dst_is_phys {
                        self.write_phys_u8(dst_addr, dst_sys, b)?;
                    } else {
                        self.write_va_u8(dst_addr, b, FaultAccess::DmaWrite)?;
                    }
                }
            }
            if let Some(ch) = self.channels.get_mut(ch_idx) {
                ch.ce_fills += 1;
            }
            report.ce_fills += 1;
        } else {
            for line in 0..u64::from(line_count) {
                let src_line = ce.src_offset + line * u64::from(ce.pitch_in);
                let dst_line = ce.dst_offset + line * u64::from(ce.pitch_out);
                for byte_idx in 0..u64::from(bytes_per_line) {
                    let s_addr = src_line + byte_idx;
                    let d_addr = dst_line + byte_idx;
                    let b = if src_is_phys {
                        self.read_phys_u8(s_addr, src_sys)?
                    } else {
                        self.read_va_u8(s_addr, FaultAccess::DmaRead)?
                    };
                    if dst_is_phys {
                        self.write_phys_u8(d_addr, dst_sys, b)?;
                    } else {
                        self.write_va_u8(d_addr, b, FaultAccess::DmaWrite)?;
                    }
                }
            }
            if let Some(ch) = self.channels.get_mut(ch_idx) {
                ch.ce_transfers += 1;
            }
            report.ce_transfers += 1;
        }

        // Optional CE inline 1-word semaphore release (`SEMAPHORE_TYPE` 4:3 == 1)
        let ce_sem_type = (launch_word >> 3) & 0x3;
        if ce_sem_type == 1 {
            self.write_va_u32(ce.sem_addr, ce.sem_payload, FaultAccess::SemaphoreWrite)?;
        }
        Ok(())
    }

    fn dispatch_compute_method(
        &mut self,
        ch_idx: usize,
        subchannel: u8,
        method: u32,
        data: u32,
        report: &mut StepReport,
    ) -> Result<(), SimError> {
        let ch = self
            .channels
            .get_mut(ch_idx)
            .ok_or(SimError::ChannelNotFound)?;
        let qmd_base = u32::from(NVC6C0_LOAD_INLINE_QMD_DATA_BASE);
        let qmd_end = qmd_base + 64 * 4;
        if method >= qmd_base && method < qmd_end && (method & 3) == 0 {
            ch.qmd_inline_dwords += 1;
            return Ok(());
        }
        match method {
            m if m == u32::from(NVC6C0_NO_OPERATION) => Ok(()),
            m if m == u32::from(NVC6C0_WAIT_FOR_IDLE) => Ok(()),
            m if m == u32::from(NVC6C0_SET_INLINE_QMD_ADDRESS_A) => {
                ch.qmd_inline_addr =
                    (ch.qmd_inline_addr & (u64::from(u32::MAX) << 8)) | (u64::from(data) << 40);
                Ok(())
            }
            m if m == u32::from(NVC6C0_SET_INLINE_QMD_ADDRESS_B) => {
                ch.qmd_inline_addr =
                    (ch.qmd_inline_addr & !(u64::from(u32::MAX) << 8)) | (u64::from(data) << 8);
                Ok(())
            }
            m if m == u32::from(NVC6C0_SEND_PCAS_A) => {
                ch.pcas_a = data;
                Ok(())
            }
            m if m == u32::from(NVC6C0_SEND_PCAS_B) => {
                ch.pcas_b = data;
                Ok(())
            }
            m if m == u32::from(NVC6C0_SEND_SIGNALING_PCAS2_B) => {
                ch.pcas_launches += 1;
                report.pcas_launches += 1;
                Ok(())
            }
            other => Err(SimError::UnsupportedMethod {
                subchannel,
                method: other,
            }),
        }
    }

    fn dispatch_graphics_method(
        &mut self,
        ch_idx: usize,
        subchannel: u8,
        method: u32,
        _data: u32,
        report: &mut StepReport,
    ) -> Result<(), SimError> {
        let ch = self
            .channels
            .get_mut(ch_idx)
            .ok_or(SimError::ChannelNotFound)?;
        match method {
            m if m == u32::from(NVC697_NO_OPERATION)
                || m == u32::from(NVC697_INVALIDATE_SHADER_CACHES_NO_WFI)
                || m == u32::from(NVC697_INVALIDATE_TEXTURE_DATA_CACHE_NO_WFI) =>
            {
                Ok(())
            }
            m if m == u32::from(NVC697_WAIT_FOR_IDLE) => {
                ch.gr_sync_count += 1;
                report.gr_syncs += 1;
                Ok(())
            }
            other => Err(SimError::UnsupportedMethod {
                subchannel,
                method: other,
            }),
        }
    }

    /// Reads channel's semaphore VA and runs `SchedulerModel::poll_dma_completions`
    /// plus `ContextRingModel::retire`. Returns the number of retired ring submissions.
    pub fn poll_and_retire_channel(
        &self,
        chid: u16,
        sched: &mut SchedulerModel,
        ring: &mut ContextRingModel,
        notifies_out: &mut NotificationList,
    ) -> Result<(u64, usize), SimError> {
        let idx = self.find_channel(chid).ok_or(SimError::ChannelNotFound)?;
        let ch = self.channels.get(idx).ok_or(SimError::ChannelNotFound)?;
        let observed = match ch.fence_width {
            FenceWidth::Bits32 => {
                u64::from(self.read_va_u32(ch.sem_gpu_va, FaultAccess::SemaphoreWrite)?)
            }
            FenceWidth::Bits64 => self.read_va_u64(ch.sem_gpu_va, FaultAccess::SemaphoreWrite)?,
        };
        let obs = [FenceObservation {
            node_ordinal: ch.node_ordinal,
            engine_ordinal: ch.engine_ordinal,
            observed_fence: observed,
        }];
        sched
            .poll_dma_completions(&obs, notifies_out)
            .map_err(SimError::SubmitModelError)?;
        let retired = ring.retire(observed);
        Ok((observed, retired))
    }

    /// Applies a `SchedulerModel` `TdrResetPlan` on the simulated hardware channel,
    /// resetting `gp_get/gp_put`, clearing faults/stalls, and resetting `ContextRingModel`
    /// back to clean operational state.
    pub fn apply_tdr_recovery(
        &mut self,
        chid: u16,
        cfg: &RingConfig,
        tdr_plan: &TdrResetPlan,
        ring: &mut ContextRingModel,
        sched: &mut SchedulerModel,
    ) -> Result<(), SimError> {
        let idx = self.find_channel(chid).ok_or(SimError::ChannelNotFound)?;
        for step in tdr_plan.as_slice() {
            match *step {
                TdrResetStep::StopChannel { chid: target } if target == chid => {
                    if let Some(ch) = self.channels.get_mut(idx) {
                        ch.stalled = true;
                    }
                }
                TdrResetStep::ResetEngine { .. } => {
                    if let Some(ch) = self.channels.get_mut(idx) {
                        ch.faulted = None;
                        ch.stalled = false;
                        ch.ce = CopyEngineState::new();
                    }
                }
                TdrResetStep::ReinitChannelRing { chid: target } if target == chid => {
                    if let Some(ch) = self.channels.get_mut(idx) {
                        ch.gp_get = 0;
                        ch.gp_put = 0;
                    }
                    *ring = ContextRingModel::empty();
                    ring.init(*cfg).map_err(SimError::SubmitModelError)?;
                }
                TdrResetStep::MarkRestartReady => {
                    sched.restart_from_timeout();
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Helper checking an expected hang Verdict over injected ticks using `SchedulerModel`.
    pub fn check_hang_at_tick(
        &self,
        chid: u16,
        submitted_fence: u64,
        now_tick: u64,
        timeout_ticks: u64,
        sched: &mut SchedulerModel,
    ) -> Result<HangVerdict, SimError> {
        let snap = self.engine_snapshot(chid, submitted_fence)?;
        sched
            .check_hang(now_tick, timeout_ticks, snap)
            .map_err(SimError::SubmitModelError)
    }

    /// Validates that a mapped VA points to expected physical bytes inside VRAM/Sysmem
    /// without page faults (`gmmu_ga10x::PAGE_SIZE_4K` alignment helper).
    pub fn verify_va_backed_page(&self, va: u64) -> Result<u64, SimError> {
        if (va & (PAGE_SIZE_4K - 1)) != 0 {
            return Err(SimError::InvalidArgument);
        }
        let (pa, _sys) = self.translate_va(va, false, FaultAccess::DmaRead)?;
        Ok(pa)
    }
}
