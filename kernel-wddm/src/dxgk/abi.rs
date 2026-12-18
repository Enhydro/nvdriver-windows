//! WDDM ABI mirror structs and compile-time layout proofs for the kernel miniport.
//!
//! Moved from `dxgk.rs`; the facade re-exports preserve existing `crate::dxgk::*` paths.

use crate::dxgk::DxgkInterface;
use crate::nt::{CmResourceList, DeviceObject, NtStatusRaw, Pvoid, UnicodeString};
use core::mem::{offset_of, size_of};
use nv_win_abi::wddm::DRIVER_INITIALIZATION_DATA_SIZE_WDDM3_3;

/// WDK `DXGK_DEVICE_INFO` (`0x50` B) returned by `DxgkCbGetDeviceInformation` (`DXGKRNL_INTERFACE+0x18`).
#[repr(C)]
pub struct DxgkDeviceInfo {
    pub miniport_device_context: Pvoid,
    pub physical_device_object: *mut DeviceObject,
    pub device_registry_path: UnicodeString,
    pub translated_resource_list: *const CmResourceList,
    pub system_memory_size: u64,
    pub highest_physical_address: u64,
    pub agp_aperture_base: u64,
    pub agp_aperture_size: usize,
    pub docking_state: u32,
    pub _pad: u32,
}

/// Subset of WDDM `DXGK_START_INFO` handed to `DxgkDdiStartDevice`.
#[repr(C)]
pub struct DxgkStartInfo {
    pub required_dma_queue_entry: u32,
    pub adapter_guid: [u8; 16],
    pub adapter_luid_low: u32,
    pub adapter_luid_high: i32,
    pub flags: u32,
}

/// Exact WDDM `DXGKARG_ESCAPE` layout verified against `nvlddmkm.sys` (`0x140e4d14d..0x140e4d170`).
#[repr(C)]
pub struct DxgkArgEscape {
    pub h_device: Pvoid,
    pub flags: u32,
    pub _pad0: u32,
    pub private_driver_data: Pvoid,
    pub private_driver_data_size: u32,
    pub _pad1: u32,
    pub h_context: Pvoid,
}

/// Exact WDDM `DXGKARG_QUERYADAPTERINFO` layout verified against `nvlddmkm.sys` (`0x141890de8..0x141890f85`).
#[repr(C)]
pub struct DxgkArgQueryAdapterInfo {
    pub r#type: u32,
    pub _pad0: u32,
    pub input_data: Pvoid,
    pub input_data_size: u32,
    pub _pad1: u32,
    pub output_data: Pvoid,
    pub output_data_size: u32,
    pub flags: u32,
    pub h_kmd_process_handle: Pvoid,
}

/// WDDM `DXGKARG_CREATEDEVICE` (`+0x00`: `hDevice` in/out, `+0x08`: `Flags`).
#[repr(C)]
pub struct DxgkArgCreateDevice {
    pub h_device: Pvoid,
    pub flags: u32,
    pub _pad: u32,
}

/// Exact WDK `DXGK_CONTEXTINFO` (`0x20` B, 4-byte aligned, starts at `+0x24` inside `DXGKARG_CREATECONTEXT`).
#[repr(C)]
pub struct DxgkContextInfo {
    pub dma_buffer_size: u32,
    pub dma_buffer_segment_set: u32,
    pub dma_buffer_private_data_size: u32,
    pub allocation_list_size: u32,
    pub patch_location_list_size: u32,
    pub reserved: u32,
    pub caps: u32,
    pub paging_companion_node_id: u32,
}

/// Exact WDK `DXGKARG_CREATECONTEXT` (`+0x00`: `hContext` in/out, `+0x08`: `NodeOrdinal`,
/// `+0x0c`: `EngineAffinity`, `+0x10`: `Flags`, `+0x18`: `pPrivateDriverData`,
/// `+0x20`: `PrivateDriverDataSize`, `+0x24`: `ContextInfo`).
#[repr(C)]
pub struct DxgkArgCreateContext {
    pub h_context: Pvoid,
    pub node_ordinal: u32,
    pub engine_affinity: u32,
    pub flags: u32,
    pub _pad: u32,
    pub private_driver_data: Pvoid,
    pub private_driver_data_size: u32,
    pub context_info: DxgkContextInfo,
    pub _pad_tail: u32,
}

const _: () = assert!(core::mem::offset_of!(DxgkArgCreateContext, private_driver_data) == 0x18);
const _: () =
    assert!(core::mem::offset_of!(DxgkArgCreateContext, private_driver_data_size) == 0x20);
const _: () = assert!(core::mem::offset_of!(DxgkArgCreateContext, context_info) == 0x24);
const _: () = assert!(size_of::<DxgkContextInfo>() == 0x20);
const _: () = assert!(size_of::<DxgkArgCreateContext>() == 0x48);

/// Exact x64 WDK `DXGKARG_SUBMITCOMMAND` (`d3dkmddi.h`, `0x60` B).
#[repr(C)]
pub struct DxgkArgSubmitCommand {
    pub h_context: Pvoid,
    pub dma_buffer_segment_id: u32,
    pub _pad0: u32,
    pub dma_buffer_physical_address: u64,
    pub dma_buffer_size: u32,
    pub dma_buffer_submission_start_offset: u32,
    pub dma_buffer_submission_end_offset: u32,
    pub _pad1: u32,
    pub dma_buffer_private_data: Pvoid,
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

const _: () = assert!(offset_of!(DxgkArgSubmitCommand, dma_buffer_physical_address) == 0x10);
const _: () = assert!(offset_of!(DxgkArgSubmitCommand, dma_buffer_size) == 0x18);
const _: () = assert!(offset_of!(DxgkArgSubmitCommand, submission_fence_id) == 0x3c);
const _: () = assert!(offset_of!(DxgkArgSubmitCommand, engine_ordinal) == 0x4c);
const _: () = assert!(offset_of!(DxgkArgSubmitCommand, dma_buffer_virtual_address) == 0x50);
const _: () = assert!(offset_of!(DxgkArgSubmitCommand, node_ordinal) == 0x58);

/// Exact x64 WDK `DXGKARG_SUBMITCOMMANDVIRTUAL` (`d3dkmddi.h:5344`, `0x40` B).
#[repr(C)]
pub struct DxgkArgSubmitCommandVirtual {
    pub h_context: Pvoid,
    pub dma_buffer_virtual_address: u64,
    pub dma_buffer_size: u32,
    pub _pad0: u32,
    pub dma_buffer_private_data: Pvoid,
    pub dma_buffer_private_data_size: u32,
    pub dma_buffer_umd_private_data_size: u32,
    pub submission_fence_id: u32,
    pub vid_pn_source_id: u32,
    pub flip_interval: u32,
    pub flags: u32,
    pub engine_ordinal: u32,
    pub node_ordinal: u32,
}

const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, dma_buffer_private_data) == 0x18);
const _: () =
    assert!(offset_of!(DxgkArgSubmitCommandVirtual, dma_buffer_private_data_size) == 0x20);
