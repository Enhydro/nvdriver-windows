//! Tests for `child_model` (`[A]` hand-built vectors via `edid.rs`, no VM/H).
use super::super::edid as edid_mod;
use super::*;

fn base_blocks(edid: &[u8]) -> (u8, u64) {
    // Derive cache inputs through the real `edid.rs` API.
    let base = edid_mod::parse_base_block(edid).unwrap();
    let n = 1 + base.extension_count;
    // Fingerprint: all bytes mixed with length (change-sensitive).
    let mut tag: u64 = n as u64;
    let mut i = 0;
    while i < edid.len() {
        tag = tag.wrapping_mul(31).wrapping_add(edid[i] as u64);
        i += 1;
    }
    (n, tag)
}

fn edid_1block() -> [u8; 128] {
    // [A] Minimal valid base block from the EDID 1.4 layout.
    let mut b = [0u8; 128];
    b[0..8].copy_from_slice(&edid_mod::EDID_HEADER_MAGIC);
    b[18] = 1;
    b[19] = 4;
    b[20] = 0xa5;
    b[126] = 0;
    let mut sum: u32 = 0;
    let mut i = 0;
    while i < 127 {
        sum = sum.wrapping_add(b[i] as u32);
        i += 1;
    }
    b[127] = (256 - (sum & 0xff)) as u8;
    b
}

