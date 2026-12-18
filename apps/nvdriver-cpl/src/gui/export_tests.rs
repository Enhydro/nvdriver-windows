use super::*;
use crate::backend::{GpuControlBackend, MockBackend};
use crate::diagnostics_export::ExistingFilePolicy;
use crate::diagnostics_v3::DiagnosticsV3Inputs;
use crate::profiles::ProfileSet;
use std::path::PathBuf;

fn temp_path(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "nvdriver-cpl-gui-export-{name}-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    path
}

fn sensitive_fixture() -> (MockBackend, ProfileSet) {
    let mut backend = MockBackend::default();
    let mut adapters = backend.enumerate_adapters().unwrap();
    adapters[0].name = r"C:\Users\alice\Secret GPU".to_owned();
    adapters[0].branch = r"\\FILESERVER\share\branch".to_owned();
    backend.set_adapters(adapters);
    let mut profiles = ProfileSet::default();
    profiles
        .set_global("custom_user_path", r"/home/alice/private")
        .unwrap();
    (backend, profiles)
}

#[test]
fn gui_export_job_writes_redacted_v3_bundle_and_never_contains_raw_paths() {
    let (mut backend, profiles) = sensitive_fixture();
    let path = temp_path("redacted");
    let outcome = run_diagnostic_export_job(
        &mut backend,
        &profiles,
        &DiagnosticsV3Inputs::default(),
        &path,
        ExistingFilePolicy::Refuse,
    )
    .expect("redacted export succeeds");
    assert_eq!(outcome.path, path);
    assert!(outcome.redactions_applied >= 3);
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("\"schema_version\":3"));
    assert!(saved.contains("\"redactions_applied\":"));
    assert!(saved.contains("<user>"));
    assert!(saved.contains("<host>"));
    assert!(!saved.contains("alice"));
    assert!(!saved.contains("FILESERVER"));
    assert!(!saved.contains("\"klog_excerpt\""));
    let _ = std::fs::remove_file(path);
}

#[test]
fn gui_export_job_refuses_collision_and_replaces_only_when_confirmed() {
    let (mut backend, profiles) = sensitive_fixture();
    let path = temp_path("collision");
    std::fs::write(&path, "existing data").unwrap();
    let error = run_diagnostic_export_job(
        &mut backend,
        &profiles,
        &DiagnosticsV3Inputs::default(),
        &path,
        ExistingFilePolicy::Refuse,
    )
    .unwrap_err();
    assert!(error.contains("refusing to overwrite existing file"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "existing data");

    let outcome = run_diagnostic_export_job(
        &mut backend,
        &profiles,
        &DiagnosticsV3Inputs::default(),
        &path,
        ExistingFilePolicy::ReplaceConfirmed,
    )
    .unwrap();
    assert!(outcome.redactions_applied >= 3);
    let saved = std::fs::read_to_string(&path).unwrap();
    assert!(saved.contains("\"schema_version\":3"));
    assert!(!saved.contains("alice"));
    let _ = std::fs::remove_file(path);
}

#[test]
fn gui_export_has_no_fixed_cwd_path_or_raw_klog_append() {
    let actions = include_str!("actions.rs");
    let jobs = include_str!("win32/jobs.rs");
    assert!(!actions.contains("nvdriver-cpl-diagnostics.json"));
    assert!(!jobs.contains("nvdriver-cpl-diagnostics.json"));
    assert!(!jobs.contains("klog_excerpt"));
    assert!(!jobs.contains("crate::diagnostics::collect"));
    assert!(jobs.contains("choose_diagnostic_export_path"));
    assert!(jobs.contains("run_diagnostic_export_job"));
    let profile = include_str!("actions/profile.rs");
    let display = include_str!("actions/display.rs");
    let files = include_str!("actions/files.rs");
    let render = include_str!("actions/render.rs");
    assert!(!profile.contains("nvdriver-cpl-diagnostics.json"));
    assert!(!display.contains("nvdriver-cpl-diagnostics.json"));
    assert!(!files.contains("nvdriver-cpl-diagnostics.json"));
    assert!(!render.contains("nvdriver-cpl-diagnostics.json"));
}
