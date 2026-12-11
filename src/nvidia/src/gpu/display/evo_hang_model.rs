//! Gate-5 5b hang classification for a never-finishing EVO UPDATE.
//!
//! The synchronous first modeset publishes an interlocked Core+Window
//! UPDATE pair and polls the channel notifiers through
//! [`super::evo_update_sequence::UpdateSequence`], which already bounds
//! each wait phase (`DEFAULT_POLL_BUDGET` snapshots) and lands in
//! `HoldForQuiescence` once a PUT was published. This module classifies
//! the terminal snapshot of that wait for the KMD: bounded poll, hold,
//! rollback, or await-confirmed-reset — delegating every terminal/budget
//! prediction to [`super::gate5_rollback_model::simulate_rollback`] so the
//! two models cannot disagree.
//!
//! KMD contract for a published-but-never-finished UPDATE:
//! - never free channels/pushbuffers/ISO/surface while quiescence is
//!   unproven (the engine may still fetch), and never arm the head or
//!   set visible;
//! - run the bounded rollback (`ProveQuiesce` allowance first): proven
//!   quiescence proceeds to teardown (Clean), unproven quiescence freezes
//!   every dependent holding as `Held` until a confirmed engine/GSP
//!   reset releases it;
//! - the gate returns to DENY and the journal seals locally even on
//!   `Held`; a synchronous modeset hang does not itself invoke TDR —
//!   dxgkrnl may later call `ResetFromTimeout`, which runs the same
//!   rollback through the power join.

#![forbid(unsafe_code)]

use super::evo_notifier::{NotifierError, NotifierStatus};
use super::evo_update_sequence::{CompletionFailure, Step, DEFAULT_POLL_BUDGET};
use super::gate5_rollback_model::{
    plan_budget_ms, release_after_confirmed_reset, simulate_rollback, ForwardStep, RollbackConfig,
    RollbackFault, Terminal, UndoStep,
};
use crate::gpu::stop_budget_model::STOP_BUDGET_MS;
use core::num::NonZeroU16;

/// Bounded quiescence allowance before teardown may proceed (the rollback
/// model's own `ProveQuiesce` per-step bound).
pub const QUIESCE_BUDGET_MS: u64 = UndoStep::ProveQuiesce.budget_ms();

/// What the snapshot proves about the wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HangClass {
    /// Core and Window notifiers finished (or the sequence completed).
    Complete,
    /// Still inside the poll budget; the engine may yet finish.
    InProgress,
    /// Failure before any PUT was published: nothing is in flight.
    PrePublishFailure,
    /// Published UPDATE, poll budget spent, notifier never left
    /// `NotBegun`: the channel never fetched (or GET never moved).
    PublishedTimeoutNoFetch,
    /// Published UPDATE, poll budget spent after `Begun`: the engine
    /// fetched but never finished the update.
    PublishedTimeoutFetchBegun,
    /// A notifier record decoded to an invalid status word.
    InvalidRecord,
    /// Transport/readback failure after publish (or at the publish step).
    TransportFailure,
}

/// Immediate KMD action for the classified snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HangAction {
    /// Proceed with the modeset (no hang).
    Proceed,
    /// Keep polling inside the remaining bounded snapshots.
    ContinueBoundedPoll,
    /// Nothing was published: run the rollback now.
    RollbackNow,
    /// A PUT is in flight: freeze frees, attempt only the bounded
    /// quiesce proof, then the rollback (which ends `Held` while
    /// quiescence stays unproven).
    HoldForQuiescence,
    /// Rollback ended `Held`: release only after a confirmed reset.
    AwaitConfirmedReset,
}

/// Caller-owned snapshot of one synchronous UPDATE wait. `put_published`
/// is the KMD's own record (it issued the PUT), cross-checked against the
/// sequence step; `completed_mask` is the rollback forward prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HangSnapshot {
    pub step: Step,
    pub failure: Option<CompletionFailure>,
    pub put_published: bool,
    pub polls_used: u16,
    pub last_status: Option<NotifierStatus>,
    pub completed_mask: u16,
    pub quiesce_proven: bool,
    pub verified_pushbuffer_retirement: bool,
}

