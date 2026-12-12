//! Deterministic seeded fuzz for the flip-completion contract model
//! (`nv_win_core::gpu::display::flip_completion_model`). Evidence `[V]`
//! offline only: fixed xorshift seeds, public APIs, no hardware, no
//! external crates.
//!
//! Invariants asserted on every step of every run:
//! - no panic on random DDI event sequences (arm/disarm/running toggles,
//!   address programs incl. refused ones, control-interrupt toggles,
//!   hardware vblanks with valid/torn/garbage latch evidence, software
//!   ticks, scanline queries, DPC drains, TDR ticks);
//! - `notify_emitted <= hw_vblank_accepted` (no notify without an
//!   accepted, hardware-sourced retrace — the no-synthetic-events rule);
//! - `completions_notified <= notify_emitted` (an OS-visible completion
//!   rides the CRTC_VSYNC notify) and
//!   `completions_notified + completions_latched_only <=
//!   hw_vblank_accepted` (at most one flip retires per retrace);
//! - every tracked flip stays in a named state and every open wait in a
//!   named verdict (`bounded behaviour`: HeldSilentHang carries a
//!   HeldReason, nothing spins namelessly);
//! - `SoftwareTimerTick` changes nothing except its own counter (the R1
//!   fake-vblank regression guard);
//! - differential recount: the cumulative `NotifyInterrupt`/`CompleteFlip`
//!   ops an independent `vblank_notify_model` chain shadow produced from
//!   the same event stream equal the model's notify/completion counters,
//!   and the shadow's Ok/Err agrees with the model's accepted/shed
//!   accounting;
//! - deterministic replay: the same seeded event list run twice produces
//!   byte-identical `encode_state`.

use nv_win_core::gpu::display::evo_notifier::{
    decode_notifier, NotifierClass, NotifierStatus, NOTIFIER_DWORDS,
};
use nv_win_core::gpu::display::flip_completion_model::{
    finished_notifier_record, DdiEvent, FlipCompletionModel, FlipModelError, FlipOutcome,
    FlipState, StepReport, WaitVerdict, MAX_TRACKED_FLIPS, TDR_DELAY_MS, VIDPN_SOURCE_ID,
};
use nv_win_core::gpu::display::present_model::{InterruptKind, PresentFormat};
use nv_win_core::gpu::display::vblank_notify_model::NotifyOp;

/// Tiny deterministic xorshift64 PRNG (fixed seeds; no external crates).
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
    fn below(&mut self, bound: usize) -> usize {
        if bound == 0 {
            0
        } else {
            (self.next_u64() % bound as u64) as usize
        }
    }
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
    fn pick<T>(&mut self, items: &[T]) -> T
    where
        T: Copy,
    {
        items[self.below(items.len())]
    }
}

const ITERATIONS: usize = 2048;
const MAX_EVENTS: usize = 40;

/// Addresses the generator flips between (a small working set so
/// hardware vblanks sometimes match a queued flip and sometimes do not).
const ADDRESS_POOL: [u64; 5] = [
    0x0050_0000,
    0x0051_0000,
    0x0052_0000,
    0x0090_0000,
    0x00A0_0000,
];

/// Interleaved model-level ops (head state) and DDI events.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Ddi(DdiEvent),
    Arm(u8),
    Running(u8, bool),
    Disarm,
}

fn gen_notifier_words(prng: &mut XorShift) -> [u32; NOTIFIER_DWORDS] {
    match prng.below(5) {
        // 3/5: a Finished record (valid latch proof).
        0..=2 => finished_notifier_record((prng.next_u64() & 0xff) as u8),
        // 1/5: armed but not begun (update not proven applied).
        3 => [0, 0, 0x89ab_cdef, 0x0000_0002],
        // 1/5: invalid status encoding (decoder rejects).
        _ => [0xC000_0000, prng.next_u64() as u32, 0, 0],
    }
}

