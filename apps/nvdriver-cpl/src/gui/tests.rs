use super::*;
use crate::backend::{AdapterInfo, Telemetry};
use crate::backend::{BackendError, GpuControlBackend, MockBackend};

struct FailingBackend;

impl GpuControlBackend for FailingBackend {
    fn enumerate_adapters(&mut self) -> Result<Vec<AdapterInfo>, BackendError> {
        Err(BackendError("NvAdmin unavailable (test)".to_owned()))
    }
    fn telemetry(&mut self, _adapter_id: u32) -> Result<Telemetry, BackendError> {
        Err(BackendError(
            "KMD_NVML_GET_TELEMETRY rejected (test)".to_owned(),
        ))
    }
    fn tuning_state(&mut self, _adapter_id: u32) -> Result<TuningState, BackendError> {
        Err(BackendError(
            "live tuning state is not wired (test)".to_owned(),
        ))
    }
    fn tuning_limits(&mut self, _adapter_id: u32) -> Result<TuningLimits, BackendError> {
        Err(BackendError(
            "live tuning limits are not available (test)".to_owned(),
        ))
    }
    fn set_tuning(&mut self, _adapter_id: u32, _state: TuningState) -> Result<(), BackendError> {
        Err(BackendError("live tuning writes are disabled".to_owned()))
    }
    fn display_topology(&mut self) -> Result<crate::display::DisplayTopology, BackendError> {
        Err(BackendError(
            "Windows CCD query unavailable (test)".to_owned(),
        ))
    }
    fn scanout_paths(&mut self) -> Result<crate::win_ccd::ScanoutPaths, BackendError> {
        Err(BackendError("CCD all paths unavailable (test)".to_owned()))
    }
    fn read_klog(&mut self) -> Result<Vec<u8>, BackendError> {
        Err(BackendError(
            "read-only KMD klog query unavailable (test)".to_owned(),
        ))
    }
    fn display_backend_status(&self) -> &'static str {
        "failing test backend"
    }
    fn unlock_status(&mut self, _adapter_id: u32) -> Result<Vec<String>, BackendError> {
        Err(BackendError(
            "unlock capability query failed (test)".to_owned(),
        ))
    }
}

#[test]
fn every_navigation_page_renders_a_view() {
    let mut state = GuiState::default();
    let mut backend = MockBackend::default();
    state.refresh(&mut backend);
    for page in NavPage::ALL {
        state.page = page;
        let view = state.render_page();
        assert_eq!(view.title, page.title());
        assert!(!view.lines.is_empty());
        let model = state.page_model();
        assert!(model.is_honest_backing(), "{:?} has unbacked rows", page);
        assert!(
            view.lines[0].contains("mock fixture backend"),
            "{:?} does not label mock fixture source",
            page
        );
    }
}

#[test]
fn every_advertised_page_explicitly_reports_not_available_when_live_queries_fail() {
    let mut state = GuiState::default();
    let mut backend = FailingBackend;
    state.refresh(&mut backend);
    for page in NavPage::ALL {
        state.page = page;
        let view = state.render_page();
        let model = state.page_model();
        assert!(model.is_honest_backing(), "{:?} has unbacked rows", page);
        assert!(
            view.lines[0].contains("live read-only backend queries"),
            "{:?} missing live source banner",
            page
        );
        assert!(
            view.lines
                .iter()
                .any(|line| line.to_ascii_lowercase().contains("not available")),
            "{:?} lacks an explicit not-available state",
            page
        );
        assert!(
            !view
                .lines
                .iter()
                .any(|line| line.contains("Ampere (model input only)")
                    || line.contains("synthetic_offline_model")
                    || line.contains("Synthetic VRAM")),
            "{:?} leaked synthetic offline model values",
            page
        );
    }
}

