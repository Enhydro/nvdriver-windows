use super::state::{ADMIN_LOCK, ADMIN_RM_SERVER};
use crate::dxgk::WddmAdapterContext;
use crate::klog;
use crate::nt::{
    copy_from_user, copy_to_user, ExAllocatePool2, ExFreePoolWithTag, NVWIN_POOL_TAG,
    POOL_FLAG_NON_PAGED,
};
use core::sync::atomic::Ordering;
use nv_win_abi::wddm::{NvAdminIoctlHeader, NVL_ESC_HEADER_BYTES, NVL_ESC_STATUS_SUCCESS};
use nv_win_abi::{NvStatus, RmControl, Wire};

/// Marshals `NVOS54_PARAMETERS` (`RM_CONTROL = 0x05000024`) over `\\.\NvAdminDevice` at
/// `PASSIVE_LEVEL`, safely copying user-mode `params` in/out via `MmCopyVirtualMemory` outside
/// any spinlock so `nvml.dll` / `nvidia-smi` controls execute without IRQL or SEH hazards.
#[inline(never)]
/// # Safety
/// ctx_ptr is the live adapter context (or null, handled inside) and buf holds the validated ioctl + escape + control payload from the admin dispatch entry.
pub(in crate::admin) unsafe fn handle_admin_rm_control_nvos54(
    ctx_ptr: *mut WddmAdapterContext,
    buf: &mut [u8],
) -> Result<usize, NvStatus> {
    // Pure validation/decode lives in `nv_win_abi::escape_params` (P-Muse-16);
    // this wrapper keeps the bounce-buffer alloc/copy and status write-back.
    let parsed = nv_win_abi::escape_params::parse_nvos54_request(buf)?;
    let total = parsed.total;
    let hdr = parsed.hdr;
    let payload_off = NvAdminIoctlHeader::SIZE + NVL_ESC_HEADER_BYTES;
    let mut req = parsed.req;

    let psize = req.params_size as usize;
    if psize > 130_000 {
        klog::record(
            b"AdmBig",
            u64::from(req.cmd),
            psize as u64,
            u64::from(req.h_object),
            0,
        );
        req.status = NvStatus::INVALID_ARGUMENT.0;
        let _ = req.encode(&mut buf[payload_off..payload_off + RmControl::SIZE]);
        buf[NvAdminIoctlHeader::SIZE + 0x2c..NvAdminIoctlHeader::SIZE + 0x30]
            .copy_from_slice(&NVL_ESC_STATUS_SUCCESS.to_le_bytes());
        return Ok(total);
    }

    // T4-refuse (`docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md` §6/T4):
    // pointer-bearing CLK_GET_INFO has no validated live-forward reply
    // shape, so refuse fail-closed before any user copy: the caller's
    // params and pointer-list entries stay untouched and no fabricated
    // kHz table is ever written.
    if req.cmd == nv_win_abi::escape_params::CMD_CLK_GET_INFO {
        req.status = NvStatus::NOT_SUPPORTED.0;
        let _ = req.encode(&mut buf[payload_off..payload_off + RmControl::SIZE]);
        buf[NvAdminIoctlHeader::SIZE + 0x2c..NvAdminIoctlHeader::SIZE + 0x30]
            .copy_from_slice(&NVL_ESC_STATUS_SUCCESS.to_le_bytes());
        return Ok(total);
    }

    let bounce_raw = if psize > 0 && req.params != 0 {
        // SAFETY: allocation size was validated above; the returned pointer is null-checked immediately below before any use
        let p = unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, psize, NVWIN_POOL_TAG) };
        if p.is_null() {
            req.status = NvStatus::INSUFFICIENT_RESOURCES.0;
            let _ = req.encode(&mut buf[payload_off..payload_off + RmControl::SIZE]);
            buf[NvAdminIoctlHeader::SIZE + 0x2c..NvAdminIoctlHeader::SIZE + 0x30]
                .copy_from_slice(&NVL_ESC_STATUS_SUCCESS.to_le_bytes());
            return Ok(total);
        }
        // SAFETY: pointer/length come from the validated allocation above (non-null check and exact size precede this slice construction)
        let slice = unsafe { core::slice::from_raw_parts_mut(p.cast::<u8>(), psize) };
        // SAFETY: user pointer/length are the request fields validated above; the nt copy wrapper reports failure instead of faulting
        if !unsafe { copy_from_user(req.params, slice) } {
            // SAFETY: pointer came from the matching pool allocation and is freed exactly once on this path
            unsafe { ExFreePoolWithTag(p, NVWIN_POOL_TAG) };
            req.status = NvStatus::INVALID_ARGUMENT.0;
            let _ = req.encode(&mut buf[payload_off..payload_off + RmControl::SIZE]);
            buf[NvAdminIoctlHeader::SIZE + 0x2c..NvAdminIoctlHeader::SIZE + 0x30]
                .copy_from_slice(&NVL_ESC_STATUS_SUCCESS.to_le_bytes());
            return Ok(total);
        }
        p
    } else {
        core::ptr::null_mut()
    };

    // Marshal pointer-bearing `NV2080_CTRL_CMD_BUS_GET_INFO` (`0x2080_1802`, 16B:
    // `+0x00 busInfoListSize`, `+0x08 NvP64 busInfoList`) into fixed 404-byte (`0x194` B)
    // `NV2080_CTRL_BUS_GET_INFO_V2_PARAMS` (`0x2080_1823`, max 50 entries) at PASSIVE_LEVEL.
    let mut bus_info_user_ptr: u64 = 0;
    let mut bus_info_count: usize = 0;
    let mut bus_v2_raw: *mut core::ffi::c_void = core::ptr::null_mut();
    let mut bus_v2_len: usize = 0;
    // Handle pointer-bearing `NV2080_CTRL_CMD_GR_GET_INFO` (`0x2080_1201`, 32B:
    // `+0x00 grInfoListSize`, `+0x08 NvP64 grInfoList`) at PASSIVE_LEVEL.
    if req.cmd == 0x2080_1201 && !bounce_raw.is_null() && psize >= 16 {
        // SAFETY: pointer/length come from the validated allocation above (non-null check and exact size precede this slice construction)
        let bslice = unsafe { core::slice::from_raw_parts(bounce_raw.cast::<u8>(), psize) };
        let identity = if !ctx_ptr.is_null() {
            // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
            unsafe { (*ctx_ptr).adapter.identity }
        } else {
            None
        };
        let mut st_gr = NvStatus::INVALID_ARGUMENT;
        if let Some(list) = nv_win_abi::escape_params::parse_gr_get_info_params(bslice) {
            let bytes = list.count * 8;
            // SAFETY: allocation size was validated above; the returned pointer is null-checked immediately below before any use
            let ep = unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, bytes, NVWIN_POOL_TAG) };
            if !ep.is_null() {
                // SAFETY: pointer/length come from the validated allocation above (non-null check and exact size precede this slice construction)
                let eslice = unsafe { core::slice::from_raw_parts_mut(ep.cast::<u8>(), bytes) };
                // SAFETY: user pointer/length are the request fields validated above; the nt copy wrapper reports failure instead of faulting
                if unsafe { copy_from_user(list.ptr, eslice) } {
                    nv_win_core::rmapi::fill_gr_info_entries(identity, eslice);
                    // SAFETY: user pointer/length are the request fields validated above; the nt copy wrapper reports failure instead of faulting
                    if unsafe { copy_to_user(list.ptr, eslice) } {
                        st_gr = NvStatus::OK;
                    }
                }
                // SAFETY: pointer came from the matching pool allocation and is freed exactly once on this path
                unsafe { ExFreePoolWithTag(ep, NVWIN_POOL_TAG) };
            }
        }
        // SAFETY: pointer came from the matching pool allocation and is freed exactly once on this path
        unsafe { ExFreePoolWithTag(bounce_raw, NVWIN_POOL_TAG) };
        req.status = st_gr.0;
        let _ = req.encode(&mut buf[NVL_ESC_HEADER_BYTES..NVL_ESC_HEADER_BYTES + 0x20]);
        buf[0x2c..0x30].copy_from_slice(&NVL_ESC_STATUS_SUCCESS.to_le_bytes());
        return Ok(hdr.size as usize);
    }
    if req.cmd == 0x2080_1802 && !bounce_raw.is_null() && psize >= 16 {
        // SAFETY: pointer/length come from the validated allocation above (non-null check and exact size precede this slice construction)
        let bslice = unsafe { core::slice::from_raw_parts(bounce_raw.cast::<u8>(), psize) };
        if let Some(list) = nv_win_abi::escape_params::parse_bus_get_info_params(bslice) {
            // Verified in `621.01` `nvlddmkm.sys` (`0x14015eaf7`): `NV2080_CTRL_BUS_GET_INFO_V2_PARAMS`
            // is 0x1a4 = 420 bytes (4B listSize + 52 * 8B entries).
            const BUS_GET_INFO_V2_SIZE: usize = nv_win_abi::escape_params::BUS_GET_INFO_V2_SIZE;
            // SAFETY: entered only after handle_admin_rm_control_nvos54 validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
            let vp = unsafe {
                ExAllocatePool2(POOL_FLAG_NON_PAGED, BUS_GET_INFO_V2_SIZE, NVWIN_POOL_TAG)
            };
            if !vp.is_null() {
                // SAFETY: entered only after handle_admin_rm_control_nvos54 validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                let vslice = unsafe {
                    core::slice::from_raw_parts_mut(vp.cast::<u8>(), BUS_GET_INFO_V2_SIZE)
                };
                let _ = nv_win_abi::escape_params::build_bus_get_info_v2(vslice, list.count as u32);
                // SAFETY: user pointer/length are the request fields validated above; the nt copy wrapper reports failure instead of faulting
                if unsafe { copy_from_user(list.ptr, &mut vslice[4..4 + list.count * 8]) } {
                    bus_info_user_ptr = list.ptr;
                    bus_info_count = list.count;
                    bus_v2_raw = vp;
                    bus_v2_len = BUS_GET_INFO_V2_SIZE;
                } else {
                    // SAFETY: pointer came from the matching pool allocation and is freed exactly once on this path
                    unsafe { ExFreePoolWithTag(vp, NVWIN_POOL_TAG) };
                }
            }
        }
    }

    let mut dummy = [0u8; 0];
    let params_slice: &mut [u8] = if !bounce_raw.is_null() {
        // SAFETY: pointer/length come from the validated allocation above (non-null check and exact size precede this slice construction)
        unsafe { core::slice::from_raw_parts_mut(bounce_raw.cast::<u8>(), psize) }
    } else {
        &mut dummy
    };

    let rm_st = if !ctx_ptr.is_null() {
        // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
        let ctx = unsafe { &mut *ctx_ptr };
        let identity = ctx.adapter.identity;
        // SAFETY: spinlock was initialized before first use; acquiring it only raises IRQL to DISPATCH_LEVEL
        let _state_guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _gsp_guard = crate::dxgk::GspLockGuard::acquire(&ctx.gsp_lock);
        if !bus_v2_raw.is_null() && !ctx.gsp_session.is_null() {
            let vslice =
                // SAFETY: pointer/length come from the validated allocation above (non-null check and exact size precede this slice construction)
                unsafe { core::slice::from_raw_parts_mut(bus_v2_raw.cast::<u8>(), bus_v2_len) };
            // F2 consult (deny-by-default): the hardcoded BUS_GET_INFO_V2
            // live forward requires the audited allowlist and an allowing
            // hw_gate. The admin device carries no ownership handles, so
            // gate-only discipline applies; on deny the request resolves
            // locally via dispatch_control_params (model-local bus info,
            // or INVALID_CLIENT for unvalidated handles) with no live RM
            // call. nvidia-smi/admin tooling behaviour change: live
            // GSP-RM bus values only once the KMD wires Gate5Inputs.
            if ctx
                .rm_server
                .admin_forward_allowed(nv_win_core::gpu::gsp_rpc::GspAbiVersion::R620, 0x2080_1823)
            {
                // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
                let gsp = unsafe { &mut *ctx.gsp_session };
                match gsp.forward_rm_control_live(&mut ctx.bar0_map, 0x2080_1823, vslice) {
                    Ok(s) => {
                        if s == NvStatus::OK && vslice.len() >= 12 {
                            let pci_bus = (ctx.rm_server.gpu_id() >> 8) & 0xff;
                            nv_win_abi::escape_params::patch_bus_get_info_v2(vslice, pci_bus);
                        }
                        s
                    }
                    Err(_) => NvStatus::NOT_SUPPORTED,
                }
            } else {
                ctx.rm_server.dispatch_control_params(
                    identity,
                    req.h_client,
                    req.h_object,
                    0x2080_1823,
                    vslice,
                )
            }
        } else {
            // When live RTX 5090 GSP-RM is online, prefer live silicon GSP-RM for all flat
            // `NV0080`/`NV2080` telemetry & hardware controls while preserving CPU-local controls
            // (`0x2080_0406` timer correlation, `0x2080_0142` GPU ID, `0x2080_014a` RUSD probe)
            // and explicit `nvdriver` unlock controls (`0x0080_0289` virtualization mode).
            let keep_local_first = nv_win_abi::escape_params::is_local_first_cmd(req.cmd);
            // F2: allowlist alone is not sufficient for a live forward —
            // the hw_gate must also allow (deny-by-default; the admin
            // device has no ownership handles to consult).
            let can_gsp = !keep_local_first
                && !ctx.gsp_session.is_null()
                && nv_win_abi::escape_params::cmd_family_gsp_eligible(req.cmd)
                && ctx
                    .rm_server
                    .admin_forward_allowed(nv_win_core::gpu::gsp_rpc::GspAbiVersion::R620, req.cmd);
            if can_gsp {
                // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
                let gsp = unsafe { &mut *ctx.gsp_session };
                if gsp.ready {
                    match gsp.forward_rm_control_live(&mut ctx.bar0_map, req.cmd, params_slice) {
                        Ok(gsp_st) => {
                            if req.cmd == 0x2080_1823
                                && gsp_st == NvStatus::OK
                                && params_slice.len() >= 12
                            {
                                let pci_bus = (ctx.rm_server.gpu_id() >> 8) & 0xff;
                                nv_win_abi::escape_params::patch_bus_get_info_v2(
                                    params_slice,
                                    pci_bus,
                                );
                            }
                            gsp_st
                        }
                        Err(_) => ctx.rm_server.dispatch_control_params(
                            identity,
                            req.h_client,
                            req.h_object,
                            req.cmd,
                            params_slice,
                        ),
                    }
                } else {
                    ctx.rm_server.dispatch_control_params(
                        identity,
                        req.h_client,
                        req.h_object,
                        req.cmd,
                        params_slice,
                    )
                }
            } else {
                ctx.rm_server.dispatch_control_params(
                    identity,
                    req.h_client,
                    req.h_object,
                    req.cmd,
                    params_slice,
                )
            }
        }
    } else {
        let srv_ptr = ADMIN_RM_SERVER.load(Ordering::Acquire);
        if srv_ptr.is_null() {
            NvStatus::INVALID_CLIENT
        } else {
            // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
            let srv = unsafe { &mut *srv_ptr };
            // SAFETY: spinlock was initialized before first use; acquiring it only raises IRQL to DISPATCH_LEVEL
            let _guard = unsafe { ADMIN_LOCK.lock_raise_to_dpc() };
            srv.dispatch_control_params(None, req.h_client, req.h_object, req.cmd, params_slice)
        }
    };

    if !bus_v2_raw.is_null() {
        if rm_st == NvStatus::OK && bus_info_user_ptr != 0 && bus_info_count > 0 {
            let vslice =
                // SAFETY: pointer/length come from the validated allocation above (non-null check and exact size precede this slice construction)
                unsafe { core::slice::from_raw_parts(bus_v2_raw.cast::<u8>(), bus_v2_len) };
            let copy_bytes = bus_info_count * 8;
            // SAFETY: user pointer/length are the request fields validated above; the nt copy wrapper reports failure instead of faulting
            let _ = unsafe { copy_to_user(bus_info_user_ptr, &vslice[4..4 + copy_bytes]) };
        }
        // SAFETY: pointer came from the matching pool allocation and is freed exactly once on this path
        unsafe { ExFreePoolWithTag(bus_v2_raw, NVWIN_POOL_TAG) };
    }

    if !bounce_raw.is_null() {
        if rm_st == NvStatus::OK {
            // SAFETY: pointer/length come from the validated allocation above (non-null check and exact size precede this slice construction)
            let slice = unsafe { core::slice::from_raw_parts(bounce_raw.cast::<u8>(), psize) };
            // Populate nested user-mode output string buffers for pointer-bearing NV0000 controls
            // at PASSIVE_LEVEL (safely via `MmCopyVirtualMemory`).
            if req.cmd == 0x0000_0101 && psize >= 0x20 {
                let ptrs = nv_win_abi::escape_params::parse_nv0000_string_ptrs(slice);
                let p_drv = ptrs.driver;
                let p_ver = ptrs.version;
                let p_tit = ptrs.title;
                if p_drv != 0 {
                    // SAFETY: user pointer/length are the request fields validated above; the nt copy wrapper reports failure instead of faulting
                    let _ = unsafe { copy_to_user(p_drv, b"621.47\0") };
                }
                if p_ver != 0 {
                    // SAFETY: user pointer/length are the request fields validated above; the nt copy wrapper reports failure instead of faulting
                    let _ = unsafe { copy_to_user(p_ver, b"r620_97-3\0") };
                }
                if p_tit != 0 {
                    // SAFETY: user pointer/length are the request fields validated above; the nt copy wrapper reports failure instead of faulting
                    let _ = unsafe { copy_to_user(p_tit, b"nvdriver-windows\0") };
                }
            } else if req.cmd == 0x0000_0202 && psize >= 0x28 {
                let p_name = nv_win_abi::escape_params::parse_nv0000_name_ptr(slice);
                if p_name != 0 {
                    // SAFETY: entered only after handle_admin_rm_control_nvos54 validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                    let _ = unsafe {
                        copy_to_user(
                            p_name,
                            nv_win_core::rmapi::adapter_product_name(if ctx_ptr.is_null() {
                                None
                            } else {
                                (*ctx_ptr).adapter.identity
                            }),
                        )
                    };
                }
            }
            // SAFETY: user pointer/length are the request fields validated above; the nt copy wrapper reports failure instead of faulting
            let _ = unsafe { copy_to_user(req.params, slice) };
        }
        // SAFETY: pointer came from the matching pool allocation and is freed exactly once on this path
        unsafe { ExFreePoolWithTag(bounce_raw, NVWIN_POOL_TAG) };
    }

    req.status = rm_st.0;
    let _ = req.encode(&mut buf[payload_off..payload_off + RmControl::SIZE]);
    buf[NvAdminIoctlHeader::SIZE + 0x2c..NvAdminIoctlHeader::SIZE + 0x30]
        .copy_from_slice(&NVL_ESC_STATUS_SUCCESS.to_le_bytes());
    Ok(total)
}
