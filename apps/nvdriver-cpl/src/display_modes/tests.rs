use super::*;

#[derive(Default)]
struct FakeApply {
    calls: Vec<String>,
    fail_test: bool,
    fail_apply: bool,
    fail_restore_once: bool,
}

impl DisplayModeApplyBackend for FakeApply {
    fn capture_current(&mut self, device: &str) -> Result<Vec<u8>, String> {
        self.calls.push(format!("capture:{device}"));
        Ok(vec![1, 2, 3])
    }
    fn test_mode(&mut self, _device: &str, _mode: &DisplayModeRecord) -> Result<(), String> {
        self.calls.push("test".to_owned());
        if self.fail_test {
            Err("mode rejected".to_owned())
        } else {
            Ok(())
        }
    }
    fn apply_mode(&mut self, _device: &str, _mode: &DisplayModeRecord) -> Result<(), String> {
        self.calls.push("apply".to_owned());
        if self.fail_apply {
            Err("apply failed after partial change".to_owned())
        } else {
            Ok(())
        }
    }
    fn restore(&mut self, _device: &str, snapshot: &[u8]) -> Result<(), String> {
        self.calls.push(format!("restore:{}", snapshot.len()));
        if self.fail_restore_once {
            self.fail_restore_once = false;
            Err("restore temporarily failed".to_owned())
        } else {
            Ok(())
        }
    }
}

fn apply_fixture() -> (DisplayModeCatalog, DisplayModeRecord) {
    let mode = DisplayModeRecord {
        os_mode_index: 7,
        width: 1920,
        height: 1080,
        bits_per_pixel: 32,
        refresh_hz: 120,
        orientation: 0,
    };
    let catalog = DisplayModeCatalog {
        adapters: vec![DisplayAdapterRecord {
            device_name: "DISPLAY1".to_owned(),
            description: "OS display adapter".to_owned(),
            attached: true,
            primary: true,
            monitors: vec![DisplayMonitorRecord {
                device_name: "MONITOR0".to_owned(),
                description: "OS monitor".to_owned(),
                attached: true,
                modes: vec![mode.clone()],
            }],
        }],
        errors: Vec::new(),
    };
    (catalog, mode)
}

#[test]
fn guarded_mode_change_requires_os_enumeration_and_tests_before_apply() {
    let (catalog, mode) = apply_fixture();
    let mut session = DisplayModeApplySession::default();
    let mut backend = FakeApply::default();
    let mut other = mode.clone();
    other.refresh_hz = 144;
    assert!(session
        .begin(&catalog, "DISPLAY1", &other, 10, &mut backend)
        .is_err());
    assert!(backend.calls.is_empty());
    session
        .begin(&catalog, "DISPLAY1", &mode, 10, &mut backend)
        .unwrap();
    assert_eq!(backend.calls, ["capture:DISPLAY1", "test", "apply"]);
    assert_eq!(session.seconds_remaining(20), Some(5));
    assert!(!session.poll_timeout(24, &mut backend).unwrap());
    assert!(session.poll_timeout(25, &mut backend).unwrap());
    assert_eq!(backend.calls.last().map(String::as_str), Some("restore:3"));
}

#[test]
fn test_failure_prevents_apply_and_confirmation_disarms_revert() {
    let (catalog, mode) = apply_fixture();
    let mut session = DisplayModeApplySession::default();
    let mut backend = FakeApply {
        fail_test: true,
        ..FakeApply::default()
    };
    assert!(session
        .begin(&catalog, "DISPLAY1", &mode, 10, &mut backend)
        .is_err());
    assert_eq!(backend.calls, ["capture:DISPLAY1", "test"]);
    backend.fail_test = false;
    session
        .begin(&catalog, "DISPLAY1", &mode, 10, &mut backend)
        .unwrap();
    session.confirm().unwrap();
    assert_eq!(session.seconds_remaining(11), None);
    assert!(!session.poll_timeout(100, &mut backend).unwrap());
    assert_ne!(backend.calls.last().map(String::as_str), Some("restore:3"));
}

#[test]
fn manual_revert_restores_the_captured_mode() {
    let (catalog, mode) = apply_fixture();
    let mut session = DisplayModeApplySession::default();
    let mut backend = FakeApply::default();
    session
        .begin(&catalog, "DISPLAY1", &mode, 1, &mut backend)
        .unwrap();
    session.revert(&mut backend).unwrap();
    assert_eq!(session.status, "Previous display mode restored");
    assert_eq!(backend.calls.last().map(String::as_str), Some("restore:3"));
}

