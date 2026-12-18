//! Driver initialization, add-device, unload, and DDI table population.

use crate::admin::{destroy_admin_device, ensure_admin_device_created, hook_major_functions};
use crate::dxgk::kmdod;
use crate::dxgk::{
    dxgk_ddi_acquire_swizzling_range, dxgk_ddi_build_paging_buffer, dxgk_ddi_calibrate_gpu_clock,
    dxgk_ddi_cancel_command, dxgk_ddi_close_allocation, dxgk_ddi_collect_dbg_info,
    dxgk_ddi_commit_vid_pn, dxgk_ddi_control_interrupt, dxgk_ddi_control_interrupt2,
    dxgk_ddi_control_interrupt3, dxgk_ddi_create_allocation, dxgk_ddi_create_context,
    dxgk_ddi_create_device, dxgk_ddi_create_hw_context, dxgk_ddi_create_hw_queue,
    dxgk_ddi_create_process, dxgk_ddi_describe_allocation, dxgk_ddi_destroy_allocation,
    dxgk_ddi_destroy_context, dxgk_ddi_destroy_device, dxgk_ddi_destroy_hw_context,
    dxgk_ddi_destroy_hw_queue, dxgk_ddi_destroy_process, dxgk_ddi_dispatch_io_request,
    dxgk_ddi_display_detect_control, dxgk_ddi_dpc_routine, dxgk_ddi_enum_vid_pn_cofunc_modality,
    dxgk_ddi_escape, dxgk_ddi_exchange_pre_start_info, dxgk_ddi_get_node_metadata,
    dxgk_ddi_get_root_page_table_size, dxgk_ddi_get_scan_line,
    dxgk_ddi_get_standard_allocation_driver_data, dxgk_ddi_interrupt_routine,
    dxgk_ddi_is_supported_vid_pn, dxgk_ddi_map_cpu_host_aperture, dxgk_ddi_notify_surprise_removal,
    dxgk_ddi_open_allocation, dxgk_ddi_patch, dxgk_ddi_preempt_command, dxgk_ddi_present,
    dxgk_ddi_present_to_hw_queue, dxgk_ddi_query_adapter_info, dxgk_ddi_query_child_relations,
    dxgk_ddi_query_child_status, dxgk_ddi_query_connection_change, dxgk_ddi_query_current_fence,
    dxgk_ddi_query_dependent_engine_group, dxgk_ddi_query_device_descriptor,
    dxgk_ddi_query_engine_status, dxgk_ddi_query_vid_pn_hw_capability,
    dxgk_ddi_recommend_functional_vid_pn, dxgk_ddi_recommend_monitor_modes,
    dxgk_ddi_recommend_vid_pn_topology, dxgk_ddi_release_swizzling_range, dxgk_ddi_remove_device,
    dxgk_ddi_render, dxgk_ddi_reset_device, dxgk_ddi_reset_engine, dxgk_ddi_reset_from_timeout,
    dxgk_ddi_reset_hw_engine, dxgk_ddi_restart_from_timeout, dxgk_ddi_set_palette,
    dxgk_ddi_set_pointer_position, dxgk_ddi_set_pointer_shape, dxgk_ddi_set_power_state,
    dxgk_ddi_set_root_page_table, dxgk_ddi_set_stable_power_state,
    dxgk_ddi_set_target_adjusted_colorimetry, dxgk_ddi_set_target_analog_copy_protection,
    dxgk_ddi_set_target_content_type, dxgk_ddi_set_target_gamma, dxgk_ddi_set_timings_from_vid_pn,
    dxgk_ddi_set_vid_pn_source_address, dxgk_ddi_set_vid_pn_source_address_mpo3,
    dxgk_ddi_set_vid_pn_source_visibility, dxgk_ddi_signal_monitored_fence, dxgk_ddi_start_device,
    dxgk_ddi_stop_device, dxgk_ddi_stop_device_and_release_post_display_ownership,
    dxgk_ddi_submit_command, dxgk_ddi_submit_command_to_hw_queue, dxgk_ddi_submit_command_virtual,
    dxgk_ddi_system_display_enable, dxgk_ddi_system_display_write,
    dxgk_ddi_unmap_cpu_host_aperture, dxgk_ddi_update_active_vid_pn_present_path,
    dxgk_ddi_update_monitor_link_info, fw_flip_timing, DriverInitializationData, DxgkInterface,
    PendingD3dSub, WddmAdapterContext, LIVE_ADAPTER_COUNT,
};
use crate::gsp_session::GspRuntimeSession;
use crate::hw_exec::HwExecManager;
use crate::klog;
use crate::nt::{
    DbgPrintEx, DeviceObject, DriverObject, ExAllocatePool2, ExFreePoolWithTag, FileObject,
    IoBuildDeviceIoControlRequest, IoGetDeviceObjectPointer, IoStatusBlock, IofCallDriver, KEvent,
    KeInitializeEvent, KeWaitForSingleObject, NtStatusRaw, ObfDereferenceObject, Pvoid,
    RtlInitUnicodeString, UnicodeString, DPFLTR_ERROR_LEVEL, DPFLTR_IHVVIDEO_ID, NVWIN_POOL_TAG,
    POOL_FLAG_NON_PAGED,
};
use crate::pci::MappedBar0;
use crate::sync::SpinLock;
use core::ffi::c_void;
use core::mem::size_of;
use core::sync::atomic::{AtomicU32, Ordering};
use nv_win_abi::wddm::{
    is_supported_dxgk_interface_version, DXGKDDI_INTERFACE_VERSION_WDDM2_0,
    IOCTL_DXGK_INITIALIZE_V1, IOCTL_DXGK_INITIALIZE_V2,
};
use nv_win_abi::NtStatus;
use nv_win_core::gpu::GpuAdapter;

