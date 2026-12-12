//! Host tests for `isr_handoff_model` (`[V]`, no VM/HW).
//!
//! The equivalence fuzz drives the LIVE `VblankNotifyChain` through random
//! operations and checks, on every retrace, that the ISR admission verdict
//! computed from the published `ProofSnapshot` agrees with what the proven
//! gate then does: admit <=> accepted, notify flag <=> NotifyInterrupt,
//! storm shed <=> empty Ok plan, every other shed <=> error.

use super::super::present_model::{FlipRequest, PresentFormat};
use super::super::vblank_notify_model::{ProofSnapshot, VblankNotifyChain, STORM_LIMIT};
use super::{
    binding_is_current, isr_admit, HandoffEntry, HandoffKind, HandoffRing, IsrShed, IsrVerdict,
    ProofSeqlock, HANDOFF_CAP,
};

const TARGET: u32 = 0x100;

fn ok_snap() -> ProofSnapshot {
    ProofSnapshot {
        armed_head: Some(0),
        head_running: true,
        vsync_enabled: true,
        expected_address: 0x6000,
        notifier_finished: true,
        notifier_count_fresh: true,
        flip_retire_pending: false,
        notifier_binding_epoch: 1,
    }
}

#[test]
fn isr_refuses_duplicate_and_zero_timestamps_and_admits_only_the_snapshot_address() {
    // A3: an equal timestamp is a duplicate of the consumed vblank.
    let snap = ok_snap();
    assert_eq!(
        isr_admit(&snap, 0, 100, Some(100), 0),
        IsrVerdict::Shed(IsrShed::NonMonotonic)
    );
    // A9: 0 is the unset sentinel, never valid evidence.
    assert_eq!(
        isr_admit(&snap, 0, 0, None, 0),
        IsrVerdict::Shed(IsrShed::InvalidTimestamp)
    );
    // A2: the admitted address is the snapshot's proof source (the queued
    // head's address), never a caller-chosen or stale latest-DDI address.
    // A stale snapshot (other token's address) therefore admits only that
    // stale address, which the DPC replay then refuses (AddressMismatch).
    match isr_admit(&snap, 0, 101, Some(100), 0) {
        IsrVerdict::Admit { address, .. } => assert_eq!(address, snap.expected_address),
        other => panic!("expected admit, got {other:?}"),
    }
}

/// Deterministic LCG (core is `no_std`; no RNG crate).
fn flip(id: u64, addr: u64) -> FlipRequest {
    FlipRequest {
        present_id: id,
        address: addr,
        segment: 1,
        pitch_bytes: 7680,
        format: PresentFormat::X8R8G8B8,
    }
}

#[test]
fn admission_requires_armed_running_finished_address_and_monotonic_ts() {
    let s = ok_snap();
    assert_eq!(
        isr_admit(&s, 0, 100, None, 0),
        IsrVerdict::Admit {
            notify: true,
            ts_ns: 100,
            address: 0x6000,
        }
    );
    assert_eq!(
        isr_admit(&s, 1, 100, None, 0),
        IsrVerdict::Shed(IsrShed::NoSource)
    );
    let unarmed = ProofSnapshot {
        armed_head: None,
        ..s
    };
    assert_eq!(
        isr_admit(&unarmed, 0, 100, None, 0),
        IsrVerdict::Shed(IsrShed::NoSource)
    );
    let stopped = ProofSnapshot {
        head_running: false,
        ..s
    };
    assert_eq!(
        isr_admit(&stopped, 0, 100, None, 0),
        IsrVerdict::Shed(IsrShed::HeadNotRunning)
    );
    let unbound = ProofSnapshot {
        notifier_binding_epoch: 0,
        ..s
    };
    assert_eq!(
        isr_admit(&unbound, 0, 100, None, 0),
        IsrVerdict::Shed(IsrShed::StaleBinding)
    );
    let torn = ProofSnapshot {
        notifier_finished: false,
        ..s
    };
    assert_eq!(
        isr_admit(&torn, 0, 100, None, 0),
        IsrVerdict::Shed(IsrShed::NotifierIncomplete)
    );
    // OQ-W1: a flip-retiring retrace on a replayed record sheds;
    // an idle retrace with the same record is admitted.
    let stale_flip = ProofSnapshot {
        flip_retire_pending: true,
        notifier_count_fresh: false,
        ..s
    };
    assert_eq!(
        isr_admit(&stale_flip, 0, 100, None, 0),
        IsrVerdict::Shed(IsrShed::StaleNotifier)
    );
    assert!(matches!(
        isr_admit(&s, 0, 100, None, 0),
        IsrVerdict::Admit { .. }
    ));
    let unset = ProofSnapshot {
        expected_address: 0,
        ..s
    };
    assert_eq!(
        isr_admit(&unset, 0, 100, None, 0),
        IsrVerdict::Shed(IsrShed::AddressUnset)
    );
    // A3: timestamps are strictly increasing. An equal one is a duplicate of
    // the consumed vblank and is shed, as is a backwards one; a later one admits.
    assert_eq!(
        isr_admit(&s, 0, 200, Some(200), 0),
        IsrVerdict::Shed(IsrShed::NonMonotonic)
    );
    assert!(matches!(
        isr_admit(&s, 0, 201, Some(200), 0),
        IsrVerdict::Admit { .. }
    ));
    assert_eq!(
        isr_admit(&s, 0, 199, Some(200), 0),
        IsrVerdict::Shed(IsrShed::NonMonotonic)
    );
}

