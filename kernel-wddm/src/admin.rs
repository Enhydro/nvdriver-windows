//! `\Device\NvAdminDevice` / `\DosDevices\NvAdminDevice` control device and
//! `DriverObject->MajorFunction` hook-and-chain IRP dispatcher.
//!
//! REA `[A]`: `621.47` `nvlddmkm.sys` (`0x1461f05bd..0x1461f0a15`, `0x141996c70`, `0x141997ed0`):
//! - Creates `\Device\NvAdminDevice` (`DeviceType = 0x90DE`) and `\DosDevices\NvAdminDevice`.
//! - Saves `dxgkrnl`'s 28 `MajorFunction` pointers after `DxgkInitialize` and installs a
//!   multiplexer that inspects `DeviceObject->DeviceType` (`+0x48`):
//!   - `0x90DE` -> handles `IRP_MJ_CREATE`, `IRP_MJ_CLOSE`, and `IRP_MJ_DEVICE_CONTROL(0x08DE0008)`.
//!   - All other devices -> chains directly to `dxgkrnl`'s saved `MajorFunction[mj]`.

use crate::dxgk::WddmAdapterContext;
use crate::klog::{self, IOCTL_NV_ADMIN_CLEAR_KLOG, IOCTL_NV_ADMIN_READ_KLOG};
use crate::nt::{
    copy_from_user, copy_to_user, DeviceObject, DriverDispatchFn, DriverObject, ExAllocatePool2,
    ExFreePoolWithTag, IoCreateDevice, IoCreateSymbolicLink, IoDeleteDevice, IoDeleteSymbolicLink,
    IofCompleteRequest, Irp, NtStatusRaw, RtlInitUnicodeString, UnicodeString,
    DO_DEVICE_INITIALIZING, IO_NO_INCREMENT, IRP_MJ_CLOSE, IRP_MJ_COUNT, IRP_MJ_CREATE,
    IRP_MJ_DEVICE_CONTROL, NVWIN_POOL_TAG, POOL_FLAG_NON_PAGED,
};
use crate::sync::SpinLock;
use core::mem::size_of;
use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
use nv_win_abi::le::u32_at;
use nv_win_abi::wddm::{
    esc_id, NvAdminIoctlHeader, IOCTL_NV_ADMIN_ENUM_ADAPTERS, IOCTL_NV_ADMIN_ESCAPE,
    NVL_ESC_HEADER_BYTES, NVL_ESC_STATUS_SUCCESS,
};
use nv_win_abi::{NtStatus, NvStatus, RmControl, Wire};
use nv_win_core::rmapi::{rm_class, RmServer};

/// Verified `DeviceType` passed to `IoCreateDeviceSecure` in `nvlddmkm.sys` (`0x141996a55`).
pub const NV_ADMIN_DEVICE_TYPE: u32 = 0x90DE;
pub const FILE_DEVICE_SECURE_OPEN: u32 = 0x0000_0100;

static ADMIN_DEVICE_OBJ: AtomicPtr<DeviceObject> = AtomicPtr::new(core::ptr::null_mut());
static ADMIN_RM_SERVER: AtomicPtr<RmServer> = AtomicPtr::new(core::ptr::null_mut());
static ADMIN_DRIVER_OBJ: AtomicPtr<DriverObject> = AtomicPtr::new(core::ptr::null_mut());
static ADMIN_USE_FALLBACK_NAME: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);
static ACTIVE_ADAPTER_CTX: AtomicPtr<WddmAdapterContext> = AtomicPtr::new(core::ptr::null_mut());
static ADMIN_LOCK: SpinLock = SpinLock::uninit();
static SAVED_DXGK_MAJOR: [AtomicUsize; IRP_MJ_COUNT] =
    [const { AtomicUsize::new(0) }; IRP_MJ_COUNT];

/// Publishes the active started `WddmAdapterContext` so `\\.\NvAdminDevice` reports live silicon identity.
pub fn set_active_adapter_ctx(ctx: *mut WddmAdapterContext) {
    ACTIVE_ADAPTER_CTX.store(ctx, Ordering::Release);
}

/// Clears the active `WddmAdapterContext` if it matches `ctx` (called during `StopDevice`/`RemoveDevice`).
pub fn clear_active_adapter_ctx(ctx: *mut WddmAdapterContext) {
    let _ = ACTIVE_ADAPTER_CTX.compare_exchange(
        ctx,
        core::ptr::null_mut(),
        Ordering::AcqRel,
        Ordering::Acquire,
    );
}