/// Kernel `dxgkrnl!DxgkInitialize` entry function returned by `\Device\DxgKrnl`
/// internal IOCTL `0x00230047` (or fallback `0x0023003F`).
type DxgkInitializeFn = unsafe extern "system" fn(
    *mut DriverObject,
    *const UnicodeString,
    *mut DriverInitializationData,
) -> NtStatusRaw;

impl DriverInitializationData {
    /// Initializes a zeroed NonPagedPool `DriverInitializationData` in-place (zero stack footprint).
    /// # Safety
    /// dst must point to writable storage for one `DriverInitializationData` (the caller's checked pool allocation); every field is overwritten below.
    pub unsafe fn init_in_place(dst: *mut Self) {
        // SAFETY: pointer validated by the caller (non-null checked pool allocation); write_bytes zeroes exactly one struct, then every field is initialized below
        unsafe {
            core::ptr::write_bytes(dst, 0, 1);
            let table = &mut *dst;
            table.version = nv_win_abi::wddm::DXGKDDI_INTERFACE_VERSION_WDDM2_6;
            table.dxgk_ddi_add_device = Some(dxgk_ddi_add_device);
            table.dxgk_ddi_start_device = Some(dxgk_ddi_start_device);
            table.dxgk_ddi_stop_device = Some(dxgk_ddi_stop_device);
            table.dxgk_ddi_remove_device = Some(dxgk_ddi_remove_device);
            table.dxgk_ddi_dispatch_io_request = Some(dxgk_ddi_dispatch_io_request);
            table.dxgk_ddi_interrupt_routine = Some(dxgk_ddi_interrupt_routine);
            table.dxgk_ddi_dpc_routine = Some(dxgk_ddi_dpc_routine);
            table.dxgk_ddi_query_child_relations = Some(dxgk_ddi_query_child_relations);
            table.dxgk_ddi_query_child_status = Some(dxgk_ddi_query_child_status);
            table.dxgk_ddi_query_device_descriptor = Some(dxgk_ddi_query_device_descriptor);
            table.dxgk_ddi_set_power_state = Some(dxgk_ddi_set_power_state);
            table.dxgk_ddi_reset_device = Some(dxgk_ddi_reset_device);
            table.dxgk_ddi_unload = Some(dxgk_ddi_unload);
            table.dxgk_ddi_query_adapter_info = Some(dxgk_ddi_query_adapter_info);
            table.dxgk_ddi_create_device = Some(dxgk_ddi_create_device);
            table.dxgk_ddi_create_allocation = Some(dxgk_ddi_create_allocation);
            table.dxgk_ddi_destroy_allocation = Some(dxgk_ddi_destroy_allocation);
            table.dxgk_ddi_describe_allocation = Some(dxgk_ddi_describe_allocation);
            table.dxgk_ddi_get_standard_allocation_driver_data =
                Some(dxgk_ddi_get_standard_allocation_driver_data);
            table.dxgk_ddi_acquire_swizzling_range = Some(dxgk_ddi_acquire_swizzling_range);
            table.dxgk_ddi_release_swizzling_range = Some(dxgk_ddi_release_swizzling_range);
            table.dxgk_ddi_patch = Some(dxgk_ddi_patch);
            table.dxgk_ddi_submit_command = Some(dxgk_ddi_submit_command);
            table.dxgk_ddi_preempt_command = Some(dxgk_ddi_preempt_command);
            table.dxgk_ddi_build_paging_buffer = Some(dxgk_ddi_build_paging_buffer);
            table.dxgk_ddi_set_palette = Some(dxgk_ddi_set_palette);
            table.dxgk_ddi_set_pointer_position = Some(dxgk_ddi_set_pointer_position);
            table.dxgk_ddi_set_pointer_shape = Some(dxgk_ddi_set_pointer_shape);
            table.dxgk_ddi_reset_from_timeout = Some(dxgk_ddi_reset_from_timeout);
            table.dxgk_ddi_restart_from_timeout = Some(dxgk_ddi_restart_from_timeout);
            table.dxgk_ddi_escape = Some(dxgk_ddi_escape);
            table.dxgk_ddi_collect_dbg_info = Some(dxgk_ddi_collect_dbg_info);
            table.dxgk_ddi_query_current_fence = Some(dxgk_ddi_query_current_fence);
            table.dxgk_ddi_is_supported_vid_pn = Some(dxgk_ddi_is_supported_vid_pn);
            table.dxgk_ddi_recommend_functional_vid_pn = Some(dxgk_ddi_recommend_functional_vid_pn);
            table.dxgk_ddi_enum_vid_pn_cofunc_modality = Some(dxgk_ddi_enum_vid_pn_cofunc_modality);
            table.dxgk_ddi_set_vid_pn_source_address = Some(dxgk_ddi_set_vid_pn_source_address);
            table.dxgk_ddi_set_vid_pn_source_visibility =
                Some(dxgk_ddi_set_vid_pn_source_visibility);
            table.dxgk_ddi_commit_vid_pn = Some(dxgk_ddi_commit_vid_pn);
            table.dxgk_ddi_update_active_vid_pn_present_path =
                Some(dxgk_ddi_update_active_vid_pn_present_path);
            table.dxgk_ddi_recommend_monitor_modes = Some(dxgk_ddi_recommend_monitor_modes);
            table.dxgk_ddi_recommend_vid_pn_topology = Some(dxgk_ddi_recommend_vid_pn_topology);
            table.dxgk_ddi_get_scan_line = Some(dxgk_ddi_get_scan_line);
            table.dxgk_ddi_control_interrupt = Some(dxgk_ddi_control_interrupt);
            table.dxgk_ddi_destroy_device = Some(dxgk_ddi_destroy_device);
            table.dxgk_ddi_open_allocation = Some(dxgk_ddi_open_allocation);
            table.dxgk_ddi_close_allocation = Some(dxgk_ddi_close_allocation);
            table.dxgk_ddi_render = Some(dxgk_ddi_render);
            table.dxgk_ddi_present = Some(dxgk_ddi_present);
            table.dxgk_ddi_create_context = Some(dxgk_ddi_create_context);
            table.dxgk_ddi_destroy_context = Some(dxgk_ddi_destroy_context);
            table.dxgk_ddi_query_vid_pn_hw_capability = Some(dxgk_ddi_query_vid_pn_hw_capability);
            table.dxgk_ddi_query_dependent_engine_group =
                Some(dxgk_ddi_query_dependent_engine_group);
            table.dxgk_ddi_query_engine_status = Some(dxgk_ddi_query_engine_status);
            table.dxgk_ddi_reset_engine = Some(dxgk_ddi_reset_engine);
            table.dxgk_ddi_stop_device_and_release_post_display_ownership =
                Some(dxgk_ddi_stop_device_and_release_post_display_ownership);
            table.dxgk_ddi_system_display_enable = Some(dxgk_ddi_system_display_enable);
            table.dxgk_ddi_system_display_write = Some(dxgk_ddi_system_display_write);
            table.dxgk_ddi_cancel_command = Some(dxgk_ddi_cancel_command);
            table.dxgk_ddi_notify_surprise_removal = Some(dxgk_ddi_notify_surprise_removal);
            table.dxgk_ddi_get_node_metadata = Some(dxgk_ddi_get_node_metadata);
            table.dxgk_ddi_control_interrupt2 = Some(dxgk_ddi_control_interrupt2);
            table.dxgk_ddi_calibrate_gpu_clock = Some(dxgk_ddi_calibrate_gpu_clock);
            table.dxgk_ddi_submit_command_virtual = Some(dxgk_ddi_submit_command_virtual);
            table.dxgk_ddi_set_root_page_table = Some(dxgk_ddi_set_root_page_table);
            table.dxgk_ddi_get_root_page_table_size = Some(dxgk_ddi_get_root_page_table_size);
            table.dxgk_ddi_map_cpu_host_aperture = Some(dxgk_ddi_map_cpu_host_aperture);
            table.dxgk_ddi_unmap_cpu_host_aperture = Some(dxgk_ddi_unmap_cpu_host_aperture);
            table.dxgk_ddi_create_process = Some(dxgk_ddi_create_process);
            table.dxgk_ddi_destroy_process = Some(dxgk_ddi_destroy_process);
            table.dxgk_ddi_set_stable_power_state = Some(dxgk_ddi_set_stable_power_state);
            table.dxgk_ddi_set_vid_pn_source_address_mpo3 =
                Some(dxgk_ddi_set_vid_pn_source_address_mpo3);
            table.dxgk_ddi_update_monitor_link_info = Some(dxgk_ddi_update_monitor_link_info);
            table.dxgk_ddi_create_hw_context = Some(dxgk_ddi_create_hw_context);
            table.dxgk_ddi_destroy_hw_context = Some(dxgk_ddi_destroy_hw_context);
            table.dxgk_ddi_create_hw_queue = Some(dxgk_ddi_create_hw_queue);
            table.dxgk_ddi_destroy_hw_queue = Some(dxgk_ddi_destroy_hw_queue);
            table.dxgk_ddi_submit_command_to_hw_queue = Some(dxgk_ddi_submit_command_to_hw_queue);
            table.dxgk_ddi_reset_hw_engine = Some(dxgk_ddi_reset_hw_engine);
            table.dxgk_ddi_set_timings_from_vid_pn = Some(dxgk_ddi_set_timings_from_vid_pn);
            table.dxgk_ddi_set_target_gamma = Some(dxgk_ddi_set_target_gamma);
            table.dxgk_ddi_set_target_content_type = Some(dxgk_ddi_set_target_content_type);
            table.dxgk_ddi_set_target_analog_copy_protection =
                Some(dxgk_ddi_set_target_analog_copy_protection);
            table.dxgk_ddi_set_target_adjusted_colorimetry =
                Some(dxgk_ddi_set_target_adjusted_colorimetry);
            table.dxgk_ddi_display_detect_control = Some(dxgk_ddi_display_detect_control);
            table.dxgk_ddi_query_connection_change = Some(dxgk_ddi_query_connection_change);
            table.dxgk_ddi_exchange_pre_start_info = Some(dxgk_ddi_exchange_pre_start_info);
            table.dxgk_ddi_signal_monitored_fence = Some(dxgk_ddi_signal_monitored_fence);
            table.dxgk_ddi_present_to_hw_queue = Some(dxgk_ddi_present_to_hw_queue);
            table.dxgk_ddi_control_interrupt3 = Some(dxgk_ddi_control_interrupt3);
        }
    }
}

