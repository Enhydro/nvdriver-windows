use crate::dxgk::WddmAdapterContext;
use crate::nt::{DeviceObject, DriverObject, IRP_MJ_COUNT};
use crate::sync::SpinLock;
use core::sync::atomic::{AtomicPtr, AtomicUsize, Ordering};
use nv_win_core::rmapi::RmServer;

/// Verified `DeviceType` passed to `IoCreateDeviceSecure` in `nvlddmkm.sys` (`0x141996a55`).
pub const NV_ADMIN_DEVICE_TYPE: u32 = 0x90DE;
pub const FILE_DEVICE_SECURE_OPEN: u32 = 0x0000_0100;

pub(in crate::admin) static ADMIN_DEVICE_OBJ: AtomicPtr<DeviceObject> =
    AtomicPtr::new(core::ptr::null_mut());
pub(in crate::admin) static ADMIN_RM_SERVER: AtomicPtr<RmServer> =
    AtomicPtr::new(core::ptr::null_mut());
pub(in crate::admin) static ADMIN_DRIVER_OBJ: AtomicPtr<DriverObject> =
    AtomicPtr::new(core::ptr::null_mut());
pub(in crate::admin) static ADMIN_USE_FALLBACK_NAME: core::sync::atomic::AtomicBool =
    core::sync::atomic::AtomicBool::new(false);
pub(in crate::admin) static ACTIVE_ADAPTER_CTX: AtomicPtr<WddmAdapterContext> =
    AtomicPtr::new(core::ptr::null_mut());
pub(in crate::admin) static ADMIN_LOCK: SpinLock = SpinLock::uninit();
pub(in crate::admin) static SAVED_DXGK_MAJOR: [AtomicUsize; IRP_MJ_COUNT] =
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
pub(in crate::admin) const DEV_NAME_UTF16: [u16; 22] = [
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
pub(in crate::admin) const LINK_NAME_UTF16: [u16; 26] = [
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
pub(in crate::admin) const FALLBACK_DEV_NAME_UTF16: [u16; 26] = [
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
pub(in crate::admin) const FALLBACK_LINK_NAME_UTF16: [u16; 30] = [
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
