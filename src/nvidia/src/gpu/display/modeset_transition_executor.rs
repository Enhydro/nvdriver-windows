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
mod tests {
    use super::*;
    use crate::gpu::display::dp_link_model::LinkRate;
    use crate::gpu::display::edid::DetailedTiming;
    use crate::gpu::display::modeset_matrix_model::{
        modes_from_dtds, plan_transition, TrainedLink, TransitionKind,
    };

    struct FakeRm {
        issues: [Step; 16],
        issue_len: usize,
        trains: [(u32, u32); 8],
        train_len: usize,
        train_pos: usize,
        issue_elapsed: u32,
        slow_call: Option<(usize, u32)>,
        fail_issue_kind: Option<StepKind>,
        fail_from_call: Option<usize>,
        train_replies: [TrainReply; 4],
    }

    impl FakeRm {
        fn new() -> Self {
            Self {
                issues: [Step {
                    kind: StepKind::GetSupported,
                    arg: 0,
                    arg2: 0,
                }; 16],
                issue_len: 0,
                trains: [(0, 0); 8],
                train_len: 0,
                train_pos: 0,
                issue_elapsed: 5,
                slow_call: None,
                fail_issue_kind: None,
                fail_from_call: None,
                train_replies: [TrainReply {
                    status_ok: true,
                    retry_ms: 0,
                    err: 0,
                }; 4],
            }
        }
    }

    impl RmLink for FakeRm {
        fn issue(&mut self, step: &Step) -> StepReply {
            let call = self.issue_len;
            if let Some(slot) = self.issues.get_mut(self.issue_len) {
                *slot = *step;
                self.issue_len += 1;
            }
            let ok = self.fail_issue_kind != Some(step.kind)
                && !self.fail_from_call.is_some_and(|from| call >= from);
            let elapsed_ms = match self.slow_call {
                Some((at, ms)) if at == call => ms,
                _ => self.issue_elapsed,
            };
            StepReply { ok, elapsed_ms }
        }

        fn train_attempt(&mut self, cmd: u32, data: u32) -> TrainReply {
            if let Some(slot) = self.trains.get_mut(self.train_len) {
                *slot = (cmd, data);
                self.train_len += 1;
            }
            let reply = self
                .train_replies
                .get(self.train_pos)
                .copied()
                .unwrap_or(TrainReply {
                    status_ok: true,
                    retry_ms: 0,
                    err: 0,
                });
            self.train_pos += 1;
            reply
        }
    }

    fn dtd(
        pclk: u32,
        w: u32,
        hb: u32,
        hf: u32,
        hs: u32,
        h: u32,
        vb: u32,
        vf: u32,
        vs: u32,
    ) -> DetailedTiming {
        DetailedTiming {
            pixel_clock_khz: pclk,
            hactive: w,
            hblank: hb,
            hsync_offset: hf,
            hsync_width: hs,
            hsync_positive: true,
            vactive: h,
            vblank: vb,
            vsync_offset: vf,
            vsync_width: vs,
            vsync_positive: true,
            interlaced: false,
            hsize_mm: 0,
            vsize_mm: 0,
        }
    }

    fn reuse_plan() -> TransitionPlan {
        let d1080 = dtd(148_500, 1920, 280, 88, 44, 1080, 45, 4, 5);
        let d720 = dtd(74_250, 1280, 370, 110, 40, 720, 30, 5, 5);
        let modes1080 = modes_from_dtds(&[d1080]);
        let modes720 = modes_from_dtds(&[d720]);
        let from = modes1080[0].unwrap();
        let to = modes720[0].unwrap();
        let current = TrainedLink {
            rate: LinkRate::Hbr3,
            lanes: 4,
        };
        let plan = plan_transition(&current, &from, &to, Some(&d720), 0x800, 0, 0).unwrap();
        assert_eq!(plan.kind, TransitionKind::ReuseLink);
        plan
    }

