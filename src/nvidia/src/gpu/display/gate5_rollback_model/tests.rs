//! Offline unit tests for `gate5_rollback_model` (evidence `[V]`).
use super::*;
use crate::gpu::power_lifecycle_model::LifecycleState;

fn full() -> u16 {
    prefix_mask(ForwardStep::COUNT)
}

fn idx(plan: &UndoPlan, step: UndoStep) -> usize {
    plan.index_of(step).expect("step in plan")
}

#[test]
fn full_plan_is_exactly_the_pinned_16_step_order() {
    let plan = plan_undo(full());
    let expected = [
        UndoStep::DisarmVblankChain,
        UndoStep::MaskInterrupts,
        UndoStep::BlankHead,
        UndoStep::ProveQuiesce,
        UndoStep::TeardownEvoChannels,
        UndoStep::UnregisterPushBuffers,
        UndoStep::FreeSurfacePin,
        UndoStep::FreeNotifierDma,
        UndoStep::FreeIsoCtxdma,
        UndoStep::FreeRootCaps,
        UndoStep::SorDpPowerDown,
        UndoStep::ClearDpConfigStream,
        UndoStep::ClearLinkConfig,
        UndoStep::AuxPowerD3,
        UndoStep::ReturnGateDeny,
        UndoStep::SealJournal,
    ];
    assert_eq!(plan.len, expected.len());
    let mut i = 0;
    while i < expected.len() {
        assert_eq!(plan.get(i), Some(expected[i]), "plan[{i}]");
        i += 1;
    }
    assert_eq!(plan_budget_ms(&plan), 2285);
    assert!(plan_budget_ms(&plan) < ROLLBACK_BUDGET_MS);
}

#[test]
fn prefix_masks_and_plan_lengths() {
    assert!(is_prefix(0));
    assert!(is_prefix(full()));
    assert!(!is_prefix(0b101));
    assert_eq!(prefix_mask(0), 0);
    assert_eq!(plan_undo(0).len, 1); // SealJournal only
    assert_eq!(plan_undo(0).get(0), Some(UndoStep::SealJournal));
    // Gate first (v2 order): prefix 1 is just the latch.
    let p1 = plan_undo(prefix_mask(1));
    assert_eq!(p1.len, 2); // ReturnGateDeny, SealJournal
    assert!(p1.contains(UndoStep::ReturnGateDeny));
    // Through SinkPowerD0 (k=4): FreeRoot, ClearLinkConfig, AuxD3,
    // ReturnGateDeny, Seal. No training/stream teardown yet.
    let p4 = plan_undo(prefix_mask(4));
    assert_eq!(p4.len, 5);
    assert!(!p4.contains(UndoStep::TeardownEvoChannels));
    assert!(!p4.contains(UndoStep::SorDpPowerDown));
    assert!(!p4.contains(UndoStep::ClearDpConfigStream));
    // Through ArmNotifiers (k=10): no publish yet, no blank/quiesce.
    let p10pre = plan_undo(prefix_mask(10));
    assert!(!p10pre.contains(UndoStep::BlankHead));
    assert!(!p10pre.contains(UndoStep::ProveQuiesce));
    assert!(p10pre.contains(UndoStep::MaskInterrupts));
    assert!(p10pre.contains(UndoStep::ReturnGateDeny));
    assert!(p10pre.contains(UndoStep::ClearDpConfigStream));
    // Through PublishCore (k=11): blank + quiesce appear.
    let p10 = plan_undo(prefix_mask(11));
    assert!(p10.contains(UndoStep::BlankHead));
    assert!(p10.contains(UndoStep::ProveQuiesce));
    assert!(!p10.contains(UndoStep::DisarmVblankChain));
}

#[test]
fn property_every_forward_failure_point_unwinds_clean() {
    let mut k = 0;
    while k <= ForwardStep::COUNT {
        let failure = ForwardStep::from_index(k).map(ForwardFailure::FailedAt);
        let rep = simulate_rollback(prefix_mask(k), failure, &RollbackConfig::clean());
        assert_eq!(rep.terminal, Terminal::Clean, "k={k}");
        assert!(fully_unwound(&rep), "k={k}");
        assert_eq!(rep.remaining_mask(), 0, "k={k}");
        assert_eq!(rep.held_mask, 0, "k={k}");
        assert_eq!(rep.leaked_mask, 0, "k={k}");
        // Gate latch taken iff HwGateAllow (index 8) completed.
        assert_eq!(rep.gate_returns_deny, k > 0, "k={k}");
        assert_eq!(rep.vblank_at_seal, 0, "k={k}");
        assert_eq!(
            rep.journal.sealed(),
            Some(JournalStatus::SealedClean),
            "k={k}"
        );
        assert_eq!(rep.journal.last_unclosed(), None, "k={k}");
        assert_eq!(rep.total_elapsed_ms, plan_budget_ms(&rep.plan), "k={k}");
        assert!(rep.total_elapsed_ms <= ROLLBACK_BUDGET_MS, "k={k}");
        let mut i = 0;
        while i < rep.records_len {
            assert_eq!(
                rep.records[i].map(|r| r.outcome),
                Some(StepOutcome::Ok),
                "k={k} record {i}"
            );
            i += 1;
        }
        k += 1;
    }
}