/// Sends an internal IOCTL to `\Device\DxgKrnl` requesting the 8-byte `pfnDxgkInitialize` pointer.
/// # Safety
/// dev_obj must be the live `\Device\DxgKrnl` device object from `IoGetDeviceObjectPointer`; the internal IOCTL writes the 8-byte init entry pointer.
unsafe fn query_dxgkrnl_init_fn(
    dev_obj: *mut DeviceObject,
    ioctl_code: u32,
) -> Result<DxgkInitializeFn, NtStatus> {
    let mut pfn_raw: usize = 0;
    let mut event = KEvent::zeroed();
    let mut iosb = IoStatusBlock::default();
    // SAFETY: event is stack storage initialized here before the IRP is built
    unsafe { KeInitializeEvent(&mut event, 0, 0) };

    // SAFETY: dev_obj was validated by the caller; the output buffer is &mut pfn_raw (8 bytes, matching the request length); event/iosb are initialized stack storage
    let irp = unsafe {
        IoBuildDeviceIoControlRequest(
            ioctl_code,
            dev_obj,
            core::ptr::null_mut(),
            0,
            (&mut pfn_raw as *mut usize).cast::<c_void>(),
            size_of::<usize>() as u32,
            1, // InternalDeviceIoControl
            &mut event,
            &mut iosb,
        )
    };
    if irp.is_null() {
        return Err(NtStatus::INSUFFICIENT_RESOURCES);
    }

    // SAFETY: dev_obj/irp validated above; the IRP completes synchronously or via the initialized event waited on below
    let call_st = unsafe { IofCallDriver(dev_obj, irp) };
    let final_st = if call_st == NtStatus::PENDING.raw() {
        // SAFETY: the event initialized above gates this wait for our own IRP; null timeout waits for that completion
        unsafe {
            KeWaitForSingleObject(
                (&mut event as *mut KEvent).cast(),
                0,
                0,
                0,
                core::ptr::null(),
            );
        }
        NtStatus(iosb.status)
    } else {
        NtStatus(call_st)
    };

    if !final_st.is_success() {
        return Err(final_st);
    }
    if pfn_raw == 0 {
        return Err(NtStatus::UNSUCCESSFUL);
    }
    // SAFETY: pfn_raw is dxgkrnl's DxgkInitialize entry pointer for this IOCTL, checked nonzero above; transmuting to the documented fn signature is identity
    Ok(unsafe { core::mem::transmute::<usize, DxgkInitializeFn>(pfn_raw) })
}

