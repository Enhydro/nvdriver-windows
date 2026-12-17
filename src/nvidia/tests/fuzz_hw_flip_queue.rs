//! Deterministic seeded fuzz for the P6 hardware flip-queue model
//! (`nv_win_core::gpu::display::hw_flip_queue_model`, spec §8.2).
//! Evidence `[V]` offline only: fixed seeds, public API, no hardware,
//! no external crates.
//!
//! Asserts: no panic on random enqueue/retire/cancel/pick sequences
//! across 4 planes/sources; per-plane targets non-decreasing in queue
//! order; `pick_most_recent_expired` is always an expired entry and the
//! documented max-(target, enqueue) pick; expired-view and len match an
//! independent shadow list; deterministic replay.

use nv_win_core::gpu::display::hw_flip_queue_model::{
    max_hw_queued_flips_advertised, DrainClass, HwFlipEntry, HwFlipError, HwFlipQueueModel,
    MAX_HW_FLIP_QUEUE_ENTRIES,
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

fn expected_pick(shadow: &[HwFlipEntry], now: u64) -> Option<HwFlipEntry> {
    let mut best: Option<HwFlipEntry> = None;
    for &e in shadow {
        if now >= e.target_flip_time {
            match best {
                None => best = Some(e),
                Some(cur) => {
                    if e.target_flip_time >= cur.target_flip_time {
                        best = Some(e);
                    }
                }
            }
        }
    }
    best
}

fn check_state(model: &HwFlipQueueModel, shadow: &[HwFlipEntry]) {
    assert_eq!(model.len(), shadow.len());
    // Per-plane targets non-decreasing in queue order.
    for i in 0..shadow.len() {
        for j in (i + 1)..shadow.len() {
            if shadow[i].plane == shadow[j].plane {
                assert!(shadow[i].target_flip_time <= shadow[j].target_flip_time);
            }
        }
    }
    let now = shadow.iter().map(|e| e.target_flip_time).max().unwrap_or(0);
    let expired = model.expired(now);
    assert_eq!(expired.count, shadow.len());
    assert_eq!(
        model.pick_most_recent_expired(now),
        expected_pick(shadow, now)
    );
    let _ = model.drain_class(0);
    assert_eq!(max_hw_queued_flips_advertised(), 0, "caps pin must stay 0");
}

fn run_once(seed: u64) -> Vec<u64> {
    let mut rng = XorShift::new(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(1));
    let mut model = HwFlipQueueModel::new();
    let mut shadow: Vec<HwFlipEntry> = Vec::new();
    let mut last_target = [0u64; 4];
    let mut log = Vec::new();
    let mut next_token = 1u32;
    for _ in 0..300 {
        match rng.below(10) {
            0..=4 => {
                // Enqueue (sometimes with a bad plane/source or backwards target).
                let plane = rng.below(5) as u8;
                let source = if rng.below(8) == 0 {
                    u32::MAX
                } else {
                    rng.below(2) as u32
                };
                let max_plane_target = if plane < 4 {
                    last_target[usize::from(plane)]
                } else {
                    0
                };
                let step_back = rng.below(6) == 0 && plane < 4 && max_plane_target > 0;
                let target = if step_back {
                    max_plane_target - 1
                } else {
                    max_plane_target + rng.below(8)
                };
                let e = HwFlipEntry {
                    token: next_token,
                    target_flip_time: target,
                    duration_100ns: rng.below(4) * 1000,
                    plane,
                    source,
                };
                let res = model.enqueue(e);
                let expected = if plane >= 4 || source == u32::MAX {
                    Err(HwFlipError::BadEntry)
                } else if target < max_plane_target {
                    Err(HwFlipError::NonMonotonicTarget)
                } else if shadow.len() >= MAX_HW_FLIP_QUEUE_ENTRIES {
                    Err(HwFlipError::QueueFull)
                } else {
                    Ok(())
                };
                assert_eq!(res, expected);
                if res.is_ok() {
                    shadow.push(e);
                    last_target[usize::from(plane)] = target;
                    next_token = next_token.wrapping_add(1).max(1);
                }
                log.push(model.len() as u64);
            }
            5..=6 => {
                // Retire a shadow token or an absent token.
                let token = if !shadow.is_empty() && rng.below(2) == 0 {
                    shadow[rng.below(shadow.len() as u64) as usize].token
                } else {
                    rng.next() as u32
                };
                let pos = shadow.iter().position(|e| e.token == token);
                let res = model.retire(token);
                match pos {
                    Some(i) => {
                        assert_eq!(res, Ok(shadow.remove(i)));
                    }
                    None => assert_eq!(res, Err(HwFlipError::EmptyRetire)),
                }
                log.push(model.len() as u64);
            }
            7 => {
                // Cancel range for a source, then retire each matching token.
                let source = rng.below(2) as u32;
                let matching: Vec<u32> = shadow
                    .iter()
                    .filter(|e| e.source == source)
                    .map(|e| e.token)
                    .collect();
                let first_idx = shadow.iter().position(|e| e.source == source);
                let last_idx = shadow.iter().rposition(|e| e.source == source);
                match (first_idx, last_idx) {
                    (Some(a), Some(b)) => assert_eq!(model.cancel_range(source), Ok((a, b))),
                    _ => assert_eq!(model.cancel_range(source), Err(HwFlipError::EmptyRetire)),
                }
                for token in matching {
                    let before = shadow.len();
                    let pos = shadow.iter().position(|e| e.token == token).unwrap();
                    assert!(model.retire(token).is_ok());
                    shadow.remove(pos);
                    assert_eq!(shadow.len() + 1, before);
                }
                log.push(model.len() as u64);
            }
            _ => {
                // Expiry/pick/drain queries with a random now.
                let now = rng.below(64);
                let expired: Vec<usize> = shadow
                    .iter()
                    .enumerate()
                    .filter(|(_, e)| now >= e.target_flip_time)
                    .map(|(i, _)| i)
                    .collect();
                let view = model.expired(now);
                assert_eq!(view.count, expired.len());
                for (k, &idx) in expired.iter().enumerate() {
                    assert_eq!(view.indices[k], idx);
                }
                assert_eq!(
                    model.pick_most_recent_expired(now),
                    expected_pick(&shadow, now)
                );
                let _: DrainClass = model.drain_class(rng.below(5) as u8);
                log.push(u64::try_from(expired.len()).unwrap_or(0));
            }
        }
        check_state(&model, &shadow);
    }
    log
}

#[test]
fn hw_flip_queue_random_sequences_hold_invariants() {
    for seed in [1u64, 0x51A7_0002, 0xF00D_BEEF, 0x1234_5678_9ABC_DEF0] {
        let a = run_once(seed);
        let b = run_once(seed);
        assert_eq!(a, b, "hw flip queue replay must be deterministic");
        assert!(!a.is_empty());
    }
}
