//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` end-to-end offline GPU workload
//! scenario on the deterministic [`sim_gpu_model::SimGpuDevice`] oracle.
//!
//! Zero MMIO/I/O, zero heap, zero unchecked indexing. One deterministic
//! `first_workload` pipeline composes, in the exact order the KMD will mirror
//! when real submission lands:
//!
//! `vram_vaspace_model` (segment plan) -> `vidmm_model` + `gmmu_ga10x` (map an
//! allocation) -> `channel_alloc_model` (GSP-RM channel) ->
//! `engine_push_model` (Copy Engine transfer + minimal Compute/3D push
//! builders) -> `submit_model` (GPFIFO submit + fence) ->
//! `irq_demux_model` (fence interrupt -> DPC ring) -> `hw_queue_model`
//! (monitored-fence signal) -> `dma_sg_iommu_model` (upload-path validation)
//! -> teardown. Fault injection at any stage rolls back in reverse order, and
//! a dedicated TDR path exercises `submit_model` timeout recovery plus the
//! `power_lifecycle_model` reset transition.
//!
//! Clean-room provenance: this module introduces no new hardware facts; every
//! register value, mask, and layout comes from the composed models listed
//! above (each with its own open-source `file:line` provenance). Compute/3D
//! push *execution* on a simulated Compute/Graphics engine is explicitly out
//! of scope (UNVERIFIED); only their method-stream *encoding* is built and
//! pinned. See `docs/FIRST_WORKLOAD_MODEL.md`.

use super::channel_alloc_model::{
    AdapterFacts, ChannelBringupPlan, ChannelReplyState, ChannelRequest, EngineCapMask,
    GpuArchFamily, MemRole, TargetEngine, TeardownPlan, NV_VASPACE_BIG_PAGE_SIZE_64K,
};
use super::chip_arch::{ArchFamily, MmuFormat};
use super::dma_sg_iommu_model::{
    coalesce_sg_runs, lookup_sg_va, map_sg_into_gmmu, unmap_sg_spans, CoalescedSpan, DmaError,
    DmaMask, ScatterGatherList, MAX_COALESCED_SPANS,
};
use super::engine_push_model::{
    compute_class_for_arch, copy_class_for_arch, emit_compute_nop_sync, emit_compute_nop_sync_arch,
    emit_graphics_sync_arch, emit_paging_plan_pushbuffer_arch, engine_classes_for_arch,
    graphics_class_for_arch, FenceReleaseParams, GraphicsSyncDesc, MethodStreamWriter,
};
use super::gmmu_ga10x::{
    EntryWrite, MapAttr, PageSize, PageTableBuilder, PdeAperture, PteAperture, PAGE_SIZE_4K,
};
use super::gmmu_v1_model::{Gm107PageTableBuilder, V1MapAttr, V1PageSize, V1_MIN_ARENA_WORDS};
use super::gmmu_v3_model::{V3MapAttr, V3PageSize, V3PageTableBuilder, V3_MIN_ARENA_WORDS};
use super::hw_queue_model::{HwQueueScheduler, PriorityBand};
use super::irq_demux_model::{classify, IrqRing, IrqSnapshot, IrqWorkEvent};
use super::power_lifecycle_model::{transition, LifecycleEvent, LifecycleState, LifecycleStep};
use super::pre_gsp_exec_model::{
    PreGspBringupConfig, PreGspBringupPlan, PreGspError, PreGspProfile, PreGspStep,
};
use super::sim_gpu_model::{FakeGspRm, SimError, SimGpuDevice};
use super::submit_model::{
    ContextRingModel, DmaInterruptNotify, FenceWidth, NotificationList, RingConfig, SchedulerModel,
    SubmitPlan,
};
use super::vidmm_model::{
    AllocRequest, PagingOpRequest, PagingPlan, SegmentConfig, SegmentKind, VidMmError, VidMmModel,
};
use super::vram_vaspace_model::{AllocAlign, AllocError, PhysicalMemory, PhysicalSegmentKind};
use crate::mmu::Aperture;

// ---------------------------------------------------------------------------
// Scenario constants (fixtures shared by every run; mirrored from the
// P-GEM-5 oracle test)
// ---------------------------------------------------------------------------

pub const VRAM_BASE_PA: u64 = 0x0;
pub const SYSMEM_BASE_PA: u64 = 0x1_0000_0000;
pub const PT_ARENA_BASE_PA: u64 = 0x1_0000_0000;
pub const STAGING_PT_PA: u64 = 0x1_1000_0000;
pub const V1_PT_PA: u64 = 0x1_2000_0000;
pub const V3_PT_PA: u64 = 0x1_3000_0000;
pub const RING_VA_BASE: u64 = 0x0001_0000_0000;
pub const UPLOAD_VA: u64 = 0x0002_0000_0000;
pub const STAGE_VA: u64 = 0x0003_0000_0000;
pub const UPLOAD_SYS_OFF: u64 = 0x2000;
pub const UPLOAD_BYTES: u64 = 4096;
pub const FILL_PATTERN: u32 = 0xA55A_1234;
pub const FILL_VRAM_OFF: u64 = 0x3000;
pub const FENCE_ID: u64 = 0x1001;
pub const HW_FENCE_GPU_VA: u64 = 0x3000_0000;
pub const HW_FENCE_CPU_VA: u64 = 0x4000_0000;
pub const UPLOAD_ALLOC_ID: u64 = 7;

/// Canonical pipeline order. The KMD will mirror this order when real
/// submission lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkloadStage {
    SegmentPlan,
    VidmmAlloc,
    ChannelBringup,
    GmmuMap,
    PushBuild,
    GpfifoSubmit,
    GpuStep,
    IrqDispatch,
    HwQueueSignal,
    DmaUpload,
}