#[test]
fn task_manager_and_about_pages_label_unsourced_runtime_fields_unknown() {
    let mut state = GuiState {
        page: NavPage::TaskManager,
        ..GuiState::default()
    };
    let taskmgr = state.render_page();
    assert!(taskmgr
        .lines
        .iter()
        .any(|line| line.contains("hardware detected: false")));
    assert!(taskmgr
        .lines
        .iter()
        .any(|line| line.contains("usage/budget: N/A")));
    assert!(taskmgr
        .lines
        .iter()
        .any(|line| line.contains("utilization: N/A")));

    state.page = NavPage::AboutDiagnostics;
    let about = state.render_page();
    assert!(about.lines.iter().any(|line| line.contains("UNKNOWN")));
}

#[test]
fn timed_out_gui_worker_rejects_late_results() {
    let slot = GuiWorkerSlot::default();
    assert!(slot.begin().is_some());
    let generation = slot
        .0
        .lock()
        .map(|state| state.generation)
        .unwrap_or_default();
    if let Ok(mut state) = slot.0.lock() {
        state.started = Some(std::time::Instant::now() - std::time::Duration::from_secs(16));
    }
    assert!(slot.expire_after(std::time::Duration::from_secs(15)));
    assert!(!slot.complete(
        generation,
        GuiWorkerResult::Failure("late worker result".to_owned())
    ));
    assert!(!slot.pending());
    assert!(matches!(slot.take(), Some(GuiWorkerResult::Failure(_))));
}

#[test]
fn display_and_gpu_status_pages_show_offline_model_sources_explicitly() {
    let mut state = GuiState::default();
    let mut backend = MockBackend::default();
    state.refresh(&mut backend);
    state.page = NavPage::Display;
    let display = state.render_page();
    assert!(display
        .lines
        .iter()
        .any(|line| line.contains("Audio diagnostics source: mock_fixture")));
    assert!(display
        .lines
        .iter()
        .any(|line| line.contains("MPO model source")));
    state.page = NavPage::GpuStatus;
    let status = state.render_page();
    assert!(status
        .lines
        .iter()
        .any(|line| line.contains("Power lifecycle model scenario")));
    assert!(status
        .lines
        .iter()
        .any(|line| line.contains("Live KMD lifecycle state: not available")));
}

#[test]
fn display_page_renders_only_supplied_os_mode_records() {
    let mut state = GuiState {
        page: NavPage::Display,
        os_display_modes: Some(crate::display_modes::DisplayModeCatalog {
            adapters: vec![crate::display_modes::DisplayAdapterRecord {
                device_name: "DISPLAY1".to_owned(),
                description: "Basic Display".to_owned(),
                attached: true,
                primary: true,
                monitors: vec![crate::display_modes::DisplayMonitorRecord {
                    device_name: "MONITOR1".to_owned(),
                    description: "Attached panel".to_owned(),
                    attached: true,
                    modes: vec![
                        crate::display_modes::DisplayModeRecord {
                            os_mode_index: 0,
                            width: 1600,
                            height: 900,
                            bits_per_pixel: 32,
                            refresh_hz: 60,
                            orientation: 0,
                        },
                        crate::display_modes::DisplayModeRecord {
                            os_mode_index: 1,
                            width: 1600,
                            height: 900,
                            bits_per_pixel: 32,
                            refresh_hz: 120,
                            orientation: 0,
                        },
                    ],
                }],
            }],
            errors: Vec::new(),
        }),
        ..GuiState::default()
    };
    let lines = state.render_page().lines;
    assert!(lines.iter().any(|line| line.contains("Basic Display")));
    assert!(lines
        .iter()
        .any(|line| line.contains("1600 x 900 x 32 bpp @ 60 Hz")));
    assert!(lines
        .iter()
        .any(|line| line.contains("no modes synthesized")));
    state.select_os_display_resolution(0).unwrap();
    state.select_os_display_refresh(1).unwrap();
    let selected = state.render_page().lines;
    assert!(selected
        .iter()
        .any(|line| line.contains("Selected: DISPLAY1 — 1600 x 900 @ 120 Hz")));
}

