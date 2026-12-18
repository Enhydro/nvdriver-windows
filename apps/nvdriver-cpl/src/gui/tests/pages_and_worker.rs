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