/// Opens `\Device\DxgKrnl`, asks it (internal IOCTL `ioctl`) for its init entry point and calls it with
/// `(driver_object, registry_path, init_data)`. Used by the display-only path.
/// # Safety
/// driver_object/registry_path/init_data are the loader-supplied DriverEntry arguments, forwarded unchanged to dxgkrnl's DxgkInitialize.
pub(in crate::dxgk) unsafe fn dxgk_initialize_raw(
    driver_object: *mut DriverObject,
    registry_path: *const UnicodeString,
    init_data: Pvoid,
    ioctl: u32,
) -> NtStatus {
    const DXGKRNL_NAME: [u16; 16] = [
        b'\\' as u16,
        b'D' as u16,
        b'e' as u16,
        b'v' as u16,
        b'i' as u16,
        b'c' as u16,
        b'e' as u16,
        b'\\' as u16,
        b'D' as u16,
        b'x' as u16,
        b'g' as u16,
        b'K' as u16,
        b'r' as u16,
        b'n' as u16,
        b'l' as u16,
        0,
    ];
    let mut dev_name = UnicodeString::empty();
    // SAFETY: dev_name is empty stack storage and DXGKRNL_NAME is a null-terminated constant array
    unsafe { RtlInitUnicodeString(&mut dev_name, DXGKRNL_NAME.as_ptr()) };
    let mut file_obj: *mut FileObject = core::ptr::null_mut();
    let mut dev_obj: *mut DeviceObject = core::ptr::null_mut();
    let st =
        // SAFETY: dev_name initialized immediately above from the constant device name; file_obj/dev_obj out-params are stack locals checked immediately below
        unsafe { IoGetDeviceObjectPointer(&dev_name, 0xC000_0000, &mut file_obj, &mut dev_obj) };
    if st < 0 || dev_obj.is_null() {
        return NtStatus(st);
    }
    // SAFETY: dev_obj is live from IoGetDeviceObjectPointer above (non-null checked)
    let pfn_res = unsafe { query_dxgkrnl_init_fn(dev_obj, ioctl) };
    // SAFETY: file_obj holds the reference from IoGetDeviceObjectPointer above and is dereferenced exactly once here
    unsafe { ObfDereferenceObject(file_obj.cast()) };
    match pfn_res {
        // SAFETY: pfn is dxgkrnl's DxgkInitialize obtained and nonzero-checked by query_dxgkrnl_init_fn; arguments are the loader-supplied values
        Ok(pfn) => NtStatus(unsafe { pfn(driver_object, registry_path, init_data.cast()) }),
        Err(err) => err,
    }
}

