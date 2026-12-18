//! Escape DDI, WARP MSCB escape shapes, and escape-security characterization tests.

use crate::dxgk::umd_private;
use crate::dxgk::{record_if_changed, DxgkArgEscape, GspLockGuard, WddmAdapterContext};
use crate::klog;
use crate::nt::{
    ExAllocatePool2, ExFreePoolWithTag, NtStatusRaw, Pvoid, NVWIN_POOL_TAG, POOL_FLAG_NON_PAGED,
};
use core::sync::atomic::AtomicU64;
use nv_win_abi::le::{u32_at, u64_at};
use nv_win_abi::NtStatus;
use nv_win_core::rmapi::dispatch_escape;
#[cfg(test)]
use nv_win_core::wddm_state::{
    page_round_up_checked, validate_create_allocation_count, MAX_WDDM_CREATE_ALLOCATION_COUNT,
};

/// Answers the three WARP `MSCB_Escape` shapes observed during d3d10warp `CreateDevice` (see `dxgk_ddi_escape`).
#[inline(never)]
fn warp_mscb_escape(buf: &mut [u8]) -> Option<NtStatusRaw> {
    let d0 = if buf.len() >= 4 {
        u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])
    } else {
        return None;
    };
    let shape = if buf.len() == 8 && d0 == 3 {
        1u32
    } else if buf.len() == 16 && d0 == 1 {
        // Node 0 is the 3D engine in `fill_node_metadata`; affinity bit 0 = physical adapter 0.
        buf[8..12].copy_from_slice(&0u32.to_le_bytes());
        buf[12..16].copy_from_slice(&1u32.to_le_bytes());
        2
    } else if buf.len() == 0x38 {
        buf[0x1c..0x20].copy_from_slice(&1u32.to_le_bytes());
        3
    } else if buf.len() == 0x30 && d0 == 7 {
        // `UMContext::InitializeVirtualCommon`: BRD changes only the qword at +0x28 (0 -> 0x1000).
        buf[0x28..0x30].copy_from_slice(&0x1000u64.to_le_bytes());
        4
    } else {
        return None;
    };
    klog::record(
        b"WarpEsc",
        u64::from(shape),
        buf.len() as u64,
        u64::from(d0),
        0,
    );
    Some(NtStatus::SUCCESS.raw())
}

