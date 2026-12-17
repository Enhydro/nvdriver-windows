use super::*;
use crate::backend::MockBackend;

#[test]
fn help_and_read_commands_work_with_mock() {
    let mut backend = MockBackend::default();
    assert!(run(&[], &mut backend).unwrap().contains("nvdriver-cpl"));
    let info = run(&["info".to_owned()], &mut backend).unwrap();
    assert!(info.contains("RTX 3070"));
    assert!(info.contains("PCI: 0000:06:00"));
    assert!(info.contains("REBAR raw state: 1"));
    assert!(info.contains("NVENC queried session limit: 65535"));
    assert!(run(&["telemetry".to_owned()], &mut backend)
        .unwrap()
        .contains("Temperature: 42 C"));
    assert!(
        run(&["display".to_owned(), "validate".to_owned()], &mut backend)
            .unwrap()
            .contains("validation: OK")
    );
}

#[test]
fn vm_evidence_cli_reads_dump_and_emits_typed_json() {
    let path = std::env::temp_dir().join(format!("nvdriver-cpl-klog-{}.txt", std::process::id()));
    let fixture = b"ProbeOK a=0x1 b=0x174a1000 c=0x174 d=0x5\nEvoGate a=0x1 b=0xff c=0x4 d=0x54\nEvoRoot a=0x0 b=0x0 c=0x0 d=0x0\nEvoCaps a=0x0 b=0x24 c=0x0 d=0x0\nEvoSup a=0x0 b=0x7f00 c=0x7f00 d=0x0\nEvoHot a=0x0 b=0x800 c=0x0 d=0x0\nEvoTyp a=0x800 b=0x0 c=0x2 d=0x0\nEvoOr a=0x800 b=0x0 c=0x2 d=0x8\nEvoIdx a=0x800 b=0x0 c=0x3 d=0x1\nEvoDfp a=0x800 b=0x0 c=0x0208001b d=0x0\n";
    std::fs::write(&path, fixture).expect("write test fixture");
    let mut backend = MockBackend::default();
    let text = run(
        &["vm-evidence".to_owned(), path.display().to_string()],
        &mut backend,
    )
    .expect("text report");
    assert!(text.contains("chip_id=0x174"));
    assert!(text.contains("SOR=0x3"));
    let json = run(
        &[
            "vm-evidence".to_owned(),
            path.display().to_string(),
            "--json".to_owned(),
        ],
        &mut backend,
    )
    .expect("JSON report");
    assert!(json.contains("\"command\":\"vm-evidence\""));
    assert!(json.contains("\"sor_index\":3"));
    assert!(json.contains("\"missing_expected\""));
    assert!(json.contains("\"hang_signature\""));
    let _ = std::fs::remove_file(path);
}

#[test]
fn vm_evidence_reports_counter_snapshots_and_full_wddm_vsync_expectation() {
    let path =
        std::env::temp_dir().join(format!("nvdriver-cpl-counters-{}.txt", std::process::id()));
    let fixture = b"DdiCrDev a=0x0 b=0x0 c=0x0 d=0x0\nScanC a=0x400 b=0x100 c=0x8 d=0x0\nQcfC a=0x400 b=0x0 c=0x0 d=0x0\nPresHwQ a=0x1 b=0x2 c=0x3 d=0x4\nSetVisC a=0x3ff b=0x0 c=0x0 d=0x0\nSetVisD a=0x0 b=0x0 c=0x0 d=0x0\nSetVisE a=0x0 b=0x0 c=0x0 d=0x400\nSetVisI a=0x10 b=0x20 c=0x0 d=0x0\n";
    std::fs::write(&path, fixture).expect("write counter fixture");
    let mut backend = MockBackend::default();
    let text = run(
        &["vm-evidence".to_owned(), path.display().to_string()],
        &mut backend,
    )
    .expect("text report");
    assert!(text.contains("KdVsync expectation=expected absent"));
    assert!(text.contains("ScanC samples=1"));
    assert!(text.contains("SetVis snapshots"));
    let json = run(
        &[
            "vm-evidence".to_owned(),
            path.display().to_string(),
            "--json".to_owned(),
        ],
        &mut backend,
    )
    .expect("JSON report");
    assert!(json.contains("\"full_wddm_mode\":true"));
    assert!(json.contains("\"kd_vsync_timer_expectation\":\"expected_absent\""));
    assert!(json.contains("\"scan_c\":{\"records\":1,\"last\":[1024,256,8,0]}"));
    assert!(json.contains("\"vsync_event\":false"));
    let _ = std::fs::remove_file(path);
}