/// Classification verdict: the class, the immediate action, and the
/// rollback model's own prediction (terminal, held/leaked masks, gate
/// state, spend) for the matching rollback attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HangVerdict {
    pub class: HangClass,
    pub action: HangAction,
    /// True when a PUT is in flight: no dependent free may run until
    /// quiescence is proven (or a confirmed reset releases the hold).
    pub must_hold_before_rollback: bool,
    /// Snapshots left in this wait phase before the hang declares.
    pub polls_remaining: u16,
    pub terminal: Option<Terminal>,
    pub held_mask: u32,
    pub leaked_mask: u32,
    /// Mask releasable by `release_after_confirmed_reset` when `Held`.
    pub release_after_reset_mask: u32,
    pub gate_returns_deny: bool,
    pub rollback_spent_ms: u64,
    pub poll_budget: u16,
    pub quiesce_budget_ms: u64,
    pub total_budget_ms: u64,
}

impl HangVerdict {
    /// True for the published-never-finished classes (5b hangs).
    pub const fn is_hang(self) -> bool {
        matches!(
            self.class,
            HangClass::PublishedTimeoutNoFetch
                | HangClass::PublishedTimeoutFetchBegun
                | HangClass::InvalidRecord
                | HangClass::TransportFailure
        ) && self.must_hold_before_rollback
    }
}

/// Bound classifier: per-phase poll snapshots plus the total rollback
/// budget (default `STOP_BUDGET_MS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HangClassifier {
    poll_budget: NonZeroU16,
    budget_ms: u64,
}

impl HangClassifier {
    pub const fn with_poll_budget(poll_budget: NonZeroU16, budget_ms: u64) -> Self {
        Self {
            poll_budget,
            budget_ms,
        }
    }

    pub const fn with_defaults() -> Self {
        Self {
            poll_budget: nz(DEFAULT_POLL_BUDGET),
            budget_ms: STOP_BUDGET_MS,
        }
    }

    const fn base(&self) -> HangVerdict {
        HangVerdict {
            class: HangClass::InProgress,
            action: HangAction::ContinueBoundedPoll,
            must_hold_before_rollback: false,
            polls_remaining: 0,
            terminal: None,
            held_mask: 0,
            leaked_mask: 0,
            release_after_reset_mask: 0,
            gate_returns_deny: false,
            rollback_spent_ms: 0,
            poll_budget: self.poll_budget.get(),
            quiesce_budget_ms: QUIESCE_BUDGET_MS,
            total_budget_ms: self.budget_ms,
        }
    }

    fn rollback_cfg(&self, verified: bool, fault: RollbackFault) -> RollbackConfig {
        RollbackConfig {
            budget_ms: self.budget_ms,
            verified_pushbuffer_retirement: verified,
            fault,
        }
    }

