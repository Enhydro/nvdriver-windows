//! Fuzz/differential suite for `mode_change_model` (F-A7 ticket).
//!
//! Evidence `[V]` offline only (no VM, no GPU): deterministic seeded
//! operation streams (submit / CommitVidPn-seat commit with random
//! outcomes / hardware retrace / TDR drain+restart) drive a real
//! `FlipChain` through the mode-change seat decisions, checked
//! against a small independent reference oracle written in this file:
//! - `should_flush`/`should_confirm` agree with the oracle on every
//!   randomized input AND exhaustively over the full input table;
//! - queued tokens retire `Superseded` exactly once, at flush time,
//!   in submission order (never `Flipped` on a later retrace);
//! - submits refuse `ModeChangePending` while the oracle is pending
//!   and are accepted otherwise (free, not-on-screen buffer);
//! - confirm fires only under the exact conjunction (rejected flush,
//!   gate deny, powered-off, not-awake, or arm/run failure all keep
//!   the chain pending);
//! - `restart_after_tdr` clears pending; every completion is
//!   emitted exactly once across flush/hw/drain batches;
//! - identical seeds replay byte-identical logs (determinism).
//!
//! Registration (baseline fold) is G5-3's step; this file is the
//! qualifying `fuzz_*` suite the coverage audit detects.

use nv_win_core::gpu::display::flip_chain_model::{
    CompletionKind, DrainReason, FlipChain, FlipChainBatch, FlipChainCompletion, FlipChainError,
    FlipChainOutcome, FlipSubmit, FlipTiming, HardwareVblank, SyncMode,
};
use nv_win_core::gpu::display::mode_change_model::{
    should_confirm, should_flush, CommitSeatInputs, FlushArmOutcome,
};
use nv_win_core::gpu::display::present_model::PresentFormat;
use nv_win_core::gpu::display::scanout_backing::ScanoutBacking;
use std::collections::HashSet;

const VAS: [u64; 4] = [0x1000_2000, 0x1008_2000, 0x1010_2000, 0x1018_2000];
const PITCH: u32 = 7680;

fn timing_a() -> FlipTiming {
    FlipTiming {
        active_width: 1920,
        active_height: 1080,
        htotal: 2200,
        vtotal: 1125,
        vactive: 1080,
        pixel_clock_khz: 148_500,
    }
}

fn timing_b() -> FlipTiming {
    FlipTiming {
        active_width: 1280,
        active_height: 720,
        htotal: 1650,
        vtotal: 750,
        vactive: 720,
        pixel_clock_khz: 74_250,
    }
}

fn invalid_timing() -> FlipTiming {
    FlipTiming {
        pixel_clock_khz: 0,
        ..timing_b()
    }
}

fn backing(id: u64, va: u64) -> ScanoutBacking {
    ScanoutBacking {
        alloc_id: id,
        gpu_va: va,
        pa: 0x10_0000 + id * 0x0100_0000,
        size_bytes: PITCH as u64 * 1080,
        pitch_bytes: PITCH,
        format: PresentFormat::B8G8R8A8,
    }
}

fn chain4() -> FlipChain {
    let mut c = FlipChain::new(0, 4, timing_a()).unwrap();
    for (i, va) in VAS.iter().enumerate() {
        c.register_buffer(i, backing(i as u64 + 1, *va)).unwrap();
        c.note_buffer_resident(i, true).unwrap();
    }
    c
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        // xorshift64* (same generator family as fuzz_flip_chain).
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    fn chance(&mut self, pct: u64) -> bool {
        self.below(100) < pct
    }
}

/// Independent reference oracle: straightforward formulations that
/// intentionally differ in shape from the core `&&` chains.
fn oracle_should_flush(commit_success: bool, affected_head0: bool) -> bool {
    matches!((commit_success, affected_head0), (true, true))
}

fn oracle_should_confirm(inputs: &CommitSeatInputs, outcome: &FlushArmOutcome) -> bool {
    let required = [
        inputs.commit_success,
        inputs.affected_is_head0_or_all,
        inputs.gate_allows,
        !inputs.path_powered_off,
        inputs.head_awake,
        outcome.flush_ok,
        outcome.arm_ok,
        outcome.run_ok,
    ];
    required.iter().filter(|b| **b).count() == required.len()
}

#[derive(Default)]
struct Oracle {
    pending: bool,
    queue: Vec<(u64, usize)>, // (token, buffer) in submission order
    on_screen: Option<usize>,
    emitted: HashSet<u64>,
}

impl Oracle {
    fn queue_tokens(&self) -> Vec<u64> {
        self.queue.iter().map(|(t, _)| *t).collect()
    }

