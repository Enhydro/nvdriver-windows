#[test]
fn flag_without_value_fails_closed() {
    let mut backend = MockBackend::default();
    assert_eq!(
        run(&["--profile-file".to_owned()], &mut backend),
        Err("--profile-file requires a path".to_owned())
    );
    assert_eq!(
        run(&["--out".to_owned()], &mut backend),
        Err("--out requires a path".to_owned())
    );
    assert!(run(&["info".to_owned(), "--json".to_owned()], &mut backend).is_ok());
}

#[test]
fn tuning_check_validates_without_write() {
    let mut backend = MockBackend::default();
    let before = backend.tuning_state(0x0600).unwrap();
    let result = run(
        &[
            "tuning".to_owned(),
            "check".to_owned(),
            "fan_pct=42".to_owned(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(result.contains("No setting was applied"));
    assert_eq!(backend.tuning_state(0x0600).unwrap(), before);
}

#[test]
fn profile_file_flag_selects_local_persistence_path() {
    let mut backend = MockBackend::default();
    let path = std::env::temp_dir().join(format!("nvdriver-cpl-test-{}.ini", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let path_arg = path.to_string_lossy().into_owned();
    let result = run(
        &[
            "profiles".to_owned(),
            "set".to_owned(),
            "global".to_owned(),
            "low_latency".to_owned(),
            "on".to_owned(),
            "--profile-file".to_owned(),
            path_arg.clone(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(result.contains(&path_arg));
    let contents = std::fs::read_to_string(&path).unwrap();
    assert!(contents.contains("low_latency=on"));
    let _ = std::fs::remove_file(path);
}

#[test]
fn json_flag_is_accepted_before_or_after_command() {
    let mut backend = MockBackend::default();
    for args in [vec!["--json", "info"], vec!["info", "--json"]] {
        let result = run(
            &args.into_iter().map(str::to_owned).collect::<Vec<_>>(),
            &mut backend,
        )
        .unwrap();
        assert!(result.starts_with("{\"command\":\"info\",\"ok\":true,\"adapters\":["));
        assert!(result.contains("\"name\":\"NVIDIA GeForce RTX 3070 (mock)\""));
        assert!(result.contains("\"vram_total_mb\":8192"));
        assert!(result.contains("\"feature_mask\":15"));
        assert!(result.contains("\"wddm_caps_mask\":1"));
        assert!(result.contains("\"cuda_api_version\":12080"));
        assert!(result.contains("\"p2p_caps_mask\":51"));
        assert!(result.contains(
            "\"cuda_uva_range\":{\"va_start\":1099511627776,\"va_end\":123145302310912}"
        ));
    }
}

#[test]
fn profile_reset_export_import_and_diff_work() {
    let mut backend = MockBackend::default();
    let dir = std::env::temp_dir().join(format!("nvdriver-cpl-ops-{}", std::process::id()));
    let active = dir.with_extension("ini");
    let exported = dir.with_extension("export.ini");
    let _ = std::fs::remove_file(&active);
    let _ = std::fs::remove_file(&exported);
    let base = vec![
        "profiles".to_owned(),
        "set".to_owned(),
        "global".to_owned(),
        "low_latency_mode".to_owned(),
        "on".to_owned(),
        "--profile-file".to_owned(),
        active.to_string_lossy().into_owned(),
    ];
    run(&base, &mut backend).unwrap();
    run(
        &[
            "profiles".to_owned(),
            "export".to_owned(),
            exported.to_string_lossy().into_owned(),
            "--profile-file".to_owned(),
            active.to_string_lossy().into_owned(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(run(
        &[
            "profiles".to_owned(),
            "diff".to_owned(),
            exported.to_string_lossy().into_owned(),
            "--profile-file".to_owned(),
            active.to_string_lossy().into_owned()
        ],
        &mut backend
    )
    .unwrap()
    .contains("identical"));
    run(
        &[
            "profiles".to_owned(),
            "reset".to_owned(),
            "global".to_owned(),
            "--profile-file".to_owned(),
            active.to_string_lossy().into_owned(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(!std::fs::read_to_string(&active)
        .unwrap()
        .contains("low_latency_mode"));
    let _ = std::fs::remove_file(active);
    let _ = std::fs::remove_file(exported);
}

#[test]
fn effective_profiles_resolve_case_insensitive_executable_overrides() {
    let mut backend = MockBackend::default();
    let path =
        std::env::temp_dir().join(format!("nvdriver-cpl-effective-{}.ini", std::process::id()));
    let profile_arg = path.to_string_lossy().into_owned();
    run(
        &[
            "profiles".to_owned(),
            "set".to_owned(),
            "global".to_owned(),
            "low_latency_mode".to_owned(),
            "off".to_owned(),
            "--profile-file".to_owned(),
            profile_arg.clone(),
        ],
        &mut backend,
    )
    .unwrap();
    run(
        &[
            "profiles".to_owned(),
            "set".to_owned(),
            "global".to_owned(),
            "vertical_sync".to_owned(),
            "on".to_owned(),
            "--profile-file".to_owned(),
            profile_arg.clone(),
        ],
        &mut backend,
    )
    .unwrap();
    run(
        &[
            "profiles".to_owned(),
            "set".to_owned(),
            "app".to_owned(),
            r"C:\Games\Game.EXE".to_owned(),
            "low_latency_mode".to_owned(),
            "ultra".to_owned(),
            "--profile-file".to_owned(),
            profile_arg.clone(),
        ],
        &mut backend,
    )
    .unwrap();
    let effective = run(
        &[
            "profiles".to_owned(),
            "effective".to_owned(),
            r"D:\Other\GAME.exe".to_owned(),
            "--profile-file".to_owned(),
            profile_arg.clone(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(effective.contains("game.exe"));
    assert!(effective.contains("low_latency_mode=ultra [application override]"));
    let apps = run(
        &[
            "profiles".to_owned(),
            "list-apps".to_owned(),
            "--profile-file".to_owned(),
            profile_arg.clone(),
        ],
        &mut backend,
    )
    .unwrap();
    assert_eq!(apps, "game.exe (1 setting(s))\n");
    let json = run(
        &[
            "profiles".to_owned(),
            "effective".to_owned(),
            "GAME.exe".to_owned(),
            "--profile-file".to_owned(),
            profile_arg.clone(),
            "--json".to_owned(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(json.contains("\"origin\":\"application_override\""));
    assert!(json.contains("\"vertical_sync\":{\"value\":\"on\",\"origin\":\"global\"}"));
    let _ = std::fs::remove_file(path);
}

#[test]
fn display_apply_is_dry_run_without_confirm_and_guarded_when_confirmed() {
    let mut backend = MockBackend::default();
    let dry = run(
        &[
            "display".to_owned(),
            "apply".to_owned(),
            "2560x1440@144".to_owned(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(dry.contains("validated only"));
    let confirmed = run(
        &[
            "display".to_owned(),
            "apply".to_owned(),
            "2560x1440@144".to_owned(),
            "--confirm".to_owned(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(confirmed.contains("applied to the mock backend"));
}

#[test]
fn offline_model_commands_have_text_and_typed_json_outputs() {
    let mut backend = MockBackend::default();
    for command in ["policy", "video", "memory", "bar-init"] {
        let text = run(&[command.to_owned()], &mut backend);
        assert!(text.is_ok());
        let json = run(&[command.to_owned(), "--json".to_owned()], &mut backend);
        assert!(json.is_ok());
        let output = json.unwrap_or_default();
        assert!(output.contains("synthetic_offline_model"));
        assert!(output.contains("\"per_sku_verified\":false") || command == "bar-init");
    }
    let video = run(&["video".to_owned(), "--json".to_owned()], &mut backend).unwrap_or_default();
    assert!(video.contains("\"nvenc_sessions_max\":65535"));
    let memory = run(&["memory".to_owned(), "--json".to_owned()], &mut backend).unwrap_or_default();
    assert!(memory.contains("\"fallback_bar1_bytes\":268435456"));
}

#[test]
fn display_models_and_taskmgr_mark_all_synthetic_or_unavailable_values() {
    let mut backend = MockBackend::default();
    let display = run(
        &[
            "display".to_owned(),
            "models".to_owned(),
            "--json".to_owned(),
        ],
        &mut backend,
    )
    .unwrap_or_default();
    assert!(display.contains("\"edid\":{"));
    assert!(display.contains("\"vidpn_model\":{"));
    assert!(display.contains("\"head_readback\":{\"known_hardware_values\":false}"));
    assert!(display.contains("\"hardware_detected\":false"));

    let taskmgr =
        run(&["taskmgr".to_owned(), "--json".to_owned()], &mut backend).unwrap_or_default();
    assert!(taskmgr.contains("\"segments\":["));
    assert!(taskmgr.contains("local_invisible_model_region"));
    assert!(taskmgr.contains("\"nodes\":["));
    assert!(taskmgr.contains("\"driver_caps_node_count_model\":6"));
    assert!(taskmgr.contains("\"node_candidate_count\":8"));
    assert!(taskmgr
        .contains("\"ordinal\":5,\"name\":\"Video Encode\",\"within_driver_caps_count\":true"));
    assert!(
        taskmgr.contains("\"ordinal\":6,\"name\":\"Copy 1\",\"within_driver_caps_count\":false")
    );
    assert!(taskmgr.contains("\"perfdata\":{"));
    assert!(taskmgr.contains("\"runtime_utilization_available\":false"));
    assert!(taskmgr.contains("\"used_bytes\":null"));
    assert!(taskmgr.contains("\"adapter_id\":1536"));
    assert!(taskmgr.contains("\"source\":\"mock_backend\""));
    assert!(taskmgr.contains("\"gpu_util_is_per_engine_vidsch\":false"));
    assert!(taskmgr.contains("\"gpu_util_pct\":14"));

    let text = run(&["taskmgr".to_owned()], &mut backend).unwrap_or_default();
    assert!(text.contains("Driver-caps node-count model: 6"));
    assert!(text.contains("Node candidate 6: Copy 1; within driver-caps count: no (model-only)"));
    assert!(text.contains("Backend telemetry for adapter 0x600 (mock)"));
    assert!(text.contains("total GPU utilization: 14"));
}

#[test]
fn display_status_reports_only_supplied_ccd_klog_and_edid_facts() {
    let mut backend = MockBackend::default();
    let root = std::env::temp_dir();
    let stem = format!("nvdriver-cpl-display-status-{}", std::process::id());
    let klog_path = root.join(format!("{stem}.log"));
    let edid_path = root.join(format!("{stem}.edid"));
    let klog = b"EvoAct a=0x0 b=0x800 c=0x0 d=0x0\nEvoHead a=0x0 b=0x800 c=0x8 d=0x1\nEvoHeadLk a=0x0 b=0x00000014 c=0x1 d=0x00001234\nAmpEdid a=0xb b=0x0 c=0x0 d=0x80\nAmpEdOk a=0x1 b=0x0 c=0x0 d=0x0\nTdrRst a=0x0 b=0x0 c=0x0 d=0x0\nTdrPlan a=0x1 b=0x2 c=0x0 d=0x0\n";
    let mut edid = [0u8; 128];
    nv_win_core::gpu::display::dcb::build_default_4k_edid(&mut edid);
    assert!(std::fs::write(&klog_path, klog).is_ok());
    assert!(std::fs::write(&edid_path, edid).is_ok());
    let output = run(
        &[
            "display".to_owned(),
            "status".to_owned(),
            klog_path.to_string_lossy().into_owned(),
            "--edid".to_owned(),
            edid_path.to_string_lossy().into_owned(),
            "--json".to_owned(),
        ],
        &mut backend,
    )
    .unwrap_or_default();
    assert!(output.contains("\"expected_display_id\":2048"));
    assert!(output.contains("\"kmd_active_display_id\":2048"));
    assert!(output.contains("\"bandwidth_code\":20"));
    assert!(output.contains("\"lane_count\":null"));
    assert!(output.contains("\"vblank\":{\"counter\":4660,\"last_hardware_timestamp\":null}"));
    assert!(output.contains("\"checksum_valid\":true"));
    assert!(output.contains("\"tdr_reset_records\":1"));
    assert!(output.contains("\"tdr_plan_records\":1"));
    assert!(output.contains("\"app_hang\":null"));
    assert!(output.contains("\"pixel_format\":\"unknown\""));

    let text = run(&["display".to_owned(), "status".to_owned()], &mut backend).unwrap_or_default();
    assert!(text.contains("Guest klog evidence: not supplied"));
    assert!(text.contains("vblank, flip tokens, AppHang, and TDR: UNKNOWN"));
    let _ = std::fs::remove_file(klog_path);
    let _ = std::fs::remove_file(edid_path);
}
