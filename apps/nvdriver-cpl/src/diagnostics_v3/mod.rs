//! Pure diagnostics bundle v3: source-labelled export with redaction.
//!
//! The bundle extends the existing schema v2 sections with build identity,
//! optional CPL-1/CPL-5/vm-evidence sections (null when not supplied), a
//! section-to-source manifest, and a redaction pass over every exported
//! string value. Originals are never mutated: `render_redacted` clones and
//! redacts text into the output buffer only. No new backend query, no new
//! escape, no IPC, and no process spawn are added here.
//!
//! Layout: `redaction` (pure text redactor), `inputs` (optional injected
//! sections), `bundle` (collection + render entry), `render` (sections).

pub mod bundle;
pub mod inputs;
pub mod redaction;
pub mod render;

pub use bundle::DiagnosticsV3;
pub use inputs::{
    DiagnosticsV3Inputs, DriverPackageSummary, DriverStoreInventorySummary, OsBuildInfo,
    StagedPackageFile, StagedPackageSummary, VmEvidenceSummary,
};
pub use redaction::{redact_text, redact_text_with_config, Redactor};

#[cfg(test)]
mod tests;
