//! Sibling tests for `diagnostics_v3` (host-only).

use super::bundle::*;
use super::inputs::*;
use super::redaction::*;
use crate::backend::MockBackend;
use crate::driver_health::{HealthInputs, Source};
use crate::profiles::ProfileSet;

#[test]
fn redacts_windows_user_profile_paths() {
    let (redacted, count) = redact_text(r"C:\Users\alice\AppData\Local\Temp\nvdriver.log");
    assert_eq!(redacted, r"C:\Users\<user>\AppData\Local\Temp\nvdriver.log");
    assert_eq!(count, 1);

    let (slash, count) = redact_text("C:/Users/Alice/Documents/report.txt");
    assert_eq!(slash, "C:/Users/<user>/Documents/report.txt");
    assert_eq!(count, 1);

    let (old, count) = redact_text(r"C:\Documents and Settings\bob\Local Settings\Temp\x.log");
    assert_eq!(
        old,
        r"C:\Documents and Settings\<user>\Local Settings\Temp\x.log"
    );
    assert_eq!(count, 1);

    let (device_path, count) = redact_text(r"\\?\C:\Users\alice\pkg\nvdriver_wddm.inf");
    assert_eq!(device_path, r"\\?\C:\Users\<user>\pkg\nvdriver_wddm.inf");
    assert_eq!(count, 1);
}

#[test]
fn redacts_unix_and_macos_home_paths() {
    let (linux, count) = redact_text("/home/alice/Projects/nvdriver/out.log");
    assert_eq!(linux, "/home/<user>/Projects/nvdriver/out.log");
    assert_eq!(count, 1);

    let (macos, count) = redact_text("/Users/bob/Library/Logs/nvdriver.log");
    assert_eq!(macos, "/Users/<user>/Library/Logs/nvdriver.log");
    assert_eq!(count, 1);
}

#[test]
fn redacts_unc_host_and_nested_user_profile() {
    let (redacted, count) =
        redact_text(r"\\FILESERVER\share\Users\alice\packages\nvdriver_wddm.inf");
    assert_eq!(
        redacted,
        r"\\<host>\share\Users\<user>\packages\nvdriver_wddm.inf"
    );
    assert_eq!(count, 2);

    let (forward, count) = redact_text("//FILESERVER/share/Users/alice/pkg");
    assert_eq!(forward, "//<host>/share/Users/<user>/pkg");
    assert_eq!(count, 2);

    // Device namespace prefixes are not hostnames.
    let (device, count) = redact_text(r"\\?\C:\Temp\file.txt");
    assert_eq!(device, r"\\?\C:\Temp\file.txt");
    assert_eq!(count, 0);

    // URLs are not UNC paths.
    let (url, count) = redact_text("https://example.com/home/alice");
    assert_eq!(url, "https://example.com/home/<user>");
    assert_eq!(count, 1);
}

#[test]
fn redaction_is_idempotent_and_does_not_mutate_original() {
    let original =
        String::from(r"C:\Users\alice\AppData\Local\Temp\a.log and \\FILESERVER\share\b.txt");
    let before = original.clone();
    let (once, count) = redact_text(&original);
    assert_eq!(original, before);
    assert_eq!(count, 2);
    let (twice, second_count) = redact_text(&once);
    assert_eq!(once, twice);
    assert_eq!(second_count, 0);
    assert!(once.contains(r"C:\Users\<user>"));
    assert!(once.contains(r"\\<host>\share"));
}

#[test]
fn redacts_explicit_user_and_host_path_segments_case_insensitively() {
    let redactor =
        Redactor::with_names(vec!["alice".to_owned()], vec!["workstation-01".to_owned()]);
    let original = r"D:\Profiles\Alice\Downloads\dump.bin; \\Workstation-01\c$\temp";
    let (redacted, count) = redactor.redact(original);
    assert_eq!(
        redacted,
        r"D:\Profiles\<user>\Downloads\dump.bin; \\<host>\c$\temp"
    );
    assert_eq!(count, 2);
    let (_, again) = redactor.redact(&redacted);
    assert_eq!(again, 0);
    assert_eq!(
        redactor.redact(original).0,
        redacted,
        "redaction must be deterministic"
    );
}

