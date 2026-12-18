use super::allocation_args::{
    DxgkAllocationInfo, DxgkArgCloseAllocation, DxgkArgCreateAllocation, DxgkArgDescribeAllocation,
    DxgkArgDestroyAllocation, DxgkArgOpenAllocation, DxgkOpenAllocationInfo,
};
use super::command_args::{DxgkArgCancelCommandPrefix, DxgkArgRender, DxgkArgSubmitCommand};
use super::context_args::{
    D3dddiMultisamplingMethod, D3dddiRational, DxgkArgCollectDbgInfo, DxgkArgCreateContext,
    DxgkArgCreateDevice, DxgkArgGetRootPageTableSize, DxgkArgQueryEngineStatus,
    DxgkArgRecommendVidPnTopology, DxgkArgUpdateMonitorLinkInfo, DxgkContextInfo,
    DxgkContextInfoCaps, DxgkMonitorLinkInfo, DxgkPreStartInfo,
};
use super::display_args::{
    DxgkAdapterPerfData, DxgkArgCommitVidPn, DxgkArgQueryVidPnHwCapability,
    DxgkArgRecommendFunctionalVidPn, DxgkArgSetPalette, DxgkArgSetPointerPosition,
    DxgkArgSetPointerShape, DxgkChildStatus, DxgkNodePerfData, DxgkPointerFlags,
    DxgkSegmentBankPreference, DxgkSegmentPreference, DxgkSetPointerPositionFlags,
};
use super::paging_args::{
    D3dgpuPhysicalAddress, DxgkAdl, DxgkAdlFlags, DxgkArgBuildPagingBuffer,
    DxgkBuildPagingBufferCopyPageTableEntries, DxgkBuildPagingBufferCopyRange,
    DxgkBuildPagingBufferDiscardContent, DxgkBuildPagingBufferFill,
    DxgkBuildPagingBufferFillVirtual, DxgkBuildPagingBufferFlushTlb,
    DxgkBuildPagingBufferInitContextResource, DxgkBuildPagingBufferInitDestination,
    DxgkBuildPagingBufferMapApertureSegment, DxgkBuildPagingBufferMapApertureSegment2,
    DxgkBuildPagingBufferNotifyResidency, DxgkBuildPagingBufferReadPhysical,
    DxgkBuildPagingBufferSegmentRef, DxgkBuildPagingBufferSpecialLockTransfer,
    DxgkBuildPagingBufferTransfer, DxgkBuildPagingBufferTransferVirtual,
    DxgkBuildPagingBufferUnmapApertureSegment, DxgkBuildPagingBufferUpdateContextAllocation,
    DxgkBuildPagingBufferUpdatePageTable, DxgkBuildPagingBufferWritePhysical,
    DxgkPageTableUpdateAddress,
};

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
const _: () = assert!(core::mem::size_of::<D3dgpuPhysicalAddress>() == 16);
const _: () = assert!(core::mem::offset_of!(D3dgpuPhysicalAddress, segment_offset) == 8);
const _: () = assert!(core::mem::size_of::<DxgkPageTableUpdateAddress>() == 16);
const _: () = assert!(core::mem::size_of::<DxgkAdlFlags>() == 4);
const _: () = assert!(core::mem::size_of::<DxgkAdl>() == 16);
const _: () = assert!(core::mem::offset_of!(DxgkAdl, base_page_number_or_pages) == 8);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferSegmentRef>() == 16);
const _: () =
    assert!(core::mem::offset_of!(DxgkBuildPagingBufferSegmentRef, segment_address_or_mdl) == 8);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferInitDestination>() == 32);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferTransfer>() == 64);
