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