const _: () = assert!(
    offset_of!(
        DxgkArgSubmitCommandVirtual,
        dma_buffer_umd_private_data_size
    ) == 0x24
);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, submission_fence_id) == 0x28);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, flags) == 0x34);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, engine_ordinal) == 0x38);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, node_ordinal) == 0x3c);
const _: () = assert!(size_of::<DxgkArgSubmitCommandVirtual>() == 0x40);

/// WDDM `DXGKARG_PREEMPTCOMMAND` subset (`+0x00`: `PreemptionFenceId`, `+0x04`: `NodeOrdinal`).
#[repr(C)]
pub struct DxgkArgPreemptCommand {
    pub preemption_fence_id: u32,
    pub node_ordinal: u32,
    pub engine_ordinal: u32,
    pub flags: u32,
}

/// WDDM `DXGK_CHILD_STATUS` subset (`+0x00`: `Type`, `+0x04`: `ChildUid`, `+0x08`: `HotPlug.Connected`).
#[repr(C)]
pub struct DxgkChildStatus {
    pub r#type: u32,
    pub child_uid: u32,
    pub value: u8,
    pub _pad: [u8; 7],
}

/// WDDM `DXGK_DEVICE_DESCRIPTOR` (`+0x00`: `DescriptorOffset`, `+0x04`: `DescriptorLength`, `+0x08`: `DescriptorBuffer`).
#[repr(C)]
pub struct DxgkDeviceDescriptor {
    pub descriptor_offset: u32,
    pub descriptor_length: u32,
    pub descriptor_buffer: Pvoid,
}

/// WDDM `DXGKARG_ISSUPPORTEDVIDPN` (`+0x00`: `hDesiredVidPn`, `+0x08`: `IsVidPnSupported`).
#[repr(C)]
pub struct DxgkArgIsSupportedVidPn {
    pub h_desired_vid_pn: Pvoid,
    pub is_vid_pn_supported: u8,
    pub _pad: [u8; 7],
}

/// WDDM `DXGKARG_SETVIDPNSOURCEADDRESS` (`+0x00`: `VidPnSourceId`, `+0x04`: `PrimarySegment`, `+0x08`: `PrimaryAddress`).
#[repr(C)]
pub struct DxgkArgSetVidPnSourceAddress {
    pub vid_pn_source_id: u32,
    pub primary_segment: u32,
    pub primary_address: u64,
    pub h_allocation: Pvoid,
    pub context_count: u32,
    pub _pad: u32,
}

/// WDDM `DXGKARG_SETVIDPNSOURCEVISIBILITY` (`+0x00`: `VidPnSourceId`, `+0x04`: `Visible`).
#[repr(C)]
pub struct DxgkArgSetVidPnSourceVisibility {
    pub vid_pn_source_id: u32,
    pub visible: u8,
    pub _pad: [u8; 3],
}

/// WDDM `DXGKARG_GETSCANLINE` (`+0x00`: `VidPnTargetId`, `+0x04`: `InVerticalBlank`, `+0x08`: `ScanLine`).
#[repr(C)]
pub struct DxgkArgGetScanLine {
    pub vid_pn_target_id: u32,
    pub in_vertical_blank: u8,
    pub _pad: [u8; 3],
    pub scan_line: u32,
}

/// WDDM `DXGKARG_CONTROLINTERRUPT2` (`+0x00`: `InterruptType`, `+0x04`: `InterruptState`).
/// Passed **by value** (8 bytes in `RDX` on x64) to `DXGKDDI_CONTROLINTERRUPT2`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DxgkArgControlInterrupt2 {
    pub interrupt_type: u32,
    pub interrupt_state: u32,
}

const _: () = assert!(core::mem::size_of::<DxgkArgControlInterrupt2>() == 8);

/// WDDM `DXGKARG_CONTROLINTERRUPT3` (`+0x00`: `InterruptType`, `+0x04`: `InterruptState`, `+0x08`: `VidPnSourceId`).
#[repr(C)]
pub struct DxgkArgControlInterrupt3 {
    pub interrupt_type: u32,
    pub interrupt_state: u32,
    pub vid_pn_source_id: u32,
}

/// WDDM `DXGKARG_SETVIDPNSOURCEADDRESSWITHMULTIPLANEOVERLAY3` header subset.
#[repr(C)]
pub struct DxgkArgSetVidPnSourceAddressMpo3 {
    pub vid_pn_source_id: u32,
    pub input_flags: u32,
    pub output_flags: u32,
    pub plane_count: u32,
}

/// WDDM `DXGKARG_CREATEPROCESS` (`+0x00`: `hDxgkProcess`, `+0x08`: `hKmdProcess` out, `+0x10`: `Flags`).
#[repr(C)]
pub struct DxgkArgCreateProcess {
    pub h_dxgk_process: Pvoid,
    pub h_kmd_process: Pvoid,
    pub flags: u32,
    pub _pad: u32,
}

/// WDDM `DXGKARG_SETROOTPAGETABLE` (`+0x00`: `hContext`, `+0x08`: `Address` phys/segment, `+0x18`: `NumEntries`).
#[repr(C)]
pub struct DxgkArgSetRootPageTable {
    pub h_context: Pvoid,
    pub segment_id: u32,
    pub _pad0: u32,
    pub segment_offset: u64,
    pub num_entries: u32,
    pub _pad1: u32,
}

/// WDDM `DXGKARG_MAPCPUHOSTAPERTURE` (`+0x00`: `hAllocation`, `+0x08`: `SegmentId`, `+0x10`: `NumberOfPages`, `+0x18`: `pPages`).
#[repr(C)]
pub struct DxgkArgMapCpuHostAperture {
    pub h_allocation: Pvoid,
    pub segment_id: u16,
    pub physical_adapter_index: u16,
    pub number_of_pages: u32,
    pub p_pages: *const u32,
    pub p_cpu_host_aperture_pages: *const u32,
}

