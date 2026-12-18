//! `\Device\NvAdminDevice` / `\DosDevices\NvAdminDevice` control device and
//! `DriverObject->MajorFunction` hook-and-chain IRP dispatcher.
//!
//! REA `[A]`: `621.47` `nvlddmkm.sys` (`0x1461f05bd..0x1461f0a15`, `0x141996c70`, `0x141997ed0`):
//! - Creates `\Device\NvAdminDevice` (`DeviceType = 0x90DE`) and `\DosDevices\NvAdminDevice`.
//! - Saves `dxgkrnl`'s 28 `MajorFunction` pointers after `DxgkInitialize` and installs a
//!   multiplexer that inspects `DeviceObject->DeviceType` (`+0x48`):
//!   - `0x90DE` -> handles `IRP_MJ_CREATE`, `IRP_MJ_CLOSE`, and `IRP_MJ_DEVICE_CONTROL(0x08DE0008)`.
//!   - All other devices -> chains directly to `dxgkrnl`'s saved `MajorFunction[mj]`.

mod device_control;
mod device_lifecycle;
mod irp;
mod nvos54;
mod state;

pub use device_lifecycle::{
    destroy_admin_device, ensure_admin_device_created, hook_major_functions,
};
pub use state::{
    clear_active_adapter_ctx, set_active_adapter_ctx, FILE_DEVICE_SECURE_OPEN, NV_ADMIN_DEVICE_TYPE,
};
