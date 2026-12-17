//! Deterministic seeded fuzz for the pure frame-latency / waitable-slot
//! accountant (`nv_win_core::gpu::display::frame_latency_model`).
//! Evidence `[V]` offline only: fixed seeds, public API, no hardware,
//! no external crates.
//!
//! Invariants asserted after every operation:
//! - no panic on any random sequence of set/wait/present/completion/drain;
//! - `submitted == completed + failed_frames + retired_frames + active`
//!   after every operation, derived without overflow;
//! - permits equal `max_latency - active_in_flight - reserved` (saturating)
//!   while not failed;
//! - a terminal failure zeroes permits/reservation and never signals;
//! - accepted presents and signaled waits obey the pure slot predicate;
//! - identical seeded replay yields identical observable state.

use nv_win_core::gpu::display::frame_latency_model::{
    has_waitable_object, in_flight, slot_free, FrameLatencyModel, PresentAdmission, SlotCompletion,
    WaitOutcome, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
};

struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, bound: u64) -> u64 {
        if bound == 0 {
            0
        } else {
            self.next() % bound
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Snapshot {
    max_latency: u32,
    submitted: u64,
    completed: u64,
    permits: u32,
    reserved: u32,
    failed: bool,
    failed_frames: u64,
    retired_frames: u64,
    active: u64,
    slot_free: bool,
}

fn snapshot(m: &FrameLatencyModel) -> Snapshot {
    Snapshot {
        max_latency: m.max_latency(),
        submitted: m.submitted(),
        completed: m.completed(),
        permits: m.permits(),
        reserved: m.reserved(),
        failed: m.failed(),
        failed_frames: m.failed_frames(),
        retired_frames: m.retired_frames(),
        active: m.active_in_flight(),
        slot_free: m.slot_free(),
    }
}

fn check(m: &FrameLatencyModel) {
    assert_eq!(
        in_flight(
            m.submitted(),
            m.completed() + m.failed_frames() + m.retired_frames()
        ),
        Some(m.active_in_flight())
    );
    assert_eq!(
        m.submitted(),
        m.completed() + m.failed_frames() + m.retired_frames() + m.active_in_flight(),
        "accounting identity"
    );
    assert!(m.permits() <= m.max_latency());
    if m.failed() {
        assert_eq!(m.permits(), 0);
        assert_eq!(m.reserved(), 0);
        assert_eq!(m.active_in_flight(), 0);
        assert!(!m.slot_free());
    } else {
        let active = u32::try_from(m.active_in_flight()).unwrap_or(u32::MAX);
        let committed = active.saturating_add(m.reserved());
        assert_eq!(
            m.permits(),
            m.max_latency().saturating_sub(committed),
            "permit invariant"
        );
        assert_eq!(
            m.slot_free(),
            m.active_in_flight() < u64::from(m.max_latency())
        );
        if m.failed_frames() == 0 && m.retired_frames() == 0 {
            assert_eq!(
                m.slot_free(),
                slot_free(m.submitted(), m.completed(), m.max_latency())
            );
        }
    }
}

fn run(seed: u64, ops: usize) -> Vec<Snapshot> {
    let flag = DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT;
    assert!(has_waitable_object(flag));
    let mut rng = XorShift::new(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(1));
    let mut model = match FrameLatencyModel::new(flag) {
        Ok(m) => m,
        Err(e) => panic!("new(flag) failed: {e:?}"),
    };
    let mut trace = Vec::with_capacity(ops);
    for _ in 0..ops {
        match rng.below(10) {
            0 => {
                let v = rng.below(20) as u32;
                let _ = model.set_maximum_frame_latency(v);
            }
            1 | 2 => {
                let before = snapshot(&model);
                let out = model.try_wait();
                match out {
                    WaitOutcome::Signaled => {
                        assert!(!before.failed);
                        assert!(before.permits > 0);
                    }
                    WaitOutcome::WouldBlock => {
                        assert!(!before.failed);
                        assert_eq!(before.permits, 0);
                    }
                    WaitOutcome::FailedHonest => assert!(before.failed),
                }
            }
            3 | 4 => {
                let before = snapshot(&model);
                let out = model.note_present_submitted();
                match out {
                    PresentAdmission::Accepted => {
                        assert!(!before.failed);
                        assert!(before.slot_free);
                    }
                    PresentAdmission::WouldBlock => {
                        assert!(!before.failed);
                        assert!(!before.slot_free);
                    }
                    PresentAdmission::FailedHonest => assert!(before.failed),
                }
            }
            5 | 6 => {
                let kind = match rng.below(6) {
                    0 => SlotCompletion::FailedHonest,
                    1 | 2 => SlotCompletion::RetiredWithoutPresent,
                    _ => SlotCompletion::Presented,
                };
                let before = snapshot(&model);
                let res = model.on_completion(kind);
                if before.failed || before.active == 0 {
                    assert!(res.is_err());
                } else {
                    assert!(res.is_ok());
                    if kind == SlotCompletion::RetiredWithoutPresent {
                        assert!(!model.failed());
                        assert_eq!(model.retired_frames(), before.retired_frames + 1);
                        assert_eq!(model.completed(), before.completed);
                    }
                }
            }
            7 if rng.below(8) == 0 => {
                let before = snapshot(&model);
                let n = model.drain_failed_honest();
                if before.failed {
                    assert_eq!(n, 0);
                } else {
                    assert_eq!(u64::from(n), before.active.min(u64::from(u32::MAX)));
                }
            }
            _ => {
                // Getter-only pressure: nothing may mutate.
                let before = snapshot(&model);
                let _ = (
                    model.max_latency(),
                    model.submitted(),
                    model.completed(),
                    model.permits(),
                    model.reserved(),
                    model.failed(),
                    model.failed_frames(),
                    model.retired_frames(),
                    model.active_in_flight(),
                    model.slot_free(),
                );
                assert_eq!(snapshot(&model), before);
            }
        }
        check(&model);
        trace.push(snapshot(&model));
    }
    trace
}

#[test]
fn frame_latency_random_sequences_hold_invariants() {
    for seed in 0..150u64 {
        let _ = run(seed, 250);
    }
}

#[test]
fn frame_latency_replay_is_deterministic() {
    for seed in [1u64, 7, 42, 0xdead_beef] {
        let a = run(seed, 300);
        let b = run(seed, 300);
        assert_eq!(a.len(), b.len());
        for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
            assert_eq!(
                (
                    x.max_latency,
                    x.submitted,
                    x.completed,
                    x.permits,
                    x.reserved,
                    x.failed,
                    x.failed_frames,
                    x.retired_frames,
                    x.active,
                    x.slot_free
                ),
                (
                    y.max_latency,
                    y.submitted,
                    y.completed,
                    y.permits,
                    y.reserved,
                    y.failed,
                    y.failed_frames,
                    y.retired_frames,
                    y.active,
                    y.slot_free
                ),
                "seed {seed} op {i}"
            );
        }
    }
}

#[test]
fn frame_latency_drain_is_terminal_under_any_tail() {
    for seed in 0..40u64 {
        let mut rng = XorShift::new(seed | 1);
        let mut model = FrameLatencyModel::new(0xffff_ffff).unwrap();
        let _ = model.set_maximum_frame_latency(1 + (rng.below(16) as u32));
        for _ in 0..rng.below(6) {
            let _ = model.try_wait();
            let _ = model.note_present_submitted();
        }
        let active = model.active_in_flight();
        let drained = model.drain_failed_honest();
        assert_eq!(u64::from(drained), active.min(u64::from(u32::MAX)));
        for _ in 0..16 {
            assert!(matches!(model.try_wait(), WaitOutcome::FailedHonest));
            assert!(matches!(
                model.note_present_submitted(),
                PresentAdmission::FailedHonest
            ));
            assert!(model.on_completion(SlotCompletion::Presented).is_err());
            assert_eq!(model.drain_failed_honest(), 0);
            assert!(!model.slot_free());
        }
    }
}
