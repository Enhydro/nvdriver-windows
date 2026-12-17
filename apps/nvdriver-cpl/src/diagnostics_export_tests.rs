use super::*;
use crate::backend::MockBackend;
use std::path::PathBuf;

fn temp_path(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!(
        "nvdriver-cpl-export-{name}-{}.json",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&path);
    path
}

#[test]
fn write_redacted_bundle_refuses_existing_file_by_default() {
    let mut backend = MockBackend::default();
    let profiles = ProfileSet::default();
    let inputs = DiagnosticsV3Inputs::default();
    let path = temp_path("refuse");
    std::fs::write(&path, "keep-me").unwrap();
    let error = write_redacted_bundle(
        &path,
        &mut backend,
        &profiles,
        &inputs,
        ExistingFilePolicy::Refuse,
    )
    .unwrap_err();
    assert!(error.contains("refusing to overwrite existing file"));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "keep-me");
    let _ = std::fs::remove_file(path);
}

#[test]
fn write_redacted_bundle_replaces_only_when_confirmed() {
    let mut backend = MockBackend::default();
    let profiles = ProfileSet::default();
    let inputs = DiagnosticsV3Inputs::default();
    let path = temp_path("replace");
    std::fs::write(&path, "old").unwrap();
    let (bundle, outcome) = write_redacted_bundle(
        &path,
        &mut backend,
        &profiles,
        &inputs,
        ExistingFilePolicy::ReplaceConfirmed,
    )
    .unwrap();
    assert_eq!(outcome.path, path);
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        bundle.json,
        "saved text must equal the redacted CLI output"
    );
    let _ = std::fs::remove_file(path);
}

#[test]
fn empty_path_is_rejected_without_writing() {
    let mut backend = MockBackend::default();
    let profiles = ProfileSet::default();
    let inputs = DiagnosticsV3Inputs::default();
    let error = write_redacted_bundle(
        Path::new(""),
        &mut backend,
        &profiles,
        &inputs,
        ExistingFilePolicy::Refuse,
    )
    .unwrap_err();
    assert_eq!(error, "diagnostic export path is empty");
}
