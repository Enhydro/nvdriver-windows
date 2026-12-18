//! WI-7 hotplug FSM store and AlwaysConnected regression pins (C11).
//! `[A]`/`[V]` offline host pins only.

use super::common::*;
use nv_win_core::gpu::display::child_model::{
    answer_status, display_detect_verdict, ConnectAnswer, DisplayDetectVerdict, EdidStamp,
    HotplugError, HotplugFsm, HotplugState, HpdAwareness, HpdSignal, DISPLAYDETECTCONTROL_POLLALL,
    HPD_DEFAULT_DEBOUNCE_TICKS,
};

#[test]
fn wi7_always_connected_is_byte_identical_and_poll_accepts() {
    // AlwaysConnected byte-identical answers: stable connected, generation 0,
    // observe LevelLow/High/ShortPulse is a no-op (no edge, no disconnect).
    let mut fsm =
        HotplugFsm::new(HpdAwareness::AlwaysConnected, HPD_DEFAULT_DEBOUNCE_TICKS).unwrap();
    for sig in [
        HpdSignal::LevelLow,
        HpdSignal::LevelHigh,
        HpdSignal::ShortPulse,
    ] {
        let o = fsm.observe(sig, 1).unwrap();
        assert_eq!(o.state, HotplugState::Connected);
        assert_eq!(o.transition, None);
        assert_eq!(o.edid_generation, 0);
    }
    let ci = fsm.connector_input(0, None).unwrap();
    assert!(ci.polled && ci.present);
    assert_eq!(
        answer_status(ci.polled, ci.present),
        ConnectAnswer::Connected
    );
    assert_eq!(
        fsm.accept_edid(EdidStamp::empty(0)),
        Ok(EdidStamp::empty(0))
    );
    // Poll verdict accepts for AlwaysConnected (liverun1 correction kept).
    assert_eq!(
        display_detect_verdict(
            DISPLAYDETECTCONTROL_POLLALL << 24,
            HpdAwareness::AlwaysConnected
        ),
        DisplayDetectVerdict::Accept
    );
}

fn connected_interruptible_fsm() -> (HotplugFsm, EdidStamp) {
    let mut fsm = HotplugFsm::new(HpdAwareness::Interruptible, HPD_DEFAULT_DEBOUNCE_TICKS).unwrap();
    let o = fsm.observe(HpdSignal::LevelHigh, 0).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingConnect);
    assert_eq!(o.transition, None);
    let o = fsm.observe(HpdSignal::LevelHigh, 100).unwrap();
    assert_eq!(o.transition, Some(true));
    assert_eq!(o.edid_generation, 1);
    assert_eq!(
        fsm.observe(HpdSignal::LevelHigh, 101).unwrap().transition,
        None
    );
    // Stale stamp from generation 0 rejected; fresh generation 1 accepted.
    assert_eq!(
        fsm.accept_edid(EdidStamp::empty(0)),
        Err(HotplugError::StaleEdidGeneration)
    );
    let stamp1 = EdidStamp {
        generation: 1,
        blocks: 2,
        tag: 0x55,
    };
    assert_eq!(fsm.accept_edid(stamp1), Ok(stamp1));
    assert_eq!(
        fsm.connector_input(
            0,
            Some(EdidStamp {
                generation: 0,
                blocks: 1,
                tag: 0,
            })
        ),
        Err(HotplugError::StaleEdidGeneration)
    );
    let o = fsm.observe(HpdSignal::ShortPulse, 102).unwrap();
    assert_eq!(o.edid_generation, 2);
    assert!(o.refetch_edid);
    (fsm, stamp1)
}

#[test]
fn wi7_interruptible_connect_debounce_and_short_pulse_generation() {
    let _ = connected_interruptible_fsm();
}

#[test]
fn wi7_interruptible_disconnect_reconnect_and_time_regression() {
    let (mut fsm, stamp1) = connected_interruptible_fsm();
    let o = fsm.observe(HpdSignal::LevelLow, 200).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingDisconnect);
    assert_eq!(o.transition, None);
    let o = fsm.observe(HpdSignal::LevelLow, 300).unwrap();
    assert_eq!(o.transition, Some(false));
    assert_eq!(o.state, HotplugState::Disconnected);
    assert_eq!(o.edid_generation, 3);
    assert!(
        !fsm.connector_input(
            0,
            Some(EdidStamp {
                generation: 3,
                blocks: 0,
                tag: 0,
            })
        )
        .unwrap()
        .present
    );
    // Reconnect bumps generation again; old gen-1 stamp stays rejected.
    assert_eq!(
        fsm.observe(HpdSignal::LevelHigh, 400).unwrap().state,
        HotplugState::DebouncingConnect
    );
    let o = fsm.observe(HpdSignal::LevelHigh, 500).unwrap();
    assert_eq!(o.transition, Some(true));
    assert_eq!(o.edid_generation, 4);
    assert_eq!(
        fsm.accept_edid(stamp1),
        Err(HotplugError::StaleEdidGeneration)
    );
    // Timestamp regression fails closed without state mutation.
    assert_eq!(
        fsm.observe(HpdSignal::LevelHigh, 100),
        Err(HotplugError::TimeWentBackwards)
    );
    assert_eq!(fsm.edid_generation(), 4);
}

#[test]
fn wi7_hotplug_store_and_seat_source_pins() {
    // Seat/store source pins: AlwaysConnected constructor, FSM only reached
    // through DisplayState methods, generation gate on QDD source, clear on
    // stable disconnect, no caps writes.
    let state = normalized_code(display_state_rs());
    assert!(state.contains("pubhotplug:HotplugFsm"));
    assert!(
        state.contains("HotplugFsm::new(HpdAwareness::AlwaysConnected,HPD_DEFAULT_DEBOUNCE_TICKS)")
    );
    assert!(state.contains("observe_hotplug("));
    assert!(state.contains("child_connected_for_query("));
    assert!(state.contains("validate_edid_stamp(self.hotplug.edid_generation(),stamp)"));
    assert!(state.contains("accept_edid(stamp)"));
    assert!(state.contains("ifoutcome.transition==Some(false)"));
    assert!(state.contains("self.edid_retained=EdidRetention::EMPTY;"));
    assert!(state.contains("self.sink_facts=SinkFacts::NONE;"));
    assert!(state.contains("self.viewport_plan=None;"));
    let dx = normalized_code(dxgk_rs());
    assert!(dx.contains("child_connected_for_query()"));
    assert!(normalized_code(display_hooks_rs()).contains("observe_hotplug("));
    assert!(dx.contains("observe_always_connected_poll("));
    assert!(dx.contains("display_detect_verdict(word,awareness)"));
    assert!(!dx.contains(".display_state.hotplug"));
    let vidpn = normalized_code(crate::source_pins::source(
        "kernel-wddm/src/dxgk/kmdod/vidpn.rs",
    ));
    assert!(!vidpn.contains(".display_state.hotplug"));
    // QueryChildRelations output stays the single AlwaysConnected child.
    let rel = normalized_code(handler_body(
        dxgk_rs(),
        "fn dxgk_ddi_query_child_relations(",
    ));
    assert!(rel.contains("buf[0x10..0x14].copy_from_slice(&1u32.to_le_bytes())"));
    assert!(rel.contains("child_model::child_uid(0)"));
}