    /// Classify one wait snapshot. Pure and total: every snapshot shape
    /// yields a verdict, and published failures delegate the terminal
    /// prediction to `simulate_rollback(..., PutUnconfirmed, ...)`.
    pub fn classify(&self, snap: &HangSnapshot) -> HangVerdict {
        let mut v = self.base();
        let budget = self.poll_budget.get();
        v.polls_remaining = budget.saturating_sub(snap.polls_used);

        let finished =
            snap.step == Step::Complete || snap.last_status == Some(NotifierStatus::Finished);
        if finished && snap.failure.is_none() {
            v.class = HangClass::Complete;
            v.action = HangAction::Proceed;
            return v;
        }

        // A wait step is only reached after its publish succeeded inside
        // UpdateSequence, so those steps imply a published PUT even if
        // the caller's record lags.
        let wait_implies_published = matches!(
            snap.step,
            Step::WaitOwnershipNotifier
                | Step::WaitCoreNotifier
                | Step::WaitWindowNotifier
                | Step::ClearOwnershipNotifier
                | Step::ClearCoreNotifier
                | Step::FinishDpStream
                | Step::VerifyOwnership
                | Step::VerifyScanout
                | Step::HoldForQuiescence
        );
        let published = snap.put_published || wait_implies_published;
        let timed_out =
            snap.failure == Some(CompletionFailure::Timeout) || snap.polls_used >= budget;
        let invalid =
            snap.failure == Some(CompletionFailure::Notifier(NotifierError::InvalidStatus));
        let transport = snap.failure == Some(CompletionFailure::TransportOrReadback);

        if !published {
            if snap.failure.is_some() || snap.step == Step::Failed {
                v.class = HangClass::PrePublishFailure;
                v.action = HangAction::RollbackNow;
                let report = simulate_rollback(
                    snap.completed_mask,
                    Some(super::gate5_rollback_model::ForwardFailure::FailedAt(
                        failed_step_for(snap.step),
                    )),
                    &self.rollback_cfg(snap.verified_pushbuffer_retirement, RollbackFault::None),
                );
                v.terminal = Some(report.terminal);
                v.held_mask = report.held_mask;
                v.leaked_mask = report.leaked_mask;
                v.gate_returns_deny = report.gate_returns_deny;
                v.rollback_spent_ms = plan_budget_ms(&report.plan);
                return v;
            }
            return v; // InProgress pre-publish step.
        }

        if !(timed_out || invalid || transport || snap.failure.is_some()) {
            return v; // InProgress inside the poll budget.
        }

        v.class = if invalid {
            HangClass::InvalidRecord
        } else if transport {
            HangClass::TransportFailure
        } else if snap.last_status == Some(NotifierStatus::Begun) {
            HangClass::PublishedTimeoutFetchBegun
        } else {
            HangClass::PublishedTimeoutNoFetch
        };
        v.must_hold_before_rollback = true;
        let fault = if snap.quiesce_proven {
            RollbackFault::None
        } else {
            RollbackFault::QuiesceNeverProves
        };
        let report = simulate_rollback(
            snap.completed_mask,
            Some(super::gate5_rollback_model::ForwardFailure::PutUnconfirmed),
            &self.rollback_cfg(snap.verified_pushbuffer_retirement, fault),
        );
        v.terminal = Some(report.terminal);
        v.held_mask = report.held_mask;
        v.leaked_mask = report.leaked_mask;
        v.gate_returns_deny = report.gate_returns_deny;
        v.rollback_spent_ms = plan_budget_ms(&report.plan);
        v.release_after_reset_mask = if report.terminal == Terminal::Held {
            release_after_confirmed_reset(&report)
        } else {
            0
        };
        v.action = if report.terminal == Terminal::Held {
            HangAction::HoldForQuiescence
        } else if snap.quiesce_proven {
            HangAction::RollbackNow
        } else {
            HangAction::HoldForQuiescence
        };
        v
    }
}

const fn nz(v: u16) -> NonZeroU16 {
    match NonZeroU16::new(v) {
        Some(x) => x,
        None => NonZeroU16::MIN,
    }
}

/// Forward step a pre-publish failure is attributed to (journal parity
/// with the rollback model; terminal prediction is mask-driven).
const fn failed_step_for(step: Step) -> ForwardStep {
    match step {
        Step::ArmOwnershipNotifier
        | Step::PublishOwnershipUpdate
        | Step::PrepareDpStream
        | Step::ArmPairNotifiers => ForwardStep::AllocChannels,
        Step::PublishCoreUpdate | Step::WaitCoreNotifier => ForwardStep::PublishCore,
        Step::PublishWindowUpdate | Step::WaitWindowNotifier | Step::VerifyScanout => {
            ForwardStep::PublishWindow
        }
        _ => ForwardStep::PublishCore,
    }
}

/// Next action once a `Held` verdict's rollback has sealed: nothing may
/// be freed until the platform confirms the reset (then
/// `release_after_reset_mask` portions are CPU-released). Pure helper so
/// the KMD cannot skip the gate.
pub fn after_held(verdict: HangVerdict) -> HangAction {
    if verdict.terminal == Some(Terminal::Held) {
        HangAction::AwaitConfirmedReset
    } else {
        verdict.action
    }
}

#[cfg(test)]
#[path = "evo_hang_model/tests.rs"]
mod tests;