/// WDDM `DXGKARG_UNMAPCPUHOSTAPERTURE` (`+0x00`: `NumberOfPages`, `+0x08`: `pCpuHostAperturePages`).
#[repr(C)]
pub struct DxgkArgUnmapCpuHostAperture {
    pub number_of_pages: u32,
    pub physical_adapter_index: u16,
    pub _pad: u16,
    pub p_cpu_host_aperture_pages: *const u32,
}

/// Exact x64 WDK `DXGK_ALLOCATIONINFO` (`0x58` B).
#[repr(C)]
pub struct DxgkAllocationInfo {
    pub p_private_driver_data: Pvoid,
    pub private_driver_data_size: u32,
    pub alignment: u32,
    pub size: usize,
    pub pitch_aligned_size: usize,
    pub hinted_bank: u32,
    pub preferred_segment: u32,
    pub supported_read_segment_set: u32,
    pub supported_write_segment_set: u32,
    pub eviction_segment_set: u32,
    pub physical_adapter_index: u32,
    pub h_allocation: Pvoid,
    pub flags: u32,
    pub _pad0: u32,
    pub p_allocation_usage_hint: Pvoid,
    pub allocation_priority: u32,
    pub flags2: u32,
}

const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, size) == 0x10);
const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, preferred_segment) == 0x24);
const _: () =
    assert!(core::mem::offset_of!(DxgkAllocationInfo, supported_read_segment_set) == 0x28);
const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, h_allocation) == 0x38);
const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, flags) == 0x40);
const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, allocation_priority) == 0x50);
const _: () = assert!(size_of::<DxgkAllocationInfo>() == 0x58);

/// Exact x64 WDK `DXGKARG_CREATEALLOCATION` (`0x28` B).
#[repr(C)]
pub struct DxgkArgCreateAllocation {
    pub private_driver_data: Pvoid,
    pub private_driver_data_size: u32,
    pub num_allocations: u32,
    pub p_allocation_info: *mut DxgkAllocationInfo,
    pub h_resource: Pvoid,
    pub flags: u32,
    pub _pad: u32,
}

/// Exact x64 WDK `DXGKARG_DESTROYALLOCATION` (`0x20` B).
#[repr(C)]
pub struct DxgkArgDestroyAllocation {
    pub num_allocations: u32,
    pub _pad0: u32,
    pub p_allocation_list: *const Pvoid,
    pub h_resource: Pvoid,
    pub flags: u32,
    pub _pad1: u32,
}

/// Exact x64 WDK `DXGK_OPENALLOCATIONINFO` (`0x20` B).
#[repr(C)]
pub struct DxgkOpenAllocationInfo {
    pub h_allocation: u32,
    pub _pad0: u32,
    pub p_private_driver_data: Pvoid,
    pub private_driver_data_size: u32,
    pub _pad1: u32,
    pub h_device_specific_allocation: Pvoid,
}

/// Exact x64 WDK `DXGKARG_OPENALLOCATION` prefix (`0x28` B).
#[repr(C)]
pub struct DxgkArgOpenAllocation {
    pub num_allocations: u32,
    pub _pad0: u32,
    pub p_open_allocation: *mut DxgkOpenAllocationInfo,
    pub p_private_driver_data: Pvoid,
    pub private_driver_size: u32,
    pub flags: u32,
}

const _: () = assert!(core::mem::offset_of!(DxgkArgCreateAllocation, p_allocation_info) == 0x10);
const _: () = assert!(core::mem::offset_of!(DxgkArgDestroyAllocation, p_allocation_list) == 0x08);
const _: () =
    assert!(core::mem::offset_of!(DxgkOpenAllocationInfo, h_device_specific_allocation) == 0x18);
const _: () = assert!(size_of::<DxgkOpenAllocationInfo>() == 0x20);

/// WDDM `DXGKARG_DESCRIBEALLOCATION` subset (`+0x00`: `hAllocation`, `+0x08`: `Width`, `+0x0c`: `Height`, `+0x10`: `Format`).
#[repr(C)]
pub struct DxgkArgDescribeAllocation {
    pub h_allocation: Pvoid,
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub multisample_method: [u32; 2],
    pub refresh_rate: [u32; 2],
    pub private_driver_format_attribute: u32,
    pub flags: u32,
    pub rotation: u32,
}

/// Exact x64 WDK `DXGK_PTE` (`0x10` B, `PageAddress` is byte-addressed PA/segment offset).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DxgkPte {
    pub flags: u64,
    pub page_address: u64,
}

/// Exact x64 WDK `DXGK_BUILDPAGINGBUFFER_UPDATEPAGETABLE` (`0x68` B, starts at `+0x28` of `DXGKARG_BUILDPAGINGBUFFER`).
#[repr(C)]
pub struct DxgkBuildPagingUpdatePageTable {
    pub page_table_level: u32,
    pub _pad0: u32,
    pub h_allocation: Pvoid,
    pub page_table_address_lo: u64, // CpuVirtual / GpuVirtual / GpuPhysical.SegmentId
    pub page_table_address_hi: u64, // GpuPhysical.SegmentOffset
    pub p_page_table_entries: *const DxgkPte,
    pub start_index: u32,
    pub num_page_table_entries: u32,
    pub reserved0: u32,
    pub flags: u32,
    pub driver_protection: u64,
    pub allocation_offset_in_bytes: u64,
    pub h_process: Pvoid,
    pub update_mode: u32,
    pub _pad1: u32,
    pub p_page_table_entries_64kb: *const DxgkPte,
    pub first_pte_virtual_address: u64,
}

/// Exact x64 WDK `DXGK_BUILDPAGINGBUFFER_FLUSHTLB` (`0x28` B, starts at `+0x28`).
#[repr(C)]
pub struct DxgkBuildPagingFlushTlb {
    pub root_segment_id: u32,
    pub _pad0: u32,
    pub root_segment_offset: u64,
    pub h_process: Pvoid,
    pub start_virtual_address: u64,
    pub end_virtual_address: u64,
}

/// Exact x64 WDK `DXGK_BUILDPAGINGBUFFER_FILLVIRTUAL` (`0x28` B, starts at `+0x28`).
#[repr(C)]
pub struct DxgkBuildPagingFillVirtual {
    pub h_allocation: Pvoid,
    pub allocation_offset_in_bytes: u64,
    pub fill_size_in_bytes: u64,
    pub fill_pattern: u32,
    pub _pad0: u32,
    pub destination_virtual_address: u64,
}

