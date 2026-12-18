#[test]
fn display_page_exposes_partial_topology_and_explicit_unavailable_sources() {
    let topology = sample_topology();
    let page = display_page(DisplayPageInput {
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
    });
    assert!(page.is_honest_backing());
    let lines = page.render_lines(false);
    assert!(lines
        .iter()
        .any(|line| line.contains("1920x1080 @ 60.000 Hz")));
    assert!(lines
        .iter()
        .any(|line| line.contains("OS display mode list: not available")));
    assert!(lines
        .iter()
        .any(|line| line.contains("Audio EDID readback: not available")));
    assert!(lines
        .iter()
        .any(|line| line.contains("MPO model source: not available")));
    let page = display_page(DisplayPageInput {
        topology: None,
        topology_error: Some("CCD query denied"),
        display_audio: None,
        display_status: None,
        display_modes: None,
        display_modes_pending: false,
        selected_mode_index: 0,
        apply_status: "",
        seconds_remaining: None,
        mock: false,
    });
    assert!(page.render_lines(false).iter().any(|line| {
        line.contains("Windows CCD display topology: not available")
            && line.contains("CCD query denied")
    }));
}

#[test]
fn scanout_page_marks_missing_ccd_paths_and_keeps_real_path_counts() {
    let page = scanout_page(None, false);
    assert!(page
        .render_lines(false)
        .iter()
        .any(|line| line.contains("CCD paths: not available")));
    let report = ScanoutReport {
        adapters: vec![sample_adapter()],
        paths: None,
        errors: vec!["CCD all paths: access denied".to_owned()],
    };
    let page = scanout_page(Some(&report), false);
    assert!(page.is_honest_backing());
    let lines = page.render_lines(false);
    assert!(lines
        .iter()
        .any(|line| line.contains("CCD paths: not available")));
    assert!(lines.iter().any(|line| line.contains("access denied")));
}

#[test]
fn tuning_page_reports_backend_errors_as_explicit_not_available() {
    let page = tuning_page(
        None,
        None,
        Some("live tuning state is not wired"),
        Some("live tuning limits are not available"),
        false,
    );
    assert!(page.is_honest_backing());
    assert_eq!(page.available_rows().count(), 0);
    let lines = page.render_lines(false);
    assert!(lines.iter().any(|line| {
        line.contains("Power limit: not available")
            && line.contains("live tuning state is not wired")
    }));
    assert!(lines.iter().any(|line| {
        line.contains("Maximum power limit: not available")
            && line.contains("live tuning limits are not available")
    }));
    assert!(lines
        .iter()
        .any(|line| line.contains("writes are disabled")));
}

#[test]
fn task_manager_page_never_renders_model_constants_as_adapter_values() {
    let page = task_manager_page(None, None, Some("telemetry unavailable"), false);
    assert!(page.is_honest_backing());
    let lines = page.render_lines(false);
    assert!(lines
        .iter()
        .any(|line| line.contains("hardware detected: false")));
    assert!(lines.iter().any(|line| line.contains("usage/budget: N/A")));
    assert!(lines.iter().any(|line| line.contains("utilization: N/A")));
    assert!(!lines.iter().any(|line| line.contains("4294967296")));
    assert!(!lines.iter().any(|line| line.contains("Engine candidate")));
    assert!(lines
        .iter()
        .any(|line| line
            .contains("Backend telemetry (separate from VidSch counters): not available")));
}

#[test]
fn about_page_marks_missing_adapter_and_klog_unknown() {
    let page = about_diagnostics_page(None, None, &[], Some("klog ioctl failed"), false);
    assert!(page.is_honest_backing());
    let lines = page.render_lines(false);
    assert!(lines.iter().any(|line| line.contains("UNKNOWN")));
    assert!(lines
        .iter()
        .any(|line| line.contains("Klog decode: not available")
            && line.contains("klog ioctl failed")));
    assert!(lines
        .iter()
        .any(|line| line.contains("Klog excerpt: not available")));
}

#[test]
fn mock_backend_pages_carry_mock_source_banner_and_mock_row_sources() {
    let adapter = sample_adapter();
    let telemetry = sample_telemetry();
    let page = telemetry_page(Some(telemetry), None, true);
    assert!(page
        .available_rows()
        .all(|row| matches!(row.source, RowSource::Mock(_))));
    assert!(page.render_lines(true)[0].contains("mock fixture backend"));
    let page = system_info_page(&[adapter], None, true);
    assert!(page
        .available_rows()
        .all(|row| matches!(row.source, RowSource::Mock(_))));
}

#[test]
fn shared_core_snapshot_fixture_has_no_effect_on_honest_page_model() {
    // Keep the shared snapshot constructor referenced so the page model
    // continues to align with the existing core telemetry model type.
    let _snapshot = GpuTelemetrySnapshot::default();
    let page = video_unlocks_page(&[], Some("unlock query failed"), false);
    assert!(page.is_honest_backing());
    assert!(page
        .render_lines(false)
        .iter()
        .any(|line| line.contains("not available") && line.contains("unlock query failed")));
}
