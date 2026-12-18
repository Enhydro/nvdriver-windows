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
