//! G5-5e differential composition: `ScanoutPower` (present_model) x
//! `first_modeset_model` e2e stages x `gate5_rollback_model` interplay,
//! plus the 5b hang chain (`evo_update_sequence` timeout ->
//! `evo_hang_model` verdict -> rollback prediction -> power-join TDR).
//!
//! Evidence `[V]` offline only (no VM, no GPU): every e2e failure stage's
//! completed mask is replayed through the power join and compared
//! field-by-field with the e2e's own rollback report, and sleep/TDR/stop
//! are injected at every e2e stage boundary against `plan_for_event`.

use nv_win_core::gpu::display::evo_hang_model::{
    after_held, HangAction, HangClassifier, HangSnapshot,
};
use nv_win_core::gpu::display::evo_method_stream::WindowOwnership;
use nv_win_core::gpu::display::evo_notifier::NotifierStatus;
use nv_win_core::gpu::display::evo_update_sequence::{
    CompletionFailure, Event as SeqEvent, Step as SeqStep, SupervisorBackend, UpdateSequence,
    DEFAULT_POLL_BUDGET,
};
use nv_win_core::gpu::display::first_modeset_model::{
    run_full_ladder_e2e, E2eOutcome, E2eStage, ModesetConfig, ScriptedSink,
};
use nv_win_core::gpu::display::gate5_rollback_model::{
    plan_budget_ms, plan_for_event, ExternalEvent, ForwardStep, Terminal, UndoStep,
    ROLLBACK_BUDGET_MS,
};
use nv_win_core::gpu::display::present_model::{
    FlipRequest, InterruptKind, ModesetSessionAction, PresentFormat, ScanoutPower,
    ScanoutPowerError, SleepKind, SourceState,
};
use nv_win_core::gpu::power_lifecycle_model::{LifecycleError, LifecycleState};

const SURFACE_VA: u64 = 0x1000_2000;

fn flip(id: u64) -> FlipRequest {
    FlipRequest {
        present_id: id,
        address: SURFACE_VA,
        segment: 0,
        pitch_bytes: 7680,
        format: PresentFormat::X8R8G8B8,
    }
}

fn fresh_power() -> ScanoutPower {
    let mut p = ScanoutPower::with_default_budget(0x100, 2200, 1125, 1080);
    p.session
        .presenter
        .control_interrupt(InterruptKind::CrtcVsync, true);
    p
}

fn done(mask: u16, step: ForwardStep) -> bool {
    mask & step.bit() != 0
}

/// Drive the power join's session to the scanout state an e2e completed
/// mask implies: commit once anything ran, resident+address after the
/// ISO pin, one queued flip while pinned, latched+visible at the final
/// step.
fn drive_to_mask(p: &mut ScanoutPower, mask: u16) {
    if mask == 0 {
        return;
    }
    p.commit(0).unwrap();
    if done(mask, ForwardStep::AllocIsoResources) {
        p.note_resident(0, true).unwrap();
        p.set_address(0, 0, SURFACE_VA).unwrap();
        p.queue_flip(0, flip(77), 1).unwrap();
        if done(mask, ForwardStep::SetVisible) {
            p.vblank(0).unwrap();
            assert_eq!(p.session.presenter.take_completion(0), Some(77));
            p.set_visibility(0, true).unwrap();
        }
    }
}

fn stage_failed_step(stage: E2eStage) -> ForwardStep {
    match stage {
        E2eStage::HwGateDeny => ForwardStep::HwGateAllow,
        E2eStage::Aux => ForwardStep::SinkPowerD0,
        E2eStage::RmTrain => ForwardStep::DpCtrlTrain,
        E2eStage::ScanoutBind => ForwardStep::AllocIsoResources,
        E2eStage::MethodEncode => ForwardStep::ArmNotifiers,
        E2eStage::HwVblank => ForwardStep::ArmHead,
        E2eStage::FlipLatch => ForwardStep::SetVisible,
    }
}

