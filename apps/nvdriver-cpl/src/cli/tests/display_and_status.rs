#[test]
fn display_check_is_read_only_and_json_is_typed() {
    let mut backend = MockBackend::default();
    let plan = run(
        &[
            "display".to_owned(),
            "check".to_owned(),
            "3840x2160@120".to_owned(),
            "hdr10".to_owned(),
            "vrr=on".to_owned(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(plan.contains("Mode plan valid"));
    let json = run(
        &[
            "display".to_owned(),
            "check".to_owned(),
            "3840x2160@120".to_owned(),
            "hdr10".to_owned(),
            "vrr=on".to_owned(),
            "--json".to_owned(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(json.contains("\"mode_plan\":{\"width\":3840,\"height\":2160,\"refresh_hz\":120"));
    assert!(json.contains("\"writes_enabled\":false"));
    assert!(run(
        &[
            "display".to_owned(),
            "check".to_owned(),
            "100x100@0".to_owned()
        ],
        &mut backend
    )
    .is_err());
}

#[test]
fn mpo_audio_and_power_lifecycle_cli_outputs_are_typed_and_labeled() {
    let mut backend = MockBackend::default();
    let checked = run(
        &[
            "display".into(),
            "check".into(),
            "1920x1080@60".into(),
            "--hdr".into(),
            "--vrr".into(),
            "--mpo-planes".into(),
            "3".into(),
            "--json".into(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(checked.contains("\"action\":\"check\""));
    assert!(checked.contains("\"requested_planes\":3"));
    assert!(checked.contains("\"capability_source\":\"offline_model_profile\""));
    assert!(checked.contains("\"writes_enabled\":false"));

    let audio = run(
        &["display".into(), "audio".into(), "--json".into()],
        &mut backend,
    )
    .unwrap();
    assert!(audio.contains("\"source\":\"mock_fixture\""));
    assert!(audio.contains("\"avi_infoframe\":["));
    assert!(audio.contains("\"audio_infoframe\":["));
    assert!(audio.contains("\"eld\":{"));

    let status = run(&["status".into(), "--json".into()], &mut backend).unwrap();
    assert!(status.contains("\"command\":\"gpu_status\""));
    assert!(status.contains("\"source\":\"offline_lifecycle_model\""));
    assert!(status.contains("\"live_kmd_state\":null"));
    assert!(status.contains("\"source\":\"synthetic_offline_model\""));
    assert!(status.contains("\"per_sku_verified\":false"));
}

#[test]
fn each_read_only_command_has_typed_json_domain_fields() {
    let mut backend = MockBackend::default();
    let call = |args: &[&str], backend: &mut MockBackend| {
        run(
            &args
                .iter()
                .map(|value| (*value).to_owned())
                .collect::<Vec<_>>(),
            backend,
        )
        .unwrap()
    };
    assert!(call(&["telemetry", "--json"], &mut backend).contains("\"telemetry\":{\"temp_c\":42"));
    assert!(call(&["display", "--json"], &mut backend).contains("\"topology\":{\"sources\":["));
    assert!(call(&["profiles", "schema", "--json"], &mut backend)
        .contains("\"schema\":[{\"key\":\"power_management_mode\""));
    let unlocks = call(&["unlocks", "--json"], &mut backend);
    assert!(unlocks.contains("\"controls\":["));
    assert!(unlocks.contains("\"nvml_power_state\":1"));
    assert!(unlocks.contains("\"feature_mask\":15"));
    assert!(unlocks.contains("\"p2p_caps_mask\":51"));
    let tuning = call(&["tuning", "--json"], &mut backend);
    assert!(tuning.contains("\"writes_enabled\":false"));
    assert!(tuning.contains("\"state\":{\"power_limit_mw\":220000"));
}

#[test]
fn scanout_status_keeps_paths_from_other_adapters_when_nvadmin_fails() {
    let mut backend = MockBackend::default();
    backend.fail_enumeration = true;
    let output = run(
        &["display".into(), "scanout-status".into(), "--json".into()],
        &mut backend,
    )
    .unwrap();
    assert!(output.contains("\"adapters\":[]"));
    assert!(output.contains("\"adapter_luid\":\"0x0000000000000001\",\"active_path_count\":1"));
    assert!(output.contains("\"adapter_luid\":\"0x0000000000000002\",\"active_path_count\":0"));
    assert!(output.contains("\"active\":false,\"target_available\":false"));
    assert!(output.contains("NvAdmin unavailable (test)"));
    let bundle = run(&["diag".into(), "--json".into()], &mut backend).unwrap();
    assert!(bundle.contains("\"telemetry\":[]"));
    assert!(bundle.contains("\"ccd_adapters\":["));
    assert!(bundle.contains("NvAdmin unavailable (test)"));
}

#[test]
fn status_and_adapter_arguments_are_checked() {
    let mut backend = MockBackend::default();
    let status = run(
        &[
            "diag".into(),
            "status".into(),
            "ntstatus".into(),
            "0XC000000D".into(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(status.contains("STATUS_INVALID_PARAMETER"));
    let status = run(
        &[
            "diag".into(),
            "status".into(),
            "nv_status".into(),
            "123456".into(),
            "--json".into(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(status.contains("\"name\":null,\"verified\":false"));
    let error = run(&["telemetry".into(), "0xffff".into()], &mut backend).unwrap_err();
    assert_eq!(error, "unknown adapter id 0xffff");
}
