//! OS-reported display devices and modes for the native Control Panel.
//!
//! The platform-neutral catalog contains only records supplied by the OS. It
//! does not synthesize fallback resolutions or refresh rates.

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisplayModeRecord {
    /// Zero-based index returned by EnumDisplaySettingsExW for this device.
    pub os_mode_index: u32,
    pub width: u32,
    pub height: u32,
    pub bits_per_pixel: u32,
    pub refresh_hz: u32,
    pub orientation: u32,
}

pub const DISPLAY_MODE_CONFIRM_SECONDS: u64 = 15;

/// Platform seam for the guarded mode-change state machine. `snapshot` is an
/// opaque platform-owned byte record; the pure state machine never interprets it.
pub trait DisplayModeApplyBackend {
    fn capture_current(&mut self, device_name: &str) -> Result<Vec<u8>, String>;
    fn test_mode(&mut self, device_name: &str, mode: &DisplayModeRecord) -> Result<(), String>;
    fn apply_mode(&mut self, device_name: &str, mode: &DisplayModeRecord) -> Result<(), String>;
    fn restore(&mut self, device_name: &str, snapshot: &[u8]) -> Result<(), String>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisplayModeApplySession {
    device_name: Option<String>,
    snapshot: Option<Vec<u8>>,
    deadline_seconds: Option<u64>,
    pub status: String,
}

impl DisplayModeApplySession {
    pub fn begin<B: DisplayModeApplyBackend>(
        &mut self,
        catalog: &DisplayModeCatalog,
        device_name: &str,
        requested: &DisplayModeRecord,
        now_seconds: u64,
        backend: &mut B,
    ) -> Result<(), String> {
        if self.snapshot.is_some() {
            return Err("a display change is already awaiting confirmation".to_owned());
        }
        let reported = catalog.adapters.iter().any(|adapter| {
            adapter.device_name == device_name
                && adapter.attached
                && adapter.monitors.iter().any(|monitor| {
                    monitor.attached && monitor.modes.iter().any(|mode| mode == requested)
                })
        });
        if !reported {
            return Err("requested mode is not in the current OS enumeration".to_owned());
        }
        let snapshot = backend.capture_current(device_name)?;
        backend.test_mode(device_name, requested)?;
        self.device_name = Some(device_name.to_owned());
        self.snapshot = Some(snapshot);
        self.deadline_seconds = Some(now_seconds.saturating_add(DISPLAY_MODE_CONFIRM_SECONDS));
        if let Err(error) = backend.apply_mode(device_name, requested) {
            return match self.revert(backend) {
                Ok(()) => Err(error),
                Err(restore) => Err(format!("{error}; immediate restore failed: {restore}")),
            };
        }
        self.status = format!(
            "Mode applied. Confirm within {DISPLAY_MODE_CONFIRM_SECONDS} seconds or it will be restored."
        );
        Ok(())
    }

    pub fn seconds_remaining(&self, now_seconds: u64) -> Option<u64> {
        self.deadline_seconds
            .map(|deadline| deadline.saturating_sub(now_seconds))
    }

    pub fn confirm(&mut self) -> Result<(), String> {
        if self.snapshot.take().is_none() {
            return Err("no display change is awaiting confirmation".to_owned());
        }
        self.device_name = None;
        self.deadline_seconds = None;
        self.status = "Display mode confirmed".to_owned();
        Ok(())
    }

    pub fn revert<B: DisplayModeApplyBackend>(&mut self, backend: &mut B) -> Result<(), String> {
        let (Some(snapshot), Some(device)) =
            (self.snapshot.as_deref(), self.device_name.as_deref())
        else {
            return Err("display rollback state is incomplete".to_owned());
        };
        match backend.restore(device, snapshot) {
            Ok(()) => {
                self.snapshot = None;
                self.device_name = None;
                self.deadline_seconds = None;
                self.status = "Previous display mode restored".to_owned();
                Ok(())
            }
            Err(error) => {
                self.status = format!("Display restore failed: {error}");
                Err(error)
            }
        }
    }