    fn retrain_plan() -> TransitionPlan {
        let d720 = dtd(74_250, 1280, 370, 110, 40, 720, 30, 5, 5);
        let d4k = dtd(594_000, 3840, 560, 176, 88, 2160, 90, 8, 10);
        let modes720 = modes_from_dtds(&[d720]);
        let modes4k = modes_from_dtds(&[d4k]);
        let from = modes720[0].unwrap();
        let to = modes4k[0].unwrap();
        let current = TrainedLink {
            rate: LinkRate::Hbr2,
            lanes: 1,
        };
        let plan = plan_transition(&current, &from, &to, Some(&d4k), 0x800, 0, 0).unwrap();
        assert_eq!(plan.kind, TransitionKind::RetrainLink);
        plan
    }

    fn gate(opt_in_present: bool) -> GateInputs {
        GateInputs {
            opt_in_present,
            boot_kicks: 0,
            prev_boot_abrupt: false,
            ack_crash: false,
            requested_gate: 0,
        }
    }

    #[test]
    fn denied_gate_issues_no_rm_calls_and_seals_held() {
        let plan = reuse_plan();
        let mut rm = FakeRm::new();
        let mut journal = RollbackJournal::new();
        let report = execute_transition(
            &mut rm,
            &plan,
            &gate(false),
            &mut journal,
            TrainType::Normal,
            false,
            None,
        );
        assert_eq!(report.outcome, ModesetOutcome::Denied);
        assert_eq!(rm.issue_len, 0);
        assert_eq!(rm.train_len, 0);
        assert_eq!(report.elapsed_ms, 0);
        assert_eq!(report.rollback_steps, 0);
        assert_eq!(
            report.final_link_bw_code,
            plan.target_rate.dpcd_code() as u32
        );
        assert_eq!(report.final_lanes, u32::from(plan.target_lanes));
        assert_eq!(journal.sealed(), Some(JournalStatus::SealedHeld));
    }

    #[test]
    fn reuse_plan_applies_steps_in_order_and_seals_clean() {
        let plan = reuse_plan();
        let mut rm = FakeRm::new();
        rm.issue_elapsed = 7;
        let mut journal = RollbackJournal::new();
        let report = execute_transition(
            &mut rm,
            &plan,
            &gate(true),
            &mut journal,
            TrainType::Normal,
            false,
            None,
        );
        assert_eq!(report.outcome, ModesetOutcome::Applied);
        assert_eq!(report.train_attempts, 0);
        assert_eq!(report.rollback_steps, 0);
        assert_eq!(rm.issue_len, plan.steps.len);
        assert_eq!(rm.train_len, 0);
        for (i, step) in plan.steps.steps.iter().take(plan.steps.len).enumerate() {
            assert_eq!(rm.issues[i], *step);
        }
        assert_eq!(report.elapsed_ms, plan.steps.len as u32 * 7);
        assert_eq!(
            report.final_link_bw_code,
            plan.target_rate.dpcd_code() as u32
        );
        assert_eq!(report.final_lanes, u32::from(plan.target_lanes));
        assert_eq!(journal.sealed(), Some(JournalStatus::SealedClean));
    }

    #[test]
    fn retrain_plan_runs_bounded_training_loop_with_retry_delay() {
        let plan = retrain_plan();
        let mut rm = FakeRm::new();
        rm.train_replies[0] = TrainReply {
            status_ok: false,
            retry_ms: 40,
            err: 0,
        };
        rm.train_replies[1] = TrainReply {
            status_ok: true,
            retry_ms: 0,
            err: 0,
        };
        let mut journal = RollbackJournal::new();
        let report = execute_transition(
            &mut rm,
            &plan,
            &gate(true),
            &mut journal,
            TrainType::Normal,
            false,
            None,
        );
        assert_eq!(report.outcome, ModesetOutcome::Applied);
        assert_eq!(report.train_attempts, 2);
        assert_eq!(report.train_delay_ms, 40);
        assert_eq!(rm.train_len, 2);
        let train_step = plan.steps.steps[..plan.steps.len]
            .iter()
            .copied()
            .find(|s| s.kind == StepKind::DpCtrlTrain)
            .unwrap();
        assert_eq!(rm.trains[0], (train_step.arg, train_step.arg2));
        let plain_issues = plan.steps.len - 1;
        assert_eq!(rm.issue_len, plain_issues);
        assert_eq!(report.elapsed_ms, plain_issues as u32 * 5 + 2 * 300 + 40);
        assert_eq!(journal.sealed(), Some(JournalStatus::SealedClean));
    }

