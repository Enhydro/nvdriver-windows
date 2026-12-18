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
        include_str!("../../../tests/fixtures/profiles_pick_mock_golden.txt")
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
        include_str!("../../../tests/fixtures/hlk_preflight_default_golden.txt")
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
