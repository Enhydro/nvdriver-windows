pub use crate::page_model::ProfileScope;

mod accessibility;
mod actions;
mod export;
mod nav;
mod platform;
mod state;
mod view;
mod worker;

#[cfg(windows)]
mod win32;

#[cfg(test)]
mod tests;

#[cfg(test)]
use crate::backend::{TuningLimits, TuningState};

pub use accessibility::AccessibleControl;
pub use export::run_diagnostic_export_job;
pub use nav::NavPage;
pub use platform::run_native;
#[cfg_attr(not(windows), allow(unused_imports))]
pub(in crate::gui) use state::GuiRefreshData;
pub use state::{GuiState, PageView};
pub(in crate::gui) use view::{
    klog_excerpt, monotonic_seconds, os_mode_choices, os_resolutions, profile_default,
    sync_mode_indices,
};
pub(in crate::gui) use worker::GuiWorkerResult;
pub use worker::GuiWorkerSlot;
