use super::*;
use crate::backend::{AdapterInfo, PciLocation, Telemetry};

#[test]
fn status_view_labels_available_values_and_keeps_missing_memory_unknown() {
    let adapter = AdapterInfo {
        adapter_id: 1,
        name: "GPU mock".to_owned(),
        branch: "test".to_owned(),
        driver_version: 123,
        vram_total_mb: Some(8192),
        vram_free_mb: Some(7000),
        pci_location: Some(PciLocation {
            domain: 0,
            bus: 1,
            device: 0,
        }),
        rebar_state: None,
        tcc_mode_state: None,
        power_state: None,
        nvenc_sessions_max: None,
        feature_mask: None,
        wddm_caps_mask: None,
        cuda_api_version: None,
        cuda_uva_range: None,
        p2p_caps_mask: None,
    };
    let view = GpuStatusView::from_adapter(
        &adapter,
        Telemetry {
            temp_c: Some(43),
            gpu_util_pct: Some(17),
            vram_used_mb: Some(512),
            ..Telemetry::default()
        },
    );
    let lines = view.lines();
    assert!(lines.iter().any(|line| line.contains("Temperature: 43 C")));
    assert!(lines
        .iter()
        .any(|line| line.contains("GPU / memory / encode / decode: 17 / unavailable")));
    assert!(lines
        .iter()
        .any(|line| line.contains("Shared memory used: unavailable")));
    assert!(lines
        .iter()
        .any(|line| line.contains("Power lifecycle model scenario: Uninitialized -> Starting -> RunningD0 -> TransitioningD3 -> SleepingD3")));
    assert!(lines
        .iter()
        .any(|line| line.contains("Live KMD lifecycle state: unavailable")));
}

#[test]
fn status_view_consumes_the_shared_core_snapshot_without_inventing_shared_usage() {
    let adapter = AdapterInfo {
        adapter_id: 1,
        name: "GPU mock".to_owned(),
        branch: "test".to_owned(),
        driver_version: 123,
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
    };
    let snapshot = nv_win_core::gpu::telemetry::GpuTelemetrySnapshot {
        temperature_deci_c: Some(425),
        memory: Some(nv_win_core::gpu::telemetry::MemoryUsage {
            dedicated: Some(nv_win_core::gpu::telemetry::MemoryPoolUsage {
                capacity_bytes: 8 * 1024 * 1024,
                budget_bytes: 7 * 1024 * 1024,
                used_bytes: 1024 * 1024,
            }),
            shared: None,
        }),
        ..Default::default()
    };
    let view = GpuStatusView::from_snapshot(&adapter, &snapshot);
    assert_eq!(view.temperature_c, Some(42));
    assert_eq!(view.dedicated_memory_used_mb, Some(1));
    assert_eq!(view.shared_memory_used_mb, None);
}

#[test]
fn offline_diagnostics_are_labeled_examples_not_live_sku_values() {
    let model = offline_model_diagnostics();
    assert_eq!(model.architecture, "Ampere (model input only)");
    assert_eq!(model.ecc_state, "not queried");
    assert_eq!(model.vram_bytes, 8 * 1024 * 1024 * 1024);
    assert_eq!(model.rebar_bar1_bytes, model.vram_bytes);
    assert_eq!(model.fallback_bar1_bytes, 256 * 1024 * 1024);
    assert!(model.bar_init_step_count > 0);
}

#[test]
fn throttle_status_renders_unknown_as_unavailable_never_no() {
    use nv_win_core::gpu::thermal_monitor::{ReasonKnowledge, ThrottleReport};
    let unknown = ThrottleReport {
        sw_thermal_slowdown: ReasonKnowledge::Unknown,
        hw_thermal_slowdown: ReasonKnowledge::Unknown,
        sw_power_cap: ReasonKnowledge::Unknown,
        hw_slowdown: ReasonKnowledge::Unknown,
        idle: ReasonKnowledge::Unknown,
        policy_trip_slowdown_deci_c: None,
        policy_trip_shutdown_deci_c: None,
    };
    let line = throttle_status_line(&unknown);
    assert_eq!(line.matches("unavailable").count(), 6, "{line}");
    assert!(!line.contains("inactive"), "{line}");
    assert!(!line.split_whitespace().any(|word| word == "no"), "{line}");

    let mixed = ThrottleReport {
        sw_thermal_slowdown: ReasonKnowledge::Known(true),
        hw_thermal_slowdown: ReasonKnowledge::Known(false),
        sw_power_cap: ReasonKnowledge::Unknown,
        hw_slowdown: ReasonKnowledge::Unknown,
        idle: ReasonKnowledge::Known(false),
        policy_trip_slowdown_deci_c: Some(850),
        policy_trip_shutdown_deci_c: Some(950),
    };
    let mixed_line = throttle_status_line(&mixed);
    assert!(
        mixed_line.contains("SW thermal slowdown: active"),
        "{mixed_line}"
    );
    assert!(
        mixed_line.contains("HW thermal slowdown: inactive"),
        "{mixed_line}"
    );
    assert!(
        mixed_line.contains("SW power cap: unavailable"),
        "{mixed_line}"
    );
    assert!(
        mixed_line.contains("policy trips (POLICY, 0.1 C): slowdown=850 shutdown=950"),
        "{mixed_line}"
    );

    let model = offline_model_diagnostics();
    assert!(model.throttle_status.contains("unavailable"));
    assert!(!model.throttle_status.contains("inactive"));
    let adapter = AdapterInfo {
        adapter_id: 1,
        name: "GPU mock".to_owned(),
        branch: "test".to_owned(),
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
    };
    let view = GpuStatusView::from_adapter(&adapter, Telemetry::default());
    assert!(view.lines().iter().any(|line| {
        line == "Offline model diagnostics are not adapter data; use CLI policy/video/memory/bar-init for model-only output."
    }));
}
