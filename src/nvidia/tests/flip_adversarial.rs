//! Adversarial counterexample for the gate-6 flip chain, Pi-K2 scope (G5-7 review).
//!
//! Pi-K2-scoped extract of [`61bfc71`]:src/nvidia/tests/flip_adversarial.rs —
//! only the A1 stale-notifier counterexample, which this lane owns and fixes.
//! The remaining counterexamples (A2 multi-flip head proof, A3 equal-timestamp
//! double latch, A4 synthetic latch, A5 kernel address source) travel with
//! their own lanes from the same commit; the full 5-test file assembles at
//! integration. `#[ignore]`d until the named fix lands; run with
//! `cargo test -p nv-win-core --test flip_adversarial -- --ignored`.
//!
//! Reviewed tips: flip_chain_model main c26e361+105bbeb, G5-4 08c9c74,
//! G5-5 54ba592 (461fd35/75e564b), Pi-K2 2ade6a3 (main 1582280).
//! Evidence: `[A]` static + `[V]` counterexample; no VM/H.

use nv_win_core::gpu::display::evo_notifier::NotifierClass;
use nv_win_core::gpu::display::flip_completion_model::{
    finished_notifier_record, DdiEvent, FlipCompletionModel, FlipOutcome, VIDPN_SOURCE_ID,
};
use nv_win_core::gpu::display::present_model::PresentFormat;

const VA0: u64 = 0x1000_2000;
const VA1: u64 = 0x1008_2000;
const PITCH: u32 = 7680;

/// ADV-1 (HIGH): a stale `Finished` notifier from flip 1 is accepted
/// as proof for flip 2. `decode_notifier` exposes `present_count`, but
/// `vblank_notify_model::hardware_vblank_inner` checks only `status`.
/// The second flip completes without a fresh UPDATE proof.
/// Fixed by the A1 freshness gate (`proof_is_fresh`): the replayed
/// count-1 snapshot sheds as stale before the chain.
#[test]
fn stale_finished_notifier_must_not_authorize_a_second_flip() {
    let mut m = FlipCompletionModel::new(2200, 1125, 1080);
    m.arm_head(0);
    m.set_head_running(0, true);
    m.step(DdiEvent::ControlInterrupt {
        source: VIDPN_SOURCE_ID,
        enable: true,
    });
    let mut tk = 1u64;
    let notifier = finished_notifier_record(1);

    let p1 = tk;
    tk += 1;
    let r = m.step(DdiEvent::SetVidPnSourceAddress {
        source: VIDPN_SOURCE_ID,
        segment: 1,
        address: VA0,
        pitch_bytes: PITCH,
        mode_change: false,
        flip_immediate: false,
        flip_token: p1,
        format: PresentFormat::B8G8R8A8,
    });
    assert_eq!(r.error, None);
    let r1 = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: VA0,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: notifier,
    });
    assert_eq!(r1.completed, 1);
    assert_eq!(m.flip_outcome(p1), Some(FlipOutcome::CompletedNotified));

    let p2 = tk;
    let r = m.step(DdiEvent::SetVidPnSourceAddress {
        source: VIDPN_SOURCE_ID,
        segment: 1,
        address: VA1,
        pitch_bytes: PITCH,
        mode_change: false,
        flip_immediate: false,
        flip_token: p2,
        format: PresentFormat::B8G8R8A8,
    });
    assert_eq!(r.error, None);
    // Same notifier record: present_count is still 1, i.e. this proof
    // predates flip 2's UPDATE.
    let r2 = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: VA1,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: notifier,
    });
    assert_eq!(
        r2.completed, 0,
        "stale Finished (present_count 1) must not complete flip 2"
    );
    assert_ne!(
        m.flip_outcome(p2),
        Some(FlipOutcome::CompletedNotified),
        "flip 2 completed without a fresh UPDATE proof"
    );
}
