//! Seeded fuzz/differential suite for `frame_stats_model` (`[V]` offline
//! only, no VM/HW).
//!
//! Random monotonic advances, epoch changes, non-monotonic samples, and
//! UINT-boundary crossings check the public DXGI contract with an
//! independent oracle:
//! - `SyncGPUTime == 0` on every accepted snapshot.
//! - The first read is disjoint; same-epoch non-decreasing inputs accept,
//!   with disjoint only on a 32-bit wrap.
//! - Backwards same-epoch inputs are refused and leave model state unchanged.
//! - Identical input is idempotent and replay is deterministic per seed.

use nv_win_core::gpu::display::frame_stats_model::{
    FrameStatsError, FrameStatsInput, FrameStatsModel, FrameStatsSnapshot,
};

const U32_WRAP_EDGE: u64 = 4_294_967_300;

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

    fn below(&mut self, bound: u64) -> u64 {
        self.next_u64() % bound
    }
}

/// Last accepted sample values used to build the next candidate input.
#[derive(Clone, Copy)]
struct Cursor {
    epoch: u64,
    present: u64,
    present_refresh: u64,
    sync_refresh: u64,
    qpc: u64,
}

impl Cursor {
    fn initial() -> Self {
        Self {
            epoch: 1,
            present: 0,
            present_refresh: 0,
            sync_refresh: 0,
            qpc: 100,
        }
    }

    fn input(&self) -> FrameStatsInput {
        FrameStatsInput {
            mode_epoch: self.epoch,
            present_count: self.present,
            present_refresh_count: self.present_refresh,
            sync_refresh_count: self.sync_refresh,
            sync_qpc_time: self.qpc,
        }
    }

    fn adopt(&mut self, next: FrameStatsInput) {
        self.epoch = next.mode_epoch;
        self.present = next.present_count;
        self.present_refresh = next.present_refresh_count;
        self.sync_refresh = next.sync_refresh_count;
        self.qpc = next.sync_qpc_time;
    }

    fn new_epoch(&self, rng: &mut XorShift) -> FrameStatsInput {
        FrameStatsInput {
            mode_epoch: self.epoch + 1,
            present_count: rng.next_u64() & 0xFF,
            present_refresh_count: rng.next_u64() & 0xFF,
            sync_refresh_count: rng.next_u64() & 0xFF,
            sync_qpc_time: rng.next_u64() & 0xFFFF,
        }
    }

    fn random_advance(&self, rng: &mut XorShift) -> FrameStatsInput {
        let step = 1 + (rng.next_u64() & 0x1_0000_0FFF);
        let mut next = self.input();
        next.present_count = self.present.saturating_add(step);
        next.present_refresh_count = self.present_refresh.saturating_add(step);
        next.sync_refresh_count = self.sync_refresh.saturating_add(step);
        next.sync_qpc_time = self.qpc.saturating_add(rng.next_u64() & 0xFFFF);
        next
    }

    fn near_u32_edge(&self) -> FrameStatsInput {
        let edge = u64::from(u32::MAX) - 1;
        let mut next = self.input();
        next.present_count = edge;
        next.present_refresh_count = edge;
        next.sync_refresh_count = edge;
        next
    }

    fn backwards_present(&self) -> FrameStatsInput {
        let mut next = self.input();
        next.present_count = next.present_count.saturating_sub(1);
        next
    }
}

fn expected_disjoint(prev: Option<FrameStatsInput>, next: FrameStatsInput) -> bool {
    let Some(prev) = prev else {
        return true;
    };
    prev.mode_epoch != next.mode_epoch
        || (next.present_count as u32) < (prev.present_count as u32)
        || (next.present_refresh_count as u32) < (prev.present_refresh_count as u32)
        || (next.sync_refresh_count as u32) < (prev.sync_refresh_count as u32)
}

fn is_backwards(prev: FrameStatsInput, next: FrameStatsInput) -> bool {
    next.present_count < prev.present_count
        || next.present_refresh_count < prev.present_refresh_count
        || next.sync_refresh_count < prev.sync_refresh_count
        || next.sync_qpc_time < prev.sync_qpc_time
}

