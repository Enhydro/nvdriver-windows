//! Public-documentation argument layouts for display DDIs whose
//! `DXGKARG_*` shapes were previously UNVERIFIED in this repo.
//!
//! Every field order/size below is taken from the cited Microsoft
//! Learn reference page (evidence `[D]` public documentation); no
//! numeric value is guessed. Where the pages do not pin a question
//! (AdapterPerfData packing, MPO query types), the item is listed
//! OPEN in `docs/WDDM_ARG_LAYOUTS.md` instead of being invented here.
//!
//! x64 layout assumed throughout (pointer = 8 bytes, `UINT`/`LONG` =
//! 4 bytes, natural alignment, no packing pragmas documented on the
//! cited pages except where noted). Pointer-shaped fields are opaque
//! `u64` integers per crate convention.

/// `DXGKARG_SETPALETTE` (d3dkmdt.h) — fields: VidPnSourceId, FirstEntry,
/// NumEntries, pLookupTable (array of `D3DKMDT_PALETTEDATA` entries).
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgkarg_setpalette
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgSetPalette {
    pub vid_pn_source_id: u32,
    pub first_entry: u32,
    pub num_entries: u32,
    pub _pad0: u32,
    pub lookup_table: u64,
}

/// `DXGKARG_SETPOINTERPOSITION` (d3dkmddi.h) — VidPnSourceId, X, Y, Flags.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_setpointerposition
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgSetPointerPosition {
    pub vid_pn_source_id: u32,
    pub x: i32,
    pub y: i32,
    pub flags: u32,
}

/// `DXGK_SETPOINTERPOSITIONFLAGS` bits (d3dkmddi.h): Visible=bit0,
/// Procedural=bit1, Reserved rest zero.
pub const SETPOINTERPOSITION_FLAG_VISIBLE: u32 = 1 << 0;
pub const SETPOINTERPOSITION_FLAG_PROCEDURAL: u32 = 1 << 1;

/// `DXGKARG_SETPOINTERSHAPE` (d3dkmddi.h) — Flags, Width, Height, Pitch,
/// VidPnSourceId, pPixels, XHot, YHot.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_setpointershape
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgSetPointerShape {
    pub flags: u32,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub vid_pn_source_id: u32,
    pub _pad0: u32,
    pub pixels: u64,
    pub x_hot: u32,
    pub y_hot: u32,
}

/// `DXGK_POINTERFLAGS` bits (d3dkmddi.h): Monochrome=bit0, Color=bit1,
/// MaskedColor=bit2, Reserved rest zero.
pub const POINTER_FLAG_MONOCHROME: u32 = 1 << 0;
pub const POINTER_FLAG_COLOR: u32 = 1 << 1;
pub const POINTER_FLAG_MASKED_COLOR: u32 = 1 << 2;

/// `DXGKARG_QUERYVIDPNHWCAPABILITY` (d3dkmddi.h) — hFunctionalVidPn,
/// SourceId, TargetId, VidPnHWCaps (`D3DKMDT_VIDPN_HW_CAPABILITY`).
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_queryvidpnhwcapability
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgQueryVidPnHwCapability {
    pub functional_vid_pn: u64,
    pub source_id: u32,
    pub target_id: u32,
    pub vid_pn_hw_caps: u32,
}

/// `DXGKARG_QUERYCURRENTFENCE` (d3dkmddi.h) — CurrentFence (out),
/// NodeOrdinal (in), EngineOrdinal (in). Learn documents three `UINT`s.
/// https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_querycurrentfence
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DxgkArgQueryCurrentFence {
    pub current_fence: u32,
    pub node_ordinal: u32,
    pub engine_ordinal: u32,
}

/// `D3DKMDT_VIDPN_HW_CAPABILITY` bitfield bits (d3dkmdt.h): DriverRotation
/// bit0, DriverScaling bit1, DriverCloning bit2, DriverColorConvert bit3,
/// DriverLinkedAdapaterOutput bit4, DriverRemoteDisplay bit5. Bit set
/// means the driver uses software/graphics-engine emulation; clear means
/// display-pipeline hardware does it directly.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_d3dkmdt_vidpn_hw_capability
pub const VIDPN_HW_CAP_DRIVER_ROTATION: u32 = 1 << 0;
pub const VIDPN_HW_CAP_DRIVER_SCALING: u32 = 1 << 1;
pub const VIDPN_HW_CAP_DRIVER_CLONING: u32 = 1 << 2;
pub const VIDPN_HW_CAP_DRIVER_COLOR_CONVERT: u32 = 1 << 3;
pub const VIDPN_HW_CAP_DRIVER_LINKED_ADAPTER_OUTPUT: u32 = 1 << 4;
pub const VIDPN_HW_CAP_DRIVER_REMOTE_DISPLAY: u32 = 1 << 5;

/// `DXGKARG_RECOMMENDFUNCTIONALVIDPN` (d3dkmddi.h) — NumberOfVidPnTargets,
/// pVidPnTargetPrioritizationVector, hRecommendedFunctionalVidPn,
/// RequestReason, pPrivateDriverData, PrivateDriverDataSize.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_recommendfunctionalvidpn
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgRecommendFunctionalVidPn {
    pub number_of_targets: u32,
    pub _pad0: u32,
    pub target_prioritization_vector: u64,
    pub recommended_vid_pn: u64,
    pub request_reason: u32,
    pub _pad1: u32,
    pub private_driver_data: u64,
    pub private_data_size: u32,
    pub _pad2: u32,
}

