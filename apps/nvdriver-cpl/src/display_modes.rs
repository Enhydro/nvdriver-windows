//! OS-reported display devices and modes for the native Control Panel.
//!
//! The platform-neutral catalog contains only records supplied by the OS. It
//! does not synthesize fallback resolutions or refresh rates.

mod apply;
mod catalog;
#[cfg(windows)]
mod win32;

pub use apply::{
    DisplayModeApplyBackend, DisplayModeApplySession, DisplayModeRecord,
    DISPLAY_MODE_CONFIRM_SECONDS,
};
pub use catalog::{
    query_windows_catalog, DisplayAdapterRecord, DisplayModeCatalog, DisplayModeQuerySlot,
    DisplayMonitorRecord, WM_DISPLAY_MODE_COMPLETE,
};
#[cfg(windows)]
pub use win32::WindowsModeApplyBackend;

#[cfg(test)]
mod tests;
