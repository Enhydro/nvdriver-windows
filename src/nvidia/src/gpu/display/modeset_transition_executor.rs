//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` executor seam for
//! gate-6c mode transitions (G6-12): drives a
//! [`super::modeset_matrix_model::TransitionPlan`] against an
//! host-supplied RM link, with `hw_gate` deny-by-default, per-step
//! budgets, the DPLib `TrainState` loop for retrains, write-ahead
//! journaling (G5-6 `Gate5Journal`), and prefix rollback on any
//! failure/hang/stop. The KMD lead drives this from CommitVidPn in a
//! later step; the KMD-side `RmLink` impl owns real GSP-RM calls.
//! Evidence **[A]** composition of the gate-5 models; **[V]** tests.

use super::gate5_rm_sequence_model::{
    advance_train, classify_hung_call, rollback_plan, HungVerdict, Step, StepKind, TrainNext,
    TrainOutcome, TrainState, TrainType, MAX_STEPS,
};
use super::gate5_rollback_model::{ForwardStep, JournalStatus, RollbackJournal};
use super::modeset_matrix_model::TransitionPlan;
use crate::hw_gate::{evaluate_gate, GateDecision, GateInputs};

/// Result of one non-training RM control issue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepReply {
    pub ok: bool,
    pub elapsed_ms: u32,
}

/// Result of one DP_CTRL training attempt (RM-side outcome).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrainReply {
    pub status_ok: bool,
    pub retry_ms: u32,
    pub err: u32,
}

/// Host RM/GSP surface the executor drives. Implementations must be
/// PASSIVE_LEVEL-safe in the KMD; the offline fakes are pure scripts.
pub trait RmLink {
    fn issue(&mut self, step: &Step) -> StepReply;
    fn train_attempt(&mut self, cmd: u32, data: u32) -> TrainReply;
}

/// Terminal outcome of one transition execution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModesetOutcome {
    /// Forward plan completed; new mode is live.
    Applied,
    /// A step failed/hung/stopped; rollback of the completed prefix
    /// completed cleanly (previous mode restored).
    RolledBack,
    /// `hw_gate` denied: no RM step was issued.
    Denied,
    /// Forward step failed and rollback did not complete cleanly;
    /// holdings retained (Held) until confirmed reset/teardown.
    Failed(StepKind),
}

/// Execution report (bounded, no heap).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExecutionReport {
    pub outcome: ModesetOutcome,
    pub train_attempts: u32,
    pub train_delay_ms: u32,
    pub elapsed_ms: u32,
    pub rollback_steps: u32,
    pub final_link_bw_code: u32,
    pub final_lanes: u32,
}

fn forward_step(kind: StepKind) -> Option<ForwardStep> {
    match kind {
        StepKind::AllocDisplayCommon | StepKind::AllocNvc670Display => {
            Some(ForwardStep::AllocRootCaps)
        }
        StepKind::AssignSor => Some(ForwardStep::AssignSor),
        StepKind::AuxSinkPowerD0 => Some(ForwardStep::SinkPowerD0),
        StepKind::DpCtrlTrain => Some(ForwardStep::DpCtrlTrain),
        StepKind::DpConfigStream => Some(ForwardStep::ConfigStream),
        _ => None,
    }
}

