//! Tests for `child_model::hotplug` (D6) (`[A]`/`[V]` hand-built vectors).
use super::super::{answer_status, ConnectAnswer, ConnectorInput, HpdAwareness};
use super::*;

fn stamp(generation: u64, blocks: u8, tag: u64) -> EdidStamp {
    EdidStamp {
        generation,
        blocks,
        tag,
    }
}

#[test]
fn hotplug_fsm_rejects_zero_debounce_and_unstable_initial_answer() {
    assert_eq!(
        HotplugFsm::new(HpdAwareness::Interruptible, 0),
        Err(HotplugError::ZeroDebounce)
    );
    assert_eq!(
        HotplugFsm::new(HpdAwareness::AlwaysConnected, 0),
        Err(HotplugError::ZeroDebounce)
    );
    let fsm = HotplugFsm::new(HpdAwareness::Interruptible, 10).unwrap();
    assert_eq!(fsm.awareness(), HpdAwareness::Interruptible);
    assert_eq!(fsm.state(), HotplugState::Unknown);
    assert_eq!(fsm.stable_state(), HotplugState::Unknown);
    assert_eq!(fsm.edid_generation(), 0);
    assert!(!fsm.refetch_required());
    let c = fsm.connector_input(3, None).unwrap();
    assert_eq!(
        c,
        ConnectorInput {
            index: 3,
            polled: false,
            present: false,
            edid_blocks: 0,
            edid_tag: 0,
        }
    );
    assert_eq!(
        answer_status(c.polled, c.present),
        ConnectAnswer::UnknownYet
    );
}

#[test]
fn hotplug_debounce_requires_full_window_and_edge_generation() {
    let mut fsm = HotplugFsm::new(HpdAwareness::Interruptible, 100).unwrap();
    let o = fsm.observe(HpdSignal::LevelHigh, 1000).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingConnect);
    assert_eq!(fsm.stable_state(), HotplugState::Unknown);
    assert_eq!(o.transition, None);
    assert!(!o.refetch_edid);
    assert_eq!(o.edid_generation, 0);
    let o = fsm.observe(HpdSignal::LevelHigh, 1099).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingConnect);
    assert_eq!(o.transition, None);
    assert_eq!(fsm.edid_generation(), 0);
    let o = fsm.observe(HpdSignal::LevelHigh, 1100).unwrap();
    assert_eq!(o.state, HotplugState::Connected);
    assert_eq!(o.transition, Some(true));
    assert!(o.refetch_edid);
    assert_eq!(o.edid_generation, 1);
    assert_eq!(fsm.state(), HotplugState::Connected);
    assert_eq!(fsm.edid_generation(), 1);
    assert!(fsm.refetch_required());
    let o = fsm.observe(HpdSignal::LevelHigh, 5000).unwrap();
    assert_eq!(o.transition, None);
    assert_eq!(o.edid_generation, 1);
}

#[test]
fn hotplug_level_bounce_resets_debounce_window() {
    let mut fsm = HotplugFsm::new(HpdAwareness::Interruptible, 50).unwrap();
    fsm.observe(HpdSignal::LevelHigh, 0).unwrap();
    assert_eq!(fsm.state(), HotplugState::DebouncingConnect);
    let o = fsm.observe(HpdSignal::LevelLow, 25).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingDisconnect);
    assert_eq!(o.transition, None);
    assert_eq!(fsm.stable_state(), HotplugState::Unknown);
    fsm.observe(HpdSignal::LevelHigh, 30).unwrap();
    assert_eq!(fsm.state(), HotplugState::DebouncingConnect);
    let o = fsm.observe(HpdSignal::LevelHigh, 79).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingConnect);
    assert_eq!(fsm.edid_generation(), 0);
    let o = fsm.observe(HpdSignal::LevelHigh, 80).unwrap();
    assert_eq!(o.state, HotplugState::Connected);
    assert_eq!(o.transition, Some(true));
    assert_eq!(o.edid_generation, 1);
}

#[test]
fn hotplug_short_pulse_is_never_a_disconnect_and_bumps_generation() {
    let mut fsm = HotplugFsm::new(HpdAwareness::Interruptible, 100).unwrap();
    fsm.observe(HpdSignal::LevelHigh, 0).unwrap();
    let c = fsm.observe(HpdSignal::LevelHigh, 100).unwrap();
    assert_eq!(c.transition, Some(true));
    assert_eq!(fsm.edid_generation(), 1);
    let o = fsm.observe(HpdSignal::ShortPulse, 200).unwrap();
    assert_eq!(o.state, HotplugState::Connected);
    assert_eq!(o.transition, None);
    assert!(o.short_pulse);
    assert!(o.refetch_edid);
    assert_eq!(o.edid_generation, 2);
    assert!(fsm.refetch_required());
    let mut t = 200u32;
    let mut k = 0;
    while k < 20 {
        t += 60;
        let o = fsm.observe(HpdSignal::ShortPulse, t).unwrap();
        assert_eq!(o.state, HotplugState::Connected);
        assert_eq!(o.transition, None);
        k += 1;
    }
    assert_eq!(fsm.edid_generation(), 22);
    let c = fsm.connector_input(0, Some(stamp(22, 2, 0xabc))).unwrap();
    assert!(c.polled && c.present);
    assert_eq!((c.edid_blocks, c.edid_tag), (2, 0xabc));
}

