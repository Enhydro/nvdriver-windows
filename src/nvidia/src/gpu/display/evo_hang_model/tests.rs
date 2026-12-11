//! Tests for `evo_hang_model` (`[A]` vectors + differential sweep, no VM/H).
use super::*;
use crate::gpu::display::evo_notifier::{NotifierError, NotifierStatus};
use crate::gpu::display::evo_update_sequence::{CompletionFailure, Step};
use crate::gpu::display::gate5_rollback_model::{
    plan_budget_ms, release_after_confirmed_reset, simulate_rollback, ForwardFailure, ForwardStep,
    Resource, RollbackConfig, RollbackFault, Terminal,
};
use crate::gpu::stop_budget_model::STOP_BUDGET_MS;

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

fn snap(step: Step) -> HangSnapshot {
    HangSnapshot {
        step,
        failure: None,
        put_published: false,
        polls_used: 0,
        last_status: None,
        completed_mask: prefix_through(ForwardStep::PublishWindow),
        quiesce_proven: false,
        verified_pushbuffer_retirement: true,
    }
}

#[test]
fn in_progress_inside_budget_continues() {
    // [V] Begun status with snapshots left: bounded continue, no rollback.
    let c = HangClassifier::with_defaults();
    let mut s = snap(Step::WaitWindowNotifier);
    s.put_published = true;
    s.polls_used = 199;
    s.last_status = Some(NotifierStatus::Begun);
    let v = c.classify(&s);
    assert_eq!(v.class, HangClass::InProgress);
    assert_eq!(v.action, HangAction::ContinueBoundedPoll);
    assert_eq!(v.polls_remaining, 1);
    assert_eq!(v.terminal, None);
    assert!(!v.is_hang());
}

#[test]
fn published_timeout_no_fetch_holds_held() {
    // [V] 5b core case: PUT published, notifier never left NotBegun,
    // budget spent, quiescence unproven -> hold, rollback ends Held with
    // every engine-touched holding pinned and the gate back to DENY.
    let c = HangClassifier::with_defaults();
    let mut s = snap(Step::WaitCoreNotifier);
    s.put_published = true;
    s.failure = Some(CompletionFailure::Timeout);
    s.polls_used = 200;
    s.last_status = Some(NotifierStatus::NotBegun);
    let v = c.classify(&s);
    assert_eq!(v.class, HangClass::PublishedTimeoutNoFetch);
    assert_eq!(v.action, HangAction::HoldForQuiescence);
    assert_eq!(after_held(v), HangAction::AwaitConfirmedReset);
    assert!(v.must_hold_before_rollback);
    assert!(v.is_hang());
    assert_eq!(v.terminal, Some(Terminal::Held));
    for r in [
        Resource::EvoChannels,
        Resource::PushBuffers,
        Resource::SurfacePin,
        Resource::IsoCtxdma,
        Resource::NotifierDma,
    ] {
        assert_ne!(v.held_mask & r.bit(), 0, "{r:?} must stay held");
    }
    assert_eq!(v.release_after_reset_mask, v.held_mask);
    assert!(v.gate_returns_deny);
    assert_eq!(v.quiesce_budget_ms, 250);
    assert_eq!(v.poll_budget, 200);
    assert_eq!(v.total_budget_ms, STOP_BUDGET_MS);
}

#[test]
fn published_timeout_fetch_begun_proven_quiesce_rolls_back() {
    // [V] Engine fetched (Begun) and quiescence later proves: the hold
    // still applies before rollback, but teardown then proceeds Clean.
    let c = HangClassifier::with_defaults();
    let mut s = snap(Step::WaitWindowNotifier);
    s.put_published = true;
    s.failure = Some(CompletionFailure::Timeout);
    s.polls_used = 200;
    s.last_status = Some(NotifierStatus::Begun);
    s.quiesce_proven = true;
    let v = c.classify(&s);
    assert_eq!(v.class, HangClass::PublishedTimeoutFetchBegun);
    assert!(v.must_hold_before_rollback);
    assert_eq!(v.action, HangAction::RollbackNow);
    assert_eq!(v.terminal, Some(Terminal::Clean));
    assert_eq!(v.held_mask, 0);
    assert_eq!(v.release_after_reset_mask, 0);
}

