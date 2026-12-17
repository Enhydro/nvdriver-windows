use super::*;
use crate::backend::{GpuControlBackend, MockBackend};

fn assert_no_forbidden_claims(text: &str) {
    let lower = text.to_ascii_lowercase();
    assert!(!lower.contains("certified"), "forbidden claim in {text:?}");
    assert!(
        !lower.contains("whql passed"),
        "forbidden claim in {text:?}"
    );
    assert!(!lower.contains("whql pass "), "forbidden claim in {text:?}");
}

#[test]
fn empty_inputs_render_all_twelve_categories_not_run_or_unknown() {
    let inputs = PreflightInputs::default();
    let rows = preflight_rows(&inputs);
    assert_eq!(rows.len(), 12);
    for (index, row) in rows.iter().enumerate() {
        assert_eq!(row.category, CATEGORIES[index]);
        assert!(
            matches!(row.state, PreflightState::NotRun | PreflightState::Unknown),
            "row {} state {:?}",
            row.category,
            row.state
        );
        assert!(!row.evidence_label.is_empty());
        assert_no_forbidden_claims(&row.evidence_label);
    }
    assert_eq!(rows[0].state, PreflightState::NotRun);
    assert_eq!(rows[11].state, PreflightState::NotRun);
    let summary = readiness_summary(&rows);
    assert!(summary.contains("0 evidence-present"));
    assert!(summary.contains("12 not run"));
    assert_no_forbidden_claims(&summary);
    assert_eq!(playlist_label(None), "UNKNOWN (read from HLK Studio)");
    assert_eq!(playlist_label(Some("   ")), "UNKNOWN (read from HLK Studio)");
    assert_eq!(playlist_label(Some("Graphics.Device")), "Graphics.Device");
}

#[test]
fn imported_hygiene_fixtures_yield_at_most_evidence_present() {
    let inputs = PreflightInputs {
        inf_hygiene: Some("INF hygiene: 0 errors, 0 warnings".to_owned()),
        pe_gate: Some("PE gate: pass checks (local import)".to_owned()),
        driver_ver_stamped: Some(true),
        catalog_present: Some(true),
        signature_status: Some("valid (imported fixture)".to_owned()),
        playlist: Some("Graphics.Adapter".to_owned()),
    };
    let rows = preflight_rows(&inputs);
    assert_eq!(rows[0].state, PreflightState::EvidencePresent);
    assert!(rows[0].evidence_label.contains("stamped"));
    for row in &rows[1..11] {
        assert_eq!(row.state, PreflightState::NotRun);
    }
    assert_eq!(rows[11].state, PreflightState::EvidencePresent);
    assert!(rows[11].evidence_label.contains("INF hygiene"));
    assert!(rows[11].evidence_label.contains("PE gate"));
    assert!(rows[11].evidence_label.contains("signature status"));
    assert!(rows[11].evidence_label.contains("catalog present"));
    let summary = readiness_summary(&rows);
    assert!(summary.contains("2 evidence-present"));
    assert!(summary.contains("10 not run"));
    assert_no_forbidden_claims(&summary);
    let text = render_text(&rows, &playlist_label(inputs.playlist.as_deref()));
    assert!(text.contains("Playlist: Graphics.Adapter"));
    assert_no_forbidden_claims(&text);
    assert!(text.contains("C1 Version gate"));
    assert!(text.contains("C12 Submission hygiene"));
}

#[test]
fn failed_imports_mark_failed_and_empty_or_unknown_text_marks_unknown() {
    let failed = PreflightInputs {
        inf_hygiene: Some("INF hygiene: FAILED (missing CatalogFile)".to_owned()),
        pe_gate: Some("PE gate: untrusted section flags".to_owned()),
        driver_ver_stamped: Some(false),
        catalog_present: Some(false),
        signature_status: Some("revoked certificate".to_owned()),
        playlist: None,
    };
    let rows = preflight_rows(&failed);
    assert_eq!(rows[0].state, PreflightState::Failed);
    assert_eq!(rows[11].state, PreflightState::Failed);
    let unknown = PreflightInputs {
        inf_hygiene: Some("   ".to_owned()),
        pe_gate: Some("PE gate: unknown".to_owned()),
        driver_ver_stamped: None,
        catalog_present: None,
        signature_status: None,
        playlist: None,
    };
    let rows = preflight_rows(&unknown);
    assert_eq!(rows[11].state, PreflightState::Unknown);
    assert!(readiness_summary(&rows).contains("1 unknown"));
}

#[test]
fn readiness_summary_never_emits_forbidden_claims_for_any_input_combination() {
    let texts = [None, Some(""), Some("ok"), Some("unknown"), Some("failed")];
    let bools = [None, Some(true), Some(false)];
    let playlists = [None, Some("Playlist")];
    for inf in texts {
        for pe in texts {
            for stamped in bools {
                for catalog in bools {
                    for signature in texts {
                        for playlist in playlists {
                            let inputs = PreflightInputs {
                                inf_hygiene: inf.map(str::to_owned),
                                pe_gate: pe.map(str::to_owned),
                                driver_ver_stamped: stamped,
                                catalog_present: catalog,
                                signature_status: signature.map(str::to_owned),
                                playlist: playlist.map(str::to_owned),
                            };
                            let rows = preflight_rows(&inputs);
                            let summary = readiness_summary(&rows);
                            assert_no_forbidden_claims(&summary);
                            let text = render_text(
                                &rows,
                                &playlist_label(inputs.playlist.as_deref()),
                            );
                            assert_no_forbidden_claims(&text);
                            assert!(rows
                                .iter()
                                .all(|row| row.state != PreflightState::EvidencePresent
                                    || !row.evidence_label.contains("PASS")));
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn hlkx_import_refuses_unknown_format_instead_of_guessing_schema() {
    for bytes in [b"".as_slice(), b"PK\x03\x04fake".as_slice(), b"not a package"] {
        let error = import_hlkx(bytes).unwrap_err();
        assert!(error.contains("UNVERIFIED"));
        assert!(error.contains("refusing unknown format"));
    }
}

#[test]
fn signature_source_defaults_unavailable_and_mock_is_labeled_fixture() {
    struct Unavailable;
    impl SignatureSource for Unavailable {}
    let mut unavailable = Unavailable;
    assert!(unavailable
        .signature_status("C:\\Windows\\System32\\drivers\\nvdriver_wddm.sys")
        .unwrap_err()
        .0
        .contains("signature verification unavailable"));

    let mut backend = MockBackend::default();
    let mock_status = backend.signature_status("x.sys").unwrap();
    assert!(mock_status.contains("mock fixture"));
    assert!(mock_status.contains("WinVerifyTrust was not called"));
    let dynamic: &mut dyn GpuControlBackend = &mut backend;
    assert!(dynamic
        .signature_status("x.sys")
        .unwrap()
        .contains("WinVerifyTrust was not called"));
}

#[test]
fn default_render_text_matches_golden_fixture() {
    let rows = preflight_rows(&PreflightInputs::default());
    let text = render_text(&rows, &playlist_label(None));
    assert_eq!(
        text,
        include_str!("../tests/fixtures/hlk_preflight_default_golden.txt")
    );
}