/// Exact x64 WDK `DXGK_BUILDPAGINGBUFFER_TRANSFERVIRTUAL` (`0x40` B, starts at `+0x28`).
#[repr(C)]
pub struct DxgkBuildPagingTransferVirtual {
    pub h_allocation: Pvoid,
    pub allocation_offset_in_bytes: u64,
    pub transfer_size_in_bytes: u64,
    pub source_virtual_address: u64,
    pub destination_virtual_address: u64,
    pub source_page_table: u64,
    pub transfer_direction: u32,
    pub flags: u32,
    pub destination_page_table: u64,
}

/// Exact x64 WDK `DXGKARG_BUILDPAGINGBUFFER` (`0x140` B; union payload at `+0x28`, `0x100` B).
#[repr(C)]
pub struct DxgkArgBuildPagingBuffer {
    pub p_dma_buffer: Pvoid,
    pub dma_size: u32,
    pub _pad0: u32,
    pub p_dma_buffer_private_data: Pvoid,
    pub dma_buffer_private_data_size: u32,
    pub operation: u32,
    pub multipass_offset: u32,
    pub _pad1: u32,
    pub payload: [u64; 32],
    pub h_system_context: Pvoid,
    pub dma_buffer_gpu_va: u64,
    pub dma_buffer_write_offset: u32,
    pub _pad2: u32,
}

const _: () = assert!(size_of::<DxgkPte>() == 0x10);
const _: () = assert!(offset_of!(DxgkArgBuildPagingBuffer, operation) == 0x1c);
const _: () = assert!(offset_of!(DxgkArgBuildPagingBuffer, payload) == 0x28);
const _: () = assert!(size_of::<DxgkArgBuildPagingBuffer>() == 0x140);
const _: () = assert!(offset_of!(DxgkBuildPagingUpdatePageTable, page_table_address_lo) == 0x10);
const _: () = assert!(offset_of!(DxgkBuildPagingUpdatePageTable, p_page_table_entries) == 0x20);
const _: () = assert!(offset_of!(DxgkBuildPagingUpdatePageTable, start_index) == 0x28);
const _: () = assert!(offset_of!(DxgkBuildPagingUpdatePageTable, flags) == 0x34);
const _: () = assert!(offset_of!(DxgkBuildPagingUpdatePageTable, h_process) == 0x48);
const _: () = assert!(offset_of!(DxgkBuildPagingUpdatePageTable, update_mode) == 0x50);
const _: () = assert!(size_of::<DxgkBuildPagingUpdatePageTable>() == 0x68);

/// WDDM 2.4 `DXGKARG_CREATEHWQUEUE` subset (`+0x00`: `hHwQueue` in/out, `+0x08`: `PrivateDriverDataSize`, `+0x10`: `pPrivateDriverData`, `+0x18`: `hHwQueueProgressFence`, `+0x28`: `HwQueueProgressFenceGPUVirtualAddress`).
#[repr(C)]
pub struct DxgkArgCreateHwQueue {
    pub h_hw_queue: Pvoid,
    pub private_driver_data_size: u32,
    pub flags: u32,
    pub p_private_driver_data: Pvoid,
    pub h_hw_queue_progress_fence: Pvoid,
    pub hw_queue_progress_fence_cpu_va: Pvoid,
    pub hw_queue_progress_fence_gpu_va: u64,
}

/// WDDM 2.4 `DXGKARG_SUBMITCOMMANDTOHWQUEUE` verified in `621.47` (`0x140e09d77..0x140e09dac`):
/// `+0x00`: `hHwQueue`, `+0x08`: `DmaBufferVirtualAddress`, `+0x10`: `DmaBufferSize`, `+0x20`: `DmaBufferPrivateData`.
#[repr(C)]
pub struct DxgkArgSubmitCommandToHwQueue {
    pub h_hw_queue: Pvoid,
    pub dma_buffer_virtual_address: u64,
    pub dma_buffer_size: u32,
    pub _pad0: u32,
    pub dma_buffer_private_data_size: u32,
    pub _pad1: u32,
    pub dma_buffer_private_data: Pvoid,
    pub hw_queue_progress_fence_id: u64,
}

/// Exact x64 WDK `DXGKARG_SIGNALMONITOREDFENCE` (`d3dkmddi.h:5731`, `0x50` B).
#[repr(C)]
pub struct DxgkArgSignalMonitoredFence {
    pub kernel_submission_type: u32,
    pub _pad0: u32,
    pub p_dma_buffer: Pvoid,
    pub dma_buffer_gpu_va: u64,
    pub dma_size: u32,
    pub _pad1: u32,
    pub p_dma_buffer_private_data: Pvoid,
    pub dma_buffer_private_data_size: u32,
    pub multipass_offset: u32,
    pub monitored_fence_gpu_va: u64,
    pub monitored_fence_value: u64,
    pub monitored_fence_cpu_va: Pvoid,
    pub h_hw_queue: Pvoid,
}

const _: () = assert!(offset_of!(DxgkArgSignalMonitoredFence, p_dma_buffer) == 0x08);
const _: () = assert!(offset_of!(DxgkArgSignalMonitoredFence, dma_size) == 0x18);
const _: () = assert!(offset_of!(DxgkArgSignalMonitoredFence, p_dma_buffer_private_data) == 0x20);
const _: () = assert!(offset_of!(DxgkArgSignalMonitoredFence, monitored_fence_gpu_va) == 0x30);
const _: () = assert!(offset_of!(DxgkArgSignalMonitoredFence, monitored_fence_value) == 0x38);
const _: () = assert!(offset_of!(DxgkArgSignalMonitoredFence, monitored_fence_cpu_va) == 0x40);
const _: () = assert!(size_of::<DxgkArgSignalMonitoredFence>() == 0x50);

