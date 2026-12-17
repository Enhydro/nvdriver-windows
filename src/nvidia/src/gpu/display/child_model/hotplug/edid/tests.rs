//! EDID generation-counter + AlwaysConnected byte-identity tests (D6).
use super::super::{
    child_uid, encode_plan, plan_discovery, CachedChild, ChildOp, ConnectorInput, DiscoveryInputs,
    HpdAwareness, MAX_CHILDREN,
};
use super::*;

const BLOCKS: u8 = 1;
const TAG: u64 = 0xDEAD_BEEF;

fn stamp(generation: u64, blocks: u8, tag: u64) -> EdidStamp {
    EdidStamp {
        generation,
        blocks,
        tag,
    }
}

fn legacy_conn(index: u8, present: bool, blocks: u8, tag: u64) -> ConnectorInput {
    ConnectorInput {
        index,
        polled: true,
        present,
        edid_blocks: blocks,
        edid_tag: tag,
    }
}

fn inputs1(
    c: ConnectorInput,
    prev: [Option<CachedChild>; MAX_CHILDREN],
    mode: bool,
) -> DiscoveryInputs {
    let mut connectors = [None; MAX_CHILDREN];
    connectors[0] = Some(c);
    DiscoveryInputs {
        connectors,
        count: 1,
        prev,
        mode_active: mode,
    }
}

#[test]
fn edid_generation_gate_rejects_stale_sink_bytes() {
    let mut fsm = HotplugFsm::new(HpdAwareness::Interruptible, 10).unwrap();
    assert_eq!(
        validate_edid_stamp(0, stamp(1, 1, 9)),
        Err(HotplugError::StaleEdidGeneration)
    );
    let empty = EdidStamp::empty(0);
    assert_eq!(validate_edid_stamp(0, empty), Ok(empty));
    assert_eq!(
        validate_edid_stamp(2, empty),
        Err(HotplugError::StaleEdidGeneration)
    );
    fsm.observe(HpdSignal::LevelHigh, 0).unwrap();
    fsm.observe(HpdSignal::LevelHigh, 10).unwrap();
    assert_eq!(
        fsm.accept_edid(stamp(0, 1, 0x111)),
        Err(HotplugError::StaleEdidGeneration)
    );
    assert_eq!(fsm.accept_edid(stamp(1, 1, 0x111)), Ok(stamp(1, 1, 0x111)));
    assert!(!fsm.refetch_required());
    fsm.observe(HpdSignal::ShortPulse, 20).unwrap();
    assert_eq!(fsm.edid_generation(), 2);
    assert_eq!(
        fsm.connector_input(0, Some(stamp(1, 1, 0x111))),
        Err(HotplugError::StaleEdidGeneration)
    );
    assert_eq!(
        fsm.accept_edid(stamp(1, 1, 0x111)),
        Err(HotplugError::StaleEdidGeneration)
    );
    fsm.observe(HpdSignal::LevelLow, 30).unwrap();
    fsm.observe(HpdSignal::LevelLow, 40).unwrap();
    assert_eq!(fsm.stable_state(), HotplugState::Disconnected);
    assert_eq!(
        fsm.accept_edid(stamp(3, 1, 0x111)),
        Err(HotplugError::NotConnected)
    );
    fsm.observe(HpdSignal::LevelHigh, 50).unwrap();
    let o = fsm.observe(HpdSignal::LevelHigh, 60).unwrap();
    assert_eq!(o.transition, Some(true));
    assert_eq!(o.edid_generation, 4);
    assert_eq!(
        fsm.connector_input(0, Some(stamp(3, 1, 0x111))),
        Err(HotplugError::StaleEdidGeneration)
    );
    let accepted = fsm.accept_edid(stamp(4, 1, 0x111)).unwrap();
    assert_eq!(accepted.generation, 4);
    assert_eq!(
        fsm.connector_input(0, Some(accepted)).unwrap().edid_blocks,
        1
    );
}

#[test]
fn hotplug_time_backwards_and_generation_overflow_fail_closed() {
    let mut fsm = HotplugFsm::new(HpdAwareness::Interruptible, 10).unwrap();
    fsm.observe(HpdSignal::LevelHigh, 100).unwrap();
    let before = fsm;
    assert_eq!(
        fsm.observe(HpdSignal::LevelLow, 99),
        Err(HotplugError::TimeWentBackwards)
    );
    assert_eq!(fsm, before);
    assert_eq!(fsm.state(), HotplugState::DebouncingConnect);
    assert!(fsm.observe(HpdSignal::LevelHigh, 100).is_ok());
    let mut fsm = HotplugFsm::new(HpdAwareness::Interruptible, 10).unwrap();
    fsm.observe(HpdSignal::LevelHigh, 0).unwrap();
    fsm.observe(HpdSignal::LevelHigh, 10).unwrap();
    fsm.edid_generation = u64::MAX;
    let before = fsm;
    assert_eq!(
        fsm.observe(HpdSignal::ShortPulse, 20),
        Err(HotplugError::GenerationExhausted)
    );
    assert_eq!(fsm, before);
    assert_eq!(fsm.edid_generation(), u64::MAX);
    fsm.observe(HpdSignal::LevelLow, 30).unwrap();
    let pending = fsm;
    assert_eq!(
        fsm.observe(HpdSignal::LevelLow, 40),
        Err(HotplugError::GenerationExhausted)
    );
    assert_eq!(fsm, pending);
    assert_eq!(fsm.stable_state(), HotplugState::Connected);
}