/// `DXGK_RECOMMENDFUNCTIONALVIDPN_REASON` values (d3dkmddi.h), in order:
/// UNINITIALIZED=0, HOTKEY=1, USERMODE=2, FIRMWARE=3.
pub const RECOMMEND_REASON_UNINITIALIZED: u32 = 0;
pub const RECOMMEND_REASON_HOTKEY: u32 = 1;
pub const RECOMMEND_REASON_USERMODE: u32 = 2;
pub const RECOMMEND_REASON_FIRMWARE: u32 = 3;

/// `DXGKARG_COMMITVIDPN` (d3dkmddi.h) — hFunctionalVidPn,
/// AffectedVidPnSourceId, MonitorConnectivityChecks, hPrimaryAllocation,
/// Flags (`DXGKARG_COMMITVIDPN_FLAGS`).
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_commitvidpn
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgCommitVidPn {
    pub functional_vid_pn: u64,
    pub affected_vid_pn_source_id: u32,
    pub monitor_connectivity_checks: u32,
    pub primary_allocation: u64,
    pub flags: u32,
    pub _pad0: u32,
}

/// `DXGKARG_COMMITVIDPN_FLAGS` bits (d3dkmddi.h): PathPowerTransition
/// bit0, PathPoweredOff bit1, Reserved rest zero.
pub const COMMITVIDPN_FLAG_PATH_POWER_TRANSITION: u32 = 1 << 0;
pub const COMMITVIDPN_FLAG_PATH_POWERED_OFF: u32 = 1 << 1;

/// `D3DKMDT_MONITOR_CONNECTIVITY_CHECKS` values (d3dkmdt.h), in enum
/// order: `D3DKMDT_MCC_UNINITIALIZED`=0, `D3DKMDT_MCC_IGNORE`=1,
/// `D3DKMDT_MCC_ENFORCE`=2. Carried in `DXGKARG_COMMITVIDPN`.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ne-d3dkmdt-_d3dkmdt_monitor_connectivity_checks
pub const MONITOR_CONNECTIVITY_CHECK_UNINITIALIZED: u32 = 0;
pub const MONITOR_CONNECTIVITY_CHECK_IGNORE: u32 = 1;
pub const MONITOR_CONNECTIVITY_CHECK_ENFORCE: u32 = 2;

/// `DXGK_CHILD_STATUS` (dispmprt.h) — Type, ChildUid, union at +0x08
/// (HotPlug.Connected BOOLEAN / Rotation.Angle UCHAR /
/// Miracast.Connected BOOLEAN + MiracastMonitorType). Mirrored as a
/// `u32` value word: every union member starts at offset 8.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/dispmprt/ns-dispmprt-_dxgk_child_status
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkChildStatus {
    pub r#type: u32,
    pub child_uid: u32,
    pub value: u32,
}

/// `DXGK_CHILD_STATUS_TYPE` values (dispmprt.h), in enum order:
/// StatusUninitialized=0, StatusConnection=1, StatusRotation=2,
/// StatusMiracastConnection=3.
pub const CHILD_STATUS_UNINITIALIZED: u32 = 0;
pub const CHILD_STATUS_CONNECTION: u32 = 1;
pub const CHILD_STATUS_ROTATION: u32 = 2;
pub const CHILD_STATUS_MIRACAST_CONNECTION: u32 = 3;

/// `DXGK_ADAPTER_PERFDATA` (d3dkmdt.h) fields in documented order:
/// MemoryFrequency, MaxMemoryFrequency, MaxMemoryFrequencyOC,
/// MemoryBandwidth, PCIEBandwidth (all `ULONGLONG`), FanRPM, Power,
/// Temperature (`ULONG`), PowerStateOverride (`UCHAR`).
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_adapter_perfdata
///
/// OPEN: the page shows no packing pragma or total size. Natural
/// alignment gives size 0x38 here; the repo's earlier WDK-header
/// measurement claimed `#pragma pack(1)` (0x35). Field offsets are
/// identical under both; total size is listed OPEN in
/// `docs/WDDM_ARG_LAYOUTS.md` and this struct asserts the natural
/// layout only.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkAdapterPerfData {
    pub memory_frequency: u64,
    pub max_memory_frequency: u64,
    pub max_memory_frequency_oc: u64,
    pub memory_bandwidth: u64,
    pub pcie_bandwidth: u64,
    pub fan_rpm: u32,
    pub power: u32,
    pub temperature: u32,
    pub power_state_override: u8,
    pub _pad: [u8; 3],
}

/// `DXGK_SEGMENTBANKPREFERENCE` (d3dkmddi.h) — bitfield word, in order:
/// Bank0 bits0..7 (7 bits), Direction0 bit7 (1), Bank1 bits8..15 (7),
/// Direction1 bit15 (1), Bank2 bits16..23 (7), Direction2 bit23 (1),
/// Bank3 bits24..31 (7), Direction3 bit31 (1); union `Value` word.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_segmentbankpreference
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkSegmentBankPreference {
    pub value: u32,
}

