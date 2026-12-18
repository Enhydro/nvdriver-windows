use super::*;
use crate::backend::MockBackend;
use crate::driver_health::HealthInputs;

fn package(published_name: &str, rank: Option<u32>) -> DriverPackageRecord {
    DriverPackageRecord {
        published_name: published_name.to_owned(),
        provider: "Example Graphics Corp".to_owned(),
        driver_version: "0.1.0.0".to_owned(),
        signer: Some("Example Test Publisher".to_owned()),
        is_loaded: false,
        is_staged: true,
        rank,
        date: Some("01/01/2025".to_owned()),
        rollback_backup_designated: false,
    }
}

fn assert_blocked_contains(plan: &DryRunPlan, needle: &str) {
    assert!(
        plan.blocked_reasons
            .iter()
            .any(|reason| reason.contains(needle)),
        "expected blocked reason containing {needle:?}, got {:?}",
        plan.blocked_reasons
    );
}

#[test]
fn parses_recorded_pnputil_enum_drivers_fixture() {
    let packages =
        parse_pnputil_enum_drivers(include_str!("../tests/fixtures/pnputil_enum_drivers.txt"))
            .expect("fixture parses");
    assert_eq!(packages.len(), 3);
    assert_eq!(packages[0].published_name, "oem17.inf");
    assert_eq!(packages[1].published_name, "oem42.inf");
    assert_eq!(packages[2].published_name, "oem43.inf");
    let newest = &packages[2];
    assert_eq!(newest.provider, "Example Graphics Corp");
    assert_eq!(newest.driver_version, "0.2.0.0");
    assert_eq!(newest.date.as_deref(), Some("01/01/2026"));
    assert_eq!(newest.signer.as_deref(), Some("Example Test Publisher"));
    assert!(newest.is_staged);
    assert!(!newest.is_loaded);
    assert_eq!(newest.rank, None);
    assert!(!newest.rollback_backup_designated);
}

#[test]
fn pnputil_fallback_parser_rejects_malformed_and_unknown_formats() {
    assert_eq!(
        parse_pnputil_enum_drivers(""),
        Err("no Published Name entries found in pnputil /enum-drivers text".to_owned())
    );
    assert!(parse_pnputil_enum_drivers("not pnputil output").is_err());
    assert!(
        parse_pnputil_enum_drivers("Published Name: oem1.inf\nDriver Version: 1.0\n")
            .unwrap_err()
            .contains("missing Provider Name")
    );
    assert!(
        parse_pnputil_enum_drivers("Published Name: oem1.inf\nProvider Name: Example\n")
            .unwrap_err()
            .contains("missing Driver Version")
    );
    assert!(parse_pnputil_enum_drivers(
        "Published Name: oem1.inf\nProvider Name: A\nDriver Version: 1.0\n\nPublished Name: oem1.inf\nProvider Name: B\nDriver Version: 2.0\n"
    )
    .unwrap_err()
    .contains("duplicate Published Name"));
}

#[test]
fn version_line_splits_optional_date_without_guessing() {
    assert_eq!(
        split_version_and_date("01/01/2026 0.2.0.0"),
        ("0.2.0.0".to_owned(), Some("01/01/2026".to_owned()))
    );
    assert_eq!(
        split_version_and_date("0.2.0.0"),
        ("0.2.0.0".to_owned(), None)
    );
}

#[test]
fn package_diff_separates_loaded_and_staged_only() {
    let packages = mock_inventory();
    let diff = diff_packages(&packages);
    assert_eq!(
        diff.loaded
            .iter()
            .map(|pkg| pkg.published_name.as_str())
            .collect::<Vec<_>>(),
        vec!["oem43.inf"]
    );
    assert_eq!(
        diff.staged_only
            .iter()
            .map(|pkg| pkg.published_name.as_str())
            .collect::<Vec<_>>(),
        vec!["oem17.inf", "oem42.inf"]
    );
}

#[test]
fn rollback_requires_designated_backup_not_just_an_older_package() {
    let mut loaded = package("oem43.inf", Some(2));
    loaded.is_loaded = true;
    let older = package("oem42.inf", Some(1));
    assert!(!rollback_available(&loaded, std::slice::from_ref(&older)));
    assert!(!rollback_available(&loaded, &[]));

    loaded.rollback_backup_designated = true;
    assert!(rollback_available(&loaded, &[older]));

    let mut not_loaded = loaded.clone();
    not_loaded.is_loaded = false;
    assert!(!rollback_available(&not_loaded, &[]));
}

