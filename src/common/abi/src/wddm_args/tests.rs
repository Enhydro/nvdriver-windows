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
    // Identical under both candidate total sizes (0x38 natural /
    // 0x35 packed-sum); total size itself is UNDERIVABLE [D].
    assert_eq!(offset_of!(DxgkAdapterPerfData, power_state_override), 0x34);

    assert_eq!(size_of::<DxgkPointerFlags>(), 4);
    assert_eq!(offset_of!(DxgkPointerFlags, value), 0);
    assert_eq!(size_of::<DxgkSetPointerPositionFlags>(), 4);
    assert_eq!(offset_of!(DxgkSetPointerPositionFlags, value), 0);

    // Documented-syntax prefix offsets only; full size is
    // UNDERIVABLE (Flags member absent from the syntax block).
    assert_eq!(size_of::<DxgkArgCancelCommandPrefix>(), 112);
    assert_eq!(offset_of!(DxgkArgCancelCommandPrefix, context), 0);
    assert_eq!(offset_of!(DxgkArgCancelCommandPrefix, dma_buffer_size), 16);
    assert_eq!(
        offset_of!(DxgkArgCancelCommandPrefix, dma_buffer_private_data_size),
        40
    );
    assert_eq!(
        offset_of!(
            DxgkArgCancelCommandPrefix,
            patch_location_list_submission_length
        ),
        88
    );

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

    assert_eq!(size_of::<D3dgpuPhysicalAddress>(), 16);
    assert_eq!(offset_of!(D3dgpuPhysicalAddress, segment_id), 0);
    assert_eq!(offset_of!(D3dgpuPhysicalAddress, padding), 4);
    assert_eq!(offset_of!(D3dgpuPhysicalAddress, segment_offset), 8);
    assert_eq!(size_of::<DxgkPageTableUpdateAddress>(), 16);
    assert_eq!(size_of::<DxgkAdl>(), 16);
    assert_eq!(offset_of!(DxgkAdl, flags), 4);
    assert_eq!(offset_of!(DxgkAdl, base_page_number_or_pages), 8);

    assert_eq!(size_of::<DxgkBuildPagingBufferSegmentRef>(), 16);
    assert_eq!(size_of::<DxgkBuildPagingBufferInitDestination>(), 32);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferInitDestination, gpu_virtual_address),
        24
    );

    assert_eq!(size_of::<DxgkBuildPagingBufferTransfer>(), 64);
    assert_eq!(offset_of!(DxgkBuildPagingBufferTransfer, transfer_size), 16);
    assert_eq!(offset_of!(DxgkBuildPagingBufferTransfer, source), 24);
    assert_eq!(offset_of!(DxgkBuildPagingBufferTransfer, destination), 40);
    assert_eq!(offset_of!(DxgkBuildPagingBufferTransfer, flags), 56);
    assert_eq!(offset_of!(DxgkBuildPagingBufferTransfer, mdl_offset), 60);

    assert_eq!(size_of::<DxgkBuildPagingBufferFill>(), 40);
    assert_eq!(offset_of!(DxgkBuildPagingBufferFill, fill_pattern), 16);
    assert_eq!(offset_of!(DxgkBuildPagingBufferFill, destination), 24);

    assert_eq!(size_of::<DxgkBuildPagingBufferDiscardContent>(), 24);
    assert_eq!(offset_of!(DxgkBuildPagingBufferDiscardContent, flags), 8);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferDiscardContent, segment_id),
        12
    );
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferDiscardContent, segment_address),
        16
    );

    assert_eq!(size_of::<DxgkBuildPagingBufferReadPhysical>(), 16);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferReadPhysical, physical_address),
        8
    );
    assert_eq!(size_of::<DxgkBuildPagingBufferWritePhysical>(), 16);

    assert_eq!(size_of::<DxgkBuildPagingBufferMapApertureSegment>(), 56);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferMapApertureSegment, offset_in_pages),
        24
    );
    assert_eq!(offset_of!(DxgkBuildPagingBufferMapApertureSegment, mdl), 40);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferMapApertureSegment, mdl_offset),
        52
    );

    assert_eq!(size_of::<DxgkBuildPagingBufferUnmapApertureSegment>(), 48);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferUnmapApertureSegment, dummy_page),
        40
    );

    assert_eq!(size_of::<DxgkBuildPagingBufferSpecialLockTransfer>(), 72);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferSpecialLockTransfer, swizzling_range_id),
        60
    );
    assert_eq!(
        offset_of!(
            DxgkBuildPagingBufferSpecialLockTransfer,
            swizzling_range_data
        ),
        64
    );

    assert_eq!(size_of::<DxgkBuildPagingBufferInitContextResource>(), 40);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferInitContextResource, destination),
        8
    );

    assert_eq!(size_of::<DxgkBuildPagingBufferMapApertureSegment2>(), 72);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferMapApertureSegment2, adl),
        40
    );
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferMapApertureSegment2, flags),
        56
    );
    assert_eq!(
        offset_of!(
            DxgkBuildPagingBufferMapApertureSegment2,
            cpu_visible_address
        ),
        64
    );

    assert_eq!(size_of::<DxgkBuildPagingBufferTransferVirtual>(), 64);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferTransferVirtual, transfer_direction),
        48
    );
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferTransferVirtual, destination_page_table),
        56
    );

    assert_eq!(size_of::<DxgkBuildPagingBufferFillVirtual>(), 40);
    assert_eq!(
        offset_of!(
            DxgkBuildPagingBufferFillVirtual,
            destination_virtual_address
        ),
        32
    );

    assert_eq!(size_of::<DxgkBuildPagingBufferUpdatePageTable>(), 104);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferUpdatePageTable, page_table_address),
        16
    );
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferUpdatePageTable, page_table_entries),
        32
    );
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferUpdatePageTable, driver_protection),
        56
    );
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferUpdatePageTable, update_mode),
        80
    );
    assert_eq!(
        offset_of!(
            DxgkBuildPagingBufferUpdatePageTable,
            first_pte_virtual_address
        ),
        96
    );

    assert_eq!(size_of::<DxgkBuildPagingBufferFlushTlb>(), 40);
    assert_eq!(offset_of!(DxgkBuildPagingBufferFlushTlb, process), 16);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferFlushTlb, end_virtual_address),
        32
    );

    assert_eq!(size_of::<DxgkBuildPagingBufferCopyRange>(), 32);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferCopyRange, dst_page_table_address),
        16
    );
    assert_eq!(size_of::<DxgkBuildPagingBufferCopyPageTableEntries>(), 16);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferCopyPageTableEntries, ranges),
        8
    );

    assert_eq!(
        size_of::<DxgkBuildPagingBufferUpdateContextAllocation>(),
        32
    );
    assert_eq!(
        offset_of!(
            DxgkBuildPagingBufferUpdateContextAllocation,
            driver_private_data_size
        ),
        24
    );

    assert_eq!(size_of::<DxgkBuildPagingBufferNotifyResidency>(), 32);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferNotifyResidency, physical_address),
        8
    );
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferNotifyResidency, resident),
        24
    );

    // DXGK_NODE_PERFDATA natural size derived from the Learn syntax
    // block (3x ULONGLONG + 3x ULONG + pad + ULONGLONG): the KMD
    // NodePerfData guard must reject buffers below this size.
    assert_eq!(size_of::<DxgkNodePerfData>(), 0x30);
    assert_eq!(offset_of!(DxgkNodePerfData, frequency), 0x00);
    assert_eq!(offset_of!(DxgkNodePerfData, max_frequency), 0x08);
    assert_eq!(offset_of!(DxgkNodePerfData, max_frequency_oc), 0x10);
    assert_eq!(offset_of!(DxgkNodePerfData, voltage), 0x18);
    assert_eq!(offset_of!(DxgkNodePerfData, voltage_max_oc), 0x20);
    assert_eq!(offset_of!(DxgkNodePerfData, max_transition_latency), 0x28);
}

