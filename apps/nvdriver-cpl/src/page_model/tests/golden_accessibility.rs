#[test]
fn every_page_model_row_and_detail_has_non_empty_accessible_text() {
    let adapter = sample_adapter();
    let telemetry = sample_telemetry();
    let topology = sample_topology();
    let profiles = ProfileSet::default();
    let pages: Vec<(&str, PageModel)> = vec![
        (
            "System Info",
            system_info_page(std::slice::from_ref(&adapter), None, false),
        ),
        (
            "Live Telemetry",
            telemetry_page(Some(telemetry), None, false),
        ),
        (
            "GPU Status",
            gpu_status_page(Some(&adapter), Some(telemetry), None, false),
        ),
        (
            "Display",
            display_page(DisplayPageInput {
                topology: Some(&topology),
                topology_error: None,
                display_audio: None,
                display_status: None,
                display_modes: None,
                display_modes_pending: false,
                selected_mode_index: 0,
                apply_status: "",
                seconds_remaining: None,
                mock: false,
            }),
        ),
        ("Scanout Status", scanout_page(None, false)),
        (
            "Manage 3D Settings",
            profiles_page(ProfilesPageInput {
                profiles: &profiles,
                scope: ProfileScope::Global,
                selected_app: None,
                selected_setting: None,
                effective: None,
                selected_adapter_id: Some(0x600),
                picker_rows: &[],
                mock: false,
            }),
        ),
        (
            "Video & Unlocks",
            video_unlocks_page(&[], Some("failed"), false),
        ),
        (
            "Tuning",
            tuning_page(
                None,
                None,
                Some("state failed"),
                Some("limits failed"),
                false,
            ),
        ),
        (
            "Task Manager",
            task_manager_page(Some(&adapter), Some(telemetry), None, false),
        ),
        (
            "About",
            about_diagnostics_page(Some(&adapter), None, &[], Some("klog failed"), false),
        ),
        (
            "Health",
            health_page(
                &crate::driver_health::HealthInputs::healthy_mock().assess(),
                true,
            ),
        ),
        (
            "HLK",
            hlk_page(&crate::hlk_preflight::PreflightInputs::default(), true),
        ),
    ];
    for (name, page) in pages {
        for row in &page.rows {
            assert!(
                !row.accessible_label.trim().is_empty(),
                "{name}: empty row label"
            );
            assert!(
                !row.accessible_value.trim().is_empty(),
                "{name}: empty row value"
            );
            let text = row.accessible_text();
            assert!(text.contains(&row.accessible_label), "{name}: {text}");
            assert!(!row.source.accessible_label().is_empty());
            if !row.is_available() {
                assert!(
                    row.accessible_value.contains("not available"),
                    "{name}: unavailable row lacks text: {}",
                    row.accessible_value
                );
            }
        }
        for detail in &page.details {
            assert!(!detail.accessible_label.trim().is_empty());
            assert!(!detail.accessible_value.trim().is_empty());
            assert!(!detail.accessible_text().is_empty());
        }
        let accessible = page.accessible_lines(true);
        assert!(accessible[0].contains("mock fixture backend"));
        assert!(!accessible.iter().any(|line| line.trim().is_empty()));
    }
}

#[test]
fn accessible_strings_for_two_pages_match_golden_fixtures() {
    let adapter = sample_adapter();
    let system = system_info_page(&[adapter], None, true);
    assert_eq!(
        system.accessible_text(true) + "\n",
        include_str!("../../../tests/fixtures/system_info_accessible_golden.txt")
    );
    let health = health_page(
        &crate::driver_health::HealthInputs::healthy_mock().assess(),
        true,
    );
    assert_eq!(
        health.accessible_text(true) + "\n",
        include_str!("../../../tests/fixtures/driver_health_accessible_golden.txt")
    );
}
