use super::constants::{RING_VA_BASE, SYSMEM_BASE_PA};
use super::run_state::RunOwned;
use crate::gpu::chip_arch::{ArchFamily, MmuFormat};
use crate::gpu::dma_sg_iommu_model::DmaError;
use crate::gpu::gmmu_v1_model::V1_MIN_ARENA_WORDS;
use crate::gpu::gmmu_v3_model::V3_MIN_ARENA_WORDS;
use crate::gpu::pre_gsp_exec_model::{PreGspBringupConfig, PreGspError};
use crate::gpu::sim_gpu_model::SimError;
use crate::gpu::vidmm_model::VidMmError;
use crate::gpu::vram_vaspace_model::AllocError;
use crate::mmu::Aperture;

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
    Gmmu(crate::gpu::gmmu_ga10x::GmmuError),
    Channel(crate::gpu::channel_alloc_model::ChannelAllocError),
    Push(crate::gpu::engine_push_model::PushError),
    Submit(crate::gpu::submit_model::SubmitError),
    Sim(SimError),
    Hw(crate::gpu::hw_queue_model::HwQueueError),
    Dma(DmaError),
    Power(crate::gpu::power_lifecycle_model::LifecycleError),
    PreGsp(PreGspError),
    V1(crate::gpu::gmmu_v1_model::V1Error),
    V3(crate::gpu::gmmu_v3_model::V3Error),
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

impl From<crate::gpu::gmmu_ga10x::GmmuError> for WorkloadError {
    fn from(e: crate::gpu::gmmu_ga10x::GmmuError) -> Self {
        Self::Gmmu(e)
    }
}

impl From<crate::gpu::channel_alloc_model::ChannelAllocError> for WorkloadError {
    fn from(e: crate::gpu::channel_alloc_model::ChannelAllocError) -> Self {
        Self::Channel(e)
    }
}

impl From<crate::gpu::engine_push_model::PushError> for WorkloadError {
    fn from(e: crate::gpu::engine_push_model::PushError) -> Self {
        Self::Push(e)
    }
}

impl From<crate::gpu::submit_model::SubmitError> for WorkloadError {
    fn from(e: crate::gpu::submit_model::SubmitError) -> Self {
        Self::Submit(e)
    }
}

impl From<SimError> for WorkloadError {
    fn from(e: SimError) -> Self {
        Self::Sim(e)
    }
}

impl From<crate::gpu::hw_queue_model::HwQueueError> for WorkloadError {
    fn from(e: crate::gpu::hw_queue_model::HwQueueError) -> Self {
        Self::Hw(e)
    }
}

impl From<DmaError> for WorkloadError {
    fn from(e: DmaError) -> Self {
        Self::Dma(e)
    }
}

impl From<crate::gpu::power_lifecycle_model::LifecycleError> for WorkloadError {
    fn from(e: crate::gpu::power_lifecycle_model::LifecycleError) -> Self {
        Self::Power(e)
    }
}

impl From<PreGspError> for WorkloadError {
    fn from(e: PreGspError) -> Self {
        Self::PreGsp(e)
    }
}

impl From<crate::gpu::gmmu_v1_model::V1Error> for WorkloadError {
    fn from(e: crate::gpu::gmmu_v1_model::V1Error) -> Self {
        Self::V1(e)
    }
}

impl From<crate::gpu::gmmu_v3_model::V3Error> for WorkloadError {
    fn from(e: crate::gpu::gmmu_v3_model::V3Error) -> Self {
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
    pub(super) run_owned: core::mem::MaybeUninit<RunOwned>,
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
