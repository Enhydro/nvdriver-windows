//! Adversarial counterexamples for the gate-6 flip chain (G5-7 review).
//!
//! These are REVIEW tests: each one encodes the desired invariant and
//! fails on the reviewed tips until the named fix lands. They are
//! `#[ignore]`d so the normal workspace suite stays green; run them
//! with `cargo test -p nv-win-core --test flip_adversarial -- --ignored`.
//!
//! Reviewed tips: flip_chain_model main c26e361+105bbeb, G5-4 08c9c74,
//! G5-5 54ba592 (461fd35/75e564b), Pi-K2 2ade6a3 (main 1582280).
//! Evidence: `[A]` static + `[V]` counterexample; no VM/H.

#[path = "support/source_pins.rs"]
mod source_pins;

use nv_win_core::gpu::display::evo_notifier::NotifierClass;
use nv_win_core::gpu::display::flip_chain_model::{
    CompletionKind, FlipChain, FlipChainBatch, FlipChainError, FlipChainOutcome,
    FlipChainTokenState, FlipSubmit, FlipTiming, HardwareVblank, SyncMode,
};
use nv_win_core::gpu::display::flip_completion_model::{
    finished_notifier_record, DdiEvent, FlipCompletionModel, FlipOutcome, VIDPN_SOURCE_ID,
};
use nv_win_core::gpu::display::present_model::{FlipRequest, InterruptKind, PresentFormat};
use nv_win_core::gpu::display::scanout_backing::ScanoutBacking;
use nv_win_core::gpu::display::scanout_presenter::{
    accept_proven_vblank, AtomicVblankLatch, PresenterConfig, ScanoutPresenter, SubmitOutcome,
};
use nv_win_core::gpu::display::vblank_notify_model::{
    NotifyOp, NotifyPlan, VblankNotifyChain, VIDPN_TARGET_ID_SOURCE0,
};

const VA0: u64 = 0x1000_2000;
const VA1: u64 = 0x1008_2000;
const PITCH: u32 = 7680;