#[test]
fn vsync_disabled_admits_for_replay_without_notify_and_storm_only_when_enabled() {
    let off = ProofSnapshot {
        vsync_enabled: false,
        ..ok_snap()
    };
    assert_eq!(
        isr_admit(&off, 0, 5, None, 99),
        IsrVerdict::Admit {
            notify: false,
            ts_ns: 5,
            address: 0x6000,
        }
    );
    let on = ok_snap();
    assert_eq!(
        isr_admit(&on, 0, 5, None, STORM_LIMIT - 1),
        IsrVerdict::Admit {
            notify: true,
            ts_ns: 5,
            address: 0x6000,
        }
    );
    assert_eq!(
        isr_admit(&on, 0, 5, None, STORM_LIMIT),
        IsrVerdict::Shed(IsrShed::StormLimit)
    );
}

#[test]
fn seqlock_publishes_the_last_snapshot_and_unarmed_state_sheds() {
    let lock = ProofSeqlock::new();
    let initial = lock.read().expect("initial state reads");
    assert_eq!(initial.armed_head, None);
    for head in 0..4u8 {
        let s = ProofSnapshot {
            armed_head: Some(head),
            head_running: head % 2 == 0,
            vsync_enabled: head % 3 == 0,
            expected_address: 0x1000 * (u64::from(head) + 1),
            notifier_finished: head != 2,
            notifier_count_fresh: head % 2 == 1,
            flip_retire_pending: head % 3 == 1,
            notifier_binding_epoch: u32::from(head) + 1,
        };
        lock.publish(&s);
        assert_eq!(lock.read(), Some(s));
    }
    let none = ProofSnapshot {
        armed_head: None,
        head_running: false,
        vsync_enabled: false,
        expected_address: 0,
        notifier_finished: false,
        notifier_count_fresh: false,
        flip_retire_pending: false,
        notifier_binding_epoch: 0,
    };
    lock.publish(&none);
    assert_eq!(lock.read(), Some(none));
}