#[test]
fn always_connected_fsm_matches_legacy_plan_byte_for_byte() {
    let mut fsm = HotplugFsm::new(HpdAwareness::AlwaysConnected, 100).unwrap();
    assert_eq!(fsm.awareness(), HpdAwareness::AlwaysConnected);
    assert_eq!(fsm.state(), HotplugState::Connected);
    for (signal, now) in [
        (HpdSignal::LevelLow, 0u32),
        (HpdSignal::LevelLow, 100),
        (HpdSignal::ShortPulse, 200),
        (HpdSignal::LevelHigh, 300),
    ] {
        let o = fsm.observe(signal, now).unwrap();
        assert_eq!(o.state, HotplugState::Connected);
        assert_eq!(o.transition, None);
        assert!(!o.refetch_edid);
        assert_eq!(o.edid_generation, 0);
    }
    assert_eq!(fsm.edid_generation(), 0);
    assert!(!fsm.refetch_required());
    let fsm_input = fsm.connector_input(0, Some(stamp(0, BLOCKS, TAG))).unwrap();
    let legacy_input = legacy_conn(0, true, BLOCKS, TAG);
    assert_eq!(fsm_input, legacy_input);
    let inp_fsm = inputs1(fsm_input, [None; MAX_CHILDREN], false);
    let inp_legacy = inputs1(legacy_input, [None; MAX_CHILDREN], false);
    let (p_fsm, next_fsm) = plan_discovery(&inp_fsm).unwrap();
    let (p_legacy, next_legacy) = plan_discovery(&inp_legacy).unwrap();
    assert_eq!(p_fsm, p_legacy);
    assert_eq!(next_fsm, next_legacy);
    let mut e_fsm = [0u8; 512];
    let mut e_legacy = [0u8; 512];
    let n_fsm = encode_plan(&p_fsm, &mut e_fsm);
    let n_legacy = encode_plan(&p_legacy, &mut e_legacy);
    assert_eq!(n_fsm, n_legacy);
    assert_eq!(&e_fsm[..n_fsm], &e_legacy[..n_legacy]);
    let inp_fsm2 = inputs1(fsm_input, next_fsm, false);
    let inp_legacy2 = inputs1(legacy_input, next_legacy, false);
    let (p_fsm2, _) = plan_discovery(&inp_fsm2).unwrap();
    let (p_legacy2, _) = plan_discovery(&inp_legacy2).unwrap();
    assert_eq!(p_fsm2, p_legacy2);
    assert!(!p_fsm2
        .ops
        .iter()
        .any(|o| matches!(o, Some(ChildOp::SignalHotplug { .. }))));
    let n_fsm2 = encode_plan(&p_fsm2, &mut e_fsm);
    let n_legacy2 = encode_plan(&p_legacy2, &mut e_legacy);
    assert_eq!(&e_fsm[..n_fsm2], &e_legacy[..n_legacy2]);
}

#[test]
fn multi_head_fsms_keep_independent_generations_and_plans() {
    let mut head0 = HotplugFsm::new(HpdAwareness::Interruptible, 10).unwrap();
    let mut head1 = HotplugFsm::new(HpdAwareness::Interruptible, 10).unwrap();
    head1.observe(HpdSignal::LevelHigh, 0).unwrap();
    let o = head1.observe(HpdSignal::LevelHigh, 10).unwrap();
    assert_eq!(o.edid_generation, 1);
    assert_eq!(head0.edid_generation(), 0);
    assert_eq!(head0.stable_state(), HotplugState::Unknown);
    head0.observe(HpdSignal::LevelHigh, 20).unwrap();
    head0.observe(HpdSignal::LevelHigh, 30).unwrap();
    assert_eq!(head0.edid_generation(), 1);
    assert_eq!(head1.edid_generation(), 1);
    head1.observe(HpdSignal::LevelLow, 40).unwrap();
    head1.observe(HpdSignal::LevelLow, 50).unwrap();
    assert_eq!(head1.stable_state(), HotplugState::Disconnected);
    assert_eq!(head1.edid_generation(), 2);
    assert_eq!(head0.edid_generation(), 1);
    assert_eq!(head0.stable_state(), HotplugState::Connected);
    let c0 = head0
        .connector_input(0, Some(stamp(1, BLOCKS, TAG)))
        .unwrap();
    let c1 = head1.connector_input(1, Some(stamp(2, 0, TAG))).unwrap();
    assert!(c0.present && !c1.present);
    assert_eq!(child_uid(c0.index), 0x100);
    assert_eq!(child_uid(c1.index), 0x101);
    let mut connectors = [None; MAX_CHILDREN];
    connectors[0] = Some(c0);
    connectors[1] = Some(c1);
    let inp = DiscoveryInputs {
        connectors,
        count: 2,
        prev: [None; MAX_CHILDREN],
        mode_active: false,
    };
    let (plan, _) = plan_discovery(&inp).unwrap();
    assert!(plan.ops.contains(&Some(ChildOp::SignalHotplug {
        uid: 0x100,
        connected: true
    })));
    assert!(!plan.ops.contains(&Some(ChildOp::SignalHotplug {
        uid: 0x101,
        connected: true
    })));
}