/// `DxgkDdiEscape`. IRQL: PASSIVE_LEVEL [D] (escape marshaling
/// contract; user-pointer copies require PASSIVE_LEVEL).
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_escape(
    miniport_device_context: Pvoid,
    escape: *const DxgkArgEscape,
) -> NtStatusRaw {
    klog::record(b"DdiEscape", 0, 0, 0, 0);
    if miniport_device_context.is_null() || escape.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: escape is the dxgkrnl-owned DXGKARG_ESCAPE for this call (null-checked at handler entry)
    let esc = unsafe { &*escape };
    if esc.private_driver_data.is_null() || esc.private_driver_data_size == 0 {
        return NtStatus::INVALID_PARAMETER.raw();
    }

    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: private_driver_data was null-checked with nonzero size at handler entry; the slice length is exactly that size
    let buf = unsafe {
        core::slice::from_raw_parts_mut(
            esc.private_driver_data.cast::<u8>(),
            esc.private_driver_data_size as usize,
        )
    };
    // T4-refuse (`docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md` §6/T4):
    // pointer-bearing CLK_GET_INFO has no validated live-forward shape;
    // refuse before any marshaling/write so the caller buffer is untouched.
    // IRQL: PASSIVE_LEVEL (escape marshaling contract).
    if nv_win_abi::escape_params::is_clk_get_info_escape(buf) {
        return NtStatus::NOT_SUPPORTED.raw();
    }
    // Foreign (non-NVIDIA) escapes, e.g. WARP `MSCB_Escape` during d3d10warp `CreateDevice`
    // (`docs/UMD_D3D11_CONTRACT.md` §9): never interpret the payload; log size + first two dwords (rate-limited)
    // and return a defined NTSTATUS (STATUS_NOT_SUPPORTED) without touching RM/GSP state.
    let sig0 = if buf.len() >= 4 {
        u32_at(buf, 0).unwrap_or(0)
    } else {
        0
    };
    // UMD-private submission envelopes (NVDU/NVSA/NVSB at payload start):
    // validate fail-closed with the pure validator; valid envelopes
    // fall through to the existing handling below unchanged.
    if matches!(
        sig0,
        nv_win_abi::umd_submit::UMD_DEVICE_PRIVATE_MAGIC
            | nv_win_abi::umd_submit::UMD_ALLOC_PRIVATE_MAGIC
            | nv_win_abi::umd_submit::UMD_SUBMIT_DESC_MAGIC
    ) {
        match umd_private::validate_escape_envelope(&mut ctx.submit_validator, buf) {
            umd_private::EnvelopeVerdict::Valid(ok) => {
                static UMDESC_OK: AtomicU64 = AtomicU64::new(u64::MAX);
                let key = ok.kind | (ok.x as u64) << 8;
                record_if_changed(
                    &UMDESC_OK,
                    b"KdUmdOk",
                    key,
                    ok.kind,
                    u64::from(ok.x),
                    u64::from(ok.y),
                    0,
                );
            }
            umd_private::EnvelopeVerdict::Invalid(code) => {
                static UMDESC_BAD: AtomicU64 = AtomicU64::new(u64::MAX);
                let key = (sig0 as u64) | (code << 32);
                record_if_changed(&UMDESC_BAD, b"KdUmdBad", key, u64::from(sig0), code, 0, 0);
                return NtStatus::INVALID_PARAMETER.raw();
            }
            umd_private::EnvelopeVerdict::NotEnvelope => {}
        }
    }
    if sig0 != nv_win_abi::wddm::NVL_ESC_SIGNATURE && sig0 != nv_win_abi::wddm::NVWIN_ESCAPE_MAGIC {
        // `[O]` d3d10warp `UMDevice::Create` -> `MSCB_Escape` (`D3DDDICB_ESCAPE`) request/reply pairs observed with cdb
        // on vm-target against the Microsoft Basic Render Driver (not NVIDIA code, not guessed); only these three exact
        // shapes are answered, anything else stays STATUS_NOT_SUPPORTED:
        //  * 8 B  {3, 2}                      -> STATUS_SUCCESS, buffer unchanged (WARP compares +4 with what it sent)
        //  * 16 B {1, 0, 0, 0}                -> +8 = NodeOrdinal, +0xC = EngineAffinity (`[A]` WARP copies them to
        //    `D3DDDICB_CREATECONTEXT`; BRD answers its own node 5/6, we answer node 0 = 3D, affinity 1)
        //  * 56 B {0, 0, ptr, ptr, 0x1000, 0} -> +0x1C = 1 (BRD echoes everything else unchanged)
        //  * 48 B {7, 0, ptr, ptr, 0x1000, 0, 0, 0} -> qword at +0x28 = 0x1000 (BRD, hContext-bound, virtual contexts)
        if let Some(st) = warp_mscb_escape(buf) {
            return st;
        }
        let d1 = if buf.len() >= 8 {
            u32_at(buf, 4).unwrap_or(0)
        } else {
            0
        };
        klog::record(
            b"ForeignEs",
            buf.len() as u64,
            u64::from(sig0),
            u64::from(d1),
            0,
        );
        return NtStatus::NOT_SUPPORTED.raw();
    }
    // Handle pointer-bearing `NV2080_CTRL_CMD_GR_GET_INFO` (`0x2080_1201`) at PASSIVE_LEVEL
    // before raising to DISPATCH_LEVEL (for both RM_CONTROL 0x0500_0024 and RM_CONTROL_INLINE 0x0500_002b).
    if sig0 == nv_win_abi::wddm::NVL_ESC_SIGNATURE && buf.len() >= 0x50 {
        let eid = u32_at(buf, 0x10).unwrap_or(0);
        let (gr_cnt, gr_uptr, status_off) = if eid == 0x0500_002b && buf.len() >= 0x54 {
            let cmd = u32_at(buf, 0x38).unwrap_or(0);
            let psize = u32_at(buf, 0x3c).unwrap_or(0) as usize;
            if cmd == 0x2080_1201 && psize >= 16 {
                let cnt = u32_at(buf, 0x44).unwrap_or(0) as usize;
                let uptr = u64_at(buf, 0x4c).unwrap_or(0);
                (cnt, uptr, 0x40usize)
            } else {
                (0, 0, 0)
            }
        } else if eid == 0x0500_0024 && buf.len() >= 0x50 {
            let cmd = u32_at(buf, 0x38).unwrap_or(0);
            let params_uptr = u64_at(buf, 0x40).unwrap_or(0);
            let psize = u32_at(buf, 0x48).unwrap_or(0) as usize;
            if cmd == 0x2080_1201
                && psize >= 16
                && params_uptr >= 0x10000
                && params_uptr < 0x0000_7fff_ffff_0000
            {
                let mut hdr16 = [0u8; 16];
                // SAFETY: source/destination ranges were validated by the escape parse and pointer-range checks above; the copy length is the validated payload size
                unsafe {
                    core::ptr::copy_nonoverlapping(params_uptr as *const u8, hdr16.as_mut_ptr(), 16)
                };
                let cnt = u32_at(&hdr16, 0).unwrap_or(0) as usize;
                let uptr = u64_at(&hdr16, 8).unwrap_or(0);
                (cnt, uptr, 0x4cusize)
            } else {
                (0, 0, 0)
            }
        } else {
            (0, 0, 0)
        };
        if gr_cnt > 0 && gr_cnt <= 64 && gr_uptr >= 0x10000 && gr_uptr < 0x0000_7fff_ffff_0000 {
            let bytes = gr_cnt * 8;
            // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
            let ep = unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, bytes, NVWIN_POOL_TAG) };
            if !ep.is_null() {
                // SAFETY: pool pointer was null-checked immediately above; the slice length matches the allocation exactly
                let eslice = unsafe { core::slice::from_raw_parts_mut(ep.cast::<u8>(), bytes) };
                // SAFETY: source/destination ranges were validated by the escape parse and pointer-range checks above; the copy length is the validated payload size
                unsafe {
                    core::ptr::copy_nonoverlapping(gr_uptr as *const u8, eslice.as_mut_ptr(), bytes)
                };
                nv_win_core::rmapi::fill_gr_info_entries(ctx.adapter.identity, eslice);
                // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
                unsafe {
                    core::ptr::copy_nonoverlapping(eslice.as_ptr(), gr_uptr as *mut u8, bytes)
                };
                // SAFETY: matching ExAllocatePool2 bounce block, freed exactly once here
                unsafe { ExFreePoolWithTag(ep, NVWIN_POOL_TAG) };
                buf[status_off..status_off + 4].copy_from_slice(&0u32.to_le_bytes());
                buf[0x2c..0x30].copy_from_slice(&0u32.to_le_bytes());
                return NtStatus::SUCCESS.raw();
            }
        }
    }
    // Handle pointer-bearing `NV2080_CTRL_CMD_BUS_GET_INFO` (`0x2080_1802`) at
    // PASSIVE_LEVEL for D3DKMTEscape callers (such as `nvml.dll` /
    // `nvidia-smi` / `nvcuda64.dll`). CLK_GET_INFO is refused earlier above.
    if buf.len() >= 0x50 {
        let eid = u32_at(buf, 0x10).unwrap_or(0);
        let (esc_cmd, hdr16, status_off) = if eid == 0x0500_002b && buf.len() >= 0x54 {
            let cmd = u32_at(buf, 0x38).unwrap_or(0);
            let psize = u32_at(buf, 0x3c).unwrap_or(0) as usize;
            if cmd == 0x2080_1802 && psize >= 16 {
                let mut h = [0u8; 16];
                h.copy_from_slice(&buf[0x44..0x54]);
                (cmd, h, 0x40usize)
            } else {
                (0, [0u8; 16], 0)
            }
        } else if eid == 0x0500_0024 && buf.len() >= 0x50 {
            let cmd = u32_at(buf, 0x38).unwrap_or(0);
            let params_uptr = u64_at(buf, 0x40).unwrap_or(0);
            let psize = u32_at(buf, 0x48).unwrap_or(0) as usize;
            if cmd == 0x2080_1802
                && psize >= 16
                && params_uptr >= 0x10000
                && params_uptr < 0x0000_7fff_ffff_0000
            {
                let mut h = [0u8; 16];
                // SAFETY: source/destination ranges were validated by the escape parse and pointer-range checks above; the copy length is the validated payload size
                unsafe {
                    core::ptr::copy_nonoverlapping(params_uptr as *const u8, h.as_mut_ptr(), 16)
                };
                (cmd, h, 0x4cusize)
            } else {
                (0, [0u8; 16], 0)
            }
        } else {
            (0, [0u8; 16], 0)
        };
        if esc_cmd == 0x2080_1802 {
            let cnt = u32_at(&hdr16, 0).unwrap_or(0) as usize;
            let uptr = u64_at(&hdr16, 8).unwrap_or(0);
            if cnt > 0 && cnt <= 52 && uptr >= 0x10000 && uptr < 0x0000_7fff_ffff_0000 {
                const BUS_V2_SIZE: usize = 4 + 52 * 8;
                let vp =
                    // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
                    unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, BUS_V2_SIZE, NVWIN_POOL_TAG) };
                if !vp.is_null() {
                    let vslice =
                        // SAFETY: pool pointer was null-checked immediately above; the slice length matches the allocation exactly
                        unsafe { core::slice::from_raw_parts_mut(vp.cast::<u8>(), BUS_V2_SIZE) };
                    vslice.fill(0);
                    vslice[0..4].copy_from_slice(&(cnt as u32).to_le_bytes());
                    // SAFETY: source/destination ranges were validated by the escape parse and pointer-range checks above; the copy length is the validated payload size
                    unsafe {
                        core::ptr::copy_nonoverlapping(
                            uptr as *const u8,
                            vslice[4..4 + cnt * 8].as_mut_ptr(),
                            cnt * 8,
                        );
                    }
                    let pci_bus = (ctx.rm_server.gpu_id() >> 8) & 0xff;
                    // B ruling section 30 composition (escape-vs-telemetry):
                    // ownership -> INVALID_CLIENT (no forward, no copy-back);
                    // allowlist/gate deny -> NOT_SUPPORTED (no live call, no
                    // copy-back); null session -> NOT_SUPPORTED (no
                    // copy-back); forward Err captured honestly, never
                    // masked to OK; live Ok copies back only when
                    // `outcome.copy_back_live_data`. IRQL: PASSIVE_LEVEL
                    // (escape marshaling contract).
                    let h_client = u32_at(buf, 0x30).unwrap_or(0);
                    let h_object = u32_at(buf, 0x34).unwrap_or(0);
                    let ownership_ok = ctx.rm_server.client_object_valid(h_client, h_object);
                    let abi = ctx
                        .adapter
                        .identity
                        .map_or(nv_win_core::gpu::gsp_rpc::GspAbiVersion::R620, |id| {
                            id.gsp_abi
                        });
                    let forward_allowed =
                        nv_win_core::gpu::gsp_pointer_controls::forwards_flat(abi, 0x2080_1823)
                            && ctx.rm_server.gsp_forward_gate_allows()
                            && !ctx.gsp_session.is_null();
                    let outcome = {
                        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
                        let _state_guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
                        let _gsp_guard = GspLockGuard::acquire(&ctx.gsp_lock);
                        let forward = if ownership_ok && forward_allowed {
                            // SAFETY: gsp_session is the live pool session allocated at AddDevice and non-null on the paths reaching here
                            let gsp = unsafe { &mut *ctx.gsp_session };
                            let fwd_status = match gsp.forward_rm_control_live(
                                &mut ctx.bar0_map,
                                0x2080_1823,
                                vslice,
                            ) {
                                Ok(st) | Err(st) => st,
                            };
                            Some(fwd_status)
                        } else {
                            None
                        };
                        nv_win_core::gpu::telemetry::bus_escape_outcome(
                            ownership_ok,
                            forward_allowed,
                            !ctx.gsp_session.is_null(),
                            forward,
                        )
                    };
                    if outcome.copy_back_live_data {
                        // T5 patch inventory (spec §6/T5, §8 item 8): only
                        // the idx 0x0f patch stays — `pci_bus` is derived
                        // from the probed GPU id above (REAL). The former
                        // idx 0x00 -> 3 and idx 0x0d -> 0x10000 patches had
                        // no pinned source, so zero entries stay as the
                        // live forward returned them (unavailable).
                        for i in 0..cnt {
                            let base = 4 + i * 8;
                            let idx = u32_at(vslice, base).unwrap_or(0);
                            let val = u32_at(vslice, base + 4).unwrap_or(0);
                            if idx == 0x0f && val == 0 {
                                vslice[base + 4..base + 8].copy_from_slice(&pci_bus.to_le_bytes());
                            }
                        }
                        // SAFETY: source/destination ranges were validated by the escape parse and pointer-range checks above; the copy length is the validated payload size
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                vslice[4..4 + cnt * 8].as_ptr(),
                                uptr as *mut u8,
                                cnt * 8,
                            );
                        }
                    }
                    // SAFETY: vp is the matching ExAllocatePool2 block freed exactly once here
                    unsafe { ExFreePoolWithTag(vp, NVWIN_POOL_TAG) };
                    buf[status_off..status_off + 4]
                        .copy_from_slice(&outcome.status.0.to_le_bytes());
                    buf[0x2c..0x30].copy_from_slice(&0u32.to_le_bytes());
                    return NtStatus::SUCCESS.raw();
                }
            }
        }
    }
    // Generic PASSIVE_LEVEL user-pointer marshaling for out-of-line `NVL_ESC_RM_CONTROL`
    // (`0x0500_0024`, used by `nvEncodeAPI64.dll`, `nvcuvid.dll`, and legacy RM clients):
    // bounce `params` into an inline `0x0500_002b` buffer so live GSP-RM + local RM controls work.
    if buf.len() >= 0x50 {
        let eid = u32_at(buf, 0x10).unwrap_or(0);
        if eid == 0x0500_0024 {
            let h_client = u32_at(buf, 0x30).unwrap_or(0);
            let h_object = u32_at(buf, 0x34).unwrap_or(0);
            let cmd = u32_at(buf, 0x38).unwrap_or(0);
            let params_uptr = u64_at(buf, 0x40).unwrap_or(0);
            let psize = u32_at(buf, 0x48).unwrap_or(0) as usize;
            let uptr_ok =
                psize == 0 || (params_uptr >= 0x10000 && params_uptr < 0x0000_7fff_ffff_0000);
            if psize <= 65536 && uptr_ok {
                let total = 0x44 + psize;
                // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
                let bp = unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, total, NVWIN_POOL_TAG) };
                if !bp.is_null() {
                    // SAFETY: pool pointer was null-checked immediately above; the slice length matches the allocation exactly
                    let bslice = unsafe { core::slice::from_raw_parts_mut(bp.cast::<u8>(), total) };
                    bslice[0..0x30].copy_from_slice(&buf[0..0x30]);
                    bslice[0x08..0x0c].copy_from_slice(&(total as u32).to_le_bytes());
                    bslice[0x10..0x14].copy_from_slice(&0x0500_002bu32.to_le_bytes());
                    bslice[0x30..0x34].copy_from_slice(&h_client.to_le_bytes());
                    bslice[0x34..0x38].copy_from_slice(&h_object.to_le_bytes());
                    bslice[0x38..0x3c].copy_from_slice(&cmd.to_le_bytes());
                    bslice[0x3c..0x40].copy_from_slice(&(psize as u32).to_le_bytes());
                    bslice[0x40..0x44].copy_from_slice(&0u32.to_le_bytes());
                    if psize > 0 {
                        // SAFETY: source/destination ranges were validated by the escape parse and pointer-range checks above; the copy length is the validated payload size
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                params_uptr as *const u8,
                                bslice[0x44..total].as_mut_ptr(),
                                psize,
                            );
                        }
                    }
                    let res = {
                        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
                        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
                        let _gsp_guard = GspLockGuard::acquire(&ctx.gsp_lock);
                        if !ctx.gsp_session.is_null() {
                            // SAFETY: gsp_session is the live pool session allocated at AddDevice and non-null on the paths reaching here
                            let gsp = unsafe { &mut *ctx.gsp_session };
                            // SAFETY: per dispatch_escape's contract; gsp/rm_server, bar0_map and the validated bounce slice are supplied by the caller branch above
                            unsafe {
                                gsp.dispatch_escape(
                                    &mut ctx.bar0_map,
                                    &mut ctx.rm_server,
                                    ctx.adapter.identity,
                                    bslice,
                                )
                            }
                        } else {
                            dispatch_escape(&mut ctx.rm_server, ctx.adapter.identity, bslice)
                        }
                    };
                    if psize > 0 {
                        // SAFETY: source/destination ranges were validated by the escape parse and pointer-range checks above; the copy length is the validated payload size
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                bslice[0x44..total].as_ptr(),
                                params_uptr as *mut u8,
                                psize,
                            );
                        }
                    }
                    let rm_st = u32_at(bslice, 0x40).unwrap_or(0);
                    let esc_st = u32_at(bslice, 0x2c).unwrap_or(0);
                    buf[0x4c..0x50].copy_from_slice(&rm_st.to_le_bytes());
                    buf[0x2c..0x30].copy_from_slice(&esc_st.to_le_bytes());
                    // SAFETY: matching ExAllocatePool2 bounce block, freed exactly once here
                    unsafe { ExFreePoolWithTag(bp, NVWIN_POOL_TAG) };
                    return match res {
                        Ok(_) => NtStatus::SUCCESS.raw(),
                        Err(nv_err) => NtStatus::from_nv_status(nv_err).raw(),
                    };
                }
            }
        }
    }
    // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    let (esc_id, esc_sub) = if buf.len() >= 0x30 {
        // NvlEscapeHeader: +0x00 sig, +0x04 ver, +0x08 size, +0x0c client_sig, +0x10 escape_id
        let eid = u32_at(buf, 0x10).unwrap_or(0);
        let sub = match eid {
            0x0500_002b | 0x0500_0024 if buf.len() >= 0x3c => u32_at(buf, 0x38).unwrap_or(0),
            0x0500_0003 | 0x0500_0021 | 0x0500_002a if buf.len() >= 0x40 => {
                u32_at(buf, 0x3c).unwrap_or(0)
            }
            _ => u32_at(buf, 0x00).unwrap_or(0),
        };
        (eid, sub)
    } else {
        (0, 0)
    };
    let res = {
        let _gsp_guard = GspLockGuard::acquire(&ctx.gsp_lock);
        if !ctx.gsp_session.is_null() {
            // SAFETY: gsp_session is the live pool session allocated at AddDevice and non-null on the paths reaching here
            let gsp = unsafe { &mut *ctx.gsp_session };
            // SAFETY: per dispatch_escape's contract; gsp/rm_server, bar0_map and the validated bounce slice are supplied by the caller branch above
            unsafe {
                gsp.dispatch_escape(
                    &mut ctx.bar0_map,
                    &mut ctx.rm_server,
                    ctx.adapter.identity,
                    buf,
                )
            }
        } else {
            dispatch_escape(&mut ctx.rm_server, ctx.adapter.identity, buf)
        }
    };
    if let Err(nv_err) = res {
        klog::record(
            b"DgkEsErr",
            u64::from(esc_id),
            buf.len() as u64,
            u64::from(esc_sub),
            u64::from(nv_err.0),
        );
    }
    match res {
        Ok(_) => NtStatus::SUCCESS.raw(),
        Err(nv_err) => NtStatus::from_nv_status(nv_err).raw(),
    }
}