fn conn(index: u8, present: bool, blocks: u8, tag: u64) -> ConnectorInput {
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
fn single_connected_child_full_plan() {
    let edid = edid_1block();
    let (blocks, tag) = base_blocks(&edid);
    assert_eq!(blocks, 1);
    let inp = inputs1(conn(0, true, blocks, tag), [None; MAX_CHILDREN], false);
    let (plan, next) = plan_discovery(&inp).unwrap();
    // Enumerate + descriptor + status + cache + signal.
    assert_eq!(plan.ops[0], Some(ChildOp::Enumerate { count: 1 }));
    assert_eq!(
        plan.ops[1],
        Some(ChildOp::ChildDescriptor {
            uid: 0x100,
            index: 0
        })
    );
    assert_eq!(
        plan.ops[2],
        Some(ChildOp::AnswerStatus {
            uid: 0x100,
            answer: ConnectAnswer::Connected
        })
    );
    assert!(next[0].unwrap().connected);
    // Descriptor math: block 0 served, offset 128 exhausts a 1-block EDID.
    let s = query_descriptor(1, true, 0, 128).unwrap();
    assert_eq!((s.block_index, s.copy_len), (0, 128));
    assert_eq!(
        query_descriptor(1, true, 128, 128),
        Err(ChildError::DescriptorExhausted)
    );
    // Partial tail: 200,100 of 256-byte (2-block) extent.
    let t = query_descriptor(2, true, 200, 100).unwrap();
    assert_eq!((t.block_index, t.block_offset, t.copy_len), (1, 72, 56));
    // 3-block extent boundaries (multi-block serving at enabling).
    let u = query_descriptor(3, true, 383, 128).unwrap();
    assert_eq!((u.block_index, u.block_offset, u.copy_len), (2, 127, 1));
    assert_eq!(
        query_descriptor(3, true, 384, 128),
        Err(ChildError::DescriptorExhausted)
    );
    let v = query_descriptor(3, true, 256, 128).unwrap();
    assert_eq!((v.block_index, v.block_offset, v.copy_len), (2, 0, 128));
    // No-EDID and disconnected paths.
    assert_eq!(query_descriptor(0, true, 0, 128), Err(ChildError::NoEdid));
    assert_eq!(
        query_descriptor(1, false, 0, 128),
        Err(ChildError::NotConnected)
    );
    assert_eq!(query_descriptor(1, true, 0, 0), Err(ChildError::BadLength));
}

#[test]
fn unknown_yet_before_first_poll() {
    let mut connectors = [None; MAX_CHILDREN];
    connectors[0] = Some(ConnectorInput {
        index: 0,
        polled: false,
        present: false,
        edid_blocks: 0,
        edid_tag: 0,
    });
    let inp = DiscoveryInputs {
        connectors,
        count: 1,
        prev: [None; MAX_CHILDREN],
        mode_active: false,
    };
    let (plan, _) = plan_discovery(&inp).unwrap();
    assert_eq!(
        plan.ops[2],
        Some(ChildOp::AnswerStatus {
            uid: 0x100,
            answer: ConnectAnswer::UnknownYet
        })
    );
    assert_eq!(answer_status(true, true), ConnectAnswer::Connected);
    assert_eq!(answer_status(true, false), ConnectAnswer::Disconnected);
}

#[test]
fn hotplug_storm_no_duplicate_signals() {
    let edid = edid_1block();
    let (blocks, tag) = base_blocks(&edid);
    // Connect: one SignalHotplug(true).
    let inp = inputs1(conn(0, true, blocks, tag), [None; MAX_CHILDREN], false);
    let (p1, next) = plan_discovery(&inp).unwrap();
    let signals1 = p1
        .ops
        .iter()
        .filter(|o| matches!(o, Some(ChildOp::SignalHotplug { .. })))
        .count();
    assert_eq!(signals1, 1);
    // Same inputs again with the returned cache: answers, no new signals.
    let inp2 = inputs1(conn(0, true, blocks, tag), next, false);
    let (p2, _) = plan_discovery(&inp2).unwrap();
    let signals2 = p2
        .ops
        .iter()
        .filter(|o| matches!(o, Some(ChildOp::SignalHotplug { .. })))
        .count();
    assert_eq!(signals2, 0);
    // Storm: alternate 10 times; exactly one signal per transition.
    let mut prev = next;
    let mut total_signals = 0;
    let mut present = false;
    let mut k = 0;
    while k < 10 {
        present = !present;
        let inp = inputs1(
            conn(0, present, if present { blocks } else { 0 }, tag),
            prev,
            false,
        );
        let (p, nx) = plan_discovery(&inp).unwrap();
        total_signals += p
            .ops
            .iter()
            .filter(|o| matches!(o, Some(ChildOp::SignalHotplug { .. })))
            .count();
        prev = nx;
        k += 1;
    }
    // 10 toggles from connected: first re-assert is a no-op, then one
    // signal per each of the 9 transitions.
    assert_eq!(total_signals, 9);
}

#[test]
fn edid_change_while_connected() {
    let edid = edid_1block();
    let (blocks, tag) = base_blocks(&edid);
    let inp = inputs1(conn(0, true, blocks, tag), [None; MAX_CHILDREN], false);
    let (_, next) = plan_discovery(&inp).unwrap();
    // Same monitor, one byte changed (new checksum + tag): invalidate + recache.
    let mut edid2 = edid;
    edid2[21] = edid2[21].wrapping_add(1);
    let mut sum: u32 = 0;
    let mut i = 0;
    while i < 127 {
        sum = sum.wrapping_add(edid2[i] as u32);
        i += 1;
    }
    edid2[127] = (256 - (sum & 0xff)) as u8;
    let (blocks2, tag2) = base_blocks(&edid2);
    assert!(tag2 != tag);
    let inp2 = inputs1(conn(0, true, blocks2, tag2), next, false);
    let (p2, _) = plan_discovery(&inp2).unwrap();
    let mut saw_invalidate = false;
    let mut saw_cache = false;
    let mut i = 0;
    while i < p2.len {
        match p2.ops[i] {
            Some(ChildOp::InvalidateCache { uid: 0x100 }) => saw_invalidate = true,
            Some(ChildOp::CacheEdid { uid: 0x100, .. }) => saw_cache = true,
            _ => {}
        }
        i += 1;
    }
    assert!(saw_invalidate);
    assert!(saw_cache);
    assert_eq!(blocks2, blocks);
}

#[test]
fn monitor_removed_during_mode_set() {
    let edid = edid_1block();
    let (blocks, tag) = base_blocks(&edid);
    let inp = inputs1(conn(0, true, blocks, tag), [None; MAX_CHILDREN], true);
    let (_, next) = plan_discovery(&inp).unwrap();
    // Removal with an active mode set: invalidate + disconnect signal + release.
    let inp2 = inputs1(conn(0, false, 0, tag), next, true);
    let (p2, next2) = plan_discovery(&inp2).unwrap();
    assert!(p2
        .ops
        .contains(&Some(ChildOp::InvalidateCache { uid: 0x100 })));
    assert!(p2.ops.contains(&Some(ChildOp::SignalHotplug {
        uid: 0x100,
        connected: false
    })));
    assert!(p2
        .ops
        .contains(&Some(ChildOp::ReleaseModeSet { uid: 0x100 })));
    assert!(!next2[0].unwrap().connected);
}

#[test]
fn two_connectors_one_connected() {
    let edid = edid_1block();
    let (blocks, tag) = base_blocks(&edid);
    let mut connectors = [None; MAX_CHILDREN];
    connectors[0] = Some(conn(0, true, blocks, tag));
    connectors[1] = Some(conn(1, false, 0, 0));
    let inp = DiscoveryInputs {
        connectors,
        count: 2,
        prev: [None; MAX_CHILDREN],
        mode_active: false,
    };
    let (plan, next) = plan_discovery(&inp).unwrap();
    assert_eq!(plan.ops[0], Some(ChildOp::Enumerate { count: 2 }));
    assert!(next[0].unwrap().connected);
    assert!(!next[1].unwrap().connected);
    // Status answers differ per connector.
    let mut saw_conn = false;
    let mut saw_disc = false;
    let mut i = 0;
    while i < plan.len {
        match plan.ops[i] {
            Some(ChildOp::AnswerStatus {
                answer: ConnectAnswer::Connected,
                ..
            }) => saw_conn = true,
            Some(ChildOp::AnswerStatus {
                answer: ConnectAnswer::Disconnected,
                ..
            }) => saw_disc = true,
            _ => {}
        }
        i += 1;
    }
    assert!(saw_conn);
    assert!(saw_disc);
}

#[test]
fn determinism_byte_identical() {
    let edid = edid_1block();
    let (blocks, tag) = base_blocks(&edid);
    let inp = inputs1(conn(0, true, blocks, tag), [None; MAX_CHILDREN], false);
    let (p1, _) = plan_discovery(&inp).unwrap();
    let (p2, _) = plan_discovery(&inp).unwrap();
    assert_eq!(p1, p2);
    let mut e1 = [0u8; 512];
    let mut e2 = [0u8; 512];
    let n1 = encode_plan(&p1, &mut e1);
    let n2 = encode_plan(&p2, &mut e2);
    assert_eq!(n1, n2);
    assert_eq!(&e1[..n1], &e2[..n2]);
}

#[test]
fn display_detect_verdict_polls_accepted_both_awarenesses() {
    // [V] Regression pin (liverun1, image 2a175985): dxgkrnl sends
    // POLLALL during init for the AlwaysConnected child and treats
    // refusal as post-start failure. Literal word pin (F5): the
    // wire word for POLLALL/target 0 is exactly 0x0200_0000 [D].
    assert_eq!(DISPLAYDETECTCONTROL_POLLALL << 24, 0x0200_0000u32);
    let poll_one = (DISPLAYDETECTCONTROL_POLLONE << 24) | 0x100;
    let poll_all = 0x0200_0000u32;
    for awareness in [HpdAwareness::AlwaysConnected, HpdAwareness::Interruptible] {
        for w in [poll_one, poll_all, 0u32, 3u32 << 24, 4u32 << 24] {
            assert_eq!(
                display_detect_verdict(w, awareness),
                DisplayDetectVerdict::Accept,
                "word {w:#x} awareness {awareness:?}"
            );
        }
        assert_eq!(
            display_detect_verdict(5u32 << 24, awareness),
            DisplayDetectVerdict::InvalidParameter
        );
        assert_eq!(
            display_detect_verdict(15u32 << 24, awareness),
            DisplayDetectVerdict::InvalidParameter
        );
    }
}

#[test]
fn answer_status_full_truth_table() {
    // [A] Doc rule: never polled -> UnknownYet (not a disconnect), even
    // when the connector reports present; polled decides the rest.
    assert_eq!(answer_status(false, false), ConnectAnswer::UnknownYet);
    assert_eq!(answer_status(false, true), ConnectAnswer::UnknownYet);
    assert_eq!(answer_status(true, true), ConnectAnswer::Connected);
    assert_eq!(answer_status(true, false), ConnectAnswer::Disconnected);
}

#[test]
fn query_descriptor_error_ordering() {
    // [A] Precedence: NotConnected > NoEdid > BadLength > exhausted.
    // Every fault present at once still yields the earliest class.
    assert_eq!(
        query_descriptor(0, false, 9999, 0),
        Err(ChildError::NotConnected)
    );
    assert_eq!(query_descriptor(0, true, 9999, 0), Err(ChildError::NoEdid));
    // Zero length beats the past-the-end offset.
    assert_eq!(
        query_descriptor(1, true, 128, 0),
        Err(ChildError::BadLength)
    );
    assert_eq!(
        query_descriptor(1, true, 128, 1),
        Err(ChildError::DescriptorExhausted)
    );
    // One byte before the end is still served (clamped to 1).
    let s = query_descriptor(1, true, 127, 1).unwrap();
    assert_eq!((s.block_index, s.block_offset, s.copy_len), (0, 127, 1));
}

#[test]
fn query_descriptor_boundary_sweep() {
    // [A] Property loop: for every offset in a 1..=4 block extent the
    // slice reconstructs the offset, never over-copies, and the first
    // past-end offset exhausts. Partial tails clamp (doc rule).
    let mut blocks = 1u8;
    while blocks <= 4 {
        let total = blocks as usize * EDID_BLOCK;
        let mut off = 0usize;
        while off < total {
            let s = query_descriptor(blocks, true, off, total).unwrap();
            assert_eq!(s.copy_len, total - off, "blocks {blocks} off {off}");
            assert_eq!(
                s.block_index as usize * EDID_BLOCK + s.block_offset as usize,
                off
            );
            assert!(s.block_offset < EDID_BLOCK as u8);
            off += 1;
        }
        assert_eq!(
            query_descriptor(blocks, true, total, 1),
            Err(ChildError::DescriptorExhausted)
        );
        // Block-boundary offsets land at block_offset 0 of the next block.
        if blocks > 1 {
            let s = query_descriptor(blocks, true, EDID_BLOCK, 1).unwrap();
            assert_eq!((s.block_index, s.block_offset), (1, 0));
        }
        blocks += 1;
    }
}

#[test]
fn display_detect_verdict_full_type_sweep() {
    // [A] Only the Type nibble (bits 24..28) decides; low/other bits are
    // ignored, both awarenesses agree, 4 accepts and 5 refuses.
    let mut ty = 0u32;
    while ty < 16 {
        let word = (ty << 24) | 0x00ff_ffff;
        let want = if ty <= DISPLAYDETECTCONTROL_DISABLEHPD {
            DisplayDetectVerdict::Accept
        } else {
            DisplayDetectVerdict::InvalidParameter
        };
        for awareness in [HpdAwareness::AlwaysConnected, HpdAwareness::Interruptible] {
            assert_eq!(
                display_detect_verdict(word, awareness),
                want,
                "ty {ty} awareness {awareness:?}"
            );
        }
        ty += 1;
    }
}

#[test]
fn plan_discovery_unknown_child_and_empty() {
    // [A] count claims a child the connector table does not have.
    let inp = DiscoveryInputs {
        connectors: [None; MAX_CHILDREN],
        count: 1,
        prev: [None; MAX_CHILDREN],
        mode_active: false,
    };
    assert_eq!(plan_discovery(&inp), Err(ChildError::UnknownChild));
    // Empty discovery still enumerates exactly once.
    let (plan, next) = plan_discovery(&DiscoveryInputs::empty()).unwrap();
    assert_eq!(plan.len, 1);
    assert_eq!(plan.ops[0], Some(ChildOp::Enumerate { count: 0 }));
    assert!(next.iter().all(|c| c.is_none()));
}

#[test]
fn plan_discovery_count_clamped_to_max_children() {
    // [A] An over-large count clamps to MAX_CHILDREN (never reads past
    // the tables); unpolled children emit descriptor+answer only.
    let mut connectors = [None; MAX_CHILDREN];
    let mut i = 0u8;
    while (i as usize) < MAX_CHILDREN {
        connectors[i as usize] = Some(ConnectorInput {
            index: i,
            polled: false,
            present: false,
            edid_blocks: 0,
            edid_tag: 0,
        });
        i += 1;
    }
    let inp = DiscoveryInputs {
        connectors,
        count: usize::MAX,
        prev: [None; MAX_CHILDREN],
        mode_active: false,
    };
    let (plan, _) = plan_discovery(&inp).unwrap();
    assert_eq!(
        plan.ops[0],
        Some(ChildOp::Enumerate {
            count: MAX_CHILDREN as u8
        })
    );
    // 1 enumerate + 2 ops per unpolled child.
    assert_eq!(plan.len, 1 + 2 * MAX_CHILDREN);
}

#[test]
fn plan_discovery_overflow_fails_closed() {
    // [A] Eight freshly-connected children need 1 + 8*4 = 33 ops, past
    // MAX_PLAN_OPS: the plan fails closed instead of truncating.
    let edid = edid_1block();
    let (blocks, tag) = base_blocks(&edid);
    let mut connectors = [None; MAX_CHILDREN];
    let mut i = 0u8;
    while (i as usize) < MAX_CHILDREN {
        connectors[i as usize] = Some(conn(i, true, blocks, tag));
        i += 1;
    }
    let inp = DiscoveryInputs {
        connectors,
        count: MAX_CHILDREN,
        prev: [None; MAX_CHILDREN],
        mode_active: false,
    };
    assert_eq!(plan_discovery(&inp), Err(ChildError::DescriptorExhausted));
}

#[test]
fn removal_without_mode_set_and_repeat_removal() {
    let edid = edid_1block();
    let (blocks, tag) = base_blocks(&edid);
    let inp = inputs1(conn(0, true, blocks, tag), [None; MAX_CHILDREN], false);
    let (_, next) = plan_discovery(&inp).unwrap();
    // Removal with no active mode set: invalidate + signal, no release.
    let inp2 = inputs1(conn(0, false, 0, tag), next, false);
    let (p2, next2) = plan_discovery(&inp2).unwrap();
    assert!(p2
        .ops
        .contains(&Some(ChildOp::InvalidateCache { uid: 0x100 })));
    assert!(p2.ops.contains(&Some(ChildOp::SignalHotplug {
        uid: 0x100,
        connected: false
    })));
    assert!(!p2
        .ops
        .contains(&Some(ChildOp::ReleaseModeSet { uid: 0x100 })));
    // Repeating the same removal signals and invalidates nothing.
    let inp3 = inputs1(conn(0, false, 0, tag), next2, true);
    let (p3, _) = plan_discovery(&inp3).unwrap();
    assert!(!p3
        .ops
        .iter()
        .any(|o| matches!(o, Some(ChildOp::SignalHotplug { .. }))));
    assert!(!p3
        .ops
        .contains(&Some(ChildOp::InvalidateCache { uid: 0x100 })));
    assert!(!p3
        .ops
        .contains(&Some(ChildOp::ReleaseModeSet { uid: 0x100 })));
}

#[test]
fn child_uid_and_plan_push_boundaries() {
    assert_eq!(child_uid(0), 0x100);
    assert_eq!(child_uid(7), 0x107);
    assert_eq!(child_uid(255), 0x1ff);
    let mut plan = ChildPlan::empty();
    let mut n = 0;
    while n < MAX_PLAN_OPS {
        plan.push(ChildOp::InvalidateCache { uid: 0x100 }).unwrap();
        n += 1;
    }
    assert_eq!(plan.len, MAX_PLAN_OPS);
    // The push past capacity fails and leaves the plan untouched.
    assert_eq!(
        plan.push(ChildOp::InvalidateCache { uid: 0x100 }),
        Err(ChildError::DescriptorExhausted)
    );
    assert_eq!(plan.len, MAX_PLAN_OPS);
}

// --- D6: hotplug FSM + EDID generation counter tests ---------------------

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
    // Interruptible never observed yet: polled=false -> UnknownYet answer.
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
    // First high starts debounce; no connect answer/transition yet.
    let o = fsm.observe(HpdSignal::LevelHigh, 1000).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingConnect);
    assert_eq!(fsm.stable_state(), HotplugState::Unknown);
    assert_eq!(o.transition, None);
    assert!(!o.refetch_edid);
    assert_eq!(o.edid_generation, 0);
    // One tick before expiry is still pending.
    let o = fsm.observe(HpdSignal::LevelHigh, 1099).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingConnect);
    assert_eq!(o.transition, None);
    assert_eq!(fsm.edid_generation(), 0);
    // Exact boundary completes: stable connect edge bumps generation once.
    let o = fsm.observe(HpdSignal::LevelHigh, 1100).unwrap();
    assert_eq!(o.state, HotplugState::Connected);
    assert_eq!(o.transition, Some(true));
    assert!(o.refetch_edid);
    assert_eq!(o.edid_generation, 1);
    assert_eq!(fsm.state(), HotplugState::Connected);
    assert_eq!(fsm.stable_state(), HotplugState::Connected);
    assert_eq!(fsm.edid_generation(), 1);
    assert!(fsm.refetch_required());
    // Subsequent high samples: connected, no duplicate edge/generation.
    let o = fsm.observe(HpdSignal::LevelHigh, 5000).unwrap();
    assert_eq!(o.transition, None);
    assert_eq!(o.edid_generation, 1);
    assert_eq!(fsm.edid_generation(), 1);
}

