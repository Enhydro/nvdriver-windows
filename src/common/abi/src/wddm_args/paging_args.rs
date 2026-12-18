/// `DXGK_BUILDPAGINGBUFFER_OPERATION` values (d3dkmddi.h), in enum
/// order [D].
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ne-d3dkmddi-_dxgk_buildpagingbuffer_operation
pub const BUILD_PAGING_OPERATION_TRANSFER: u32 = 0;

pub const BUILD_PAGING_OPERATION_FILL: u32 = 1;

pub const BUILD_PAGING_OPERATION_DISCARD_CONTENT: u32 = 2;

pub const BUILD_PAGING_OPERATION_READ_PHYSICAL: u32 = 3;

pub const BUILD_PAGING_OPERATION_WRITE_PHYSICAL: u32 = 4;

pub const BUILD_PAGING_OPERATION_MAP_APERTURE_SEGMENT: u32 = 5;

pub const BUILD_PAGING_OPERATION_UNMAP_APERTURE_SEGMENT: u32 = 6;

pub const BUILD_PAGING_OPERATION_SPECIAL_LOCK_TRANSFER: u32 = 7;

pub const BUILD_PAGING_OPERATION_VIRTUAL_TRANSFER: u32 = 8;

pub const BUILD_PAGING_OPERATION_VIRTUAL_FILL: u32 = 9;

pub const BUILD_PAGING_OPERATION_INIT_CONTEXT_RESOURCE: u32 = 10;

pub const BUILD_PAGING_OPERATION_UPDATE_PAGE_TABLE: u32 = 11;

pub const BUILD_PAGING_OPERATION_FLUSH_TLB: u32 = 12;

pub const BUILD_PAGING_OPERATION_UPDATE_CONTEXT_ALLOCATION: u32 = 13;

pub const BUILD_PAGING_OPERATION_COPY_PAGE_TABLE_ENTRIES: u32 = 14;

pub const BUILD_PAGING_OPERATION_NOTIFY_RESIDENCY: u32 = 15;

pub const BUILD_PAGING_OPERATION_SIGNAL_MONITORED_FENCE: u32 = 16;

pub const BUILD_PAGING_OPERATION_MAP_APERTURE_SEGMENT2: u32 = 17;

pub const BUILD_PAGING_OPERATION_NOTIFY_FENCE_RESIDENCY: u32 = 18;

pub const BUILD_PAGING_OPERATION_MAP_MMU: u32 = 19;

pub const BUILD_PAGING_OPERATION_UNMAP_MMU: u32 = 20;

pub const BUILD_PAGING_OPERATION_NOTIFY_RESIDENCY2: u32 = 21;

pub const BUILD_PAGING_OPERATION_RESERVED22: u32 = 22;

pub const BUILD_PAGING_OPERATION_TRANSFER2: u32 = 23;

pub const BUILD_PAGING_OPERATION_FILL2: u32 = 24;

pub const BUILD_PAGING_OPERATION_DISCARD_CONTENT2: u32 = 25;

/// `D3DGPU_PHYSICAL_ADDRESS` (d3dukmdt.h) — SegmentId, Padding
/// (both `UINT`), SegmentOffset (`UINT64`); x64 size 16.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dukmdt/ns-d3dukmdt-_d3dgpu_physical_address
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct D3dgpuPhysicalAddress {
    pub segment_id: u32,
    pub padding: u32,
    pub segment_offset: u64,
}

/// `DXGK_PAGETABLEUPDATEADDRESS` (d3dkmddi.h) — union word pair:
/// `CpuVirtual`/`GpuVirtual` occupy word 0, `GpuPhysical`
/// (`D3DGPU_PHYSICAL_ADDRESS`, pinned above) occupies both words
/// (SegmentId in the low half of word 0, SegmentOffset in word 1);
/// x64 size 16.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_pagetableupdateaddress
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkPageTableUpdateAddress {
    pub words: [u64; 2],
}

/// `DXGK_ADL_FLAGS` (d3dkmddi.h) — bitfield word: Contiguous bit0
/// (1 bit), Reserved bits1..32 (31 bits); union `Value` word.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-dxgk_adl_flags
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkAdlFlags {
    pub value: u32,
}

/// `DXGK_ADL_FLAGS` Contiguous bit [D].
pub const ADL_FLAG_CONTIGUOUS: u32 = 1 << 0;

