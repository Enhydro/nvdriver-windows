mod diagnostics;
mod status;

pub use diagnostics::{
    display_model_diagnostics, offline_model_diagnostics, DisplayModelDiagnostics,
    OfflineModelDiagnostics,
};
pub use status::{
    lifecycle_diagnostic, task_manager_diagnostics, throttle_status_line, GpuStatusView,
    LifecycleDiagnostic, TaskManagerDiagnostics,
};

#[cfg(test)]
mod tests;
