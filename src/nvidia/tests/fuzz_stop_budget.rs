//! Deterministic fuzz for `stop_budget_model` (`StopBudget`), evidence
//! `[V]` offline only: fixed xorshift seeds, injected tick source.
//!
//! Invariants: no panic for any tick values (including `u64::MAX` and
//! ticks behind the start), `Cleanup` proceeds iff the poller is
//! stopped, non-cleanup phases proceed iff the budget is unexpired,
//! the first blown phase is sticky, and replays are deterministic.

use nv_win_core::gpu::stop_budget_model::{
    join_timed_out, timeout_100ns_from_ms, StopBudget, StopDecision, StopPhase, STATUS_TIMEOUT_RAW,
};

struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

const PHASES: [StopPhase; 5] = [
    StopPhase::VsyncStop,
    StopPhase::PollerJoin,
    StopPhase::ChannelTeardown,
    StopPhase::GspStop,
    StopPhase::Cleanup,
];

fn run(seed: u64) -> (u64, Option<StopPhase>) {
    let mut rng = XorShift::new(seed);
    let start = match rng.next_u64() % 4 {
        0 => 0,
        1 => u64::MAX,
        _ => rng.next_u64() % 100_000,
    };
    let budget_ms = match rng.next_u64() % 4 {
        0 => 0,
        1 => u64::MAX,
        _ => rng.next_u64() % 10_000,
    };
    let mut b = StopBudget::new(start, budget_ms);
    let mut digest = 0u64;
    let mut first_blown: Option<StopPhase> = None;
    for _ in 0..64 {
        let now = match rng.next_u64() % 5 {
            0 => 0,
            1 => u64::MAX,
            2 => start.saturating_add(rng.next_u64() % 20_000),
            _ => rng.next_u64(),
        };
        if rng.next_u64().is_multiple_of(7) {
            b.set_poller_stopped(rng.next_u64() & 1 == 1);
        }
        let phase = PHASES[(rng.next_u64() % 5) as usize];
        let expired = b.expired(now);
        let stopped = b.poller_stopped();
        let d = b.decision_before(phase, now);
        let expect = match phase {
            StopPhase::Cleanup => stopped,
            _ => !expired,
        };
        assert_eq!(d == StopDecision::Proceed, expect, "seed={seed:#x}");
        if d == StopDecision::SkipTeardown && first_blown.is_none() {
            first_blown = Some(phase);
        }
        // first blown phase is sticky.
        assert_eq!(b.first_blown_phase(), first_blown, "seed={seed:#x}");
        // accounting never panics and never exceeds the budget window.
        assert!(b.remaining_ms(now) <= b.deadline_ms().saturating_sub(start).max(budget_ms));
        let _ = b.elapsed_ms(now);
        digest = digest.rotate_left(5) ^ (d as u64) ^ phase.id() ^ now;
    }
    (digest, first_blown)
}

#[test]
fn stop_budget_random_sequences_hold_invariants_and_replay() {
    for i in 0..3000u64 {
        let seed = 0x0057_09B0_D6E7_u64.wrapping_mul(i + 1);
        assert_eq!(run(seed), run(seed), "replay differs seed={seed:#x}");
    }
}

#[test]
fn stop_budget_timeout_helpers_are_total() {
    let mut rng = XorShift::new(0xFEED);
    for _ in 0..4096 {
        let ms = rng.next_u64();
        let t = timeout_100ns_from_ms(ms);
        assert!(t <= 0, "relative timeout must be non-positive: ms={ms}");
        let _ = join_timed_out(rng.next_u64() as i32);
    }
    assert!(join_timed_out(STATUS_TIMEOUT_RAW));
    assert!(!join_timed_out(0));
    assert_eq!(timeout_100ns_from_ms(0), 0);
}