fn timing() -> FlipTiming {
    FlipTiming {
        active_width: 1920,
        active_height: 1080,
        htotal: 2200,
        vtotal: 1125,
        vactive: 1080,
        pixel_clock_khz: 148_500,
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

fn chain3() -> FlipChain {
    let mut c = FlipChain::new(0, 3, timing()).unwrap();
    for (i, va) in [VA0, VA1].iter().enumerate() {
        c.register_buffer(i, backing(i as u64 + 1, *va)).unwrap();
        c.note_buffer_resident(i, true).unwrap();
    }
    c
}

fn submit(c: &mut FlipChain, buffer: usize, va: u64) -> u64 {
    let result = c
        .submit_with_head(FlipSubmit {
            buffer,
            address: va,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
            sync: SyncMode::VsyncLocked,
        })
        .unwrap();
    if result.became_head {
        c.note_program_accepted(result.token).unwrap();
    }
    result.token
}

fn hw(ts: u64, boundary: bool, proven_address: u64) -> HardwareVblank {
    HardwareVblank {
        ts_ns: ts,
        vsync_boundary: boundary,
        proven_address,
    }
}

fn completions(batch: &FlipChainBatch) -> [(u64, CompletionKind); 8] {
    let mut out = [(0u64, CompletionKind::Cancelled); 8];
    let mut n = 0;
    let mut i = 0;
    while i < batch.len {
        if let Some(FlipChainOutcome::Complete(done)) = batch.get(i) {
            if n < 8 {
                out[n] = (done.token, done.kind);
                n += 1;
            }
        }
        i += 1;
    }
    out
}

/// ADV-1 (HIGH): a stale `Finished` notifier from flip 1 is accepted
/// as proof for flip 2. `decode_notifier` exposes `present_count`, but
/// `vblank_notify_model::hardware_vblank_inner` checks only `status`.
/// The second flip completes without a fresh UPDATE proof.
/// Fixed by the A1 freshness gate (`proof_is_fresh` in
/// `flip_completion_model`): the replayed count-1 snapshot sheds as
/// stale before the chain.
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
        format: PresentFormat::X8R8G8B8,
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
        format: PresentFormat::X8R8G8B8,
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

/// ADV-2 (HIGH): the kernel's proven-address source is the latest
/// `SetVidPnSourceAddress` (`vblank_chain::tracked_address`), not the
/// flip-chain queue head (`next_latch_address`). With two queued flips
/// A then B, a retrace that proves B is rejected against head A, and
/// the vblank is still notified. A is never latched.
#[test]
#[ignore = "ADV-2: assertion inverted; a retrace proving VA1 must NOT complete the queued head VA0 (see retrace_for_the_latest_address_must_not_complete_the_queued_head). Orchestrator ruling pending."]
fn multi_flip_queue_must_prove_the_head_address() {
    let mut c = chain3();
    let t1 = submit(&mut c, 0, VA0);
    let t2 = submit(&mut c, 1, VA1);
    assert_eq!((t1, t2), (1, 2));

    // The KMD's tracked_address is the latest source address (B). The
    // queued head is A. A valid hardware retrace proves B.
    let b = c
        .on_hardware_vblank(hw(100, true, VA1))
        .expect("valid vblank with the latest tracked address");
    assert_eq!(completions(&b)[0], (1, CompletionKind::Flipped));
    assert_eq!(c.last_emitted_token(), 1);
    assert_eq!(
        c.token_state(t2),
        Some(nv_win_core::gpu::display::flip_chain_model::FlipChainTokenState::Queued)
    );
}

/// ADV-3 (HIGH): `vblank_chain::drain_to_notify` samples QPC once per
/// DPC drain, so every queued ring event carries the same `ts_ns`.
/// `FlipChain` accepts equal timestamps and latches one flip per event,
/// so a delayed DPC that coalesces two vblanks completes two flips at
/// one timestamp. The model needs a per-vblank sequence, or the kernel
/// must dedupe/assign distinct timestamps.
#[test]
fn equal_timestamp_duplicate_events_must_not_flip_twice() {
    let mut c = chain3();
    let _t1 = submit(&mut c, 0, VA0);
    let _t2 = submit(&mut c, 1, VA1);
    let b1 = c.on_hardware_vblank(hw(100, true, VA0)).unwrap();
    assert_eq!(completions(&b1)[0].0, 1);
    let b2 = c.on_hardware_vblank(hw(100, true, VA1)).unwrap();
    assert_eq!(
        completions(&b2)[0].0,
        0,
        "same vblank timestamp must not latch a second flip"
    );
}

/// ADV-4 (FIXED, A4+N2): the latch is token-gated — no raw set exists;
/// only a token minted by an accepted `hardware_vblank_proven` can be
/// claimed, and the facade drains claim contents, never a
/// caller-supplied address.
#[test]
fn synthetic_latch_must_not_complete_a_flip() {
    let cfg = PresenterConfig {
        opt_in_present: true,
        prev_boot_abrupt: false,
        ack_crash: false,
        ctx_dma: 0x1234,
        ctxdma_base: 0,
    };
    let mut p = ScanoutPresenter::new(0, 0, VIDPN_TARGET_ID_SOURCE0, 3, timing(), cfg).unwrap();
    p.register_buffer(0, backing(1, VA0)).unwrap();
    p.note_buffer_resident(0, true).unwrap();
    p.set_primary_address(1, VA0).unwrap();
    let g = p.consult_gate();
    assert_eq!(
        g.decision,
        nv_win_core::hw_gate::GateDecision::Allow,
        "test setup: opt-in gate must open"
    );
    let prog = match p.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => p,
        other => panic!("expected Programmed, got {other:?}"),
    };
    if prog.became_head {
        p.note_program_accepted(prog.token).unwrap();
    }

    // No token exists: empty latch drains nothing, fence stays 0.
    let latch = AtomicVblankLatch::new();
    assert_eq!(p.drain_latch(&latch).unwrap(), None);

    // Unproven attempts mint nothing: wrong address, unfinished record.
    let mut chain = VblankNotifyChain::new(VIDPN_TARGET_ID_SOURCE0, 2200, 1125, 1080);
    chain.arm_head(0).unwrap();
    chain.set_head_running(0, true).unwrap();
    chain.control_interrupt(InterruptKind::CrtcVsync, true);
    chain
        .queue_flip(FlipRequest {
            present_id: 1,
            address: VA0,
            segment: 0,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
        })
        .unwrap();
    let finished = [0x8000_0301u32, 1, 0x1000, 0];
    assert!(accept_proven_vblank(
        &mut chain,
        0,
        VA1,
        NotifierClass::C67dCore,
        &finished,
        100,
        true
    )
    .is_err());
    let begun = [0x4000_0301u32, 1, 0x1000, 0];
    assert!(accept_proven_vblank(
        &mut chain,
        0,
        VA0,
        NotifierClass::C67dCore,
        &begun,
        100,
        true
    )
    .is_err());
    assert_eq!(p.drain_latch(&latch).unwrap(), None);
    assert_eq!(p.current_fence(), 0, "no proven token, no completion");

    // Genuine accept mints; claim + drain completes exactly once. The
    // wrong-address record above was consumed (OQ-W1), so this proof
    // carries the next update's count.
    let genuine = [0x8000_0302u32, 1, 0x1000, 0];
    let token = accept_proven_vblank(
        &mut chain,
        0,
        VA0,
        NotifierClass::C67dCore,
        &genuine,
        100,
        true,
    )
    .unwrap();
    assert!(latch.claim(&token));
    let batch = p.drain_latch(&latch).unwrap().expect("proven latch");
    assert_eq!(completions(&batch)[0], (1, CompletionKind::Flipped));
    assert_eq!(p.drain_latch(&latch).unwrap(), None, "exactly once");
}

/// ADV-5 (STATIC): the kernel must not pass the latest tracked address
/// to the flip chain. This is the code-level companion to ADV-2.
#[test]
fn kernel_proven_address_comes_from_the_flip_chain_head() {
    let src = source_pins::source("kernel-wddm/src/vblank_chain.rs");
    assert!(
        src.contains("next_latch_address()"),
        "vblank_chain must prove the queued flip-chain head address"
    );
}

/// A2 (corrected expectation, added in the G5-4 fold): with A queued as the
/// head, a retrace proving the later address B is refused, and A stays queued
/// with B behind it. Only a retrace proving A completes A. This is the
/// behavior the proven-address gate requires; ADV-2's original assertion
/// expected B to complete A, which is the opposite.
#[test]
fn retrace_for_the_latest_address_must_not_complete_the_queued_head() {
    let mut c = chain3();
    let t1 = submit(&mut c, 0, VA0);
    let t2 = submit(&mut c, 1, VA1);
    assert_eq!(
        c.on_hardware_vblank(hw(100, true, VA1)).unwrap_err(),
        FlipChainError::NotHardwareVblank
    );
    assert_eq!(c.token_state(t1), Some(FlipChainTokenState::Queued));
    assert_eq!(c.token_state(t2), Some(FlipChainTokenState::Queued));
    let b = c
        .on_hardware_vblank(hw(100, true, VA0))
        .expect("the queued head's own address proves it");
    assert_eq!(completions(&b)[0], (t1, CompletionKind::Flipped));
}

/// N3 source audit (added in the G5-4 fold): the kernel's single HardwareVblank
/// construction uses the documented constant, never a literal `true`.
#[test]
fn kernel_vsync_boundary_is_the_documented_constant() {
    let src = source_pins::source("kernel-wddm/src/vblank_chain.rs");
    assert!(src.contains("vsync_boundary: CRTC_VSYNC_IS_BOUNDARY"));
    assert!(!src.contains("vsync_boundary: true"));
}

/// ADV-4 residual (G5-7 re-audit): the facade's public raw
/// `on_vblank(HardwareVblank)` path is gone — completion requires a
/// `ProvenVblankToken`. A token minted for a DIFFERENT address is
/// refused by the chain's proven-address gate; a genuine token for
/// the staged flip completes exactly once.
#[test]
fn public_raw_on_vblank_must_not_complete_without_proof() {
    let cfg = PresenterConfig {
        opt_in_present: true,
        prev_boot_abrupt: false,
        ack_crash: false,
        ctx_dma: 0x1234,
        ctxdma_base: 0,
    };
    let mut p = ScanoutPresenter::new(0, 0, 0x100, 3, timing(), cfg).unwrap();
    p.register_buffer(0, backing(1, VA0)).unwrap();
    p.note_buffer_resident(0, true).unwrap();
    p.set_primary_address(1, VA0).unwrap();
    let g = p.consult_gate();
    assert_eq!(g.decision, nv_win_core::hw_gate::GateDecision::Allow);
    let prog = match p.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => p,
        other => panic!("expected Programmed, got {other:?}"),
    };
    if prog.became_head {
        p.note_program_accepted(prog.token).unwrap();
    }

    // A token proven for VA1 (wrong address for the staged VA0 flip)
    // is refused: no completion, fence unchanged.
    let mut chain = VblankNotifyChain::new(0x100, 2200, 1125, 1080);
    chain.arm_head(0).unwrap();
    chain.set_head_running(0, true).unwrap();
    chain.control_interrupt(InterruptKind::CrtcVsync, true);
    chain
        .queue_flip(FlipRequest {
            present_id: 1,
            address: VA1,
            segment: 0,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
        })
        .unwrap();
    let finished = [0x8000_0301u32, 1, 0x1000, 0];
    let wrong = accept_proven_vblank(
        &mut chain,
        0,
        VA1,
        NotifierClass::C67dCore,
        &finished,
        100,
        true,
    )
    .unwrap();
    assert!(p.on_vblank(&wrong).is_err());
    assert_eq!(p.current_fence(), 0);

    // The VA0 token completes the staged flip exactly once. The first
    // record was consumed by the VA1 proof (OQ-W1), so this proof
    // carries the next update's count.
    chain
        .queue_flip(FlipRequest {
            present_id: 2,
            address: VA0,
            segment: 0,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
        })
        .unwrap();
    let next = [0x8000_0302u32, 1, 0x1000, 0];
    let token = accept_proven_vblank(
        &mut chain,
        0,
        VA0,
        NotifierClass::C67dCore,
        &next,
        200,
        true,
    )
    .unwrap();
    let batch = p.on_vblank(&token).unwrap();
    assert_eq!(completions(&batch)[0], (1, CompletionKind::Flipped));
    assert_eq!(p.current_fence(), 1);
}