    #[test]
    fn forward_failure_rolls_back_completed_prefix_in_reverse_order() {
        let plan = reuse_plan();
        let mut rm = FakeRm::new();
        rm.fail_issue_kind = Some(StepKind::OdPacketAviEnable);
        let mut journal = RollbackJournal::new();
        let report = execute_transition(
            &mut rm,
            &plan,
            &gate(true),
            &mut journal,
            TrainType::Normal,
            false,
            None,
        );
        assert_eq!(report.outcome, ModesetOutcome::RolledBack);

        let mut completed = [false; MAX_STEPS];
        completed[0] = true;
        completed[1] = true;
        let rb = rollback_plan(&plan.steps, &completed);
        assert_eq!(report.rollback_steps as usize, rb.len);
        assert_eq!(rm.issue_len, 3 + rb.len);
        assert_eq!(rm.issues[2].kind, StepKind::OdPacketAviEnable);
        for (i, step) in rb.steps.iter().take(rb.len).enumerate() {
            assert_eq!(rm.issues[3 + i], *step);
        }
        assert_eq!(journal.sealed(), Some(JournalStatus::SealedLeaked));
    }

    #[test]
    fn stop_after_rolls_back_only_prefix_already_issued() {
        let plan = reuse_plan();
        let mut rm = FakeRm::new();
        let mut journal = RollbackJournal::new();
        let report = execute_transition(
            &mut rm,
            &plan,
            &gate(true),
            &mut journal,
            TrainType::Normal,
            false,
            Some(1),
        );
        assert_eq!(report.outcome, ModesetOutcome::RolledBack);
        assert_eq!(rm.issues[0].kind, plan.steps.steps[0].kind);
        assert_ne!(rm.issues[0].kind, plan.steps.steps[1].kind);
        let mut completed = [false; MAX_STEPS];
        completed[0] = true;
        let rb = rollback_plan(&plan.steps, &completed);
        assert_eq!(report.rollback_steps as usize, rb.len);
        assert_eq!(rm.issue_len, 1 + rb.len);
        assert_eq!(rm.issues[1], rb.steps[0]);
        assert_eq!(journal.sealed(), Some(JournalStatus::SealedLeaked));
    }

    #[test]
    fn rollback_failure_returns_failed_step_kind_and_seals_held() {
        let plan = reuse_plan();
        let mut rm = FakeRm::new();
        rm.fail_issue_kind = Some(StepKind::OdPacketAviEnable);
        rm.fail_from_call = Some(3);
        let mut journal = RollbackJournal::new();
        let report = execute_transition(
            &mut rm,
            &plan,
            &gate(true),
            &mut journal,
            TrainType::Normal,
            false,
            None,
        );
        assert_eq!(
            report.outcome,
            ModesetOutcome::Failed(StepKind::OdPacketAviEnable)
        );
        assert_eq!(report.rollback_steps, 2);
        assert_eq!(journal.sealed(), Some(JournalStatus::SealedHeld));
    }

    #[test]
    fn over_budget_step_is_treated_as_failure_and_rolled_back() {
        let plan = reuse_plan();
        let mut rm = FakeRm::new();
        rm.slow_call = Some((1, 300));
        let mut journal = RollbackJournal::new();
        let report = execute_transition(
            &mut rm,
            &plan,
            &gate(true),
            &mut journal,
            TrainType::Normal,
            false,
            None,
        );
        assert_eq!(report.outcome, ModesetOutcome::RolledBack);
        assert_eq!(report.rollback_steps, 1);
        assert_eq!(report.elapsed_ms, 310);
        assert_eq!(journal.sealed(), Some(JournalStatus::SealedLeaked));
    }
}
