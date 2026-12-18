//! Paging, page-table, host-aperture, and swizzling DDI implementations.

use crate::dxgk::{
    ddi_count, paging_counters, record_if_changed, DxgkArgBuildPagingBuffer,
    DxgkArgMapCpuHostAperture, DxgkArgSetRootPageTable, DxgkArgUnmapCpuHostAperture,
    DxgkBuildPagingFillVirtual, DxgkBuildPagingFlushTlb, DxgkBuildPagingTransferVirtual,
    DxgkBuildPagingUpdatePageTable, GspLockGuard, WddmAdapterContext, WddmContextWrapper,
};
use crate::klog;
use crate::nt::{MmGetPhysicalAddress, NtStatusRaw, Pvoid};
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use nv_win_abi::NtStatus;
use nv_win_core::mmu::{
    encode_dual_pde0_v3, encode_pde_v3, encode_pte_v3_with_kind, Aperture, Protection, Pte,
    V3_PDE_INVALID,
};

/// `DxgkDdiGetRootPageTableSize`. IRQL: PASSIVE_LEVEL [D] (called
/// only when `DXGK_GPUMMUCAPS::PageTableLevelCount` is two [D]; this
/// adapter advertises 4, so dxgkrnl should never call it — the
/// handler is contract-correct if it ever does).
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_get_root_page_table_size(
    miniport_device_context: Pvoid,
    args: *mut nv_win_abi::wddm_args::DxgkArgGetRootPageTableSize,
) -> usize {
    if miniport_device_context.is_null() || args.is_null() {
        return 0x1000;
    }
    // SAFETY: args non-null; pinned 8-byte mirror
    // (nv_win_abi::wddm_args::DxgkArgGetRootPageTableSize [D]);
    // read_unaligned is alignment-safe.
    let mut arg = unsafe { core::ptr::read_unaligned(args) };
    let n_pte = arg.number_of_pte as usize;
    // Entries are 8 bytes in this driver's GMMU format [A]; the
    // returned size must be a multiple of the GPU page size [D],
    // so round up to a 0x1000 multiple (previous code returned
    // n_pte*8 unrounded).
    let raw = n_pte.saturating_mul(8);
    let mut sz = raw.saturating_add(0xfff) & !0xfff_usize;
    if sz == 0 {
        sz = 0x1000;
    }
    // NumberOfPte is out: actual entries in a table of the returned
    // size [D].
    arg.number_of_pte = (sz / 8) as u32;
    // SAFETY: same non-null pinned arg block as the read above;
    // PhysicalAdapterIndex is written back unchanged.
    unsafe { core::ptr::write_unaligned(args, arg) };
    klog::record(b"RootPtSz", sz as u64, u64::from(n_pte as u32), 0, 0);
    sz
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_set_root_page_table(
    miniport_device_context: Pvoid,
    args: *const DxgkArgSetRootPageTable,
) {
    if miniport_device_context.is_null() || args.is_null() {
        return;
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    let (ctx_h, node_ord) = if arg.h_context.is_null() {
        (0u32, 0u32)
    } else {
        // SAFETY: handle refers to a wrapper allocated by this driver at create time; validated at handler entry and freed exactly once on the destroy path
        let cw = unsafe { &*arg.h_context.cast::<WddmContextWrapper>() };
        (cw.handle, cw.node_ordinal)
    };
    let ap = if arg.segment_id == 1 {
        Aperture::Video
    } else {
        Aperture::SystemCoherent
    };
    {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _ = ctx.wddm_state.set_root_page_table(
            ctx_h,
            arg.segment_offset,
            ap,
            Some(&mut ctx.bar0_map),
        );
    }
    klog::record(
        b"SetRootPT",
        u64::from(ctx_h),
        u64::from(arg.segment_id),
        arg.segment_offset,
        u64::from(arg.num_entries),
    );
    // At PASSIVE_LEVEL (outside state_lock): bind Blackwell PD4->PD3->WDDM PD2 into live GSP-RM
    // and ensure this WDDM context owns a scheduled GB202 hardware channel (Node 0 or Node 1).
    if !ctx.hw_exec.is_null() && !ctx.gsp_session.is_null() && arg.segment_offset != 0 {
        let _gsp_guard = GspLockGuard::acquire(&ctx.gsp_lock);
        // SAFETY: pointer was validated at handler entry and the object stays valid for this call
        let hw = unsafe { &mut *ctx.hw_exec };
        // SAFETY: gsp_session is the live pool session allocated at AddDevice and non-null on the paths reaching here
        let gsp = unsafe { &mut *ctx.gsp_session };
        if let Some(va_idx) =
            // SAFETY: per bind_vaspace_live's contract; gsp/bar0_map/segment state validated by the caller handler above
            unsafe { hw.bind_vaspace_live(gsp, &mut ctx.bar0_map, arg.segment_offset, ap) }
        {
            if ctx_h != 0 && node_ord < 4 {
                // SAFETY: per ensure_channel_live's contract; gsp/bar0_map/context handle validated by the caller branch above
                let _ = unsafe {
                    hw.ensure_channel_live(gsp, &mut ctx.bar0_map, ctx_h, node_ord, va_idx)
                };
            }
        }
    }
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_map_cpu_host_aperture(
    miniport_device_context: Pvoid,
    args: *const DxgkArgMapCpuHostAperture,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    let first_page = if arg.p_cpu_host_aperture_pages.is_null() {
        0
    } else {
        // SAFETY: arg is the dxgkrnl-owned argument block (null-checked at handler entry); p_cpu_host_aperture_pages is its documented out-field
        unsafe { *arg.p_cpu_host_aperture_pages }
    };
    // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    NtStatus::from_nv_status(ctx.wddm_state.map_cpu_host_aperture(
        arg.h_allocation as u32,
        u64::from(first_page),
        arg.number_of_pages,
    ))
    .raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_unmap_cpu_host_aperture(
    miniport_device_context: Pvoid,
    args: *const DxgkArgUnmapCpuHostAperture,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    let first_page = if arg.p_cpu_host_aperture_pages.is_null() {
        0
    } else {
        // SAFETY: arg is the dxgkrnl-owned argument block (null-checked at handler entry); p_cpu_host_aperture_pages is its documented out-field
        unsafe { *arg.p_cpu_host_aperture_pages }
    };
    // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    let _ = ctx
        .wddm_state
        .unmap_cpu_host_aperture(u64::from(first_page));
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiBuildPagingBuffer`. IRQL: PASSIVE_LEVEL [D] (always PASSIVE;
/// supporting code should be pageable [D]).
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_build_paging_buffer(
    miniport_device_context: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args.cast::<DxgkArgBuildPagingBuffer>() };
    ddi_count(0);
    paging_counters::count_operation(arg.operation);
    {
        // Paging-operation decode decision (real Operation field): the
        // CE-emitter plan execution stays with the existing inline op
        // handling below; this logs the classified operation change-only.
        static PAGEOP_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        record_if_changed(
            &PAGEOP_LAST,
            b"KdPageOp",
            u64::from(arg.operation),
            u64::from(arg.operation),
            u64::from(arg.dma_size),
            u64::from(arg.operation),
            0,
        );
    }
    match arg.operation {
        11 => {
            // DXGK_OPERATION_UPDATE_PAGE_TABLE: write native Blackwell Ver3 PDEs/dual-PDE0s/PTEs.
            // SAFETY: arg.payload union read as UPDATE_PAGE_TABLE under the operation==11 dispatch guard above; arg is the dxgkrnl-owned BuildPagingBuffer block
            let upd = unsafe {
                &*(arg
                    .payload
                    .as_ptr()
                    .cast::<DxgkBuildPagingUpdatePageTable>())
            };
            let pt_cpu = upd.page_table_address_lo as *mut u8;
            let repeat = (upd.flags & 1) != 0;
            // `[A]` d3dkmddi.h 10.0.26100.0 / d3dukmdt.h DXGK_PTE: PageAddress = high 52 bits of the 64-bit physical
            // address (low 12 bits zero); Segment = flags[5..10]. Decode-only trace (no behaviour change), PASSIVE.
            static UPD_LOG: AtomicU32 = AtomicU32::new(0);
            if upd.page_table_level == 0
                && !upd.h_allocation.is_null()
                && !upd.p_page_table_entries.is_null()
                && upd.num_page_table_entries > 0
                && UPD_LOG.fetch_add(1, Ordering::Relaxed) < 12
            {
                // SAFETY: p_page_table_entries was non-null with num_page_table_entries > 0 under the operation guard above; the entry read stays within the dxgkrnl-owned entry array
                let s0 = unsafe { *upd.p_page_table_entries };
                klog::record(
                    b"PgUpd0",
                    upd.h_allocation as usize as u64,
                    upd.allocation_offset_in_bytes,
                    u64::from(upd.num_page_table_entries),
                    u64::from(upd.update_mode) | (u64::from(upd.flags) << 8),
                );
                klog::record(
                    b"PgUpd1",
                    s0.flags,
                    s0.page_address,
                    upd.first_pte_virtual_address,
                    upd.h_process as usize as u64,
                );
            }
            if upd.update_mode == 0 && !pt_cpu.is_null() && !upd.p_page_table_entries.is_null() {
                let count = upd.num_page_table_entries as usize;
                let start = upd.start_index as usize;
                let mut i = 0usize;
                while i < count {
                    // SAFETY: p_page_table_entries was non-null with num_page_table_entries > 0 under the operation guard above; the entry read stays within the dxgkrnl-owned entry array
                    let src = unsafe { *upd.p_page_table_entries.add(if repeat { 0 } else { i }) };
                    let valid = (src.flags & 1) != 0 && (src.flags & 2) == 0;
                    let cached = (src.flags & 4) != 0 || ((src.flags >> 5) & 0x1f) == 1;
                    let ro = (src.flags & 8) != 0;
                    let seg = ((src.flags >> 5) & 0x1f) as u32;
                    let ap = if seg == 1 {
                        Aperture::Video
                    } else {
                        Aperture::SystemCoherent
                    };
                    let pa = src.page_address << 12;
                    let idx = start + i;
                    match upd.page_table_level {
                        0 if idx < 512 => {
                            let val = if valid {
                                encode_pte_v3_with_kind(
                                    Pte {
                                        address: pa,
                                        aperture: ap,
                                        protection: if ro {
                                            Protection::ReadOnly
                                        } else {
                                            Protection::ReadWriteAtomic
                                        },
                                        cached,
                                        access_counters_disabled: true,
                                    },
                                    6, // NV_MMU_PTE_KIND_GENERIC_MEMORY (required on GB202 VID_MEM)
                                )
                                .unwrap_or(0)
                            } else {
                                0
                            };
                            // SAFETY: pt_cpu is the dxgkrnl page-table CPU mapping from upd.page_table_address_lo; idx is bounded by the num_page_table_entries loop above
                            unsafe {
                                core::ptr::write_volatile(pt_cpu.cast::<u64>().add(idx), val)
                            };
                        }
                        1 if idx < 256 => {
                            let [lo, hi] = if valid {
                                encode_dual_pde0_v3(None, Some((pa, ap, !cached)))
                                    .unwrap_or([V3_PDE_INVALID, V3_PDE_INVALID])
                            } else {
                                [V3_PDE_INVALID, V3_PDE_INVALID]
                            };
                            // SAFETY: pt_cpu is the dxgkrnl page-table CPU mapping from upd.page_table_address_lo; idx is bounded by the num_page_table_entries loop and level guards above
                            unsafe {
                                let dst = pt_cpu.cast::<u64>().add(idx * 2);
                                core::ptr::write_volatile(dst, lo);
                                core::ptr::write_volatile(dst.add(1), hi);
                            }
                        }
                        2 | 3 if idx < 512 => {
                            // Never clobber KMD's private PD2[3] entry at level 3.
                            if upd.page_table_level == 3 && idx == 3 {
                                i += 1;
                                continue;
                            }
                            let val = if valid {
                                encode_pde_v3(pa, ap, !cached).unwrap_or(V3_PDE_INVALID)
                            } else {
                                V3_PDE_INVALID
                            };
                            // SAFETY: pt_cpu is the dxgkrnl page-table CPU mapping from upd.page_table_address_lo; idx is bounded by the num_page_table_entries loop above
                            unsafe {
                                core::ptr::write_volatile(pt_cpu.cast::<u64>().add(idx), val)
                            };
                        }
                        _ => {}
                    }
                    i += 1;
                }
                if upd.page_table_level == 3 && !ctx.hw_exec.is_null() {
                    // SAFETY: pt_cpu is the live page-table CPU mapping from the upd block above; MmGetPhysicalAddress translates it for the PD2 patch
                    let pd2_pa = unsafe { MmGetPhysicalAddress(pt_cpu.cast()) };
                    // SAFETY: ctx.hw_exec is this adapter's live pool manager, validated at handler entry
                    unsafe { (*ctx.hw_exec).patch_wddm_pd2(pd2_pa, pt_cpu) };
                }
                core::sync::atomic::fence(Ordering::SeqCst);
                if count > 0 {
                    // SAFETY: p_page_table_entries was non-null with num_page_table_entries > 0 under the operation guard above; the entry read stays within the dxgkrnl-owned entry array
                    let s0 = unsafe { *upd.p_page_table_entries };
                    if upd.page_table_level == 0
                        && upd.first_pte_virtual_address == 0x0000_0002_0260_0000
                        && (s0.flags & 1) != 0
                        && !ctx.hw_exec.is_null()
                    {
                        // SAFETY: ctx.hw_exec is this adapter's live pool manager, validated at handler entry
                        unsafe { (*ctx.hw_exec).last_ce_pb_pa = s0.page_address << 12 };
                    }
                }
            }
        }
        12 => {
            // DXGK_OPERATION_FLUSH_TLB: synchronous Blackwell GB202 MMU TLB + L2 sysmem flush.
            // `[A]` d3dkmddi.h DXGK_BUILDPAGINGBUFFER_FLUSHTLB: RootPageTableAddress, hProcess, Start/EndVirtualAddress.
            static FLUSH_LOG: AtomicU32 = AtomicU32::new(0);
            if FLUSH_LOG.fetch_add(1, Ordering::Relaxed) < 4 {
                // SAFETY: arg.payload union read as FLUSH_TLB under its operation dispatch guard above
                let ft = unsafe { &*(arg.payload.as_ptr().cast::<DxgkBuildPagingFlushTlb>()) };
                klog::record(
                    b"PgFlush",
                    (u64::from(ft.root_segment_id) << 56)
                        | (ft.root_segment_offset & 0x00FF_FFFF_FFFF_FFFF),
                    ft.h_process as usize as u64,
                    ft.start_virtual_address,
                    ft.end_virtual_address,
                );
            }
            crate::hw_exec::flush_tlb_gb202(&mut ctx.bar0_map);
        }
        9 => {
            // SAFETY: arg.payload union read as FILL_VIRTUAL under its operation dispatch guard above
            let fv = unsafe { &*(arg.payload.as_ptr().cast::<DxgkBuildPagingFillVirtual>()) };
            let _ = (
                b"PgFill",
                fv.destination_virtual_address,
                fv.fill_size_in_bytes,
                u64::from(fv.fill_pattern),
                0,
            );
        }
        8 => {
            // SAFETY: arg.payload union read as TRANSFER_VIRTUAL under its operation dispatch guard above
            let tv = unsafe {
                &*(arg
                    .payload
                    .as_ptr()
                    .cast::<DxgkBuildPagingTransferVirtual>())
            };
            klog::record(
                b"PgXfer",
                tv.source_virtual_address,
                tv.destination_virtual_address,
                tv.transfer_size_in_bytes,
                u64::from(tv.transfer_direction),
            );
        }
        _ => {
            static PG_LOG: AtomicU32 = AtomicU32::new(0);
            if PG_LOG.fetch_add(1, Ordering::Relaxed) < 40 {
                klog::record(
                    b"BuildPg",
                    u64::from(arg.operation),
                    u64::from(arg.dma_size),
                    0,
                    0,
                );
            }
        }
    }
    // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    let _ = ctx
        .wddm_state
        .build_paging_op(arg.operation, 0, 0, 0, Aperture::Video, None);
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_acquire_swizzling_range(
    _adapter: Pvoid,
    _args: Pvoid,
) -> NtStatusRaw {
    NtStatus::NOT_SUPPORTED.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_release_swizzling_range(
    _adapter: Pvoid,
    _args: Pvoid,
) -> NtStatusRaw {
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_patch(
    _adapter: Pvoid,
    _args: Pvoid,
) -> NtStatusRaw {
    NtStatus::SUCCESS.raw()
}
