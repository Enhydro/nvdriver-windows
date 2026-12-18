use super::irp::nvwin_major_dispatch;
use super::state::{
    ADMIN_DEVICE_OBJ, ADMIN_DRIVER_OBJ, ADMIN_LOCK, ADMIN_RM_SERVER, ADMIN_USE_FALLBACK_NAME,
    DEV_NAME_UTF16, FALLBACK_DEV_NAME_UTF16, FALLBACK_LINK_NAME_UTF16, FILE_DEVICE_SECURE_OPEN,
    LINK_NAME_UTF16, NV_ADMIN_DEVICE_TYPE, SAVED_DXGK_MAJOR,
};
use crate::nt::{
    DeviceObject, DriverObject, ExAllocatePool2, ExFreePoolWithTag, IoCreateDevice,
    IoCreateSymbolicLink, IoDeleteDevice, IoDeleteSymbolicLink, RtlInitUnicodeString,
    UnicodeString, DO_DEVICE_INITIALIZING, NVWIN_POOL_TAG, POOL_FLAG_NON_PAGED,
};
use core::mem::size_of;
use core::sync::atomic::Ordering;
use nv_win_abi::NtStatus;
use nv_win_core::rmapi::RmServer;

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
