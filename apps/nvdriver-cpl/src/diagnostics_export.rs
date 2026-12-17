//! Shared redacted diagnostics export path for CLI and GUI.
//!
//! Both front ends call this module so schema-v3 collection, redaction, and
//! file creation cannot diverge. The export contains only the redacted v3
//! JSON (no raw klog excerpt) and writes either a brand-new file or a
//! path whose overwrite the caller/user explicitly confirmed.

use crate::backend::GpuControlBackend;
use crate::diagnostics_v3::{DiagnosticsV3, DiagnosticsV3Inputs, Redactor};
use crate::profiles::ProfileSet;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Whether an existing destination file may be replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExistingFilePolicy {
    /// Collision-safe default: fail if the destination already exists.
    Refuse,
    /// Overwrite only after an explicit user confirmation (for example a
    /// save-dialog overwrite prompt or an explicit CLI `--out` path).
    ReplaceConfirmed,
}

/// Redacted v3 bundle text and replacement count.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RedactedBundle {
    pub json: String,
    pub redactions_applied: usize,
}

/// Result of writing a redacted bundle to a chosen path.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportOutcome {
    pub path: PathBuf,
    pub redactions_applied: usize,
}

/// Collect and redact schema-v3 diagnostics without writing a file.
pub fn collect_redacted_bundle(
    backend: &mut dyn GpuControlBackend,
    profiles: &ProfileSet,
    inputs: &DiagnosticsV3Inputs,
) -> RedactedBundle {
    let (json, redactions_applied) = DiagnosticsV3::collect(backend, profiles, inputs)
        .render_redacted_with_count(&Redactor::default());
    RedactedBundle {
        json,
        redactions_applied,
    }
}

/// Collect, redact, and write the schema-v3 diagnostics bundle.
///
/// Returns the redacted text (so the CLI can echo exactly what was saved)
/// and the outcome/path/count for the GUI. The caller chooses whether an
/// existing file is refused or was explicitly confirmed for replacement.
pub fn write_redacted_bundle(
    path: &Path,
    backend: &mut dyn GpuControlBackend,
    profiles: &ProfileSet,
    inputs: &DiagnosticsV3Inputs,
    existing_file: ExistingFilePolicy,
) -> Result<(RedactedBundle, ExportOutcome), String> {
    if path.as_os_str().is_empty() {
        return Err("diagnostic export path is empty".to_owned());
    }
    let bundle = collect_redacted_bundle(backend, profiles, inputs);
    write_bundle_file(path, &bundle.json, existing_file)?;
    let outcome = ExportOutcome {
        path: path.to_path_buf(),
        redactions_applied: bundle.redactions_applied,
    };
    Ok((bundle, outcome))
}

fn write_bundle_file(
    path: &Path,
    content: &str,
    existing_file: ExistingFilePolicy,
) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    match existing_file {
        ExistingFilePolicy::Refuse => {
            options.create_new(true);
        }
        ExistingFilePolicy::ReplaceConfirmed => {
            options.create(true).truncate(true);
        }
    }
    let mut file = options.open(path).map_err(|error| {
        if existing_file == ExistingFilePolicy::Refuse
            && error.kind() == std::io::ErrorKind::AlreadyExists
        {
            format!(
                "refusing to overwrite existing file {}; choose a new path",
                path.display()
            )
        } else {
            format!("write {}: {error}", path.display())
        }
    })?;
    file.write_all(content.as_bytes())
        .and_then(|_| file.flush())
        .map_err(|error| format!("write {}: {error}", path.display()))
}

#[cfg(test)]
#[path = "diagnostics_export_tests.rs"]
mod tests;