fn gen_event(prng: &mut XorShift, queued_addresses: &[u64]) -> Op {
    match prng.below(10) {
        0 => Op::Ddi(DdiEvent::SoftwareTimerTick),
        1 => Op::Ddi(DdiEvent::GetScanLine),
        2 => Op::Ddi(DdiEvent::DpcDrained),
        3 => Op::Ddi(DdiEvent::TdrTick {
            elapsed_ms: (prng.next_u64() % 500) as u32,
        }),
        4 => Op::Ddi(DdiEvent::ControlInterrupt {
            source: if prng.boolean() {
                VIDPN_SOURCE_ID
            } else {
                (prng.next_u64() % 8) as u32
            },
            enable: prng.boolean(),
        }),
        5 => Op::Arm((prng.next_u64() % 6) as u8),
        6 => Op::Running((prng.next_u64() % 6) as u8, prng.boolean()),
        7 => Op::Disarm,
        8 => Op::Ddi(DdiEvent::SetVidPnSourceAddress {
            source: if prng.boolean() {
                VIDPN_SOURCE_ID
            } else {
                (prng.next_u64() % 8) as u32
            },
            segment: (prng.next_u64() % 3) as u32,
            address: if prng.below(8) == 0 {
                0
            } else {
                prng.pick(&ADDRESS_POOL)
            },
            pitch_bytes: match prng.below(8) {
                0 => 0,
                1 => 3,
                _ => 7680,
            },
            mode_change: prng.boolean(),
            flip_immediate: prng.below(8) == 0,
            // Placeholder: the generation loop below overwrites this
            // with the single-allocator token (ruling M5).
            flip_token: 0,
            format: prng.pick(&[
                PresentFormat::B8G8R8A8,
                PresentFormat::A8R8G8B8,
                PresentFormat::X8R8G8B8,
                PresentFormat::R8G8B8A8,
                PresentFormat::A2R10G10B10,
                PresentFormat::Fp16,
            ]),
        }),
        _ => {
            // Hardware vblank: prefer an address that is actually queued
            // (latch match) but frequently use junk (mismatch).
            let hw_address = if !queued_addresses.is_empty() && prng.boolean() {
                prng.pick(queued_addresses)
            } else {
                prng.pick(&ADDRESS_POOL) + 0x1000
            };
            Op::Ddi(DdiEvent::HardwareVblank {
                head: (prng.next_u64() % 5) as u8,
                hw_address,
                notifier_class: prng.pick(&[
                    NotifierClass::C67dCore,
                    NotifierClass::C67eWindow,
                    NotifierClass::Ca7dCore,
                    NotifierClass::Ca7eWindow,
                ]),
                notifier_words: gen_notifier_words(prng),
            })
        }
    }
}

fn apply_op(m: &mut FlipCompletionModel, op: &Op) -> StepReport {
    match *op {
        Op::Ddi(e) => m.step(e),
        Op::Arm(head) => {
            m.arm_head(head);
            StepReport::NONE
        }
        Op::Running(head, running) => {
            m.set_head_running(head, running);
            StepReport::NONE
        }
        Op::Disarm => {
            m.disarm();
            StepReport::NONE
        }
    }
}

/// Cumulative shadow recount of the chain ops the event stream produced
/// (independent differential oracle over `vblank_notify_model`).
#[derive(Clone, Copy, Default, PartialEq, Eq)]
struct ShadowCount {
    notifies: u32,
    completions: u32,
    accepted: u32,
    shed: u32,
    stale: u32,
}

