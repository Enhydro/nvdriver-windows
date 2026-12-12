//! Host tests for `isr_handoff_model` (`[V]`, no VM/HW).
//!
//! The equivalence fuzz drives the LIVE `VblankNotifyChain` through random
//! operations and checks, on every retrace, that the ISR admission verdict
//! computed from the published `ProofSnapshot` agrees with what the proven
//! gate then does: admit <=> accepted, notify flag <=> NotifyInterrupt,
//! storm shed <=> empty Ok plan, every other shed <=> error.

use super::super::evo_notifier::NotifierClass;
use super::super::present_model::{FlipRequest, InterruptKind, PresentFormat};
use super::super::vblank_notify_model::{
    NotifyOp, NotifyPlan, ProofSnapshot, VblankNotifyChain, STORM_LIMIT,
};
use super::{
    isr_admit, HandoffEntry, HandoffKind, HandoffRing, IsrShed, IsrVerdict, ProofSeqlock,
    HANDOFF_CAP,
};

const TARGET: u32 = 0x100;
const FINISHED: [u32; 4] = [0x8000_0000, 0, 9, 2];
const BEGUN: [u32; 4] = [0x4000_0001, 0, 9, 2];
const NOT_BEGUN: [u32; 4] = [0, 0, 1, 0];

fn ok_snap() -> ProofSnapshot {
    ProofSnapshot {
        armed_head: Some(0),
        head_running: true,
        vsync_enabled: true,
        expected_address: 0x6000,
        notifier_finished: true,
    }
}

fn has_notify(plan: &NotifyPlan) -> bool {
    let mut i = 0;
    while i < plan.len {
        if let Some(Some(NotifyOp::NotifyInterrupt { .. })) = plan.ops.get(i) {
            return true;
        }
        i += 1;
    }
    false
}

/// Deterministic LCG (core is `no_std`; no RNG crate).
struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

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
    let torn = ProofSnapshot {
        notifier_finished: false,
        ..s
    };
    assert_eq!(
        isr_admit(&torn, 0, 100, None, 0),
        IsrVerdict::Shed(IsrShed::NotifierIncomplete)
    );
    let unset = ProofSnapshot {
        expected_address: 0,
        ..s
    };
    assert_eq!(
        isr_admit(&unset, 0, 100, None, 0),
        IsrVerdict::Shed(IsrShed::AddressUnset)
    );
    // Equal timestamps are accepted; a backwards one is shed.
    assert!(matches!(
        isr_admit(&s, 0, 200, Some(200), 0),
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
fn isr_admission_matches_the_live_proven_gate_fuzz() {
    let words_set = [FINISHED, BEGUN, NOT_BEGUN];
    let mut admitted = 0u64;
    let mut admitted_no_notify = 0u64;
    let mut storm_shed = 0u64;
    let mut other_shed = 0u64;
    for seed in 0..400u64 {
        let mut rng = Lcg(seed.wrapping_mul(7919).wrapping_add(1));
        let mut chain = VblankNotifyChain::new(TARGET, 2200, 1125, 1080);
        let mut words = FINISHED;
        let mut ts: u64 = 0;
        let mut next_id: u64 = 1;
        let mut step = 0;
        while step < 300 {
            step += 1;
            // Biased mix: mostly a healthy steady state (head 0 armed,
            // running, VSYNC on, FINISHED notifier) with occasional
            // disruption, so every branch is reached in bulk.
            match rng.below(20) {
                0 => {
                    let head = if rng.below(4) == 0 { 1 } else { 0 };
                    let _ = chain.arm_head(head);
                }
                1 => {
                    let head = if rng.below(4) == 0 { 1 } else { 0 };
                    let _ = chain.set_head_running(head, rng.below(5) != 0);
                }
                2 => chain.control_interrupt(InterruptKind::CrtcVsync, rng.below(5) != 0),
                3 => {
                    let _ = chain.latch_address(1, 0x1000 * (1 + rng.below(4)));
                }
                4 => {
                    words = if rng.below(5) == 0 {
                        words_set[1 + rng.below(2) as usize]
                    } else {
                        FINISHED
                    };
                }
                5 => {
                    let addr = 0x1000 * (1 + rng.below(4));
                    let _ = chain.queue_flip(flip(next_id, addr));
                    next_id += 1;
                }
                6 | 7 => chain.note_dpc_drained(),
                8 => {
                    if rng.below(3) == 0 {
                        chain.disarm();
                    }
                }
                _ => {
                    let head = if rng.below(5) == 0 { 1 } else { 0 };
                    ts = if rng.below(16) == 0 {
                        ts.saturating_sub(rng.below(50))
                    } else {
                        ts + 1 + rng.below(40)
                    };
                    let snap = chain.proof_snapshot(NotifierClass::C67eWindow, &words);
                    if snap.expected_address == 0 {
                        // Kernel edge: nothing latched is an ISR AddressUnset shed.
                        continue;
                    }
                    let verdict = isr_admit(
                        &snap,
                        head,
                        ts,
                        chain.last_hw_ts_ns(),
                        chain.pending_notifies(),
                    );
                    let res = chain.hardware_vblank_proven_ts(
                        head,
                        snap.expected_address,
                        NotifierClass::C67eWindow,
                        &words,
                        ts,
                    );
                    match verdict {
                        IsrVerdict::Admit {
                            notify, address, ..
                        } => {
                            assert_eq!(address, snap.expected_address);
                            let plan = res.expect("ISR-admitted retrace must be accepted");
                            assert_eq!(has_notify(&plan), notify, "notify flag == VSYNC gate");
                            admitted += 1;
                            if !notify {
                                admitted_no_notify += 1;
                            }
                        }
                        IsrVerdict::Shed(IsrShed::StormLimit) => {
                            let plan = res.expect("storm shed is an empty Ok plan");
                            assert_eq!(plan.len, 0, "storm sheds emit nothing");
                            storm_shed += 1;
                        }
                        IsrVerdict::Shed(reason) => {
                            assert!(res.is_err(), "ISR shed {reason:?} but the gate accepted");
                            other_shed += 1;
                        }
                    }
                }
            }
        }
    }
    // The fuzz must actually reach every branch, not just one.
    assert!(admitted > 500, "admitted={admitted}");
    assert!(
        admitted_no_notify > 0,
        "no VSYNC-disabled admissions reached"
    );
    assert!(storm_shed > 0, "storm branch never reached");
    assert!(other_shed > 0, "shed branches never reached");
}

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
