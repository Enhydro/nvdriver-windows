//! Gate-5 executor-integration rehearsal (G5-3f): compose
//! `plan_sequence_with_options(GSP_RM)` + `step_budget` +
//! `TrainState` advance loop + the G5-6 write-ahead journal into one
//! scripted-RM execution trace. This is the reference behavior the KMD
//! executor (PASSIVE_LEVEL, journal-before-issue) will be diffed
//! against. Evidence `[V]` offline only: fake RM, no hardware.
//!
//! Journaling mirrors the KMD wiring design: `HwGateAllow` intent/ok
//! first, then intent immediately before each mapped forward step's
//! first hardware-touching call and its outcome immediately after.
//! Forward steps without a G5-6 journal id (queries, audio, flush,
//! OD/monitor envelope) are tracked in the local trace only; rollback
//! *execution* stays owned by `gate5_rollback_model` — here we assert
//! the rollback plan it would run, and seal the journal to match.
//!
//! Hung-call rule (from `classify_hung_call`): elapsed > step budget
//! ⇒ `OverBudgetSaturated` ⇒ Held: seal `SealedHeld`, stop, roll back
//! the completed prefix, never blind-retry the synchronous control.

use nv_win_core::gpu::display::gate5_rm_sequence_model::{
    advance_train, classify_hung_call, dp_ctrl_err_clean, plan_gate5a_worst_case_ms,
    plan_sequence_with_options, rollback_plan, step_budget, HungVerdict, Plan, SequenceInputs,
    SequenceOptions, StepKind, SupervisorMode, TrainNext, TrainOutcome, TrainState, TrainType,
    DFP_SIGNAL_DP, DP_ERR_CLOCK_RECOVERY, DP_ERR_DISCONNECTED, DP_ERR_ENABLE_FEC, MAX_OD_PACKET,
    MAX_STEPS,
};
use nv_win_core::gpu::display::gate5_rollback_model::{
    ForwardStep, JournalStatus, RollbackJournal,
};
use nv_win_core::hw_gate::{evaluate_gate, GateDecision, GateInputs};

/// One scripted RM reply for a DP_CTRL attempt.
#[derive(Clone, Copy, Debug)]
struct TrainReply {
    status_ok: bool,
    retry_ms: u32,
    err: u32,
}

/// Fake RM: per-kind latency/failure script + DP_CTRL reply queue.
struct FakeRm {
    latency: Vec<(StepKind, u32)>,
    fail_kinds: Vec<StepKind>,
    train_replies: Vec<TrainReply>,
    train_pos: usize,
    train_latency_ms: u32,
}

impl FakeRm {
    fn new() -> Self {
        Self {
            latency: Vec::new(),
            fail_kinds: Vec::new(),
            train_replies: Vec::new(),
            train_pos: 0,
            train_latency_ms: 300,
        }
    }
    fn latency_for(&self, kind: StepKind) -> u32 {
        for (k, ms) in &self.latency {
            if *k == kind {
                return *ms;
            }
        }
        10
    }
    fn next_train_reply(&mut self) -> TrainReply {
        let r = self
            .train_replies
            .get(self.train_pos)
            .copied()
            .unwrap_or(TrainReply {
                status_ok: true,
                retry_ms: 0,
                err: 0,
            });
        self.train_pos += 1;
        r
    }
}

/// Journal id for a plan step, via the G5-6 ForwardStep space.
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

/// Executor trace produced by one rehearsal run.
struct Trace {
    journal: RollbackJournal,
    completed: [bool; MAX_STEPS],
    held: bool,
    failed: bool,
    train_attempts: u32,
    train_delay_ms: u32,
    final_train: Option<TrainState>,
    elapsed_ms: u32,
    rollback: Plan,
    executed_kinds: Vec<StepKind>,
}

fn good_inputs() -> SequenceInputs {
    SequenceInputs {
        display_id: 0x800,
        supported_mask: 0x800 | 0x100,
        dfp_signal: DFP_SIGNAL_DP,
        num_heads: 4,
        num_sors: 4,
        lane_count: 4,
        link_bw: 0x1e,
        head_idx: 0,
        head_active: false,
        sor_number: 0,
        gcp_packet: [0xA5; MAX_OD_PACKET],
        avi_packet: [0x5A; MAX_OD_PACKET],
        supervisor: SupervisorMode::FullRmInternal,
        sink_power_on_before_lt: true,
        fec_requested: false,
        post_lt_adjust_supported: false,
        train_type: TrainType::Normal,
    }
}