#[test]
fn already_redacted_tokens_and_degenerate_paths_are_stable() {
    for (input, expected, expected_count) in [
        ("", "", 0),
        (r"C:\Users\<user>\file", r"C:\Users\<user>\file", 0),
        (r"C:\Users\", r"C:\Users\", 0),
        (
            r"\\<host>\share\Users\<user>",
            r"\\<host>\share\Users\<user>",
            0,
        ),
        ("/home/<user>", "/home/<user>", 0),
        ("/home/", "/home/", 0),
        ("//", "//", 0),
        (r"\\", r"\\", 0),
        (r"\\?\C:\Temp", r"\\?\C:\Temp", 0),
        ("C:\\Users\\a\\", r"C:\Users\<user>\", 1),
        ("C:\\Users\\公共\\file", r"C:\Users\<user>\file", 1),
        (r"C:\UsersGuide\alice", r"C:\UsersGuide\alice", 0),
    ] {
        let (redacted, count) = redact_text(input);
        assert_eq!(redacted, expected, "input {input:?}");
        assert_eq!(count, expected_count, "input {input:?}");
    }
}

#[test]
fn redaction_handles_adversarial_and_non_path_text() {
    let inputs = [
        "no paths here",
        r"C:\Users\",
        r"\\server",
        r"\\server\",
        r"\\server\share",
        "////server////share",
        "C:/Users/a/b",
        "C:\\Users\\a\\\\b",
        "x\\Users\\a",
        "/home/",
        "/home//alice",
        r"C:\Users\a;C:\Users\b",
        "C:\\Users\\a\"C:\\Users\\b",
        "😀/home/😀/file",
    ];
    for input in inputs {
        let (once, _) = redact_text(input);
        let (twice, second) = redact_text(&once);
        assert_eq!(once, twice, "input {input:?}");
        assert_eq!(second, 0, "input {input:?} produced {once:?}");
    }
    assert_eq!(
        redact_text(r"C:\Users\a;C:\Users\b").0,
        r"C:\Users\<user>;C:\Users\<user>"
    );
    assert_eq!(
        redact_text("C:\\Users\\a\\\"C:\\Users\\b").0,
        "C:\\Users\\<user>\\\"C:\\Users\\<user>"
    );
}

#[test]
fn diagnostics_v3_mock_bundle_is_schema_v3_with_manifest_and_null_optional_sections() {
    let mut backend = MockBackend::default();
    let mut profiles = ProfileSet::default();
    profiles
        .set_global("low_latency_mode", "on")
        .expect("valid global setting");
    profiles
        .set_application("GAME.EXE", "low_latency_mode", "ultra")
        .expect("valid application setting");
    let inputs = DiagnosticsV3Inputs::default();
    let bundle = DiagnosticsV3::collect(&mut backend, &profiles, &inputs);
    let (json, count) = bundle.render_redacted_with_count(&Redactor::default());
    assert_eq!(count, 0);
    assert!(json.contains("\"command\":\"diag\""));
    assert!(json.contains("\"schema_version\":3"));
    assert!(json.contains(&format!("\"cp_version\":\"{}\"", env!("CARGO_PKG_VERSION"))));
    assert!(json.contains("\"backend_kind\":\"mock\""));
    assert!(json.contains("\"adapters\":["));
    assert!(
        json.contains("\"cuda_uva_range\":{\"va_start\":1099511627776,\"va_end\":123145302310912}")
    );
    assert!(json.contains("\"telemetry\":["));
    assert!(json.contains("\"display_topology\":{"));
    assert!(json.contains("\"ccd_adapters\":["));
    assert!(json.contains("\"unlocks\":[{\"adapter_id\":1536,"));
    assert!(json.contains("\"profiles\":{\"global\":"));
    assert!(json.contains("\"effective_profiles\":[{\"application\":\"game.exe\",\"settings\":{"));
    assert!(json.contains(
        "\"low_latency_mode\":{\"value\":\"ultra\",\"origin\":\"application_override\"}"
    ));
    assert!(json.contains("\"os_build\":null"));
    assert!(json.contains("\"driver_health\":null"));
    assert!(json.contains("\"driver_store\":null"));
    assert!(json.contains("\"staged_package\":null"));
    assert!(json.contains("\"vm_evidence\":null"));
    assert!(!json.contains("\"root\""));
    assert!(json.contains("\"manifest\":{"));
    assert!(json.contains("\"adapters\":\"mock\""));
    assert!(json.contains("\"driver_health\":\"unavailable\""));
    assert!(json.contains("\"profiles\":\"local_profile_file\""));
    assert!(json.contains("\"redactions_applied\":0"));
}

#[test]
fn diagnostics_v3_redacts_optional_sections_and_preserves_originals() {
    let mut backend = MockBackend::default();
    let profiles = ProfileSet::default();
    let mut health_inputs = HealthInputs::basic_display_mock();
    health_inputs.provider = Some(r"C:\Users\alice\drivers\provider".to_owned());
    health_inputs.device_instance_id = Some(r"\\FILESERVER\share\Users\alice\devnode".to_owned());
    let inputs = DiagnosticsV3Inputs {
        cp_version: "0.1.0".to_owned(),
        os_build: Some(OsBuildInfo {
            source: Source::Mock,
            version: "10.0".to_owned(),
            build: r"\\FILESERVER\share\builds".to_owned(),
        }),
        driver_health: Some(health_inputs.assess()),
        driver_store: Some(DriverStoreInventorySummary {
            source: Source::Mock,
            packages: vec![DriverPackageSummary {
                published_name: "nvdriver_wddm.inf".to_owned(),
                provider: Some(r"C:\Users\alice\provider".to_owned()),
                version: Some("0.1.0".to_owned()),
                date: Some("2026-01-01".to_owned()),
                loaded: Some(true),
            }],
        }),
        staged_package: Some(StagedPackageSummary {
            source: Source::Mock,
            package_path: Some(r"C:\Users\alice\staged".to_owned()),
            inf_name: Some(r"\\FILESERVER\share\Users\alice\nvdriver_wddm.inf".to_owned()),
            files: vec![StagedPackageFile {
                name: "nvdriver_wddm.sys".to_owned(),
                size_bytes: 1234,
                digest: None,
                digest_algorithm: None,
            }],
        }),
        vm_evidence: Some(VmEvidenceSummary {
            source: Source::Mock,
            total_records: 2,
            parsed_records: 2,
            malformed_records: 0,
            ring_saturated: false,
            wraparound_suspected: false,
            gate_reached: Some(2),
            start_device_seen: true,
            overall_verdict: "WARN".to_owned(),
            tag_count: 3,
            bounded: true,
        }),
    };
    let original_inputs = inputs.clone();
    let bundle = DiagnosticsV3::collect(&mut backend, &profiles, &inputs);
    let (json, count) = bundle.render_redacted_with_count(&Redactor::default());
    assert_eq!(inputs, original_inputs, "inputs must not be mutated");
    assert!(count >= 8, "expected redactions, got {count}");
    assert!(!json.contains("alice"));
    assert!(!json.contains("FILESERVER"));
    assert!(json.contains("<user>"));
    assert!(json.contains("<host>"));
    assert!(json.contains("\"redactions_applied\":"));
    assert!(json.contains(&format!("\"redactions_applied\":{count}")));
    assert!(json.contains("\"driver_health\":{"));
    assert!(json.contains("\"driver_store\":{\"source\":\"mock\""));
    assert!(json.contains("\"staged_package\":{\"source\":\"mock\""));
    assert!(json.contains("\"vm_evidence\":{\"source\":\"mock\""));
    assert!(json.contains("\"manifest\":{"));
    assert!(json.contains("\"driver_health\":\"mock\""));
    let (rendered_again, count_again) = bundle.render_redacted_with_count(&Redactor::default());
    assert_eq!(json, rendered_again);
    assert_eq!(count, count_again);
}

#[test]
fn diagnostics_v3_escapes_adversarial_strings_and_optional_missing_values() {
    let mut backend = MockBackend::default();
    let profiles = ProfileSet::default();
    let inputs = DiagnosticsV3Inputs {
        driver_store: Some(DriverStoreInventorySummary {
            source: Source::Mock,
            packages: vec![DriverPackageSummary {
                published_name: "bad\"name\\\n".to_owned(),
                provider: None,
                version: None,
                date: None,
                loaded: None,
            }],
        }),
        ..DiagnosticsV3Inputs::default()
    };
    let bundle = DiagnosticsV3::collect(&mut backend, &profiles, &inputs);
    let json = bundle.render_redacted(&Redactor::default());
    assert!(json.contains("\"published_name\":\"bad\\\"name\\\\\\n\""));
    assert!(json.contains("\"provider\":null"));
    assert!(json.contains("\"loaded\":null"));
    assert!(json.contains("\"os_build\":null"));
    assert!(json.contains("\"redactions_applied\":0"));
}

#[test]
fn vm_evidence_summary_from_report_is_bounded_counts_only() {
    let report = nv_win_core::gpu::vm_evidence::decode(
        b"ProbeOK a=0x1 b=0x2 c=0x3 d=0x4\nEvoRoot a=0x0 b=0x0 c=0x0 d=0x0\n",
    );
    let summary = VmEvidenceSummary::from_report(&report, Source::Mock);
    assert_eq!(summary.parsed_records, report.parsed_records);
    assert_eq!(summary.malformed_records, report.malformed_records);
    assert_eq!(summary.start_device_seen, report.start_device_seen);
    assert_eq!(summary.tag_count, report.tag_len);
    assert!(summary.bounded);
    assert!(matches!(
        summary.overall_verdict.as_str(),
        "PASS" | "WARN" | "FAIL"
    ));
}

#[test]
fn manifest_reports_unavailable_for_absent_optional_sections_and_backend_source() {
    let mut backend = MockBackend::default();
    let profiles = ProfileSet::default();
    let inputs = DiagnosticsV3Inputs::default();
    let bundle = DiagnosticsV3::collect(&mut backend, &profiles, &inputs);
    let json = bundle.render_redacted(&Redactor::default());
    assert!(json.contains("\"ccd_adapters\":["));
    assert!(json.contains("\"os_build\":\"unavailable\""));
    assert!(json.contains("\"driver_health\":\"unavailable\""));
    assert!(json.contains("\"driver_store\":\"unavailable\""));
    assert!(json.contains("\"staged_package\":\"unavailable\""));
    assert!(json.contains("\"vm_evidence\":\"unavailable\""));
}