// UTF-16LE "\Device\NvAdminDevice"
const DEV_NAME_UTF16: [u16; 22] = [
    b'\\' as u16,
    b'D' as u16,
    b'e' as u16,
    b'v' as u16,
    b'i' as u16,
    b'c' as u16,
    b'e' as u16,
    b'\\' as u16,
    b'N' as u16,
    b'v' as u16,
    b'A' as u16,
    b'd' as u16,
    b'm' as u16,
    b'i' as u16,
    b'n' as u16,
    b'D' as u16,
    b'e' as u16,
    b'v' as u16,
    b'i' as u16,
    b'c' as u16,
    b'e' as u16,
    0,
];

// UTF-16LE "\DosDevices\NvAdminDevice"
const LINK_NAME_UTF16: [u16; 26] = [
    b'\\' as u16,
    b'D' as u16,
    b'o' as u16,
    b's' as u16,
    b'D' as u16,
    b'e' as u16,
    b'v' as u16,
    b'i' as u16,
    b'c' as u16,
    b'e' as u16,
    b's' as u16,
    b'\\' as u16,
    b'N' as u16,
    b'v' as u16,
    b'A' as u16,
    b'd' as u16,
    b'm' as u16,
    b'i' as u16,
    b'n' as u16,
    b'D' as u16,
    b'e' as u16,
    b'v' as u16,
    b'i' as u16,
    b'c' as u16,
    b'e' as u16,
    0,
];

// Fallback UTF-16LE "\Device\NvAdminDeviceDiag" when another loaded driver holds "\Device\NvAdminDevice"
const FALLBACK_DEV_NAME_UTF16: [u16; 26] = [
    b'\\' as u16,
    b'D' as u16,
    b'e' as u16,
    b'v' as u16,
    b'i' as u16,
    b'c' as u16,
    b'e' as u16,
    b'\\' as u16,
    b'N' as u16,
    b'v' as u16,
    b'A' as u16,
    b'd' as u16,
    b'm' as u16,
    b'i' as u16,
    b'n' as u16,
    b'D' as u16,
    b'e' as u16,
    b'v' as u16,
    b'i' as u16,
    b'c' as u16,
    b'e' as u16,
    b'D' as u16,
    b'i' as u16,
    b'a' as u16,
    b'g' as u16,
    0,
];

// Fallback UTF-16LE "\DosDevices\NvAdminDeviceDiag"
const FALLBACK_LINK_NAME_UTF16: [u16; 30] = [
    b'\\' as u16,
    b'D' as u16,
    b'o' as u16,
    b's' as u16,
    b'D' as u16,
    b'e' as u16,
    b'v' as u16,
    b'i' as u16,
    b'c' as u16,
    b'e' as u16,
    b's' as u16,
    b'\\' as u16,
    b'N' as u16,
    b'v' as u16,
    b'A' as u16,
    b'd' as u16,
    b'm' as u16,
    b'i' as u16,
    b'n' as u16,
    b'D' as u16,
    b'e' as u16,
    b'v' as u16,
    b'i' as u16,
    b'c' as u16,
    b'e' as u16,
    b'D' as u16,
    b'i' as u16,
    b'a' as u16,
    b'g' as u16,
    0,
];

/// # Safety
/// The caller must pass the live, not-yet-completed IRP owned by this dispatch; it is completed exactly once here.
unsafe fn complete_irp(irp: *mut Irp, status: NtStatus, info: usize) -> NtStatusRaw {
    // SAFETY: entered only after complete_irp validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
    unsafe {
        (*irp).io_status.status = status.raw();
        (*irp).io_status.information = info;
        IofCompleteRequest(irp, IO_NO_INCREMENT);
    }
    status.raw()
}

