use super::apply::DisplayModeRecord;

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
pub(super) struct DisplayModeQueryState {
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
    super::win32::query_catalog()
}

#[cfg(not(windows))]
pub fn query_windows_catalog() -> Result<DisplayModeCatalog, String> {
    Err("Windows display mode enumeration is unavailable on this platform".to_owned())
}