    pub fn poll_timeout<B: DisplayModeApplyBackend>(
        &mut self,
        now_seconds: u64,
        backend: &mut B,
    ) -> Result<bool, String> {
        if self
            .deadline_seconds
            .is_some_and(|deadline| now_seconds >= deadline)
        {
            self.revert(backend)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisplayMonitorRecord {
    pub device_name: String,
    pub description: String,
    pub attached: bool,
    pub modes: Vec<DisplayModeRecord>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisplayAdapterRecord {
    pub device_name: String,
    pub description: String,
    pub attached: bool,
    pub primary: bool,
    pub monitors: Vec<DisplayMonitorRecord>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisplayModeCatalog {
    pub adapters: Vec<DisplayAdapterRecord>,
    pub errors: Vec<String>,
}

#[derive(Default)]
struct DisplayModeQueryState {
    pending: bool,
    result: Option<Result<DisplayModeCatalog, String>>,
    started: Option<std::time::Instant>,
}

#[derive(Clone, Default)]
pub struct DisplayModeQuerySlot(std::sync::Arc<std::sync::Mutex<DisplayModeQueryState>>);

impl std::fmt::Debug for DisplayModeQuerySlot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DisplayModeQuerySlot")
            .field(
                "pending",
                &self.0.lock().map(|value| value.pending).unwrap_or(false),
            )
            .finish()
    }
}

impl PartialEq for DisplayModeQuerySlot {
    fn eq(&self, other: &Self) -> bool {
        if std::sync::Arc::ptr_eq(&self.0, &other.0) {
            return true;
        }
        let left = self.0.lock();
        let right = other.0.lock();
        match (left, right) {
            (Ok(left), Ok(right)) => left.pending == right.pending && left.result == right.result,
            _ => false,
        }
    }
}

impl Eq for DisplayModeQuerySlot {}

impl DisplayModeQuerySlot {
    pub fn start(&self, notify_hwnd: usize) -> Result<(), String> {
        if let Ok(mut slot) = self.0.lock() {
            slot.pending = true;
            slot.result = None;
            slot.started = Some(std::time::Instant::now());
        } else {
            return Err("display mode result lock is poisoned".to_owned());
        }
        let slot = self.clone();
        let spawned = std::thread::Builder::new()
            .name("nvdriver-cpl-display-enum".to_owned())
            .spawn(move || {
                let result = query_windows_catalog();
                let published = if let Ok(mut target) = slot.0.lock()
                    && target.pending
                {
                    target.pending = false;
                    target.started = None;
                    target.result = Some(result);
                    true
                } else {
                    false
                };
                #[cfg(windows)]
                if published {
                    // SAFETY: the window handle is copied as an integer and the
                    // message carries no pointer; the UI reads the shared slot.
                    unsafe {
                        PostMessageW(
                            notify_hwnd as *mut std::ffi::c_void,
                            WM_DISPLAY_MODE_COMPLETE,
                            0,
                            0,
                        );
                    }
                }
                #[cfg(not(windows))]
                let _ = (published, notify_hwnd);
            })
            .map(|_| ())
            .map_err(|error| format!("start display enumeration worker: {error}"));
        if spawned.is_err()
            && let Ok(mut state) = self.0.lock()
        {
            state.pending = false;
            state.started = None;
        }
        spawned
    }

    pub fn take(&self) -> Option<Result<DisplayModeCatalog, String>> {
        self.0.lock().ok().and_then(|mut slot| slot.result.take())
    }

    pub fn pending(&self) -> bool {
        self.0.lock().map(|slot| slot.pending).unwrap_or(false)
    }

    pub fn expire_after(&self, timeout: std::time::Duration) -> bool {
        let Ok(mut state) = self.0.lock() else {
            return false;
        };
        let expired = state
            .started
            .is_some_and(|started| started.elapsed() >= timeout);
        if expired && state.pending {
            state.pending = false;
            state.started = None;
            state.result = Some(Err(
                "display enumeration exceeded its UI wait limit".to_owned()
            ));
            true
        } else {
            false
        }
    }
}

pub const WM_DISPLAY_MODE_COMPLETE: u32 = 0x8000 + 41;

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn PostMessageW(hwnd: *mut std::ffi::c_void, message: u32, wparam: usize, lparam: isize)
        -> i32;
}

impl DisplayModeCatalog {
    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if self.adapters.is_empty() {
            lines.push("Windows reported no display adapters".to_owned());
        }
        for adapter in &self.adapters {
            lines.push(format!(
                "Adapter: {} ({}) [{}{}]",
                adapter.description,
                adapter.device_name,
                if adapter.attached {
                    "attached"
                } else {
                    "detached"
                },
                if adapter.primary { ", primary" } else { "" },
            ));
            if adapter.monitors.is_empty() {
                lines.push("  No monitor devices reported by Windows".to_owned());
            }
            for monitor in &adapter.monitors {
                lines.push(format!(
                    "  Monitor: {} ({}) [{}]",
                    monitor.description,
                    monitor.device_name,
                    if monitor.attached {
                        "attached"
                    } else {
                        "not attached"
                    },
                ));
                if monitor.modes.is_empty() {
                    lines.push("    Windows reported no display modes".to_owned());
                }
                for mode in &monitor.modes {
                    lines.push(format!(
                        "    {} x {} x {} bpp @ {} Hz; orientation {}",
                        mode.width,
                        mode.height,
                        mode.bits_per_pixel,
                        if mode.refresh_hz == 0 {
                            "OS default/unspecified".to_owned()
                        } else {
                            mode.refresh_hz.to_string()
                        },
                        mode.orientation,
                    ));
                }
            }
        }
        lines.extend(
            self.errors
                .iter()
                .map(|error| format!("Display query: {error}")),
        );
        lines
    }
}

#[cfg(windows)]
pub fn query_windows_catalog() -> Result<DisplayModeCatalog, String> {
    win32::query_catalog()
}

#[cfg(not(windows))]
pub fn query_windows_catalog() -> Result<DisplayModeCatalog, String> {
    Err("Windows display mode enumeration is unavailable on this platform".to_owned())
}

#[cfg(windows)]
pub use win32::WindowsModeApplyBackend;

#[cfg(windows)]
mod win32 {
    use super::{
        DisplayAdapterRecord, DisplayModeCatalog, DisplayModeRecord, DisplayMonitorRecord,
    };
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
            let found =
                unsafe { EnumDisplayDevicesW(ptr::null(), adapter_index, &mut raw_adapter, 0) };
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
                ChangeDisplaySettingsExW(
                    name.as_ptr(),
                    &mut mode,
                    ptr::null_mut(),
                    0x2,
                    ptr::null(),
                )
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
        if unsafe { EnumDisplaySettingsExW(name.as_ptr(), requested.os_mode_index, &mut mode, 0) }
            == 0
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct FakeApply {
        calls: Vec<String>,
        fail_test: bool,
        fail_apply: bool,
        fail_restore_once: bool,
    }

