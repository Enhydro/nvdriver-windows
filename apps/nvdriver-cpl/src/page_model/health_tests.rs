use super::*;
use crate::driver_health::HealthState;
use crate::source::Source;

const HEALTH_SCENARIOS: [&str; 11] = [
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
];

fn health_page_scenarios_golden() -> String {
    let mut output = String::new();
    for name in HEALTH_SCENARIOS {
        let assessment = crate::driver_health::HealthInputs::mock_scenario(name)
            .unwrap()
            .assess();
        let page = health_page(&assessment, true);
        output.push_str(&format!("=== {name} ===\n"));
        output.push_str(&page.render_lines(true).join("\n"));
        output.push('\n');
    }
    output
}

#[test]
fn health_page_renders_all_15_states_from_fixtures() {
    let base = crate::driver_health::HealthInputs::healthy_mock().assess();
    for state in [
        HealthState::DriverActive,
        HealthState::SafeModeBasicDisplay,
        HealthState::SafeModeDriverReported,
        HealthState::BasicDisplayFallback,
        HealthState::DriverDisabled,
        HealthState::DriverStartFailed,
        HealthState::DriverLoadBlocked,
        HealthState::DriverNotInstalled,
        HealthState::ReinstallRequired,
        HealthState::RebootRequired,
        HealthState::DeviceNotPresent,
        HealthState::DeviceProblem,
        HealthState::ServiceNotRunning,
        HealthState::AdapterBackendUnavailable,
        HealthState::Unknown,
    ] {
        let mut assessment = base.clone();
        assessment.state = state;
        let page = health_page(&assessment, true);
        assert_eq!(page.title, "Driver Health");
        assert!(page.is_honest_backing(), "state {:?} not honest", state);
        let row = page.row("Driver health state").expect("state row");
        assert!(row.is_available());
        assert!(row.text().contains(state.label()), "missing {:?}", state);
        assert!(page.render_lines(true)[0].contains("mock fixture backend"));
    }
}

#[test]
fn health_page_evidence_actions_and_attribution_are_guidance_only() {
    let assessment = crate::driver_health::HealthInputs::healthy_mock().assess();
    let page = health_page(&assessment, true);
    assert!(page.is_honest_backing());
    let attribution = page.row("Display attribution").unwrap().text();
    assert!(attribution.contains("UNKNOWN"));
    assert!(attribution.contains("ccd_luid_to_nvadmin_mapping_unverified"));
    for label in [
        "Evidence: provider",
        "Evidence: driver version",
        "Evidence: driver date",
        "Evidence: problem code",
        "Evidence: service state",
        "Evidence: safe boot",
        "Evidence: adapter/backend",
        "Evidence: display provider",
        "Evidence: identity mapping",
    ] {
        assert!(page.row(label).is_some(), "missing evidence row {label}");
    }
    assert!(page
        .row("Evidence: provider")
        .unwrap()
        .text()
        .contains("[mock]"));
    let action_rows: Vec<_> = page
        .rows
        .iter()
        .filter(|row| row.label.starts_with("Action "))
        .collect();
    assert!(!action_rows.is_empty());
    for row in action_rows {
        let text = row.text();
        assert!(text.contains("guidance only"));
        assert!(text.contains("panel executed: false"));
    }
    let lines = page.render_lines(true).join("\n");
    assert!(lines.contains("mutating actions taken = false"));
    assert!(lines.contains("KMD debug allowed in safe mode = false"));
    assert!(!lines.contains("APPLIED"));
    assert!(!lines.contains("WHQL passed"));
    let basic = crate::driver_health::HealthInputs::basic_display_mock().assess();
    let page = health_page(&basic, true);
    let attribution = page.row("Display attribution").unwrap().text();
    assert!(attribution.contains("basic_display_reported"));
}

#[test]
fn health_page_unavailable_inputs_degrade_to_not_available_rows() {
    let assessment = crate::driver_health::HealthInputs::default().assess();
    assert_eq!(assessment.source, Source::Unavailable);
    let page = health_page(&assessment, false);
    assert!(page.is_honest_backing());
    assert_eq!(page.available_rows().count(), 0);
    assert!(page.rows.len() >= 13);
    let lines = page.render_lines(false);
    assert!(lines.iter().any(|line| line.contains("not available")));
    assert!(lines
        .iter()
        .any(|line| line.contains("No live SetupAPI/SCM/safe-boot read is wired")));
    assert!(lines
        .iter()
        .any(|line| line.contains("SetupAPI/SCM/safe-boot read is wired; no driver")));
}

#[test]
fn health_page_scenarios_match_golden_fixture() {
    assert_eq!(
        health_page_scenarios_golden(),
        include_str!("../../tests/fixtures/health_page_scenarios.txt")
    );
}

#[test]
fn driver_health_scenarios_match_line_and_json_goldens() {
    let mut lines_out = String::new();
    let mut json_out = String::new();
    for name in HEALTH_SCENARIOS {
        let assessment = crate::driver_health::HealthInputs::mock_scenario(name)
            .unwrap()
            .assess();
        lines_out.push_str(&format!("=== {name} ===\n"));
        lines_out.push_str(&assessment.lines().join("\n"));
        lines_out.push('\n');
        json_out.push_str(&format!(
            "{{\"scenario\":{},\"assessment\":{}}}\n",
            crate::json::quote(name),
            assessment.to_json()
        ));
    }
    assert_eq!(
        lines_out,
        include_str!("../../tests/fixtures/driver_health_scenarios_lines.txt")
    );
    assert_eq!(
        json_out,
        include_str!("../../tests/fixtures/driver_health_scenarios_json.jsonl")
    );
}
