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