#[test]
fn hotplug_level_bounce_resets_debounce_window() {
    let mut fsm = HotplugFsm::new(HpdAwareness::Interruptible, 50).unwrap();
    fsm.observe(HpdSignal::LevelHigh, 0).unwrap();
    assert_eq!(fsm.state(), HotplugState::DebouncingConnect);
    // Drop low before expiry cancels the connect candidate.
    let o = fsm.observe(HpdSignal::LevelLow, 25).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingDisconnect);
    assert_eq!(o.transition, None);
    assert_eq!(fsm.stable_state(), HotplugState::Unknown);
    // Raise high again: window restarts from 30, not from 0.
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

    // Short pulse while connected: stays connected, refetch required.
    let o = fsm.observe(HpdSignal::ShortPulse, 200).unwrap();
    assert_eq!(o.state, HotplugState::Connected);
    assert_eq!(o.transition, None);
    assert!(o.short_pulse);
    assert!(o.refetch_edid);
    assert_eq!(o.edid_generation, 2);
    assert_eq!(fsm.stable_state(), HotplugState::Connected);
    assert!(fsm.refetch_required());

    // Many short pulses across many debounce windows never disconnect.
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
    assert_eq!(generation, 1);

    // Low at 300 starts debounce; stable answer remains connected.
    let o = fsm.observe(HpdSignal::LevelLow, 300).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingDisconnect);
    assert_eq!(o.transition, None);
    assert_eq!(fsm.stable_state(), HotplugState::Connected);
    let c = fsm
        .connector_input(0, Some(stamp(generation, 1, 0x55)))
        .unwrap();
    assert!(c.present, "debounce must not report early disconnect");
    assert_eq!(c.edid_blocks, 1);
    // Short pulse during disconnect debounce does not disconnect or
    // resolve the pending low.
    let o = fsm.observe(HpdSignal::ShortPulse, 350).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingDisconnect);
    assert_eq!(o.transition, None);
    assert!(o.short_pulse);
    assert!(o.refetch_edid);
    let gen_after_pulse = fsm.edid_generation();
    assert_eq!(gen_after_pulse, generation + 1);

    // Low before expiry (399) still pending even though pulse happened.
    let o = fsm.observe(HpdSignal::LevelLow, 399).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingDisconnect);
    assert_eq!(o.transition, None);
    // Expiry 400: stable disconnect edge, generation bumps, no refetch.
    let o = fsm.observe(HpdSignal::LevelLow, 400).unwrap();
    assert_eq!(o.state, HotplugState::Disconnected);
    assert_eq!(o.transition, Some(false));
    assert!(!o.refetch_edid);
    assert_eq!(o.edid_generation, gen_after_pulse + 1);
    assert!(!fsm.refetch_required());
    let c = fsm.connector_input(0, None).unwrap();
    assert!(c.polled && !c.present);
    assert_eq!((c.edid_blocks, c.edid_tag), (0, 0));
    // Repeating low on disconnected emits no new edge or generation.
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
    // High sample at 250 cancels pending disconnect, no generation bump.
    let o = fsm.observe(HpdSignal::LevelHigh, 250).unwrap();
    assert_eq!(o.state, HotplugState::Connected);
    assert_eq!(o.transition, None);
    assert_eq!(o.edid_generation, generation);
    assert_eq!(fsm.stable_state(), HotplugState::Connected);
    // Even a low sample later starts a fresh window from the new time.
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
    // Fresh generation 1 accepts only generation 1 stamps.
    assert_eq!(
        fsm.accept_edid(stamp(0, 1, 0x111)),
        Err(HotplugError::StaleEdidGeneration)
    );
    assert_eq!(fsm.accept_edid(stamp(1, 1, 0x111)), Ok(stamp(1, 1, 0x111)));
    assert!(!fsm.refetch_required());
    // Short pulse bumps to generation 2; the accepted gen-1 stamp is now
    // stale and must be rejected by both the gate and connector_input.
    fsm.observe(HpdSignal::ShortPulse, 20).unwrap();
    assert_eq!(fsm.edid_generation(), 2);
    assert_eq!(
        fsm.connector_input(0, Some(stamp(1, 1, 0x111))),
        Err(HotplugError::StaleEdidGeneration)
    );
    assert_eq!(
        validate_edid_stamp(2, stamp(1, 1, 0x111)),
        Err(HotplugError::StaleEdidGeneration)
    );
    assert_eq!(
        fsm.accept_edid(stamp(1, 1, 0x111)),
        Err(HotplugError::StaleEdidGeneration)
    );
    // New sink after disconnect/reconnect: old stamp rejected even if
    // the tag/blocks happen to match.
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
    // Earlier timestamp rejected with no state mutation.
    assert_eq!(
        fsm.observe(HpdSignal::LevelLow, 99),
        Err(HotplugError::TimeWentBackwards)
    );
    assert_eq!(fsm, before);
    assert_eq!(fsm.state(), HotplugState::DebouncingConnect);
    // Same timestamp allowed (multiple events at one tick).
    assert!(fsm.observe(HpdSignal::LevelHigh, 100).is_ok());

    // Exhaust the generation counter while connected: pulse overflow
    // fails closed, leaving state and generation intact.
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
    // Disconnect finalization also fails closed when generation is max.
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
    let edid = edid_1block();
    let (blocks, tag) = base_blocks(&edid);
    let mut fsm = HotplugFsm::new(HpdAwareness::AlwaysConnected, 100).unwrap();
    assert_eq!(fsm.awareness(), HpdAwareness::AlwaysConnected);
    assert_eq!(fsm.state(), HotplugState::Connected);
    assert_eq!(fsm.stable_state(), HotplugState::Connected);
    // AlwaysConnected ignores hotplug level/pulse: stays connected, no
    // generation bump, no refetch required, no edge.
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

    // Build ConnectorInput via the FSM (generation 0 stamp) and compare
    // with the legacy always-connected input plan byte for byte.
    let fsm_input = fsm.connector_input(0, Some(stamp(0, blocks, tag))).unwrap();
    let legacy_input = conn(0, true, blocks, tag);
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

    // Second round with the returned cache (repeat identical inputs):
    // answers only, still byte-identical, no duplicate hotplug signal.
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
    let edid = edid_1block();
    let (blocks, tag) = base_blocks(&edid);
    let mut head0 = HotplugFsm::new(HpdAwareness::Interruptible, 10).unwrap();
    let mut head1 = HotplugFsm::new(HpdAwareness::Interruptible, 10).unwrap();
    // Head 1 connects while head 0 stays unknown.
    head1.observe(HpdSignal::LevelHigh, 0).unwrap();
    let o = head1.observe(HpdSignal::LevelHigh, 10).unwrap();
    assert_eq!(o.edid_generation, 1);
    assert_eq!(head0.edid_generation(), 0);
    assert_eq!(head0.stable_state(), HotplugState::Unknown);
    // Head 0 connects later -> own generation; head 1 unaffected.
    head0.observe(HpdSignal::LevelHigh, 20).unwrap();
    head0.observe(HpdSignal::LevelHigh, 30).unwrap();
    assert_eq!(head0.edid_generation(), 1);
    assert_eq!(head1.edid_generation(), 1);
    // Disconnect head 1 only: head 0 input stays connected with its uid.
    head1.observe(HpdSignal::LevelLow, 40).unwrap();
    head1.observe(HpdSignal::LevelLow, 50).unwrap();
    assert_eq!(head1.stable_state(), HotplugState::Disconnected);
    assert_eq!(head1.edid_generation(), 2);
    assert_eq!(head0.edid_generation(), 1);
    assert_eq!(head0.stable_state(), HotplugState::Connected);
    let c0 = head0
        .connector_input(0, Some(stamp(1, blocks, tag)))
        .unwrap();
    let c1 = head1.connector_input(1, Some(stamp(2, 0, tag))).unwrap();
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