#[test]
fn vm_evidence_cli_accepts_optional_kd_log_and_reports_supplied_poll_totals() {
    let base = std::env::temp_dir();
    let dump = base.join(format!("nvdriver-cpl-hang-{}.txt", std::process::id()));
    let kd = base.join(format!("nvdriver-cpl-kd-{}.log", std::process::id()));
    let mut fixture = String::from("SetVisN a=0x74e0 b=0x0 c=0x0 d=0x0\n");
    for _ in 0..133 {
        fixture.push_str("FlipVis a=0x0 b=0x0 c=0x0 d=0x0\n");
    }
    for _ in 0..132 {
        fixture.push_str("KdDescAl a=0x60 b=0x3 c=0x0 d=0x1000\n");
    }
    std::fs::write(&dump, fixture).expect("write hang fixture");
    std::fs::write(
        &kd,
        "12:00:00.010 DxgkDdiPresent begin\n12:00:00.090 DxgkDdiPresent end\n",
    )
    .expect("write kd fixture");
    let mut backend = MockBackend::default();
    let json = run(
        &[
            "vm-evidence".to_owned(),
            dump.display().to_string(),
            "--kd-log".to_owned(),
            kd.display().to_string(),
            "--json".to_owned(),
        ],
        &mut backend,
    )
    .expect("combined evidence JSON");
    assert!(json.contains("\"estimated_lost_visibility_records\":29787"));
    assert!(json.contains("\"repeated_ddi_without_completion\":true"));
    assert!(json.contains("\"ddi_tag\":\"FlipVis\",\"calls_or_rows\":133"));
    assert!(json.contains("\"max_gap_ms\":80"));
    assert!(json.contains("\"DxgkDdiPresent\",\"lines\":2"));
    let _ = std::fs::remove_file(dump);
    let _ = std::fs::remove_file(kd);
}

#[test]
fn telemetry_history_cli_keeps_source_labels_and_gaps() {
    let mut backend = MockBackend::default();
    let text = run(
        &[
            "telemetry".into(),
            "history".into(),
            "--samples".into(),
            "3".into(),
        ],
        &mut backend,
    )
    .expect("text history");
    assert!(text.contains("source: mock; samples: 3/600"));
    assert!(text.contains("temp_c (Temperature (C)): min=42 avg=42 max=42 present=3/3"));
    assert!(text.contains("sources=[mock]"));

    let json = run(
        &[
            "--json".into(),
            "telemetry".into(),
            "history".into(),
            "--samples".into(),
            "3".into(),
        ],
        &mut backend,
    )
    .expect("JSON history");
    assert!(json.contains("\"command\":\"telemetry\",\"action\":\"history\",\"ok\":true"));
    assert!(json.contains("\"history\":{\"capacity\":600,\"count\":3"));
    assert!(json.contains("\"latest_source\":\"mock\""));
    assert!(json.contains("\"value\":42"));
    assert_eq!(
        run(
            &[
                "telemetry".into(),
                "history".into(),
                "--samples".into(),
                "0".into()
            ],
            &mut backend,
        ),
        Err("--samples must be between 1 and 600".to_owned())
    );
    assert_eq!(
        run(
            &[
                "telemetry".into(),
                "history".into(),
                "--samples".into(),
                "601".into()
            ],
            &mut backend,
        ),
        Err("--samples must be between 1 and 600".to_owned())
    );
}