/// `DXGK_SEGMENTBANKPREFERENCE` field masks [D].
pub const SEGMENT_BANK0_MASK: u32 = 0x0000_007f;
pub const SEGMENT_BANK_DIRECTION0: u32 = 1 << 7;
pub const SEGMENT_BANK1_MASK: u32 = 0x0000_7f00;
pub const SEGMENT_BANK_DIRECTION1: u32 = 1 << 15;
pub const SEGMENT_BANK2_MASK: u32 = 0x007f_0000;
pub const SEGMENT_BANK_DIRECTION2: u32 = 1 << 23;
pub const SEGMENT_BANK3_MASK: u32 = 0x7f00_0000;
pub const SEGMENT_BANK_DIRECTION3: u32 = 1 << 31;

/// `DXGK_SEGMENTPREFERENCE` (d3dukmdt.h `D3DDDI_SEGMENTPREFERENCE`) —
/// bitfield word, in order: SegmentId0 bits0..5 (5), Direction0 bit5 (1),
/// SegmentId1 bits6..11 (5), Direction1 bit11 (1), SegmentId2 bits12..17
/// (5), Direction2 bit17 (1), SegmentId3 bits18..23 (5), Direction3
/// bit23 (1), SegmentId4 bits24..29 (5), Direction4 bit29 (1),
/// Reserved bits30..32 (2); union `Value` word.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dukmdt/ns-d3dukmdt-_d3dddi_segmentpreference
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkSegmentPreference {
    pub value: u32,
}

/// `DXGK_SEGMENTPREFERENCE` field masks [D].
pub const SEGMENT_PREFERENCE_ID0_MASK: u32 = 0x0000_001f;
pub const SEGMENT_PREFERENCE_DIRECTION0: u32 = 1 << 5;
pub const SEGMENT_PREFERENCE_ID1_MASK: u32 = 0x0000_07c0;
pub const SEGMENT_PREFERENCE_DIRECTION1: u32 = 1 << 11;
pub const SEGMENT_PREFERENCE_ID2_MASK: u32 = 0x0001_f000;
pub const SEGMENT_PREFERENCE_DIRECTION2: u32 = 1 << 17;
pub const SEGMENT_PREFERENCE_ID3_MASK: u32 = 0x007c_0000;
pub const SEGMENT_PREFERENCE_DIRECTION3: u32 = 1 << 23;
pub const SEGMENT_PREFERENCE_ID4_MASK: u32 = 0x1f00_0000;
pub const SEGMENT_PREFERENCE_DIRECTION4: u32 = 1 << 29;
pub const SEGMENT_PREFERENCE_RESERVED_MASK: u32 = 0xc000_0000;

/// `DXGK_ALLOCATIONINFO` (d3dkmddi.h) — pPrivateDriverData,
/// PrivateDriverDataSize, Alignment union word (alias struct
/// MinimumPageSize `UINT16` + RecommendedPageSize `UINT16` at the same
/// offset), Size, PitchAlignedSize (both `SIZE_T`), HintedBank,
/// PreferredSegment, SupportedReadSegmentSet/MmuSet union word,
/// SupportedWriteSegmentSet, EvictionSegmentSet,
/// MaximumRenamingListLength/PhysicalAdapterIndex union word,
/// hAllocation, Flags/FlagsWddm2 union word, pAllocationUsageHint,
/// AllocationPriority, Flags2 (`DXGK_ALLOCATIONINFOFLAGS2` word);
/// x64 size 88.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_allocationinfo
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkAllocationInfo {
    pub private_driver_data: u64,
    pub private_driver_data_size: u32,
    pub alignment: u32,
    pub size: u64,
    pub pitch_aligned_size: u64,
    pub hinted_bank: DxgkSegmentBankPreference,
    pub preferred_segment: DxgkSegmentPreference,
    pub supported_read_segment_set: u32,
    pub supported_write_segment_set: u32,
    pub eviction_segment_set: u32,
    pub maximum_renaming_list_length: u32,
    pub allocation: u64,
    pub flags: u32,
    pub _pad0: u32,
    pub allocation_usage_hint: u64,
    pub allocation_priority: u32,
    pub flags2: u32,
}

/// `DXGKARG_CREATEALLOCATION` (d3dkmddi.h) — pPrivateDriverData,
/// PrivateDriverDataSize, NumAllocations, pAllocationInfo (array of
/// `DXGK_ALLOCATIONINFO`, pinned above), hResource, Flags.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_createallocation
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgCreateAllocation {
    pub private_driver_data: u64,
    pub private_driver_data_size: u32,
    pub num_allocations: u32,
    pub allocation_info: u64,
    pub resource: u64,
    pub flags: u32,
    pub _pad0: u32,
}

/// `DXGKARG_DESTROYALLOCATION` (d3dkmddi.h) — NumAllocations,
/// pAllocationList, hResource, Flags.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_destroyallocation
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgDestroyAllocation {
    pub num_allocations: u32,
    pub _pad0: u32,
    pub allocation_list: u64,
    pub resource: u64,
    pub flags: u32,
    pub _pad1: u32,
}