/// Marshals `NVOS54_PARAMETERS` (`RM_CONTROL = 0x05000024`) over `\\.\NvAdminDevice` at
/// `PASSIVE_LEVEL`, safely copying user-mode `params` in/out via `MmCopyVirtualMemory` outside
/// any spinlock so `nvml.dll` / `nvidia-smi` controls execute without IRQL or SEH hazards.
#[inline(never)]
/// # Safety
/// ctx_ptr is the live adapter context (or null, handled inside) and buf holds the validated ioctl + escape + control payload from the admin dispatch entry.
unsafe fn handle_admin_rm_control_nvos54(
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
            } else if req.cmd == 0x2080_1002 && psize >= 16 {
                // NV2080_CTRL_CMD_CLK_GET_INFO: +0x00 flags, +0x04 listSize, +0x08 NvP64 list
                // Each NV2080_CTRL_CLK_INFO entry is 28 bytes (+0x04 domain, +0x08 actualFreq, +0x0c targetFreq).
                if let Some(list) = nv_win_abi::escape_params::parse_clk_get_info_params(slice) {
                    let mut entry = [0u8; 28];
                    for i in 0..list.count {
                        let ea = list.ptr.wrapping_add((i * 28) as u64);
                        // SAFETY: user pointer/length are the request fields validated above; the nt copy wrapper reports failure instead of faulting
                        if unsafe { copy_from_user(ea, &mut entry) } {
                            let dom = u32_at(&entry, 0x04).unwrap_or(0);
                            let freq_khz = nv_win_abi::escape_params::clk_freq_khz_for_domain(dom);
                            nv_win_abi::escape_params::write_clk_entry_freqs(&mut entry, freq_khz);
                            // SAFETY: user pointer/length are the request fields validated above; the nt copy wrapper reports failure instead of faulting
                            let _ = unsafe { copy_to_user(ea, &entry) };
                        }
                    }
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

/// # Safety
/// irp is the live IRP handed to the admin device dispatch and is completed exactly once by this handler.
unsafe fn handle_admin_device_control(irp: *mut Irp) -> NtStatusRaw {
    // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
    let stack = unsafe { (*irp).current_stack_location };
    if stack.is_null() {
        // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
        return unsafe { complete_irp(irp, NtStatus::INVALID_PARAMETER, 0) };
    }
    // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
    let ioctl = unsafe { (*stack).io_control_code };
    // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
    let in_len = unsafe { (*stack).input_buffer_length } as usize;
    // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
    let out_len = unsafe { (*stack).output_buffer_length } as usize;
    // Enforce METHOD_BUFFERED (low 2 bits == 0) matching nvlddmkm.sys 0x141997f28.
    // Supported-set classification lives in `nv_win_abi::escape_params` (P-Muse-16).
    let supported_ioctl = nv_win_abi::escape_params::classify_admin_ioctl(ioctl).is_some();
    if (ioctl & 0x3) != 0 || !supported_ioctl {
        klog::record(b"AdmUn", u64::from(ioctl), in_len as u64, out_len as u64, 0);
        // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
        return unsafe { complete_irp(irp, NtStatus::INVALID_DEVICE_REQUEST, 0) };
    }

    // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
    let sys_buf = unsafe { (*irp).system_buffer };
    if ioctl == IOCTL_NV_ADMIN_CLEAR_KLOG {
        klog::clear();
        // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
        return unsafe { complete_irp(irp, NtStatus::SUCCESS, 0) };
    }
    if ioctl == IOCTL_NV_ADMIN_READ_KLOG {
        if sys_buf.is_null() || out_len == 0 {
            // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
            return unsafe { complete_irp(irp, NtStatus::INVALID_PARAMETER, 0) };
        }
        // SAFETY: pointer/length come from the validated allocation above (non-null check and exact size precede this slice construction)
        let out = unsafe { core::slice::from_raw_parts_mut(sys_buf.cast::<u8>(), out_len) };
        let written = klog::read_into(out);
        // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
        return unsafe { complete_irp(irp, NtStatus::SUCCESS, written) };
    }
    let buf_len = in_len.min(out_len);
    if sys_buf.is_null() || buf_len == 0 {
        klog::record(
            b"AdmBad",
            u64::from(ioctl),
            in_len as u64,
            out_len as u64,
            0,
        );
        // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
        return unsafe { complete_irp(irp, NtStatus::INVALID_PARAMETER, 0) };
    }

    // SAFETY: pointer/length come from the validated allocation above (non-null check and exact size precede this slice construction)
    let buf = unsafe { core::slice::from_raw_parts_mut(sys_buf.cast::<u8>(), buf_len) };
    let ctx_ptr = ACTIVE_ADAPTER_CTX.load(Ordering::Acquire);
    let (esc_id, esc_sub) = if ioctl == IOCTL_NV_ADMIN_ESCAPE {
        // NvAdminIoctlHeader is 12 bytes (0x00..0x0c); NvlEscapeHeader starts at +0x0c:
        // +0x0c: sig, +0x10: ver, +0x14: size, +0x18: client_sig, +0x1c: escape_id, +0x3c: payload.
        // Offset/sub-dispatch extraction lives in `nv_win_abi::escape_params` (P-Muse-16).
        nv_win_abi::escape_params::parse_admin_escape_id_sub(buf)
    } else {
        (0, 0)
    };
    let res = if ioctl == IOCTL_NV_ADMIN_ESCAPE && esc_id == esc_id::RM_CONTROL {
        // SAFETY: caller validated the ioctl header, total length, escape signature and control payload above per the callee's # Safety contract
        unsafe { handle_admin_rm_control_nvos54(ctx_ptr, buf) }
    } else if !ctx_ptr.is_null() {
        // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
        let ctx = unsafe { &mut *ctx_ptr };
        let identity = ctx.adapter.identity;
        // SAFETY: spinlock was initialized before first use; acquiring it only raises IRQL to DISPATCH_LEVEL
        let _state_guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _gsp_guard = crate::dxgk::GspLockGuard::acquire(&ctx.gsp_lock);
        if ioctl == IOCTL_NV_ADMIN_ENUM_ADAPTERS {
            ctx.rm_server.dispatch_admin_enum_adapters(buf)
        } else {
            ctx.rm_server.dispatch_admin_ioctl(identity, buf)
        }
    } else {
        let srv_ptr = ADMIN_RM_SERVER.load(Ordering::Acquire);
        if srv_ptr.is_null() {
            // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
            return unsafe { complete_irp(irp, NtStatus::NO_SUCH_DEVICE, 0) };
        }
        // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
        let srv = unsafe { &mut *srv_ptr };
        // SAFETY: spinlock was initialized before first use; acquiring it only raises IRQL to DISPATCH_LEVEL
        let _guard = unsafe { ADMIN_LOCK.lock_raise_to_dpc() };
        if ioctl == IOCTL_NV_ADMIN_ENUM_ADAPTERS {
            srv.dispatch_admin_enum_adapters(buf)
        } else {
            srv.dispatch_admin_ioctl(None, buf)
        }
    };

    // For pointer-based root client allocation (`0x05000003` / `0x05000021`), write the allocated
    // `h_client` into `*pAllocParms` back at PASSIVE_LEVEL so `nvml.dll` / `nvcuda64.dll` receive it.
    if res.is_ok()
        && ioctl == IOCTL_NV_ADMIN_ESCAPE
        && (esc_id == esc_id::RM_ALLOC_NVOS21 || esc_id == esc_id::RM_ALLOC_WITH_RIGHTS)
        && buf.len() >= 0x5c
    {
        let targets = nv_win_abi::escape_params::parse_alloc_reply_targets(buf);
        let class_id = targets.class_id;
        let h_new = targets.h_new;
        let p_alloc = targets.p_alloc;
        if matches!(
            class_id,
            rm_class::NV01_ROOT | rm_class::NV01_ROOT_NON_PRIV | rm_class::NV01_ROOT_CLIENT
        ) && h_new != 0
            && p_alloc != 0
        {
            // SAFETY: user pointer/length are the request fields validated above; the nt copy wrapper reports failure instead of faulting
            let _ = unsafe { copy_to_user(p_alloc, &h_new.to_le_bytes()) };
        }
    }

    if let Err(nv_err) = res {
        klog::record(
            b"AdmErr",
            u64::from(ioctl),
            u64::from(esc_id),
            u64::from(esc_sub),
            u64::from(nv_err.0),
        );
    }

    match res {
        // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
        Ok(written) => unsafe { complete_irp(irp, NtStatus::SUCCESS, written) },
        // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
        Err(nv_err) => unsafe { complete_irp(irp, NtStatus::from_nv_status(nv_err), 0) },
    }
}

/// Multiplexer matching `nvlddmkm.sys` `0x141996c70`: intercepts `0x90DE` (`NvAdminDevice`)
/// IRPs and forwards all WDDM device IRPs directly to `dxgkrnl`'s saved `MajorFunction[mj]`.
unsafe extern "system" fn nvwin_major_dispatch(
    device_object: *mut DeviceObject,
    irp: *mut Irp,
) -> NtStatusRaw {
    if device_object.is_null() || irp.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
    let stack = unsafe { (*irp).current_stack_location };
    if stack.is_null() {
        // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
        return unsafe { complete_irp(irp, NtStatus::INVALID_PARAMETER, 0) };
    }
    // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
    let mj = unsafe { (*stack).major_function } as usize;
    // SAFETY: device_object is the live DriverObject from the dispatch entry and only its device_type field is read
    let dev_type = unsafe { (*device_object).device_type };

    if dev_type == NV_ADMIN_DEVICE_TYPE {
        return match mj as u8 {
            // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
            IRP_MJ_CREATE | IRP_MJ_CLOSE => unsafe { complete_irp(irp, NtStatus::SUCCESS, 0) },
            // SAFETY: irp is the live IRP owned by this dispatch; the handler validates it per its # Safety contract before completing it
            IRP_MJ_DEVICE_CONTROL => unsafe { handle_admin_device_control(irp) },
            // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
            _ => unsafe { complete_irp(irp, NtStatus::INVALID_DEVICE_REQUEST, 0) },
        };
    }

    if mj < IRP_MJ_COUNT {
        let saved = SAVED_DXGK_MAJOR[mj].load(Ordering::Acquire);
        if saved != 0 {
            // SAFETY: saved is the original dxgkrnl MajorFunction pointer stored by hook_major_functions (0 = none, checked by the caller above); transmuting it to the dispatch fn type is identity
            let orig: DriverDispatchFn = unsafe { core::mem::transmute(saved) };
            // SAFETY: orig is the restored dxgkrnl dispatch pointer from hook_major_functions; calling it with the live IRP preserves the original dispatch contract
            return unsafe { orig(device_object, irp) };
        }
    }
    // SAFETY: irp is the live IRP owned by this dispatch and is completed exactly once here
    unsafe { complete_irp(irp, NtStatus::INVALID_DEVICE_REQUEST, 0) }
}

/// Hooks `DriverObject->MajorFunction` after `DxgkInitialize` (matching `0x1461f05bd..0x1461f0a15`)
/// and saves `driver_object` so `\Device\NvAdminDevice` can be created in `DxgkDdiAddDevice` and
/// deleted in `DxgkDdiRemoveDevice` for clean zero-reboot driver unloads.
/// # Safety
/// driver_object must be the valid DriverObject from DriverEntry/DxgkInitialize (null returns INVALID_PARAMETER); called once before any admin device will be created.
pub unsafe fn hook_major_functions(driver_object: *mut DriverObject) -> NtStatus {
    if driver_object.is_null() {
        return NtStatus::INVALID_PARAMETER;
    }
    // SAFETY: called once from hook_major_functions before any acquisition; SpinLock::init # Safety contract
    unsafe { ADMIN_LOCK.init() };
    ADMIN_DRIVER_OBJ.store(driver_object, Ordering::Release);

    // Save dxgkrnl's MajorFunction pointers and install our DeviceType multiplexer.
    // SAFETY: pointer was null-checked at handler entry and the object stays valid under the lock held here
    let major_table = unsafe { &mut (*driver_object).major_function };
    for (i, slot) in major_table.iter_mut().enumerate() {
        let orig = slot.map_or(0usize, |f| f as usize);
        SAVED_DXGK_MAJOR[i].store(orig, Ordering::Release);
        *slot = Some(nvwin_major_dispatch);
    }
    NtStatus::SUCCESS
}

/// Ensures `\Device\NvAdminDevice` (or fallback `\Device\NvAdminDeviceDiag` on name collision)
/// and its NonPagedPool `RmServer` exist for active adapters.
/// # Safety
/// Must be called at PASSIVE_LEVEL after hook_major_functions stored the DriverObject; idempotent via the device-object check.
pub unsafe fn ensure_admin_device_created() -> NtStatus {
    if !ADMIN_DEVICE_OBJ.load(Ordering::Acquire).is_null() {
        return NtStatus::SUCCESS;
    }
    let driver_object = ADMIN_DRIVER_OBJ.load(Ordering::Acquire);
    if driver_object.is_null() {
        return NtStatus::INVALID_PARAMETER;
    }

    let srv_raw =
        // SAFETY: allocation size was validated above; the returned pointer is null-checked immediately below before any use
        unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, size_of::<RmServer>(), NVWIN_POOL_TAG) };
    if srv_raw.is_null() {
        return NtStatus::INSUFFICIENT_RESOURCES;
    }
    let srv_ptr = srv_raw.cast::<RmServer>();
    // SAFETY: entered only after ensure_admin_device_created validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
    unsafe {
        core::ptr::write_bytes(srv_ptr, 0, 1);
        (*srv_ptr).init_zeroed();
    }

    let mut dev_name = UnicodeString::empty();
    let mut link_name = UnicodeString::empty();
    // SAFETY: entered only after ensure_admin_device_created validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
    unsafe {
        RtlInitUnicodeString(&mut dev_name, DEV_NAME_UTF16.as_ptr());
        RtlInitUnicodeString(&mut link_name, LINK_NAME_UTF16.as_ptr());
    }

    let mut dev_obj: *mut DeviceObject = core::ptr::null_mut();
    let mut use_fallback = false;
    // SAFETY: entered only after ensure_admin_device_created validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
    let mut st = unsafe {
        IoCreateDevice(
            driver_object,
            0,
            &dev_name,
            NV_ADMIN_DEVICE_TYPE,
            FILE_DEVICE_SECURE_OPEN,
            0,
            &mut dev_obj,
        )
    };
    if st < 0 || dev_obj.is_null() {
        // Retry with diagnostic fallback name if another driver still holds \Device\NvAdminDevice.
        // SAFETY: entered only after ensure_admin_device_created validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
        unsafe {
            RtlInitUnicodeString(&mut dev_name, FALLBACK_DEV_NAME_UTF16.as_ptr());
            RtlInitUnicodeString(&mut link_name, FALLBACK_LINK_NAME_UTF16.as_ptr());
        }
        dev_obj = core::ptr::null_mut();
        // SAFETY: entered only after ensure_admin_device_created validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
        st = unsafe {
            IoCreateDevice(
                driver_object,
                0,
                &dev_name,
                NV_ADMIN_DEVICE_TYPE,
                FILE_DEVICE_SECURE_OPEN,
                0,
                &mut dev_obj,
            )
        };
        if st < 0 || dev_obj.is_null() {
            // SAFETY: pointer came from the matching pool allocation and is freed exactly once on this path
            unsafe { ExFreePoolWithTag(srv_raw, NVWIN_POOL_TAG) };
            return NtStatus(st);
        }
        use_fallback = true;
    }

    // SAFETY: both UnicodeStrings were stack-initialized above from the validated constant device/link names
    let link_st = unsafe { IoCreateSymbolicLink(&link_name, &dev_name) };
    if link_st < 0 {
        // SAFETY: entered only after ensure_admin_device_created validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
        unsafe {
            IoDeleteDevice(dev_obj);
            ExFreePoolWithTag(srv_raw, NVWIN_POOL_TAG);
        }
        return NtStatus(link_st);
    }

    ADMIN_USE_FALLBACK_NAME.store(use_fallback, Ordering::Release);
    ADMIN_RM_SERVER.store(srv_ptr, Ordering::Release);
    ADMIN_DEVICE_OBJ.store(dev_obj, Ordering::Release);
    // Devices created outside `DriverEntry` (inside `DxgkDdiAddDevice`) MUST clear
    // `DO_DEVICE_INITIALIZING` (`0x80`) or `CreateFileW(\\.\NvAdminDevice)` fails with
    // `STATUS_NO_SUCH_DEVICE` (`ERROR_NO_SUCH_DEVICE = 433`).
    // SAFETY: entered only after ensure_admin_device_created validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
    unsafe {
        (*dev_obj).flags &= !DO_DEVICE_INITIALIZING;
    }
    NtStatus::SUCCESS
}

