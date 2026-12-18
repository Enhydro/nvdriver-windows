use super::constants::{
    ADDR_FBMEM, ADDR_SYSMEM, AMPERE_A, AMPERE_COMPUTE_A, AMPERE_DMA_COPY_A, MAX_MEM_SPECS,
    MAX_PLAN_OPS, NV01_MEMORY_LOCAL_USER, NV01_MEMORY_SYSTEM, NV2080_ENGINE_TYPE_COPY0,
    NV2080_ENGINE_TYPE_GR0, NVOS32_ATTR_COHERENCY_CACHED, NVOS32_ATTR_COHERENCY_UNCACHED,
    NVOS32_ATTR_LOCATION_PCI, NVOS32_ATTR_LOCATION_VIDMEM, NV_VASPACE_BIG_PAGE_SIZE_64K,
};
use super::status::ChannelAllocError;
use crate::gpu::submit_model::FenceWidth;

// ---------------------------------------------------------------------------
// (2) Pure `ChannelBringupPlan` Builder, Teardown & Partial-Failure Rollback
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuArchFamily {
    AmpereGa10x,
    AdaAd10x,
    HopperGh10x,
    BlackwellGb10x,
    BlackwellGb20x,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineCapMask {
    pub has_gr0: bool,
    pub copy_engine_mask: u16, // bit i => NV2080_ENGINE_TYPE_COPY(i)
    pub has_nvdec0: bool,
    pub has_nvenc0: bool,
    pub has_ofa0: bool,
}

impl EngineCapMask {
    pub const fn ga10x_typical() -> Self {
        Self {
            has_gr0: true,
            copy_engine_mask: 0b0000_0111, // COPY0..COPY2
            has_nvdec0: true,
            has_nvenc0: true,
            has_ofa0: true,
        }
    }

    pub const fn supports(&self, engine: TargetEngine) -> bool {
        match engine {
            TargetEngine::Graphics3D | TargetEngine::Compute => self.has_gr0,
            TargetEngine::Copy(idx) => idx < 10 && ((self.copy_engine_mask >> idx) & 1) != 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetEngine {
    Copy(u8),
    Compute,
    Graphics3D,
}

impl TargetEngine {
    pub const fn nv2080_engine_type(self) -> Result<u32, ChannelAllocError> {
        match self {
            Self::Graphics3D | Self::Compute => Ok(NV2080_ENGINE_TYPE_GR0),
            Self::Copy(i) if i < 10 => Ok(NV2080_ENGINE_TYPE_COPY0 + (i as u32)),
            Self::Copy(_) => Err(ChannelAllocError::InvalidEngineMask),
        }
    }

    pub const fn engine_class_id(self) -> u32 {
        match self {
            Self::Copy(_) => AMPERE_DMA_COPY_A,
            Self::Compute => AMPERE_COMPUTE_A,
            Self::Graphics3D => AMPERE_A,
        }
    }

    pub const fn needs_gr_ctx_init(self) -> bool {
        matches!(self, Self::Compute | Self::Graphics3D)
    }

    pub const fn needs_zcull_bind(self) -> bool {
        matches!(self, Self::Graphics3D)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdapterFacts {
    pub arch: GpuArchFamily,
    pub engines: EngineCapMask,
    pub vram_bytes: u64,
    pub small_page_size: u32,
    pub big_page_size: u32,
    pub va_size: u64,
    pub device_id: u32,
    pub subdevice_id: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelRequest {
    pub target_engine: TargetEngine,
    pub handle_seed: u32,
    pub existing_client: Option<u32>,
    pub process_id: u32,
    pub va_alloc_base: u64,
    pub gpfifo_entries: u32,
    pub pushbuffer_bytes: u32,
    pub fence_width: FenceWidth,
    pub prefer_sysmem_ring: bool,
    pub node_ordinal: u16,
    pub engine_ordinal: u16,
    pub host_subchannel: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemRole {
    None,
    GpFifoRing,
    Userd,
    PushbufferArena,
    SemaphorePage,
    ErrorNotifier,
    ZcullCtxBuffer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApertureKind {
    Vidmem,
    SysmemCoherent,
}

impl ApertureKind {
    pub const fn memory_class_id(self) -> u32 {
        match self {
            Self::Vidmem => NV01_MEMORY_LOCAL_USER,
            Self::SysmemCoherent => NV01_MEMORY_SYSTEM,
        }
    }

    pub const fn addr_space(self) -> u32 {
        match self {
            Self::Vidmem => ADDR_FBMEM,
            Self::SysmemCoherent => ADDR_SYSMEM,
        }
    }

    pub const fn nvos32_attr(self) -> u32 {
        match self {
            Self::Vidmem => NVOS32_ATTR_LOCATION_VIDMEM | NVOS32_ATTR_COHERENCY_UNCACHED,
            Self::SysmemCoherent => NVOS32_ATTR_LOCATION_PCI | NVOS32_ATTR_COHERENCY_CACHED,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryObjectSpec {
    pub role: MemRole,
    pub handle: u32,
    pub aperture: ApertureKind,
    pub size_bytes: u64,
    pub alignment: u64,
    pub gpu_va: u64,
}

impl MemoryObjectSpec {
    pub const fn empty() -> Self {
        Self {
            role: MemRole::None,
            handle: 0,
            aperture: ApertureKind::SysmemCoherent,
            size_bytes: 0,
            alignment: 0,
            gpu_va: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BringupOpKind {
    None,
    AllocObject,
    ControlCall,
    ScheduleEnable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpParamSpec {
    None,
    ClientAlloc,
    DeviceAlloc,
    SubdeviceAlloc,
    GetEnginesV2,
    GetPhysicalChannelCount,
    GetGrContextBuffersInfo,
    VaSpaceAlloc,
    MemoryAlloc(u8), // index into `ChannelBringupPlan.mem_specs`
    ChannelGroupAlloc,
    ChannelAlloc,
    EngineObjectAlloc,
    PromoteCtx,
    ZcullBind,
    GetWorkSubmitToken,
    ScheduleChannel(bool),
    ScheduleTsg(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BringupOp {
    pub step_index: u8,
    pub kind: BringupOpKind,
    pub h_client: u32,
    pub h_parent: u32,
    pub h_object: u32,
    pub class_or_cmd: u32,
    pub param_bytes_len: u16,
    pub param_spec: OpParamSpec,
}

impl BringupOp {
    pub const fn empty() -> Self {
        Self {
            step_index: 0,
            kind: BringupOpKind::None,
            h_client: 0,
            h_parent: 0,
            h_object: 0,
            class_or_cmd: 0,
            param_bytes_len: 0,
            param_spec: OpParamSpec::None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeardownOpKind {
    None,
    ScheduleDisable,
    FreeObject,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TeardownOp {
    pub kind: TeardownOpKind,
    pub alloc_step_ref: u8,
    pub h_client: u32,
    pub h_parent: u32,
    pub h_object: u32,
    pub class_or_cmd: u32,
}

impl TeardownOp {
    pub const fn empty() -> Self {
        Self {
            kind: TeardownOpKind::None,
            alloc_step_ref: 0,
            h_client: 0,
            h_parent: 0,
            h_object: 0,
            class_or_cmd: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandleAssignments {
    pub h_client: u32,
    pub owns_client: bool,
    pub h_device: u32,
    pub h_subdevice: u32,
    pub h_vaspace: u32,
    pub h_tsg: u32,
    pub h_channel: u32,
    pub h_engine: u32,
}

impl HandleAssignments {
    pub const fn empty() -> Self {
        Self {
            h_client: 0,
            owns_client: false,
            h_device: 0,
            h_subdevice: 0,
            h_vaspace: 0,
            h_tsg: 0,
            h_channel: 0,
            h_engine: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanConfigSnapshot {
    pub target_engine: TargetEngine,
    pub engine_type: u32,
    pub process_id: u32,
    pub device_id: u32,
    pub subdevice_id: u32,
    pub va_size: u64,
    pub big_page_size: u32,
    pub gpfifo_entries: u32,
    pub pushbuffer_bytes: u32,
    pub fence_width: FenceWidth,
    pub node_ordinal: u16,
    pub engine_ordinal: u16,
    pub host_subchannel: u8,
}

impl PlanConfigSnapshot {
    pub const fn empty() -> Self {
        Self {
            target_engine: TargetEngine::Copy(0),
            engine_type: NV2080_ENGINE_TYPE_COPY0,
            process_id: 0,
            device_id: 0,
            subdevice_id: 0,
            va_size: 0,
            big_page_size: NV_VASPACE_BIG_PAGE_SIZE_64K,
            gpfifo_entries: 0,
            pushbuffer_bytes: 0,
            fence_width: FenceWidth::Bits32,
            node_ordinal: 0,
            engine_ordinal: 0,
            host_subchannel: 0,
        }
    }
}

pub struct TeardownPlan {
    pub ops: [TeardownOp; MAX_PLAN_OPS],
    pub len: usize,
}

impl TeardownPlan {
    pub const fn empty() -> Self {
        Self {
            ops: [TeardownOp::empty(); MAX_PLAN_OPS],
            len: 0,
        }
    }

    pub fn reset(&mut self) {
        for slot in &mut self.ops {
            *slot = TeardownOp::empty();
        }
        self.len = 0;
    }

    pub fn as_slice(&self) -> &[TeardownOp] {
        let count = self.len.min(MAX_PLAN_OPS);
        self.ops.get(..count).unwrap_or(&[])
    }

    pub(super) fn push(&mut self, op: TeardownOp) -> Result<(), ChannelAllocError> {
        let slot = self
            .ops
            .get_mut(self.len)
            .ok_or(ChannelAllocError::InvalidCapacity)?;
        *slot = op;
        self.len += 1;
        Ok(())
    }
}

pub struct ChannelBringupPlan {
    pub config: PlanConfigSnapshot,
    pub handles: HandleAssignments,
    pub mem_specs: [MemoryObjectSpec; MAX_MEM_SPECS],
    pub mem_count: usize,
    pub ops: [BringupOp; MAX_PLAN_OPS],
    pub op_count: usize,
}

pub(super) struct HandleAlloc {
    next: u32,
}

impl HandleAlloc {
    pub(super) fn new(seed: u32) -> Result<Self, ChannelAllocError> {
        if seed == 0 || seed > u32::MAX - 64 {
            return Err(ChannelAllocError::HandleExhausted);
        }
        Ok(Self { next: seed })
    }

    pub(super) fn alloc(&mut self) -> Result<u32, ChannelAllocError> {
        let h = self.next;
        self.next = self
            .next
            .checked_add(1)
            .ok_or(ChannelAllocError::HandleExhausted)?;
        if h == 0 {
            return Err(ChannelAllocError::HandleExhausted);
        }
        Ok(h)
    }
}

pub(super) const fn align_up_u64(val: u64, align: u64) -> Option<u64> {
    if align == 0 || !align.is_power_of_two() {
        return None;
    }
    let mask = align - 1;
    match val.checked_add(mask) {
        Some(v) => Some(v & !mask),
        None => None,
    }
}