    impl DisplayModeApplyBackend for FakeApply {
        fn capture_current(&mut self, device: &str) -> Result<Vec<u8>, String> {
            self.calls.push(format!("capture:{device}"));
            Ok(vec![1, 2, 3])
        }
        fn test_mode(&mut self, _device: &str, _mode: &DisplayModeRecord) -> Result<(), String> {
            self.calls.push("test".to_owned());
            if self.fail_test {
                Err("mode rejected".to_owned())
            } else {
                Ok(())
            }
        }
        fn apply_mode(&mut self, _device: &str, _mode: &DisplayModeRecord) -> Result<(), String> {
            self.calls.push("apply".to_owned());
            if self.fail_apply {
                Err("apply failed after partial change".to_owned())
            } else {
                Ok(())
            }
        }
        fn restore(&mut self, _device: &str, snapshot: &[u8]) -> Result<(), String> {
            self.calls.push(format!("restore:{}", snapshot.len()));
            if self.fail_restore_once {
                self.fail_restore_once = false;
                Err("restore temporarily failed".to_owned())
            } else {
                Ok(())
            }
        }
    }

    fn apply_fixture() -> (DisplayModeCatalog, DisplayModeRecord) {
        let mode = DisplayModeRecord {
            os_mode_index: 7,
            width: 1920,
            height: 1080,
            bits_per_pixel: 32,
            refresh_hz: 120,
            orientation: 0,
        };
        let catalog = DisplayModeCatalog {
            adapters: vec![DisplayAdapterRecord {
                device_name: "DISPLAY1".to_owned(),
                description: "OS display adapter".to_owned(),
                attached: true,
                primary: true,
                monitors: vec![DisplayMonitorRecord {
                    device_name: "MONITOR0".to_owned(),
                    description: "OS monitor".to_owned(),
                    attached: true,
                    modes: vec![mode.clone()],
                }],
            }],
            errors: Vec::new(),
        };
        (catalog, mode)
    }