/// Exact `0x608`-byte (1,544-byte) WDDM 3.3 `DRIVER_INITIALIZATION_DATA` verified from
/// `621.47` `nvlddmkm.sys` (`0x1461f0563`, `0x1461f2e10`, `0x1461f3f70`).
///
/// Allocated in NonPagedPool during `DriverEntry` to keep kernel stack frames well below 1,024 bytes.
#[repr(C)]
pub struct DriverInitializationData {
    /// `+0x000`: `DXGKDDI_INTERFACE_VERSION` (`0x11007` for WDDM 3.3 / `621.47`).
    pub version: u32,
    pub _pad0: u32,
    /// `+0x008` (slot 1): `DxgkDdiAddDevice`
    pub dxgk_ddi_add_device:
        Option<unsafe extern "system" fn(*mut DeviceObject, *mut Pvoid) -> NtStatusRaw>,
    /// `+0x010` (slot 2): `DxgkDdiStartDevice`
    pub dxgk_ddi_start_device: Option<
        unsafe extern "system" fn(
            Pvoid,
            *const DxgkStartInfo,
            *const DxgkInterface,
            *mut u32,
            *mut u32,
        ) -> NtStatusRaw,
    >,
    /// `+0x018` (slot 3): `DxgkDdiStopDevice`
    pub dxgk_ddi_stop_device: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
    /// `+0x020` (slot 4): `DxgkDdiRemoveDevice`
    pub dxgk_ddi_remove_device: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
    /// `+0x028` (slot 5): `DxgkDdiDispatchIoRequest`
    pub dxgk_ddi_dispatch_io_request:
        Option<unsafe extern "system" fn(Pvoid, u32, Pvoid) -> NtStatusRaw>,
    /// `+0x030` (slot 6): `DxgkDdiInterruptRoutine` (non-paged)
    pub dxgk_ddi_interrupt_routine: Option<unsafe extern "system" fn(Pvoid, u32) -> u8>,
    /// `+0x038` (slot 7): `DxgkDdiDpcRoutine` (non-paged)
    pub dxgk_ddi_dpc_routine: Option<unsafe extern "system" fn(Pvoid)>,
    /// `+0x040` (slot 8): `DxgkDdiQueryChildRelations` (`0x141988f00`)
    pub dxgk_ddi_query_child_relations:
        Option<unsafe extern "system" fn(Pvoid, Pvoid, u32) -> NtStatusRaw>,
    /// `+0x048` (slot 9): `DxgkDdiQueryChildStatus` (`0x141989240`)
    pub dxgk_ddi_query_child_status:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkChildStatus, u8) -> NtStatusRaw>,
    /// `+0x050` (slot 10): `DxgkDdiQueryDeviceDescriptor` (`0x141989600`)
    pub dxgk_ddi_query_device_descriptor:
        Option<unsafe extern "system" fn(Pvoid, u32, *mut DxgkDeviceDescriptor) -> NtStatusRaw>,
    /// `+0x058` (slot 11): `DxgkDdiSetPowerState` (`0x141989e80`)
    pub dxgk_ddi_set_power_state:
        Option<unsafe extern "system" fn(Pvoid, u32, u32, u32) -> NtStatusRaw>,
    /// `+0x060` (slot 12): `DxgkDdiNotifyAcpiEvent`
    pub _reserved_60: Pvoid,
    /// `+0x068` (slot 13): `DxgkDdiResetDevice` (non-paged)
    pub dxgk_ddi_reset_device: Option<unsafe extern "system" fn(Pvoid)>,
    /// `+0x070` (slot 14): `DxgkDdiUnload`
    pub dxgk_ddi_unload: Option<unsafe extern "system" fn()>,
    /// `+0x078..+0x080`: `QueryInterface`, `ControlEtwLogging` (2 slots)
    pub _reserved_78_88: [Pvoid; 2],
    /// `+0x088` (slot 17): `DxgkDdiQueryAdapterInfo` (`0x141890db0`)
    pub dxgk_ddi_query_adapter_info:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkArgQueryAdapterInfo) -> NtStatusRaw>,
    /// `+0x090` (slot 18): `DxgkDdiCreateDevice` (`0x14188a770`)
    pub dxgk_ddi_create_device:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkArgCreateDevice) -> NtStatusRaw>,
    /// `+0x098` (slot 19): `DxgkDdiCreateAllocation` (`0x141889f60`)
    pub dxgk_ddi_create_allocation: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0a0` (slot 20): `DxgkDdiDestroyAllocation` (`0x14188b710`)
    pub dxgk_ddi_destroy_allocation: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0a8` (slot 21): `DxgkDdiDescribeAllocation` (`0x14188b4b0`)
    pub dxgk_ddi_describe_allocation:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0b0` (slot 22): `DxgkDdiGetStandardAllocationDriverData` (`0x14188ea70`)
    pub dxgk_ddi_get_standard_allocation_driver_data:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0b8` (slot 23): `DxgkDdiAcquireSwizzlingRange`
    pub dxgk_ddi_acquire_swizzling_range:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0c0` (slot 24): `DxgkDdiReleaseSwizzlingRange`
    pub dxgk_ddi_release_swizzling_range:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0c8` (slot 25): `DxgkDdiPatch`
    pub dxgk_ddi_patch: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0d0` (slot 26): `DxgkDdiSubmitCommand` (non-paged)
    pub dxgk_ddi_submit_command:
        Option<unsafe extern "system" fn(Pvoid, *const DxgkArgSubmitCommand) -> NtStatusRaw>,
    /// `+0x0d8` (slot 27): `DxgkDdiPreemptCommand` (non-paged)
    pub dxgk_ddi_preempt_command:
        Option<unsafe extern "system" fn(Pvoid, *const DxgkArgPreemptCommand) -> NtStatusRaw>,
    /// `+0x0e0` (slot 28): `DxgkDdiBuildPagingBuffer`
    pub dxgk_ddi_build_paging_buffer:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0e8` (slot 29): `DxgkDdiSetPalette`
    pub dxgk_ddi_set_palette: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0f0` (slot 30): `DxgkDdiSetPointerPosition`
    pub dxgk_ddi_set_pointer_position:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0f8` (slot 31): `DxgkDdiSetPointerShape`
    pub dxgk_ddi_set_pointer_shape: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x100` (slot 32): `DxgkDdiResetFromTimeout`
    pub dxgk_ddi_reset_from_timeout: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
    /// `+0x108` (slot 33): `DxgkDdiRestartFromTimeout`
    pub dxgk_ddi_restart_from_timeout: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
    /// `+0x110` (slot 34): `DxgkDdiEscape`
    pub dxgk_ddi_escape:
        Option<unsafe extern "system" fn(Pvoid, *const DxgkArgEscape) -> NtStatusRaw>,
    /// `+0x118` (slot 35): `DxgkDdiCollectDbgInfo`
    pub dxgk_ddi_collect_dbg_info: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x120` (slot 36): `DxgkDdiQueryCurrentFence` (WDK `dispmprt.h`)
    pub dxgk_ddi_query_current_fence:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x128` (slot 37): `DxgkDdiIsSupportedVidPn`
    pub dxgk_ddi_is_supported_vid_pn:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkArgIsSupportedVidPn) -> NtStatusRaw>,
    /// `+0x130` (slot 38): `DxgkDdiRecommendFunctionalVidPn` (WDK `dispmprt.h`)
    pub dxgk_ddi_recommend_functional_vid_pn:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x138` (slot 39): `DxgkDdiEnumVidPnCofuncModality`
    pub dxgk_ddi_enum_vid_pn_cofunc_modality:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x140` (slot 40): `DxgkDdiSetVidPnSourceAddress` (non-paged)
    pub dxgk_ddi_set_vid_pn_source_address: Option<
        unsafe extern "system" fn(Pvoid, *const DxgkArgSetVidPnSourceAddress) -> NtStatusRaw,
    >,
    /// `+0x148` (slot 41): `DxgkDdiSetVidPnSourceVisibility`
    pub dxgk_ddi_set_vid_pn_source_visibility: Option<
        unsafe extern "system" fn(Pvoid, *const DxgkArgSetVidPnSourceVisibility) -> NtStatusRaw,
    >,
    /// `+0x150` (slot 42): `DxgkDdiCommitVidPn`
    pub dxgk_ddi_commit_vid_pn: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x158` (slot 43): `DxgkDdiUpdateActiveVidPnPresentPath`
    pub dxgk_ddi_update_active_vid_pn_present_path:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x160` (slot 44): `DxgkDdiRecommendMonitorModes` (WDK `dispmprt.h`)
    pub dxgk_ddi_recommend_monitor_modes:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x168` (slot 45): `DxgkDdiRecommendVidPnTopology` (WDK `dispmprt.h`)
    pub dxgk_ddi_recommend_vid_pn_topology:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x170` (slot 46): `DxgkDdiGetScanLine`
    pub dxgk_ddi_get_scan_line:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkArgGetScanLine) -> NtStatusRaw>,
    /// `+0x178` (slot 47): `DxgkDdiStopCapture`
    pub _reserved_178: Pvoid,
    /// `+0x180` (slot 48): `DxgkDdiControlInterrupt`
    pub dxgk_ddi_control_interrupt:
        Option<unsafe extern "system" fn(Pvoid, u32, u8) -> NtStatusRaw>,
    /// `+0x188` (slot 49): `DxgkDdiCreateOverlay`
    pub _reserved_188: Pvoid,
    /// `+0x190` (slot 50): `DxgkDdiDestroyDevice`
    pub dxgk_ddi_destroy_device: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
    /// `+0x198` (slot 51): `DxgkDdiOpenAllocation`
    pub dxgk_ddi_open_allocation: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x1a0` (slot 52): `DxgkDdiCloseAllocation`
    pub dxgk_ddi_close_allocation: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x1a8` (slot 53): `DxgkDdiRender`
    pub dxgk_ddi_render: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x1b0` (slot 54): `DxgkDdiPresent`
    pub dxgk_ddi_present: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x1b8..+0x1c8`: `UpdateOverlay`, `FlipOverlay`, `DestroyOverlay` (3 slots)
    pub _reserved_1b8_1d0: [Pvoid; 3],
    /// `+0x1d0` (slot 58): `DxgkDdiCreateContext`
    pub dxgk_ddi_create_context:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkArgCreateContext) -> NtStatusRaw>,
    /// `+0x1d8` (slot 59): `DxgkDdiDestroyContext`
    pub dxgk_ddi_destroy_context: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
    /// `+0x1e0..+0x228`: WDDM 1.1 slots (10 slots)
    pub _reserved_1e0_230: [Pvoid; 10],
    /// `+0x230` (slot 70): `DxgkDdiQueryVidPnHWCapability`
    pub dxgk_ddi_query_vid_pn_hw_capability:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x238` (slot 71): `DxgkDdiSetPowerComponentFState`
    pub _reserved_238: Pvoid,
    /// `+0x240` (slot 72): `DxgkDdiQueryDependentEngineGroup`
    pub dxgk_ddi_query_dependent_engine_group:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x248` (slot 73): `DxgkDdiQueryEngineStatus`
    pub dxgk_ddi_query_engine_status:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x250` (slot 74): `DxgkDdiResetEngine`
    pub dxgk_ddi_reset_engine: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x258` (slot 75): `DxgkDdiStopDeviceAndReleasePostDisplayOwnership`
    pub dxgk_ddi_stop_device_and_release_post_display_ownership:
        Option<unsafe extern "system" fn(Pvoid, u32, Pvoid) -> NtStatusRaw>,
    /// `+0x260` (slot 76): `DxgkDdiSystemDisplayEnable`
    pub dxgk_ddi_system_display_enable: Option<
        unsafe extern "system" fn(Pvoid, u32, Pvoid, *mut u32, *mut u32, *mut u32) -> NtStatusRaw,
    >,
    /// `+0x268` (slot 77): `DxgkDdiSystemDisplayWrite`
    pub dxgk_ddi_system_display_write:
        Option<unsafe extern "system" fn(Pvoid, Pvoid, u32, u32, u32, u32, u32)>,
    /// `+0x270` (slot 78): `DxgkDdiCancelCommand`
    pub dxgk_ddi_cancel_command: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x278..+0x288`: `GetChildContainerId`, `PowerRuntimeControlRequest`, `SetVidPnMpo` (3 slots)
    pub _reserved_278_290: [Pvoid; 3],
    /// `+0x290` (slot 82): `DxgkDdiNotifySurpriseRemoval`
    pub dxgk_ddi_notify_surprise_removal:
        Option<unsafe extern "system" fn(Pvoid, u32) -> NtStatusRaw>,
    /// `+0x298` (slot 83): `DxgkDdiGetNodeMetadata`
    pub dxgk_ddi_get_node_metadata:
        Option<unsafe extern "system" fn(Pvoid, u32, Pvoid) -> NtStatusRaw>,
    /// `+0x2a0` (slot 84): `DxgkDdiSetPowerPState`
    pub _reserved_2a0: Pvoid,
    /// `+0x2a8` (slot 85): `DxgkDdiControlInterrupt2` (8-byte struct passed by value in `RDX`)
    pub dxgk_ddi_control_interrupt2:
        Option<unsafe extern "system" fn(Pvoid, DxgkArgControlInterrupt2) -> NtStatusRaw>,
    /// `+0x2b0` (slot 86): `DxgkDdiCheckMultiPlaneOverlaySupport`
    pub _reserved_2b0: Pvoid,
    /// `+0x2b8` (slot 87): `DxgkDdiCalibrateGpuClock` (mandatory in WDDM 2.0+)
    pub dxgk_ddi_calibrate_gpu_clock:
        Option<unsafe extern "system" fn(Pvoid, u32, u32, Pvoid) -> NtStatusRaw>,
    /// `+0x2c0..+0x2c8`: `FormatHistoryBuffer`, `RenderGdi` (2 slots)
    pub _reserved_2c0_2d0: [Pvoid; 2],
    /// `+0x2d0` (slot 90): `DxgkDdiSubmitCommandVirtual` (non-paged)
    pub dxgk_ddi_submit_command_virtual:
        Option<unsafe extern "system" fn(Pvoid, *const DxgkArgSubmitCommandVirtual) -> NtStatusRaw>,
    /// `+0x2d8` (slot 91): `DxgkDdiSetRootPageTable`
    pub dxgk_ddi_set_root_page_table:
        Option<unsafe extern "system" fn(Pvoid, *const DxgkArgSetRootPageTable)>,
    /// `+0x2e0` (slot 92): `DxgkDdiGetRootPageTableSize`
    pub dxgk_ddi_get_root_page_table_size: Option<
        unsafe extern "system" fn(
            Pvoid,
            *mut nv_win_abi::wddm_args::DxgkArgGetRootPageTableSize,
        ) -> usize,
    >,
    /// `+0x2e8` (slot 93): `DxgkDdiMapCpuHostAperture`
    pub dxgk_ddi_map_cpu_host_aperture:
        Option<unsafe extern "system" fn(Pvoid, *const DxgkArgMapCpuHostAperture) -> NtStatusRaw>,
    /// `+0x2f0` (slot 94): `DxgkDdiUnmapCpuHostAperture`
    pub dxgk_ddi_unmap_cpu_host_aperture:
        Option<unsafe extern "system" fn(Pvoid, *const DxgkArgUnmapCpuHostAperture) -> NtStatusRaw>,
    /// `+0x2f8` (slot 95): `DxgkDdiCheckMultiPlaneOverlaySupport2`
    pub _reserved_2f8: Pvoid,
    /// `+0x300` (slot 96): `DxgkDdiCreateProcess`
    pub dxgk_ddi_create_process:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkArgCreateProcess) -> NtStatusRaw>,
    /// `+0x308` (slot 97): `DxgkDdiDestroyProcess`
    pub dxgk_ddi_destroy_process: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x310..+0x328`: `SetVidPnMpo2`, `Reserved1`, `Reserved2`, `PowerRuntimeSetDeviceHandle` (4 slots)
    pub _reserved_310_330: [Pvoid; 4],
    /// `+0x330` (slot 102): `DxgkDdiSetStablePowerState` (mandatory in WDDM 2.0+)
    pub dxgk_ddi_set_stable_power_state: Option<unsafe extern "system" fn(Pvoid, Pvoid)>,
    /// `+0x338..+0x340`: `SetVideoProtectedRegion`, `CheckMultiPlaneOverlaySupport3` (2 slots)
    pub _reserved_338_348: [Pvoid; 2],
    /// `+0x348` (slot 105): `DxgkDdiSetVidPnSourceAddressWithMultiPlaneOverlay3` (non-paged)
    pub dxgk_ddi_set_vid_pn_source_address_mpo3: Option<
        unsafe extern "system" fn(Pvoid, *mut DxgkArgSetVidPnSourceAddressMpo3) -> NtStatusRaw,
    >,
    /// `+0x350..+0x360`: `PostMultiPlaneOverlayPresent`, `ValidateUpdateAllocationProperty`, `ControlModeBehavior` (3 slots)
    pub _reserved_350_368: [Pvoid; 3],
    /// `+0x368` (entry 39 of the WDK `DRIVER_INITIALIZATION_DATA` list after `SetPowerComponentFState`@`+0x238`):
    /// `DxgkDdiUpdateMonitorLinkInfo`. dxgkrnl's `_UpdateLinkInfo` fails monitor creation with `STATUS_NOT_SUPPORTED`
    /// when this DDI is absent (its stub returns `0xC00000BB`).
    pub dxgk_ddi_update_monitor_link_info:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x370` (slot 110): `DxgkDdiCreateHwContext`
    pub dxgk_ddi_create_hw_context: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x378` (slot 111): `DxgkDdiDestroyHwContext`
    pub dxgk_ddi_destroy_hw_context: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
    /// `+0x380` (slot 112): `DxgkDdiCreateHwQueue`
    pub dxgk_ddi_create_hw_queue:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkArgCreateHwQueue) -> NtStatusRaw>,
    /// `+0x388` (slot 113): `DxgkDdiDestroyHwQueue`
    pub dxgk_ddi_destroy_hw_queue: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
    /// `+0x390` (slot 114): `DxgkDdiSubmitCommandToHwQueue` (non-paged)
    pub dxgk_ddi_submit_command_to_hw_queue: Option<
        unsafe extern "system" fn(Pvoid, *const DxgkArgSubmitCommandToHwQueue) -> NtStatusRaw,
    >,
    /// `+0x398` (slot 115): `DxgkDdiSwitchToHwContextList`
    pub _reserved_398: Pvoid,
    /// `+0x3a0` (slot 116): `DxgkDdiResetHwEngine` (WDK `dispmprt.h`)
    pub dxgk_ddi_reset_hw_engine: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x3a8..+0x3b0`: `CreatePeriodicFrameNotification`, `DestroyPeriodicFrameNotification` (2 slots)
    pub _reserved_3a8_3b8: [Pvoid; 2],
    /// `+0x3b8` (slot 119): `DxgkDdiSetTimingsFromVidPn` (mandatory in WDDM 2.2+)
    pub dxgk_ddi_set_timings_from_vid_pn:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x3c0` (slot 120): `DxgkDdiSetTargetGamma`
    pub dxgk_ddi_set_target_gamma: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x3c8` (slot 121): `DxgkDdiSetTargetContentType`
    pub dxgk_ddi_set_target_content_type:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x3d0` (slot 122): `DxgkDdiSetTargetAnalogCopyProtection`
    pub dxgk_ddi_set_target_analog_copy_protection:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x3d8` (slot 123): `DxgkDdiSetTargetAdjustedColorimetry`
    pub dxgk_ddi_set_target_adjusted_colorimetry:
        Option<unsafe extern "system" fn(Pvoid, u32, Pvoid) -> NtStatusRaw>,
    /// `+0x3e0` (slot 124): `DxgkDdiDisplayDetectControl`
    pub dxgk_ddi_display_detect_control:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x3e8` (slot 125): `DxgkDdiQueryConnectionChange`
    pub dxgk_ddi_query_connection_change:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x3f0` (slot 126): `DxgkDdiExchangePreStartInfo`
    pub dxgk_ddi_exchange_pre_start_info:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x3f8..+0x478`: Remaining WDDM 2.2 through 2.4 slots (17 slots)
    pub _reserved_3f8_480: [Pvoid; 17],
    /// `+0x480` (slot 144): `DxgkDdiSignalMonitoredFence` (WDK `dispmprt.h`, non-paged)
    pub dxgk_ddi_signal_monitored_fence:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkArgSignalMonitoredFence) -> NtStatusRaw>,
    /// `+0x488` (slot 145): `DxgkDdiPresentToHwQueue` (WDK `dispmprt.h`)
    pub dxgk_ddi_present_to_hw_queue:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x490..+0x4c0`: WDDM 2.5 through 2.6 slots (7 slots)
    pub _reserved_490_4c8: [Pvoid; 7],
    /// `+0x4c8` (slot 153): `DxgkDdiControlInterrupt3`
    pub dxgk_ddi_control_interrupt3:
        Option<unsafe extern "system" fn(Pvoid, *const DxgkArgControlInterrupt3) -> NtStatusRaw>,
    /// `+0x4d0..+0x608`: Remaining WDDM 2.9 through 3.3 DDI slots (39 slots)
    pub _reserved_4d0_608: [Pvoid; 39],
}

