/// `DISPLAY_ADAPTER_HW_ID` (video.h): the `DeviceUid` value that targets
/// the display adapter itself in `DxgkDdiSetPowerState` and
/// `QUERY_INTERFACE` rather than a child device. Microsoft Learn
/// (`DXGKDDI_SET_POWER_STATE`, `QUERY_INTERFACE`) cites the `video.h`
/// macro and its `0xFFFFFFFF` value is defined in the public WDK
/// `video.h` header.
pub const DISPLAY_ADAPTER_HW_ID: u32 = 0xFFFF_FFFF;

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

/// `DXGK_SETPOINTERPOSITIONFLAGS` Reserved mask (d3dkmddi.h): bits
/// 2..32; the page states Reserved "should be set to zero" (the
/// remaining 30 bits of `Value`). No further bits are documented.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_setpointerpositionflags
pub const SETPOINTERPOSITION_FLAG_RESERVED_MASK: u32 = 0xFFFF_FFFC;

/// `DXGK_SETPOINTERPOSITIONFLAGS` (d3dkmddi.h) — union word:
/// Visible bit0 (1 bit), Procedural bit1 (1 bit), Reserved bits2..32
/// (30 bits, must be zero); x64 size 4.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkSetPointerPositionFlags {
    pub value: u32,
}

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

/// `DXGK_POINTERFLAGS` Reserved mask (d3dkmddi.h): bits 3..32; the
/// page states Reserved "should be set to zero" (the remaining 29
/// bits of `Value`). No semantics beyond the three documented bits
/// are documented.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_pointerflags
pub const POINTER_FLAG_RESERVED_MASK: u32 = 0xFFFF_FFF8;

/// `DXGK_POINTERFLAGS` (d3dkmddi.h) — union word: Monochrome bit0
/// (1 bit), Color bit1 (1 bit), MaskedColor bit2 (1 bit), Reserved
/// bits3..32 (29 bits, must be zero); x64 size 4.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkPointerFlags {
    pub value: u32,
}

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

/// `D3DKMDT_VIDPN_HW_CAPABILITY` Reserved mask (d3dkmdt.h): bits
/// 6..32 (26 bits). The page states the driver "must set this value
/// to 0". Whether dxgkrnl zero-initializes the incoming word before
/// the call is not stated on any page read (UNDERIVABLE, behavioral);
/// the kernel handler writes the word explicitly.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_d3dkmdt_vidpn_hw_capability
pub const VIDPN_HW_CAP_RESERVED_MASK: u32 = 0xFFFF_FFC0;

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
/// UNDERIVABLE total size: the page shows no packing pragma or total
/// size, so the total cannot be derived from the Learn page alone —
/// natural alignment gives 0x38 (asserted here for this mirror) while
/// the repo handler's earlier WDK-header measurement claimed
/// `#pragma pack(1)` (0x35; not a Learn struct page). Field offsets
/// through PowerStateOverride at 0x34 are identical under both; the
/// total size is listed UNDERIVABLE in `docs/WDDM_ARG_LAYOUTS.md`.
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

/// `DXGK_QUERYADAPTERINFOTYPE` documented endpoints relevant to the
/// MPO-capability question (d3dkmddi.h): the page enumerates values
/// 0..=48 (value 32 skipped, unnamed) with no MPO-specific member;
/// the closest documented entries are `DXGKQAITYPE_SCANOUT_CAPS`=33
/// and the perf-data family (24/25/26, mirrored as
/// `QueryAdapterInfoType` in `wddm.rs`). An MPO query type is
/// therefore UNDERIVABLE from the public enumeration — no value is
/// invented here.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ne-d3dkmddi-_dxgk_queryadapterinfotype
pub const QUERYADAPTERINFOTYPE_SCANOUT_CAPS: u32 = 33;

/// `DXGKQAITYPE_PAGINGPROCESSGPUVASIZE`=48, the last documented value.
pub const QUERYADAPTERINFOTYPE_PAGINGPROCESSGPUVASIZE: u32 = 48;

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

/// `DXGK_NODE_PERFDATA` — Frequency, MaxFrequency, MaxFrequencyOC
/// (`ULONGLONG`, Hz); Voltage, VoltageMax, VoltageMaxOC (`ULONG`, mV);
/// MaxTransitionLatency (`ULONGLONG`, unit unstated on the page).
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_node_perfdata
///
/// Natural alignment gives size 0x30 with `MaxTransitionLatency` at
/// +0x28 (3x8 + 3x4, pad to 8, +8); asserted below.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkNodePerfData {
    pub frequency: u64,
    pub max_frequency: u64,
    pub max_frequency_oc: u64,
    pub voltage: u32,
    pub voltage_max: u32,
    pub voltage_max_oc: u32,
    pub _pad: u32,
    pub max_transition_latency: u64,
}