/// `DXGKARG_BUILDPAGINGBUFFER` header (d3dkmddi.h) — pDmaBuffer, DmaSize,
/// pDmaBufferPrivateData, DmaBufferPrivateDataSize, Operation,
/// MultipassOffset, then the 256-byte operation union
/// (`Reserved[64]` member), hSystemContext, DmaBufferGpuVirtualAddress,
/// DmaBufferWriteOffset. Per-operation union members are documented on
/// the same page by reference to their own structs; their internal
/// layouts are OPEN here (opaque payload), only the header and total
/// size are pinned.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_buildpagingbuffer
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgBuildPagingBuffer {
    pub dma_buffer: u64,
    pub dma_size: u32,
    pub dma_buffer_private_data: u64,
    pub dma_buffer_private_data_size: u32,
    pub operation: u32,
    pub multipass_offset: u32,
    pub _pad0: u32,
    pub operation_union: [u8; 256],
    pub system_context: u64,
    pub dma_buffer_gpu_virtual_address: u64,
    pub dma_buffer_write_offset: u32,
    pub _pad1: u32,
}

/// `DXGKARG_SUBMITCOMMAND` (d3dkmddi.h) — hDevice/hContext union,
/// DmaBufferSegmentId, DmaBufferPhysicalAddress, DmaBufferSize,
/// submission offsets, private-data fields, SubmissionFenceId,
/// VidPnSourceId, FlipInterval, Flags, EngineOrdinal,
/// DmaBufferVirtualAddress, NodeOrdinal.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_submitcommand
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgSubmitCommand {
    pub device_or_context: u64,
    pub dma_buffer_segment_id: u32,
    pub _pad0: u32,
    pub dma_buffer_physical_address: u64,
    pub dma_buffer_size: u32,
    pub dma_buffer_submission_start_offset: u32,
    pub dma_buffer_submission_end_offset: u32,
    pub _pad1: u32,
    pub dma_buffer_private_data: u64,
    pub dma_buffer_private_data_size: u32,
    pub dma_buffer_private_data_start_offset: u32,
    pub dma_buffer_private_data_end_offset: u32,
    pub submission_fence_id: u32,
    pub vid_pn_source_id: u32,
    pub flip_interval: u32,
    pub flags: u32,
    pub engine_ordinal: u32,
    pub dma_buffer_virtual_address: u64,
    pub node_ordinal: u32,
    pub _pad2: u32,
}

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

/// `DXGKARG_DESCRIBEALLOCATION` (d3dkmddi.h) — hAllocation, Width,
/// Height, Format, MultisampleMethod (`D3DDDI_MULTISAMPLINGMETHOD`),
/// RefreshRate (`D3DDDI_RATIONAL`), PrivateDriverFormatAttribute,
/// Flags, Rotation.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_describeallocation
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgDescribeAllocation {
    pub allocation: u64,
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub multisample_method: D3dddiMultisamplingMethod,
    pub refresh_rate: D3dddiRational,
    pub private_driver_format_attribute: u32,
    pub flags: u32,
    pub rotation: u32,
}

/// `DXGK_OPENALLOCATIONINFO` (d3dkmddi.h) — hAllocation
/// (`D3DKMT_HANDLE`, carried as `u32` + pad per the repo kernel mirror;
/// every later offset is identical under either handle width),
/// pPrivateDriverData, PrivateDriverDataSize,
/// hDeviceSpecificAllocation; x64 size 32.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_openallocationinfo
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkOpenAllocationInfo {
    pub allocation: u32,
    pub _pad0: u32,
    pub private_driver_data: u64,
    pub private_driver_data_size: u32,
    pub _pad1: u32,
    pub device_specific_allocation: u64,
}

