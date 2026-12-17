//! Sibling tests for `driver_health` (host-only, no hardware/VM claim).

use super::assessment::*;
use super::problem_code::*;
use super::types::*;
use super::HealthInputs;

fn action_codes(assessment: &HealthAssessment) -> Vec<&'static str> {
    assessment
        .actions
        .iter()
        .map(|action| action.code)
        .collect()
}

#[test]
fn problem_code_table_matches_public_cfg_values() {
    assert_eq!(problem_code_name(CM_PROB_NONE), Some("CM_PROB_NONE"));
    assert_eq!(
        problem_code_name(CM_PROB_NOT_CONFIGURED),
        Some("CM_PROB_NOT_CONFIGURED")
    );
    assert_eq!(
        problem_code_name(CM_PROB_FAILED_START),
        Some("CM_PROB_FAILED_START")
    );
    assert_eq!(
        problem_code_name(CM_PROB_NEED_RESTART),
        Some("CM_PROB_NEED_RESTART")
    );
    assert_eq!(
        problem_code_name(CM_PROB_DISABLED),
        Some("CM_PROB_DISABLED")
    );
    assert_eq!(
        problem_code_name(CM_PROB_FAILED_POST_START),
        Some("CM_PROB_FAILED_POST_START")
    );
    assert_eq!(
        problem_code_name(CM_PROB_UNSIGNED_DRIVER),
        Some("CM_PROB_UNSIGNED_DRIVER")
    );
    assert_eq!(
        problem_code_name(CM_PROB_NEED_CLASS_CONFIG),
        Some("CM_PROB_NEED_CLASS_CONFIG")
    );
    assert_eq!(
        problem_code_name(CM_PROB_GUEST_ASSIGNMENT_FAILED),
        Some("CM_PROB_GUEST_ASSIGNMENT_FAILED")
    );
    assert_eq!(problem_code_name(0xFFFF), None);
    assert_eq!(
        classify_problem_code(CM_PROB_DISABLED),
        ProblemClass::Disabled
    );
    assert_eq!(
        classify_problem_code(CM_PROB_NEED_RESTART),
        ProblemClass::RebootRequired
    );
    assert_eq!(
        classify_problem_code(CM_PROB_FAILED_START),
        ProblemClass::StartFailed
    );
    assert_eq!(
        classify_problem_code(CM_PROB_UNSIGNED_DRIVER),
        ProblemClass::LoadBlocked
    );
    assert_eq!(
        classify_problem_code(CM_PROB_REINSTALL),
        ProblemClass::ReinstallRequired
    );
    assert_eq!(
        classify_problem_code(CM_PROB_DEVICE_NOT_THERE),
        ProblemClass::NotPresent
    );
    assert_eq!(
        classify_problem_code(CM_PROB_NORMAL_CONFLICT),
        ProblemClass::ResourceConflict
    );
    assert_eq!(
        classify_problem_code(CM_PROB_DEVICE_RESET),
        ProblemClass::PendingOrTransient
    );
    assert_eq!(
        classify_problem_code(CM_PROB_REGISTRY),
        ProblemClass::InvalidOrRegistry
    );
    assert_eq!(classify_problem_code(0xFFFF), ProblemClass::Unknown);
}

#[test]
fn parse_problem_code_accepts_decimal_hex_and_symbolic_names() {
    assert_eq!(parse_problem_code("0").unwrap(), CM_PROB_NONE);
    assert_eq!(parse_problem_code("22").unwrap(), CM_PROB_DISABLED);
    assert_eq!(
        parse_problem_code("0x2b").unwrap(),
        CM_PROB_FAILED_POST_START
    );
    assert_eq!(
        parse_problem_code("CM_PROB_DISABLED").unwrap(),
        CM_PROB_DISABLED
    );
    assert_eq!(
        parse_problem_code("failed_start").unwrap(),
        CM_PROB_FAILED_START
    );
    assert!(parse_problem_code("not_a_problem").is_err());
    assert!(parse_problem_code("0xzz").is_err());
}

#[test]
fn healthy_mock_is_active_with_unverified_display_attribution() {
    let assessment = HealthInputs::healthy_mock().assess();
    assert_eq!(assessment.state, HealthState::DriverActive);
    assert_eq!(assessment.problem_name, Some("CM_PROB_NONE"));
    assert_eq!(assessment.problem_class, Some(ProblemClass::None));
    assert_eq!(
        assessment.display_provider,
        Some(DisplayProvider::OurDriver)
    );
    assert_eq!(assessment.display_attribution, DisplayAttribution::Unknown);
    assert_eq!(
        assessment.display_attribution_reason,
        "ccd_luid_to_nvadmin_mapping_unverified"
    );
    assert_eq!(assessment.source, Source::Mock);
    assert_eq!(assessment.evidence.provider, Source::Mock);
    assert_eq!(assessment.evidence.identity_mapping, Source::Unavailable);
    assert!(assessment.guidance_only);
    assert!(!assessment.mutating_actions_taken);
    assert!(!assessment.allow_driver_debug_in_safe_mode);
    assert!(action_codes(&assessment).contains(&"display_attribution_unknown"));
    assert!(assessment
        .actions
        .iter()
        .all(|action| !action.executed_by_panel));
}