// Compile-time layout proofs verified 1:1 against WDK 10.0.28000.0 `km\dispmprt.h`.
const _: () =
    assert!(size_of::<DriverInitializationData>() == DRIVER_INITIALIZATION_DATA_SIZE_WDDM3_3);
const _: () = assert!(offset_of!(DriverInitializationData, version) == 0x000);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_add_device) == 0x008);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_start_device) == 0x010);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_stop_device) == 0x018);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_remove_device) == 0x020);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_dispatch_io_request) == 0x028);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_interrupt_routine) == 0x030);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_dpc_routine) == 0x038);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_query_child_relations) == 0x040);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_query_child_status) == 0x048);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_query_device_descriptor) == 0x050);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_power_state) == 0x058);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_reset_device) == 0x068);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_unload) == 0x070);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_query_adapter_info) == 0x088);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_create_device) == 0x090);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_create_allocation) == 0x098);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_destroy_allocation) == 0x0a0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_describe_allocation) == 0x0a8);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_get_standard_allocation_driver_data
    ) == 0x0b0
);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_acquire_swizzling_range) == 0x0b8);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_release_swizzling_range) == 0x0c0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_patch) == 0x0c8);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_submit_command) == 0x0d0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_preempt_command) == 0x0d8);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_build_paging_buffer) == 0x0e0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_palette) == 0x0e8);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_pointer_position) == 0x0f0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_pointer_shape) == 0x0f8);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_reset_from_timeout) == 0x100);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_restart_from_timeout) == 0x108);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_escape) == 0x110);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_collect_dbg_info) == 0x118);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_query_current_fence) == 0x120);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_is_supported_vid_pn) == 0x128);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_recommend_functional_vid_pn
    ) == 0x130
);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_enum_vid_pn_cofunc_modality
    ) == 0x138
);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_vid_pn_source_address) == 0x140);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_set_vid_pn_source_visibility
    ) == 0x148
);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_commit_vid_pn) == 0x150);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_update_active_vid_pn_present_path
    ) == 0x158
);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_recommend_monitor_modes) == 0x160);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_recommend_vid_pn_topology) == 0x168);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_get_scan_line) == 0x170);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_control_interrupt) == 0x180);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_destroy_device) == 0x190);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_open_allocation) == 0x198);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_close_allocation) == 0x1a0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_render) == 0x1a8);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_present) == 0x1b0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_create_context) == 0x1d0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_destroy_context) == 0x1d8);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_query_vid_pn_hw_capability
    ) == 0x230
);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_stop_device_and_release_post_display_ownership
    ) == 0x258
);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_system_display_enable) == 0x260);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_system_display_write) == 0x268);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_cancel_command) == 0x270);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_notify_surprise_removal) == 0x290);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_get_node_metadata) == 0x298);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_control_interrupt2) == 0x2a8);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_calibrate_gpu_clock) == 0x2b8);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_submit_command_virtual) == 0x2d0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_root_page_table) == 0x2d8);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_get_root_page_table_size) == 0x2e0);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_map_cpu_host_aperture) == 0x2e8);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_unmap_cpu_host_aperture) == 0x2f0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_create_process) == 0x300);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_destroy_process) == 0x308);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_stable_power_state) == 0x330);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_set_vid_pn_source_address_mpo3
    ) == 0x348
);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_create_hw_context) == 0x370);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_destroy_hw_context) == 0x378);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_create_hw_queue) == 0x380);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_destroy_hw_queue) == 0x388);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_submit_command_to_hw_queue
    ) == 0x390
);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_reset_hw_engine) == 0x3a0);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_timings_from_vid_pn) == 0x3b8);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_target_gamma) == 0x3c0);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_target_content_type) == 0x3c8);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_set_target_analog_copy_protection
    ) == 0x3d0
);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_set_target_adjusted_colorimetry
    ) == 0x3d8
);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_display_detect_control) == 0x3e0);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_query_connection_change) == 0x3e8);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_exchange_pre_start_info) == 0x3f0);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_signal_monitored_fence) == 0x480);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_present_to_hw_queue) == 0x488);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_control_interrupt3) == 0x4c8);