#[test]
fn documented_flag_and_enum_values() {
    // [D] Bit positions and enum ordinals as documented.
    assert_eq!(DISPLAY_ADAPTER_HW_ID, 0xFFFF_FFFF);
    assert_eq!(SETPOINTERPOSITION_FLAG_VISIBLE, 0x1);
    assert_eq!(SETPOINTERPOSITION_FLAG_PROCEDURAL, 0x2);
    assert_eq!(SETPOINTERPOSITION_FLAG_RESERVED_MASK, 0xFFFF_FFFC);
    assert_eq!(POINTER_FLAG_MONOCHROME, 0x1);
    assert_eq!(POINTER_FLAG_COLOR, 0x2);
    assert_eq!(POINTER_FLAG_MASKED_COLOR, 0x4);
    assert_eq!(POINTER_FLAG_RESERVED_MASK, 0xFFFF_FFF8);
    assert_eq!(VIDPN_HW_CAP_RESERVED_MASK, 0xFFFF_FFC0);
    assert_eq!(QUERYADAPTERINFOTYPE_SCANOUT_CAPS, 33);
    assert_eq!(QUERYADAPTERINFOTYPE_PAGINGPROCESSGPUVASIZE, 48);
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
    assert_eq!(BUILD_PAGING_OPERATION_TRANSFER, 0);
    assert_eq!(BUILD_PAGING_OPERATION_VIRTUAL_TRANSFER, 8);
    assert_eq!(BUILD_PAGING_OPERATION_NOTIFY_RESIDENCY, 15);
    assert_eq!(BUILD_PAGING_OPERATION_SIGNAL_MONITORED_FENCE, 16);
    assert_eq!(BUILD_PAGING_OPERATION_MAP_APERTURE_SEGMENT2, 17);
    assert_eq!(BUILD_PAGING_OPERATION_NOTIFY_FENCE_RESIDENCY, 18);
    assert_eq!(BUILD_PAGING_OPERATION_MAP_MMU, 19);
    assert_eq!(BUILD_PAGING_OPERATION_UNMAP_MMU, 20);
    assert_eq!(BUILD_PAGING_OPERATION_NOTIFY_RESIDENCY2, 21);
    assert_eq!(BUILD_PAGING_OPERATION_RESERVED22, 22);
    assert_eq!(BUILD_PAGING_OPERATION_TRANSFER2, 23);
    assert_eq!(BUILD_PAGING_OPERATION_FILL2, 24);
    assert_eq!(BUILD_PAGING_OPERATION_DISCARD_CONTENT2, 25);
    assert_eq!(ADL_FLAG_CONTIGUOUS, 0x1);
    assert_eq!(NOTIFYRESIDENCY_RESIDENT, 0x1);
}