/// Execute `plan` against `rm`. `stop_after` simulates StopDevice/TDR
/// arriving between steps: when the forward index reaches it, the
/// transition aborts into rollback before issuing that step.
/// Journal is sealed exactly once (Clean/Leaked/Held by outcome).
pub fn execute_transition(
    rm: &mut dyn RmLink,
    plan: &TransitionPlan,
    gate: &GateInputs,
    journal: &mut RollbackJournal,
    train_type: TrainType,
    fec_requested: bool,
    stop_after: Option<usize>,
) -> ExecutionReport {
    let mut report = ExecutionReport {
        outcome: ModesetOutcome::Denied,
        train_attempts: 0,
        train_delay_ms: 0,
        elapsed_ms: 0,
        rollback_steps: 0,
        final_link_bw_code: plan.target_rate.dpcd_code() as u32,
        final_lanes: u32::from(plan.target_lanes),
    };
    let gate_id = ForwardStep::HwGateAllow.index() as u16;
    let _ = journal.record(gate_id, JournalStatus::Intent, 0, 0);
    if evaluate_gate(gate).decision != GateDecision::Allow {
        let _ = journal.record(gate_id, JournalStatus::Failed, 0, 0);
        let _ = journal.record(0, JournalStatus::SealedHeld, 0, 0);
        return report;
    }
    let _ = journal.record(gate_id, JournalStatus::Ok, 0, 0);

    let steps = &plan.steps;
    let mut completed = [false; MAX_STEPS];
    let mut failed_kind: Option<StepKind> = None;
    for (idx, step) in steps.steps.iter().take(steps.len).enumerate() {
        if stop_after == Some(idx) {
            failed_kind = Some(step.kind);
            break;
        }
        let fwd = forward_step(step.kind);
        if let Some(f) = fwd {
            let _ = journal.record(f.index() as u16, JournalStatus::Intent, 0, step.cmd());
        }
        let ok;
        if step.kind == StepKind::DpCtrlTrain {
            let mut st = TrainState::new(
                u32::from(plan.target_lanes),
                plan.target_rate.dpcd_code() as u32,
                train_type,
                fec_requested,
            );
            loop {
                let (cmd, data) = match st.attempt_words() {
                    Ok(w) => w,
                    Err(_) => {
                        ok = false;
                        break;
                    }
                };
                let reply = rm.train_attempt(cmd, data);
                report.train_attempts = report.train_attempts.saturating_add(1);
                report.elapsed_ms = report.elapsed_ms.saturating_add(300);
                if classify_hung_call(step.kind, 300) == HungVerdict::OverBudgetSaturated {
                    ok = false;
                    break;
                }
                match advance_train(&mut st, reply.status_ok, reply.retry_ms, reply.err, true) {
                    TrainNext::RetrySame { delay_ms } => {
                        report.train_delay_ms = report.train_delay_ms.saturating_add(delay_ms);
                        report.elapsed_ms = report.elapsed_ms.saturating_add(delay_ms);
                    }
                    TrainNext::FallbackAttempt => {}
                    TrainNext::Done(o) => {
                        ok = o != TrainOutcome::Failed;
                        report.final_link_bw_code = st.link_bw_code();
                        report.final_lanes = st.lane_count();
                        break;
                    }
                }
            }
        } else {
            let reply = rm.issue(step);
            report.elapsed_ms = report.elapsed_ms.saturating_add(reply.elapsed_ms);
            ok = reply.ok
                && classify_hung_call(step.kind, reply.elapsed_ms) == HungVerdict::WithinBudget;
            if !ok {
                if let Some(f) = fwd {
                    let status = if reply.ok {
                        JournalStatus::Held
                    } else {
                        JournalStatus::Failed
                    };
                    let _ = journal.record(f.index() as u16, status, reply.elapsed_ms, 0);
                }
            }
        }
        if !ok {
            failed_kind = Some(step.kind);
            break;
        }
        if let Some(c) = completed.get_mut(idx) {
            *c = true;
        }
        if let Some(f) = fwd {
            let _ = journal.record(f.index() as u16, JournalStatus::Ok, 0, step.cmd());
        }
    }

    match failed_kind {
        None => {
            report.outcome = ModesetOutcome::Applied;
            let _ = journal.record(0, JournalStatus::SealedClean, report.elapsed_ms, 0);
        }
        Some(kind) => {
            let rb = rollback_plan(steps, &completed);
            let mut rb_ok = true;
            for s in rb.steps.iter().take(rb.len) {
                let r = rm.issue(s);
                report.rollback_steps = report.rollback_steps.saturating_add(1);
                report.elapsed_ms = report.elapsed_ms.saturating_add(r.elapsed_ms);
                if !r.ok || classify_hung_call(s.kind, r.elapsed_ms) != HungVerdict::WithinBudget {
                    rb_ok = false;
                }
            }
            if rb_ok {
                report.outcome = ModesetOutcome::RolledBack;
                let _ = journal.record(0, JournalStatus::SealedLeaked, report.elapsed_ms, 0);
            } else {
                report.outcome = ModesetOutcome::Failed(kind);
                let _ = journal.record(0, JournalStatus::SealedHeld, report.elapsed_ms, 0);
            }
        }
    }
    report
}

#[cfg(test)]
#[path = "modeset_transition_executor/tests.rs"]
mod tests;