#[test]
fn failed_initial_restore_keeps_snapshot_for_timeout_retry() {
    let (catalog, mode) = apply_fixture();
    let mut session = DisplayModeApplySession::default();
    let mut backend = FakeApply {
        fail_apply: true,
        fail_restore_once: true,
        ..FakeApply::default()
    };
    assert!(session
        .begin(&catalog, "DISPLAY1", &mode, 2, &mut backend)
        .is_err());
    assert_eq!(session.seconds_remaining(3), Some(14));
    assert!(session.poll_timeout(17, &mut backend).unwrap());
    assert_eq!(
        backend
            .calls
            .iter()
            .filter(|call| call.starts_with("restore:"))
            .count(),
        2
    );
}

#[test]
fn display_mode_lines_preserve_os_reported_resolution_and_hz() {
    let catalog = DisplayModeCatalog {
        adapters: vec![DisplayAdapterRecord {
            device_name: "\\.\\DISPLAY1".to_owned(),
            description: "Basic Display Adapter".to_owned(),
            attached: true,
            primary: true,
            monitors: vec![DisplayMonitorRecord {
                device_name: "MONITOR\\A".to_owned(),
                description: "Panel".to_owned(),
                attached: true,
                modes: vec![DisplayModeRecord {
                    os_mode_index: 0,
                    width: 1920,
                    height: 1080,
                    bits_per_pixel: 32,
                    refresh_hz: 59,
                    orientation: 0,
                }],
            }],
        }],
        errors: Vec::new(),
    };
    let lines = catalog.lines();
    assert!(lines
        .iter()
        .any(|line| line.contains("Basic Display Adapter")));
    assert!(lines
        .iter()
        .any(|line| line.contains("1920 x 1080 x 32 bpp @ 59 Hz")));
}

#[test]
fn empty_catalog_does_not_invent_modes() {
    assert_eq!(
        DisplayModeCatalog::default().lines(),
        vec!["Windows reported no display adapters"]
    );
}

#[test]
fn zero_refresh_is_rendered_as_unspecified_not_a_fabricated_rate() {
    let catalog = DisplayModeCatalog {
        adapters: vec![DisplayAdapterRecord {
            device_name: "DISPLAY".to_owned(),
            description: "OS device".to_owned(),
            attached: true,
            primary: false,
            monitors: vec![DisplayMonitorRecord {
                device_name: "MONITOR".to_owned(),
                description: "OS monitor".to_owned(),
                attached: true,
                modes: vec![DisplayModeRecord {
                    os_mode_index: 0,
                    width: 1280,
                    height: 720,
                    bits_per_pixel: 32,
                    refresh_hz: 0,
                    orientation: 0,
                }],
            }],
        }],
        errors: Vec::new(),
    };
    assert!(catalog
        .lines()
        .iter()
        .any(|line| line.contains("OS default/unspecified")));
}

#[test]
fn fuzz_display_catalog_labels_and_mode_fields_render_without_panics() {
    let alphabet = ['a', '界', '\n', '\0', '🖥', '\u{7f}'];
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut round = 0;
    while round < 256 {
        let mut label = String::new();
        let mut i = 0;
        while i < 12 {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            let index = (seed as usize) % alphabet.len();
            if let Some(character) = alphabet.get(index) {
                label.push(*character);
            }
            i += 1;
        }
        let catalog = DisplayModeCatalog {
            adapters: vec![DisplayAdapterRecord {
                device_name: label.clone(),
                description: label.clone(),
                attached: seed & 1 != 0,
                primary: seed & 2 != 0,
                monitors: vec![DisplayMonitorRecord {
                    device_name: label.clone(),
                    description: label,
                    attached: seed & 4 != 0,
                    modes: vec![DisplayModeRecord {
                        os_mode_index: 0,
                        width: seed as u32,
                        height: (seed >> 32) as u32,
                        bits_per_pixel: seed.rotate_left(11) as u32,
                        refresh_hz: seed.rotate_right(9) as u32,
                        orientation: seed.rotate_left(27) as u32,
                    }],
                }],
            }],
            errors: Vec::new(),
        };
        let lines = catalog.lines();
        assert!(lines.iter().any(|line| line.contains("bpp @")));
        round += 1;
    }
}
