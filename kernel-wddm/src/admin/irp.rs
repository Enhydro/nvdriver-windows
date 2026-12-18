use super::device_control::handle_admin_device_control;
use super::state::{NV_ADMIN_DEVICE_TYPE, SAVED_DXGK_MAJOR};
use crate::nt::{
    DeviceObject, DriverDispatchFn, IofCompleteRequest, Irp, NtStatusRaw, IO_NO_INCREMENT,
    IRP_MJ_CLOSE, IRP_MJ_COUNT, IRP_MJ_CREATE, IRP_MJ_DEVICE_CONTROL,
};
use core::sync::atomic::Ordering;
use nv_win_abi::NtStatus;

/// # Safety
/// The caller must pass the live, not-yet-completed IRP owned by this dispatch; it is completed exactly once here.
pub(in crate::admin) unsafe fn complete_irp(
    irp: *mut Irp,
    status: NtStatus,
    info: usize,
) -> NtStatusRaw {
    // SAFETY: entered only after complete_irp validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
    unsafe {
        (*irp).io_status.status = status.raw();
        (*irp).io_status.information = info;
        IofCompleteRequest(irp, IO_NO_INCREMENT);
    }
    status.raw()
}

/// Multiplexer matching `nvlddmkm.sys` `0x141996c70`: intercepts `0x90DE` (`NvAdminDevice`)
/// IRPs and forwards all WDDM device IRPs directly to `dxgkrnl`'s saved `MajorFunction[mj]`.
pub(in crate::admin) unsafe extern "system" fn nvwin_major_dispatch(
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