#[test]
fn driver_list_and_plans_are_dry_run_read_only_and_health_gated() {
    let mut backend = MockBackend::default();
    let list = run(&["driver".into(), "list".into()], &mut backend).unwrap();
    assert!(list.contains("Driver Store inventory (source: mock fixture; read-only"));
    assert!(list.contains("oem43.inf [loaded+staged]"));
    assert!(list.contains("oem42.inf [staged-only]"));
    assert!(list.contains("oem17.inf [staged-only]"));

    let json_list = run(
        &["--json".into(), "driver".into(), "list".into()],
        &mut backend,
    )
    .unwrap();
    assert!(json_list.contains("\"command\":\"driver\",\"action\":\"list\""));
    assert!(json_list.contains("\"source\":\"mock\""));
    assert!(json_list.contains("\"published_name\":\"oem43.inf\""));
    assert!(json_list.contains("\"is_loaded\":true"));
    assert!(json_list.contains("\"rollback_backup_designated\":false"));

    let install = run(
        &[
            "driver".into(),
            "plan".into(),
            "install".into(),
            "oem42.inf".into(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(install.contains("Dry-run plan (executed: no; requires elevation: true): pnputil /add-driver oem42.inf /install"));
    assert!(install.contains("blocked reason: not elevated"));
    assert!(install.contains("Driver rank was not reported by this inventory"));
    assert!(!install.contains("safe mode"));
    assert!(!install.contains("BasicDisplay fallback"));

    let json_plan = run(
        &[
            "--json".into(),
            "driver".into(),
            "plan".into(),
            "install".into(),
            "oem42.inf".into(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(json_plan.contains("\"command\":\"driver\",\"action\":\"plan\""));
    assert!(json_plan.contains("\"plan_action\":\"install\""));
    assert!(json_plan.contains("\"executed\":false"));
    assert!(json_plan.contains("\"argv\":[\"pnputil\",\"/add-driver\",\"oem42.inf\",\"/install\"]"));
    assert!(json_plan.contains("\"health_gate_source\":\"mock\""));
    assert!(json_plan.contains("not elevated"));

    let safe_install = run(
        &[
            "driver".into(),
            "plan".into(),
            "install".into(),
            "oem42.inf".into(),
            "--health-scenario".into(),
            "safe-mode".into(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(safe_install.contains("blocked reason: driver health gate: Windows safe mode reported"));
    assert!(safe_install.contains("blocked reason: driver health gate: BasicDisplay fallback"));

    let rollback = run(
        &[
            "driver".into(),
            "plan".into(),
            "rollback".into(),
            "oem43.inf".into(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(rollback.contains("(no command generated; manual action only)"));
    assert!(rollback.contains("blocked reason: rollback backup is not designated"));
    assert!(rollback.contains("no public PnPUtil rollback verb exists"));

    let delete = run(
        &[
            "driver".into(),
            "plan".into(),
            "delete".into(),
            "oem43.inf".into(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(delete.contains("pnputil /delete-driver oem43.inf /uninstall"));
    assert!(delete.contains("reported as loaded"));

    let disable = run(
        &[
            "driver".into(),
            "plan".into(),
            "disable".into(),
            "PCI\\VEN_0000&DEV_0000\\1".into(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(disable.contains("pnputil /disable-device PCI\\VEN_0000&DEV_0000\\1"));
    assert!(run(
        &[
            "driver".into(),
            "plan".into(),
            "install".into(),
            "missing.inf".into()
        ],
        &mut backend
    )
    .is_err());
    assert!(run(
        &[
            "driver".into(),
            "plan".into(),
            "disable".into(),
            "x".into(),
            "--health-scenario".into(),
            "bogus".into()
        ],
        &mut backend
    )
    .is_err());
}

#[test]
fn frame_stats_cli_reads_fixture_without_capture_and_labels_semantic() {
    let mut backend = MockBackend::default();
    let path = std::env::temp_dir().join(format!(
        "nvdriver-cpl-frame-stamps-{}.txt",
        std::process::id()
    ));
    std::fs::write(
        &path,
        "# synthetic 60 Hz\n0 duplicated\n16666667 duplicated\n33333334 duplicated\n",
    )
    .unwrap();
    let text = run(
        &["frame-stats".into(), path.display().to_string()],
        &mut backend,
    )
    .unwrap();
    assert!(text.contains("semantic: displayed_frame_cadence"));
    assert!(text.contains("capture performed: no"));
    assert!(text.contains("samples: 3; segments: 1"));
    assert!(text.contains("fps: 60.000"));
    let json = run(
        &[
            "--json".into(),
            "frame-stats".into(),
            path.display().to_string(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(json.contains("\"command\":\"frame-stats\""));
    assert!(json.contains("\"semantic\":\"displayed_frame_cadence\""));
    assert!(json.contains("\"capture_performed\":false"));
    assert!(json.contains("\"fps\":60.000"));
    std::fs::write(&path, "not a timestamp\n").unwrap();
    assert!(run(
        &["frame-stats".into(), path.display().to_string()],
        &mut backend
    )
    .is_err());
    assert!(run(&["frame-stats".into()], &mut backend).is_err());
    let _ = std::fs::remove_file(path);
}

#[test]
fn hud_show_prints_model_with_source_and_stale_badges() {
    let mut backend = MockBackend::default();
    let text = run(&["hud".into(), "show".into()], &mut backend).unwrap();
    assert!(text.contains(
        "Desktop HUD view model (no window opened; no capture, injection, or input hook)"
    ));
    assert!(text.contains("Source: mock (deterministic offline fixture)"));
    assert!(text.contains("Stale: no"));
    assert!(text.contains("Temperature: 42 C [mock]"));
    assert!(text.contains("VRAM used/total: 772 / 8192 MiB [mock]"));
    let json = run(
        &["--json".into(), "hud".into(), "show".into()],
        &mut backend,
    )
    .unwrap();
    assert!(json.contains("\"command\":\"hud\",\"action\":\"show\",\"ok\":true"));
    assert!(json.contains("\"source_banner\":\"Source: mock (deterministic offline fixture)\""));
    assert!(json.contains("\"stale\":false"));
    assert!(json.contains(
        "\"label\":\"SM clock\",\"value_text\":\"1800 MHz\",\"source\":\"mock\",\"available\":true"
    ));
    assert!(run(&["hud".into()], &mut backend).is_err());
    assert!(run(&["hud".into(), "show".into(), "extra".into()], &mut backend).is_err());
}

#[test]
fn profiles_pick_lists_mock_processes_with_attachment_state() {
    let mut backend = MockBackend::default();
    let dir = std::env::temp_dir();
    let path = dir.join(format!("nvdriver-cpl-pick-{}.ini", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let path_arg = path.to_string_lossy().into_owned();
    let text = run(
        &[
            "profiles".into(),
            "pick".into(),
            "--profile-file".into(),
            path_arg.clone(),
        ],
        &mut backend,
    )
    .unwrap();
    assert_eq!(
        text,
        include_str!("../../tests/fixtures/profiles_pick_mock_golden.txt")
    );

    run(
        &[
            "profiles".into(),
            "set".into(),
            "app".into(),
            "game.exe".into(),
            "low_latency_mode".into(),
            "on".into(),
            "--profile-file".into(),
            path_arg.clone(),
        ],
        &mut backend,
    )
    .unwrap();
    let attached = run(
        &[
            "profiles".into(),
            "pick".into(),
            "--profile-file".into(),
            path_arg.clone(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(attached.contains("app_key=examplegame.exe  [not attached]"));
    run(
        &[
            "profiles".into(),
            "set".into(),
            "app".into(),
            "examplegame.exe".into(),
            "low_latency_mode".into(),
            "on".into(),
            "--profile-file".into(),
            path_arg.clone(),
        ],
        &mut backend,
    )
    .unwrap();
    let attached = run(
        &[
            "profiles".into(),
            "pick".into(),
            "--profile-file".into(),
            path_arg.clone(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(attached.contains("app_key=examplegame.exe  [attached]"));
    let json = run(
        &[
            "--json".into(),
            "profiles".into(),
            "pick".into(),
            "--profile-file".into(),
            path_arg,
        ],
        &mut backend,
    )
    .unwrap();
    assert!(json.contains("\"command\":\"profiles\",\"action\":\"pick\",\"ok\":true"));
    assert!(json.contains("\"source\":\"mock\""));
    assert!(json.contains("\"pid\":4242,\"app_key\":\"examplegame.exe\""));
    assert!(json.contains("\"already_attached\":true"));
    assert!(run(
        &[
            "profiles".into(),
            "pick".into(),
            "extra".into(),
            "--profile-file".into(),
            path.to_string_lossy().into_owned()
        ],
        &mut backend
    )
    .is_err());
    let _ = std::fs::remove_file(path);
}

#[test]
fn hlk_preflight_cli_defaults_to_not_run_and_accepts_injected_imports() {
    let mut backend = MockBackend::default();
    let default_text = run(&["hlk".into(), "preflight".into()], &mut backend).unwrap();
    assert_eq!(
        default_text,
        include_str!("../../tests/fixtures/hlk_preflight_default_golden.txt")
    );
    let default_json = run(
        &["--json".into(), "hlk".into(), "preflight".into()],
        &mut backend,
    )
    .unwrap();
    assert!(default_json.contains("\"command\":\"hlk\",\"action\":\"preflight\",\"ok\":true"));
    assert!(default_json.contains("\"playlist\":\"UNKNOWN (read from HLK Studio)\""));
    assert!(default_json.contains("\"state\":\"not_run\",\"state_label\":\"NOT RUN\""));
    let lower = default_json.to_ascii_lowercase();
    assert!(!lower.contains("certified"));
    assert!(!lower.contains("whql passed"));

    let fixture = run(
        &[
            "--json".into(),
            "hlk".into(),
            "preflight".into(),
            "--inf-hygiene".into(),
            "INF hygiene: ok".into(),
            "--pe-gate".into(),
            "PE gate: ok".into(),
            "--driver-ver-stamped".into(),
            "yes".into(),
            "--catalog-present".into(),
            "yes".into(),
            "--signature-status".into(),
            "valid".into(),
            "--playlist".into(),
            "Graphics.Adapter".into(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(fixture.contains("\"playlist\":\"Graphics.Adapter\""));
    assert!(fixture.contains("\"state\":\"evidence_present\""));
    assert!(fixture.contains("EVIDENCE PRESENT"));
    assert!(!fixture.contains("\"state\":\"pass\""));
    let failed = run(
        &[
            "hlk".into(),
            "preflight".into(),
            "--driver-ver-stamped".into(),
            "no".into(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(failed.contains("FAILED"));
    assert!(run(
        &[
            "hlk".into(),
            "preflight".into(),
            "--driver-ver-stamped".into(),
            "maybe".into()
        ],
        &mut backend
    )
    .is_err());
    assert!(run(
        &[
            "hlk".into(),
            "preflight".into(),
            "--bogus".into(),
            "x".into()
        ],
        &mut backend
    )
    .is_err());
    assert!(run(&["hlk".into()], &mut backend).is_err());
}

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
fn diagnostic_bundle_contains_read_only_sections_and_can_export() {
    let mut backend = MockBackend::default();
    let path = std::env::temp_dir().join(format!("nvdriver-cpl-diag-{}.json", std::process::id()));
    let output = run(
        &[
            "diag".to_owned(),
            "bundle".to_owned(),
            "--out".to_owned(),
            path.to_string_lossy().into_owned(),
            "--json".to_owned(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(output.contains("\"command\":\"diag\""));
    assert!(output
        .contains("\"cuda_uva_range\":{\"va_start\":1099511627776,\"va_end\":123145302310912}"));
    assert!(output.contains("\"adapters\":["));
    assert!(output.contains("\"telemetry\":["));
    assert!(output.contains("\"display_topology\":{"));
    assert!(output.contains("\"profiles\":{"));
    assert!(output.contains("\"schema_version\":3"));
    assert!(output.contains("\"cp_version\":"));
    assert!(output.contains("\"backend_kind\":\"mock\""));
    assert!(output.contains("\"ccd_adapters\":["));
    assert!(output.contains("\"unlocks\":[{\"adapter_id\":1536,"));
    assert!(output.contains("\"os_build\":null"));
    assert!(output.contains("\"driver_health\":null"));
    assert!(output.contains("\"manifest\":{"));
    assert!(output.contains("\"redactions_applied\":0"));
    let saved = std::fs::read_to_string(&path).unwrap();
    assert_eq!(saved, output);
    let _ = std::fs::remove_file(path);
}

#[test]
fn driver_health_cli_is_mock_only_read_only_and_typed() {
    let mut backend = MockBackend::default();
    let before = backend.tuning_state(0x0600).unwrap();
    let text = run(&["driver".to_owned(), "health".to_owned()], &mut backend).unwrap();
    assert!(text.contains(
        "Driver health assessment (source: mock; read-only model; nothing was executed)"
    ));
    assert!(text.contains("State: driver_active"));
    assert!(text.contains("Safe boot: normal (injected input"));
    assert!(text.contains("registry read not performed"));
    assert!(text.contains("Mutating actions taken: false; guidance only: true"));
    let basic_text = run(
        &[
            "driver".to_owned(),
            "health".to_owned(),
            "--scenario".to_owned(),
            "basic-display".to_owned(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(basic_text.contains("State: basic_display_fallback"));
    assert!(basic_text.contains("copyable command (not executed): pnputil "));

    let json = run(
        &[
            "driver".to_owned(),
            "health".to_owned(),
            "--scenario".to_owned(),
            "basic-display".to_owned(),
            "--json".to_owned(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(json.contains("\"command\":\"driver\""));
    assert!(json.contains("\"action\":\"health\""));
    assert!(json.contains("\"state\":\"basic_display_fallback\""));
    assert!(json.contains("\"mutating_actions_taken\":false"));
    assert!(json.contains("\"guidance_only\":true"));
    assert!(json.contains("\"allow_driver_debug_in_safe_mode\":false"));
    assert!(json.contains("basic_display_recovery"));
    assert!(json.contains("pnputil /disable-device <device-instance-id>"));
    assert_eq!(backend.tuning_state(0x0600).unwrap(), before);

    let safe = run(
        &[
            "driver".into(),
            "health".into(),
            "--scenario".into(),
            "safe-mode".into(),
            "--problem-code".into(),
            "22".into(),
            "--json".into(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(safe.contains("\"state\":\"safe_mode_basic_display\""));
    assert!(safe.contains("\"safe_boot_detection\":\"injected_input_registry_read_not_performed\""));
    assert!(safe.contains("safe_mode_do_not_debug"));
    assert_eq!(backend.tuning_state(0x0600).unwrap(), before);

    let override_safe = run(
        &[
            "driver".into(),
            "health".into(),
            "--safe-boot".into(),
            "network".into(),
            "--json".into(),
        ],
        &mut backend,
    )
    .unwrap();
    assert!(override_safe.contains("\"safe_boot\":\"network\""));
    assert!(override_safe.contains("\"state\":\"safe_mode_driver_reported\""));
    assert!(override_safe.contains("safe_mode_do_not_debug"));

    assert!(run(
        &[
            "driver".into(),
            "health".into(),
            "--scenario".into(),
            "nope".into()
        ],
        &mut backend
    )
    .is_err());
    assert!(run(
        &["driver".into(), "health".into(), "--bogus".into()],
        &mut backend
    )
    .is_err());
    assert!(run(&["driver".into()], &mut backend).is_err());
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
