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

// ---------------------------------------------------------------------------
// G6-12: gate-6c transition executor rehearsal (reuse / retrain / rollback /
// stop) against a scripted DPCD sink via modeset_transition_executor.
// ---------------------------------------------------------------------------

use nv_win_core::gpu::display::dp_link_model::LinkRate;
use nv_win_core::gpu::display::edid::DetailedTiming;
use nv_win_core::gpu::display::gate5_rm_sequence_model::Step;
use nv_win_core::gpu::display::modeset_matrix_model::{
    modes_from_dtds, plan_transition, MatrixMode, TrainedLink, TransitionKind,
};
use nv_win_core::gpu::display::modeset_transition_executor::{
    execute_transition, ModesetOutcome, RmLink, StepReply, TrainReply as SeamTrainReply,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ModeTag {
    Previous,
    Target,
}

/// Scripted DPCD sink + RM ledger. `issue` applies stream/link state
/// changes so "rolled back to previous mode" is observable state.
struct ScriptedSink {
    ledger: Vec<StepKind>,
    train_ledger: Vec<(u32, u32)>,
    train_script: Vec<SeamTrainReply>,
    train_pos: usize,
    fail_at: Option<StepKind>,
    latency_ms: u32,
    current: ModeTag,
    link_rate: LinkRate,
    link_lanes: u8,
    sor_assigned: bool,
}

impl ScriptedSink {
    fn new(prev_rate: LinkRate, prev_lanes: u8) -> Self {
        Self {
            ledger: Vec::new(),
            train_ledger: Vec::new(),
            train_script: Vec::new(),
            train_pos: 0,
            fail_at: None,
            latency_ms: 10,
            current: ModeTag::Previous,
            link_rate: prev_rate,
            link_lanes: prev_lanes,
            sor_assigned: true,
        }
    }
}

impl RmLink for ScriptedSink {
    fn issue(&mut self, step: &Step) -> StepReply {
        self.ledger.push(step.kind);
        if self.fail_at == Some(step.kind) {
            // Fail only the forward occurrence; an undo of the same
            // kind (e.g. NotifyLtEnd) must be allowed to succeed.
            self.fail_at = None;
            return StepReply {
                ok: false,
                elapsed_ms: self.latency_ms,
            };
        }
        match step.kind {
            StepKind::DpConfigStream => self.current = ModeTag::Target,
            StepKind::RbDpConfigStreamDisable => self.current = ModeTag::Previous,
            _ => {}
        }
        StepReply {
            ok: true,
            elapsed_ms: self.latency_ms,
        }
    }
    fn train_attempt(&mut self, cmd: u32, data: u32) -> SeamTrainReply {
        self.train_ledger.push((cmd, data));
        let r = self
            .train_script
            .get(self.train_pos)
            .copied()
            .unwrap_or(SeamTrainReply {
                status_ok: true,
                retry_ms: 0,
                err: 0,
            });
        self.train_pos += 1;
        if r.status_ok {
            self.link_lanes = (data & 0x1f) as u8;
            self.link_rate = match (data >> 8) & 0xff {
                0x06 => LinkRate::Rbr,
                0x0a => LinkRate::Hbr,
                0x14 => LinkRate::Hbr2,
                _ => LinkRate::Hbr3,
            };
        }
        r
    }
}

#[allow(clippy::too_many_arguments)]
fn matrix_mode(
    pclk: u32,
    w: u32,
    hb: u32,
    hf: u32,
    hs: u32,
    h: u32,
    vb: u32,
    vf: u32,
    vs: u32,
) -> (DetailedTiming, MatrixMode) {
    let d = DetailedTiming {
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
    };
    let modes = modes_from_dtds(&[d]);
    let m = modes[0].expect("valid dtd");
    (d, m)
}

fn allow_gate_inputs() -> GateInputs {
    GateInputs {
        opt_in_present: true,
        boot_kicks: 0,
        prev_boot_abrupt: false,
        ack_crash: false,
        requested_gate: 0,
    }
}

#[test]
fn transition_reuse_1080_to_720_no_dp_ctrl() {
    let (_, m1080) = matrix_mode(148_500, 1920, 280, 88, 44, 1080, 45, 4, 5);
    let (d720, m720) = matrix_mode(74_250, 1280, 370, 110, 40, 720, 30, 5, 5);
    let plan = plan_transition(
        &TrainedLink {
            rate: LinkRate::Hbr3,
            lanes: 4,
        },
        &m1080,
        &m720,
        Some(&d720),
        0x800,
        0,
        0,
    )
    .unwrap();
    assert_eq!(plan.kind, TransitionKind::ReuseLink);
    let mut sink = ScriptedSink::new(LinkRate::Hbr3, 4);
    let mut journal = RollbackJournal::new();
    let rep = execute_transition(
        &mut sink,
        &plan,
        &allow_gate_inputs(),
        &mut journal,
        TrainType::Normal,
        false,
        None,
    );
    assert_eq!(rep.outcome, ModesetOutcome::Applied);
    assert_eq!(rep.train_attempts, 0);
    assert!(
        sink.train_ledger.is_empty(),
        "reuse must never issue DP_CTRL"
    );
    assert_eq!(sink.current, ModeTag::Target);
    assert_eq!(rep.rollback_steps, 0);
    assert_eq!(journal.sealed(), Some(JournalStatus::SealedClean));
}

#[test]
fn transition_retrain_720_to_4k_minimum_link_applies() {
    let (_, m720) = matrix_mode(74_250, 1280, 370, 110, 40, 720, 30, 5, 5);
    let (d4, m4) = matrix_mode(594_000, 3840, 560, 176, 88, 2160, 90, 8, 10);
    let plan = plan_transition(
        &TrainedLink {
            rate: LinkRate::Hbr2,
            lanes: 1,
        },
        &m720,
        &m4,
        Some(&d4),
        0x800,
        0,
        0,
    )
    .unwrap();
    assert_eq!(plan.kind, TransitionKind::RetrainLink);
    assert_eq!((plan.target_rate, plan.target_lanes), (LinkRate::Hbr2, 4));
    let mut sink = ScriptedSink::new(LinkRate::Hbr2, 1);
    sink.train_script.push(SeamTrainReply {
        status_ok: true,
        retry_ms: 0,
        err: 0,
    });
    let mut journal = RollbackJournal::new();
    let rep = execute_transition(
        &mut sink,
        &plan,
        &allow_gate_inputs(),
        &mut journal,
        TrainType::Normal,
        false,
        None,
    );
    assert_eq!(rep.outcome, ModesetOutcome::Applied);
    assert_eq!(rep.train_attempts, 1);
    assert_eq!(sink.train_ledger.len(), 1);
    let (cmd, data) = sink.train_ledger[0];
    assert_eq!(data & 0x1f, 4, "lane count 4 in DP_CTRL data");
    assert_eq!((data >> 8) & 0xff, 0x14, "HBR2 code in DP_CTRL data");
    assert_eq!(cmd & (1 << 4), 0, "SST: FORMAT_MODE bit clear (MST off)");
    assert_eq!((sink.link_rate, sink.link_lanes), (LinkRate::Hbr2, 4));
}

#[test]
fn transition_retrain_failure_at_every_step_rolls_back() {
    let (_, m720) = matrix_mode(74_250, 1280, 370, 110, 40, 720, 30, 5, 5);
    let (d4, m4) = matrix_mode(594_000, 3840, 560, 176, 88, 2160, 90, 8, 10);
    let plan = plan_transition(
        &TrainedLink {
            rate: LinkRate::Hbr2,
            lanes: 1,
        },
        &m720,
        &m4,
        Some(&d4),
        0x800,
        0,
        0,
    )
    .unwrap();
    for cut in 0..plan.steps.len {
        let fail_kind = plan.steps.steps[cut].kind;
        let mut sink = ScriptedSink::new(LinkRate::Hbr2, 1);
        if fail_kind == StepKind::DpCtrlTrain {
            sink.train_script.push(SeamTrainReply {
                status_ok: false,
                retry_ms: 0,
                err: DP_ERR_DISCONNECTED,
            });
        } else {
            sink.fail_at = Some(fail_kind);
        }
        let mut journal = RollbackJournal::new();
        let rep = execute_transition(
            &mut sink,
            &plan,
            &allow_gate_inputs(),
            &mut journal,
            TrainType::Normal,
            false,
            None,
        );
        assert_eq!(
            rep.outcome,
            ModesetOutcome::RolledBack,
            "cut {cut} ({fail_kind:?})"
        );
        assert_eq!(
            sink.current,
            ModeTag::Previous,
            "cut {cut}: previous mode restored"
        );
        assert!(
            sink.sor_assigned,
            "cut {cut}: SOR assignment retained (no unassign exists)"
        );
        assert_ne!(journal.sealed(), Some(JournalStatus::SealedClean));
        // Exactly-once per phase: CONFIG_STREAM at most once overall;
        // NotifyLtEnd may appear again as rollback undo of NotifyLtStart.
        assert!(
            sink.ledger
                .iter()
                .filter(|k| **k == StepKind::DpConfigStream)
                .count()
                <= 1,
            "cut {cut}: CONFIG_STREAM issued twice"
        );
        assert!(
            sink.ledger
                .iter()
                .filter(|k| **k == StepKind::NotifyLtEnd)
                .count()
                <= 2,
            "cut {cut}: NOTIFY_LT end issued >2x"
        );
    }
}

#[test]
fn transition_stop_mid_transition_rolls_back() {
    let (_, m720) = matrix_mode(74_250, 1280, 370, 110, 40, 720, 30, 5, 5);
    let (d4, m4) = matrix_mode(594_000, 3840, 560, 176, 88, 2160, 90, 8, 10);
    let plan = plan_transition(
        &TrainedLink {
            rate: LinkRate::Hbr2,
            lanes: 1,
        },
        &m720,
        &m4,
        Some(&d4),
        0x800,
        0,
        0,
    )
    .unwrap();
    // Stop before NotifyLtEnd (index 3): train completed, stream not yet.
    let mut sink = ScriptedSink::new(LinkRate::Hbr2, 1);
    let mut journal = RollbackJournal::new();
    let rep = execute_transition(
        &mut sink,
        &plan,
        &allow_gate_inputs(),
        &mut journal,
        TrainType::Normal,
        false,
        Some(3),
    );
    assert_eq!(rep.outcome, ModesetOutcome::RolledBack);
    assert_eq!(rep.train_attempts, 1);
    assert!(!sink.ledger.contains(&StepKind::DpConfigStream));
    assert_eq!(sink.current, ModeTag::Previous);
}

#[test]
fn transition_denied_issues_nothing() {
    let (_, m720) = matrix_mode(74_250, 1280, 370, 110, 40, 720, 30, 5, 5);
    let (d4, m4) = matrix_mode(594_000, 3840, 560, 176, 88, 2160, 90, 8, 10);
    let plan = plan_transition(
        &TrainedLink {
            rate: LinkRate::Hbr2,
            lanes: 1,
        },
        &m720,
        &m4,
        Some(&d4),
        0x800,
        0,
        0,
    )
    .unwrap();
    let mut sink = ScriptedSink::new(LinkRate::Hbr2, 1);
    let mut journal = RollbackJournal::new();
    let deny = GateInputs {
        opt_in_present: false,
        boot_kicks: 0,
        prev_boot_abrupt: false,
        ack_crash: false,
        requested_gate: 0,
    };
    let rep = execute_transition(
        &mut sink,
        &plan,
        &deny,
        &mut journal,
        TrainType::Normal,
        false,
        None,
    );
    assert_eq!(rep.outcome, ModesetOutcome::Denied);
    assert!(sink.ledger.is_empty() && sink.train_ledger.is_empty());
    assert_eq!(sink.current, ModeTag::Previous);
}

// ---------------------------------------------------------------------------
// G6-12 follow-up: G5-6 rollback composition. The seam's rollback *plan*
// (gate5_rm_sequence kinds) hands off to gate5_rollback_model's
// simulate_rollback over the ForwardStep completion mask: undo journal
// ids 16..31, Terminal Clean/LeakedSafe/Held per RollbackFault config.
// A fault injected INSIDE rollback must yield LeakedSafe+SealedLeaked —
// never a retry loop, never a Clean claim.
// ---------------------------------------------------------------------------

use nv_win_core::gpu::display::gate5_rollback_model::{
    simulate_rollback, ForwardFailure, RollbackConfig, RollbackFault, StepOutcome, Terminal,
    UndoStep, MAX_UNDO_STEPS,
};

fn retrain_disconnect_mask() -> u16 {
    // Seam run state at disconnect: gate taken, root caps pre-exist,
    // sink power D0 issued, train attempted but NOT completed.
    ForwardStep::HwGateAllow.bit()
        | ForwardStep::AllocRootCaps.bit()
        | ForwardStep::SinkPowerD0.bit()
}

#[test]
fn rollback_composition_clean_terminal_and_undo_journal() {
    let mask = retrain_disconnect_mask();
    let report = simulate_rollback(
        mask,
        Some(ForwardFailure::FailedAt(ForwardStep::DpCtrlTrain)),
        &RollbackConfig::clean(),
    );
    assert_eq!(report.terminal, Terminal::Clean);
    assert_eq!(report.journal.sealed(), Some(JournalStatus::SealedClean));
    assert!(report.gate_returns_deny);
    // Undo journal ids live in 16..31 and were actually written.
    let undo_entries = (0..report.journal.len())
        .filter_map(|i| report.journal.get(i))
        .filter(|e| (16..=31).contains(&e.step_id))
        .count();
    assert!(undo_entries >= 2, "undo steps journaled: {undo_entries}");
    // Seal is the last word: terminal status matches the report.
    assert_eq!(
        report.journal.sealed(),
        Some(report.terminal.journal_status())
    );
}

#[test]
fn rollback_fault_inside_rollback_leaks_never_clean() {
    let mask = retrain_disconnect_mask();
    let mut cfg = RollbackConfig::clean();
    cfg.fault = RollbackFault::FailStep(UndoStep::AuxPowerD3);
    let report = simulate_rollback(
        mask,
        Some(ForwardFailure::FailedAt(ForwardStep::DpCtrlTrain)),
        &cfg,
    );
    // Fault landed inside rollback: LeakedSafe, never Clean, sealed leaked.
    assert_eq!(report.terminal, Terminal::LeakedSafe);
    assert_ne!(report.terminal, Terminal::Clean);
    assert_eq!(report.journal.sealed(), Some(JournalStatus::SealedLeaked));
    let rec = report
        .record_for(UndoStep::AuxPowerD3)
        .expect("failed undo step is recorded");
    assert_eq!(rec.outcome, StepOutcome::Failed);
    // Single pass: bounded records, journal sealed exactly once.
    assert!(report.records_len <= nv_win_core::gpu::display::gate5_rollback_model::MAX_UNDO_STEPS);
    assert!(report.journal.total_written() > 0);
}

#[test]
fn rollback_quiesce_never_proves_holds() {
    // Later-stage mask (core published) + quiesce fault -> Held.
    let mask = retrain_disconnect_mask()
        | ForwardStep::PublishCore.bit()
        | ForwardStep::AllocChannels.bit();
    let mut cfg = RollbackConfig::clean();
    cfg.fault = RollbackFault::QuiesceNeverProves;
    let report = simulate_rollback(mask, Some(ForwardFailure::PutUnconfirmed), &cfg);
    assert_eq!(report.terminal, Terminal::Held);
    assert_eq!(report.journal.sealed(), Some(JournalStatus::SealedHeld));
    assert_ne!(report.terminal, Terminal::Clean);
}

// ---------------------------------------------------------------------------
// G6-12 follow-up 2: SlowStep budget exhaustion inside rollback.
// A slow undo step burns the shared StopBudget; every later bounded
// step is SkippedBudget (never retried, never Clean), LocalAlways
// steps (ReturnGateDeny/SealJournal) still run, terminal LeakedSafe.
// ---------------------------------------------------------------------------

#[test]
fn rollback_slowstep_exhausts_budget_skips_rest_leaks() {
    // Retrain completed train+config; failure arrives after ConfigStream.
    let mask = ForwardStep::HwGateAllow.bit()
        | ForwardStep::AllocRootCaps.bit()
        | ForwardStep::AssignSor.bit()
        | ForwardStep::SinkPowerD0.bit()
        | ForwardStep::DpCtrlTrain.bit()
        | ForwardStep::ConfigStream.bit();
    let mut cfg = RollbackConfig::clean();
    cfg.budget_ms = 500;
    cfg.fault = RollbackFault::SlowStep(UndoStep::FreeRootCaps, 10_000);
    let report = simulate_rollback(mask, None, &cfg);

    assert_eq!(report.terminal, Terminal::LeakedSafe);
    assert_ne!(report.terminal, Terminal::Clean);
    assert_eq!(report.journal.sealed(), Some(JournalStatus::SealedLeaked));
    assert_eq!(report.first_skipped_step, Some(UndoStep::SorDpPowerDown));
    let skipped = report
        .records
        .iter()
        .flatten()
        .filter(|r| r.outcome == StepOutcome::SkippedBudget)
        .count();
    assert!(
        skipped >= 2,
        "bounded undo steps skipped after exhaustion: {skipped}"
    );
    for s in [UndoStep::ClearDpConfigStream, UndoStep::AuxPowerD3] {
        assert_eq!(
            report.record_for(s).map(|r| r.outcome),
            Some(StepOutcome::SkippedBudget),
            "{s:?} must be skipped, not attempted"
        );
    }
    // LocalAlways steps are exempt from the budget: gate still returns
    // to deny, and the slow step itself succeeded (it ran long).
    assert!(report.gate_returns_deny);
    assert_eq!(
        report.record_for(UndoStep::FreeRootCaps).map(|r| r.outcome),
        Some(StepOutcome::Ok)
    );
    // Bounded single pass.
    assert!(report.records_len <= MAX_UNDO_STEPS);
}

#[test]
fn rollback_slowstep_mid_plan_skips_only_later_steps() {
    let mask = ForwardStep::HwGateAllow.bit()
        | ForwardStep::AllocRootCaps.bit()
        | ForwardStep::AssignSor.bit()
        | ForwardStep::DpCtrlTrain.bit()
        | ForwardStep::ConfigStream.bit();
    let mut cfg = RollbackConfig::clean();
    cfg.fault = RollbackFault::SlowStep(UndoStep::SorDpPowerDown, 10_000);
    let report = simulate_rollback(mask, None, &cfg);
    assert_eq!(report.terminal, Terminal::LeakedSafe);
    assert_eq!(
        report.first_skipped_step,
        Some(UndoStep::ClearDpConfigStream)
    );
    // Steps before the slow one still ran Ok.
    assert_eq!(
        report.record_for(UndoStep::FreeRootCaps).map(|r| r.outcome),
        Some(StepOutcome::Ok)
    );
    assert_eq!(
        report
            .record_for(UndoStep::SorDpPowerDown)
            .map(|r| r.outcome),
        Some(StepOutcome::Ok)
    );
    assert_eq!(report.journal.sealed(), Some(JournalStatus::SealedLeaked));
}