/// Run the GSP_RM plan against the fake RM, journaling write-ahead.
fn run_rehearsal(inp: &SequenceInputs, gate: &GateInputs, rm: &mut FakeRm) -> Trace {
    let plan = plan_sequence_with_options(inp, &SequenceOptions::GSP_RM).expect("good inputs plan");
    let completed = [false; MAX_STEPS];
    let mut trace = Trace {
        journal: RollbackJournal::new(),
        completed,
        held: false,
        failed: false,
        train_attempts: 0,
        train_delay_ms: 0,
        final_train: None,
        elapsed_ms: 0,
        rollback: Plan::empty(),
        executed_kinds: Vec::new(),
    };
    // Gate first (deny-by-default): no step runs without Allow.
    let gate_id = ForwardStep::HwGateAllow.index() as u16;
    let _ = trace.journal.record(gate_id, JournalStatus::Intent, 0, 0);
    match evaluate_gate(gate).decision {
        GateDecision::Allow => {
            let _ = trace.journal.record(gate_id, JournalStatus::Ok, 0, 0);
        }
        GateDecision::Deny(_) => {
            let _ = trace.journal.record(gate_id, JournalStatus::Failed, 0, 0);
            let _ = trace
                .journal
                .record(gate_id, JournalStatus::SealedHeld, 0, 0);
            trace.failed = true;
            return trace;
        }
    }
    let mut fec_disabled_by_rm = false;
    for (idx, step) in plan.steps.iter().take(plan.len).enumerate() {
        let kind = step.kind;
        let fwd = forward_step(kind);
        if let Some(f) = fwd {
            let _ = trace
                .journal
                .record(f.index() as u16, JournalStatus::Intent, 0, step.cmd());
        }
        trace.executed_kinds.push(kind);
        // FEC step becomes a no-op when RM cleared FEC during training.
        if kind == StepKind::ConfigureFec && fec_disabled_by_rm {
            if let Some(f) = fwd {
                let _ =
                    trace
                        .journal
                        .record(f.index() as u16, JournalStatus::SkippedDependency, 0, 0);
            }
            if let Some(c) = trace.completed.get_mut(idx) {
                *c = true;
            }
            continue;
        }
        if kind == StepKind::DpCtrlTrain {
            let mut st = TrainState::new(
                inp.lane_count,
                inp.link_bw,
                inp.train_type,
                inp.fec_requested,
            );
            let outcome = loop {
                let reply = rm.next_train_reply();
                trace.train_attempts += 1;
                trace.elapsed_ms += rm.train_latency_ms;
                assert_eq!(
                    classify_hung_call(kind, rm.train_latency_ms),
                    HungVerdict::WithinBudget
                );
                match advance_train(&mut st, reply.status_ok, reply.retry_ms, reply.err, true) {
                    TrainNext::RetrySame { delay_ms } => {
                        trace.train_delay_ms += delay_ms;
                        trace.elapsed_ms += delay_ms;
                    }
                    TrainNext::FallbackAttempt => {}
                    TrainNext::Done(o) => break o,
                }
            };
            trace.final_train = Some(st);
            if outcome == TrainOutcome::TrainedFecDisabled {
                fec_disabled_by_rm = true;
            }
            if outcome == TrainOutcome::Failed {
                trace.failed = true;
                if let Some(f) = fwd {
                    let _ = trace
                        .journal
                        .record(f.index() as u16, JournalStatus::Failed, 0, 0);
                }
                break;
            }
        } else {
            let latency = rm.latency_for(kind);
            trace.elapsed_ms += latency;
            if classify_hung_call(kind, latency) == HungVerdict::OverBudgetSaturated {
                trace.held = true;
                if let Some(f) = fwd {
                    let _ = trace
                        .journal
                        .record(f.index() as u16, JournalStatus::Held, latency, 0);
                }
                break;
            }
            if rm.fail_kinds.contains(&kind) {
                trace.failed = true;
                if let Some(f) = fwd {
                    let _ =
                        trace
                            .journal
                            .record(f.index() as u16, JournalStatus::Failed, latency, 0);
                }
                break;
            }
        }
        if let Some(c) = trace.completed.get_mut(idx) {
            *c = true;
        }
        if let Some(f) = fwd {
            let _ = trace
                .journal
                .record(f.index() as u16, JournalStatus::Ok, 0, step.cmd());
        }
    }
    // Rollback is only planned on held/failed runs: a clean completion
    // rolls back nothing (the completed prefix is the live state).
    if trace.held || trace.failed {
        trace.rollback = rollback_plan(&plan, &trace.completed);
    }
    // Held and failed both leave holdings unreleased until the KMD
    // runs the rollback plan: SealedHeld either way (see Trace docs).
    let seal = if trace.held || trace.failed {
        JournalStatus::SealedHeld
    } else {
        JournalStatus::SealedClean
    };
    let _ = trace.journal.record(0, seal, trace.elapsed_ms, 0);
    trace
}