/// F4/F5/F7/F8/F9 regression tests for `docs/ESCAPE_SECURITY_REVIEW.md`.
///
/// Remaining tests are CHARACTERIZATION tests transcribing the exact
/// production predicate cited (the kernel crate cannot link on a
/// non-Windows host — see `docs/KERNEL_WDDM_HOST_CHECK.md` — so those
/// are type-checked here). F4/F9 now call the production pure-core
/// helpers extracted by their fixes.
#[cfg(test)]
mod escape_security_tests {
    use super::{
        page_round_up_checked, validate_create_allocation_count, MAX_WDDM_CREATE_ALLOCATION_COUNT,
    };

    /// F4: the production `page_round_up_checked` used by both
    /// CreateAllocation and OpenAllocation must reject (not wrap) a
    /// user-controlled size whose page-round overflows `u64`.
    #[test]
    fn f4_kernel_alloc_round_must_not_overflow() {
        let raw: u64 = 0xFFFF_FFFF_FFFF_F001;
        assert_eq!(
            page_round_up_checked(raw),
            Err(nv_win_abi::NvStatus::INVALID_ARGUMENT)
        );
        assert_eq!(page_round_up_checked(0x1001), Ok(0x2000));
    }

    /// F5: production acceptance predicate at `dxgk.rs:3991`
    /// (`!desc_ptr.is_null() && stride >= 0x58`) must not accept an
    /// arbitrary descriptor pointer.
    #[test]
    #[ignore = "F5"]
    fn f5_kernel_segment_desc_ptr_must_be_validated() {
        let desc_ptr: usize = 0x0001_0000;
        let stride: usize = 0x58;
        let accepted = desc_ptr != 0 && stride >= 0x58;
        assert!(!accepted, "unvalidated descriptor pointer must be rejected");
    }