/// `DXGK_ADL` (d3dkmddi.h) — PageCount (`UINT32`), Flags
/// (`DXGK_ADL_FLAGS`), then the union word: BasePageNumber
/// (`DXGK_PAGE_NUMBER`, documented same size as `PFN_NUMBER` =
/// `ULONG_PTR`) or Pages pointer. x64 size 16.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-dxgk_adl
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkAdl {
    pub page_count: u32,
    pub flags: DxgkAdlFlags,
    pub base_page_number_or_pages: u64,
}

/// Inline Source/Destination segment reference inside the
/// `DXGKARG_BUILDPAGINGBUFFER` operation union (d3dkmddi.h) —
/// SegmentId (`UINT`), then the union word SegmentAddress
/// (`LARGE_INTEGER`) / pMdl (pointer); x64 size 16. Same layout for
/// Fill.Destination (plain SegmentAddress, no union).
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_buildpagingbuffer
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferSegmentRef {
    pub segment_id: u32,
    pub _pad0: u32,
    pub segment_address_or_mdl: u64,
}

/// Inline InitContextResource.Destination (d3dkmddi.h) — SegmentId,
/// SegmentAddress/pMdl union word, VirtualAddress (`PVOID`),
/// GpuVirtualAddress; x64 size 32.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_buildpagingbuffer
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferInitDestination {
    pub segment_id: u32,
    pub _pad0: u32,
    pub segment_address_or_mdl: u64,
    pub virtual_address: u64,
    pub gpu_virtual_address: u64,
}

/// Inline `Transfer` member of the `DXGKARG_BUILDPAGINGBUFFER`
/// operation union (d3dkmddi.h) — hAllocation, TransferOffset,
/// TransferSize (`SIZE_T`), Source, Destination, Flags
/// (`DXGK_TRANSFERFLAGS` word), MdlOffset; x64 size 64.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_buildpagingbuffer
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferTransfer {
    pub allocation: u64,
    pub transfer_offset: u32,
    pub _pad0: u32,
    pub transfer_size: u64,
    pub source: DxgkBuildPagingBufferSegmentRef,
    pub destination: DxgkBuildPagingBufferSegmentRef,
    pub flags: u32,
    pub mdl_offset: u32,
}

/// Inline `Fill` member (d3dkmddi.h) — hAllocation, FillSize
/// (`SIZE_T`), FillPattern, Destination; x64 size 40.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_buildpagingbuffer
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferFill {
    pub allocation: u64,
    pub fill_size: u64,
    pub fill_pattern: u32,
    pub _pad0: u32,
    pub destination: DxgkBuildPagingBufferSegmentRef,
}

/// Inline `DiscardContent` member (d3dkmddi.h) — hAllocation, Flags
/// (`DXGK_DISCARDCONTENTFLAGS` word), SegmentId, SegmentAddress
/// (`PHYSICAL_ADDRESS`); x64 size 24.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_buildpagingbuffer
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferDiscardContent {
    pub allocation: u64,
    pub flags: u32,
    pub segment_id: u32,
    pub segment_address: u64,
}

/// Inline `ReadPhysical` member (d3dkmddi.h) — SegmentId,
/// PhysicalAddress (`PHYSICAL_ADDRESS`); x64 size 16.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_buildpagingbuffer
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferReadPhysical {
    pub segment_id: u32,
    pub _pad0: u32,
    pub physical_address: u64,
}

/// Inline `WritePhysical` member (d3dkmddi.h) — SegmentId,
/// PhysicalAddress (`PHYSICAL_ADDRESS`); x64 size 16.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_buildpagingbuffer
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferWritePhysical {
    pub segment_id: u32,
    pub _pad0: u32,
    pub physical_address: u64,
}

/// Inline `MapApertureSegment` member (d3dkmddi.h) — hDevice,
/// hAllocation, SegmentId, OffsetInPages, NumberOfPages (both
/// `SIZE_T`), pMdl, Flags (`DXGK_MAPAPERTUREFLAGS` word), MdlOffset
/// (`ULONG`); x64 size 56.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_buildpagingbuffer
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferMapApertureSegment {
    pub device: u64,
    pub allocation: u64,
    pub segment_id: u32,
    pub _pad0: u32,
    pub offset_in_pages: u64,
    pub number_of_pages: u64,
    pub mdl: u64,
    pub flags: u32,
    pub mdl_offset: u32,
}

/// Inline `UnmapApertureSegment` member (d3dkmddi.h) — hDevice,
/// hAllocation, SegmentId, OffsetInPages, NumberOfPages (both
/// `SIZE_T`), DummyPage (`PHYSICAL_ADDRESS`); x64 size 48.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_buildpagingbuffer
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferUnmapApertureSegment {
    pub device: u64,
    pub allocation: u64,
    pub segment_id: u32,
    pub _pad0: u32,
    pub offset_in_pages: u64,
    pub number_of_pages: u64,
    pub dummy_page: u64,
}