    #[test]
    fn guarded_mode_change_requires_os_enumeration_and_tests_before_apply() {
        let (catalog, mode) = apply_fixture();
        let mut session = DisplayModeApplySession::default();
        let mut backend = FakeApply::default();
        let mut other = mode.clone();
        other.refresh_hz = 144;
        assert!(session
            .begin(&catalog, "DISPLAY1", &other, 10, &mut backend)
            .is_err());
        assert!(backend.calls.is_empty());
        session
            .begin(&catalog, "DISPLAY1", &mode, 10, &mut backend)
            .unwrap();
        assert_eq!(backend.calls, ["capture:DISPLAY1", "test", "apply"]);
        assert_eq!(session.seconds_remaining(20), Some(5));
        assert!(!session.poll_timeout(24, &mut backend).unwrap());
        assert!(session.poll_timeout(25, &mut backend).unwrap());
        assert_eq!(backend.calls.last().map(String::as_str), Some("restore:3"));
    }

    #[test]
    fn test_failure_prevents_apply_and_confirmation_disarms_revert() {
        let (catalog, mode) = apply_fixture();
        let mut session = DisplayModeApplySession::default();
        let mut backend = FakeApply {
            fail_test: true,
            ..FakeApply::default()
        };
        assert!(session
            .begin(&catalog, "DISPLAY1", &mode, 10, &mut backend)
            .is_err());
        assert_eq!(backend.calls, ["capture:DISPLAY1", "test"]);
        backend.fail_test = false;
        session
            .begin(&catalog, "DISPLAY1", &mode, 10, &mut backend)
            .unwrap();
        session.confirm().unwrap();
        assert_eq!(session.seconds_remaining(11), None);
        assert!(!session.poll_timeout(100, &mut backend).unwrap());
        assert_ne!(backend.calls.last().map(String::as_str), Some("restore:3"));
    }

    #[test]
    fn manual_revert_restores_the_captured_mode() {
        let (catalog, mode) = apply_fixture();
        let mut session = DisplayModeApplySession::default();
        let mut backend = FakeApply::default();
        session
            .begin(&catalog, "DISPLAY1", &mode, 1, &mut backend)
            .unwrap();
        session.revert(&mut backend).unwrap();
        assert_eq!(session.status, "Previous display mode restored");
        assert_eq!(backend.calls.last().map(String::as_str), Some("restore:3"));
    }

    #[test]
    fn failed_initial_restore_keeps_snapshot_for_timeout_retry() {
        let (catalog, mode) = apply_fixture();
        let mut session = DisplayModeApplySession::default();
        let mut backend = FakeApply {
            fail_apply: true,
            fail_restore_once: true,
            ..FakeApply::default()
        };
        assert!(session
            .begin(&catalog, "DISPLAY1", &mode, 2, &mut backend)
            .is_err());
        assert_eq!(session.seconds_remaining(3), Some(14));
        assert!(session.poll_timeout(17, &mut backend).unwrap());
        assert_eq!(
            backend
                .calls
                .iter()
                .filter(|call| call.starts_with("restore:"))
                .count(),
            2
        );
    }

