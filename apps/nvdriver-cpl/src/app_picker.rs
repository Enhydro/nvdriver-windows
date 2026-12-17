//! Pure per-application process picker model for local profiles.
//!
//! Process records are injected (mock fixture or a future `#[cfg(windows)]`
//! Toolhelp32 seam). This module only normalizes executable names through
//! `profiles::normalize_application_key`, deduplicates rows by normalized
//! app key, and attaches an application to the local `ProfileSet`. It never
//! enumerates live processes, spawns anything, or writes OS GPU preference
//! registry values.

use crate::backend::{BackendError, GpuControlBackend};
use crate::profiles::{ProfileError, ProfileSet, normalize_application_key};

/// One injected running-process record.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessRecord {
    pub pid: u32,
    pub exe_path: String,
    pub window_title: Option<String>,
}

/// One picker row shown in the Manage 3D Settings page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PickerRow {
    pub pid: u32,
    pub app_key: String,
    pub display_name: String,
    pub already_attached: bool,
}


/// Build deterministic picker rows from injected process records.
///
/// Non-executable paths are skipped, duplicate app keys keep the lowest pid,
/// and rows are sorted by normalized app key then pid.
pub fn picker_rows(processes: &[ProcessRecord], profiles: &ProfileSet) -> Vec<PickerRow> {
    let mut rows: Vec<PickerRow> = Vec::new();
    for process in processes {
        let Ok(app_key) = normalize_application_key(&process.exe_path) else {
            continue;
        };
        let basename = process
            .exe_path
            .replace('\\', "/")
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_owned();
        let display_name = match process.window_title.as_deref().map(str::trim) {
            Some(title) if !title.is_empty() => format!("{basename} ({title})"),
            _ => basename,
        };
        rows.push(PickerRow {
            pid: process.pid,
            app_key: app_key.clone(),
            display_name,
            already_attached: profiles.applications.contains_key(&app_key),
        });
    }
    rows.sort_by(|left, right| {
        left.app_key
            .cmp(&right.app_key)
            .then(left.pid.cmp(&right.pid))
    });
    rows.dedup_by(|later, earlier| later.app_key == earlier.app_key);
    rows
}

/// Attach a picker row to the local per-app profile scope.
///
/// Returns the normalized app key. A duplicate attach is a no-op that keeps
/// existing settings and returns the existing normalized key. This only
/// edits the in-memory `ProfileSet`; it does not write the profile file or
/// any driver/registry setting.
pub fn attach_process(profiles: &mut ProfileSet, row: &PickerRow) -> Result<String, ProfileError> {
    let app_key = normalize_application_key(&row.app_key)?;
    profiles.applications.entry(app_key.clone()).or_default();
    Ok(app_key)
}

/// Optional sibling backend trait for process enumeration. Default is
/// unavailable until a Windows Toolhelp32 seam is wired.
pub trait ProcessSource {
    fn list_processes(&mut self) -> Result<Vec<ProcessRecord>, BackendError> {
        Err(BackendError(
            "process enumeration unavailable (live Windows process seam is not wired)".to_owned(),
        ))
    }
}

impl ProcessSource for crate::backend::MockBackend {
    fn list_processes(&mut self) -> Result<Vec<ProcessRecord>, BackendError> {
        Ok(mock_processes())
    }
}

impl ProcessSource for dyn GpuControlBackend + '_ {
    fn list_processes(&mut self) -> Result<Vec<ProcessRecord>, BackendError> {
        if self.is_mock() {
            Ok(mock_processes())
        } else {
            Err(BackendError(
                "process enumeration unavailable (live Windows process seam is not wired)"
                    .to_owned(),
            ))
        }
    }
}

/// Deterministic fixture process list for mock/offline CLI and tests.
pub fn mock_processes() -> Vec<ProcessRecord> {
    vec![
        ProcessRecord {
            pid: 4243,
            exe_path: r"C:\Games\ExampleGame.EXE".to_owned(),
            window_title: Some("Duplicate window".to_owned()),
        },
        ProcessRecord {
            pid: 4242,
            exe_path: r"C:\Games\ExampleGame.EXE".to_owned(),
            window_title: Some("Example Game".to_owned()),
        },
        ProcessRecord {
            pid: 1337,
            exe_path: "/opt/apps/launcher.exe".to_owned(),
            window_title: None,
        },
        ProcessRecord {
            pid: 9001,
            exe_path: r"C:\Windows\System32\notepad.exe".to_owned(),
            window_title: Some("Untitled - Notepad".to_owned()),
        },
        ProcessRecord {
            pid: 77,
            exe_path: "/bin/not-an-exe".to_owned(),
            window_title: None,
        },
        ProcessRecord {
            pid: 78,
            exe_path: String::new(),
            window_title: None,
        },
    ]
}

#[cfg(test)]
#[path = "app_picker_tests.rs"]
mod tests;
