//! Focused behavioral tests for the modeset transition executor (`[A]`/`[V]` offline).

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

/// Timing parameters for [`dtd`]; grouped so call sites read by field name.
#[derive(Clone, Copy)]
struct DtdParams {
    pixel_clock_khz: u32,
    width: u32,
    hblank: u32,
    hsync_offset: u32,
    hsync_width: u32,
    height: u32,
    vblank: u32,
    vsync_offset: u32,
    vsync_width: u32,
}

const DTD_1080P: DtdParams = DtdParams {
    pixel_clock_khz: 148_500,
    width: 1920,
    hblank: 280,
    hsync_offset: 88,
    hsync_width: 44,
    height: 1080,
    vblank: 45,
    vsync_offset: 4,
    vsync_width: 5,
};

const DTD_720P: DtdParams = DtdParams {
    pixel_clock_khz: 74_250,
    width: 1280,
    hblank: 370,
    hsync_offset: 110,
    hsync_width: 40,
    height: 720,
    vblank: 30,
    vsync_offset: 5,
    vsync_width: 5,
};

const DTD_4K: DtdParams = DtdParams {
    pixel_clock_khz: 594_000,
    width: 3840,
    hblank: 560,
    hsync_offset: 176,
    hsync_width: 88,
    height: 2160,
    vblank: 90,
    vsync_offset: 8,
    vsync_width: 10,
};

fn dtd(p: DtdParams) -> DetailedTiming {
    DetailedTiming {
        pixel_clock_khz: p.pixel_clock_khz,
        hactive: p.width,
        hblank: p.hblank,
        hsync_offset: p.hsync_offset,
        hsync_width: p.hsync_width,
        hsync_positive: true,
        vactive: p.height,
        vblank: p.vblank,
        vsync_offset: p.vsync_offset,
        vsync_width: p.vsync_width,
        vsync_positive: true,
        interlaced: false,
        hsize_mm: 0,
        vsize_mm: 0,
    }
}

fn reuse_plan() -> TransitionPlan {
    let d1080 = dtd(DTD_1080P);
    let d720 = dtd(DTD_720P);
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
    let d720 = dtd(DTD_720P);
    let d4k = dtd(DTD_4K);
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

fn run_retrain_once() -> (TransitionPlan, FakeRm, RollbackJournal, ExecutionReport) {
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
    (plan, rm, journal, report)
}

#[test]
fn retrain_plan_retries_training_once_after_delay_and_applies() {
    let (plan, rm, _journal, report) = run_retrain_once();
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
}

#[test]
fn retrain_plan_reports_elapsed_budget_and_seals_journal() {
    let (plan, rm, journal, report) = run_retrain_once();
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