#[test]
fn system_info_view_shows_read_only_escape_queries() {
    let mut state = GuiState::default();
    let mut backend = MockBackend::default();
    state.refresh(&mut backend);
    let view = state.render_page();
    assert!(view
        .lines
        .iter()
        .any(|line| line.contains("PCI: 0000:06:00")));
    assert!(view
        .lines
        .iter()
        .any(|line| line.contains("REBAR raw state: 1")));
    assert!(view
        .lines
        .iter()
        .any(|line| line.contains("TCC raw state: 1")));
    assert!(view
        .lines
        .iter()
        .any(|line| line.contains("NVENC queried session limit: 65535")));
    assert!(view
        .lines
        .iter()
        .any(|line| line.contains("Feature mask: 15")));
    assert!(view.lines.iter().any(|line| line.contains("P2P caps: 51")));
    assert!(view
        .lines
        .iter()
        .any(|line| line == "CUDA UVA range (reported): 0x0000010000000000 to 0x0000700000000000"));
}

#[test]
fn profile_actions_validate_and_update_view_model() {
    let mut state = GuiState::default();
    state.set_global_profile("low_latency", "on").unwrap();
    state
        .set_app_profile("game.exe", "power", "max_performance")
        .unwrap();
    state.page = NavPage::Profiles;
    let view = state.render_page();
    assert!(view
        .lines
        .iter()
        .any(|line| line.contains("low_latency = on")));
    assert!(view.lines.iter().any(|line| line.contains("game.exe")));
    assert!(state.set_global_profile("bad key", "x").is_err());
}

#[test]
fn profile_scope_edits_are_validated_and_never_claim_live_application() {
    let mut state = GuiState::default();
    state
        .set_global_profile("power_management_mode", "optimal_power")
        .unwrap();
    state.set_global_profile("vertical_sync", "on").unwrap();
    state.select_profile_app("C:/Games/Game.exe").unwrap();
    state.toggle_profile_scope();
    state
        .set_selected_profile_value("prefer_maximum_performance")
        .unwrap();
    let app = state.selected_profile_app.as_deref().unwrap();
    assert_eq!(
        state
            .profiles
            .applications
            .get(app)
            .and_then(|values| values.get("power_management_mode"))
            .map(String::as_str),
        Some("prefer_maximum_performance")
    );
    assert!(state
        .set_selected_profile_value("unsupported-mode")
        .is_err());
    state.page = NavPage::Profiles;
    let lines = state.render_page().lines;
    assert!(lines.iter().any(|line| line.contains("SAVED APP OVERRIDE")));
    assert!(lines.iter().any(|line| line.contains("INHERITED GLOBAL")));
    assert!(lines
        .iter()
        .any(|line| line.contains("NOT AVAILABLE IN DRIVER BUILD")));
    assert!(!lines.iter().any(|line| line.contains("[APPLIED]")));
}

#[test]
fn scanout_and_adapter_refresh_preserve_identity_and_clear_stale_data() {
    let mut backend = MockBackend::default();
    let mut adapters = backend.enumerate_adapters().unwrap();
    let mut second = adapters[0].clone();
    second.adapter_id = 0x701;
    adapters.push(second);
    backend.set_adapters(adapters.clone());
    let mut state = GuiState {
        page: NavPage::ScanoutStatus,
        ..GuiState::default()
    };
    state.refresh(&mut backend);
    state.select_adapter(0x701, &mut backend).unwrap();
    adapters.reverse();
    backend.set_adapters(adapters.clone());
    state.refresh(&mut backend);
    assert_eq!(state.selected_adapter_id, Some(0x701));
    let lines = state.render_page().lines;
    assert!(lines
        .iter()
        .any(|line| line.contains("1 active, 0 inactive")));
    assert!(lines
        .iter()
        .any(|line| line.contains("0 active, 1 inactive")));

    backend.set_adapters(vec![adapters[1].clone()]);
    state.refresh(&mut backend);
    assert_eq!(state.selected_adapter_id, Some(0x600));
    backend.fail_enumeration = true;
    state.refresh(&mut backend);
    assert_eq!(state.selected_adapter_id, None);
    assert!(state.telemetry.is_none());
    assert!(state.unlocks.is_empty());
    assert!(state.scanout.as_ref().unwrap().paths.is_some());
    assert!(state.status.contains("NvAdmin unavailable"));
}