/// Exact REA-verified `displib!DxgkInitialize` sequence (`0x1400e2b1c`).
/// # Safety
/// driver_object/registry_path/init_data are the loader-supplied arguments; pointers are null-checked at entry and the version gate runs before use.
pub unsafe fn dxgk_initialize(
    driver_object: *mut DriverObject,
    registry_path: *const UnicodeString,
    init_data: *mut DriverInitializationData,
) -> NtStatus {
    if driver_object.is_null() || registry_path.is_null() || init_data.is_null() {
        return NtStatus::INVALID_PARAMETER;
    }
    // SAFETY: init_data was null-checked at entry and is owned by dxgkrnl for this call; only the version field is read
    let version = unsafe { (*init_data).version };
    if !is_supported_dxgk_interface_version(version) {
        return NtStatus::REVISION_MISMATCH;
    }

    const DXGKRNL_NAME: [u16; 16] = [
        b'\\' as u16,
        b'D' as u16,
        b'e' as u16,
        b'v' as u16,
        b'i' as u16,
        b'c' as u16,
        b'e' as u16,
        b'\\' as u16,
        b'D' as u16,
        b'x' as u16,
        b'g' as u16,
        b'K' as u16,
        b'r' as u16,
        b'n' as u16,
        b'l' as u16,
        0,
    ];

    let mut dev_name = UnicodeString::empty();
    // SAFETY: dev_name is empty stack storage and DXGKRNL_NAME is a null-terminated constant array
    unsafe { RtlInitUnicodeString(&mut dev_name, DXGKRNL_NAME.as_ptr()) };

    let mut file_obj: *mut FileObject = core::ptr::null_mut();
    let mut dev_obj: *mut DeviceObject = core::ptr::null_mut();
    // SAFETY: dev_name initialized immediately above from the constant device name; file_obj/dev_obj out-params are stack locals checked immediately below
    let st = unsafe {
        IoGetDeviceObjectPointer(
            &dev_name,
            0xC000_0000, // GENERIC_READ | GENERIC_WRITE
            &mut file_obj,
            &mut dev_obj,
        )
    };
    if st < 0 || dev_obj.is_null() {
        return NtStatus(st);
    }

    // SAFETY: dev_obj is live from IoGetDeviceObjectPointer above (non-null checked)
    let pfn_res = match unsafe { query_dxgkrnl_init_fn(dev_obj, IOCTL_DXGK_INITIALIZE_V2) } {
        // SAFETY: dev_name initialized immediately above from the constant device name; file_obj/dev_obj out-params are stack locals checked immediately below
        Err(NtStatus::INVALID_DEVICE_REQUEST) => unsafe {
            query_dxgkrnl_init_fn(dev_obj, IOCTL_DXGK_INITIALIZE_V1)
        },
        other => other,
    };

    // SAFETY: file_obj holds the reference from IoGetDeviceObjectPointer above and is dereferenced exactly once here
    unsafe { ObfDereferenceObject(file_obj.cast()) };

    match pfn_res {
        // SAFETY: pfn is dxgkrnl's DxgkInitialize obtained and nonzero-checked by query_dxgkrnl_init_fn; arguments are the loader-supplied values
        Ok(pfn) => NtStatus(unsafe { pfn(driver_object, registry_path, init_data) }),
        Err(err) => err,
    }
}