const _: () = assert!(core::mem::offset_of!(DxgkBuildPagingBufferTransfer, source) == 24);
const _: () = assert!(core::mem::offset_of!(DxgkBuildPagingBufferTransfer, mdl_offset) == 60);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferFill>() == 40);
const _: () = assert!(core::mem::offset_of!(DxgkBuildPagingBufferFill, destination) == 24);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferDiscardContent>() == 24);
const _: () =
    assert!(core::mem::offset_of!(DxgkBuildPagingBufferDiscardContent, segment_address) == 16);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferReadPhysical>() == 16);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferWritePhysical>() == 16);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferMapApertureSegment>() == 56);
const _: () = assert!(core::mem::offset_of!(DxgkBuildPagingBufferMapApertureSegment, mdl) == 40);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferUnmapApertureSegment>() == 48);
const _: () =
    assert!(core::mem::offset_of!(DxgkBuildPagingBufferUnmapApertureSegment, dummy_page) == 40);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferSpecialLockTransfer>() == 72);
const _: () = assert!(
    core::mem::offset_of!(
        DxgkBuildPagingBufferSpecialLockTransfer,
        swizzling_range_data
    ) == 64
);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferInitContextResource>() == 40);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferMapApertureSegment2>() == 72);
const _: () = assert!(core::mem::offset_of!(DxgkBuildPagingBufferMapApertureSegment2, adl) == 40);
const _: () = assert!(
    core::mem::offset_of!(
        DxgkBuildPagingBufferMapApertureSegment2,
        cpu_visible_address
    ) == 64
);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferTransferVirtual>() == 64);
const _: () = assert!(
    core::mem::offset_of!(DxgkBuildPagingBufferTransferVirtual, destination_page_table) == 56
);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferFillVirtual>() == 40);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferUpdatePageTable>() == 104);
const _: () =
    assert!(core::mem::offset_of!(DxgkBuildPagingBufferUpdatePageTable, page_table_entries) == 32);
const _: () = assert!(
    core::mem::offset_of!(
        DxgkBuildPagingBufferUpdatePageTable,
        first_pte_virtual_address
    ) == 96
);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferFlushTlb>() == 40);
const _: () =
    assert!(core::mem::offset_of!(DxgkBuildPagingBufferFlushTlb, end_virtual_address) == 32);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferCopyRange>() == 32);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferCopyPageTableEntries>() == 16);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferUpdateContextAllocation>() == 32);
const _: () = assert!(core::mem::size_of::<DxgkBuildPagingBufferNotifyResidency>() == 32);
const _: () = assert!(core::mem::offset_of!(DxgkBuildPagingBufferNotifyResidency, resident) == 24);
const _: () = assert!(core::mem::size_of::<DxgkPointerFlags>() == 4);
const _: () = assert!(core::mem::size_of::<DxgkSetPointerPositionFlags>() == 4);
const _: () = assert!(core::mem::size_of::<DxgkArgCancelCommandPrefix>() == 112);
const _: () = assert!(core::mem::offset_of!(DxgkArgCancelCommandPrefix, dma_buffer) == 8);
const _: () =
    assert!(core::mem::offset_of!(DxgkArgCancelCommandPrefix, dma_buffer_private_data) == 32);
const _: () = assert!(core::mem::offset_of!(DxgkArgCancelCommandPrefix, allocation_list) == 56);
const _: () = assert!(core::mem::offset_of!(DxgkArgCancelCommandPrefix, patch_location_list) == 72);
const _: () =
    assert!(core::mem::offset_of!(DxgkArgCancelCommandPrefix, dma_buffer_virtual_address) == 96);
const _: () = assert!(
    core::mem::offset_of!(DxgkArgCancelCommandPrefix, dma_buffer_umd_private_data_size) == 104
);
const _: () = assert!(core::mem::size_of::<DxgkNodePerfData>() == 0x30);
const _: () = assert!(core::mem::offset_of!(DxgkNodePerfData, frequency) == 0x00);
const _: () = assert!(core::mem::offset_of!(DxgkNodePerfData, voltage) == 0x18);
const _: () = assert!(core::mem::offset_of!(DxgkNodePerfData, max_transition_latency) == 0x28);