#[test]
fn adapter_and_profile_editor_actions_are_testable() {
    let mut state = GuiState::default();
    let mut backend = MockBackend::default();
    state.refresh(&mut backend);
    state.select_adapter(0x0600, &mut backend).unwrap();
    assert_eq!(state.selected_adapter_id, Some(0x0600));
    assert!(state.select_adapter(0xdead, &mut backend).is_err());
    state.select_profile_setting(1).unwrap();
    assert!(state.select_profile_setting(usize::MAX).is_err());
    state.cycle_profile_setting().unwrap();
    assert_eq!(
        state
            .profiles
            .global
            .get("low_latency_mode")
            .map(String::as_str),
        Some("on")
    );

    let path = std::env::temp_dir().join(format!("nvdriver-cpl-gui-{}.ini", std::process::id()));
    state.save_profile_file(Some(&path)).unwrap();
    state.profiles.global.clear();
    state.reload_profile_file(Some(&path)).unwrap();
    assert!(state.profiles.global.contains_key("low_latency_mode"));
    let _ = std::fs::remove_file(path);
}

#[test]
fn per_app_profile_and_diagnostics_actions_are_testable() {
    let mut state = GuiState::default();
    let mut backend = MockBackend::default();
    state.set_global_profile("vertical_sync", "on").unwrap();
    state
        .set_app_profile(r"C:\\Games\\Game.exe", "low_latency_mode", "ultra")
        .unwrap();
    state
        .select_profile_app(r"D:\\Elsewhere\\GAME.EXE")
        .unwrap();
    let (_, effective) = state.effective_selected_profile().unwrap();
    assert_eq!(
        effective["vertical_sync"].origin,
        crate::profiles::SettingOrigin::Global
    );
    assert_eq!(effective["low_latency_mode"].value, "ultra");
    assert_eq!(
        effective["low_latency_mode"].origin,
        crate::profiles::SettingOrigin::Application
    );
    state.page = NavPage::Profiles;
    assert!(state
        .render_page()
        .lines
        .iter()
        .any(|line| line.contains("application override")));

    let path =
        std::env::temp_dir().join(format!("nvdriver-cpl-gui-diag-{}.json", std::process::id()));
    let _ = std::fs::remove_file(&path);
    assert_eq!(
        state
            .export_diagnostics(
                &mut backend,
                &path,
                crate::diagnostics_export::ExistingFilePolicy::Refuse,
            )
            .unwrap(),
        path
    );
    let bundle = std::fs::read_to_string(&path).unwrap();
    assert!(bundle.contains("\"command\":\"diag\""));
    let _ = std::fs::remove_file(path);
}

#[test]
fn every_action_control_has_non_empty_accessible_label_and_value() {
    let mut state = GuiState::default();
    let mut backend = MockBackend::default();
    state.refresh(&mut backend);
    let controls = state.action_accessible_controls();
    assert!(!controls.is_empty());
    for control in &controls {
        assert!(!control.label.trim().is_empty());
        assert!(!control.value.trim().is_empty());
        let text = control.accessible_text();
        assert!(text.contains(control.label));
        assert!(text.contains(&control.value));
    }
    for page in NavPage::ALL {
        state.page = page;
        let model = state.page_model();
        let accessible = model.accessible_lines(state.mock_backend);
        assert!(accessible[0].contains("mock fixture backend"));
        assert!(model
            .rows
            .iter()
            .all(|row| !row.accessible_text().trim().is_empty()));
    }
}