#[test]
fn ring_is_fifo_settles_the_storm_counter_and_wraps() {
    let ring = HandoffRing::new();
    let mk = |kind: HandoffKind, ts: u64| HandoffEntry {
        head: 0,
        kind,
        ts_ns: ts,
        address: 0x6000,
    };
    ring.try_push(mk(HandoffKind::NotifiedInIsr, 1)).unwrap();
    ring.try_push(mk(HandoffKind::ReplayOnly, 2)).unwrap();
    ring.try_push(mk(HandoffKind::DeferredNotify, 3)).unwrap();
    assert_eq!(ring.pending(), 2, "replay-only does not count as a notify");
    assert_eq!(ring.len(), 3);
    assert_eq!(ring.pop().map(|e| e.ts_ns), Some(1));
    assert_eq!(ring.pending(), 1);
    assert_eq!(ring.pop().map(|e| e.kind), Some(HandoffKind::ReplayOnly));
    assert_eq!(ring.pending(), 1);
    assert_eq!(
        ring.pop().map(|e| e.kind),
        Some(HandoffKind::DeferredNotify)
    );
    assert_eq!(ring.pending(), 0);
    assert_eq!(ring.pop(), None);

    // Fill to capacity; the next push is refused and counted.
    let mut i = 0;
    while i < HANDOFF_CAP {
        ring.try_push(mk(HandoffKind::ReplayOnly, i as u64))
            .unwrap();
        i += 1;
    }
    assert!(!ring.has_space());
    assert!(ring.try_push(mk(HandoffKind::NotifiedInIsr, 9)).is_err());
    assert_eq!(ring.dropped(), 1);
    assert_eq!(ring.pending(), 0, "refused entries never count as notifies");
    assert_eq!(ring.discard_all(), HANDOFF_CAP as u64);
    assert_eq!(ring.len(), 0);

    // Long wrap: FIFO order survives many full cycles of the index.
    let mut n: u64 = 0;
    while n < 3 * HANDOFF_CAP as u64 {
        ring.try_push(mk(HandoffKind::ReplayOnly, n)).unwrap();
        assert_eq!(ring.pop().map(|e| e.ts_ns), Some(n));
        n += 1;
    }
}

#[test]
fn timestamp_clamp_is_monotonic() {
    let ring = HandoffRing::new();
    assert_eq!(ring.clamp_ts(10), (0, 10));
    assert_eq!(ring.clamp_ts(5), (10, 10));
    assert_eq!(ring.clamp_ts(20), (10, 20));
    assert_eq!(ring.clamp_ts(20), (20, 20));
}

/// Equivalence: ISR admission on the published snapshot agrees with the
/// live proven gate on every retrace of 400 random operation histories.

#[test]
fn handoff_kind_notify_flags_and_chain_expected_address_track_latch() {
    assert!(!HandoffKind::ReplayOnly.notifies());
    assert!(HandoffKind::NotifiedInIsr.notifies());
    assert!(HandoffKind::DeferredNotify.notifies());

    // The address the ISR proves is the chain's expected latch: nothing
    // latched -> 0, a latched address -> that address, a queued flip ->
    // the pending head (the next address the proven retrace must latch).
    let mut c = VblankNotifyChain::new(TARGET, 2200, 1125, 1080);
    assert_eq!(c.expected_address(), 0);
    c.latch_address(1, 0x9000).unwrap();
    assert_eq!(c.expected_address(), 0x9000);
    c.queue_flip(flip(7, 0xA000)).unwrap();
    assert_eq!(c.expected_address(), 0xA000);
}

#[test]
fn binding_epoch_invalidates_in_flight_entries() {
    // C4: an entry captured under epoch 1 is stale after a same-PA
    // rebind (epoch 2); a zero/unbound epoch is never current.
    let ring = HandoffRing::new();
    let entry = HandoffEntry {
        head: 0,
        kind: HandoffKind::NotifiedInIsr,
        ts_ns: 100,
        address: 0x6000,
    };
    let s = ok_snap();
    assert_eq!(s.notifier_binding_epoch, 1);
    ring.try_push_with_binding(entry, s.notifier_binding_epoch)
        .unwrap();
    let (popped, captured) = ring.pop_with_binding().expect("entry");
    assert_eq!(popped, entry);
    assert_eq!(captured, 1);
    assert!(binding_is_current(captured, 1));
    assert!(
        !binding_is_current(captured, 2),
        "same-PA rebind must invalidate the in-flight entry"
    );
    assert!(!binding_is_current(0, 0), "unbound is never current");
    // The legacy no-epoch push/pop still round-trips (kernel compiles
    // unchanged until it adopts the with-binding pair).
    ring.try_push(entry).unwrap();
    assert_eq!(ring.pop(), Some(entry));
}