/// Inline `SpecialLockTransfer` member (d3dkmddi.h) — as `Transfer`
/// plus SwizzlingRangeId, SwizzlingRangeData after Flags; x64 size 72.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_buildpagingbuffer
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferSpecialLockTransfer {
    pub allocation: u64,
    pub transfer_offset: u32,
    pub _pad0: u32,
    pub transfer_size: u64,
    pub source: DxgkBuildPagingBufferSegmentRef,
    pub destination: DxgkBuildPagingBufferSegmentRef,
    pub flags: u32,
    pub swizzling_range_id: u32,
    pub swizzling_range_data: u32,
    pub _pad1: u32,
}

/// Inline `InitContextResource` member (d3dkmddi.h) — hAllocation,
/// Destination (`DxgkBuildPagingBufferInitDestination`); x64 size 40.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_buildpagingbuffer
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferInitContextResource {
    pub allocation: u64,
    pub destination: DxgkBuildPagingBufferInitDestination,
}

/// Inline `MapApertureSegment2` member (d3dkmddi.h) — hDevice,
/// hAllocation, SegmentId, OffsetInPages, NumberOfPages (both
/// `SIZE_T`), Adl (`DXGK_ADL`), Flags (`DXGK_MAPAPERTUREFLAGS` word),
/// AdlOffset (`ULONG`), CpuVisibleAddress (`PVOID`); x64 size 72.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_buildpagingbuffer
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferMapApertureSegment2 {
    pub device: u64,
    pub allocation: u64,
    pub segment_id: u32,
    pub _pad0: u32,
    pub offset_in_pages: u64,
    pub number_of_pages: u64,
    pub adl: DxgkAdl,
    pub flags: u32,
    pub adl_offset: u32,
    pub cpu_visible_address: u64,
}

/// `DXGK_BUILDPAGINGBUFFER_TRANSFERVIRTUAL` (d3dkmddi.h) —
/// hAllocation, AllocationOffsetInBytes, TransferSizeInBytes (both
/// `UINT64`), SourceVirtualAddress, DestinationVirtualAddress,
/// SourcePageTable (all `D3DGPU_VIRTUAL_ADDRESS`), TransferDirection
/// (`DXGK_MEMORY_TRANSFER_DIRECTION` word), Flags
/// (`DXGK_TRANSFERVIRTUALFLAGS` word), DestinationPageTable;
/// x64 size 64.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_buildpagingbuffer_transfervirtual
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferTransferVirtual {
    pub allocation: u64,
    pub allocation_offset_in_bytes: u64,
    pub transfer_size_in_bytes: u64,
    pub source_virtual_address: u64,
    pub destination_virtual_address: u64,
    pub source_page_table: u64,
    pub transfer_direction: u32,
    pub flags: u32,
    pub destination_page_table: u64,
}

/// `DXGK_BUILDPAGINGBUFFER_FILLVIRTUAL` (d3dkmddi.h) — hAllocation,
/// AllocationOffsetInBytes, FillSizeInBytes (both `UINT64`),
/// FillPattern (`UINT`), DestinationVirtualAddress; x64 size 40.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_buildpagingbuffer_fillvirtual
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferFillVirtual {
    pub allocation: u64,
    pub allocation_offset_in_bytes: u64,
    pub fill_size_in_bytes: u64,
    pub fill_pattern: u32,
    pub _pad0: u32,
    pub destination_virtual_address: u64,
}

/// `DXGK_BUILDPAGINGBUFFER_UPDATEPAGETABLE` (d3dkmddi.h) —
/// PageTableLevel, hAllocation, PageTableAddress
/// (`DXGK_PAGETABLEUPDATEADDRESS`), pPageTableEntries,
/// StartIndex, NumPageTableEntries, Reserved0, Flags
/// (`DXGK_UPDATEPAGETABLEFLAGS` word), DriverProtection,
/// AllocationOffsetInBytes (both `UINT64`), hProcess, UpdateMode
/// (`DXGK_PAGETABLEUPDATEMODE` word), pPageTableEntries64KB,
/// FirstPteVirtualAddress; x64 size 104.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_buildpagingbuffer_updatepagetable
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferUpdatePageTable {
    pub page_table_level: u32,
    pub _pad0: u32,
    pub allocation: u64,
    pub page_table_address: DxgkPageTableUpdateAddress,
    pub page_table_entries: u64,
    pub start_index: u32,
    pub num_page_table_entries: u32,
    pub reserved0: u32,
    pub flags: u32,
    pub driver_protection: u64,
    pub allocation_offset_in_bytes: u64,
    pub process: u64,
    pub update_mode: u32,
    pub _pad1: u32,
    pub page_table_entries_64kb: u64,
    pub first_pte_virtual_address: u64,
}