fn all_stage_reports() -> Vec<(Option<E2eStage>, u16)> {
    let mut out = Vec::new();
    for stage in [
        E2eStage::HwGateDeny,
        E2eStage::Aux,
        E2eStage::RmTrain,
        E2eStage::ScanoutBind,
        E2eStage::MethodEncode,
        E2eStage::HwVblank,
        E2eStage::FlipLatch,
    ] {
        let rep = run_full_ladder_e2e(
            &ModesetConfig::panel_opted_in(),
            &ScriptedSink::success(),
            Some(stage),
        );
        assert_eq!(rep.outcome, E2eOutcome::Failed { stage }, "{stage:?}");
        out.push((Some(stage), rep.completed_mask));
    }
    let rep = run_full_ladder_e2e(
        &ModesetConfig::panel_opted_in(),
        &ScriptedSink::success(),
        None,
    );
    assert_eq!(rep.outcome, E2eOutcome::Complete);
    assert!(done(rep.completed_mask, ForwardStep::SetVisible));
    out.push((None, rep.completed_mask));
    out
}

#[test]
fn fail_prefix_equivalence_vs_e2e_rollback() {
    // [V] For every e2e failure stage, ScanoutPower::fail_modeset_with_mask
    // on the e2e's exact completed mask reproduces its rollback report
    // (terminal, spend, gate) and leaves the session BasicDisplay-safe.
    for stage in [
        E2eStage::HwGateDeny,
        E2eStage::Aux,
        E2eStage::RmTrain,
        E2eStage::ScanoutBind,
        E2eStage::MethodEncode,
        E2eStage::HwVblank,
        E2eStage::FlipLatch,
    ] {
        let rep = run_full_ladder_e2e(
            &ModesetConfig::panel_opted_in(),
            &ScriptedSink::success(),
            Some(stage),
        );
        let rollback = rep.rollback.expect("failed e2e carries rollback");
        let mask = rep.completed_mask;
        assert_eq!(rollback.completed_mask, mask, "{stage:?}");

        let mut p = fresh_power();
        drive_to_mask(&mut p, mask);
        let before = p.remaining_ms();
        let outcome = p
            .fail_modeset_with_mask(mask, stage_failed_step(stage), 0)
            .unwrap();
        assert_eq!(outcome.terminal, rollback.terminal, "{stage:?}");
        assert_eq!(outcome.terminal, Terminal::Clean, "{stage:?}");
        assert_eq!(
            outcome.spent_ms,
            plan_budget_ms(&rollback.plan),
            "{stage:?}"
        );
        assert!(outcome.spent_ms <= ROLLBACK_BUDGET_MS, "{stage:?}");
        assert_eq!(p.remaining_ms(), before - outcome.spent_ms, "{stage:?}");
        if mask == 0 {
            // Gate never taken: e2e reports deny-by-default; the join
            // reports "not returned" (it never opened). Both read DENY.
            assert!(rep.gate_deny_after, "{stage:?}");
            assert!(!outcome.gate_returns_deny, "{stage:?}");
        } else {
            assert_eq!(
                outcome.gate_returns_deny, rollback.gate_returns_deny,
                "{stage:?}"
            );
            assert_eq!(outcome.gate_returns_deny, rep.gate_deny_after, "{stage:?}");
        }
        let pinned = done(mask, ForwardStep::AllocIsoResources);
        assert_eq!(
            outcome.action,
            if pinned {
                ModesetSessionAction::Teardown
            } else {
                ModesetSessionAction::None
            },
            "{stage:?}"
        );
        let src = &p.session.presenter.sources[0];
        assert_eq!(src.programmed_address, 0, "{stage:?}");
        assert!(!src.visible, "{stage:?}");
        assert_eq!(src.pending_len, 0, "{stage:?}");
        assert!(p.session.check_invariants(0), "{stage:?}");
    }
}