/// One instrumented run: replay `ops` through a fresh model, asserting
/// the invariants after every step and accumulating the shadow recount.
fn run_checked(ops: &[Op]) -> (ShadowCount, [u8; 256], usize) {
    let mut m = FlipCompletionModel::new(2200, 1125, 1080);
    let mut shadow = ShadowCount::default();
    let mut encode_buf = [0u8; 256];
    // A1/R2 freshness shadow, flip-scoped by OQ-W1: independently
    // replicate the model's two-baseline rule (only while a flip is
    // pending) so the recount only runs the chain when the model
    // would forward to it. `shadow_seen` = newest observed (sheds
    // advance it); `shadow_accepted` = last proof that retired a flip
    // (only a CompleteFlip advances it, R2).
    let mut shadow_seen: Option<u8> = None;
    let mut shadow_accepted: Option<u8> = None;

    for op in ops {
        // The model clears both freshness baselines on arm (new proof
        // epoch, OQ-W1/R1); mirror that before the retrace recount.
        if matches!(op, Op::Arm(_)) {
            shadow_seen = None;
            shadow_accepted = None;
        }
        // Differential recount BEFORE the model steps (chain copies
        // diverge afterwards): run the same retrace through an
        // independent copy of the chain.
        if let Op::Ddi(DdiEvent::HardwareVblank {
            head,
            hw_address,
            notifier_class,
            notifier_words,
        }) = *op
        {
            let pending_before = m
                .flips()
                .iter()
                .flatten()
                .any(|f| f.state == FlipState::Pending);
            let fresh = if !pending_before {
                // Idle retrace: the gate is not consulted; the last
                // record may be reused for the notify.
                true
            } else {
                match decode_notifier(notifier_class, &notifier_words) {
                    Ok(s) if s.status == NotifierStatus::Finished => {
                        let count = s.present_count;
                        let stale = shadow_accepted == Some(count)
                            || shadow_seen.is_some_and(|last| count.wrapping_sub(last) >= 128);
                        if stale {
                            shadow.stale += 1;
                            false
                        } else {
                            if shadow_seen != Some(count) {
                                shadow_seen = Some(count);
                            }
                            true
                        }
                    }
                    _ => true,
                }
            };
            // Stale proofs never reach the chain (model sheds first);
            // recount only what the model forwards. The model still
            // steps below (its own stale accounting must match).
            if fresh {
                let mut chain_shadow = *m.chain();
                // OQ-W1: the model claims its exact pending state to
                // the chain before every proof; mirror it on the copy
                // (the chain's unset default is fail-closed).
                chain_shadow.set_flip_retire_pending(pending_before);
                match chain_shadow.hardware_vblank_proven(
                    head,
                    hw_address,
                    notifier_class,
                    &notifier_words,
                ) {
                    Ok(plan) => {
                        shadow.accepted += 1;
                        let mut retired = false;
                        let mut i = 0;
                        while i < plan.len {
                            match plan.ops.get(i) {
                                Some(Some(NotifyOp::NotifyInterrupt { kind, .. }))
                                    if *kind == InterruptKind::CrtcVsync =>
                                {
                                    shadow.notifies += 1;
                                }
                                Some(Some(NotifyOp::CompleteFlip { .. })) => {
                                    shadow.completions += 1;
                                    retired = true;
                                }
                                _ => {}
                            }
                            i += 1;
                        }
                        // R2: only the proof that retired a flip
                        // advances the accepted baseline.
                        if retired {
                            if let Ok(s) = decode_notifier(notifier_class, &notifier_words) {
                                if s.status == NotifierStatus::Finished {
                                    shadow_accepted = Some(s.present_count);
                                }
                            }
                        }
                    }
                    Err(_) => {
                        shadow.shed += 1;
                    }
                }
            }
        }

        // Software-tick isolation: snapshot every counter, step, compare.
        if *op == Op::Ddi(DdiEvent::SoftwareTimerTick) {
            let before = snapshot(&m);
            let report = apply_op(&mut m, op);
            assert_eq!(report, StepReport::NONE);
            let after = snapshot(&m);
            assert_eq!(before, after, "software tick changed model state");
            continue;
        }

        let notified_before = m.notify_emitted();
        let accepted_before = m.hw_vblank_accepted();
        let shed_before = m.hw_vblank_shed();
        let held_before = m.wait_held_ms();
        let report = apply_op(&mut m, op);

        // Report/counter self-consistency.
        assert!(m.notify_emitted() >= notified_before);
        // Bounded held-time accounting: saturating, never decreases
        // (the model uses `saturating_add` and never resets it).
        assert!(m.wait_held_ms() >= held_before);
        if let Op::Ddi(DdiEvent::HardwareVblank { .. }) = *op {
            assert_eq!(
                m.hw_vblank_accepted(),
                accepted_before
                    + if report.notified > 0 || report.completed > 0 || report.latched > 0 {
                        1
                    } else {
                        0
                    }
            );
        }
        let _ = (accepted_before, shed_before);

        // Contract invariants.
        assert!(
            m.notify_emitted() <= m.hw_vblank_accepted(),
            "notify without accepted hardware retrace"
        );
        assert!(
            m.completions_notified() <= m.notify_emitted(),
            "OS-visible completion without CRTC_VSYNC notify"
        );
        assert!(
            m.completions_notified() + m.completions_latched_only() <= m.hw_vblank_accepted(),
            "more retires than accepted retraces"
        );
        assert!(m.flips().len() <= MAX_TRACKED_FLIPS);
        for flip in m.flips().iter().flatten() {
            assert!(
                matches!(
                    flip.state,
                    FlipState::Pending
                        | FlipState::LatchedAwaitingNotify
                        | FlipState::CompletedNotified
                        | FlipState::FailedHonest
                ),
                "unnamed flip state"
            );
        }
        // Every outcome/verdict is named and consistent.
        for flip in m.flips().iter().flatten() {
            let outcome = m.flip_outcome(flip.present_id);
            assert!(outcome.is_some());
            if flip.state == FlipState::CompletedNotified {
                assert_eq!(outcome, Some(FlipOutcome::CompletedNotified));
            }
            if flip.state == FlipState::FailedHonest {
                assert_eq!(outcome, Some(FlipOutcome::FailedHonest));
            }
        }
        match m.wait_verdict() {
            WaitVerdict::NoWaitOpen => {
                assert!(
                    !m.flips()
                        .iter()
                        .flatten()
                        .any(|f| f.is_flip && f.state != FlipState::CompletedNotified),
                    "NoWaitOpen with an incomplete context flip"
                );
            }
            WaitVerdict::Progressing => {
                assert!(
                    m.flips().iter().flatten().any(|f| f.is_flip
                        && matches!(
                            f.state,
                            FlipState::Pending | FlipState::LatchedAwaitingNotify
                        )),
                    "Progressing with nothing resumable"
                );
            }
            WaitVerdict::HeldSilentHang { .. } => {}
            WaitVerdict::AbandonedOnReset { failed } => {
                // A8: abandoned means closed — no Pending/Latched
                // context flip remains, and the count names exactly
                // the FailedHonest ones.
                assert!(
                    !m.flips().iter().flatten().any(|f| f.is_flip
                        && matches!(
                            f.state,
                            FlipState::Pending | FlipState::LatchedAwaitingNotify
                        )),
                    "AbandonedOnReset with an open flip"
                );
                let failed_now = m
                    .flips()
                    .iter()
                    .flatten()
                    .filter(|f| f.is_flip && f.state == FlipState::FailedHonest)
                    .count() as u32;
                assert_eq!(failed, failed_now, "abandoned count mismatch");
                assert!(failed > 0, "abandoned verdict with no failed flip");
            }
        }
        if m.vsync_enabled() {
            // Enabling reporting never creates completes out of thin air.
            assert!(m.completions_notified() <= m.notify_emitted());
        }
        let _ = FlipModelError::QueueFull; // touch the type (named rejections below)
        if let Some(err) = m.last_error() {
            assert!(matches!(
                err,
                FlipModelError::BadSource
                    | FlipModelError::NullAddress
                    | FlipModelError::BadPitch
                    | FlipModelError::QueueFull
                    | FlipModelError::FlipImmediateNotAdvertised
                    | FlipModelError::TrackerFull
            ));
        }
    }

    // Differential totals: the model's OS-visible counters equal the
    // independent chain recount of the same event stream.
    assert_eq!(m.notify_emitted(), shadow.notifies, "notify differential");
    assert_eq!(
        m.completions_notified() + m.completions_latched_only(),
        shadow.completions,
        "completion differential"
    );
    assert_eq!(
        m.hw_vblank_accepted(),
        shadow.accepted,
        "accepted differential"
    );
    // Model shed counter covers both chain sheds and A1 stale sheds.
    assert_eq!(
        m.hw_vblank_shed(),
        shadow.shed + shadow.stale,
        "shed differential"
    );
    assert_eq!(m.stale_proof_shed(), shadow.stale, "stale differential");
    // Bounded held-time accounting is checked per step (monotonic,
    // saturating); the bound itself is `HELD_MS_SATURATION`.

    let len = m.encode_state(&mut encode_buf);
    (shadow, encode_buf, len)
}