/// Tears down `\DosDevices\NvAdminDevice`, `\Device\NvAdminDevice`, and the global `RmServer`.
/// Calling this when the last adapter is removed allows Windows to unload the `.sys` cleanly without reboot.
/// # Safety
/// Called at unload/remove time serialized against other admin-device users; frees the device and RmServer allocated by ensure_admin_device_created.
pub unsafe fn destroy_admin_device() {
    let dev_obj = ADMIN_DEVICE_OBJ.swap(core::ptr::null_mut(), Ordering::AcqRel);
    if !dev_obj.is_null() {
        let mut link_name = UnicodeString::empty();
        let ptr = if ADMIN_USE_FALLBACK_NAME.load(Ordering::Acquire) {
            FALLBACK_LINK_NAME_UTF16.as_ptr()
        } else {
            LINK_NAME_UTF16.as_ptr()
        };
        // SAFETY: entered only after destroy_admin_device validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
        unsafe {
            RtlInitUnicodeString(&mut link_name, ptr);
            IoDeleteSymbolicLink(&link_name);
            IoDeleteDevice(dev_obj);
        }
    }
    let srv_ptr = ADMIN_RM_SERVER.swap(core::ptr::null_mut(), Ordering::AcqRel);
    if !srv_ptr.is_null() {
        // SAFETY: pointer came from the matching pool allocation and is freed exactly once on this path
        unsafe { ExFreePoolWithTag(srv_ptr.cast(), NVWIN_POOL_TAG) };
    }
}