fn plan_has_notify(plan: &NotifyPlan) -> bool {
    let mut i = 0;
    while i < plan.len {
        if let Some(Some(NotifyOp::NotifyInterrupt { .. })) = plan.ops.get(i) {
            return true;
        }
        i += 1;
    }
    false
}

fn plan_completes(plan: &NotifyPlan, id: u64, addr: u64) -> bool {
    let mut i = 0;
    while i < plan.len {
        if let Some(Some(NotifyOp::CompleteFlip {
            present_id,
            address,
        })) = plan.ops.get(i)
        {
            if *present_id == id && *address == addr {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// OQ-W1 (HIGH, chain-level A1 residual): the authoritative
/// `hardware_vblank_inner` proof gate accepted a stale FINISHED record
/// for a *later* flip. The A1 freshness gate lives in
/// `flip_completion_model`; the KMD DPC calls the chain directly, so
/// direct chain callers were unprotected. Flip 2 targets a different
/// address, so the address check cannot help: the admitted address is
/// the software-tracked expectation, not a hardware readback tying the
/// record to flip 2's UPDATE. Fixed by the chain-level, flip-scoped
/// `last_flip_proof_count` binding (`ChainError::StaleNotifier`).
#[test]
fn stale_finished_record_must_not_authorize_a_later_flip_at_the_chain() {
    let mut c = VblankNotifyChain::new(VIDPN_TARGET_ID_SOURCE0, 2200, 1125, 1080);
    c.arm_head(0).unwrap();
    c.set_head_running(0, true).unwrap();
    c.control_interrupt(InterruptKind::CrtcVsync, true);
    // count 7: flip 1's UPDATE completion.
    let record = finished_notifier_record(7);

    c.queue_flip(FlipRequest {
        present_id: 1,
        address: VA0,
        segment: 1,
        pitch_bytes: PITCH,
        format: PresentFormat::X8R8G8B8,
    })
    .unwrap();
    let first = c
        .hardware_vblank_proven_ts(0, VA0, NotifierClass::Ca7eWindow, &record, 100)
        .expect("flip 1 proves on its own record");
    assert!(plan_completes(&first, 1, VA0));

    c.queue_flip(FlipRequest {
        present_id: 2,
        address: VA1,
        segment: 1,
        pitch_bytes: PITCH,
        format: PresentFormat::X8R8G8B8,
    })
    .unwrap();
    // The same record: present_count is still 7, so flip 2's UPDATE
    // cannot have completed (a completion would advance/re-arm the
    // record). Completing flip 2 here proves it from stale evidence.
    let second = c.hardware_vblank_proven_ts(0, VA1, NotifierClass::Ca7eWindow, &record, 200);
    assert!(
        !matches!(&second, Ok(plan) if plan_completes(plan, 2, VA1)),
        "stale Finished (present_count 7) must not complete flip 2"
    );
}

/// OQ-W1 steady-state guard: with nothing queued, retraces may reuse
/// the last Finished record for CRTC_VSYNC. A per-retrace freshness
/// rule would starve DWM's vblank waits between presents, because the
/// record only advances when a new UPDATE completes. This test must
/// pass before and after the chain-level binding.
#[test]
fn completed_record_still_notifies_retraces_with_nothing_pending() {
    let mut c = VblankNotifyChain::new(VIDPN_TARGET_ID_SOURCE0, 2200, 1125, 1080);
    c.arm_head(0).unwrap();
    c.set_head_running(0, true).unwrap();
    c.control_interrupt(InterruptKind::CrtcVsync, true);
    let record = finished_notifier_record(7);

    c.queue_flip(FlipRequest {
        present_id: 1,
        address: VA0,
        segment: 1,
        pitch_bytes: PITCH,
        format: PresentFormat::X8R8G8B8,
    })
    .unwrap();
    let first = c
        .hardware_vblank_proven_ts(0, VA0, NotifierClass::Ca7eWindow, &record, 100)
        .expect("flip 1 proves on its own record");
    assert!(plan_completes(&first, 1, VA0));

    // Steady state: no flip queued, the record is still the last
    // completed UPDATE. The pure-model caller explicitly claims idle
    // (the chain's unset default is fail-closed).
    c.set_flip_retire_pending(false);
    let idle = c
        .hardware_vblank_proven_ts(0, VA0, NotifierClass::Ca7eWindow, &record, 200)
        .expect("idle retrace on the current scanout address is proven");
    assert!(plan_has_notify(&idle), "idle retrace must still notify");
}