#[test]
fn hotplug_disconnect_debounce_preserves_stable_answer_until_expiry() {
    let mut fsm = HotplugFsm::new(HpdAwareness::Interruptible, 100).unwrap();
    fsm.observe(HpdSignal::LevelHigh, 0).unwrap();
    fsm.observe(HpdSignal::LevelHigh, 100).unwrap();
    let generation = fsm.edid_generation();
    let o = fsm.observe(HpdSignal::LevelLow, 300).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingDisconnect);
    assert_eq!(o.transition, None);
    assert_eq!(fsm.stable_state(), HotplugState::Connected);
    let c = fsm
        .connector_input(0, Some(stamp(generation, 1, 0x55)))
        .unwrap();
    assert!(c.present, "debounce must not report early disconnect");
    assert_eq!(c.edid_blocks, 1);
    let o = fsm.observe(HpdSignal::ShortPulse, 350).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingDisconnect);
    assert_eq!(o.transition, None);
    assert!(o.short_pulse);
    assert!(o.refetch_edid);
    let gen_after_pulse = fsm.edid_generation();
    assert_eq!(gen_after_pulse, generation + 1);
    let o = fsm.observe(HpdSignal::LevelLow, 399).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingDisconnect);
    assert_eq!(o.transition, None);
    let o = fsm.observe(HpdSignal::LevelLow, 400).unwrap();
    assert_eq!(o.state, HotplugState::Disconnected);
    assert_eq!(o.transition, Some(false));
    assert!(!o.refetch_edid);
    assert_eq!(o.edid_generation, gen_after_pulse + 1);
    assert!(!fsm.refetch_required());
    let c = fsm.connector_input(0, None).unwrap();
    assert!(c.polled && !c.present);
    assert_eq!((c.edid_blocks, c.edid_tag), (0, 0));
    let gen_disconnected = fsm.edid_generation();
    let o = fsm.observe(HpdSignal::LevelLow, 900).unwrap();
    assert_eq!(o.state, HotplugState::Disconnected);
    assert_eq!(o.transition, None);
    assert_eq!(fsm.edid_generation(), gen_disconnected);
}

#[test]
fn hotplug_disconnect_cancelled_by_high_before_expiry() {
    let mut fsm = HotplugFsm::new(HpdAwareness::Interruptible, 100).unwrap();
    fsm.observe(HpdSignal::LevelHigh, 0).unwrap();
    fsm.observe(HpdSignal::LevelHigh, 100).unwrap();
    let generation = fsm.edid_generation();
    fsm.observe(HpdSignal::LevelLow, 200).unwrap();
    assert_eq!(fsm.state(), HotplugState::DebouncingDisconnect);
    let o = fsm.observe(HpdSignal::LevelHigh, 250).unwrap();
    assert_eq!(o.state, HotplugState::Connected);
    assert_eq!(o.transition, None);
    assert_eq!(o.edid_generation, generation);
    assert_eq!(fsm.stable_state(), HotplugState::Connected);
    fsm.observe(HpdSignal::LevelLow, 260).unwrap();
    let o = fsm.observe(HpdSignal::LevelLow, 359).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingDisconnect);
    let o = fsm.observe(HpdSignal::LevelLow, 360).unwrap();
    assert_eq!(o.state, HotplugState::Disconnected);
    assert_eq!(o.transition, Some(false));
}

#[test]
fn hotplug_unknown_low_settles_disconnected_without_hotplug_edge() {
    let mut fsm = HotplugFsm::new(HpdAwareness::Interruptible, 25).unwrap();
    fsm.observe(HpdSignal::LevelLow, 10).unwrap();
    assert_eq!(fsm.state(), HotplugState::DebouncingDisconnect);
    let o = fsm.observe(HpdSignal::LevelLow, 34).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingDisconnect);
    let o = fsm.observe(HpdSignal::LevelLow, 35).unwrap();
    assert_eq!(o.state, HotplugState::Disconnected);
    assert_eq!(o.transition, None);
    assert_eq!(o.edid_generation, 0);
    let c = fsm.connector_input(0, None).unwrap();
    assert!(c.polled && !c.present);
    assert_eq!(
        answer_status(c.polled, c.present),
        ConnectAnswer::Disconnected
    );
}