impl WorkloadStage {
    pub const ORDER: [Self; 10] = [
        Self::SegmentPlan,
        Self::VidmmAlloc,
        Self::ChannelBringup,
        Self::GmmuMap,
        Self::PushBuild,
        Self::GpfifoSubmit,
        Self::GpuStep,
        Self::IrqDispatch,
        Self::HwQueueSignal,
        Self::DmaUpload,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::SegmentPlan => 0,
            Self::VidmmAlloc => 1,
            Self::ChannelBringup => 2,
            Self::GmmuMap => 3,
            Self::PushBuild => 4,
            Self::GpfifoSubmit => 5,
            Self::GpuStep => 6,
            Self::IrqDispatch => 7,
            Self::HwQueueSignal => 8,
            Self::DmaUpload => 9,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkloadError {
    FaultInjected(WorkloadStage),
    Vram(AllocError),
    Vidmm(VidMmError),
    Gmmu(super::gmmu_ga10x::GmmuError),
    Channel(super::channel_alloc_model::ChannelAllocError),
    Push(super::engine_push_model::PushError),
    Submit(super::submit_model::SubmitError),
    Sim(SimError),
    Hw(super::hw_queue_model::HwQueueError),
    Dma(DmaError),
    Power(super::power_lifecycle_model::LifecycleError),
    PreGsp(PreGspError),
    V1(super::gmmu_v1_model::V1Error),
    V3(super::gmmu_v3_model::V3Error),
    /// The selected path cannot execute this stage on this architecture
    /// (honest gap, not a failure: see `ArchCapability`).
    UnsupportedPath(WorkloadStage),
    IrqMismatch,
    ByteMismatch,
}

impl From<AllocError> for WorkloadError {
    fn from(e: AllocError) -> Self {
        Self::Vram(e)
    }
}

impl From<VidMmError> for WorkloadError {
    fn from(e: VidMmError) -> Self {
        Self::Vidmm(e)
    }
}

impl From<super::gmmu_ga10x::GmmuError> for WorkloadError {
    fn from(e: super::gmmu_ga10x::GmmuError) -> Self {
        Self::Gmmu(e)
    }
}

impl From<super::channel_alloc_model::ChannelAllocError> for WorkloadError {
    fn from(e: super::channel_alloc_model::ChannelAllocError) -> Self {
        Self::Channel(e)
    }
}

impl From<super::engine_push_model::PushError> for WorkloadError {
    fn from(e: super::engine_push_model::PushError) -> Self {
        Self::Push(e)
    }
}

impl From<super::submit_model::SubmitError> for WorkloadError {
    fn from(e: super::submit_model::SubmitError) -> Self {
        Self::Submit(e)
    }
}

impl From<SimError> for WorkloadError {
    fn from(e: SimError) -> Self {
        Self::Sim(e)
    }
}

impl From<super::hw_queue_model::HwQueueError> for WorkloadError {
    fn from(e: super::hw_queue_model::HwQueueError) -> Self {
        Self::Hw(e)
    }
}

impl From<DmaError> for WorkloadError {
    fn from(e: DmaError) -> Self {
        Self::Dma(e)
    }
}

impl From<super::power_lifecycle_model::LifecycleError> for WorkloadError {
    fn from(e: super::power_lifecycle_model::LifecycleError) -> Self {
        Self::Power(e)
    }
}

impl From<PreGspError> for WorkloadError {
    fn from(e: PreGspError) -> Self {
        Self::PreGsp(e)
    }
}

impl From<super::gmmu_v1_model::V1Error> for WorkloadError {
    fn from(e: super::gmmu_v1_model::V1Error) -> Self {
        Self::V1(e)
    }
}

impl From<super::gmmu_v3_model::V3Error> for WorkloadError {
    fn from(e: super::gmmu_v3_model::V3Error) -> Self {
        Self::V3(e)
    }
}

// ---------------------------------------------------------------------------
// Caller-owned buffers and deterministic reports
// ---------------------------------------------------------------------------

/// Caller-owned storage for one workload run (the only allocation site).
pub struct WorkloadBuffers {
    pub vram: [u8; 65536],
    pub sysmem: [u8; 65536],
    pub pt_arena: [u64; 4096],
    pub staging_pt: [u64; 4096],
    pub v1_pt_arena: [u64; V1_MIN_ARENA_WORDS],
    pub v3_pt_arena: [u64; V3_MIN_ARENA_WORDS],
    /// Scratch for the run's owned (lifetime-free) state, fully
    /// (re)initialized by every `run_*` call. Keeping it here —
    /// instead of as a by-value `Run` local — keeps `run_with_path`'s
    /// stack frame small; none of `RunOwned`'s fields implement
    /// `Drop`, so overwriting the scratch needs no teardown.
    run_owned: core::mem::MaybeUninit<RunOwned>,
}

impl WorkloadBuffers {
    pub const fn new() -> Self {
        Self {
            vram: [0; 65536],
            sysmem: [0; 65536],
            pt_arena: [0; 4096],
            staging_pt: [0; 4096],
            v1_pt_arena: [0; V1_MIN_ARENA_WORDS],
            v3_pt_arena: [0; V3_MIN_ARENA_WORDS],
            run_owned: core::mem::MaybeUninit::uninit(),
        }
    }
}

impl Default for WorkloadBuffers {
    fn default() -> Self {
        Self::new()
    }
}

/// What rollback left behind; all zeros on a clean reverse teardown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RollbackReport {
    pub undone: [WorkloadStage; 10],
    pub undone_len: usize,
    pub gsp_handles_left: usize,
    pub hw_queues_left: usize,
    pub vidmm_alloc_live: bool,
}

impl RollbackReport {
    pub const fn empty() -> Self {
        Self {
            undone: [WorkloadStage::SegmentPlan; 10],
            undone_len: 0,
            gsp_handles_left: 0,
            hw_queues_left: 0,
            vidmm_alloc_live: false,
        }
    }

    pub fn undone_slice(&self) -> &[WorkloadStage] {
        self.undone.get(..self.undone_len).unwrap_or(&[])
    }
}

/// Deterministic summary of one `first_workload` run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WorkloadReport {
    pub stage_count: usize,
    pub bytes_copied: u64,
    pub fill_verified: bool,
    pub fence_id: u64,
    pub gp_entries_executed: usize,
    pub irq_dpc_events: usize,
    pub hw_queue_handle: u32,
    pub dma_spans: usize,
    pub compute_words: usize,
    pub graphics_words: usize,
    /// Byte-copy verified end-to-end (GSP/Ampere CE path only).
    pub transfer_verified: bool,
    /// Pre-GSP bringup plan length (0 on the GSP-RM path).
    pub pre_gsp_steps: usize,
    /// Pre-GSP plan arms a usermode doorbell (Volta/Turing).
    pub pre_gsp_usermode_doorbell: bool,
    /// Page-table format used for the upload mapping (`Ver1` Maxwell,
    /// `Ver2` otherwise). `None` when nothing was mapped yet.
    pub mapped_mmu: Option<MmuFormat>,
    /// Raw v1 PTE words of the upload mapping (Maxwell path only).
    pub v1_upload_pte: [u64; 2],
    /// Raw v3 PTE word of the upload mapping (Hopper/Blackwell path only).
    pub v3_upload_pte: u64,
    pub rollback: RollbackReport,
}