/// `DXGKARG_OPENALLOCATION` (d3dkmddi.h) — NumAllocations,
/// pOpenAllocation, pPrivateDriverData, PrivateDriverSize, Flags,
/// SubresourceIndex, SubresourceOffset, Pitch.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_openallocation
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgOpenAllocation {
    pub num_allocations: u32,
    pub _pad0: u32,
    pub open_allocation: u64,
    pub private_driver_data: u64,
    pub private_driver_size: u32,
    pub flags: u32,
    pub subresource_index: u32,
    pub _pad1: u32,
    pub subresource_offset: u64,
    pub pitch: u32,
    pub _pad2: u32,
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

/// `DXGKARG_CLOSEALLOCATION` (d3dkmddi.h) — NumAllocations,
/// pOpenHandleList.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_closeallocation
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgCloseAllocation {
    pub num_allocations: u32,
    pub _pad0: u32,
    pub open_handle_list: u64,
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

/// `DXGKARG_RENDER` (d3dkmddi.h) — pCommand, CommandLength,
/// pDmaBuffer, DmaSize, pDmaBufferPrivateData,
/// DmaBufferPrivateDataSize, pAllocationList, AllocationListSize,
/// pPatchLocationListIn, PatchLocationListInSize,
/// pPatchLocationListOut, PatchLocationListOutSize, MultipassOffset,
/// DmaBufferSegmentId, DmaBufferPhysicalAddress. Pointer fields
/// opaque `u64` per crate convention.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_render
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkArgRender {
    pub command: u64,
    pub command_length: u32,
    pub _pad0: u32,
    pub dma_buffer: u64,
    pub dma_size: u32,
    pub _pad1: u32,
    pub dma_buffer_private_data: u64,
    pub dma_buffer_private_data_size: u32,
    pub _pad2: u32,
    pub allocation_list: u64,
    pub allocation_list_size: u32,
    pub _pad3: u32,
    pub patch_location_list_in: u64,
    pub patch_location_list_in_size: u32,
    pub _pad4: u32,
    pub patch_location_list_out: u64,
    pub patch_location_list_out_size: u32,
    pub multipass_offset: u32,
    pub dma_buffer_segment_id: u32,
    pub _pad5: u32,
    pub dma_buffer_physical_address: u64,
}

// Compile-time layout proofs (x64, natural alignment).
const _: () = assert!(core::mem::size_of::<DxgkArgCreateAllocation>() == 40);
const _: () = assert!(core::mem::offset_of!(DxgkArgCreateAllocation, allocation_info) == 16);
const _: () = assert!(core::mem::size_of::<DxgkArgDestroyAllocation>() == 32);
const _: () = assert!(core::mem::offset_of!(DxgkArgDestroyAllocation, allocation_list) == 8);
const _: () = assert!(core::mem::size_of::<DxgkArgBuildPagingBuffer>() == 320);
const _: () = assert!(core::mem::offset_of!(DxgkArgBuildPagingBuffer, operation) == 28);
const _: () = assert!(core::mem::offset_of!(DxgkArgBuildPagingBuffer, operation_union) == 40);
const _: () = assert!(core::mem::offset_of!(DxgkArgBuildPagingBuffer, system_context) == 296);
const _: () = assert!(core::mem::size_of::<DxgkArgSubmitCommand>() == 96);
const _: () = assert!(core::mem::offset_of!(DxgkArgSubmitCommand, submission_fence_id) == 60);
const _: () = assert!(core::mem::offset_of!(DxgkArgSubmitCommand, node_ordinal) == 88);
const _: () = assert!(core::mem::offset_of!(DxgkArgCreateContext, context_info) == 36);
const _: () = assert!(core::mem::size_of::<DxgkArgCreateContext>() == 72);
const _: () = assert!(core::mem::size_of::<DxgkArgCreateDevice>() == 32);
const _: () = assert!(core::mem::offset_of!(DxgkArgCreateDevice, kmd_process) == 24);
const _: () = assert!(core::mem::size_of::<DxgkArgDescribeAllocation>() == 48);
const _: () = assert!(core::mem::offset_of!(DxgkArgDescribeAllocation, rotation) == 44);
const _: () = assert!(core::mem::size_of::<DxgkArgOpenAllocation>() == 56);
const _: () = assert!(core::mem::offset_of!(DxgkArgOpenAllocation, pitch) == 48);
const _: () = assert!(core::mem::size_of::<DxgkArgSetPalette>() == 24);
const _: () = assert!(core::mem::offset_of!(DxgkArgSetPalette, lookup_table) == 16);
const _: () = assert!(core::mem::size_of::<DxgkArgSetPointerPosition>() == 16);
const _: () = assert!(core::mem::offset_of!(DxgkArgSetPointerPosition, flags) == 12);
const _: () = assert!(core::mem::size_of::<DxgkArgSetPointerShape>() == 40);
const _: () = assert!(core::mem::offset_of!(DxgkArgSetPointerShape, pixels) == 24);
const _: () = assert!(core::mem::offset_of!(DxgkArgSetPointerShape, y_hot) == 36);
const _: () = assert!(core::mem::size_of::<DxgkArgQueryVidPnHwCapability>() == 24);
const _: () = assert!(core::mem::offset_of!(DxgkArgQueryVidPnHwCapability, vid_pn_hw_caps) == 16);
const _: () = assert!(core::mem::size_of::<DxgkArgRecommendFunctionalVidPn>() == 48);
const _: () = assert!(core::mem::offset_of!(DxgkArgRecommendFunctionalVidPn, request_reason) == 24);
const _: () = assert!(core::mem::size_of::<DxgkArgCommitVidPn>() == 32);
const _: () = assert!(core::mem::offset_of!(DxgkArgCommitVidPn, flags) == 24);
const _: () = assert!(core::mem::size_of::<DxgkChildStatus>() == 12);
const _: () = assert!(core::mem::size_of::<DxgkArgRecommendVidPnTopology>() == 24);
const _: () =
    assert!(core::mem::offset_of!(DxgkArgRecommendVidPnTopology, fallback_topology) == 16);
const _: () = assert!(core::mem::size_of::<DxgkArgCollectDbgInfo>() == 32);
const _: () = assert!(core::mem::offset_of!(DxgkArgCollectDbgInfo, buffer_size) == 16);
const _: () = assert!(core::mem::offset_of!(DxgkArgCollectDbgInfo, extension) == 24);
const _: () = assert!(core::mem::size_of::<DxgkArgQueryEngineStatus>() == 12);
const _: () = assert!(core::mem::offset_of!(DxgkArgQueryEngineStatus, engine_status) == 8);
const _: () = assert!(core::mem::size_of::<DxgkArgGetRootPageTableSize>() == 8);
const _: () =
    assert!(core::mem::offset_of!(DxgkArgGetRootPageTableSize, physical_adapter_index) == 4);
const _: () = assert!(core::mem::size_of::<DxgkArgCloseAllocation>() == 16);
const _: () = assert!(core::mem::offset_of!(DxgkArgCloseAllocation, open_handle_list) == 8);
const _: () = assert!(core::mem::size_of::<DxgkPreStartInfo>() == 8);
const _: () = assert!(core::mem::offset_of!(DxgkPreStartInfo, output) == 4);
const _: () = assert!(core::mem::size_of::<DxgkArgUpdateMonitorLinkInfo>() == 16);
const _: () = assert!(core::mem::offset_of!(DxgkArgUpdateMonitorLinkInfo, monitor_link_info) == 8);
const _: () = assert!(core::mem::size_of::<DxgkMonitorLinkInfo>() == 12);
const _: () = assert!(core::mem::offset_of!(DxgkMonitorLinkInfo, dithering_support) == 8);
const _: () = assert!(core::mem::size_of::<DxgkArgRender>() == 112);
const _: () = assert!(core::mem::offset_of!(DxgkArgRender, dma_buffer) == 16);
const _: () = assert!(core::mem::offset_of!(DxgkArgRender, dma_size) == 24);
const _: () = assert!(core::mem::offset_of!(DxgkArgRender, dma_buffer_physical_address) == 104);
const _: () = assert!(core::mem::size_of::<DxgkAdapterPerfData>() == 0x38);
const _: () = assert!(core::mem::offset_of!(DxgkAdapterPerfData, fan_rpm) == 0x28);
const _: () = assert!(core::mem::offset_of!(DxgkAdapterPerfData, power_state_override) == 0x34);
const _: () = assert!(core::mem::size_of::<D3dddiMultisamplingMethod>() == 8);
const _: () = assert!(core::mem::offset_of!(D3dddiMultisamplingMethod, num_quality_levels) == 4);
const _: () = assert!(core::mem::size_of::<D3dddiRational>() == 8);
const _: () = assert!(core::mem::offset_of!(D3dddiRational, denominator) == 4);
const _: () = assert!(core::mem::size_of::<DxgkContextInfoCaps>() == 4);
const _: () = assert!(core::mem::size_of::<DxgkContextInfo>() == 32);
const _: () = assert!(core::mem::offset_of!(DxgkContextInfo, caps) == 24);
const _: () = assert!(core::mem::offset_of!(DxgkContextInfo, paging_companion_node_id) == 28);
const _: () = assert!(core::mem::size_of::<DxgkSegmentBankPreference>() == 4);
const _: () = assert!(core::mem::size_of::<DxgkSegmentPreference>() == 4);
const _: () = assert!(core::mem::size_of::<DxgkAllocationInfo>() == 88);
const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, size) == 16);
const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, preferred_segment) == 36);
const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, supported_read_segment_set) == 40);
const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, allocation) == 56);
const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, flags) == 64);
const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, allocation_usage_hint) == 72);
const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, allocation_priority) == 80);
const _: () = assert!(core::mem::size_of::<DxgkOpenAllocationInfo>() == 32);
const _: () =
    assert!(core::mem::offset_of!(DxgkOpenAllocationInfo, device_specific_allocation) == 24);

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{offset_of, size_of};

    #[test]
    fn documented_arg_layouts() {
        // [D]/[V] Sizes and offsets exactly as documented on the cited pages.
        assert_eq!(size_of::<DxgkArgSetPalette>(), 24);
        assert_eq!(offset_of!(DxgkArgSetPalette, first_entry), 4);
        assert_eq!(offset_of!(DxgkArgSetPalette, num_entries), 8);
        assert_eq!(offset_of!(DxgkArgSetPalette, lookup_table), 16);

        assert_eq!(size_of::<DxgkArgSetPointerPosition>(), 16);
        assert_eq!(offset_of!(DxgkArgSetPointerPosition, x), 4);
        assert_eq!(offset_of!(DxgkArgSetPointerPosition, y), 8);
        assert_eq!(offset_of!(DxgkArgSetPointerPosition, flags), 12);

        assert_eq!(size_of::<DxgkArgSetPointerShape>(), 40);
        assert_eq!(offset_of!(DxgkArgSetPointerShape, width), 4);
        assert_eq!(offset_of!(DxgkArgSetPointerShape, vid_pn_source_id), 16);
        assert_eq!(offset_of!(DxgkArgSetPointerShape, x_hot), 32);

        assert_eq!(size_of::<DxgkArgQueryVidPnHwCapability>(), 24);
        assert_eq!(offset_of!(DxgkArgQueryVidPnHwCapability, source_id), 8);
        assert_eq!(offset_of!(DxgkArgQueryVidPnHwCapability, target_id), 12);

        assert_eq!(size_of::<DxgkArgQueryCurrentFence>(), 12);
        assert_eq!(offset_of!(DxgkArgQueryCurrentFence, current_fence), 0);
        assert_eq!(offset_of!(DxgkArgQueryCurrentFence, node_ordinal), 4);
        assert_eq!(offset_of!(DxgkArgQueryCurrentFence, engine_ordinal), 8);

        assert_eq!(size_of::<DxgkArgRecommendFunctionalVidPn>(), 48);
        assert_eq!(
            offset_of!(DxgkArgRecommendFunctionalVidPn, recommended_vid_pn),
            16
        );
        assert_eq!(
            offset_of!(DxgkArgRecommendFunctionalVidPn, private_data_size),
            40
        );

        assert_eq!(size_of::<DxgkArgCommitVidPn>(), 32);
        assert_eq!(offset_of!(DxgkArgCommitVidPn, affected_vid_pn_source_id), 8);
        assert_eq!(
            offset_of!(DxgkArgCommitVidPn, monitor_connectivity_checks),
            12
        );
        assert_eq!(offset_of!(DxgkArgCommitVidPn, primary_allocation), 16);

        assert_eq!(size_of::<DxgkChildStatus>(), 12);
        assert_eq!(offset_of!(DxgkChildStatus, value), 8);

        assert_eq!(size_of::<DxgkArgRecommendVidPnTopology>(), 24);
        assert_eq!(
            offset_of!(DxgkArgRecommendVidPnTopology, vid_pn_source_id),
            8
        );
        assert_eq!(
            offset_of!(DxgkArgRecommendVidPnTopology, request_reason),
            12
        );
        assert_eq!(
            offset_of!(DxgkArgRecommendVidPnTopology, fallback_topology),
            16
        );

        assert_eq!(size_of::<DxgkArgCollectDbgInfo>(), 32);
        assert_eq!(offset_of!(DxgkArgCollectDbgInfo, reason), 0);
        assert_eq!(offset_of!(DxgkArgCollectDbgInfo, buffer), 8);
        assert_eq!(offset_of!(DxgkArgCollectDbgInfo, buffer_size), 16);
        assert_eq!(offset_of!(DxgkArgCollectDbgInfo, extension), 24);

        assert_eq!(size_of::<DxgkArgQueryEngineStatus>(), 12);
        assert_eq!(offset_of!(DxgkArgQueryEngineStatus, node_ordinal), 0);
        assert_eq!(offset_of!(DxgkArgQueryEngineStatus, engine_ordinal), 4);
        assert_eq!(offset_of!(DxgkArgQueryEngineStatus, engine_status), 8);

        assert_eq!(size_of::<DxgkArgGetRootPageTableSize>(), 8);
        assert_eq!(offset_of!(DxgkArgGetRootPageTableSize, number_of_pte), 0);
        assert_eq!(
            offset_of!(DxgkArgGetRootPageTableSize, physical_adapter_index),
            4
        );

        assert_eq!(size_of::<DxgkArgCloseAllocation>(), 16);
        assert_eq!(offset_of!(DxgkArgCloseAllocation, num_allocations), 0);
        assert_eq!(offset_of!(DxgkArgCloseAllocation, open_handle_list), 8);

        assert_eq!(size_of::<DxgkPreStartInfo>(), 8);
        assert_eq!(offset_of!(DxgkPreStartInfo, input), 0);
        assert_eq!(offset_of!(DxgkPreStartInfo, output), 4);

        assert_eq!(size_of::<DxgkArgUpdateMonitorLinkInfo>(), 16);
        assert_eq!(
            offset_of!(DxgkArgUpdateMonitorLinkInfo, video_present_target_id),
            0
        );
        assert_eq!(
            offset_of!(DxgkArgUpdateMonitorLinkInfo, monitor_link_info),
            8
        );

        assert_eq!(size_of::<DxgkMonitorLinkInfo>(), 12);
        assert_eq!(offset_of!(DxgkMonitorLinkInfo, usage_hints), 0);
        assert_eq!(offset_of!(DxgkMonitorLinkInfo, capabilities), 4);
        assert_eq!(offset_of!(DxgkMonitorLinkInfo, dithering_support), 8);

        assert_eq!(size_of::<DxgkArgRender>(), 112);
        assert_eq!(offset_of!(DxgkArgRender, command), 0);
        assert_eq!(offset_of!(DxgkArgRender, command_length), 8);
        assert_eq!(offset_of!(DxgkArgRender, dma_buffer), 16);
        assert_eq!(offset_of!(DxgkArgRender, dma_size), 24);
        assert_eq!(offset_of!(DxgkArgRender, multipass_offset), 92);
        assert_eq!(offset_of!(DxgkArgRender, dma_buffer_segment_id), 96);
        assert_eq!(offset_of!(DxgkArgRender, dma_buffer_physical_address), 104);

        assert_eq!(size_of::<DxgkAdapterPerfData>(), 0x38);
        assert_eq!(offset_of!(DxgkAdapterPerfData, power), 0x2c);
        assert_eq!(offset_of!(DxgkAdapterPerfData, temperature), 0x30);

        assert_eq!(size_of::<D3dddiMultisamplingMethod>(), 8);
        assert_eq!(offset_of!(D3dddiMultisamplingMethod, num_samples), 0);
        assert_eq!(offset_of!(D3dddiMultisamplingMethod, num_quality_levels), 4);

        assert_eq!(size_of::<D3dddiRational>(), 8);
        assert_eq!(offset_of!(D3dddiRational, numerator), 0);
        assert_eq!(offset_of!(D3dddiRational, denominator), 4);

        assert_eq!(size_of::<DxgkContextInfoCaps>(), 4);
        assert_eq!(size_of::<DxgkContextInfo>(), 32);
        assert_eq!(offset_of!(DxgkContextInfo, dma_buffer_size), 0);
        assert_eq!(offset_of!(DxgkContextInfo, reserved), 20);
        assert_eq!(offset_of!(DxgkContextInfo, caps), 24);
        assert_eq!(offset_of!(DxgkContextInfo, paging_companion_node_id), 28);

        assert_eq!(size_of::<DxgkArgCreateContext>(), 72);
        assert_eq!(offset_of!(DxgkArgCreateContext, context_info), 36);
        assert_eq!(size_of::<DxgkArgDescribeAllocation>(), 48);
        assert_eq!(
            offset_of!(DxgkArgDescribeAllocation, multisample_method),
            20
        );
        assert_eq!(offset_of!(DxgkArgDescribeAllocation, refresh_rate), 28);

        assert_eq!(size_of::<DxgkSegmentBankPreference>(), 4);
        assert_eq!(size_of::<DxgkSegmentPreference>(), 4);

        assert_eq!(size_of::<DxgkAllocationInfo>(), 88);
        assert_eq!(offset_of!(DxgkAllocationInfo, private_driver_data), 0);
        assert_eq!(offset_of!(DxgkAllocationInfo, alignment), 12);
        assert_eq!(offset_of!(DxgkAllocationInfo, size), 16);
        assert_eq!(offset_of!(DxgkAllocationInfo, pitch_aligned_size), 24);
        assert_eq!(offset_of!(DxgkAllocationInfo, hinted_bank), 32);
        assert_eq!(offset_of!(DxgkAllocationInfo, preferred_segment), 36);
        assert_eq!(
            offset_of!(DxgkAllocationInfo, supported_read_segment_set),
            40
        );
        assert_eq!(
            offset_of!(DxgkAllocationInfo, supported_write_segment_set),
            44
        );
        assert_eq!(offset_of!(DxgkAllocationInfo, eviction_segment_set), 48);
        assert_eq!(
            offset_of!(DxgkAllocationInfo, maximum_renaming_list_length),
            52
        );
        assert_eq!(offset_of!(DxgkAllocationInfo, allocation), 56);
        assert_eq!(offset_of!(DxgkAllocationInfo, flags), 64);
        assert_eq!(offset_of!(DxgkAllocationInfo, allocation_usage_hint), 72);
        assert_eq!(offset_of!(DxgkAllocationInfo, allocation_priority), 80);
        assert_eq!(offset_of!(DxgkAllocationInfo, flags2), 84);

        assert_eq!(size_of::<DxgkOpenAllocationInfo>(), 32);
        assert_eq!(offset_of!(DxgkOpenAllocationInfo, allocation), 0);
        assert_eq!(offset_of!(DxgkOpenAllocationInfo, private_driver_data), 8);
        assert_eq!(
            offset_of!(DxgkOpenAllocationInfo, private_driver_data_size),
            16
        );
        assert_eq!(
            offset_of!(DxgkOpenAllocationInfo, device_specific_allocation),
            24
        );
    }

    #[test]
    fn documented_flag_and_enum_values() {
        // [D] Bit positions and enum ordinals as documented.
        assert_eq!(SETPOINTERPOSITION_FLAG_VISIBLE, 0x1);
        assert_eq!(SETPOINTERPOSITION_FLAG_PROCEDURAL, 0x2);
        assert_eq!(POINTER_FLAG_MONOCHROME, 0x1);
        assert_eq!(POINTER_FLAG_COLOR, 0x2);
        assert_eq!(POINTER_FLAG_MASKED_COLOR, 0x4);
        assert_eq!(VIDPN_HW_CAP_DRIVER_ROTATION, 1 << 0);
        assert_eq!(VIDPN_HW_CAP_DRIVER_REMOTE_DISPLAY, 1 << 5);
        assert_eq!(RECOMMEND_REASON_FIRMWARE, 3);
        assert_eq!(COMMITVIDPN_FLAG_PATH_POWERED_OFF, 0x2);
        assert_eq!(CHILD_STATUS_CONNECTION, 1);
        assert_eq!(CHILD_STATUS_MIRACAST_CONNECTION, 3);
        assert_eq!(ENGINESTATUS_RESPONSIVE, 0x1);
        assert_eq!(PRESTARTINFO_SUPPORT_PRESERVE_BOOT_DISPLAY, 0x1);
        assert_eq!(PRESTARTINFO_UEFI_FB_CPU_ACCESSIBLE, 0x2);
        assert_eq!(MONITOR_CONNECTIVITY_CHECK_UNINITIALIZED, 0);
        assert_eq!(MONITOR_CONNECTIVITY_CHECK_IGNORE, 1);
        assert_eq!(MONITOR_CONNECTIVITY_CHECK_ENFORCE, 2);
        assert_eq!(CONTEXTINFO_CAPS_NO_PATCHING_REQUIRED, 0x1);
        assert_eq!(CONTEXTINFO_CAPS_DRIVER_MANAGES_RESIDENCY, 0x2);
        assert_eq!(CONTEXTINFO_CAPS_USE_IO_MMU, 0x4);
        assert_eq!(SEGMENT_BANK0_MASK, 0x0000_007f);
        assert_eq!(SEGMENT_BANK_DIRECTION1, 1 << 15);
        assert_eq!(SEGMENT_BANK3_MASK, 0x7f00_0000);
        assert_eq!(SEGMENT_BANK_DIRECTION3, 1 << 31);
        assert_eq!(SEGMENT_PREFERENCE_ID0_MASK, 0x1f);
        assert_eq!(SEGMENT_PREFERENCE_DIRECTION2, 1 << 17);
        assert_eq!(SEGMENT_PREFERENCE_ID4_MASK, 0x1f00_0000);
        assert_eq!(SEGMENT_PREFERENCE_RESERVED_MASK, 0xc000_0000);
    }
}
