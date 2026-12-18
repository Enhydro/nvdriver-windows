mod audio;
mod mode;
mod mpo;
mod topology;

pub use audio::{display_audio_summary, format_audio_summary, DisplayAudioSummary};
pub use mode::{
    CcdApplier, DisplayApplyGuard, DisplayMode, DisplayModePlan, DisplaySource, DisplayTopology,
    MockCcdApplier, PixelFormat,
};
pub use mpo::{validate_mpo_plan, MpoDiagnostic};
pub use topology::{
    format_mode, parse_mode_plan, sample_topology, unavailable_ccd_error, validate_mode,
    DisplayValidationError,
};

#[cfg(test)]
mod tests;
