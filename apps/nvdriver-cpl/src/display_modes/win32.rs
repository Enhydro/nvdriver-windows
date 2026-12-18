use super::{DisplayAdapterRecord, DisplayModeCatalog, DisplayModeRecord, DisplayMonitorRecord};
use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

const MAX_DEVICES: u32 = 256;
const MAX_MODES_PER_DEVICE: u32 = 4096;
const DISPLAY_DEVICE_ATTACHED_TO_DESKTOP: u32 = 0x1;
const DISPLAY_DEVICE_PRIMARY_DEVICE: u32 = 0x4;

#[repr(C)]
#[derive(Clone, Copy)]
struct PointL {
    x: i32,
    y: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct PrinterMode {
    orientation: i16,
    paper_size: i16,
    paper_length: i16,
    paper_width: i16,
    scale: i16,
    copies: i16,
    default_source: i16,
    print_quality: i16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct DisplayModeFields {
    position: PointL,
    display_orientation: u32,
    display_fixed_output: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
union ModeFields {
    printer: PrinterMode,
    display: DisplayModeFields,
    raw: [u32; 4],
}

#[repr(C)]
struct DevModeW {
    device_name: [u16; 32],
    spec_version: u16,
    driver_version: u16,
    size: u16,
    driver_extra: u16,
    fields: u32,
    mode_fields: ModeFields,
    color: i16,
    duplex: i16,
    y_resolution: i16,
    tt_option: i16,
    collate: i16,
    form_name: [u16; 32],
    log_pixels: u16,
    bits_per_pixel: u32,
    pels_width: u32,
    pels_height: u32,
    display_flags_or_nup: u32,
    display_frequency: u32,
    icm_method: u32,
    icm_intent: u32,
    media_type: u32,
    dither_type: u32,
    reserved1: u32,
    reserved2: u32,
    panning_width: u32,
    panning_height: u32,
}

impl Default for DevModeW {
    fn default() -> Self {
        Self {
            device_name: [0; 32],
            spec_version: 0,
            driver_version: 0,
            size: 0,
            driver_extra: 0,
            fields: 0,
            mode_fields: ModeFields { raw: [0; 4] },
            color: 0,
            duplex: 0,
            y_resolution: 0,
            tt_option: 0,
            collate: 0,
            form_name: [0; 32],
            log_pixels: 0,
            bits_per_pixel: 0,
            pels_width: 0,
            pels_height: 0,
            display_flags_or_nup: 0,
            display_frequency: 0,
            icm_method: 0,
            icm_intent: 0,
            media_type: 0,
            dither_type: 0,
            reserved1: 0,
            reserved2: 0,
            panning_width: 0,
            panning_height: 0,
        }
    }
}

#[repr(C)]
struct DisplayDeviceW {
    size: u32,
    device_name: [u16; 32],
    device_string: [u16; 128],
    state_flags: u32,
    device_id: [u16; 128],
    device_key: [u16; 128],
}

impl Default for DisplayDeviceW {
    fn default() -> Self {
        Self {
            size: size_of::<Self>() as u32,
            device_name: [0; 32],
            device_string: [0; 128],
            state_flags: 0,
            device_id: [0; 128],
            device_key: [0; 128],
        }
    }
}

fn wide_string(value: &[u16]) -> String {
    let end = value
        .iter()
        .position(|unit| *unit == 0)
        .unwrap_or(value.len());
    String::from_utf16_lossy(value.get(..end).unwrap_or_default())
}

fn display_modes(device_name: &[u16]) -> Vec<DisplayModeRecord> {
    let mut modes = Vec::new();
    for mode_index in 0..MAX_MODES_PER_DEVICE {
        let mut mode = DevModeW::default();
        mode.size = size_of::<DevModeW>() as u16;
        // SAFETY: device_name is NUL-terminated from DISPLAY_DEVICEW and mode
        // is a writable DEVMODEW with its documented size field initialized.
        let present =
            unsafe { EnumDisplaySettingsExW(device_name.as_ptr(), mode_index, &mut mode, 0) };
        if present == 0 {
            break;
        }
        modes.push(DisplayModeRecord {
            os_mode_index: mode_index,
            width: mode.pels_width,
            height: mode.pels_height,
            bits_per_pixel: mode.bits_per_pixel,
            refresh_hz: mode.display_frequency,
            // SAFETY: EnumDisplaySettingsExW filled the documented display
            // union member for the returned display mode.
            orientation: unsafe { mode.mode_fields.display.display_orientation },
        });
    }
    modes
}

pub fn query_catalog() -> Result<DisplayModeCatalog, String> {
    let mut catalog = DisplayModeCatalog::default();
    let mut found_adapter = false;
    for adapter_index in 0..MAX_DEVICES {
        let mut raw_adapter = DisplayDeviceW::default();
        // SAFETY: raw_adapter is initialized with its documented byte size.
        let found = unsafe { EnumDisplayDevicesW(ptr::null(), adapter_index, &mut raw_adapter, 0) };
        if found == 0 {
            break;
        }
        found_adapter = true;
        let mut adapter = DisplayAdapterRecord {
            device_name: wide_string(&raw_adapter.device_name),
            description: wide_string(&raw_adapter.device_string),
            attached: raw_adapter.state_flags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != 0,
            primary: raw_adapter.state_flags & DISPLAY_DEVICE_PRIMARY_DEVICE != 0,
            monitors: Vec::new(),
        };
        for monitor_index in 0..MAX_DEVICES {
            let mut raw_monitor = DisplayDeviceW::default();
            // SAFETY: adapter name is a NUL-terminated DISPLAY_DEVICEW
            // string; raw_monitor has its documented size initialized.
            let found_monitor = unsafe {
                EnumDisplayDevicesW(
                    raw_adapter.device_name.as_ptr(),
                    monitor_index,
                    &mut raw_monitor,
                    0,
                )
            };
            if found_monitor == 0 {
                break;
            }
            adapter.monitors.push(DisplayMonitorRecord {
                device_name: wide_string(&raw_monitor.device_name),
                description: wide_string(&raw_monitor.device_string),
                attached: raw_monitor.state_flags & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP != 0,
                // EnumDisplaySettingsExW expects the display-device name
                // (for example \\.\DISPLAY1), not the monitor PnP path.
                modes: display_modes(&raw_adapter.device_name),
            });
        }
        catalog.adapters.push(adapter);
    }
    if !found_adapter {
        return Err("EnumDisplayDevicesW returned no display adapter".to_owned());
    }
    Ok(catalog)
}

#[link(name = "user32")]
unsafe extern "system" {
    fn EnumDisplayDevicesW(
        device: *const u16,
        device_number: u32,
        display_device: *mut DisplayDeviceW,
        flags: u32,
    ) -> i32;
    fn EnumDisplaySettingsExW(
        device_name: *const u16,
        mode_number: u32,
        dev_mode: *mut DevModeW,
        flags: u32,
    ) -> i32;
    fn ChangeDisplaySettingsExW(
        device_name: *const u16,
        dev_mode: *mut DevModeW,
        hwnd: *mut c_void,
        flags: u32,
        lparam: *const c_void,
    ) -> i32;
}

pub struct WindowsModeApplyBackend;

impl super::DisplayModeApplyBackend for WindowsModeApplyBackend {
    fn capture_current(&mut self, device_name: &str) -> Result<Vec<u8>, String> {
        let name: Vec<u16> = device_name.encode_utf16().chain([0]).collect();
        let mut mode = DevModeW::default();
        mode.size = size_of::<DevModeW>() as u16;
        // SAFETY: initialized DEVMODEW and a terminated device name.
        if unsafe { EnumDisplaySettingsExW(name.as_ptr(), u32::MAX, &mut mode, 0) } == 0 {
            return Err("EnumDisplaySettingsExW(current) failed".to_owned());
        }
        // SAFETY: DEVMODEW is a fully initialized fixed-size record; the bytes
        // are immediately copied into owned memory for the rollback window.
        let bytes = unsafe {
            std::slice::from_raw_parts(
                (&mode as *const DevModeW).cast::<u8>(),
                size_of::<DevModeW>(),
            )
        };
        Ok(bytes.to_vec())
    }

    fn test_mode(
        &mut self,
        device_name: &str,
        requested: &DisplayModeRecord,
    ) -> Result<(), String> {
        let (name, mut mode) = requested_devmode(device_name, requested)?;
        // SAFETY: mode came from EnumDisplaySettingsExW for this device.
        let status = unsafe {
            ChangeDisplaySettingsExW(name.as_ptr(), &mut mode, ptr::null_mut(), 0x2, ptr::null())
        };
        check_change_status(status, "CDS_TEST")
    }

    fn apply_mode(
        &mut self,
        device_name: &str,
        requested: &DisplayModeRecord,
    ) -> Result<(), String> {
        let (name, mut mode) = requested_devmode(device_name, requested)?;
        // Called only after an explicit user action and successful CDS_TEST.
        let status = unsafe {
            ChangeDisplaySettingsExW(
                name.as_ptr(),
                &mut mode,
                ptr::null_mut(),
                0x1 | 0x4000_0000,
                ptr::null(),
            )
        };
        check_change_status(status, "CDS_UPDATEREGISTRY|CDS_RESET")
    }

    fn restore(&mut self, device_name: &str, snapshot: &[u8]) -> Result<(), String> {
        if snapshot.len() != size_of::<DevModeW>() {
            return Err("saved DEVMODEW snapshot has an unexpected size".to_owned());
        }
        let name: Vec<u16> = device_name.encode_utf16().chain([0]).collect();
        let mut mode = DevModeW::default();
        // SAFETY: length matches the destination record exactly; the byte
        // snapshot originated from a DEVMODEW copied by capture_current.
        unsafe {
            ptr::copy_nonoverlapping(
                snapshot.as_ptr(),
                (&mut mode as *mut DevModeW).cast::<u8>(),
                snapshot.len(),
            );
        }
        // SAFETY: mode was restored from a previously returned DEVMODEW.
        let status = unsafe {
            ChangeDisplaySettingsExW(
                name.as_ptr(),
                &mut mode,
                ptr::null_mut(),
                0x1 | 0x4000_0000,
                ptr::null(),
            )
        };
        check_change_status(status, "restore previous mode")
    }
}

fn requested_devmode(
    device_name: &str,
    requested: &DisplayModeRecord,
) -> Result<(Vec<u16>, DevModeW), String> {
    let name: Vec<u16> = device_name.encode_utf16().chain([0]).collect();
    let mut mode = DevModeW::default();
    mode.size = size_of::<DevModeW>() as u16;
    // SAFETY: initialized record; index was returned by the OS mode query.
    if unsafe { EnumDisplaySettingsExW(name.as_ptr(), requested.os_mode_index, &mut mode, 0) } == 0
    {
        return Err("selected OS display mode is no longer available".to_owned());
    }
    if mode.pels_width != requested.width
        || mode.pels_height != requested.height
        || mode.bits_per_pixel != requested.bits_per_pixel
        || mode.display_frequency != requested.refresh_hz
    {
        return Err("OS display mode changed since enumeration; refresh the list".to_owned());
    }
    Ok((name, mode))
}

fn check_change_status(status: i32, operation: &str) -> Result<(), String> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!(
            "ChangeDisplaySettingsExW {operation} returned {status}"
        ))
    }
}

const _: [(); 220] = [(); size_of::<DevModeW>()];
const _: [(); 840] = [(); size_of::<DisplayDeviceW>()];

#[allow(dead_code)]
fn _abi_layout_assertions() {
    let _ = size_of::<PointL>();
    let _ = size_of::<PrinterMode>();
    let _ = size_of::<DisplayModeFields>();
    let _ = size_of::<ModeFields>();
    let _ = size_of::<DevModeW>();
    let _ = size_of::<DisplayDeviceW>();
    let _ = ptr::null::<c_void>();
}