/// Allocates `DriverInitializationData` in NonPagedPool, populates it, runs `dxgk_initialize`,
/// hooks `\Device\NvAdminDevice`, and frees the init table.
/// # Safety
/// the OS loader passes valid DriverObject/registry pointers at DriverEntry.
pub unsafe fn initialize_miniport_driver(
    driver_object: *mut DriverObject,
    registry_path: *const UnicodeString,
) -> NtStatus {
    // Ampere bring-up registers as a display-only (KMDOD) miniport; build without `display-only` for the full WDDM path.
    if cfg!(feature = "display-only") {
        // SAFETY: per that entry point's contract; loader arguments forwarded unchanged
        return unsafe { kmdod::initialize_display_only_driver(driver_object, registry_path) };
    }
    // SAFETY: called once at DriverEntry before any other klog use
    unsafe { klog::init() };
    // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
    let raw = unsafe {
        ExAllocatePool2(
            POOL_FLAG_NON_PAGED,
            size_of::<DriverInitializationData>(),
            NVWIN_POOL_TAG,
        )
    };
    if raw.is_null() {
        return NtStatus::INSUFFICIENT_RESOURCES;
    }

    let init_data = raw.cast::<DriverInitializationData>();
    // SAFETY: init_data is the non-null pool block checked immediately above; see init_in_place's # Safety contract
    unsafe { DriverInitializationData::init_in_place(init_data) };
    // SAFETY: init_data was null-checked at entry and is owned by dxgkrnl for this call; only the version field is read
    let ddi_ver = unsafe { (*init_data).version };
    // SAFETY: init_data is the initialized pool block above; loader arguments forwarded per dxgk_initialize's contract
    let status = unsafe { dxgk_initialize(driver_object, registry_path, init_data) };
    klog::record(
        b"DxgkInit",
        u64::from(ddi_ver),
        u64::from(status.raw() as u32),
        0,
        0,
    );
    // SAFETY: format string is a compile-time constant and every argument is a plain integer
    unsafe {
        DbgPrintEx(
            DPFLTR_IHVVIDEO_ID,
            DPFLTR_ERROR_LEVEL,
            c"[nvdriver_wddm] DriverEntry DxgkInitialize(ver=0x%x) -> 0x%08x\n"
                .as_ptr()
                .cast(),
            DXGKDDI_INTERFACE_VERSION_WDDM2_0,
            status.raw() as u32,
        );
    }
    // SAFETY: raw is the matching ExAllocatePool2 block freed exactly once here
    unsafe { ExFreePoolWithTag(raw, NVWIN_POOL_TAG) };
    if status.is_success() {
        // SAFETY: driver_object is the loader DriverObject; called once after successful DxgkInitialize
        let hook_st = unsafe { hook_major_functions(driver_object) };
        klog::record(b"HookMJ", u64::from(hook_st.raw() as u32), 0, 0, 0);
    }
    status
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_add_device(
    physical_device_object: *mut DeviceObject,
    miniport_device_context: *mut Pvoid,
) -> NtStatusRaw {
    if physical_device_object.is_null() || miniport_device_context.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }

    // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
    let raw = unsafe {
        ExAllocatePool2(
            POOL_FLAG_NON_PAGED,
            size_of::<WddmAdapterContext>(),
            NVWIN_POOL_TAG,
        )
    };
    if raw.is_null() {
        return NtStatus::INSUFFICIENT_RESOURCES.raw();
    }

    let ctx = raw.cast::<WddmAdapterContext>();
    // SAFETY: pointer validated by the caller (non-null checked pool allocation); write_bytes zeroes exactly one struct, then every field is initialized below
    unsafe {
        core::ptr::write_bytes(ctx, 0, 1);
        let c = &mut *ctx;
        c.physical_device_object = physical_device_object;
        c.dxgk_interface = DxgkInterface::empty();
        c.state_lock = SpinLock::uninit();
        c.state_lock.init();
        c.bar0_map = MappedBar0::unmapped();
        c.bar1_pa = 0;
        c.bar1_size = 0;
        c.d3d_q = [PendingD3dSub::zeroed(); 64];
        c.d3d_q_head = AtomicU32::new(0);
        c.d3d_q_tail = AtomicU32::new(0);
        c.gsp_session = GspRuntimeSession::alloc_uninit();
        c.hw_exec = HwExecManager::alloc_uninit();
        c.adapter = GpuAdapter::new_added();
        c.rm_server.init_zeroed();
        c.wddm_state.init_zeroed();
        c.display.init_zeroed();
        if !c.display_state.init_in_place() {
            // SAFETY: raw is the non-null pool block allocated above, freed
            // exactly once on this early failure path before publication.
            ExFreePoolWithTag(raw, NVWIN_POOL_TAG);
            return NtStatus::INSUFFICIENT_RESOURCES.raw();
        }
        c.present_gate = kmdod::present_gate::PresentGate::new();
        // SAFETY: c is the zeroed pool context; vblank_chain field storage
        // is valid and uninitialized (in-place construction, no stack temp)
        crate::vblank_chain::VblankChainState::init_in_place(
            core::ptr::addr_of_mut!((*c).vblank_chain),
            0,
            4,
            fw_flip_timing(),
        );
        c.submit_validator =
            nv_win_core::gpu::umd_submit_valid::SubmitValidator::with_reference_caps();
        *miniport_device_context = raw;
    }
    LIVE_ADAPTER_COUNT.fetch_add(1, Ordering::AcqRel);
    // SAFETY: called at AddDevice after ctx setup; creates the singleton admin device
    let admin_st = unsafe { ensure_admin_device_created() };
    klog::record(b"AddDevice", u64::from(admin_st.raw() as u32), 0, 0, 0);
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_unload() {
    klog::record(b"Unload", 0, 0, 0, 0);
    // Defensive: no timer DPC may outlive the driver image (no-op when
    // already stopped at Stop/Remove). See RemoveDevice note above.
    kmdod::vsync::stop();
    // SAFETY: called at teardown milestones; flushes the initialized klog ring to the dump file
    unsafe { klog::flush_to_file() };
    // SAFETY: called at RemoveDevice after adapter teardown; destroys the singleton admin device
    unsafe { destroy_admin_device() };
}