    fn retire(&mut self, done: &FlipChainCompletion, log: &mut Vec<String>, ctx: &str) {
        assert!(
            self.emitted.insert(done.token),
            "{ctx}: token {} completed twice",
            done.token
        );
        let before = self.queue.len();
        self.queue.retain(|(t, _)| *t != done.token);
        assert_eq!(
            self.queue.len(),
            before - 1,
            "{ctx}: completion for non-queued token {}",
            done.token
        );
        log.push(format!("{ctx} t={} k={:?}", done.token, done.kind));
    }
}

fn completes(batch: &FlipChainBatch) -> Vec<FlipChainCompletion> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < batch.len {
        if let Some(FlipChainOutcome::Complete(done)) = batch.get(i) {
            out.push(done);
        }
        i += 1;
    }
    out
}

fn next_ts(rng: &mut Lcg, ts: &mut u64) -> u64 {
    *ts += 1 + rng.below(50);
    *ts
}

fn run_seed(seed: u64, ops: usize) -> Vec<String> {
    let mut rng = Lcg(seed.max(1));
    let mut chain = chain4();
    let mut oracle = Oracle::default();
    let mut log: Vec<String> = Vec::new();
    let mut ts: u64 = 100;

    for _ in 0..ops {
        match rng.below(10) {
            // ---- submit -------------------------------------------------
            0..=3 | 9 => {
                let buf = rng.below(4) as usize;
                let req = FlipSubmit {
                    buffer: buf,
                    address: VAS[buf],
                    segment: 1,
                    pitch_bytes: PITCH,
                    format: PresentFormat::B8G8R8A8,
                    sync: SyncMode::VsyncLocked,
                };
                if oracle.pending {
                    assert_eq!(
                        chain.submit_with_head(req).map(|_| ()),
                        Err(FlipChainError::ModeChangePending),
                        "pending submit must refuse ModeChangePending"
                    );
                    log.push(format!("submit pending-refused b={buf}"));
                } else if oracle.queue.iter().any(|(_, b)| *b == buf)
                    || oracle.on_screen == Some(buf)
                {
                    assert!(
                        chain.submit_with_head(req).is_err(),
                        "in-flight/on-screen buffer must refuse"
                    );
                    log.push(format!("submit busy-refused b={buf}"));
                } else {
                    let r = chain
                        .submit_with_head(req)
                        .expect("free-buffer submit must succeed when not pending");
                    if r.became_head {
                        chain.note_program_accepted(r.token).unwrap();
                    }
                    oracle.queue.push((r.token, buf));
                    log.push(format!("submit ok t={} b={buf}", r.token));
                }
            }
            // ---- CommitVidPn seat ---------------------------------------
            4..=5 => {
                let inputs = CommitSeatInputs {
                    commit_success: rng.chance(80),
                    affected_is_head0_or_all: rng.chance(85),
                    gate_allows: rng.chance(70),
                    path_powered_off: rng.chance(15),
                    head_awake: rng.chance(85),
                };
                assert_eq!(
                    should_flush(&inputs),
                    oracle_should_flush(inputs.commit_success, inputs.affected_is_head0_or_all),
                    "should_flush mismatch for {inputs:?}"
                );
                let mut flush_ok = false;
                if should_flush(&inputs) {
                    let (timing, flush_ts) = match rng.below(10) {
                        0 => (invalid_timing(), next_ts(&mut rng, &mut ts)),
                        1 => (chain.timing(), 0), // A9 reject: ts == 0
                        2..=3 => (timing_b(), next_ts(&mut rng, &mut ts)),
                        _ => (chain.timing(), next_ts(&mut rng, &mut ts)),
                    };
                    match chain.flush_for_mode_change(timing, flush_ts) {
                        Ok(batch) => {
                            flush_ok = true;
                            let done = completes(&batch);
                            assert_eq!(
                                done.iter().map(|d| d.token).collect::<Vec<_>>(),
                                oracle.queue_tokens(),
                                "flush must retire exactly the queued tokens in order"
                            );
                            for d in &done {
                                assert_eq!(d.kind, CompletionKind::Superseded);
                                assert_eq!(d.ts_ns, flush_ts);
                                oracle.retire(d, &mut log, "flush");
                            }
                            oracle.queue.clear();
                            oracle.on_screen = None;
                            oracle.pending = true;
                        }
                        Err(e) => {
                            // Reject precedes mutation: pending/queue unchanged.
                            log.push(format!("flush reject {e:?}"));
                            assert_eq!(chain.pending_len(), oracle.queue.len());
                        }
                    }
                }
                let arm_block =
                    inputs.commit_success && inputs.affected_is_head0_or_all && inputs.gate_allows;
                let outcome = FlushArmOutcome {
                    flush_ok,
                    arm_ok: arm_block && inputs.head_awake && rng.chance(90),
                    run_ok: arm_block && inputs.head_awake && rng.chance(90),
                };
                assert_eq!(
                    should_confirm(&inputs, &outcome),
                    oracle_should_confirm(&inputs, &outcome),
                    "should_confirm mismatch inputs={inputs:?} outcome={outcome:?}"
                );
                if should_confirm(&inputs, &outcome) {
                    chain.confirm_mode_change().unwrap();
                    oracle.pending = false;
                }
                assert_eq!(chain.mode_change_pending(), oracle.pending);
                log.push(format!(
                    "commit s={} a={} g={} p={} w={} f={} arm={} run={} -> pending={}",
                    inputs.commit_success as u8,
                    inputs.affected_is_head0_or_all as u8,
                    inputs.gate_allows as u8,
                    inputs.path_powered_off as u8,
                    inputs.head_awake as u8,
                    flush_ok as u8,
                    outcome.arm_ok as u8,
                    outcome.run_ok as u8,
                    oracle.pending as u8,
                ));
            }
            // ---- hardware retrace ---------------------------------------
            6..=7 => {
                if !oracle.queue.is_empty() {
                    let proven = VAS[oracle.queue[0].1];
                    let hw_ts = next_ts(&mut rng, &mut ts);
                    let batch = chain
                        .on_hardware_vblank(HardwareVblank {
                            ts_ns: hw_ts,
                            vsync_boundary: rng.chance(80),
                            proven_address: proven,
                        })
                        .expect("monotonic hw event must be accepted");
                    let mut i = 0;
                    while i < batch.len {
                        match batch.get(i) {
                            Some(FlipChainOutcome::Complete(done)) => {
                                let buf = done.buffer;
                                oracle.retire(&done, &mut log, "hw");
                                if done.kind == CompletionKind::Flipped {
                                    oracle.on_screen = Some(buf);
                                }
                            }
                            Some(FlipChainOutcome::ProgramFlip { token, .. }) => {
                                chain.note_program_accepted(token).unwrap();
                            }
                            _ => {}
                        }
                        i += 1;
                    }
                }
            }
            // ---- TDR drain + restart ------------------------------------
            _ => {
                let drain_ts = next_ts(&mut rng, &mut ts);
                let mut scratch = FlipChainBatch::empty();
                chain
                    .drain_into(drain_ts, DrainReason::TdrReset, &mut scratch)
                    .unwrap();
                for d in completes(&scratch) {
                    assert_ne!(d.kind, CompletionKind::Flipped, "drain never flips");
                    oracle.retire(&d, &mut log, "tdr-drain");
                }
                assert!(oracle.queue.is_empty(), "drain retires every queued token");
                oracle.on_screen = None;
                chain.restart_after_tdr().unwrap();
                oracle.pending = false;
                assert!(
                    !chain.mode_change_pending(),
                    "restart_after_tdr clears pending"
                );
                log.push(format!("tdr restart ts={drain_ts}"));
            }
        }
        assert_eq!(
            chain.pending_len(),
            oracle.queue.len(),
            "pending_len diverged from oracle queue"
        );
        assert_eq!(chain.mode_change_pending(), oracle.pending);
    }
    log
}