#[test]
fn property_every_undo_step_failure_never_frees_under_live_engine() {
    let steps = [
        UndoStep::BlankHead,
        UndoStep::ProveQuiesce,
        UndoStep::TeardownEvoChannels,
        UndoStep::UnregisterPushBuffers,
        UndoStep::FreeSurfacePin,
        UndoStep::FreeNotifierDma,
        UndoStep::FreeIsoCtxdma,
        UndoStep::FreeRootCaps,
        UndoStep::SorDpPowerDown,
        UndoStep::ClearDpConfigStream,
        UndoStep::ClearLinkConfig,
        UndoStep::AuxPowerD3,
    ];
    for step in steps {
        let cfg = RollbackConfig {
            fault: RollbackFault::FailStep(step),
            ..RollbackConfig::clean()
        };
        let rep = simulate_rollback(full(), None, &cfg);
        assert_eq!(rep.vblank_at_seal, 0, "{step:?}");
        assert!(rep.gate_returns_deny, "{step:?}");
        assert_eq!(
            rep.journal.sealed(),
            Some(rep.terminal.journal_status()),
            "{step:?}"
        );
        assert_eq!(
            rep.record_for(step).map(|r| r.outcome),
            Some(StepOutcome::Failed),
            "{step:?}"
        );
        // No stale notify: chain disarmed first, always.
        assert_eq!(
            rep.record_for(UndoStep::DisarmVblankChain)
                .map(|r| r.outcome),
            Some(StepOutcome::Ok),
            "{step:?}"
        );
        match step {
            UndoStep::BlankHead
            | UndoStep::ProveQuiesce
            | UndoStep::TeardownEvoChannels
            | UndoStep::UnregisterPushBuffers => {
                assert_eq!(rep.terminal, Terminal::Held, "{step:?}");
                assert_ne!(rep.held_mask, 0, "{step:?}");
                assert_eq!(rep.leaked_mask, 0, "{step:?}");
                // Channels/surface stay pinned while held.
                assert_ne!(rep.held_mask & Resource::SurfacePin.bit(), 0, "{step:?}");
                assert_eq!(
                    release_after_confirmed_reset(&rep),
                    rep.held_mask,
                    "{step:?}"
                );
            }
            _ => {
                assert_eq!(rep.terminal, Terminal::LeakedSafe, "{step:?}");
                assert_eq!(rep.held_mask, 0, "{step:?}");
                assert_ne!(rep.leaked_mask, 0, "{step:?}");
                assert!(rep.terminal.recoverable_without_guest_restart(), "{step:?}");
            }
        }
    }
}

#[test]
fn put_unconfirmed_requires_quiesce_before_teardown() {
    // Prefix through HwGateAllow; PublishCore PUT attempted, unconfirmed.
    let rep = simulate_rollback(
        prefix_mask(10),
        Some(ForwardFailure::PutUnconfirmed),
        &RollbackConfig::clean(),
    );
    assert_eq!(rep.terminal, Terminal::Clean);
    assert!(rep.plan.contains(UndoStep::ProveQuiesce));
    assert!(idx(&rep.plan, UndoStep::BlankHead) < idx(&rep.plan, UndoStep::TeardownEvoChannels));
    // Quiesce never proves: Held, channels+surface pinned, gate denied.
    let cfg = RollbackConfig {
        fault: RollbackFault::QuiesceNeverProves,
        ..RollbackConfig::clean()
    };
    let held = simulate_rollback(prefix_mask(10), Some(ForwardFailure::PutUnconfirmed), &cfg);
    assert_eq!(held.terminal, Terminal::Held);
    assert_ne!(held.held_mask & Resource::EvoChannels.bit(), 0);
    assert_ne!(held.held_mask & Resource::SurfacePin.bit(), 0);
    assert!(held.gate_returns_deny);
    assert_eq!(held.vblank_at_seal, 0);
    assert_eq!(
        held.record_for(UndoStep::TeardownEvoChannels)
            .map(|r| r.outcome),
        Some(StepOutcome::HeldStop)
    );
}