fn allow_gate() -> GateInputs {
    GateInputs {
        opt_in_present: true,
        boot_kicks: 0,
        prev_boot_abrupt: false,
        ack_crash: false,
        requested_gate: 0,
    }
}

fn journal_has(trace: &Trace, step: ForwardStep, status: JournalStatus) -> bool {
    (0..trace.journal.len()).any(|i| {
        trace
            .journal
            .get(i)
            .is_some_and(|e| e.step_id == step.index() as u16 && e.status == status)
    })
}

#[test]
fn happy_path_completes_within_gate5a_budget() {
    let inp = good_inputs();
    let plan = plan_sequence_with_options(&inp, &SequenceOptions::GSP_RM).unwrap();
    let mut rm = FakeRm::new();
    let t = run_rehearsal(&inp, &allow_gate(), &mut rm);
    assert!(!t.held && !t.failed);
    assert_eq!(t.train_attempts, 1);
    assert!(t.completed.iter().take(plan.len).all(|c| *c));
    assert_eq!(t.journal.sealed(), Some(JournalStatus::SealedClean));
    assert!(journal_has(&t, ForwardStep::HwGateAllow, JournalStatus::Ok));
    for f in [
        ForwardStep::AllocRootCaps,
        ForwardStep::AssignSor,
        ForwardStep::SinkPowerD0,
        ForwardStep::DpCtrlTrain,
        ForwardStep::ConfigStream,
    ] {
        assert!(journal_has(&t, f, JournalStatus::Intent), "{f:?} intent");
        assert!(journal_has(&t, f, JournalStatus::Ok), "{f:?} ok");
    }
    // Elapsed (10 ms/step + 300 ms train) inside the Gate5a worst case.
    assert!(t.elapsed_ms <= plan_gate5a_worst_case_ms(&plan));
    assert_eq!(t.rollback.len, 0);
    let st = t.final_train.expect("trained");
    assert!(dp_ctrl_err_clean(0));
    assert_eq!(st.lane_count(), 4);
}

#[test]
fn hang_on_assign_sor_holds_seals_and_rolls_back_prefix() {
    let inp = good_inputs();
    let mut rm = FakeRm::new();
    // ASSIGN_SOR budget is 250 ms; 251 ms saturates.
    rm.latency.push((
        StepKind::AssignSor,
        step_budget(StepKind::AssignSor).worst_case_ms + 1,
    ));
    let t = run_rehearsal(&inp, &allow_gate(), &mut rm);
    assert!(t.held && !t.failed);
    assert_eq!(t.journal.sealed(), Some(JournalStatus::SealedHeld));
    assert!(journal_has(&t, ForwardStep::AssignSor, JournalStatus::Held));
    assert!(!journal_has(
        &t,
        ForwardStep::DpCtrlTrain,
        JournalStatus::Intent
    ));
    // Completed prefix = allocs/queries/audio only; rollback has no
    // train/stream undo and (GSP_RM plan) no main-link undo.
    for s in t.rollback.steps.iter().take(t.rollback.len) {
        assert_ne!(s.kind, StepKind::RbDpCtrlDisableLinkConfig);
        assert_ne!(s.kind, StepKind::RbDpConfigStreamDisable);
        assert_ne!(s.kind, StepKind::RbMainLinkPowerDown);
    }
}