#[test]
fn decision_tables_exhaustive_vs_oracle() {
    // All 2^5 inputs x 2^3 outcomes: core decisions == oracle.
    for bits in 0..32u32 {
        let inputs = CommitSeatInputs {
            commit_success: bits & 1 != 0,
            affected_is_head0_or_all: bits & 2 != 0,
            gate_allows: bits & 4 != 0,
            path_powered_off: bits & 8 != 0,
            head_awake: bits & 16 != 0,
        };
        assert_eq!(
            should_flush(&inputs),
            oracle_should_flush(inputs.commit_success, inputs.affected_is_head0_or_all),
            "flush bits={bits:05b}"
        );
        for obits in 0..8u32 {
            let outcome = FlushArmOutcome {
                flush_ok: obits & 1 != 0,
                arm_ok: obits & 2 != 0,
                run_ok: obits & 4 != 0,
            };
            assert_eq!(
                should_confirm(&inputs, &outcome),
                oracle_should_confirm(&inputs, &outcome),
                "confirm bits={bits:05b} obits={obits:03b}"
            );
        }
    }
}

#[test]
fn fuzz_mode_change_seeded_streams() {
    for seed in [1u64, 7, 42, 1337, 0xC0FFEE, 0xDEAD_BEEF] {
        let a = run_seed(seed, 400);
        let b = run_seed(seed, 400);
        assert_eq!(a, b, "seed {seed} must replay byte-identical");
        assert!(!a.is_empty());
    }
}
