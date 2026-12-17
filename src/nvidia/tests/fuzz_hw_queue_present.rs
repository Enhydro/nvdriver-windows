//! Deterministic seeded fuzz for the P5 `PresentToHwQueue` validator
//! (`nv_win_core::gpu::hw_queue_model`, spec §7.4). Evidence `[V]`
//! offline only: fixed seeds, public API, no hardware, no external
//! crates.
//!
//! Asserts per iteration: no panic, verdict totality, state
//! immutability (queue snapshots, counts, TDR flag unchanged), and
//! `RefuseNoMemory` never returned.

use nv_win_core::gpu::hw_queue_model::{
    validate_present_to_hw_queue, HwQueuePresentInput, HwQueuePresentVerdict, HwQueueScheduler,
    HwTdrPlan, PriorityBand, QueueState,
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

fn verdict_code(v: HwQueuePresentVerdict) -> u8 {
    match v {
        HwQueuePresentVerdict::RefuseNotSupported => 0,
        HwQueuePresentVerdict::RefuseInvalidHandle => 1,
        HwQueuePresentVerdict::RefuseCannotColorConvert => 2,
        HwQueuePresentVerdict::RefusePrivileged => 3,
        HwQueuePresentVerdict::RefuseNoMemory => 4,
    }
}

fn run_once(seed: u64) -> Vec<u8> {
    let mut rng = XorShift::new(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(1));
    let mut log = Vec::new();
    // Three scheduler shapes: Active, Suspended (inactive queue), TDR.
    for mode in 0..3u64 {
        let mut sched = HwQueueScheduler::new();
        let ctx = sched.create_context(0, 0).unwrap();
        let q = sched
            .create_queue(ctx, 0, 0, PriorityBand::High, 0x1000_0000, 0x2000_0000)
            .unwrap();
        if mode == 1 {
            sched.request_preempt(q).unwrap();
            assert_eq!(
                sched.queue_snapshot(q).unwrap().state,
                QueueState::Suspended
            );
        } else if mode == 2 {
            let mut plan = HwTdrPlan::empty();
            sched.plan_tdr_reset(q, &mut plan).unwrap();
            assert!(sched.tdr_in_progress());
        }
        for _ in 0..200 {
            let handle = match rng.below(4) {
                0 => 0u32,
                1 => q,
                2 => q.wrapping_add(0x100),
                _ => rng.next() as u32,
            };
            let input = HwQueuePresentInput {
                queue_handle: handle,
                fence_id: rng.next(),
                source_allocation: rng.next(),
                has_color_convert: rng.below(2) == 0,
                is_privileged_op: rng.below(2) == 0,
            };
            let before = sched.queue_snapshot(q).ok();
            let before_count = sched.queue_count();
            let before_tdr = sched.tdr_in_progress();
            let verdict = validate_present_to_hw_queue(&sched, &input);
            assert_ne!(verdict, HwQueuePresentVerdict::RefuseNoMemory);
            assert_eq!(sched.queue_snapshot(q).ok(), before);
            assert_eq!(sched.queue_count(), before_count);
            assert_eq!(sched.tdr_in_progress(), before_tdr);
            log.push(verdict_code(verdict));
        }
    }
    log
}

#[test]
fn hwq_present_validator_random_inputs_total_and_immutable() {
    for seed in [1u64, 0x4d2a_0002, 0xF00D_BEEF, 0x1234_5678_9ABC_DEF0] {
        let a = run_once(seed);
        let b = run_once(seed);
        assert_eq!(a, b, "hwq present replay must be deterministic");
        assert!(!a.is_empty());
    }
}