impl WorkloadReport {
    pub const fn empty() -> Self {
        Self {
            stage_count: 0,
            bytes_copied: 0,
            fill_verified: false,
            fence_id: 0,
            gp_entries_executed: 0,
            irq_dpc_events: 0,
            hw_queue_handle: 0,
            dma_spans: 0,
            compute_words: 0,
            graphics_words: 0,
            transfer_verified: false,
            pre_gsp_steps: 0,
            pre_gsp_usermode_doorbell: false,
            mapped_mmu: None,
            v1_upload_pte: [0, 0],
            v3_upload_pte: 0,
            rollback: RollbackReport::empty(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkloadOutcome {
    Completed(WorkloadReport),
    FaultRolledBack {
        stage: WorkloadStage,
        rollback: RollbackReport,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TdrReport {
    pub hung_detected: bool,
    pub tdr_steps: usize,
    pub recovered_fence: u64,
    pub lifecycle_roundtrip: bool,
}

// ---------------------------------------------------------------------------
// Firmware path selection + per-arch capability table
// ---------------------------------------------------------------------------

/// Which firmware bring-up path a run takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirmwarePath {
    /// GSP-RM managed channel, Ampere fixtures
    /// (`channel_alloc_model` + `FakeGspRm`).
    GspRm,
    /// Pre-GSP direct channel (`pre_gsp_exec_model` plan, no GSP-RM).
    PreGsp { arch: ArchFamily },
    /// GSP-RM managed channel for a non-Ampere GSP architecture (Ada,
    /// Hopper, Blackwell): same bring-up shape as [`FirmwarePath::GspRm`],
    /// with per-arch page tables, VA window, and engine classes.
    GspArch { arch: ArchFamily },
}

impl FirmwarePath {
    pub const fn is_gsp(self) -> bool {
        matches!(self, Self::GspRm | Self::GspArch { .. })
    }

    pub const fn arch(self) -> Option<ArchFamily> {
        match self {
            Self::GspRm => Some(ArchFamily::Ampere),
            Self::PreGsp { arch } | Self::GspArch { arch } => Some(arch),
        }
    }
}

/// How a run's submit streaming is built for an architecture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitKind {
    /// Full Copy Engine transfer + fill with the arch-correct class.
    CeTransfer,
    /// Engine-neutral NOP/WFI/fence stream bound to the arch compute class.
    ComputeNop,
    /// Host-only NOP + semaphore release (no class binding at all).
    HostOnly,
}

/// Select the submit streaming for an architecture: the Copy Engine path
/// needs a verified copy class, the NOP path a verified compute class,
/// otherwise the class-free host path (fence-only, always honest).
pub const fn submit_kind_for_arch(arch: ArchFamily) -> SubmitKind {
    match arch {
        ArchFamily::Maxwell1
        | ArchFamily::Maxwell2
        | ArchFamily::Pascal
        | ArchFamily::Volta
        | ArchFamily::Turing
        | ArchFamily::Ampere
        | ArchFamily::Hopper => SubmitKind::CeTransfer,
        ArchFamily::Blackwell1 | ArchFamily::Blackwell2 => SubmitKind::ComputeNop,
        _ => SubmitKind::HostOnly,
    }
}

/// What the models can and cannot do per architecture, derived from the
/// models themselves (never aspirational). The matrix test pins every cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArchCapability {
    pub arch: ArchFamily,
    /// `PreGspProfile::from_arch_family` succeeds.
    pub pre_gsp_supported: bool,
    /// Page-table format (`chip_arch::ArchFamily::mmu_format`).
    pub mmu: MmuFormat,
    /// The sim's GA10x MMU-v2 builder can execute maps (Ver2 only).
    pub gmmu_exec_supported: bool,
    /// GSP-RM bring-up is viable (discrete GSP firmware present).
    pub gsp_viable: bool,
    /// A CE byte-copy executes with the arch-correct engine class.
    pub byte_copy_verified: bool,
}

/// Derive the capability row for one architecture.
///
/// GSP availability per family is a modeling choice (UNVERIFIED for exact
/// SKUs): Turing/Ampere/Ada carry a GSP with a pre-GSP fallback on Turing,
/// Hopper/Blackwell/Rubin require it, Maxwell/Pascal/Volta predate it.
pub const fn arch_capability(arch: ArchFamily) -> ArchCapability {
    let pre_gsp_supported = matches!(
        arch,
        ArchFamily::Maxwell1
            | ArchFamily::Maxwell2
            | ArchFamily::Pascal
            | ArchFamily::Volta
            | ArchFamily::Turing
    );
    let mmu = arch.mmu_format();
    let gmmu_exec_supported = matches!(mmu, MmuFormat::Ver2);
    let gsp_viable = matches!(
        arch,
        ArchFamily::Turing
            | ArchFamily::Ampere
            | ArchFamily::Ada
            | ArchFamily::Hopper
            | ArchFamily::Blackwell1
            | ArchFamily::Blackwell2
    );
    // A CE byte-copy executes with the arch-correct engine class wherever
    // `submit_kind_for_arch` selects the transfer path.
    let byte_copy_verified = matches!(submit_kind_for_arch(arch), SubmitKind::CeTransfer);
    ArchCapability {
        arch,
        pre_gsp_supported,
        mmu,
        gmmu_exec_supported,
        gsp_viable,
        byte_copy_verified,
    }
}

/// GPU virtual-address width for an architecture, from open nouveau VMM page
/// tables: Maxwell v1 `13+15+12` (`vmmgf100.c:153-157`), Pascal/Volta/Turing
/// v2 47-bit top entry (`vmmgp100.c:603`, `vmmgv100.c:72`, `vmmtu102.c:62`),
/// Ampere v2 49-bit (`uvm_ampere_mmu.c:27-31`). `None` where no open source
/// pins the width (fail closed).
pub const fn gpu_va_bits_for_arch(arch: ArchFamily) -> Option<u8> {
    match arch {
        ArchFamily::Maxwell1 | ArchFamily::Maxwell2 => Some(40),
        ArchFamily::Pascal | ArchFamily::Volta | ArchFamily::Turing => Some(47),
        ArchFamily::Ampere => Some(49),
        // Hopper/Blackwell v3: 57-bit VA (`uvm_hopper_mmu.c:113-115`,
        // `uvm_blackwell_mmu.c:26-32`).
        ArchFamily::Hopper | ArchFamily::Blackwell1 | ArchFamily::Blackwell2 => Some(57),
        _ => None,
    }
}

/// Pre-GSP bring-up fixture: BAR1-`*` style sysmem-resident instance/runlist
/// blocks, matching the `pre_gsp_exec_model` config contract.
pub fn pre_gsp_config_for(arch: ArchFamily) -> PreGspBringupConfig {
    PreGspBringupConfig {
        family: arch,
        boot0: 0,
        boot42: 0,
        chid: 1,
        runlist_id: 0,
        runqueue: 0,
        inst_pa: SYSMEM_BASE_PA + 0x8000,
        inst_aperture: Aperture::SystemCoherent,
        pdb_pa: SYSMEM_BASE_PA + 0x9000,
        pdb_aperture: Aperture::SystemCoherent,
        va_limit: 1u64 << 40,
        big_page_64k: true,
        userd_pa: SYSMEM_BASE_PA + 0xA000,
        userd_aperture: Aperture::SystemCoherent,
        gpfifo_gpu_va: RING_VA_BASE,
        gpfifo_bytes: 4096,
        runlist_pa: SYSMEM_BASE_PA + 0xB000,
        runlist_aperture: Aperture::SystemCoherent,
        privileged: false,
        enable_turing_tensor_unlock: false,
    }
}

// ---------------------------------------------------------------------------
// Fixture builders (shared by the happy path, fault injection, and TDR)
// ---------------------------------------------------------------------------

fn make_facts() -> AdapterFacts {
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

fn make_channel_req() -> ChannelRequest {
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

fn sysmem_coherent_k4() -> MapAttr {
    let mut attr = MapAttr::default_vram(PageSize::K4);
    attr.aperture = PteAperture::SystemCoherent;
    attr
}

fn check_fault(fault_at: Option<WorkloadStage>, stage: WorkloadStage) -> Result<(), WorkloadError> {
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
struct RunOwned {
    phys: PhysicalMemory,
    phys_handle: Option<super::vram_vaspace_model::AllocationHandle>,
    vidmm: VidMmModel,
    vidmm_alloc: bool,
    upload_offset: u64,
    gsp: FakeGspRm,
    bringup: ChannelBringupPlan,
    channel_live: bool,
    ring: ContextRingModel,
    sched: SchedulerModel,
    mapped: [(u64, u64, PageSize); 3],
    mapped_len: usize,
    sim_upload_mapped: bool,
    irq: IrqRing,
    hw: HwQueueScheduler,
    hw_live: bool,
    hw_queue: u32,
    hw_context: u32,
    chid: u16,
    use_gsp: bool,
    pre_gsp_profile: Option<PreGspProfile>,
    v1_mapped: bool,
    v3_mapped: bool,
    staging_spans: [CoalescedSpan; MAX_COALESCED_SPANS],
    staging_span_count: usize,
    staging_mapped: bool,
}

/// One workload execution: the arena-borrowing builders/sim plus a mutable
/// borrow of the caller-owned [`RunOwned`] scratch. Field access to owned
/// state goes through `DerefMut`, keeping the stage code unchanged.
struct Run<'x> {
    sim: SimGpuDevice<'x>,
    v1: Gm107PageTableBuilder<'x>,
    v3: V3PageTableBuilder<'x>,
    staging: PageTableBuilder<'x>,
    owned: &'x mut RunOwned,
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
    fn rollback(&mut self, done: usize, rep: &mut RollbackReport) {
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
                            super::gmmu_v1_model::V1PageSize::K4,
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
                            super::gmmu_v3_model::V3PageSize::K4,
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

    fn ring_cfg_chid(&self) -> u16 {
        self.chid
    }
}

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

fn pin_graphics_encoding_arch(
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

fn run_workload_inner(
    run: &mut Run<'_>,
    report: &mut WorkloadReport,
    done: &mut usize,
    fault_at: Option<WorkloadStage>,
    path: FirmwarePath,
) -> Result<(), WorkloadError> {
    // -- Stage 0: segment plan -------------------------------------------
    check_fault(fault_at, WorkloadStage::SegmentPlan)?;
    {
        let seg = run
            .phys
            .segment(PhysicalSegmentKind::VramVisible)
            .ok_or(WorkloadError::ByteMismatch)?;
        let before = seg.free_bytes();
        let handle = run.phys.alloc(
            PhysicalSegmentKind::VramVisible,
            8192,
            AllocAlign::Page4k,
            false,
            true,
        )?;
        let after = run
            .phys
            .segment(PhysicalSegmentKind::VramVisible)
            .ok_or(WorkloadError::ByteMismatch)?
            .free_bytes();
        if before < after + 8192 {
            return Err(WorkloadError::ByteMismatch);
        }
        run.phys_handle = Some(handle);
    }
    *done += 1;

    // -- Stage 1: VidMm allocation ----------------------------------------
    check_fault(fault_at, WorkloadStage::VidmmAlloc)?;
    {
        run.vidmm.init([
            SegmentConfig {
                kind: SegmentKind::Vram,
                base_pa: VRAM_BASE_PA,
                size_bytes: 65536,
                page_size_bytes: 4096,
            },
            SegmentConfig {
                kind: SegmentKind::CpuVisibleAperture,
                base_pa: 0x8000_0000,
                size_bytes: 16384,
                page_size_bytes: 4096,
            },
            SegmentConfig {
                kind: SegmentKind::SystemMemory,
                base_pa: SYSMEM_BASE_PA,
                size_bytes: 65536,
                page_size_bytes: 4096,
            },
        ])?;
        let rec = run.vidmm.allocate(
            AllocRequest {
                alloc_id: UPLOAD_ALLOC_ID,
                size_bytes: UPLOAD_BYTES,
                alignment: 4096,
                preferred_segment: SegmentKind::Vram,
                pinned: false,
                evictable: true,
                gpu_va: UPLOAD_VA,
            },
            false,
            &mut PagingPlan::empty(),
        )?;
        run.upload_offset = rec.offset;
        run.vidmm_alloc = true;
    }
    *done += 1;

    // -- Stage 2: channel bring-up (GSP-RM plan vs Pre-GSP direct plan) ----
    check_fault(fault_at, WorkloadStage::ChannelBringup)?;
    let ring_cfg = match path {
        FirmwarePath::GspRm | FirmwarePath::GspArch { .. } => {
            let facts = make_facts();
            let req = make_channel_req();
            run.bringup.build(&facts, &req)?;
            let replies: ChannelReplyState = run.owned.gsp.execute_bringup(&run.owned.bringup)?;
            let cfg = run.bringup.to_ring_config(&replies)?;
            run.sim.register_channel(&cfg)?;
            run.ring.init(cfg)?;
            run.sched
                .set_node_fence_width(cfg.node_ordinal, cfg.fence_width)?;
            run.channel_live = true;
            run.chid = cfg.chid;
            cfg
        }
        FirmwarePath::PreGsp { arch } => {
            let profile = PreGspProfile::from_arch_family(arch)?;
            let mut plan = PreGspBringupPlan::empty();
            plan.build(&pre_gsp_config_for(arch))?;
            // Invariants the matrix test pins: the plan must carry a runlist
            // submission and the arch-correct doorbell mechanism.
            if !plan
                .as_slice()
                .iter()
                .any(|s| matches!(s, PreGspStep::WriteRunlistDword { .. }))
            {
                return Err(WorkloadError::ByteMismatch);
            }
            let usermode = plan.as_slice().iter().any(|s| {
                matches!(
                    s,
                    PreGspStep::ArmDoorbell {
                        is_usermode: true,
                        ..
                    }
                )
            });
            if usermode != profile.uses_usermode_doorbell() {
                return Err(WorkloadError::ByteMismatch);
            }
            report.pre_gsp_steps = plan.len;
            report.pre_gsp_usermode_doorbell = usermode;
            run.pre_gsp_profile = Some(profile);
            // Same ring layout shape as the GSP path (16-entry GPFIFO, 4 KiB
            // pushbuffer arena, 64-bit fence) so submission stages stay
            // identical; only the bring-up mechanism differs.
            let cfg = RingConfig {
                chid: 1,
                runlist_id: 0,
                node_ordinal: 0,
                engine_ordinal: 0,
                ring_entries: 16,
                gpfifo_gpu_va: RING_VA_BASE,
                pb_arena_gpu_va: RING_VA_BASE + 0x1000,
                pb_arena_dwords: 1024,
                sem_gpu_va: RING_VA_BASE + 0x2000,
                fence_width: FenceWidth::Bits64,
                host_subchannel: 0,
            };
            run.sim.register_channel(&cfg)?;
            run.ring.init(cfg)?;
            run.sched
                .set_node_fence_width(cfg.node_ordinal, cfg.fence_width)?;
            run.channel_live = true;
            run.chid = cfg.chid;
            cfg
        }
    };
    *done += 1;

    // -- Stage 3: GMMU maps (ring + upload) ---------------------------------
    // Ring VAs always ride the sim's v2 transport. The upload VA is mapped
    // through the arch-native page-table format (v1 Maxwell, v2 Ampere/Ada
    // and pre-Ampere v2, v3 Hopper/Blackwell/Rubin) and walk-verified; the
    // sim transport additionally maps it whenever a Copy Engine transfer
    // will execute through it.
    check_fault(fault_at, WorkloadStage::GmmuMap)?;
    {
        let arch = path.arch().ok_or(WorkloadError::ByteMismatch)?;
        if let Some(bits) = gpu_va_bits_for_arch(arch) {
            let limit = 1u64 << bits;
            if UPLOAD_VA >= limit || RING_VA_BASE >= limit {
                return Err(WorkloadError::ByteMismatch);
            }
        }
        let (gpfifo_va, pb_va, sem_va) = match path {
            FirmwarePath::GspRm | FirmwarePath::GspArch { .. } => {
                let gpfifo = run
                    .bringup
                    .find_mem(MemRole::GpFifoRing)
                    .ok_or(WorkloadError::Sim(SimError::InvalidArgument))?;
                let pb = run
                    .bringup
                    .find_mem(MemRole::PushbufferArena)
                    .ok_or(WorkloadError::Sim(SimError::InvalidArgument))?;
                let sem = run
                    .bringup
                    .find_mem(MemRole::SemaphorePage)
                    .ok_or(WorkloadError::Sim(SimError::InvalidArgument))?;
                (gpfifo.gpu_va, pb.gpu_va, sem.gpu_va)
            }
            FirmwarePath::PreGsp { .. } => {
                (RING_VA_BASE, RING_VA_BASE + 0x1000, RING_VA_BASE + 0x2000)
            }
        };
        let mut w = [EntryWrite {
            offset: 0,
            value: 0,
        }; 64];
        let attr = sysmem_coherent_k4();
        // Ring backing pages live in the simulated Sysmem window.
        let sys_off = SYSMEM_BASE_PA;
        run.sim
            .map_va(gpfifo_va, sys_off + 0x4000, PAGE_SIZE_4K, attr, &mut w)?;
        run.sim
            .map_va(pb_va, sys_off + 0x5000, PAGE_SIZE_4K, attr, &mut w)?;
        run.sim
            .map_va(sem_va, sys_off + 0x6000, PAGE_SIZE_4K, attr, &mut w)?;
        // Upload destination: arch-native mapping (walk-verified below).
        let mut vram_attr = MapAttr::default_vram(PageSize::K4);
        vram_attr.atomic_disable = true;
        let transfer = matches!(submit_kind_for_arch(arch), SubmitKind::CeTransfer);
        if transfer {
            // Copy Engine executes through the sim transport.
            run.sim.map_va(
                UPLOAD_VA,
                VRAM_BASE_PA + run.upload_offset,
                UPLOAD_BYTES,
                vram_attr,
                &mut w,
            )?;
            run.sim_upload_mapped = true;
        }
        match arch.mmu_format() {
            MmuFormat::Ver1 => {
                let mut vw = [EntryWrite {
                    offset: 0,
                    value: 0,
                }; 64];
                let v1_attr = V1MapAttr {
                    aperture: super::gmmu_v1_model::V1PteAperture::Video,
                    page_size: V1PageSize::K4,
                    read_only: false,
                    privileged: false,
                    kind: 0,
                };
                run.v1.map_range(
                    UPLOAD_VA,
                    VRAM_BASE_PA + run.upload_offset,
                    UPLOAD_BYTES,
                    v1_attr,
                    &mut vw,
                )?;
                let page = run
                    .v1
                    .lookup(UPLOAD_VA)?
                    .ok_or(WorkloadError::ByteMismatch)?;
                if page.pa != VRAM_BASE_PA + run.upload_offset {
                    return Err(WorkloadError::ByteMismatch);
                }
                report.v1_upload_pte = page.pte_raw;
                report.mapped_mmu = Some(MmuFormat::Ver1);
                run.v1_mapped = true;
            }
            MmuFormat::Ver3 => {
                let mut vw = [EntryWrite {
                    offset: 0,
                    value: 0,
                }; 64];
                run.v3.map_range(
                    UPLOAD_VA,
                    VRAM_BASE_PA + run.upload_offset,
                    UPLOAD_BYTES,
                    V3MapAttr::vram(V3PageSize::K4),
                    &mut vw,
                )?;
                let page = run
                    .v3
                    .lookup(UPLOAD_VA)?
                    .ok_or(WorkloadError::ByteMismatch)?;
                if page.pa != VRAM_BASE_PA + run.upload_offset {
                    return Err(WorkloadError::ByteMismatch);
                }
                report.v3_upload_pte = page.pte_raw;
                report.mapped_mmu = Some(MmuFormat::Ver3);
                run.v3_mapped = true;
            }
            MmuFormat::Ver2 => {
                report.mapped_mmu = Some(MmuFormat::Ver2);
            }
        }
        run.mapped = [
            (gpfifo_va, PAGE_SIZE_4K, PageSize::K4),
            (pb_va, PAGE_SIZE_4K, PageSize::K4),
            (sem_va, PAGE_SIZE_4K, PageSize::K4),
        ];
        run.mapped_len = 3;
    }
    *done += 1;

    // -- Stage 4: pushbuffer build -------------------------------------------
    // Submit streaming follows `submit_kind_for_arch`: a Copy Engine
    // transfer with the arch-correct class where verified, else an
    // engine-neutral NOP/WFI/fence stream bound to the arch compute class,
    // else a class-free host-only stream.
    check_fault(fault_at, WorkloadStage::PushBuild)?;
    let (submit_dma_va, submit_dma_bytes);
    {
        let arch = path.arch().ok_or(WorkloadError::ByteMismatch)?;
        let (pb_gpu_va, sem_gpu_va) = match path {
            FirmwarePath::GspRm | FirmwarePath::GspArch { .. } => {
                let pb = run
                    .bringup
                    .find_mem(MemRole::PushbufferArena)
                    .ok_or(WorkloadError::Sim(SimError::InvalidArgument))?;
                let sem = run
                    .bringup
                    .find_mem(MemRole::SemaphorePage)
                    .ok_or(WorkloadError::Sim(SimError::InvalidArgument))?;
                (pb.gpu_va, sem.gpu_va)
            }
            FirmwarePath::PreGsp { .. } => (RING_VA_BASE + 0x1000, RING_VA_BASE + 0x2000),
        };
        let fence = FenceReleaseParams {
            sem_gpu_va,
            payload: FENCE_ID,
            width: FenceWidth::Bits64,
            wfi: true,
            timestamp: false,
        };
        // Best-effort pinned encodings (execution UNVERIFIED): compute and
        // graphics streams are pinned only where the class offsets are
        // verified; otherwise the report keeps zeros.
        if let Ok(cc) = compute_class_for_arch(arch) {
            let mut c_words = [0u32; 32];
            let n = {
                let mut cw = MethodStreamWriter::new(&mut c_words);
                emit_compute_nop_sync_arch(&mut cw, 1, 0, true, cc, None)?
            };
            if n == 0 {
                return Err(WorkloadError::ByteMismatch);
            }
            report.compute_words = n;
        }
        if let Ok(gc) = graphics_class_for_arch(arch) {
            pin_graphics_encoding_arch(report, gc)?;
        }
        match submit_kind_for_arch(arch) {
            SubmitKind::CeTransfer => {
                let copy = copy_class_for_arch(arch)?;
                let mut xfer = PagingPlan::empty();
                // Source bytes were seeded at `UPLOAD_SYS_OFF` during setup.
                run.vidmm.translate_paging_op(
                    &PagingOpRequest::Transfer {
                        alloc_id: UPLOAD_ALLOC_ID,
                        src_segment: SegmentKind::SystemMemory,
                        src_offset: UPLOAD_SYS_OFF,
                        dst_segment: SegmentKind::Vram,
                        dst_offset: run.upload_offset,
                        size_bytes: UPLOAD_BYTES,
                    },
                    None,
                    &mut xfer,
                )?;
                let mut fill = PagingPlan::empty();
                run.vidmm.translate_paging_op(
                    &PagingOpRequest::Fill {
                        alloc_id: UPLOAD_ALLOC_ID,
                        dst_segment: SegmentKind::Vram,
                        dst_offset: FILL_VRAM_OFF,
                        size_bytes: UPLOAD_BYTES,
                        pattern: FILL_PATTERN,
                    },
                    None,
                    &mut fill,
                )?;
                let mut combined = PagingPlan::empty();
                for st in xfer.as_slice().iter().chain(fill.as_slice().iter()) {
                    combined.push(*st)?;
                }
                let mut pb_words = [0u32; 96];
                let emitted = {
                    let mut pw = MethodStreamWriter::new(&mut pb_words);
                    let stats = emit_paging_plan_pushbuffer_arch(
                        &mut pw,
                        1,
                        0,
                        true,
                        copy,
                        &combined,
                        Some(&fence),
                    )?;
                    if stats.ce_launches != 2 {
                        return Err(WorkloadError::ByteMismatch);
                    }
                    pw.words_written()
                };
                let dma_va = pb_gpu_va + 2048;
                let burst = pb_words.get(..emitted).ok_or(WorkloadError::ByteMismatch)?;
                run.sim.write_pushbuffer_words(dma_va, burst)?;
                submit_dma_va = dma_va;
                submit_dma_bytes = (emitted as u32) * 4;
            }
            SubmitKind::ComputeNop => {
                let cc = compute_class_for_arch(arch)?;
                let mut pb_words = [0u32; 32];
                let emitted = {
                    let mut pw = MethodStreamWriter::new(&mut pb_words);
                    emit_compute_nop_sync_arch(&mut pw, 1, 0, true, cc, Some(&fence))?;
                    pw.words_written()
                };
                if emitted == 0 {
                    return Err(WorkloadError::ByteMismatch);
                }
                report.compute_words = emitted;
                let dma_va = pb_gpu_va + 2048;
                let burst = pb_words.get(..emitted).ok_or(WorkloadError::ByteMismatch)?;
                run.sim.write_pushbuffer_words(dma_va, burst)?;
                submit_dma_va = dma_va;
                submit_dma_bytes = (emitted as u32) * 4;
            }
            SubmitKind::HostOnly => {
                // No verified engine class: class-free host methods only
                // (host NOP + host semaphore release need no SET_OBJECT).
                let mut pb_words = [0u32; 32];
                let emitted = {
                    let mut pw = MethodStreamWriter::new(&mut pb_words);
                    pw.emit_nop()?;
                    pw.emit_host_semaphore_release(0, &fence)?;
                    pw.words_written()
                };
                if emitted == 0 {
                    return Err(WorkloadError::ByteMismatch);
                }
                let dma_va = pb_gpu_va + 2048;
                let burst = pb_words.get(..emitted).ok_or(WorkloadError::ByteMismatch)?;
                run.sim.write_pushbuffer_words(dma_va, burst)?;
                submit_dma_va = dma_va;
                submit_dma_bytes = (emitted as u32) * 4;
            }
        }
    }
    *done += 1;

    // -- Stage 5: GPFIFO submit --------------------------------------------
    check_fault(fault_at, WorkloadStage::GpfifoSubmit)?;
    let chid = run.ring_cfg_chid();
    {
        let mut submit_plan = SubmitPlan::empty();
        run.ring
            .submit_dma(submit_dma_va, submit_dma_bytes, FENCE_ID, &mut submit_plan)?;
        run.sched.note_submitted(0, FENCE_ID)?;
        run.sim.apply_submit_plan(chid, &ring_cfg, &submit_plan)?;
    }
    *done += 1;

    // -- Stage 6: fake-GPU step + poll/retire + byte verification ----------
    check_fault(fault_at, WorkloadStage::GpuStep)?;
    {
        let step_report = run.sim.step(8)?;
        if step_report.gp_entries_executed == 0 {
            return Err(WorkloadError::ByteMismatch);
        }
        report.gp_entries_executed = step_report.gp_entries_executed;
        let mut notifies = NotificationList::empty();
        let (observed, retired) = run.sim.poll_and_retire_channel(
            chid,
            &mut run.owned.sched,
            &mut run.owned.ring,
            &mut notifies,
        )?;
        if observed != FENCE_ID || retired == 0 {
            return Err(WorkloadError::ByteMismatch);
        }
        let expect_dma_completed = DmaInterruptNotify::DmaCompleted {
            node_ordinal: ring_cfg.node_ordinal,
            engine_ordinal: ring_cfg.engine_ordinal,
            fence_id: FENCE_ID,
        };
        if !notifies.as_slice().contains(&expect_dma_completed) {
            return Err(WorkloadError::IrqMismatch);
        }
        report.fence_id = FENCE_ID;
        // Byte-exact copy verification wherever the submit carried an
        // arch-correct Copy Engine transfer (GSP Ampere plus Ver2/Ver3
        // pre-GSP/GSP paths with verified copy classes).
        let arch = path.arch().ok_or(WorkloadError::ByteMismatch)?;
        let verify_bytes = matches!(submit_kind_for_arch(arch), SubmitKind::CeTransfer);
        if verify_bytes {
            for i in 0..UPLOAD_BYTES {
                let want = ((i * 7) & 0xff) as u8;
                let got = run
                    .sim
                    .read_phys_u8(VRAM_BASE_PA + run.upload_offset + i, false)?;
                if got != want {
                    return Err(WorkloadError::ByteMismatch);
                }
            }
            // Fill-pattern verification.
            for i in (0..UPLOAD_BYTES).step_by(4) {
                let got = run
                    .sim
                    .read_phys_u32(VRAM_BASE_PA + FILL_VRAM_OFF + i, false)?;
                if got != FILL_PATTERN {
                    return Err(WorkloadError::ByteMismatch);
                }
            }
            report.bytes_copied = UPLOAD_BYTES;
            report.fill_verified = true;
            report.transfer_verified = true;
        }
    }
    *done += 1;

    // -- Stage 7: IRQ demux (fence interrupt -> DPC ring) -------------------
    check_fault(fault_at, WorkloadStage::IrqDispatch)?;
    {
        let snapshot = IrqSnapshot {
            nonstall_mask: 0x1,
            node_ordinal: ring_cfg.node_ordinal,
            engine_ordinal: ring_cfg.engine_ordinal,
            fence_id: FENCE_ID,
            ..IrqSnapshot::empty()
        };
        let (claim, _, _) = classify(&snapshot);
        if claim != super::irq_demux_model::IrqClaim::Claimed {
            return Err(WorkloadError::IrqMismatch);
        }
        let outcome = run.irq.enqueue_from_isr(&snapshot);
        if outcome.enqueued != 1 {
            return Err(WorkloadError::IrqMismatch);
        }
        match run.irq.dequeue_dpc() {
            Some(IrqWorkEvent::NonstallNotify { fence_id, .. }) if fence_id == FENCE_ID => {
                report.irq_dpc_events = 1;
            }
            _ => return Err(WorkloadError::IrqMismatch),
        }
    }
    *done += 1;

    // -- Stage 8: hardware-queue monitored-fence signal ---------------------
    check_fault(fault_at, WorkloadStage::HwQueueSignal)?;
    {
        let ctx = run
            .hw
            .create_context(ring_cfg.node_ordinal, ring_cfg.engine_ordinal)?;
        let q = run.hw.create_queue(
            ctx,
            ring_cfg.node_ordinal,
            ring_cfg.engine_ordinal,
            PriorityBand::Normal,
            HW_FENCE_GPU_VA,
            HW_FENCE_CPU_VA,
        )?;
        run.hw_context = ctx;
        run.hw_queue = q;
        run.hw_live = true;
        report.hw_queue_handle = q;
        run.hw.signal_monitored_fence(q, 512, FENCE_ID)?;
        let mut out = super::hw_queue_model::HwNotificationList::empty();
        let summary = run.hw.poll_queue_completion(q, FENCE_ID, 1, &mut out)?;
        if !summary.advanced {
            return Err(WorkloadError::IrqMismatch);
        }
    }
    *done += 1;

    // -- Stage 9: upload-path SG validation (host/IOMMU staging) -----------
    check_fault(fault_at, WorkloadStage::DmaUpload)?;
    {
        let mut sg = ScatterGatherList::empty();
        let mask = DmaMask::from_bits(48)?;
        sg.push(
            SYSMEM_BASE_PA + UPLOAD_SYS_OFF,
            UPLOAD_BYTES,
            super::chip_arch::ArchFamily::Ampere,
            true,
            mask,
        )?;
        let mut spans = [CoalescedSpan::new(0, PAGE_SIZE_4K, PageSize::K4); MAX_COALESCED_SPANS];
        let n = coalesce_sg_runs(&sg, &mut spans)?;
        if n == 0 {
            return Err(WorkloadError::ByteMismatch);
        }
        let mut writes = [EntryWrite {
            offset: 0,
            value: 0,
        }; 64];
        let mapped = map_sg_into_gmmu(
            &mut run.staging,
            STAGE_VA,
            spans.get(..n).ok_or(WorkloadError::ByteMismatch)?,
            true,
            &mut writes,
        )?;
        // Staging translation must agree with the GPU-side mapping: the same
        // source page resolves to the same physical address.
        let (pa, _) = lookup_sg_va(&run.staging, STAGE_VA)?;
        if pa != SYSMEM_BASE_PA + UPLOAD_SYS_OFF {
            return Err(WorkloadError::ByteMismatch);
        }
        run.staging_span_count = n;
        for (i, s) in spans
            .get(..n)
            .ok_or(WorkloadError::ByteMismatch)?
            .iter()
            .enumerate()
        {
            if let Some(slot) = run.staging_spans.get_mut(i) {
                *slot = *s;
            }
        }
        run.staging_mapped = true;
        report.dma_spans = mapped.span_count;
    }
    *done += 1;

    // -- Complete: deterministic reverse teardown ---------------------------
    {
        // Drain DPC leftovers (none expected after stage 7).
        while run.irq.dequeue_dpc().is_some() {}
        // Hardware queue + context.
        if run.hw_live {
            let (q, c) = (run.hw_queue, run.hw_context);
            run.hw.destroy_queue(q)?;
            run.hw.destroy_context(c)?;
            run.hw_live = false;
        }
        // RM channel teardown (GSP path only; the pre-GSP plan is pure
        // descriptors, so only the sim registration is released there).
        if run.use_gsp {
            let mut td = TeardownPlan::empty();
            run.owned.bringup.build_teardown(&mut td)?;
            run.owned.gsp.execute_teardown(&td)?;
        }
        run.sim.unregister_channel(chid)?;
        run.channel_live = false;
        // GMMU unmaps (staging + sim).
        {
            let mut w = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            let spans = run
                .owned
                .staging_spans
                .get(..run.owned.staging_span_count)
                .ok_or(WorkloadError::ByteMismatch)?;
            unmap_sg_spans(&mut run.staging, STAGE_VA, spans, &mut w)?;
            run.staging_mapped = false;
        }
        if run.v1_mapped {
            let mut vw = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            run.v1.unmap_range(
                UPLOAD_VA,
                UPLOAD_BYTES,
                super::gmmu_v1_model::V1PageSize::K4,
                &mut vw,
            )?;
            run.v1_mapped = false;
        }
        if run.v3_mapped {
            let mut vw = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            run.v3.unmap_range(
                UPLOAD_VA,
                UPLOAD_BYTES,
                super::gmmu_v3_model::V3PageSize::K4,
                &mut vw,
            )?;
            run.v3_mapped = false;
        }
        if run.sim_upload_mapped {
            let mut uw = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            run.sim
                .unmap_va(UPLOAD_VA, UPLOAD_BYTES, PageSize::K4, &mut uw)?;
            run.sim_upload_mapped = false;
        }
        {
            let mut w = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            for k in (0..run.mapped_len).rev() {
                let (va, size, ps) = run
                    .mapped
                    .get(k)
                    .copied()
                    .ok_or(WorkloadError::ByteMismatch)?;
                run.sim.unmap_va(va, size, ps, &mut w)?;
            }
            run.mapped_len = 0;
        }
        // Allocations.
        run.vidmm.free(UPLOAD_ALLOC_ID)?;
        run.vidmm_alloc = false;
        if let Some(h) = run.phys_handle {
            if let Some(seg) = run.phys.segment_mut(PhysicalSegmentKind::VramVisible) {
                seg.free(h)?;
            }
            run.phys_handle = None;
        }
    }
    Ok(())
}

/// TDR path: run the pipeline through submit, stall the engine, detect the
/// hang on injected ticks, recover via the `submit_model` TDR plan applied to
/// the fake GPU, and round-trip the `power_lifecycle_model` reset transition.
/// A post-recovery submit must complete to prove the channel is alive again.
pub fn run_tdr_path(buf: &mut WorkloadBuffers) -> Result<TdrReport, WorkloadError> {
    for (i, b) in buf.sysmem.iter_mut().enumerate() {
        let _ = i;
        *b = 0;
    }
    for i in 0..UPLOAD_BYTES as usize {
        if let Some(slot) = buf.sysmem.get_mut(UPLOAD_SYS_OFF as usize + i) {
            *slot = ((i * 7) & 0xff) as u8;
        }
    }
    let mut sim = SimGpuDevice::new(
        &mut buf.vram,
        VRAM_BASE_PA,
        &mut buf.sysmem,
        SYSMEM_BASE_PA,
        &mut buf.pt_arena,
        PT_ARENA_BASE_PA,
        PdeAperture::SystemCoherent,
    )?;
    let mut gsp = FakeGspRm::new();
    let mut ring = ContextRingModel::empty();
    let mut sched = SchedulerModel::new();

    let facts = make_facts();
    let req = make_channel_req();
    let mut bringup = ChannelBringupPlan::empty();
    bringup.build(&facts, &req)?;
    let replies = gsp.execute_bringup(&bringup)?;
    let cfg = bringup.to_ring_config(&replies)?;
    sim.register_channel(&cfg)?;
    ring.init(cfg)?;
    sched.set_node_fence_width(cfg.node_ordinal, cfg.fence_width)?;

    let mut w = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let attr = sysmem_coherent_k4();
    let gpfifo = bringup
        .find_mem(MemRole::GpFifoRing)
        .ok_or(WorkloadError::Sim(SimError::InvalidArgument))?;
    let pb = bringup
        .find_mem(MemRole::PushbufferArena)
        .ok_or(WorkloadError::Sim(SimError::InvalidArgument))?;
    let sem = bringup
        .find_mem(MemRole::SemaphorePage)
        .ok_or(WorkloadError::Sim(SimError::InvalidArgument))?;
    sim.map_va(
        gpfifo.gpu_va,
        SYSMEM_BASE_PA + 0x4000,
        PAGE_SIZE_4K,
        attr,
        &mut w,
    )?;
    sim.map_va(
        pb.gpu_va,
        SYSMEM_BASE_PA + 0x5000,
        PAGE_SIZE_4K,
        attr,
        &mut w,
    )?;
    sim.map_va(
        sem.gpu_va,
        SYSMEM_BASE_PA + 0x6000,
        PAGE_SIZE_4K,
        attr,
        &mut w,
    )?;

    // Minimal submit so the ring has in-flight work when the engine stalls.
    let mut pb_words = [0u32; 32];
    let emitted = {
        let mut pw = MethodStreamWriter::new(&mut pb_words);
        emit_compute_nop_sync(&mut pw, 1, 0, true, None)?
    };
    if emitted == 0 {
        return Err(WorkloadError::ByteMismatch);
    }
    // Stage the payload clear of the ring allocator's own semaphore area
    // (the ring restarts at offset 0 after init/reinit; P-GEM-5 pattern).
    let dma_va = pb.gpu_va + 2048;
    let burst = pb_words.get(..emitted).ok_or(WorkloadError::ByteMismatch)?;
    sim.write_pushbuffer_words(dma_va, burst)?;
    let mut submit_plan = SubmitPlan::empty();
    let fence = 0x2001u64;
    ring.submit_dma(dma_va, (emitted as u32) * 4, fence, &mut submit_plan)?;
    sched.note_submitted(cfg.node_ordinal, fence)?;
    sim.apply_submit_plan(cfg.chid, &cfg, &submit_plan)?;

    // Stall the engine: steps make no progress, hang detector fires.
    sim.set_channel_stalled(cfg.chid, true)?;
    let _ = sim.step(4)?;
    let first = sim.check_hang_at_tick(cfg.chid, fence, 1000, 64, &mut sched)?;
    if first != super::submit_model::HangVerdict::Healthy {
        return Err(WorkloadError::ByteMismatch);
    }
    let verdict = sim.check_hang_at_tick(cfg.chid, fence, 1000 + 64, 64, &mut sched)?;
    let hung_detected = verdict != super::submit_model::HangVerdict::Healthy;
    if !hung_detected {
        return Err(WorkloadError::ByteMismatch);
    }

    // Recover via the submit_model TDR plan + fake-GPU application.
    let snap = sim.engine_snapshot(cfg.chid, fence)?;
    let mut tdr_plan = super::submit_model::TdrResetPlan::empty();
    sched.plan_tdr_reset(snap, &[fence], &mut tdr_plan)?;
    let tdr_steps = tdr_plan.as_slice().len();
    sim.apply_tdr_recovery(cfg.chid, &cfg, &tdr_plan, &mut ring, &mut sched)?;

    // Power lifecycle reset round-trip around the recovery.
    let (tdr_state, tdr_lifecycle_plan) =
        transition(LifecycleState::RunningD0, LifecycleEvent::TdrReset)?;
    if tdr_state != LifecycleState::TdrResetting {
        return Err(WorkloadError::ByteMismatch);
    }
    if !tdr_lifecycle_plan
        .steps
        .contains(&Some(LifecycleStep::ResetGspRm))
    {
        return Err(WorkloadError::ByteMismatch);
    }
    let (back, _) = transition(LifecycleState::TdrResetting, LifecycleEvent::TdrRestart)?;
    let lifecycle_roundtrip = back == LifecycleState::RunningD0;

    // Post-recovery submit must complete: the channel is alive again.
    sim.set_channel_stalled(cfg.chid, false)?;
    let fence2 = fence + 1;
    let mut submit_plan2 = SubmitPlan::empty();
    ring.submit_dma(dma_va, (emitted as u32) * 4, fence2, &mut submit_plan2)?;
    sched.note_submitted(cfg.node_ordinal, fence2)?;
    sim.apply_submit_plan(cfg.chid, &cfg, &submit_plan2)?;
    let _ = sim.step(8)?;
    let mut notifies = NotificationList::empty();
    let (observed, _) =
        sim.poll_and_retire_channel(cfg.chid, &mut sched, &mut ring, &mut notifies)?;
    if observed != fence2 {
        return Err(WorkloadError::ByteMismatch);
    }

    // Teardown mirrors the happy path.
    let mut td = TeardownPlan::empty();
    bringup.build_teardown(&mut td)?;
    gsp.execute_teardown(&td)?;
    sim.unregister_channel(cfg.chid)?;

    Ok(TdrReport {
        hung_detected,
        tdr_steps,
        recovered_fence: fence2,
        lifecycle_roundtrip,
    })
}

/// Pre-GSP TDR path for `arch`: same stall -> detect -> recover -> resubmit
/// shape as [`run_tdr_path`], but the channel comes from a `pre_gsp_exec_model`
/// plan and the in-flight submit is the engine-neutral NOP/WFI/fence stream.
/// MMU-v1 arches fail closed ([`WorkloadError::UnsupportedPath`]).
pub fn run_pre_gsp_tdr_path(
    buf: &mut WorkloadBuffers,
    arch: ArchFamily,
) -> Result<TdrReport, WorkloadError> {
    let profile = PreGspProfile::from_arch_family(arch)
        .map_err(|_| WorkloadError::UnsupportedPath(WorkloadStage::ChannelBringup))?;
    if profile.mmu_format() != MmuFormat::Ver2 {
        return Err(WorkloadError::UnsupportedPath(WorkloadStage::GmmuMap));
    }
    let _ = profile;
    let mut sim = SimGpuDevice::new(
        &mut buf.vram,
        VRAM_BASE_PA,
        &mut buf.sysmem,
        SYSMEM_BASE_PA,
        &mut buf.pt_arena,
        PT_ARENA_BASE_PA,
        PdeAperture::SystemCoherent,
    )?;
    let mut plan = PreGspBringupPlan::empty();
    plan.build(&pre_gsp_config_for(arch))?;
    let classes = engine_classes_for_arch(arch)?;
    let cfg = RingConfig {
        chid: 1,
        runlist_id: 0,
        node_ordinal: 0,
        engine_ordinal: 0,
        ring_entries: 16,
        gpfifo_gpu_va: RING_VA_BASE,
        pb_arena_gpu_va: RING_VA_BASE + 0x1000,
        pb_arena_dwords: 1024,
        sem_gpu_va: RING_VA_BASE + 0x2000,
        fence_width: FenceWidth::Bits64,
        host_subchannel: 0,
    };
    sim.register_channel(&cfg)?;
    let mut ring = ContextRingModel::empty();
    ring.init(cfg)?;
    let mut sched = SchedulerModel::new();
    sched.set_node_fence_width(cfg.node_ordinal, cfg.fence_width)?;

    let mut w = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let attr = sysmem_coherent_k4();
    sim.map_va(
        RING_VA_BASE,
        SYSMEM_BASE_PA + 0x4000,
        PAGE_SIZE_4K,
        attr,
        &mut w,
    )?;
    sim.map_va(
        RING_VA_BASE + 0x1000,
        SYSMEM_BASE_PA + 0x5000,
        PAGE_SIZE_4K,
        attr,
        &mut w,
    )?;
    sim.map_va(
        RING_VA_BASE + 0x2000,
        SYSMEM_BASE_PA + 0x6000,
        PAGE_SIZE_4K,
        attr,
        &mut w,
    )?;

    let mut pb_words = [0u32; 32];
    let emitted = {
        let mut pw = MethodStreamWriter::new(&mut pb_words);
        emit_compute_nop_sync_arch(
            &mut pw,
            1,
            0,
            true,
            classes.compute,
            Some(&FenceReleaseParams {
                sem_gpu_va: RING_VA_BASE + 0x2000,
                payload: 0x3001,
                width: FenceWidth::Bits64,
                wfi: true,
                timestamp: false,
            }),
        )?;
        pw.words_written()
    };
    if emitted == 0 {
        return Err(WorkloadError::ByteMismatch);
    }
    // Stage the payload clear of the ring allocator's semaphore area.
    let dma_va = RING_VA_BASE + 0x1000 + 2048;
    let burst = pb_words.get(..emitted).ok_or(WorkloadError::ByteMismatch)?;
    sim.write_pushbuffer_words(dma_va, burst)?;
    let mut submit_plan = SubmitPlan::empty();
    let fence = 0x3001u64;
    ring.submit_dma(dma_va, (emitted as u32) * 4, fence, &mut submit_plan)?;
    sched.note_submitted(cfg.node_ordinal, fence)?;
    sim.apply_submit_plan(cfg.chid, &cfg, &submit_plan)?;

    sim.set_channel_stalled(cfg.chid, true)?;
    let _ = sim.step(4)?;
    let first = sim.check_hang_at_tick(cfg.chid, fence, 1000, 64, &mut sched)?;
    if first != super::submit_model::HangVerdict::Healthy {
        return Err(WorkloadError::ByteMismatch);
    }
    let verdict = sim.check_hang_at_tick(cfg.chid, fence, 1000 + 64, 64, &mut sched)?;
    let hung_detected = verdict != super::submit_model::HangVerdict::Healthy;
    if !hung_detected {
        return Err(WorkloadError::ByteMismatch);
    }

    let snap = sim.engine_snapshot(cfg.chid, fence)?;
    let mut tdr_plan = super::submit_model::TdrResetPlan::empty();
    sched.plan_tdr_reset(snap, &[fence], &mut tdr_plan)?;
    let tdr_steps = tdr_plan.as_slice().len();
    sim.apply_tdr_recovery(cfg.chid, &cfg, &tdr_plan, &mut ring, &mut sched)?;

    let (tdr_state, tdr_lifecycle_plan) =
        transition(LifecycleState::RunningD0, LifecycleEvent::TdrReset)?;
    if tdr_state != LifecycleState::TdrResetting {
        return Err(WorkloadError::ByteMismatch);
    }
    if !tdr_lifecycle_plan
        .steps
        .contains(&Some(LifecycleStep::ResetGspRm))
    {
        return Err(WorkloadError::ByteMismatch);
    }
    let (back, _) = transition(LifecycleState::TdrResetting, LifecycleEvent::TdrRestart)?;
    let lifecycle_roundtrip = back == LifecycleState::RunningD0;

    sim.set_channel_stalled(cfg.chid, false)?;
    let fence2 = fence + 1;
    let mut submit_plan2 = SubmitPlan::empty();
    ring.submit_dma(dma_va, (emitted as u32) * 4, fence2, &mut submit_plan2)?;
    sched.note_submitted(cfg.node_ordinal, fence2)?;
    sim.apply_submit_plan(cfg.chid, &cfg, &submit_plan2)?;
    let _ = sim.step(8)?;
    let mut notifies = NotificationList::empty();
    let (observed, _) =
        sim.poll_and_retire_channel(cfg.chid, &mut sched, &mut ring, &mut notifies)?;
    if observed != fence2 {
        return Err(WorkloadError::ByteMismatch);
    }

    sim.unregister_channel(cfg.chid)?;

    Ok(TdrReport {
        hung_detected,
        tdr_steps,
        recovered_fence: fence2,
        lifecycle_roundtrip,
    })
}

#[cfg(test)]
#[path = "first_workload_model/tests.rs"]
mod tests;
