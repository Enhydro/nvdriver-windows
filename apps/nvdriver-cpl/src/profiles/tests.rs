use super::*;
use crate::backend::{GpuControlBackend, MockBackend, TuningLimits, TuningRequest};

#[test]
fn profile_round_trip_escapes_and_orders_settings() {
    let mut profiles = ProfileSet::default();
    profiles
        .set_global("vsync", "application=preferred\nmode")
        .unwrap();
    profiles
        .set_application("Game.exe", "power", "prefer maximum performance")
        .unwrap();
    let serialized = profiles.serialize();
    assert_eq!(ProfileSet::parse(&serialized).unwrap(), profiles);
}

#[test]
fn profile_parser_rejects_duplicate_keys_and_unknown_escape() {
    assert!(ProfileSet::parse("NVDRIVER-CPL\t1\n[global]\na=1\na=2\n").is_err());
    assert!(ProfileSet::parse("NVDRIVER-CPL\t1\n[global]\na=\\q\n").is_err());
}

#[test]
fn parser_rejects_incomplete_section_and_setting_lines() {
    // [V] A lone "[" is not a section header and a setting needs its value side.
    assert!(ProfileSet::parse("NVDRIVER-CPL\t1\n[global\n").is_err());
    assert!(ProfileSet::parse("NVDRIVER-CPL\t1\n[]\n").is_err());
    assert!(ProfileSet::parse("NVDRIVER-CPL\t1\n[global]\nkeywithoutvalue\n").is_err());
    assert!(ProfileSet::parse("NVDRIVER-CPL\t1\n[global]\n=value\n").is_err());
}

#[test]
fn tuning_guard_restores_on_drop_and_can_commit() {
    let mut backend = MockBackend::default();
    let original = backend.tuning_state(0x0600).unwrap();
    {
        let _guard = TuningRollback::apply(
            &mut backend,
            0x0600,
            TuningRequest {
                fan_pct: Some(42),
                ..TuningRequest::default()
            },
        )
        .unwrap();
    }
    assert_eq!(backend.tuning_state(0x0600).unwrap(), original);
    TuningRollback::apply(
        &mut backend,
        0x0600,
        TuningRequest {
            fan_pct: Some(42),
            ..TuningRequest::default()
        },
    )
    .unwrap()
    .commit();
    assert_eq!(backend.tuning_state(0x0600).unwrap().fan_pct, 42);
}

#[test]
fn invalid_tuning_request_is_rejected() {
    let limits = TuningLimits {
        min_power_mw: 100,
        max_power_mw: 200,
        max_fan_pct: 100,
        max_sm_clock_mhz: 1000,
        max_mem_clock_mhz: 1000,
    };
    assert!(validate_tuning(
        TuningRequest {
            power_limit_mw: Some(99),
            ..TuningRequest::default()
        },
        limits
    )
    .is_err());
}

#[test]
fn known_settings_use_typed_validation_and_custom_keys_remain_supported() {
    let mut profile = ProfileSet::default();
    profile.set_global("low_latency_mode", "ultra").unwrap();
    profile.set_global("max_frame_rate", "240").unwrap();
    profile.set_global("custom_vendor_note", "kept").unwrap();
    assert!(profile.set_global("low_latency_mode", "sometimes").is_err());
    assert!(profile.set_global("vr_pre_rendered_frames", "0").is_err());
    assert_eq!(ProfileSet::parse(&profile.serialize()).unwrap(), profile);
}

#[test]
fn named_presets_apply_only_validated_local_settings() {
    let mut profile = ProfileSet::default();
    apply_preset(&mut profile, "low_latency").unwrap();
    assert_eq!(
        profile.global.get("low_latency_mode").map(String::as_str),
        Some("ultra")
    );
    assert!(apply_preset(&mut profile, "turbo").is_err());
}

#[test]
fn gui_profile_defaults_validate_against_the_documented_schema() {
    for (key, value) in SETTING_DEFAULTS {
        assert!(
            validate_setting(key, value).is_ok(),
            "invalid default for {key}"
        );
    }
    assert_eq!(SETTING_DEFAULTS.len(), SETTING_SCHEMA.len());
}

#[test]
fn application_key_normalization_and_effective_origin_resolution_are_stable() {
    let mut profile = ProfileSet::default();
    profile.set_global("low_latency_mode", "off").unwrap();
    profile.set_global("vertical_sync", "on").unwrap();
    profile
        .set_application(r"C:\Games\Example.EXE", "low_latency_mode", "ultra")
        .unwrap();
    profile
        .set_application("D:/Apps/Other.exe", "max_frame_rate", "120")
        .unwrap();
    assert_eq!(
        normalize_application_key(r"c:\games\EXAMPLE.exe").unwrap(),
        "example.exe"
    );
    let (app, settings) = profile
        .resolve_effective("C:/Different/EXAMPLE.EXE")
        .unwrap();
    assert_eq!(app, "example.exe");
    assert_eq!(settings["low_latency_mode"].value, "ultra");
    assert_eq!(
        settings["low_latency_mode"].origin,
        SettingOrigin::Application
    );
    assert_eq!(settings["vertical_sync"].value, "on");
    assert_eq!(settings["vertical_sync"].origin, SettingOrigin::Global);
    let (_, other) = profile.resolve_effective("other.exe").unwrap();
    assert_eq!(other["max_frame_rate"].origin, SettingOrigin::Application);
    assert_eq!(
        profile.application_names(),
        vec!["example.exe", "other.exe"]
    );
    let parsed = ProfileSet::parse(&profile.serialize()).unwrap();
    assert_eq!(parsed, profile);
    assert!(profile.resolve_effective("not-an-executable.txt").is_err());
}