const _: () = assert!(offset_of!(DxgkDeviceInfo, translated_resource_list) == 0x20);
const _: () =
    assert!(offset_of!(DxgkArgSubmitCommandToHwQueue, dma_buffer_virtual_address) == 0x08);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandToHwQueue, dma_buffer_size) == 0x10);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandToHwQueue, dma_buffer_private_data) == 0x20);
const _: () = assert!(offset_of!(DxgkArgEscape, h_device) == 0x00);
const _: () = assert!(offset_of!(DxgkArgEscape, flags) == 0x08);
const _: () = assert!(offset_of!(DxgkArgEscape, private_driver_data) == 0x10);
const _: () = assert!(offset_of!(DxgkArgEscape, private_driver_data_size) == 0x18);
const _: () = assert!(offset_of!(DxgkArgEscape, h_context) == 0x20);
const _: () = assert!(offset_of!(DxgkArgQueryAdapterInfo, r#type) == 0x00);
const _: () = assert!(offset_of!(DxgkArgQueryAdapterInfo, input_data) == 0x08);
const _: () = assert!(offset_of!(DxgkArgQueryAdapterInfo, input_data_size) == 0x10);
const _: () = assert!(offset_of!(DxgkArgQueryAdapterInfo, output_data) == 0x18);
const _: () = assert!(offset_of!(DxgkArgQueryAdapterInfo, output_data_size) == 0x20);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, h_context) == 0x00);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, submission_fence_id) == 0x28);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, engine_ordinal) == 0x38);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, node_ordinal) == 0x3c);
