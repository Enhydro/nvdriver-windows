use super::*;

#[test]
fn mock_backend_enumerates_and_reads_telemetry() {
    let mut backend = MockBackend::default();
    let adapters = backend.enumerate_adapters().unwrap();
    assert_eq!(adapters.len(), 1);
    assert_eq!(adapters[0].adapter_id, 0x0600);
    assert_eq!(adapters[0].pci_location.unwrap().bus, 6);
    assert_eq!(adapters[0].rebar_state, Some(1));
    assert_eq!(adapters[0].tcc_mode_state, Some(1));
    assert_eq!(adapters[0].power_state, Some(1));
    assert_eq!(adapters[0].nvenc_sessions_max, Some(u16::MAX as u32));
    assert_eq!(adapters[0].feature_mask, Some(0x0f));
    assert_eq!(adapters[0].wddm_caps_mask, Some(1));
    assert_eq!(adapters[0].cuda_api_version, Some(12_080));
    assert_eq!(adapters[0].p2p_caps_mask, Some(0x33));
    assert_eq!(backend.telemetry(0x0600).unwrap().temp_c, Some(42));
    assert!(backend.telemetry(9).is_err());
    let unlocks = backend.unlock_status(0x0600).unwrap();
    assert!(unlocks
        .iter()
        .any(|line| line.contains("P2P raw capability mask")));
    assert!(unlocks
        .iter()
        .any(|line| line.contains("CUDA API version: 12080")));
}

#[test]
fn mock_unlock_status_unknown_adapter_is_error_not_panic() {
    let mut backend = MockBackend::default();
    assert_eq!(
        backend.unlock_status(9),
        Err(BackendError("unknown adapter id 0x9".to_owned()))
    );
    assert!(backend.unlock_status(0x0600).is_ok());
}

#[test]
fn mock_tuning_write_is_scoped_to_adapter() {
    let mut backend = MockBackend::default();
    let next = TuningState {
        fan_pct: 40,
        ..backend.tuning_state(0x0600).unwrap()
    };
    backend.set_tuning(0x0600, next).unwrap();
    assert_eq!(backend.tuning_state(0x0600).unwrap().fan_pct, 40);
}