#[test]
fn invalid_record_published_holds() {
    // [V] Invalid status bits after publish: same hold discipline.
    let c = HangClassifier::with_defaults();
    let mut s = snap(Step::WaitWindowNotifier);
    s.put_published = true;
    s.failure = Some(CompletionFailure::Notifier(NotifierError::InvalidStatus));
    let v = c.classify(&s);
    assert_eq!(v.class, HangClass::InvalidRecord);
    assert_eq!(v.action, HangAction::HoldForQuiescence);
    assert_eq!(v.terminal, Some(Terminal::Held));
    assert!(v.is_hang());
}

#[test]
fn prepublish_failure_rolls_back_without_hold() {
    // [V] Transport failure before any PUT: no hold required, rollback
    // proceeds from the completed prefix.
    let c = HangClassifier::with_defaults();
    let mut s = snap(Step::ArmPairNotifiers);
    s.failure = Some(CompletionFailure::TransportOrReadback);
    s.completed_mask = prefix_through(ForwardStep::AssignSor);
    let v = c.classify(&s);
    assert_eq!(v.class, HangClass::PrePublishFailure);
    assert_eq!(v.action, HangAction::RollbackNow);
    assert!(!v.must_hold_before_rollback);
    assert!(!v.is_hang());
    assert_eq!(v.terminal, Some(Terminal::Clean));
    assert!(v.rollback_spent_ms <= STOP_BUDGET_MS);
}

#[test]
fn complete_proceeds() {
    // [V] Finished sequence: proceed, no rollback prediction.
    let c = HangClassifier::with_defaults();
    let mut s = snap(Step::Complete);
    s.last_status = Some(NotifierStatus::Finished);
    let v = c.classify(&s);
    assert_eq!(v.class, HangClass::Complete);
    assert_eq!(v.action, HangAction::Proceed);
    assert_eq!(v.terminal, None);
}

#[test]
fn differential_vs_simulate_rollback_all_masks() {
    // [V] For every completed mask and both quiesce outcomes, the
    // classifier's published-timeout prediction is byte-equal to the
    // rollback model's own simulate_rollback(PutUnconfirmed) report.
    let c = HangClassifier::with_defaults();
    let mut mask = 0u32;
    while mask <= u16::MAX as u32 {
        for quiesce_proven in [false, true] {
            let mut s = snap(Step::WaitWindowNotifier);
            s.put_published = true;
            s.failure = Some(CompletionFailure::Timeout);
            s.polls_used = 200;
            s.last_status = Some(if mask & 1 == 0 {
                NotifierStatus::NotBegun
            } else {
                NotifierStatus::Begun
            });
            s.completed_mask = mask as u16;
            s.quiesce_proven = quiesce_proven;
            let v = c.classify(&s);
            let fault = if quiesce_proven {
                RollbackFault::None
            } else {
                RollbackFault::QuiesceNeverProves
            };
            let report = simulate_rollback(
                mask as u16,
                Some(ForwardFailure::PutUnconfirmed),
                &RollbackConfig {
                    budget_ms: STOP_BUDGET_MS,
                    verified_pushbuffer_retirement: true,
                    fault,
                },
            );
            assert_eq!(v.terminal, Some(report.terminal), "mask {mask:#06x}");
            assert_eq!(v.held_mask, report.held_mask, "mask {mask:#06x}");
            assert_eq!(v.leaked_mask, report.leaked_mask, "mask {mask:#06x}");
            assert_eq!(
                v.gate_returns_deny, report.gate_returns_deny,
                "mask {mask:#06x}"
            );
            assert_eq!(
                v.rollback_spent_ms,
                plan_budget_ms(&report.plan),
                "mask {mask:#06x}"
            );
            let expect_release = if report.terminal == Terminal::Held {
                release_after_confirmed_reset(&report)
            } else {
                0
            };
            assert_eq!(
                v.release_after_reset_mask, expect_release,
                "mask {mask:#06x}"
            );
            assert!(v.rollback_spent_ms <= STOP_BUDGET_MS, "mask {mask:#06x}");
        }
        mask += 1;
    }
}