    #[test]
    fn display_mode_lines_preserve_os_reported_resolution_and_hz() {
        let catalog = DisplayModeCatalog {
            adapters: vec![DisplayAdapterRecord {
                device_name: "\\.\\DISPLAY1".to_owned(),
                description: "Basic Display Adapter".to_owned(),
                attached: true,
                primary: true,
                monitors: vec![DisplayMonitorRecord {
                    device_name: "MONITOR\\A".to_owned(),
                    description: "Panel".to_owned(),
                    attached: true,
                    modes: vec![DisplayModeRecord {
                        os_mode_index: 0,
                        width: 1920,
                        height: 1080,
                        bits_per_pixel: 32,
                        refresh_hz: 59,
                        orientation: 0,
                    }],
                }],
            }],
            errors: Vec::new(),
        };
        let lines = catalog.lines();
        assert!(lines
            .iter()
            .any(|line| line.contains("Basic Display Adapter")));
        assert!(lines
            .iter()
            .any(|line| line.contains("1920 x 1080 x 32 bpp @ 59 Hz")));
    }

    #[test]
    fn empty_catalog_does_not_invent_modes() {
        assert_eq!(
            DisplayModeCatalog::default().lines(),
            vec!["Windows reported no display adapters"]
        );
    }

    #[test]
    fn zero_refresh_is_rendered_as_unspecified_not_a_fabricated_rate() {
        let catalog = DisplayModeCatalog {
            adapters: vec![DisplayAdapterRecord {
                device_name: "DISPLAY".to_owned(),
                description: "OS device".to_owned(),
                attached: true,
                primary: false,
                monitors: vec![DisplayMonitorRecord {
                    device_name: "MONITOR".to_owned(),
                    description: "OS monitor".to_owned(),
                    attached: true,
                    modes: vec![DisplayModeRecord {
                        os_mode_index: 0,
                        width: 1280,
                        height: 720,
                        bits_per_pixel: 32,
                        refresh_hz: 0,
                        orientation: 0,
                    }],
                }],
            }],
            errors: Vec::new(),
        };
        assert!(catalog
            .lines()
            .iter()
            .any(|line| line.contains("OS default/unspecified")));
    }

    #[test]
    fn fuzz_display_catalog_labels_and_mode_fields_render_without_panics() {
        let alphabet = ['a', '界', '\n', '\0', '🖥', '\u{7f}'];
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut round = 0;
        while round < 256 {
            let mut label = String::new();
            let mut i = 0;
            while i < 12 {
                seed ^= seed << 13;
                seed ^= seed >> 7;
                seed ^= seed << 17;
                let index = (seed as usize) % alphabet.len();
                if let Some(character) = alphabet.get(index) {
                    label.push(*character);
                }
                i += 1;
            }
            let catalog = DisplayModeCatalog {
                adapters: vec![DisplayAdapterRecord {
                    device_name: label.clone(),
                    description: label.clone(),
                    attached: seed & 1 != 0,
                    primary: seed & 2 != 0,
                    monitors: vec![DisplayMonitorRecord {
                        device_name: label.clone(),
                        description: label,
                        attached: seed & 4 != 0,
                        modes: vec![DisplayModeRecord {
                            os_mode_index: 0,
                            width: seed as u32,
                            height: (seed >> 32) as u32,
                            bits_per_pixel: seed.rotate_left(11) as u32,
                            refresh_hz: seed.rotate_right(9) as u32,
                            orientation: seed.rotate_left(27) as u32,
                        }],
                    }],
                }],
                errors: Vec::new(),
            };
            let lines = catalog.lines();
            assert!(lines.iter().any(|line| line.contains("bpp @")));
            round += 1;
        }
    }
}
