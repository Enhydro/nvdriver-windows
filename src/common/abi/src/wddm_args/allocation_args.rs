use super::context_args::{D3dddiMultisamplingMethod, D3dddiRational};
use super::display_args::{DxgkSegmentBankPreference, DxgkSegmentPreference};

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
