use super::*;
use crate::backend::{AdapterInfo, Telemetry};
use crate::backend::{CudaUvaRange, PciLocation, TuningLimits, TuningState};
use crate::diagnostics::ScanoutReport;
use crate::display::DisplaySource;
use crate::display::DisplayTopology;
use crate::profiles::ProfileSet;
use nv_win_core::gpu::telemetry::GpuTelemetrySnapshot;

fn sample_adapter() -> AdapterInfo {
    AdapterInfo {
        adapter_id: 0x600,
        name: "RTX host test".to_owned(),
        branch: "test-branch".to_owned(),
        driver_version: 62147,
        vram_total_mb: Some(8192),
        vram_free_mb: Some(7000),
        pci_location: Some(PciLocation {
            domain: 0,
            bus: 6,
            device: 0,
        }),
        rebar_state: Some(1),
        tcc_mode_state: Some(1),
        power_state: Some(1),
        nvenc_sessions_max: Some(65535),
        feature_mask: Some(0x0f),
        wddm_caps_mask: Some(1),
        cuda_api_version: Some(12_080),
        cuda_uva_range: Some(CudaUvaRange {
            va_start: 0x1000,
            va_end: 0x2000,
        }),
        p2p_caps_mask: Some(0x33),
    }
}

fn empty_adapter() -> AdapterInfo {
    AdapterInfo {
        adapter_id: 1,
        name: "adapter".to_owned(),
        branch: "branch".to_owned(),
        driver_version: 1,
        vram_total_mb: None,
        vram_free_mb: None,
        pci_location: None,
        rebar_state: None,
        tcc_mode_state: None,
        power_state: None,
        nvenc_sessions_max: None,
        feature_mask: None,
        wddm_caps_mask: None,
        cuda_api_version: None,
        cuda_uva_range: None,
        p2p_caps_mask: None,
    }
}

fn sample_telemetry() -> Telemetry {
    Telemetry {
        temp_c: Some(45),
        power_mw: Some(100_000),
        power_limit_mw: Some(220_000),
        fan_pct: Some(40),
        sm_clock_mhz: Some(1_900),
        mem_clock_mhz: Some(7_000),
        vram_used_mb: Some(512),
        vram_total_mb: Some(8192),
        pstate: Some(0),
        gpu_util_pct: Some(12),
        mem_util_pct: Some(13),
        enc_util_pct: Some(0),
        dec_util_pct: Some(0),
        nvenc_sessions_max: Some(65535),
        pcie_gen: Some(4),
        pcie_width: Some(16),
        ecc_errors: Some(0),
    }
}

fn sample_topology() -> DisplayTopology {
    DisplayTopology {
        sources: vec![DisplaySource {
            source_id: 1,
            target_id: 2,
            name: "panel".to_owned(),
            active: true,
            mode: crate::display::DisplayMode {
                width: 1920,
                height: 1080,
                refresh_num: 60,
                refresh_den: 1,
                format: crate::display::PixelFormat::Rgb8,
            },
            hdr_enabled: false,
            vrr_enabled: false,
            advanced_color_supported: Some(true),
            advanced_color_enabled: Some(false),
            wide_color_enforced: Some(false),
            bits_per_color_channel: Some(8),
        }],
    }
}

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
        include_str!("../../tests/fixtures/system_info_accessible_golden.txt")
    );
    let health = health_page(
        &crate::driver_health::HealthInputs::healthy_mock().assess(),
        true,
    );
    assert_eq!(
        health.accessible_text(true) + "\n",
        include_str!("../../tests/fixtures/driver_health_accessible_golden.txt")
    );
}