#[test]
fn unverified_pushbuffer_retirement_holds() {
    let cfg = RollbackConfig {
        verified_pushbuffer_retirement: false,
        ..RollbackConfig::clean()
    };
    let rep = simulate_rollback(full(), None, &cfg);
    assert_eq!(rep.terminal, Terminal::Held);
    assert_ne!(rep.held_mask & Resource::PushBuffers.bit(), 0);
    assert_eq!(
        rep.record_for(UndoStep::UnregisterPushBuffers)
            .map(|r| r.outcome),
        Some(StepOutcome::Failed)
    );
}

#[test]
fn budget_expiry_skips_bounded_but_local_steps_still_run() {
    // Slow channel teardown blows the 5 s budget for later legs.
    let cfg = RollbackConfig {
        fault: RollbackFault::SlowStep(UndoStep::TeardownEvoChannels, 10_000),
        ..RollbackConfig::clean()
    };
    let rep = simulate_rollback(full(), None, &cfg);
    assert_eq!(rep.terminal, Terminal::LeakedSafe);
    assert_eq!(
        rep.first_skipped_step,
        Some(UndoStep::UnregisterPushBuffers)
    );
    // Local tail always runs: gate returns to DENY, journal seals.
    assert!(rep.gate_returns_deny);
    assert_eq!(rep.journal.sealed(), Some(JournalStatus::SealedLeaked));
    assert_eq!(rep.vblank_at_seal, 0);
    assert_ne!(rep.leaked_mask & Resource::PushBuffers.bit(), 0);
    assert_ne!(rep.leaked_mask & Resource::SurfacePin.bit(), 0);
    assert!(rep.terminal.recoverable_without_guest_restart());
    // Zero budget: every bounded step skips, locals still seal.
    let zero = RollbackConfig {
        budget_ms: 0,
        ..RollbackConfig::clean()
    };
    let rep0 = simulate_rollback(full(), None, &zero);
    assert_eq!(rep0.terminal, Terminal::LeakedSafe);
    assert!(rep0.gate_returns_deny);
    assert_eq!(
        rep0.record_for(UndoStep::DisarmVblankChain)
            .map(|r| r.outcome),
        Some(StepOutcome::Ok)
    );
    assert_eq!(rep0.vblank_at_seal, 0);
}

#[test]
fn journal_write_ahead_bisects_hung_step_and_encoding_is_stable() {
    let mut j = RollbackJournal::new();
    assert_eq!(j.record(20, JournalStatus::Intent, 10, 0b111), Some(0));
    let _ = j.record(20, JournalStatus::Ok, 12, 0b111);
    let _ = j.record(21, JournalStatus::Intent, 12, 0b111);
    // Step 21 hung: its intent is unclosed.
    let hung = j.last_unclosed().expect("hung step");
    assert_eq!(hung.step_id, 21);
    assert_eq!(hung.status, JournalStatus::Intent);
    let _ = j.record(21, JournalStatus::Failed, 30, 0b111);
    assert_eq!(j.last_unclosed(), None);
    let _ = j.record(30, JournalStatus::SealedClean, 31, 0b111);
    assert_eq!(j.sealed(), Some(JournalStatus::SealedClean));
    assert_eq!(j.record(20, JournalStatus::Ok, 32, 0), None); // sealed immutable
    let mut buf = [0u8; JOURNAL_BYTES];
    let n = encode_journal(&j, &mut buf);
    assert_eq!(n, 5 * JOURNAL_ENTRY_BYTES); // intent+ok, intent+failed, seal
                                            // Entry 0: seq=0 LE, step=20 LE, status Intent=0, reserved 0.
    assert_eq!(
        &buf[0..16],
        &[0, 0, 0, 0, 20, 0, 0, 0, 10, 0, 0, 0, 0b111, 0, 0, 0]
    );
    // Truncated output never overruns.
    let mut tiny = [0u8; 5];
    assert!(encode_journal(&j, &mut tiny) <= 5);
    // Ring wrap: unclosed intent survives past cap.
    let mut w = RollbackJournal::new();
    let mut s = 0;
    while s < 70 {
        let _ = w.record(16, JournalStatus::Ok, s, 0);
        s += 1;
    }
    assert_eq!(w.len(), JOURNAL_CAP);
    assert_eq!(w.total_written(), 70);
    let _ = w.record(26, JournalStatus::Intent, 70, 0);
    assert_eq!(w.last_unclosed().map(|e| e.step_id), Some(26));
}