#[test]
fn basic_display_fixture_offers_recovery_guidance_without_shell_injection() {
    let mut inputs = HealthInputs::basic_display_mock();
    inputs.device_instance_id = Some(r"PCI\VEN_0000&DEV_0000;rm -rf /".to_owned());
    let assessment = inputs.assess();
    assert_eq!(assessment.state, HealthState::BasicDisplayFallback);
    assert_eq!(
        assessment.display_attribution,
        DisplayAttribution::BasicDisplay
    );
    assert_eq!(assessment.problem_code, None);
    assert_eq!(assessment.evidence.safe_boot, Source::Mock);
    let codes = action_codes(&assessment);
    for expected in [
        "basic_display_recovery",
        "rollback_guidance",
        "disable_device",
        "delete_driver_package",
        "scan_devices",
        "reinstall_driver_package",
        "export_diagnostics",
    ] {
        assert!(codes.contains(&expected), "missing action {expected}");
    }
    assert!(assessment
        .actions
        .iter()
        .filter_map(|action| action.copyable_command.as_deref())
        .all(|command| command.starts_with("pnputil ") && !command.contains("rm -rf")));
    assert!(assessment
        .actions
        .iter()
        .filter_map(|action| action.copyable_command.as_deref())
        .any(|command| command.contains("<device-instance-id>")));
    assert!(assessment
        .actions
        .iter()
        .all(|action| !action.executed_by_panel));
    assert!(!assessment.mutating_actions_taken);
}

#[test]
fn safe_mode_fixture_forbids_kmd_debugging_in_safe_mode() {
    let assessment = HealthInputs::safe_mode_mock().assess();
    assert_eq!(assessment.state, HealthState::SafeModeBasicDisplay);
    assert_eq!(assessment.safe_boot, Some(SafeBootMode::Minimal));
    assert_eq!(
        assessment.display_attribution,
        DisplayAttribution::BasicDisplay
    );
    assert!(!assessment.allow_driver_debug_in_safe_mode);
    let codes = action_codes(&assessment);
    assert!(codes.contains(&"safe_mode_do_not_debug"));
    assert!(codes.contains(&"safe_mode_exit_manually"));
    assert!(codes.contains(&"basic_display_recovery"));
    let text = assessment.lines().join("\n");
    assert!(text.contains("Do not debug the KMD in safe mode"));
    assert!(text.contains("injected input"));
    assert!(text.contains("registry read not performed"));
}

#[test]
fn safe_mode_with_reported_driver_still_forbids_debugging() {
    let assessment = HealthInputs::safe_mode_with_driver_mock().assess();
    assert_eq!(assessment.state, HealthState::SafeModeDriverReported);
    assert!(!assessment.allow_driver_debug_in_safe_mode);
    assert!(action_codes(&assessment).contains(&"safe_mode_do_not_debug"));
}

#[test]
fn disabled_fixture_maps_to_disabled_state_and_safe_actions() {
    let assessment = HealthInputs::disabled_mock().assess();
    assert_eq!(assessment.state, HealthState::DriverDisabled);
    assert_eq!(assessment.problem_code, Some(CM_PROB_DISABLED));
    assert_eq!(assessment.problem_name, Some("CM_PROB_DISABLED"));
    assert_eq!(assessment.problem_class, Some(ProblemClass::Disabled));
    let codes = action_codes(&assessment);
    assert!(codes.contains(&"enable_device"));
    assert!(codes.contains(&"restart_device"));
    assert!(codes.contains(&"basic_display_recovery"));
    assert!(assessment
        .actions
        .iter()
        .filter_map(|action| action.copyable_command.as_deref())
        .all(|command| command.starts_with("pnputil ")));
}

#[test]
fn restart_required_never_suggests_automatic_reboot() {
    let assessment = HealthInputs::restart_required_mock().assess();
    assert_eq!(assessment.state, HealthState::RebootRequired);
    let restart = assessment
        .actions
        .iter()
        .find(|action| action.code == "restart_windows_manually")
        .expect("restart action");
    assert!(restart.copyable_command.is_none());
    assert!(restart.detail.contains("never reboots"));
    assert!(assessment
        .actions
        .iter()
        .all(|action| action.code != "reboot" && action.code != "shutdown"));
}

