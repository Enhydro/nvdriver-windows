//! Adapter-info, child/monitor discovery, and metadata DDI implementations.

use crate::dxgk::{
    ddi_count, display_hooks, paging_counters, perf_availability, record_if_changed,
    DxgkArgQueryAdapterInfo, DxgkChildStatus, DxgkDeviceDescriptor, GspLockGuard,
    WddmAdapterContext, DDI_COUNT,
};
use crate::klog;
use crate::nt::{
    DbgPrintEx, ExAllocatePool2, ExFreePoolWithTag, Handle, NtStatusRaw, Pvoid, DPFLTR_ERROR_LEVEL,
    DPFLTR_IHVVIDEO_ID, NVWIN_POOL_TAG, POOL_FLAG_NON_PAGED,
};
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use nv_win_abi::le::u64_at;
use nv_win_abi::wddm::{
    QueryAdapterInfoType, UMDRIVERPRIVATE_COMPACT_SIZE, UMDRIVERPRIVATE_SIZE_582,
    UMDRIVERPRIVATE_SIZE_621,
};
use nv_win_abi::NtStatus;
use nv_win_core::gpu::chip_arch::ArchFamily;
use nv_win_core::rmapi::{
    fill_driver_caps_baseline, fill_gpu_mmu_caps, fill_node_metadata, fill_page_table_level_desc,
    fill_query_segment4_header, fill_segment_descriptor4, fill_umdriver_private_vram,
};

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_dispatch_io_request(
    _miniport_device_context: Pvoid,
    _vid_pn_source_id: u32,
    _video_request_packet: Pvoid,
) -> NtStatusRaw {
    NtStatus::NOT_SUPPORTED.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_query_child_relations(
    miniport_device_context: Pvoid,
    child_relations: Pvoid,
    child_relations_size: u32,
) -> NtStatusRaw {
    // Exact x64 WDK `sizeof(DXGK_CHILD_DESCRIPTOR) == 0x1c` (28 B).
    // `StartDevice` reports `*number_of_children = 1`, so `dxgkrnl` allocates `2 * 0x1c = 0x38` B
    // (1 child descriptor + 1 zero-terminated `TypeUninitialized` sentinel).
    const CHILD_DESC_SIZE: usize = 0x1c;
    if miniport_device_context.is_null()
        || child_relations.is_null()
        || (child_relations_size as usize) < CHILD_DESC_SIZE * 2
    {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: child_relations_size was validated >= 2*CHILD_DESC_SIZE at entry above; buffer is dxgkrnl-owned with that size
    let buf = unsafe {
        core::slice::from_raw_parts_mut(child_relations.cast::<u8>(), child_relations_size as usize)
    };
    for b in buf.iter_mut() {
        *b = core::hint::black_box(0);
    }
    // Entry 0 (answers decided by `child_model`/`vidpn_model`, serialized here):
    // TypeVideoOutput (1), DisplayPortExternal (10), MOA_NONE (1),
    // HpdAwarenessAlwaysConnected (1), AcpiUid = 0, ChildUid = child_uid(0).
    // Fix (4) per VIDPN_STUB_FIXES: the serialized value was always
    // AlwaysConnected; the stale "Polled (3)" comment is corrected.
    let child_uid = nv_win_core::gpu::display::child_model::child_uid(0);
    buf[0x00..0x04].copy_from_slice(&1u32.to_le_bytes()); // ChildDeviceType = TypeVideoOutput
    buf[0x04..0x08].copy_from_slice(&10u32.to_le_bytes()); // InterfaceTechnology = DisplayPortExternal
    buf[0x08..0x0c].copy_from_slice(&1u32.to_le_bytes()); // MonitorOrientationAwareness = D3DKMDT_MOA_NONE
    buf[0x0c] = 0; // SupportsSdtvModes = FALSE
    buf[0x10..0x14].copy_from_slice(&1u32.to_le_bytes()); // HpdAwareness = HpdAwarenessAlwaysConnected (1): dxgkrnl never polls child status
    buf[0x14..0x18].copy_from_slice(&0u32.to_le_bytes()); // AcpiUid = 0
    buf[0x18..0x1c].copy_from_slice(&child_uid.to_le_bytes()); // ChildUid = child_model::child_uid(0)
    klog::record(b"ChildRel", u64::from(child_relations_size), 0, 0, 0);
    let _policy = nv_win_core::gpu::display::vidpn_model::child_policy_always_connected();
    klog::record(b"KdHpd", u64::from(child_uid), 1, 10, 0);
    // MST log-only decision (`mst_topology_model`): single direct stream.
    let rad = nv_win_core::gpu::display::mst_topology_model::Rad::direct();
    let mut rad_buf = [0u8; 8];
    let rad_len =
        nv_win_core::gpu::display::mst_topology_model::encode_rad(&rad, &mut rad_buf).unwrap_or(0);
    let rad_crc = nv_win_core::gpu::display::mst_topology_model::crc4_itu(
        rad_buf.get(..rad_len).unwrap_or(&[]),
    );
    static MST_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let mst_key = (rad_len as u64) | ((rad_crc as u64) << 8) | ((rad.is_direct() as u64) << 16);
    record_if_changed(
        &MST_LAST,
        b"KdMstLp",
        mst_key,
        u64::from(rad.is_direct()),
        rad_len as u64,
        u64::from(rad_crc),
        0,
    );
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_query_child_status(
    miniport_device_context: Pvoid,
    child_status: *mut DxgkChildStatus,
    _non_destructive_only: u8,
) -> NtStatusRaw {
    ddi_count(4);
    if miniport_device_context.is_null() || child_status.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &*miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: child_status is the dxgkrnl-owned DXGK_CHILD_STATUS for this query (null-checked at entry)
    let uid = unsafe { (*child_status).child_uid };
    // Connection answer decided by `child_model::answer_status`. The query
    // itself is the poll (AlwaysConnected children are assumed present, so
    // the answer is Connected/Disconnected from presence, never UnknownYet).
    // Head-0 connection is derived from the WI-7 hotplug FSM through
    // display_state (AlwaysConnected -> connected, byte-identical today);
    // other UIDs keep the existing head fallback.
    let present = if uid == nv_win_core::gpu::display::child_model::child_uid(0) {
        // SAFETY: state_lock was initialized at AddDevice before first use;
        // brief DISPATCH hold around a pure FSM query (no allocation/RPC/wait).
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        ctx.display_state.child_connected_for_query()
    } else {
        ctx.display
            .heads
            .iter()
            .any(|h| h.target_uid == uid && h.connected)
    };
    let answer = nv_win_core::gpu::display::child_model::answer_status(true, present);
    let connected = answer == nv_win_core::gpu::display::child_model::ConnectAnswer::Connected;
    // DP link log-only decision (`dp_link_model::handle_hpd`): a present
    // child maps to the long-pulse reprobe decision, absent to a short
    // pulse with no link-status update. No retrain is executed here.
    let hpd_event = if present {
        nv_win_core::gpu::display::dp_link_model::HpdEvent::LongPulse
    } else {
        nv_win_core::gpu::display::dp_link_model::HpdEvent::ShortPulse { irq_vector: 0 }
    };
    let hpd_action = nv_win_core::gpu::display::dp_link_model::handle_hpd(hpd_event, false);
    static DPLINK_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let dplink_key = u64::from(uid) | ((present as u64) << 32) | ((hpd_action as u64) << 40);
    record_if_changed(
        &DPLINK_LAST,
        b"KdDpLink",
        dplink_key,
        u64::from(uid),
        u64::from(present),
        hpd_action as u64,
        0,
    );
    // Union member selected by Type (dispmprt.h DXGK_CHILD_STATUS):
    // Connection -> HotPlug.Connected; Rotation -> Angle (0 = identity,
    // this KMD never rotates); Miracast -> Connected = FALSE (no session).
    // Other types leave the union untouched.
    // SAFETY: child_status is the dxgkrnl-owned DXGK_CHILD_STATUS for this query (null-checked at entry)
    let status_type = unsafe { (*child_status).r#type };
    match status_type {
        nv_win_abi::wddm_args::CHILD_STATUS_CONNECTION => {
            // SAFETY: child_status is the dxgkrnl-owned DXGK_CHILD_STATUS for this query (null-checked at entry)
            unsafe { (*child_status).value = u8::from(connected) };
        }
        // Rotation.Angle = 0 (identity; this KMD never rotates).
        nv_win_abi::wddm_args::CHILD_STATUS_ROTATION => {
            // SAFETY: child_status is the dxgkrnl-owned DXGK_CHILD_STATUS for this query (null-checked at entry)
            unsafe { (*child_status).value = 0 };
        }
        // Miracast.Connected = FALSE (no wireless session exists).
        nv_win_abi::wddm_args::CHILD_STATUS_MIRACAST_CONNECTION => {
            // SAFETY: child_status is the dxgkrnl-owned DXGK_CHILD_STATUS for this query (null-checked at entry)
            unsafe { (*child_status).value = 0 };
        }
        _ => {}
    }
    klog::record(b"ChildStat", u64::from(uid), u64::from(connected), 0, 0);
    // P-GLM-16 one-run flap diagnosis (observability only): cumulative
    // CONNECTION-type answer counts plus non-primary-uid queries,
    // snapshotted every 1024 calls as QcsC(total, conn, disc, otherUid).
    // A flapping child shows conn/disc both growing for the primary
    // uid; a stable child shows only conn growing.
    static QCS_TOTAL: AtomicU32 = AtomicU32::new(0);
    static QCS_CONN: AtomicU32 = AtomicU32::new(0);
    static QCS_DISC: AtomicU32 = AtomicU32::new(0);
    static QCS_OTHERUID: AtomicU32 = AtomicU32::new(0);
    let qcs_total = QCS_TOTAL.fetch_add(1, Ordering::Relaxed) + 1;
    if status_type == nv_win_abi::wddm_args::CHILD_STATUS_CONNECTION {
        if connected {
            QCS_CONN.fetch_add(1, Ordering::Relaxed);
        } else {
            QCS_DISC.fetch_add(1, Ordering::Relaxed);
        }
    }
    if uid != nv_win_core::gpu::display::child_model::child_uid(0) {
        QCS_OTHERUID.fetch_add(1, Ordering::Relaxed);
    }
    if qcs_total % 1024 == 0 {
        klog::record(
            b"QcsC",
            u64::from(qcs_total),
            u64::from(QCS_CONN.load(Ordering::Relaxed)),
            u64::from(QCS_DISC.load(Ordering::Relaxed)),
            u64::from(QCS_OTHERUID.load(Ordering::Relaxed)),
        );
    }
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_query_device_descriptor(
    miniport_device_context: Pvoid,
    _child_uid: u32,
    descriptor: *mut DxgkDeviceDescriptor,
) -> NtStatusRaw {
    // `STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA`: tells dxgkrnl the EDID has no block at this offset (it asks
    // for extension blocks after block 0 and treats any other failure as an unusable monitor).
    // Numeric pinned 2026-12-12 (G5-7 F1): MS-ERREF + WinSDK
    // ntstatus.h give 0xC01D0008; the previous 0xC0262507 was an
    // unverified memory value (actually a Win32 PVP error code).
    const STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA: NtStatusRaw =
        NtStatus::MONITOR_NO_MORE_DESCRIPTOR_DATA.raw();
    if miniport_device_context.is_null() || descriptor.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &*miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: descriptor is the dxgkrnl-owned query-descriptor argument valid for this call (null-checked at entry)
    let desc = unsafe { &*descriptor };
    if desc.descriptor_buffer.is_null() || desc.descriptor_length == 0 {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: descriptor_length was checked nonzero at entry above; buffer is dxgkrnl-owned with exactly that length
    let out = unsafe {
        core::slice::from_raw_parts_mut(
            desc.descriptor_buffer.cast::<u8>(),
            desc.descriptor_length as usize,
        )
    };
    // Slice decision by `child_model::query_descriptor` over the retained
    // validated extent; bytes are copied from `display_state.edid_retained`
    // under state_lock. With no validated retention source the existing
    // synthetic block fallback is preserved byte-for-byte.
    let off = desc.descriptor_offset as usize;
    let connected = _child_uid == nv_win_core::gpu::display::child_model::child_uid(0)
        || ctx
            .display
            .heads
            .iter()
            .any(|h| h.target_uid == _child_uid && h.connected);
    let status = display_hooks::serve_device_descriptor(
        ctx,
        connected,
        off,
        desc.descriptor_length as usize,
        out,
    );
    klog::record(
        b"QDevDesc",
        u64::from(_child_uid),
        u64::from(desc.descriptor_offset),
        u64::from(desc.descriptor_length),
        u64::from(status as u32),
    );
    status
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_query_adapter_info(
    miniport_device_context: Pvoid,
    query: *mut DxgkArgQueryAdapterInfo,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || query.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &*miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: query is the dxgkrnl-owned DXGKARG_QUERYADAPTERINFO for this call, null-checked at handler entry
    let q = unsafe { &mut *query };
    let status = match QueryAdapterInfoType::from_raw(q.r#type) {
        Some(QueryAdapterInfoType::UmDriverPrivate) => {
            let valid_size = matches!(
                q.output_data_size as usize,
                UMDRIVERPRIVATE_SIZE_621 | UMDRIVERPRIVATE_SIZE_582 | UMDRIVERPRIVATE_COMPACT_SIZE
            );
            if !q.output_data.is_null() && q.output_data_size == 12 {
                // `[O]` d3d10warp `UMAdapter::OpenCommon` queries UMDRIVERPRIVATE with a 12-byte buffer (adapter+0x80);
                // the Microsoft Basic Render Driver answers `{2, 0x3200, 1}` (observed with cdb on vm-target, meaning of
                // the first two dwords not decoded). `+8` is the flags dword WARP tests (`& 5` selects the virtual-GPUVA
                // `CreateContextVirtual` path, the 8-byte `{3,2}` escape is used when bit 3 is clear).
                // SAFETY: output_data is non-null with size exactly 12 checked immediately above; the three unaligned u32 writes stay within it
                unsafe {
                    let p = q.output_data.cast::<u32>();
                    core::ptr::write_unaligned(p, 2);
                    core::ptr::write_unaligned(p.add(1), 0x3200);
                    core::ptr::write_unaligned(p.add(2), 1);
                }
                klog::record(b"WarpQai0", 12, 0, 0, 0);
                NtStatus::SUCCESS.raw()
            } else if q.output_data.is_null() || !valid_size {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                // On live Windows dxgkrnl, D3DKMTQueryAdapterInfo(UMDRIVERPRIVATE) passes the
                // caller's NVDA/NV** header in pInputData while pOutputData starts zeroed.
                if !q.input_data.is_null() && q.input_data_size >= 0x10 && out.len() >= 0x10 {
                    let inp =
                        // SAFETY: input_data_size >= 0x10 and output_data_size >= 0x10 were checked immediately above; the 16-byte input header slice stays within both
                        unsafe { core::slice::from_raw_parts(q.input_data.cast::<u8>(), 0x10) };
                    out[..0x10].copy_from_slice(inp);
                }
                match fill_umdriver_private_vram(
                    ctx.adapter.identity,
                    1,
                    ctx.rm_server.gpu_id(),
                    ctx.rm_server.probed_vram(),
                    out,
                ) {
                    Ok(()) => {
                        if out.len() >= 0xccb4 && ctx.adapter_luid != 0 {
                            out[0xccac..0xccb4].copy_from_slice(&ctx.adapter_luid.to_le_bytes());
                        }
                        NtStatus::SUCCESS.raw()
                    }
                    Err(nv_err) => NtStatus::from_nv_status(nv_err).raw(),
                }
            }
        }
        Some(QueryAdapterInfoType::DriverCaps) => {
            if q.output_data.is_null() || q.output_data_size == 0 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                match fill_driver_caps_baseline(out) {
                    Ok(()) => NtStatus::SUCCESS.raw(),
                    Err(nv_err) => NtStatus::from_nv_status(nv_err).raw(),
                }
            }
        }
        Some(QueryAdapterInfoType::NumPowerComponents) => {
            if q.output_data.is_null() || q.output_data_size < 4 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: output_data_size >= 4 and non-null output_data were checked at the branch head above
                unsafe { *q.output_data.cast::<u32>() = 0 };
                NtStatus::SUCCESS.raw()
            }
        }
        Some(
            QueryAdapterInfoType::QuerySegment
            | QueryAdapterInfoType::QuerySegment2
            | QueryAdapterInfoType::QuerySegment3
            | QueryAdapterInfoType::QuerySegment4,
        ) => {
            if q.output_data.is_null() || q.output_data_size < 0x28 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                // Save caller-provided pSegmentDescriptor (+0x08) and stride (+0x20) before writing header.
                let desc_ptr = u64_at(out, 0x08).unwrap_or(0) as *mut u8;
                let in_stride = u64_at(out, 0x20).unwrap_or(0);
                klog::record_u64x2(b"Seg4Arg", desc_ptr as u64, in_stride);
                // Geometry cross-check via `vram_vaspace_model` (descriptor
                // bytes themselves stay with the rmapi writers below).
                let vram_total = ctx.rm_server.probed_vram().unwrap_or(ctx.adapter.bar1.size);
                let (visible_size, invisible_size) =
                    nv_win_core::gpu::vram_vaspace_model::visible_invisible_sizes(
                        vram_total,
                        ctx.adapter.bar1.size,
                    );
                klog::record(
                    b"KdSegGeo",
                    visible_size,
                    invisible_size,
                    ctx.adapter.bar1.size,
                    vram_total,
                );
                match fill_query_segment4_header(out) {
                    Ok(()) => {
                        let stride = u64_at(out, 0x20).unwrap_or(0) as usize;
                        if !desc_ptr.is_null() && stride >= 0x58 {
                            // SAFETY: desc_ptr/stride come from the caller-provided segment descriptor fields read above under the >= 0x28 size guard; stride >= 0x58 checked before this slice
                            let s0 = unsafe { core::slice::from_raw_parts_mut(desc_ptr, stride) };
                            let _ = fill_segment_descriptor4(
                                0,
                                ctx.adapter.bar1.physical_address,
                                ctx.adapter.bar1.size,
                                s0,
                            );
                            // SAFETY: desc_ptr/stride come from the caller-provided segment descriptor fields read above under the >= 0x28 size guard; stride >= 0x58 checked before this slice
                            let s1 = unsafe {
                                core::slice::from_raw_parts_mut(desc_ptr.add(stride), stride)
                            };
                            let _ = fill_segment_descriptor4(
                                1,
                                ctx.adapter.bar1.physical_address,
                                ctx.adapter.bar1.size,
                                s1,
                            );
                        }
                        NtStatus::SUCCESS.raw()
                    }
                    Err(nv_err) => NtStatus::from_nv_status(nv_err).raw(),
                }
            }
        }
        Some(QueryAdapterInfoType::GpuMmuCaps) => {
            if q.output_data.is_null() || q.output_data_size == 0 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                match fill_gpu_mmu_caps(ctx.adapter.identity, out) {
                    Ok(()) => NtStatus::SUCCESS.raw(),
                    Err(nv_err) => NtStatus::from_nv_status(nv_err).raw(),
                }
            }
        }
        Some(QueryAdapterInfoType::PageTableLevelDesc) => {
            if q.output_data.is_null() || q.output_data_size < 0x14 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                let level_index = if !q.input_data.is_null() && q.input_data_size >= 2 {
                    // SAFETY: input_data is non-null with input_data_size >= 2 checked at the branch head above
                    unsafe { *q.input_data.cast::<u16>() }
                } else {
                    0
                };
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                match fill_page_table_level_desc(level_index, out) {
                    Ok(()) => NtStatus::SUCCESS.raw(),
                    Err(nv_err) => NtStatus::from_nv_status(nv_err).raw(),
                }
            }
        }
        Some(QueryAdapterInfoType::PhysicalAdapterCaps) => {
            if q.output_data.is_null() || q.output_data_size < 0x14 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                let in_handle = u64_at(out, 0x08).unwrap_or(0);
                let dev_handle = ctx.dxgk_interface.device_handle as u64;
                klog::record_u64x2(b"PhysAdpH", in_handle, dev_handle);
                out.fill(0);
                // +0x00: NumExecutionNodes = 3, +0x02: PagingNodeIndex = 2
                out[0x00..0x02].copy_from_slice(&4u16.to_le_bytes());
                out[0x02..0x04].copy_from_slice(&2u16.to_le_bytes());
                // +0x08: DxgkPhysicalAdapterHandle = DXGKRNL_INTERFACE.DeviceHandle
                out[0x08..0x10].copy_from_slice(&dev_handle.to_le_bytes());
                // +0x10: Flags = GpuMmuSupported (bit 1 = 0x2)
                out[0x10..0x14].copy_from_slice(&0x2u32.to_le_bytes());
                NtStatus::SUCCESS.raw()
            }
        }
        Some(QueryAdapterInfoType::DisplayDriverCapsExt) => {
            if q.output_data.is_null() || q.output_data_size < 4 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: output_data_size >= 4 and non-null output_data were checked at the branch head above
                unsafe { *q.output_data.cast::<u32>() = 0 };
                NtStatus::SUCCESS.raw()
            }
        }
        Some(QueryAdapterInfoType::QueryColorimetryOverrides) => {
            if q.output_data.is_null() || q.output_data_size == 0 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                // Zeroed DXGK_COLORIMETRY signals "no EDID colorimetry overrides".
                out.fill(0);
                NtStatus::SUCCESS.raw()
            }
        }
        Some(QueryAdapterInfoType::NodePerfData) => {
            // F4: guard at the full documented struct size, derived from
            // the Learn syntax block (3x ULONGLONG + 3x ULONG + pad +
            // ULONGLONG = 0x30 natural) and pinned by the
            // `DxgkNodePerfData` layout asserts in nv-win-abi — not the
            // former 0x20, which accepted undersized buffers.
            // IRQL: PASSIVE_LEVEL (DxgkDdiQueryAdapterInfo contract).
            if q.output_data.is_null()
                || q.output_data_size
                    < core::mem::size_of::<nv_win_abi::wddm_args::DxgkNodePerfData>() as u32
            {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                out.fill(0);
                // DXGK_NODE_PERFDATA (0x30 B): `node_perf_from` keeps the
                // current Frequency live-only and the maxima as labelled
                // policy ceilings. T2: the pointer-bearing CLK_GET_INFO
                // reply shape is unvalidated, so the live clock argument is
                // None -> Frequency wire 0 + KdNodeNF availability marker,
                // never a policy ceiling masquerading as a current reading.
                // Utilization fields stay zero: no real submissions exist
                // yet (see TASKMGR_GPU_TELEMETRY.md). Voltages/latency stay
                // unavailable (0 from the initial fill).
                let arch = ctx
                    .adapter
                    .identity
                    .map_or(ArchFamily::Blackwell2, |id| id.arch_family);
                let policy = nv_win_core::gpu::nvml_policy_model::policy_for(arch);
                let node = nv_win_core::gpu::telemetry::node_perf_from(&policy, None);
                out[0x00..0x08].copy_from_slice(&node.frequency_hz.unwrap_or(0).to_le_bytes());
                out[0x08..0x10].copy_from_slice(&node.max_frequency_hz.unwrap_or(0).to_le_bytes());
                out[0x10..0x18]
                    .copy_from_slice(&node.max_frequency_oc_hz.unwrap_or(0).to_le_bytes());
                out[0x18..0x1c].copy_from_slice(&node.voltage_mv.unwrap_or(0).to_le_bytes());
                out[0x1c..0x20].copy_from_slice(&node.voltage_max_mv.unwrap_or(0).to_le_bytes());
                out[0x20..0x24].copy_from_slice(&node.voltage_max_oc_mv.unwrap_or(0).to_le_bytes());
                out[0x28..0x30]
                    .copy_from_slice(&node.max_transition_latency.unwrap_or(0).to_le_bytes());
                perf_availability::record_node_perf_availability(&node);
                NtStatus::SUCCESS.raw()
            }
        }
        Some(QueryAdapterInfoType::AdapterPerfData) => {
            // Packed `#pragma pack(push, 1)` in `d3dkmdt.h:1493..2501` -> `sizeof(DXGK_ADAPTER_PERFDATA) == 0x35`.
            // T1 measurement note (spec §6/T1, §8 item 1): natural-alignment
            // size is 0x38 per the public struct; field offsets this handler
            // writes (<= +0x33) agree under both packings. The 0x35 guard is
            // kept until targeted-WDK `sizeof` evidence is recorded; do not
            // change the wire boundary on spec text alone.
            // IRQL: PASSIVE_LEVEL (DxgkDdiQueryAdapterInfo contract; the
            // live-temperature RPC below already requires PASSIVE).
            if q.output_data.is_null() || q.output_data_size < 0x35 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                let mut temp_deci_c: Option<u32> = None;
                if !ctx.gsp_session.is_null() {
                    const THERM_BUF_LEN: usize = 0xcfc;
                    // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
                    let raw = unsafe {
                        ExAllocatePool2(POOL_FLAG_NON_PAGED, THERM_BUF_LEN, NVWIN_POOL_TAG)
                    };
                    if !raw.is_null() {
                        let ctx_mut =
                            // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
                            unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
                        // SAFETY: raw is the non-null THERM_BUF_LEN pool block checked immediately above; the slice length matches the allocation exactly
                        let scratch = unsafe {
                            core::slice::from_raw_parts_mut(raw.cast::<u8>(), THERM_BUF_LEN)
                        };
                        let _gsp_guard = GspLockGuard::acquire(&ctx_mut.gsp_lock);
                        if !ctx_mut.gsp_session.is_null() {
                            // SAFETY: gsp_session was null-checked immediately above; this is the live pool session for this adapter
                            let gsp = unsafe { &mut *ctx_mut.gsp_session };
                            // SAFETY: per query_live_temp_deci_c's contract; gsp session non-null checked immediately above and scratch is the checked pool block
                            if let Some(t) = unsafe {
                                gsp.query_live_temp_deci_c(&mut ctx_mut.bar0_map, scratch)
                            } {
                                temp_deci_c = Some(t);
                            }
                        }
                        drop(_gsp_guard);
                        // SAFETY: raw is the matching ExAllocatePool2 block freed exactly once here
                        unsafe { ExFreePoolWithTag(raw, NVWIN_POOL_TAG) };
                    }
                }
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                out.fill(0);
                // DXGK_ADAPTER_PERFDATA (d3dkmdt.h, 0x38 B), assembled by
                // `telemetry::adapter_perfdata_from`: current memory clock,
                // fan RPM, and power come ONLY from live snapshot values
                // (none seated yet except gsp temperature -> wire 0 plus
                // KdMemNA/KdPwrNA/KdFanNA availability markers), while
                // MaxMemoryFrequency/MaxMemoryFrequencyOC carry only the
                // labelled policy ceiling. The previous fixed Power=73
                // placeholder is gone; no fake telemetry.
                // +0x00 MemoryFrequency, +0x08 MaxMemoryFrequency, +0x10 MaxMemoryFrequencyOC,
                // +0x28 FanRPM, +0x2c Power (0.1%), +0x30 Temperature (0.1 C)
                let arch = ctx
                    .adapter
                    .identity
                    .map_or(ArchFamily::Blackwell2, |id| id.arch_family);
                let policy = nv_win_core::gpu::nvml_policy_model::policy_for(arch);
                let snapshot = nv_win_core::gpu::telemetry::GpuTelemetrySnapshot {
                    temperature_deci_c: temp_deci_c,
                    memory_clock_khz: None,
                    max_memory_frequency_hz: None,
                    max_memory_frequency_oc_hz: None,
                    ..nv_win_core::gpu::telemetry::GpuTelemetrySnapshot::default()
                };
                let perf = nv_win_core::gpu::telemetry::adapter_perfdata_from(&policy, &snapshot);
                out[0x00..0x08]
                    .copy_from_slice(&perf.memory_frequency_hz.unwrap_or(0).to_le_bytes());
                out[0x08..0x10]
                    .copy_from_slice(&perf.max_memory_frequency_hz.unwrap_or(0).to_le_bytes());
                out[0x10..0x18]
                    .copy_from_slice(&perf.max_memory_frequency_oc_hz.unwrap_or(0).to_le_bytes());
                out[0x28..0x2c].copy_from_slice(&perf.fan_rpm.unwrap_or(0).to_le_bytes());
                out[0x2c..0x30]
                    .copy_from_slice(&perf.power_tenths_percent.unwrap_or(0).to_le_bytes());
                out[0x30..0x34]
                    .copy_from_slice(&perf.temperature_deci_c.unwrap_or(0).to_le_bytes());
                // The wire has no validity bit, so a failed live read and a
                // real 0.0 C both emit zero above. Distinguish them in the
                // klog (spec §3 rule 2): the helper logs availability
                // transitions only (a=1 unavailable, a=0 recovered,
                // b=value at the transition). The live GSP temperature read
                // above remains the one real source; no fallback is invented.
                perf_availability::record_adapter_perf_availability(temp_deci_c, &perf);
                NtStatus::SUCCESS.raw()
            }
        }
        Some(QueryAdapterInfoType::AdapterPerfDataCaps) => {
            if q.output_data.is_null() || q.output_data_size < 0x1c {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                out.fill(0);
                // Static maxima from `telemetry::caps_from_policy` (T1,
                // docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md §6): thermal
                // trips pass through as labelled POLICY values; every
                // field with no validated source is `None` here and
                // emitted as wire zero (unavailable), never a constant.
                // No probed PCIe generation/lane source is seated in
                // this handler yet, so MaxPCIEBandwidth stays
                // unavailable instead of a policy-ceiling guess.
                // IRQL: PASSIVE_LEVEL (DxgkDdiQueryAdapterInfo contract).
                let arch_caps = ctx
                    .adapter
                    .identity
                    .map_or(ArchFamily::Blackwell2, |id| id.arch_family);
                let policy_caps = nv_win_core::gpu::nvml_policy_model::policy_for(arch_caps);
                klog::record(
                    b"KdAdpCap",
                    u64::from(policy_caps.thermal.slowdown_deci_c),
                    u64::from(policy_caps.thermal.shutdown_deci_c),
                    u64::from(policy_caps.clocks.memory_max_khz),
                    u64::from(policy_caps.clocks.graphics_max_khz),
                );
                let caps = nv_win_core::gpu::telemetry::caps_from_policy(&policy_caps, None, None);
                // DXGK_ADAPTER_PERFDATACAPS (public layout, 0x1c B):
                // MaxMemoryBandwidth +0x00, MaxPCIEBandwidth +0x08,
                // MaxFanRPM +0x10, TemperatureMax +0x14,
                // TemperatureWarning +0x18.
                out[0x00..0x08]
                    .copy_from_slice(&caps.max_memory_bandwidth_bytes.unwrap_or(0).to_le_bytes());
                out[0x08..0x10]
                    .copy_from_slice(&caps.max_pcie_bandwidth_bytes.unwrap_or(0).to_le_bytes());
                out[0x10..0x14].copy_from_slice(&caps.max_fan_rpm.unwrap_or(0).to_le_bytes());
                out[0x14..0x18]
                    .copy_from_slice(&caps.temperature_max_deci_c.unwrap_or(0).to_le_bytes());
                out[0x18..0x1c]
                    .copy_from_slice(&caps.temperature_warning_deci_c.unwrap_or(0).to_le_bytes());
                NtStatus::SUCCESS.raw()
            }
        }
        Some(QueryAdapterInfoType::GpuVersion) => {
            if q.output_data.is_null() || q.output_data_size < 0x80 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                out.fill(0);
                // DXGK_GPUVERSION: BiosVersion[32] (UTF-16LE @ +0x00), GpuArchitecture[32] (@ +0x40)
                for (i, &b) in b"98.02.2E.00.01".iter().enumerate() {
                    out[i * 2] = b;
                }
                for (i, &b) in b"Blackwell (GB202)".iter().enumerate() {
                    out[0x40 + i * 2] = b;
                }
                NtStatus::SUCCESS.raw()
            }
        }
        Some(QueryAdapterInfoType::WddmDeviceCaps) => {
            if q.output_data.is_null() || q.output_data_size < 4 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // Must equal DXGK_DRIVERCAPS.WDDMVersion (+0x150) written by `fill_driver_caps_baseline`:
                // DXGKDDI_WDDMv2_6 = 0x2600 (`[A]` d3dkmddi.h 10.0.26100.0; was 0x2400, a mismatch).
                // SAFETY: output_data_size >= 4 and non-null output_data were checked at the branch head above
                unsafe { *q.output_data.cast::<u32>() = 0x2600 };
                NtStatus::SUCCESS.raw()
            }
        }
        _ => NtStatus::NOT_SUPPORTED.raw(),
    };
    if q.r#type == 24 || q.r#type == 25 {
        static POLLS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
        let n = POLLS.fetch_add(1, Ordering::Relaxed);
        if n == 12 {
            // One-shot diagnostic record. This was a bring-up breakpoint gated
            // on debugger-present; removed: with KD attached (required on this rig,
            // break-ins banned) the breakpoint halts the whole target (observed
            // 2026-12-11 16:57). Fail-closed: log only, never break.
            klog::record(b"QAI", 12, 1, 0, 0);
        }
        if n == 3 {
            // One-shot (P1-13 step 3: the periodic re-injection every 40 polls was removed): tell dxgkrnl the DisplayPort child (uid 0x100) is connected so it queries child
            // status and builds the VidPn (PASSIVE_LEVEL, `DxgkCbIndicateChildStatus`).
            let f = ctx.dxgk_interface.dxgk_cb_indicate_child_status;
            if !f.is_null() {
                let f: unsafe extern "system" fn(Handle, *mut DxgkChildStatus) -> NtStatusRaw =
                    // SAFETY: f is the dxgk_cb_indicate_child_status pointer from the copied DXGKRNL_INTERFACE, null-checked immediately above; transmuted to its documented signature
                    unsafe { core::mem::transmute(f) };
                let mut st = DxgkChildStatus {
                    r#type: 1,
                    child_uid: 0x100,
                    value: 1,
                    _pad: [0; 7],
                };
                // SAFETY: callback obtained and null-checked immediately above; st is stack storage for the child-status notification
                let r = unsafe { f(ctx.dxgk_interface.device_handle, &mut st) };
                klog::record(b"IndChild", 0x100, u64::from(r as u32), 0, 0);
                // SAFETY: called at StartDevice completion milestones; flushes the initialized klog ring to the dump file
                unsafe { klog::flush_to_file() };
            }
        }
        if n % 25 == 5 && n < 400 {
            let c = |i: usize| u64::from(DDI_COUNT[i].load(Ordering::Relaxed));
            klog::record(b"DdiCnt1", c(0), c(1), c(2), c(3));
            klog::record(b"DdiCnt2", c(4), c(5), c(6), c(7));
            klog::record(b"DdiCnt3", c(8), c(9), u64::from(n), 0);
            let p = paging_counters::read_slot;
            klog::record(b"PgOps1", p(0), p(1), p(2), p(3));
            klog::record(b"PgOps2", p(4), p(5), p(6), p(7));
            klog::record(b"PgOps3", p(8), p(9), p(10), p(11));
            klog::record(b"PgOps4", p(12), p(13), p(14), p(15));
            // SAFETY: called at StartDevice completion milestones; flushes the initialized klog ring to the dump file
            unsafe { klog::flush_to_file() };
        }
    }
    // dxgkrnl/WARP poll QueryAdapterInfo (types 0/24/25) continuously. A klog file flush and a KDNET DbgPrintEx per
    // call starved the guest (interactive session froze, run #167+ 'screen frozen again'), so log only the first
    // QAI_LOG_BUDGET calls. The answers themselves are unchanged.
    static QAI_SEEN: AtomicU32 = AtomicU32::new(0);
    const QAI_LOG_BUDGET: u32 = 96;
    if QAI_SEEN.fetch_add(1, Ordering::Relaxed) >= QAI_LOG_BUDGET {
        return status;
    }
    if q.r#type != 24 && q.r#type != 25 {
        klog::record(
            b"QAI",
            u64::from(q.r#type),
            u64::from(q.input_data_size),
            u64::from(q.output_data_size),
            u64::from(status as u32),
        );
        // SAFETY: called at StartDevice completion milestones; flushes the initialized klog ring to the dump file
        unsafe { klog::flush_to_file() };
    }
    // SAFETY: format string is a compile-time constant and every argument is a plain integer
    unsafe {
        DbgPrintEx(
            DPFLTR_IHVVIDEO_ID,
            DPFLTR_ERROR_LEVEL,
            c"[nvdriver_wddm] QueryAdapterInfo(type=%u, out=%u) -> 0x%08x\n"
                .as_ptr()
                .cast(),
            q.r#type,
            q.output_data_size,
            status as u32,
        );
    }
    status
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_query_vid_pn_hw_capability(
    _adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    // Layout pinned [D] (nv_win_abi::wddm_args::DxgkArgQueryVidPnHwCapability):
    // real SourceId/TargetId are read and logged change-only. The
    // VidPnHWCaps word is DERIVED (G6-9): no transform is software-
    // emulated (the EVO pipeline generates rotation/scaling/cloning
    // directly and the display is on-device), so the documented
    // hardware-capability word is 0 — see
    // `vidpn_model::vidpn_hw_capability_word` + tests. `mpo_model`
    // stays unwired here: no MPO planes exist to validate (see
    // P-GLM-10 rework); calling it with constants would pad the audit.
    let caps_word = nv_win_core::gpu::display::vidpn_model::vidpn_hw_capability_word(0);
    if !args.is_null() {
        // SAFETY: args was null-checked at handler entry; read_unaligned of the fixed-layout argument struct
        let parsed = unsafe {
            core::ptr::read_unaligned(
                args.cast::<nv_win_abi::wddm_args::DxgkArgQueryVidPnHwCapability>(),
            )
        };
        // SAFETY: args was null-checked immediately above; the caps word is written at the documented vid_pn_hw_caps offset
        unsafe {
            core::ptr::write_unaligned(
                args.cast::<u8>()
                    .add(core::mem::offset_of!(
                        nv_win_abi::wddm_args::DxgkArgQueryVidPnHwCapability,
                        vid_pn_hw_caps
                    ))
                    .cast::<u32>(),
                caps_word,
            );
        }
        static HWCAP_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        let key = u64::from(parsed.source_id)
            | ((parsed.target_id as u64) << 32)
            | ((parsed.functional_vid_pn != 0) as u64) << 40;
        record_if_changed(
            &HWCAP_LAST,
            b"KdHwCap",
            key,
            u64::from(parsed.source_id),
            u64::from(parsed.target_id),
            u64::from(caps_word),
            u64::from(parsed.functional_vid_pn != 0),
        );
    }
    let caps = nv_win_core::gpu::display::present_model::query_hw_caps();
    klog::record(
        b"VidPnHW",
        u64::from(caps.max_planes),
        u64::from(caps.supports_mpo3),
        u64::from(caps.max_queued_flips),
        u64::from(caps.supports_overlay),
    );
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_get_node_metadata(
    _adapter: Pvoid,
    node_ordinal_and_adapter_index: u32,
    node_metadata: Pvoid,
) -> NtStatusRaw {
    if node_metadata.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // Exact x64 WDK `sizeof(DXGK_NODEMETADATA) == 0x4a`.
    // SAFETY: dxgkrnl-owned output buffer for this DDI (fixed documented size 0x4a; null-checked at handler entry)
    let out = unsafe { core::slice::from_raw_parts_mut(node_metadata.cast::<u8>(), 0x4a) };
    let node_ordinal = node_ordinal_and_adapter_index & 0xffff;
    // Node identity from `submit_model::AMPERE_WDDM_NODES` (lookup +
    // payload encoder). Ordinals with no verified WDK code (OFA) keep
    // the legacy rmapi bytes; out-of-range ordinals are rejected
    // instead of being labeled Compute by the old fallback.
    let st = match nv_win_core::gpu::submit_model::lookup_ampere_node(node_ordinal as u16) {
        Some(meta) => {
            match nv_win_core::gpu::submit_model::encode_node_metadata_payload(meta, out) {
                Ok(()) => NtStatus::SUCCESS.raw(),
                Err(_) => match fill_node_metadata(node_ordinal, out) {
                    Ok(()) => NtStatus::SUCCESS.raw(),
                    Err(nv_err) => NtStatus::from_nv_status(nv_err).raw(),
                },
            }
        }
        None => NtStatus::INVALID_PARAMETER.raw(),
    };
    klog::record(
        b"NodeMeta",
        u64::from(node_ordinal_and_adapter_index),
        u64::from(st as u32),
        0,
        0,
    );
    st
}
