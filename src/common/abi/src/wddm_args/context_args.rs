/// `DXGK_CONTEXTINFO_CAPS` (d3dkmddi.h) — bitfield word: NoPatchingRequired
/// bit0 (1 bit), DriverManagesResidency bit1 (1 bit), UseIoMmu bit2
/// (1 bit), Reserved bits3..32 (29 bits); union `Value` word.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_contextinfo_caps
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkContextInfoCaps {
    pub value: u32,
}

/// `DXGK_CONTEXTINFO_CAPS` bits [D].
pub const CONTEXTINFO_CAPS_NO_PATCHING_REQUIRED: u32 = 1 << 0;

pub const CONTEXTINFO_CAPS_DRIVER_MANAGES_RESIDENCY: u32 = 1 << 1;

pub const CONTEXTINFO_CAPS_USE_IO_MMU: u32 = 1 << 2;

/// `DXGK_CONTEXTINFO` (d3dkmddi.h) — DmaBufferSize, DmaBufferSegmentSet,
/// DmaBufferPrivateDataSize, AllocationListSize, PatchLocationListSize,
/// Reserved, Caps (`DXGK_CONTEXTINFO_CAPS`), PagingCompanionNodeId
/// (`ULONG`). All `UINT`/`ULONG` words; x64 size 32.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_contextinfo
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkContextInfo {
    pub dma_buffer_size: u32,
    pub dma_buffer_segment_set: u32,
    pub dma_buffer_private_data_size: u32,
    pub allocation_list_size: u32,
    pub patch_location_list_size: u32,
    pub reserved: u32,
    pub caps: DxgkContextInfoCaps,
    pub paging_companion_node_id: u32,
}

/// `DXGKARG_CREATECONTEXT` (d3dkmddi.h) — hContext, NodeOrdinal,
/// EngineAffinity, Flags, pPrivateDriverData, PrivateDriverDataSize,
/// ContextInfo (`DXGK_CONTEXTINFO`, pinned above).
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_createcontext
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgCreateContext {
    pub context: u64,
    pub node_ordinal: u32,
    pub engine_affinity: u32,
    pub flags: u32,
    pub _pad0: u32,
    pub private_driver_data: u64,
    pub private_driver_data_size: u32,
    pub context_info: DxgkContextInfo,
    pub _pad1: u32,
}

/// `DXGKARG_CREATEDEVICE` (d3dkmddi.h) — hDevice, Flags/pInfo union,
/// Pasid, hKmdProcess. The union is carried as one `u64` word.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_createdevice
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgCreateDevice {
    pub device: u64,
    pub flags_or_info: u64,
    pub pasid: u32,
    pub _pad0: u32,
    pub kmd_process: u64,
}

/// `D3DDDI_MULTISAMPLINGMETHOD` (d3dukmdt.h) — NumSamples,
/// NumQualityLevels (both `UINT`); x64 size 8.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dukmdt/ns-d3dukmdt-_d3dddi_multisamplingmethod
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct D3dddiMultisamplingMethod {
    pub num_samples: u32,
    pub num_quality_levels: u32,
}

/// `D3DDDI_RATIONAL` (d3dukmdt.h) — Numerator, Denominator (both
/// `UINT`); x64 size 8.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dukmdt/ns-d3dukmdt-_d3dddi_rational
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct D3dddiRational {
    pub numerator: u32,
    pub denominator: u32,
}

/// `DXGKARG_RECOMMENDVIDPNTOPOLOGY` (d3dkmddi.h) — hVidPn,
/// VidPnSourceId, RequestReason, hFallbackTopology.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_recommendvidpntopology
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgRecommendVidPnTopology {
    pub vid_pn: u64,
    pub vid_pn_source_id: u32,
    pub request_reason: u32,
    pub fallback_topology: u64,
}

/// `DXGKARG_COLLECTDBGINFO` (d3dkmddi.h) — Reason, pBuffer, BufferSize,
/// pExtension. Pointer fields opaque `u64` per crate convention.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_collectdbginfo
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgCollectDbgInfo {
    pub reason: u32,
    pub _pad0: u32,
    pub buffer: u64,
    pub buffer_size: u64,
    pub extension: u64,
}

/// `DXGKARG_QUERYENGINESTATUS` (d3dkmddi.h) — NodeOrdinal,
/// EngineOrdinal, EngineStatus (`DXGK_ENGINESTATUS`).
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_queryenginestatus
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgQueryEngineStatus {
    pub node_ordinal: u32,
    pub engine_ordinal: u32,
    pub engine_status: u32,
}

/// `DXGK_ENGINESTATUS` bits (d3dkmddi.h): Responsive=bit0, Reserved rest
/// must be zero (the union's `Value` word).
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_enginestatus
pub const ENGINESTATUS_RESPONSIVE: u32 = 1 << 0;

/// `DXGKARG_GETROOTPAGETABLESIZE` (d3dkmddi.h) — NumberOfPte (in/out),
/// PhysicalAdapterIndex.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_getrootpagetablesize
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgGetRootPageTableSize {
    pub number_of_pte: u32,
    pub physical_adapter_index: u32,
}

/// `DXGK_PRE_START_INFO` (dispmprt.h) — Input union word,
/// Output union word.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/ns-dispmprt-_dxgk_pre_start_info
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkPreStartInfo {
    pub input: u32,
    pub output: u32,
}

/// `DXGK_PRE_START_INFO` Output bits (dispmprt.h):
/// SupportPreserveBootDisplay=bit0,
/// IsUEFIFrameBufferCpuAccessibleDuringStartup=bit1, ReservedOut
/// rest zero.
pub const PRESTARTINFO_SUPPORT_PRESERVE_BOOT_DISPLAY: u32 = 1 << 0;

pub const PRESTARTINFO_UEFI_FB_CPU_ACCESSIBLE: u32 = 1 << 1;

/// `DXGKARG_UPDATEMONITORLINKINFO` (d3dkmddi.h) —
/// VideoPresentTargetId, MonitorLinkInfo (pointer, opaque `u64`).
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_updatemonitorlinkinfo
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgUpdateMonitorLinkInfo {
    pub video_present_target_id: u32,
    pub _pad0: u32,
    pub monitor_link_info: u64,
}

/// `DXGK_MONITORLINKINFO` (d3dkmddi.h) — UsageHints (in),
/// Capabilities (out), DitheringSupport (out); each member is a
/// `UINT` union word [D] (capabilities/usage-hints/wire-format
/// pages, d3dkmdt.h).
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_monitorlinkinfo
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkMonitorLinkInfo {
    pub usage_hints: u32,
    pub capabilities: u32,
    pub dithering_support: u32,
}
