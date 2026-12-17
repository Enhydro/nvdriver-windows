//! Host-testable GUI diagnostic export job seam.
//!
//! The native worker thread and the host tests both call this function so
//! the GUI writes the same redacted schema-v3 bundle as the CLI.

use crate::backend::GpuControlBackend;
use crate::diagnostics_export::{
    ExistingFilePolicy, ExportOutcome, write_redacted_bundle,
};
use crate::diagnostics_v3::DiagnosticsV3Inputs;
use crate::profiles::ProfileSet;
use std::path::Path;

/// Run one diagnostic export job to an explicit, caller-chosen path.
pub fn run_diagnostic_export_job(
    backend: &mut dyn GpuControlBackend,
    profiles: &ProfileSet,
    inputs: &DiagnosticsV3Inputs,
    path: &Path,
    existing_file: ExistingFilePolicy,
) -> Result<ExportOutcome, String> {
    let (_bundle, outcome) =
        write_redacted_bundle(path, backend, profiles, inputs, existing_file)?;
    Ok(outcome)
}

#[cfg(test)]
#[path = "export_tests.rs"]
mod tests;