#[test]
fn install_plan_has_exact_argv_and_explanations() {
    let pkg = package("oem42.inf", Some(1));
    let plan = plan_install(&pkg);
    assert_eq!(
        plan.argv,
        vec![
            "pnputil".to_owned(),
            "/add-driver".to_owned(),
            "oem42.inf".to_owned(),
            "/install".to_owned()
        ]
    );
    assert!(plan.requires_elevation);
    assert_blocked_contains(&plan, "not elevated");
    assert!(plan
        .explanation
        .iter()
        .any(|line| line.contains("Stages oem42.inf")));
    assert!(plan
        .explanation
        .iter()
        .any(|line| line.contains("not compared")));
}

#[test]
fn non_highest_ranked_install_explains_it_will_not_take_effect() {
    let older = package("oem42.inf", Some(1));
    let newer = package("oem43.inf", Some(2));
    let plan = plan_install_with_inventory(&older, &[older.clone(), newer.clone()]);
    assert!(plan
        .explanation
        .iter()
        .any(|line| line.contains("lower than oem43.inf")
            && line.contains("will not take effect for a lower-ranked package")));
    let highest = plan_install_with_inventory(&newer, &[older, newer.clone()]);
    assert!(highest
        .explanation
        .iter()
        .any(|line| line.contains("No supplied same-provider package has a higher reported rank")));
    let unknown_rank = package("oem44.inf", None);
    let unknown_plan =
        plan_install_with_inventory(&unknown_rank, std::slice::from_ref(&unknown_rank));
    assert!(unknown_plan
        .explanation
        .iter()
        .any(|line| line.contains("Driver rank was not reported")));
}

#[test]
fn unsigned_or_empty_package_install_is_blocked() {
    let mut pkg = package("oem42.inf", Some(1));
    pkg.signer = None;
    let plan = plan_install(&pkg);
    assert_blocked_contains(&plan, "signer is unknown");

    let empty = package("", Some(1));
    let plan = plan_install(&empty);
    assert_blocked_contains(&plan, "published name is empty");
    let not_inf = package("C:\\temp\\driver.txt", Some(1));
    let plan = plan_install(&not_inf);
    assert_blocked_contains(&plan, "must be an .inf");
}

#[test]
fn rollback_plan_has_no_fabricated_pnputil_command() {
    let pkg = package("oem43.inf", Some(2));
    let plan = plan_rollback(&pkg);
    assert!(plan.argv.is_empty());
    assert!(plan.requires_elevation);
    assert_blocked_contains(&plan, "rollback backup is not designated");
    assert_blocked_contains(&plan, "no public PnPUtil rollback verb exists");
    assert!(plan
        .explanation
        .iter()
        .any(|line| line.contains("DiRollbackDriver")));
    assert_eq!(
        plan.argv_line(),
        "(no command generated; manual action only)"
    );

    let mut designated = pkg;
    designated.is_loaded = true;
    designated.rollback_backup_designated = true;
    let plan = plan_rollback(&designated);
    assert!(plan.argv.is_empty());
    assert!(!plan
        .blocked_reasons
        .iter()
        .any(|reason| reason.contains("not designated")));
    assert_blocked_contains(&plan, "no public PnPUtil rollback verb exists");
}

#[test]
fn delete_and_disable_plans_have_exact_argv_and_guards() {
    let mut pkg = package("oem43.inf", Some(2));
    pkg.is_loaded = true;
    let plan = plan_delete(&pkg);
    assert_eq!(
        plan.argv,
        vec![
            "pnputil".to_owned(),
            "/delete-driver".to_owned(),
            "oem43.inf".to_owned(),
            "/uninstall".to_owned()
        ]
    );
    assert!(plan
        .explanation
        .iter()
        .any(|line| line.contains("Basic Display")));
    assert_blocked_contains(&plan, "not elevated");

    let plan = plan_disable_device("PCI\\VEN_0000&DEV_0000\\1");
    assert_eq!(
        plan.argv,
        vec![
            "pnputil".to_owned(),
            "/disable-device".to_owned(),
            "PCI\\VEN_0000&DEV_0000\\1".to_owned()
        ]
    );
    assert_blocked_contains(&plan_rollback(&pkg), "not elevated");
    assert_blocked_contains(&plan_disable_device("<device-instance-id>"), "placeholder");
    assert_blocked_contains(&plan_disable_device("  "), "placeholder");
}

