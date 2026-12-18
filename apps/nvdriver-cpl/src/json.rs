//! Minimal dependency-free JSON encoding helpers for CLI responses.

mod diagnostics;
mod display;
mod encode;
mod profiles;
mod system;
mod vm_evidence;

pub use diagnostics::{
    diagnostic_bundle, display_models, gpu_status, offline_model_command, taskmgr,
};
pub use display::{
    display_apply, display_audio, display_mpo_check, display_status, hlk_preflight, scanout_status,
    topology,
};
pub use encode::{command_result, quote};
pub use profiles::{effective_profile, profile_apps, profile_picker, profiles};
pub use system::{
    adapters, driver_health, driver_packages, driver_plan, frame_stats, hud, telemetry,
    telemetry_history, tuning, unlocks,
};
pub use vm_evidence::vm_evidence;

#[cfg(test)]
mod tests;