    /// F7: production dispatch at `admin.rs:672-675` completes
    /// `IRP_MJ_CREATE` for the admin device with `SUCCESS` and no
    /// privilege/ACL check. CREATE must require privilege.
    #[test]
    #[ignore = "F7"]
    fn f7_kernel_admin_create_must_require_privilege() {
        let dev_type: u32 = crate::admin::NV_ADMIN_DEVICE_TYPE;
        let major_create: u32 = 0;
        let reaches_success = dev_type == 0x90DE && major_create == 0;
        assert!(
            !reaches_success,
            "admin CREATE must not succeed unconditionally"
        );
    }

    /// F8: production path holds `state_lock` raised to DISPATCH
    /// across GSP forwarding (`dxgk.rs:7073-7101` calling
    /// `gsp_session.rs:2085` 500 ms poll). The poll must not run
    /// under the lock.
    #[test]
    #[ignore = "F8"]
    fn f8_kernel_escape_poll_must_not_run_under_dispatch_lock() {
        let poll_budget_us: u64 = 500_000;
        let holds_lock_during_poll = true;
        assert!(
            !(poll_budget_us > 0 && holds_lock_during_poll),
            "bounded poll must not hold a DISPATCH_LEVEL spinlock"
        );
    }

    /// F9: the production `validate_create_allocation_count` must cap
    /// `num_allocations` at the model table capacity before the
    /// kernel seat forms its allocation-info slice.
    #[test]
    fn f9_kernel_create_allocation_count_must_be_capped() {
        assert_eq!(
            validate_create_allocation_count(0xFFFF_FFFF),
            Err(nv_win_abi::NvStatus::INSUFFICIENT_RESOURCES)
        );
        assert_eq!(
            validate_create_allocation_count(MAX_WDDM_CREATE_ALLOCATION_COUNT),
            Ok(MAX_WDDM_CREATE_ALLOCATION_COUNT as usize)
        );
    }
}