#[test]
fn sleep_tdr_stop_at_every_e2e_stage() {
    // [V] At every e2e stage boundary (each failure stage plus the happy
    // path), sleep/TDR/stop injected through ScanoutPower agree with the
    // rollback interplay planner's lifecycle outcomes, and the session
    // lands in the defined safe state for that event.
    for (stage, mask) in all_stage_reports() {
        // --- Sleep (S3): intent preserved, programming gated, no frees.
        let mut p = fresh_power();
        drive_to_mask(&mut p, mask);
        let was_visible = p.session.presenter.sources[0].visible;
        let was_committed = p.session.is_committed(0);
        p.sleep(SleepKind::S3).unwrap();
        assert_eq!(p.lifecycle, LifecycleState::SleepingD3, "{stage:?}");
        assert_eq!(p.session.is_committed(0), was_committed, "{stage:?}");
        assert_eq!(
            p.session.presenter.sources[0].visible, was_visible,
            "{stage:?}"
        );
        assert!(!p.session.is_resident(0), "{stage:?}");
        assert_eq!(p.session.presenter.sources[0].pending_len, 0, "{stage:?}");
        assert_eq!(
            p.queue_flip(0, flip(78), 1),
            Err(ScanoutPowerError::Lifecycle(LifecycleError::BadTransition)),
            "{stage:?}"
        );
        let plan = plan_for_event(
            ExternalEvent::PowerD3,
            mask,
            LifecycleState::RunningD0,
            true,
        );
        assert_eq!(
            plan.lifecycle_after,
            LifecycleState::TransitioningD3,
            "{stage:?}"
        );
        assert!(plan.head_saved_for_resume, "{stage:?}");
        assert!(
            !plan.bad_transition && !plan.guest_restart_required,
            "{stage:?}"
        );
        // The power path blanks but frees nothing engine-owned.
        for step in [
            UndoStep::FreeSurfacePin,
            UndoStep::FreeNotifierDma,
            UndoStep::FreeIsoCtxdma,
            UndoStep::TeardownEvoChannels,
        ] {
            assert!(!plan.undo.contains(step), "{stage:?}:{step:?}");
        }
        p.wake().unwrap();
        assert_eq!(p.lifecycle, LifecycleState::RunningD0, "{stage:?}");
        assert!(p.session.check_invariants(0), "{stage:?}");

        // --- TDR reset/restart: reset keeps scanout, restart freshens.
        let mut p = fresh_power();
        drive_to_mask(&mut p, mask);
        p.reset_from_timeout().unwrap();
        assert_eq!(p.lifecycle, LifecycleState::TdrResetting, "{stage:?}");
        assert_eq!(
            p.session.presenter.sources[0].programmed_address,
            if done(mask, ForwardStep::AllocIsoResources) {
                SURFACE_VA
            } else {
                0
            },
            "{stage:?}"
        );
        let plan = plan_for_event(
            ExternalEvent::TdrReset,
            mask,
            LifecycleState::RunningD0,
            true,
        );
        assert_eq!(
            plan.lifecycle_after,
            LifecycleState::TdrResetting,
            "{stage:?}"
        );
        assert!(!plan.bad_transition, "{stage:?}");
        assert!(
            plan_budget_ms(&plan.undo) <= ROLLBACK_BUDGET_MS,
            "{stage:?}"
        );
        p.restart_from_timeout().unwrap();
        assert_eq!(p.lifecycle, LifecycleState::RunningD0, "{stage:?}");
        assert_eq!(
            p.session.presenter.sources[0],
            SourceState::new(),
            "{stage:?}"
        );
        let plan = plan_for_event(
            ExternalEvent::TdrRestart,
            0,
            LifecycleState::TdrResetting,
            true,
        );
        assert_eq!(plan.lifecycle_after, LifecycleState::RunningD0, "{stage:?}");

        // --- StopDevice: Stopped (merged complete) with fresh session.
        let mut p = fresh_power();
        drive_to_mask(&mut p, mask);
        p.stop_device().unwrap();
        assert_eq!(p.lifecycle, LifecycleState::Stopped, "{stage:?}");
        assert_eq!(
            p.session.presenter.sources[0],
            SourceState::new(),
            "{stage:?}"
        );
        assert!(!p.session.is_committed(0), "{stage:?}");
        let plan = plan_for_event(
            ExternalEvent::StopDevice,
            mask,
            LifecycleState::RunningD0,
            true,
        );
        assert_eq!(plan.lifecycle_after, LifecycleState::Stopping, "{stage:?}");
        assert!(!plan.bad_transition, "{stage:?}");
        assert!(p.session.check_invariants(0), "{stage:?}");
    }
}