#[test]
fn single_word_arg_wrappers_are_pinned() {
    assert_eq!(size_of::<DxgkSegmentBankPreference>(), 4);
    assert_eq!(offset_of!(DxgkSegmentBankPreference, value), 0);
    assert_eq!(size_of::<DxgkSegmentPreference>(), 4);
    assert_eq!(offset_of!(DxgkSegmentPreference, value), 0);
    assert_eq!(size_of::<DxgkPageTableUpdateAddress>(), 16);
    assert_eq!(offset_of!(DxgkPageTableUpdateAddress, words), 0);
    assert_eq!(size_of::<DxgkAdlFlags>(), 4);
    assert_eq!(offset_of!(DxgkAdlFlags, value), 0);
    assert_eq!(size_of::<DxgkContextInfoCaps>(), 4);
    assert_eq!(offset_of!(DxgkContextInfoCaps, value), 0);
}

#[test]
fn build_paging_buffer_write_physical_layout() {
    assert_eq!(size_of::<DxgkBuildPagingBufferWritePhysical>(), 16);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferWritePhysical, segment_id),
        0
    );
    assert_eq!(offset_of!(DxgkBuildPagingBufferWritePhysical, _pad0), 4);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferWritePhysical, physical_address),
        8
    );
}

#[test]
fn build_paging_buffer_fill_virtual_layout() {
    assert_eq!(size_of::<DxgkBuildPagingBufferFillVirtual>(), 40);
    assert_eq!(offset_of!(DxgkBuildPagingBufferFillVirtual, allocation), 0);
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferFillVirtual, allocation_offset_in_bytes),
        8
    );
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferFillVirtual, fill_size_in_bytes),
        16
    );
    assert_eq!(
        offset_of!(DxgkBuildPagingBufferFillVirtual, fill_pattern),
        24
    );
    assert_eq!(offset_of!(DxgkBuildPagingBufferFillVirtual, _pad0), 28);
    assert_eq!(
        offset_of!(
            DxgkBuildPagingBufferFillVirtual,
            destination_virtual_address
        ),
        32
    );
}

#[test]
fn build_paging_buffer_update_context_allocation_layout() {
    assert_eq!(
        size_of::<DxgkBuildPagingBufferUpdateContextAllocation>(),
        32
    );
    assert_eq!(
        offset_of!(
            DxgkBuildPagingBufferUpdateContextAllocation,
            context_allocation
        ),
        0
    );
    assert_eq!(
        offset_of!(
            DxgkBuildPagingBufferUpdateContextAllocation,
            context_allocation_size
        ),
        8
    );
    assert_eq!(
        offset_of!(
            DxgkBuildPagingBufferUpdateContextAllocation,
            driver_private_data
        ),
        16
    );
    assert_eq!(
        offset_of!(
            DxgkBuildPagingBufferUpdateContextAllocation,
            driver_private_data_size
        ),
        24
    );
}