// ---------------------------------------------------------------------
// P-Ember-B4: differential vs an independent u128 reference model.
// The reference computes elapsed/remaining/deadline in u128 (no
// saturation in intermediate math) and only saturates at the u64
// boundary, so agreement is a genuine cross-check of the saturating
// implementation rather than a restatement of its code path.
// ---------------------------------------------------------------------

#[test]
fn stop_budget_differential_u128_reference() {
    use nv_win_core::gpu::stop_budget_model::StopPhase;

    struct RefBudget {
        start: u128,
        budget: u128,
        poller_stopped: bool,
        first_blown: Option<StopPhase>,
    }
    impl RefBudget {
        fn elapsed(&self, now: u64) -> u128 {
            let now = u128::from(now);
            if now < self.start {
                0
            } else {
                now - self.start
            }
        }
        fn expired(&self, now: u64) -> bool {
            self.elapsed(now) >= self.budget
        }
        fn remaining(&self, now: u64) -> u64 {
            let left = self.budget.saturating_sub(self.elapsed(now));
            u64::try_from(left).unwrap_or(u64::MAX)
        }
        fn deadline(&self) -> u64 {
            u64::try_from(self.start + self.budget).unwrap_or(u64::MAX)
        }
        fn decision(&mut self, phase: StopPhase, now: u64) -> StopDecision {
            let allowed = match phase {
                StopPhase::Cleanup => self.poller_stopped,
                _ => !self.expired(now),
            };
            if allowed {
                StopDecision::Proceed
            } else {
                if self.first_blown.is_none() {
                    self.first_blown = Some(phase);
                }
                StopDecision::SkipTeardown
            }
        }
    }

    fn pick(rng: &mut XorShift) -> u64 {
        match rng.next_u64() % 6 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => u64::MAX - 1,
            4 => rng.next_u64() % 20_000,
            _ => rng.next_u64(),
        }
    }

    let mut rng = XorShift::new(0xE0_0303);
    for _round in 0..2048 {
        let start = pick(&mut rng);
        let budget_ms = pick(&mut rng);
        let mut budget = StopBudget::new(start, budget_ms);
        let mut reference = RefBudget {
            start: u128::from(start),
            budget: u128::from(budget_ms),
            poller_stopped: false,
            first_blown: None,
        };
        assert_eq!(
            budget.deadline_ms(),
            reference.deadline(),
            "deadline start={start:#x} budget={budget_ms:#x}"
        );
        for _ in 0..48 {
            if rng.next_u64() % 5 == 0 {
                let stopped = rng.next_u64() & 1 == 1;
                budget.set_poller_stopped(stopped);
                reference.poller_stopped = stopped;
            }
            let now = pick(&mut rng);
            assert_eq!(
                budget.elapsed_ms(now) as u128,
                reference.elapsed(now),
                "elapsed start={start:#x} now={now:#x}"
            );
            assert_eq!(
                budget.remaining_ms(now),
                reference.remaining(now),
                "remaining"
            );
            assert_eq!(
                budget.expired(now),
                reference.expired(now),
                "expired now={now:#x} start={start:#x} budget={budget_ms:#x}"
            );
            assert_eq!(budget.poller_stopped(), reference.poller_stopped);
            let phase = PHASES[(rng.next_u64() % 5) as usize];
            assert_eq!(
                budget.decision_before(phase, now),
                reference.decision(phase, now),
                "decision phase={phase:?} now={now:#x} start={start:#x} budget={budget_ms:#x}"
            );
            assert_eq!(budget.first_blown_phase(), reference.first_blown);
        }
    }
    // timeout_100ns_from_ms differential in i128.
    for _ in 0..4096 {
        let ms = pick(&mut rng);
        let cap = (i64::MAX as u128) / 10_000;
        let want = -((u128::from(ms).min(cap)) as i128 * 10_000);
        assert_eq!(
            i128::from(timeout_100ns_from_ms(ms)),
            want,
            "timeout_100ns_from_ms({ms:#x})"
        );
    }
}
