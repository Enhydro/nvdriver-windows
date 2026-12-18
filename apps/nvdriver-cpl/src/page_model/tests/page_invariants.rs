#[test]
fn every_page_model_has_explicit_backing_and_never_substitutes_synthetic_values() {
    let adapter = sample_adapter();
    let telemetry = sample_telemetry();
    let topology = sample_topology();
    let audio = crate::display::display_audio_summary(None).ok();
    let profiles = ProfileSet::default();
    let scanout = ScanoutReport::default();
    let pages = vec![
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
            "Display / Color / HDR / VRR",
            display_page(DisplayPageInput {
                topology: Some(&topology),
                topology_error: None,
                display_audio: audio.as_ref(),
                display_status: None,
                display_modes: None,
                display_modes_pending: false,
                selected_mode_index: 0,
                apply_status: "",
                seconds_remaining: None,
                mock: false,
            }),
        ),
        ("Scanout Status", scanout_page(Some(&scanout), false)),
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
            "Video & Unlocked Features",
            video_unlocks_page(&["feature mask: 15".to_owned()], None, false),
        ),
        (
            "Tuning (read-only)",
            tuning_page(
                Some(TuningState::default()),
                Some(TuningLimits::default()),
                None,
                None,
                false,
            ),
        ),
        (
            "Task Manager (WDDM)",
            task_manager_page(Some(&adapter), Some(telemetry), None, false),
        ),
        (
            "About & Diagnostics",
            about_diagnostics_page(Some(&adapter), None, &["line".to_owned()], None, false),
        ),
    ];
    for (title, page) in pages {
        assert_eq!(page.title, title);
        assert!(page.is_honest_backing(), "{title} has unbacked rows");
        assert!(
            !page
                .render_lines(false)
                .iter()
                .any(|line| line.contains("synthetic_offline_model")
                    || line.contains("offline_model_profile valid")),
            "{title} leaked synthetic model output"
        );
    }
}

#[test]
fn system_info_rows_follow_adapter_query_fields_and_mark_missing_values() {
    let page = system_info_page(&[sample_adapter()], None, false);
    assert_eq!(
        page.row("PCI").map(|row| row.text()),
        Some("PCI: 0000:06:00".to_owned())
    );
    assert!(page
        .row("CUDA UVA range (reported)")
        .is_some_and(|row| row.is_available()));
    let page = system_info_page(&[empty_adapter()], None, false);
    assert!(page
        .row("PCI")
        .is_some_and(|row| row.text().contains("not available")));
    assert!(page
        .row("VRAM total")
        .is_some_and(|row| row.text().contains("not available")));
    let page = system_info_page(&[], Some("NvAdmin open failed"), false);
    let lines = page.render_lines(false);
    assert!(lines
        .iter()
        .any(|line| line.contains("not available") && line.contains("NvAdmin open failed")));
}

#[test]
fn telemetry_unavailable_lists_every_field_as_not_available_with_reason() {
    let page = telemetry_page(None, Some("KMD_NVML_GET_TELEMETRY rejected"), false);
    assert!(page.is_honest_backing());
    assert!(page.unavailable_rows().count() >= 10);
    let lines = page.render_lines(false);
    assert!(lines.iter().any(|line| {
        line.contains("Temperature: not available")
            && line.contains("KMD_NVML_GET_TELEMETRY rejected")
    }));
    let page = telemetry_page(Some(sample_telemetry()), None, false);
    assert_eq!(
        page.row("Temperature").map(|row| row.text()),
        Some("Temperature: 45 C".to_owned())
    );
    assert_eq!(
        page.row("GPU utilization").map(|row| row.text()),
        Some("GPU utilization: 12%".to_owned())
    );
}

#[test]
fn gpu_status_keeps_adapter_data_when_telemetry_is_unavailable() {
    let adapter = sample_adapter();
    let page = gpu_status_page(Some(&adapter), None, Some("telemetry query failed"), false);
    assert!(page.is_honest_backing());
    assert_eq!(
        page.row("GPU").map(|row| row.text()),
        Some("GPU: RTX host test".to_owned())
    );
    let temp = page
        .row("Temperature")
        .map(|row| row.text())
        .unwrap_or_default();
    assert!(temp.contains("not available"));
    assert!(!temp.contains("45"));
    let lines = page.render_lines(false);
    assert!(!lines
        .iter()
        .any(|line| line.contains("Ampere (model input only)")));
    assert!(!lines.iter().any(|line| line.contains("Synthetic VRAM")));
    assert!(lines
        .iter()
        .any(|line| line.contains("Power lifecycle model scenario: not available")));
}