fn check_accepted(snap: FrameStatsSnapshot, prev: Option<FrameStatsInput>, next: FrameStatsInput) {
    assert_eq!(snap.stats.sync_gpu_time, 0);
    assert_eq!(snap.stats.present_count, next.present_count as u32);
    assert_eq!(
        snap.stats.present_refresh_count,
        next.present_refresh_count as u32
    );
    assert_eq!(
        snap.stats.sync_refresh_count,
        next.sync_refresh_count as u32
    );
    assert_eq!(snap.stats.sync_qpc_time, next.sync_qpc_time);
    assert_eq!(snap.disjoint, expected_disjoint(prev, next));
    if let Some(prev) = prev {
        if prev.mode_epoch == next.mode_epoch && prev == next {
            assert!(!snap.disjoint, "identical sample must not be disjoint");
        }
    }
}

fn choose_next(
    rng: &mut XorShift,
    cursor: &Cursor,
    last: Option<FrameStatsInput>,
) -> FrameStatsInput {
    match rng.below(10) {
        0 => cursor.new_epoch(rng),
        1 => last.unwrap_or_else(|| cursor.input()),
        2 => cursor.random_advance(rng),
        3 => cursor.backwards_present(),
        4 if cursor.present < U32_WRAP_EDGE => cursor.near_u32_edge(),
        _ => cursor.input(),
    }
}

fn run_seed(seed: u64) -> Vec<u32> {
    let mut rng = XorShift::new(seed);
    let mut model = FrameStatsModel::new();
    let mut cursor = Cursor::initial();
    let mut last: Option<FrameStatsInput> = None;
    let mut log = Vec::new();

    for _ in 0..256 {
        let next = choose_next(&mut rng, &cursor, last);
        let before = model;
        match model.snapshot(next) {
            Ok(snap) => {
                check_accepted(snap, last, next);
                last = Some(next);
                cursor.adopt(next);
                log.push(snap.stats.present_count);
                log.push(u32::from(snap.disjoint));
            }
            Err(err) => {
                assert_eq!(err, FrameStatsError::NonMonotonic);
                let prev = last.expect("non-monotonic requires a prior sample");
                assert_eq!(prev.mode_epoch, next.mode_epoch);
                assert!(is_backwards(prev, next));
                assert_eq!(model, before, "rejected sample must not mutate model");
                log.push(0xDEAD_BEEF);
            }
        }
    }
    log
}

#[test]
fn fuzz_frame_stats_model_contract_and_replay() {
    for seed in [1u64, 0x51A7_0002, 0xF00D_BEEF, 0x1234_5678_9ABC_DEF0] {
        let first = run_seed(seed);
        let second = run_seed(seed);
        assert_eq!(first, second, "frame_stats replay must be deterministic");
        assert!(!first.is_empty());
    }
}

