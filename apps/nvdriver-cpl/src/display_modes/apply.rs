use super::catalog::DisplayModeCatalog;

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