fn prefix_through(last: ForwardStep) -> u16 {
    let mut mask = 0u16;
    let mut i = 0usize;
    while i <= last.index() {
        if let Some(s) = ForwardStep::from_index(i) {
            mask |= s.bit();
        }
        i += 1;
    }
    mask
}

#[test]
fn hang_chain_update_sequence_to_classifier_to_power_join() {
    // [V] The full 5b chain: a real UpdateSequence driven to its bounded
    // Window-wait timeout lands in HoldForQuiescence; the classifier
    // reads that snapshot as Held (quiescence unproven) or Clean
    // (proven); the power join's TDR reset then keeps the last latched
    // scanout while dropping the in-flight flip.
    let mut seq = UpdateSequence::new(
        WindowOwnership::AssignedToHead,
        SupervisorBackend::RmInternal,
    );
    for _ in 0..3 {
        seq.observe(SeqEvent::ActionSucceeded).unwrap();
    }
    // PrepareDpStream -> ArmPairNotifiers -> PublishCoreUpdate consumed
    // above (3 advances from PrepareDpStream); publish Window next.
    seq.observe(SeqEvent::ActionSucceeded).unwrap();
    assert_eq!(seq.step(), SeqStep::WaitCoreNotifier);
    seq.observe(SeqEvent::CoreNotifier(NotifierStatus::Finished))
        .unwrap();
    assert_eq!(seq.step(), SeqStep::ClearCoreNotifier);
    seq.observe(SeqEvent::ActionSucceeded).unwrap();
    seq.observe(SeqEvent::ActionSucceeded).unwrap();
    assert_eq!(seq.step(), SeqStep::WaitWindowNotifier);

    // Poll NotBegun until the sequence's own bound expires.
    let mut polls = 0u16;
    while seq.step() == SeqStep::WaitWindowNotifier && polls < 10_000 {
        seq.observe(SeqEvent::WindowNotifier(NotifierStatus::NotBegun))
            .unwrap();
        polls += 1;
    }
    assert_eq!(seq.step(), SeqStep::HoldForQuiescence);
    assert_eq!(seq.failure(), Some(CompletionFailure::Timeout));
    assert!(polls <= DEFAULT_POLL_BUDGET, "bounded wait, polls={polls}");

    let mask = prefix_through(ForwardStep::PublishWindow);
    let classifier = HangClassifier::with_defaults();
    let snap = HangSnapshot {
        step: seq.step(),
        failure: seq.failure(),
        put_published: true,
        polls_used: DEFAULT_POLL_BUDGET,
        last_status: Some(NotifierStatus::NotBegun),
        completed_mask: mask,
        quiesce_proven: false,
        verified_pushbuffer_retirement: true,
    };
    let verdict = classifier.classify(&snap);
    assert!(verdict.is_hang());
    assert_eq!(verdict.terminal, Some(Terminal::Held));
    assert_eq!(after_held(verdict), HangAction::AwaitConfirmedReset);
    assert!(verdict.gate_returns_deny);

    let mut proven = snap;
    proven.quiesce_proven = true;
    let verdict = classifier.classify(&proven);
    assert_eq!(verdict.terminal, Some(Terminal::Clean));
    assert_eq!(verdict.action, HangAction::RollbackNow);

    // Power-join side of the same instant: a latched, visible source
    // with a queued flip; TDR reset entry keeps the frame on screen.
    let mut p = fresh_power();
    p.commit(0).unwrap();
    p.note_resident(0, true).unwrap();
    p.set_address(0, 0, SURFACE_VA).unwrap();
    p.set_visibility(0, true).unwrap();
    p.queue_flip(0, flip(79), 1).unwrap();
    p.reset_from_timeout().unwrap();
    assert_eq!(p.lifecycle, LifecycleState::TdrResetting);
    assert_eq!(p.session.presenter.sources[0].pending_len, 0);
    assert_eq!(
        p.session.presenter.sources[0].programmed_address,
        SURFACE_VA
    );
    assert!(p.session.presenter.sources[0].visible);
    assert!(p.session.check_invariants(0));
}