/// Seeded fuzz for `StatsFeed` + `FrameStatsModel` sequences (WI-1 §3.4):
/// random `note_flipped` / `note_sync_sample` / `snapshot` steps with
/// epoch bumps and u32-wrap crossings. Asserts no panic, feed rejection
/// leaves state unchanged, counters never decrease within an epoch
/// unless disjoint, `sync_gpu_time == 0`, and deterministic replay.
#[test]
fn fuzz_stats_feed_and_snapshot_sequences() {
    use nv_win_core::gpu::display::frame_stats_model::{StatsFeed, SYNC_GPU_TIME};

    fn run_once(seed: u64) -> Vec<u64> {
        let mut rng = XorShift::new(seed | 1);
        let mut feed = StatsFeed::new();
        let mut model = FrameStatsModel::new();
        let mut epoch = 1u64;
        let mut last_sample: Option<FrameStatsInput> = None;
        let mut log = Vec::new();
        for _ in 0..300 {
            match rng.below(10) {
                0..=2 => {
                    let cur = feed.input(epoch);
                    let last_refresh = cur.present_refresh_count;
                    let step = rng.below(4);
                    let refresh = if step == 0 && last_refresh > 0 {
                        last_refresh - 1
                    } else if step == 0 {
                        0
                    } else {
                        last_refresh.saturating_add(step)
                    };
                    let before = feed;
                    let res = feed.note_flipped(refresh);
                    if refresh < last_refresh {
                        assert_eq!(res, Err(FrameStatsError::NonMonotonic));
                        assert_eq!(feed, before);
                        log.push(0xF11E_0001);
                    } else {
                        assert_eq!(res, Ok(()));
                        assert_eq!(feed.committed_presents(), before.committed_presents() + 1);
                    }
                }
                3..=5 => {
                    let cur = feed.input(epoch);
                    let last_r = cur.sync_refresh_count;
                    let last_q = cur.sync_qpc_time;
                    let back_r = rng.below(5) == 0 && last_r > 0;
                    let back_q = rng.below(5) == 0 && last_q > 0;
                    let refresh = if back_r {
                        last_r - 1
                    } else {
                        last_r.saturating_add(rng.below(3))
                    };
                    let qpc = if back_q {
                        last_q - 1
                    } else {
                        last_q.saturating_add(rng.below(1024))
                    };
                    let before = feed;
                    let res = feed.note_sync_sample(refresh, qpc);
                    if refresh < last_r || qpc < last_q {
                        assert_eq!(res, Err(FrameStatsError::NonMonotonic));
                        assert_eq!(feed, before);
                        log.push(0xF11E_0002);
                    } else {
                        assert_eq!(res, Ok(()));
                    }
                }
                6 => {
                    epoch = epoch.wrapping_add(1);
                    log.push(epoch);
                }
                7 => {
                    // Jump across the u32 boundary in present refresh/count.
                    let cur = feed.input(epoch);
                    let target = u64::from(u32::MAX) + rng.below(4) + 1;
                    let refresh = if cur.present_refresh_count <= target {
                        target
                    } else {
                        cur.present_refresh_count
                    };
                    let before = feed;
                    assert_eq!(feed.note_flipped(refresh), Ok(()));
                    assert_eq!(feed.committed_presents(), before.committed_presents() + 1);
                }
                _ => {
                    let inp = feed.input(epoch);
                    let before = model;
                    match model.snapshot(inp) {
                        Ok(snap) => {
                            assert_eq!(snap.stats.sync_gpu_time, SYNC_GPU_TIME);
                            assert_eq!(snap.stats.present_count, inp.present_count as u32);
                            assert_eq!(
                                snap.stats.present_refresh_count,
                                inp.present_refresh_count as u32
                            );
                            assert_eq!(
                                snap.stats.sync_refresh_count,
                                inp.sync_refresh_count as u32
                            );
                            assert_eq!(snap.stats.sync_qpc_time, inp.sync_qpc_time);
                            if let Some(prev) = last_sample {
                                if prev.mode_epoch == inp.mode_epoch && !snap.disjoint {
                                    assert!(inp.present_count >= prev.present_count);
                                    assert!(
                                        inp.present_refresh_count >= prev.present_refresh_count
                                    );
                                    assert!(inp.sync_refresh_count >= prev.sync_refresh_count);
                                    assert!(inp.sync_qpc_time >= prev.sync_qpc_time);
                                }
                            }
                            last_sample = Some(inp);
                            log.push(u64::from(snap.stats.present_count));
                            log.push(u64::from(snap.disjoint));
                        }
                        Err(err) => {
                            assert_eq!(err, FrameStatsError::NonMonotonic);
                            assert_eq!(model, before);
                            log.push(0xDEAD_BEEF);
                        }
                    }
                }
            }
        }
        log
    }

    for seed in [1u64, 0x51A7_0002, 0xF00D_BEEF, 0x1234_5678_9ABC_DEF0] {
        let a = run_once(seed);
        let b = run_once(seed);
        assert_eq!(a, b, "stats feed replay must be deterministic");
        assert!(!a.is_empty());
    }
}