#[test]
fn failed_start_and_unsigned_codes_have_distinct_classes_and_actions() {
    let failed = HealthInputs::failed_start_mock().assess();
    assert_eq!(failed.state, HealthState::DriverStartFailed);
    assert_eq!(failed.problem_class, Some(ProblemClass::StartFailed));
    assert!(action_codes(&failed).contains(&"collect_start_failure_evidence"));

    let unsigned = HealthInputs::unsigned_mock().assess();
    assert_eq!(unsigned.state, HealthState::DriverLoadBlocked);
    assert_eq!(unsigned.problem_class, Some(ProblemClass::LoadBlocked));
    assert!(action_codes(&unsigned).contains(&"signed_package_required"));
    let text = unsigned.lines().join("\n");
    assert!(text.contains("Do not modify bcdedit"));
}

#[test]
fn unknown_problem_code_is_preserved_and_never_guessed() {
    let assessment = HealthInputs::unknown_problem_mock().assess();
    assert_eq!(assessment.problem_code, Some(0xFFFF));
    assert_eq!(assessment.problem_name, None);
    assert_eq!(assessment.problem_class, Some(ProblemClass::Unknown));
    assert_eq!(assessment.state, HealthState::DeviceProblem);
    assert!(action_codes(&assessment).contains(&"unknown_problem_code"));
    let json = assessment.to_json();
    assert!(json.contains("\"problem_code\":65535"));
    assert!(json.contains("\"problem_name\":null"));
    assert!(json.contains("\"problem_class\":\"unknown\""));
}

#[test]
fn absent_and_backend_unavailable_fixtures_are_distinct() {
    let absent = HealthInputs::absent_mock().assess();
    assert_eq!(absent.state, HealthState::DriverNotInstalled);
    assert_eq!(absent.evidence.provider, Source::Unavailable);
    assert!(action_codes(&absent).contains(&"driver_not_installed"));

    let backend = HealthInputs::backend_unavailable_mock().assess();
    assert_eq!(backend.state, HealthState::AdapterBackendUnavailable);
    assert_eq!(backend.display_attribution, DisplayAttribution::Unknown);
    assert!(action_codes(&backend).contains(&"backend_unavailable"));
}

#[test]
fn all_unavailable_inputs_produce_unknown_with_unavailable_sources() {
    let assessment = HealthInputs::default().assess();
    assert_eq!(assessment.state, HealthState::Unknown);
    assert_eq!(assessment.source, Source::Unavailable);
    assert_eq!(assessment.evidence.problem_code, Source::Unavailable);
    assert_eq!(assessment.evidence.safe_boot, Source::Unavailable);
    assert_eq!(assessment.evidence.adapter_backend, Source::Unavailable);
    assert!(action_codes(&assessment).contains(&"collect_health_inputs"));
}

#[test]
fn verified_mapping_marks_display_attribution_verified_only_with_evidence() {
    let mut inputs = HealthInputs::healthy_mock();
    inputs.identity_mapping = IdentityMapping::VerifiedSameAdapter;
    let assessment = inputs.assess();
    assert_eq!(
        assessment.display_attribution,
        DisplayAttribution::OurDriverVerified
    );
    assert_eq!(assessment.evidence.identity_mapping, Source::Mock);

    inputs.identity_mapping = IdentityMapping::VerifiedDifferentAdapter;
    let mismatch = inputs.assess();
    assert_eq!(
        mismatch.display_attribution,
        DisplayAttribution::Other("verified_different_adapter".to_owned())
    );
}

#[test]
fn json_and_text_outputs_escape_adversarial_provider_text() {
    let mut inputs = HealthInputs::healthy_mock();
    inputs.provider = Some("bad\"provider\\\n\r\t".to_owned());
    let assessment = inputs.assess();
    let json = assessment.to_json();
    assert!(json.contains("\"provider\":\"bad\\\"provider\\\\\\n\\r\\t\""));
    assert!(json.contains("\"mutating_actions_taken\":false"));
    assert!(json.contains("\"guidance_only\":true"));
    assert!(json.contains("\"allow_driver_debug_in_safe_mode\":false"));
    assert!(json.contains("\"safe_boot_detection\":\"injected_input_registry_read_not_performed\""));
    let text = assessment.lines().join("\n");
    assert!(text.contains("nothing was executed"));
}

#[test]
fn mock_scenarios_are_deterministic_and_unknown_scenario_fails() {
    for name in [
        "healthy",
        "basic-display",
        "safe-mode",
        "safe-mode-driver",
        "disabled",
        "failed-start",
        "unsigned",
        "restart-required",
        "absent",
        "backend-unavailable",
        "unknown-problem",
    ] {
        let first = HealthInputs::mock_scenario(name).unwrap();
        let second = HealthInputs::mock_scenario(name).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.assess(), second.assess());
    }
    assert!(HealthInputs::mock_scenario("nope").is_err());
}