#[test]
fn health_gate_blocks_every_mutating_plan_in_safe_mode_and_basic_display() {
    let pkg = package("oem43.inf", Some(2));
    let mut plans = vec![
        plan_install(&pkg),
        plan_delete(&pkg),
        plan_disable_device("PCI\\VEN_0000&DEV_0000\\1"),
        plan_rollback(&pkg),
    ];
    let safe_mode = HealthInputs::safe_mode_mock().assess();
    assert!(!health_gate_reasons(&safe_mode).is_empty());
    for plan in &mut plans {
        apply_health_gate(plan, &safe_mode);
        assert_blocked_contains(plan, "safe mode");
        assert_blocked_contains(plan, "BasicDisplay fallback");
    }
    let safe_mode_driver = HealthInputs::safe_mode_with_driver_mock().assess();
    for plan in &mut plans {
        apply_health_gate(plan, &safe_mode_driver);
    }
    let basic = HealthInputs::basic_display_mock().assess();
    let mut plan = plan_install(&pkg);
    apply_health_gate(&mut plan, &basic);
    assert_blocked_contains(&plan, "BasicDisplay fallback");
    let healthy = HealthInputs::healthy_mock().assess();
    assert!(health_gate_reasons(&healthy).is_empty());
    let mut plan = plan_install(&pkg);
    apply_health_gate(&mut plan, &healthy);
    assert!(!plan
        .blocked_reasons
        .iter()
        .any(|reason| reason.contains("health gate")));
}

#[test]
fn unknown_safe_boot_state_fails_closed() {
    let mut inputs = HealthInputs::healthy_mock();
    inputs.safe_boot = None;
    let assessment = inputs.assess();
    assert!(health_gate_reasons(&assessment)
        .iter()
        .any(|reason| reason.contains("safe-boot state is unknown")));
}

#[test]
fn inventory_summary_reuses_diagnostics_v3_shape() {
    let summary = store_inventory_summary(&mock_inventory(), Source::Mock);
    assert_eq!(summary.source, Source::Mock);
    assert_eq!(summary.packages.len(), 3);
    let loaded = summary
        .packages
        .iter()
        .find(|pkg| pkg.published_name == "oem43.inf")
        .unwrap();
    assert_eq!(loaded.loaded, Some(true));
    assert_eq!(loaded.provider.as_deref(), Some("Example Graphics Corp"));
    assert_eq!(loaded.version.as_deref(), Some("0.2.0.0"));
    assert_eq!(loaded.date.as_deref(), Some("01/01/2026"));
}

#[test]
fn package_source_trait_defaults_unavailable_and_mock_returns_fixture() {
    struct Unavailable;
    impl DriverPackageSource for Unavailable {}
    let mut unavailable = Unavailable;
    assert!(unavailable
        .list_packages()
        .unwrap_err()
        .0
        .contains("driver-store enumeration unavailable"));

    let mut backend = MockBackend::default();
    assert_eq!(backend.list_packages().unwrap().len(), 3);
    let dynamic: &mut dyn GpuControlBackend = &mut backend;
    assert_eq!(dynamic.list_packages().unwrap().len(), 3);
}

fn golden_plan_text() -> String {
    let mut pkg = package("oem43.inf", Some(2));
    pkg.is_loaded = true;
    let newer = package("oem44.inf", Some(3));
    let plans = [
        plan_install_with_inventory(&pkg, &[pkg.clone(), newer]),
        plan_rollback(&pkg),
        plan_delete(&pkg),
        plan_disable_device("PCI\\VEN_0000&DEV_0000\\1"),
    ];
    plans
        .iter()
        .flat_map(DryRunPlan::lines)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n"
}

#[test]
fn plan_text_matches_golden_fixture() {
    assert_eq!(
        golden_plan_text(),
        include_str!("../tests/fixtures/driver_packages_plans.txt")
    );
}

#[test]
fn pure_module_contains_no_process_spawn_api() {
    let source = include_str!("driver_packages.rs");
    assert!(!source.contains("std::process::Command"));
    assert!(!source.contains("Command::new"));
    let source = include_str!("driver_packages/inventory.rs");
    assert!(!source.contains("std::process::Command"));
    assert!(!source.contains("Command::new"));
    let source = include_str!("driver_packages/plans.rs");
    assert!(!source.contains("std::process::Command"));
    assert!(!source.contains("Command::new"));
    let source = include_str!("driver_packages/parse.rs");
    assert!(!source.contains("std::process::Command"));
    assert!(!source.contains("Command::new"));
}