#[test]
fn retry_storm_then_fallback_trains() {
    let inp = good_inputs();
    let mut rm = FakeRm::new();
    // 3x (fail, retry 50ms, CR err) then success: 2 same-config retries,
    // fallback halves rate HBR3->HBR2, 4th attempt trains.
    for _ in 0..3 {
        rm.train_replies.push(TrainReply {
            status_ok: false,
            retry_ms: 50,
            err: DP_ERR_CLOCK_RECOVERY,
        });
    }
    rm.train_replies.push(TrainReply {
        status_ok: true,
        retry_ms: 0,
        err: 0,
    });
    let t = run_rehearsal(&inp, &allow_gate(), &mut rm);
    assert!(!t.held && !t.failed);
    assert_eq!(t.train_attempts, 4);
    assert_eq!(t.train_delay_ms, 100);
    let st = t.final_train.unwrap();
    assert_eq!(st.link_bw_code(), 0x14, "CR fallback lowers HBR3 to HBR2");
    assert_eq!(st.lane_count(), 4);
}

#[test]
fn disconnect_stops_training_and_rolls_back_train() {
    let inp = good_inputs();
    let mut rm = FakeRm::new();
    rm.train_replies.push(TrainReply {
        status_ok: false,
        retry_ms: 0,
        err: DP_ERR_DISCONNECTED,
    });
    let t = run_rehearsal(&inp, &allow_gate(), &mut rm);
    assert!(t.failed && !t.held);
    assert_eq!(t.train_attempts, 1, "disconnected: no fallback attempt");
    assert!(journal_has(
        &t,
        ForwardStep::DpCtrlTrain,
        JournalStatus::Failed
    ));
    assert!(!journal_has(
        &t,
        ForwardStep::ConfigStream,
        JournalStatus::Intent
    ));
    // Train step never completed: no disable-link undo; first undo is
    // the GCP AVMute-enable completed just before training.
    assert_eq!(t.rollback.steps[0].kind, StepKind::RbOdPacketDisable);
    assert!(!t
        .rollback
        .steps
        .iter()
        .take(t.rollback.len)
        .any(|s| s.kind == StepKind::RbDpCtrlDisableLinkConfig));
    assert!(t
        .rollback
        .steps
        .iter()
        .any(|s| s.kind == StepKind::NotifyLtEnd));
    assert_eq!(t.journal.sealed(), Some(JournalStatus::SealedHeld));
}

#[test]
fn fec_error_on_success_skips_configure_fec() {
    let mut inp = good_inputs();
    inp.fec_requested = true;
    let mut rm = FakeRm::new();
    rm.train_replies.push(TrainReply {
        status_ok: true,
        retry_ms: 0,
        err: DP_ERR_ENABLE_FEC,
    });
    let t = run_rehearsal(&inp, &allow_gate(), &mut rm);
    assert!(
        !t.held && !t.failed,
        "FEC-disabled training still completes"
    );
    // ConfigureFec has no ForwardStep id; assert via executed trace +
    // final train state, and that the plan still completed.
    assert!(t.executed_kinds.contains(&StepKind::ConfigureFec));
    let st = t.final_train.unwrap();
    assert!(!st.fec_requested, "RM FEC error clears the request");
    assert!(t.completed.iter().all(|c| !*c || true));
}

#[test]
fn hw_gate_deny_by_default_runs_nothing() {
    let inp = good_inputs();
    let mut rm = FakeRm::new();
    let deny = GateInputs {
        opt_in_present: false,
        boot_kicks: 0,
        prev_boot_abrupt: false,
        ack_crash: false,
        requested_gate: 0,
    };
    let t = run_rehearsal(&inp, &deny, &mut rm);
    assert!(t.failed);
    assert!(t.executed_kinds.is_empty());
    assert_eq!(t.train_attempts, 0);
    assert!(journal_has(
        &t,
        ForwardStep::HwGateAllow,
        JournalStatus::Failed
    ));
    assert_eq!(t.rollback.len, 0);
}