/// `DXGK_BUILDPAGINGBUFFER_FLUSHTLB` (d3dkmddi.h) —
/// RootPageTableAddress (`D3DGPU_PHYSICAL_ADDRESS`), hProcess,
/// StartVirtualAddress, EndVirtualAddress; x64 size 40.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_buildpagingbuffer_flushtlb
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferFlushTlb {
    pub root_page_table_address: D3dgpuPhysicalAddress,
    pub process: u64,
    pub start_virtual_address: u64,
    pub end_virtual_address: u64,
}

/// `DXGK_BUILDPAGINGBUFFER_COPY_RANGE` (d3dkmddi.h) —
/// NumPageTableEntries, SrcPageTableAddress, DstPageTableAddress,
/// SrcStartPteIndex, DstStartPteIndex; x64 size 32.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_buildpagingbuffer_copy_range
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferCopyRange {
    pub num_page_table_entries: u32,
    pub _pad0: u32,
    pub src_page_table_address: u64,
    pub dst_page_table_address: u64,
    pub src_start_pte_index: u32,
    pub dst_start_pte_index: u32,
}

/// `DXGK_BUILDPAGINGBUFFER_COPYPAGETABLEENTRIES` (d3dkmddi.h) —
/// NumRanges, pRanges (`DXGK_BUILDPAGINGBUFFER_COPY_RANGE` array);
/// x64 size 16.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_buildpagingbuffer_copypagetableentries
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferCopyPageTableEntries {
    pub num_ranges: u32,
    pub _pad0: u32,
    pub ranges: u64,
}

/// `DXGK_BUILDPAGINGBUFFER_UPDATECONTEXTALLOCATION` (d3dkmddi.h) —
/// ContextAllocation (`D3DGPU_VIRTUAL_ADDRESS`),
/// ContextAllocationSize (`UINT64`), pDriverPrivateData,
/// DriverPrivateDataSize; x64 size 32.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_buildpagingbuffer_updatecontextallocation
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferUpdateContextAllocation {
    pub context_allocation: u64,
    pub context_allocation_size: u64,
    pub driver_private_data: u64,
    pub driver_private_data_size: u32,
    pub _pad0: u32,
}

/// `DXGK_BUILDPAGINGBUFFER_NOTIFYRESIDENCY` (d3dkmddi.h) —
/// hAllocation, PhysicalAddress (`D3DGPU_PHYSICAL_ADDRESS`), then a
/// `UINT` bitfield word: Resident bit0 (1 bit), Reserved bits1..32
/// (31 bits); x64 size 32.
/// Learn: https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_buildpagingbuffer_notifyresidency
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DxgkBuildPagingBufferNotifyResidency {
    pub allocation: u64,
    pub physical_address: D3dgpuPhysicalAddress,
    pub resident: u32,
    pub _pad0: u32,
}

/// `DXGK_BUILDPAGINGBUFFER_NOTIFYRESIDENCY` Resident bit [D].
pub const NOTIFYRESIDENCY_RESIDENT: u32 = 1 << 0;

/// `DXGKARG_BUILDPAGINGBUFFER` header (d3dkmddi.h) — pDmaBuffer, DmaSize,
/// pDmaBufferPrivateData, DmaBufferPrivateDataSize, Operation,
/// MultipassOffset, then the 256-byte operation union
/// (`Reserved[64]` member), hSystemContext, DmaBufferGpuVirtualAddress,
/// DmaBufferWriteOffset. The union members pinned by public pages are
/// mirrored above (inline Transfer/Fill/DiscardContent/ReadPhysical/
/// WritePhysical/MapApertureSegment/UnmapApertureSegment/
/// SpecialLockTransfer/InitContextResource/MapApertureSegment2 and
/// named TransferVirtual/FillVirtual/UpdatePageTable/FlushTlb/
/// CopyPageTableEntries/UpdateContextAllocation/NotifyResidency);
/// SignalMonitoredFence/NotifyFenceResidency/MmapMmu/UnmapMmu/
/// NotifyResidency2/Transfer2/Fill2/DiscardContent2 have no field
/// layout on any public page found (rechecked 2026-12-14: guessed
/// per-type slugs 404; site search returns only this parent page and
/// the operation-enum page) and stay UNDERIVABLE in the opaque
/// `operation_union` payload (see `docs/WDDM_ARG_LAYOUTS.md`).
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