#[test]
fn journal_worst_case_fits_cap_and_klog_fields_pack() {
    // Full clean attempt: 14 fwd intents+outcomes, 16 undo pairs, seal.
    let rep = simulate_rollback(full(), None, &RollbackConfig::clean());
    assert!(rep.journal.total_written() <= JOURNAL_CAP as u32);
    assert_eq!(rep.journal.total_written(), 61);
    let (a, b, c, d) = klog_fields(20, JournalStatus::Ok, 123, 0x1fff, 4900);
    assert_eq!(a, 20 | (1 << 16));
    assert_eq!((b, c, d), (123, 0x1fff, 4900));
    assert_eq!(KLOG_TAG_ROLLBACK, b"G5Rb");
    assert_eq!(KLOG_TAG_JOURNAL, b"G5Jnl");
    assert_eq!(KLOG_TAG_FAILURE, b"G5Fail");
}

#[test]
fn interplay_tdr_stop_d3_surprise() {
    let run = LifecycleState::RunningD0;
    // TDR reset while head running: full rollback, never restore head.
    let tdr = plan_for_event(ExternalEvent::TdrReset, full(), run, false);
    assert!(!tdr.bad_transition && !tdr.guest_restart_required);
    assert_eq!(tdr.lifecycle_after, LifecycleState::TdrResetting);
    assert!(!tdr.head_saved_for_resume);
    assert_eq!(tdr.undo.len, plan_undo(full()).len);
    // Restart with resources gone -> RunningD0; with holdings -> stay.
    let ok = plan_for_event(
        ExternalEvent::TdrRestart,
        0,
        LifecycleState::TdrResetting,
        false,
    );
    assert_eq!(ok.lifecycle_after, LifecycleState::RunningD0);
    let stuck = plan_for_event(
        ExternalEvent::TdrRestart,
        full(),
        LifecycleState::TdrResetting,
        false,
    );
    assert_eq!(stuck.lifecycle_after, LifecycleState::TdrResetting);
    // Stop/remove: full bounded rollback, Stopping.
    for ev in [ExternalEvent::StopDevice, ExternalEvent::RemoveDevice] {
        let p = plan_for_event(ev, full(), run, false);
        assert!(!p.bad_transition && !p.guest_restart_required, "{ev:?}");
        assert_eq!(p.lifecycle_after, LifecycleState::Stopping, "{ev:?}");
        assert_eq!(p.undo.len, 16, "{ev:?}");
    }
    // D3 entry: only disarm/mask/blank prefix; holdings retained.
    let d3 = plan_for_event(ExternalEvent::PowerD3, full(), run, true);
    assert!(d3.head_saved_for_resume);
    assert!(d3.undo.contains(UndoStep::BlankHead));
    assert!(!d3.undo.contains(UndoStep::TeardownEvoChannels));
    assert_eq!(d3.lifecycle_after, LifecycleState::TransitioningD3);
    // Resume valid: disarm+mask only. Invalid: full rollback.
    let resume = plan_for_event(
        ExternalEvent::PowerD0Resume,
        full(),
        LifecycleState::SleepingD3,
        true,
    );
    assert!(resume.undo.contains(UndoStep::DisarmVblankChain));
    assert!(!resume.undo.contains(UndoStep::TeardownEvoChannels));
    let resume_bad = plan_for_event(
        ExternalEvent::PowerD0Resume,
        full(),
        LifecycleState::SleepingD3,
        false,
    );
    assert!(resume_bad.undo.contains(UndoStep::TeardownEvoChannels));
    assert!(!resume_bad.head_saved_for_resume);
    // Surprise removal: CPU-only steps, no requires_gpu step.
    let sr = plan_for_event(ExternalEvent::SurpriseRemoval, full(), run, false);
    assert_eq!(sr.lifecycle_after, LifecycleState::SurpriseRemoved);
    let mut i = 0;
    while i < sr.undo.len {
        let s = sr.undo.get(i).expect("step");
        assert!(!s.requires_gpu(), "{s:?}");
        i += 1;
    }
    assert!(sr.undo.contains(UndoStep::DisarmVblankChain));
    assert!(sr.undo.contains(UndoStep::SealJournal));
    // Bad transition: TDR reset from Stopped.
    let bad = plan_for_event(
        ExternalEvent::TdrReset,
        full(),
        LifecycleState::Stopped,
        false,
    );
    assert!(bad.bad_transition && bad.guest_restart_required);
    assert_eq!(bad.undo.len, 0);
}

#[test]
fn determinism_two_runs_identical() {
    let a = simulate_rollback(full(), None, &RollbackConfig::clean());
    let b = simulate_rollback(full(), None, &RollbackConfig::clean());
    assert_eq!(a, b);
    let mut ba = [0u8; JOURNAL_BYTES];
    let mut bb = [0u8; JOURNAL_BYTES];
    let na = encode_journal(&a.journal, &mut ba);
    let nb = encode_journal(&b.journal, &mut bb);
    assert_eq!((na, &ba[..na]), (nb, &bb[..nb]));
}
