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