fn snapshot(m: &FlipCompletionModel) -> [u32; 16] {
    [
        m.chain().vblank(),
        m.chain().notified_vblank(),
        m.notify_emitted(),
        m.completions_notified(),
        m.completions_latched_only(),
        m.failed_honest(),
        m.tracker_full_refusals(),
        m.stale_proof_shed(),
        m.scanline_queries(),
        m.scanline_frozen_ticks(),
        m.hw_vblank_accepted(),
        m.hw_vblank_shed(),
        m.wait_held_ms(),
        m.silent_ticks(),
        m.last_scanline().0,
        m.last_scanline().1 as u32,
    ]
}

#[test]
fn fuzz_flip_completion_random_op_sequences() {
    for iter in 0..ITERATIONS {
        let mut prng = XorShift::new(0xF11B_C0DE ^ (iter as u64));
        let count = 1 + prng.below(MAX_EVENTS);
        let mut ops: Vec<Op> = Vec::with_capacity(count);
        // Seed a plausible world for a fraction of runs (armed + running
        // + enabled) so healthy paths are exercised too.
        if iter % 3 == 0 {
            ops.push(Op::Arm(0));
            ops.push(Op::Running(0, true));
            ops.push(Op::Ddi(DdiEvent::ControlInterrupt {
                source: VIDPN_SOURCE_ID,
                enable: true,
            }));
        }
        let mut queued: Vec<u64> = Vec::new();
        // Single token allocator stand-in (ruling M5): every program
        // in the run gets a unique minted id.
        let mut next_token = 1u64;
        for _ in 0..count {
            let mut op = gen_event(&mut prng, &queued);
            if let Op::Ddi(DdiEvent::SetVidPnSourceAddress {
                flip_token,
                address,
                ..
            }) = &mut op
            {
                *flip_token = next_token;
                next_token = next_token.wrapping_add(1);
                if *address != 0 {
                    queued.push(*address);
                }
            }
            ops.push(op);
        }

        let (_, encode1, len1) = run_checked(&ops);

        // Deterministic replay: byte-identical state.
        let mut replay = FlipCompletionModel::new(2200, 1125, 1080);
        for op in &ops {
            apply_op(&mut replay, op);
        }
        let mut encode2 = [0u8; 256];
        let len2 = replay.encode_state(&mut encode2);
        assert_eq!(len1, len2, "replay encode length (iter {iter})");
        assert_eq!(
            &encode1[..len1],
            &encode2[..len2],
            "replay diverged (iter {iter})"
        );
    }
}

