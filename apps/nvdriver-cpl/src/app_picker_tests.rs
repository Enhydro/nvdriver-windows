use super::*;
use crate::backend::MockBackend;

fn process(pid: u32, path: &str, title: Option<&str>) -> ProcessRecord {
    ProcessRecord {
        pid,
        exe_path: path.to_owned(),
        window_title: title.map(str::to_owned),
    }
}

#[test]
fn normalizes_paths_case_and_dedups_by_app_key_keeping_lowest_pid() {
    let profiles = ProfileSet::default();
    let rows = picker_rows(
        &[
            process(300, r"C:\Games\GAME.EXE", Some("Later window")),
            process(100, r"D:\Other\game.exe", None),
            process(200, "/opt/apps/Launcher.exe", None),
            process(201, "/opt/apps/not-an-exe", None),
            process(202, "", None),
            process(203, "/opt/apps/", None),
        ],
        &profiles,
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].pid, 100);
    assert_eq!(rows[0].app_key, "game.exe");
    assert_eq!(rows[0].display_name, "game.exe");
    assert_eq!(rows[1].pid, 200);
    assert_eq!(rows[1].app_key, "launcher.exe");
    assert_eq!(rows[1].display_name, "Launcher.exe");
    assert!(rows.iter().all(|row| !row.already_attached));
}

#[test]
fn window_title_is_shown_beside_basename_and_attachment_is_flagged() {
    let mut profiles = ProfileSet::default();
    profiles
        .set_application("game.exe", "low_latency_mode", "on")
        .unwrap();
    let rows = picker_rows(
        &[
            process(4242, r"C:\Games\Game.EXE", Some("  Example Game  ")),
            process(4243, r"C:\Games\Game.EXE", Some("Duplicate")),
            process(7, "/opt/tool.exe", None),
        ],
        &profiles,
    );
    let game = rows.iter().find(|row| row.app_key == "game.exe").unwrap();
    assert_eq!(game.pid, 4242);
    assert_eq!(game.display_name, "Game.EXE (Example Game)");
    assert!(game.already_attached);
    let tool = rows.iter().find(|row| row.app_key == "tool.exe").unwrap();
    assert_eq!(tool.display_name, "tool.exe");
    assert!(!tool.already_attached);
}

#[test]
fn attach_is_noop_for_duplicate_and_round_trips_effective_profile() {
    let mut profiles = ProfileSet::default();
    profiles.set_global("low_latency_mode", "off").unwrap();
    let row = PickerRow {
        pid: 4242,
        app_key: "GAME.EXE".to_owned(),
        display_name: "Game.EXE".to_owned(),
        already_attached: false,
    };
    let key = attach_process(&mut profiles, &row).unwrap();
    assert_eq!(key, "game.exe");
    assert!(profiles.applications.contains_key("game.exe"));

    profiles
        .set_application("game.exe", "low_latency_mode", "ultra")
        .unwrap();
    let (app, resolved) = profiles.resolve_effective("C:\\Games\\Game.EXE").unwrap();
    assert_eq!(app, "game.exe");
    assert_eq!(resolved["low_latency_mode"].value, "ultra");
    assert_eq!(
        resolved["low_latency_mode"].origin,
        crate::profiles::SettingOrigin::Application
    );

    let before = profiles.clone();
    let again = attach_process(&mut profiles, &row).unwrap();
    assert_eq!(again, "game.exe");
    assert_eq!(profiles, before, "duplicate attach must not clear settings");
}

#[test]
fn attach_rejects_non_executable_rows() {
    let mut profiles = ProfileSet::default();
    let row = PickerRow {
        pid: 1,
        app_key: "not-an-exe".to_owned(),
        display_name: "x".to_owned(),
        already_attached: false,
    };
    assert!(attach_process(&mut profiles, &row).is_err());
    assert!(profiles.applications.is_empty());
}

#[test]
fn process_source_defaults_unavailable_and_mock_returns_fixture_rows() {
    struct Unavailable;
    impl ProcessSource for Unavailable {}
    let mut unavailable = Unavailable;
    assert!(unavailable
        .list_processes()
        .unwrap_err()
        .0
        .contains("process enumeration unavailable"));

    let mut backend = MockBackend::default();
    let processes = backend.list_processes().unwrap();
    assert_eq!(processes.len(), mock_processes().len());
    let dynamic: &mut dyn GpuControlBackend = &mut backend;
    assert_eq!(dynamic.list_processes().unwrap().len(), 6);
    let rows = picker_rows(&mock_processes(), &ProfileSet::default());
    assert_eq!(
        rows.iter()
            .map(|row| row.app_key.as_str())
            .collect::<Vec<_>>(),
        vec!["examplegame.exe", "launcher.exe", "notepad.exe"]
    );
    assert_eq!(rows[0].pid, 4242);
    assert_eq!(rows[0].display_name, "ExampleGame.EXE (Example Game)");
}

#[test]
fn picker_does_not_claim_driver_apply_or_registry_write() {
    let source = include_str!("app_picker.rs");
    assert!(!source.contains("std::process::Command"));
    assert!(!source.contains("reg.exe"));
    assert!(!source.contains("RegSetValue"));
    assert!(!source.contains("UserGpuPreferences"));
}