/// Guest-evidence rehearsal as a fixed vector: flips into an adapter
/// with no hardware vblank source must stay a NAMED silent hang through
/// arbitrary software-tick floods and TDR ticks (the R1 user scenario).
#[test]
fn fuzz_flip_completion_guest_evidence_holds() {
    let mut m = FlipCompletionModel::new(2200, 1125, 1080);
    let _ = m.step(DdiEvent::SetVidPnSourceAddress {
        source: VIDPN_SOURCE_ID,
        segment: 1,
        address: 0x0050_0000,
        pitch_bytes: 7680,
        mode_change: true,
        flip_immediate: false,
        flip_token: 1,
        format: PresentFormat::B8G8R8A8,
    });
    let report = m.step(DdiEvent::SetVidPnSourceAddress {
        source: VIDPN_SOURCE_ID,
        segment: 1,
        address: 0x0051_0000,
        pitch_bytes: 7680,
        mode_change: false,
        flip_immediate: false,
        flip_token: 2,
        format: PresentFormat::B8G8R8A8,
    });
    assert_eq!(report.error, None);
    for _ in 0..TDR_DELAY_MS / 100 {
        assert_eq!(m.step(DdiEvent::SoftwareTimerTick), StepReport::NONE);
        m.step(DdiEvent::TdrTick { elapsed_ms: 100 });
    }
    assert!(m.wait_verdict().held());
    assert_eq!(m.notify_emitted(), 0);
    assert_eq!(m.completions_notified(), 0);
    // No TDR rescue: held past TdrDelay with no GPU work outstanding.
    assert!(m.wait_held_ms() >= TDR_DELAY_MS);
    assert!(m.wait_verdict().held());
}

#[test]
fn fuzz_flip_completion_healthy_path_holds() {
    // Armed + running + enabled: every flip with a matching latch proof
    // completes; the wait verdict cycles NoWaitOpen -> Progressing ->
    // NoWaitOpen and never HeldSilentHang.
    let mut m = FlipCompletionModel::new(2200, 1125, 1080);
    m.arm_head(0);
    m.set_head_running(0, true);
    m.step(DdiEvent::ControlInterrupt {
        source: VIDPN_SOURCE_ID,
        enable: true,
    });
    for k in 0..16u64 {
        let addr = 0x0050_0000 + 0x1_0000 * k;
        let report = m.step(DdiEvent::SetVidPnSourceAddress {
            source: VIDPN_SOURCE_ID,
            segment: 1,
            address: addr,
            pitch_bytes: 7680,
            mode_change: false,
            flip_immediate: false,
            flip_token: 1 + k,
            format: PresentFormat::B8G8R8A8,
        });
        assert_eq!(report.error, None);
        assert_eq!(m.wait_verdict(), WaitVerdict::Progressing);
        let report = m.step(DdiEvent::HardwareVblank {
            head: 0,
            hw_address: addr,
            notifier_class: NotifierClass::Ca7eWindow,
            // Advancing counts (A1 binding).
            notifier_words: finished_notifier_record((k + 1) as u8),
        });
        assert_eq!(report.notified, 1);
        assert_eq!(report.completed, 1);
        assert_eq!(m.wait_verdict(), WaitVerdict::NoWaitOpen);
        // The KMD DPC drains every vblank; without the drain the storm
        // guard sheds whole retraces after STORM_LIMIT (by design).
        m.step(DdiEvent::DpcDrained);
    }
    assert_eq!(m.notify_emitted(), 16);
    assert_eq!(m.completions_notified(), 16);
    assert_eq!(m.hw_vblank_shed(), 0);
}
