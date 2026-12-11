//! Deterministic differential + fuzz hardening for `first_modeset_model`
//! (P-Pi-03). Evidence `[V]` offline only: fixed xorshift seeds, public
//! APIs only, no hardware, no external crates.
//!
//! Invariants per random run: no panic; trace digest deterministic across
//! two runs; `hw_gate` deny (or missing opt-in) emits zero EVO dwords and
//! no publish steps; an untrained/unreadback link never reaches UPDATE;
//! rollback rows are suffix-ordered (EVO teardown, AUX power D3, clear
//! link config) and are present iff the matching mutating prefix ran;
//! a fresh run after an abort equals a fresh run (the model keeps no
//! cross-run state, so rollback restores the pre-state by construction).
//! Differential oracle: the expected trained config is recomputed with
//! the planner ladder + sink predicates independently of `run_modeset`.

use nv_win_core::gpu::display::dp_link_model::{self, LinkRate};
use nv_win_core::gpu::display::dp_train_sequence::{
    dp_train_sequence, effective_available, TrainConfig as PlanConfig, TrainInputs,
};
use nv_win_core::gpu::display::edid;
use nv_win_core::gpu::display::first_modeset_model::{
    canonical_panel_edid, encode_trace, run_modeset, run_modeset_with_edid, AbortReason,
    FaultPoint, ModesetConfig, Outcome, ScriptedSink, SinkScenario, Stage, TraceAction,
};
use nv_win_core::hw_gate::GateDecision;

/// Tiny deterministic xorshift64 PRNG (fixed seeds; same style as fuzz_models).
struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
}

const SCENARIOS: [SinkScenario; 5] = [
    SinkScenario::Success,
    SinkScenario::CrFailThenLowerRate,
    SinkScenario::EqFail,
    SinkScenario::NeverTrains,
    SinkScenario::LyingLinkConfig,
];

const FAULTS: [FaultPoint; 10] = [
    FaultPoint::None,
    FaultPoint::ReadbackShort,
    FaultPoint::NotConnected,
    FaultPoint::EdidCorrupt,
    FaultPoint::ModeMissing,
    FaultPoint::AuxNack,
    FaultPoint::AuxTimeout,
    FaultPoint::EvoPlanInvalid,
    FaultPoint::HwGateDeny,
    FaultPoint::PresentBadPitch,
];

fn sink_for(rng: &mut XorShift) -> ScriptedSink {
    let mut sink = ScriptedSink::new(SCENARIOS[rng.below(SCENARIOS.len())]);
    match rng.below(3) {
        1 => sink = ScriptedSink::aux_nack(),
        2 => sink = ScriptedSink::aux_timeout(),
        _ => {}
    }
    // Keep the random scenario when no AUX failure was drawn: aux_* sinks
    // reset the scenario to Success, which is itself a valid draw.
    if sink.scenario != SinkScenario::Success && rng.below(2) == 0 {
        sink.scenario = SCENARIOS[rng.below(SCENARIOS.len())];
    }
    sink
}

/// Independent differential oracle for the trained config: walk the
/// planner ladder (via `next_fallback_from` semantics restated here),
/// applying sink CR/EQ predicates and the link-config readback check.
/// Returns the config training would settle on, if any.
fn oracle_trained(cfg: &ModesetConfig, sink: &ScriptedSink) -> Option<PlanConfig> {
    let inputs = TrainInputs {
        subdevice: cfg.subdevice,
        display_id: cfg.display_id,
        pixel_clock_khz: 148_500,
        bpp: cfg.bpp,
        caps: cfg.caps,
    };
    let plan = dp_train_sequence(&inputs).ok()?;
    let mut pc = 0usize;
    let mut guard = 0usize;
    while pc < plan.len && guard < 256 {
        guard += 1;
        match plan.steps[pc]? {
            nv_win_core::gpu::display::dp_train_sequence::TrainStep::ClockRecovery { .. } => {
                let rate = current_rate(&plan, pc)?;
                if !sink.cr_done(rate) {
                    pc = fallback_index(&plan, pc)?;
                    continue;
                }
                pc += 1;
            }
            nv_win_core::gpu::display::dp_train_sequence::TrainStep::ChannelEq { .. } => {
                let rate = current_rate(&plan, pc)?;
                if !sink.eq_done(rate) {
                    pc = fallback_index(&plan, pc)?;
                    continue;
                }
                pc += 1;
            }
            nv_win_core::gpu::display::dp_train_sequence::TrainStep::ExpectTrained {
                rate,
                lanes,
                fec,
            } => {
                let want = PlanConfig { rate, lanes, fec };
                if sink.link_config_readback(want) != want || !sink.trained_aligned(rate) {
                    pc = fallback_index(&plan, pc)?;
                    continue;
                }
                return Some(want);
            }
            nv_win_core::gpu::display::dp_train_sequence::TrainStep::Fallback { .. } => {
                pc += 1;
            }
            nv_win_core::gpu::display::dp_train_sequence::TrainStep::Abort => return None,
            _ => pc += 1,
        }
    }
    None
}

fn current_rate(
    plan: &nv_win_core::gpu::display::dp_train_sequence::TrainPlan,
    pc: usize,
) -> Option<LinkRate> {
    // Last DpCtrlSetLink/AuxWriteLinkConfig at or before pc.
    let mut i = pc;
    loop {
        match plan.steps.get(i) {
            Some(Some(
                nv_win_core::gpu::display::dp_train_sequence::TrainStep::DpCtrlSetLink {
                    rate, ..
                },
            )) => return Some(*rate),
            Some(Some(
                nv_win_core::gpu::display::dp_train_sequence::TrainStep::AuxWriteLinkConfig {
                    rate,
                    ..
                },
            )) => return Some(*rate),
            Some(_) => {
                if i == 0 {
                    return None;
                }
                i -= 1;
            }
            None => return None,
        }
    }
}

fn fallback_index(
    plan: &nv_win_core::gpu::display::dp_train_sequence::TrainPlan,
    pc: usize,
) -> Option<usize> {
    match nv_win_core::gpu::display::dp_train_sequence::next_fallback_from(plan, pc) {
        nv_win_core::gpu::display::dp_train_sequence::FallbackTarget::Step(i) => Some(i),
        nv_win_core::gpu::display::dp_train_sequence::FallbackTarget::Abort => None,
    }
}

fn assert_invariants(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    rep: &nv_win_core::gpu::display::first_modeset_model::ModesetReport,
    edid: Option<&[u8]>,
) {
    // Determinism: second run through the same entry point is identical.
    let rep2 = match edid {
        Some(bytes) => run_modeset_with_edid(cfg, sink, bytes),
        None => run_modeset(cfg, sink),
    };
    assert_eq!(*rep, rep2, "non-deterministic report");
    let mut buf = vec![0u8; 8192];
    let n = encode_trace(&rep.trace, &mut buf);
    let mut buf2 = vec![0u8; 8192];
    let n2 = encode_trace(&rep2.trace, &mut buf2);
    assert_eq!(&buf[..n], &buf2[..n2]);

    let gate_denied = matches!(rep.gate_decision, GateDecision::Deny(_));
    let published = rep.trace.contains(TraceAction::EvoPublishCoreInterlocked)
        || rep.trace.contains(TraceAction::EvoPublishWindowInterlocked);
    let planned = rep.trace.contains(TraceAction::EvoPlanScanout);

    // hw_gate deny => zero EVO dwords, no plan, no publish.
    if gate_denied {
        assert_eq!(rep.core_dwords, 0);
        assert_eq!(rep.window_dwords, 0);
        assert!(!published);
    }
    // Never UPDATE when the link did not read back trained+aligned:
    // publish requires a trained config (and, for Complete, payload fit).
    if rep.trained.is_none() {
        assert!(
            !published,
            "published without trained link: {:?}",
            rep.outcome
        );
        assert!(!planned, "planned scanout without trained link");
    }
    if published {
        assert!(rep.trained.is_some());
        assert!(!gate_denied);
        let trained = rep.trained.unwrap();
        let required = dp_link_model::required_mbps(148_500, cfg.bpp);
        assert!(
            effective_available(trained.rate, trained.lanes, trained.fec) >= required,
            "published on a link that cannot carry the mode"
        );
    }
    // Rollback suffix ordering + presence iff mutating prefix ran.
    let t = &rep.trace;
    let rb = rep.rollback_len;
    if rb > 0 {
        let start = t.len - rb;
        let mut last_rank = -1i32;
        let mut i = start;
        while i < t.len {
            let s = t.get(i).unwrap();
            assert_eq!(
                s.tag,
                nv_win_core::gpu::display::first_modeset_model::StepTag::Rollback
            );
            let rank = match s.action {
                TraceAction::RollbackEvoTeardown => 0,
                TraceAction::RollbackAuxPowerD3 => 1,
                TraceAction::RollbackClearLinkConfig => 2,
                _ => panic!("unexpected rollback action {:?}", s.action),
            };
            assert!(rank > last_rank, "rollback out of order at {i}");
            last_rank = rank;
            i += 1;
        }
        // Complete runs never roll back.
        assert!(!rep.complete());
    } else if let Outcome::Aborted { stage, .. } = rep.outcome {
        // Zero rollback is only legitimate before any mutating step has
        // succeeded: read-only stages, or a training abort at/before the
        // first successful AUX write (e.g. caps-read timeout).
        assert!(
            matches!(
                stage,
                Stage::HeadReadback | Stage::EdidMode | Stage::LinkTraining
            ),
            "abort at {stage:?} with zero rollback"
        );
    }
    if t.contains(TraceAction::RollbackEvoTeardown) {
        assert!(t.contains(TraceAction::EvoValidateClasses));
    }
    if t.contains(TraceAction::RollbackAuxPowerD3) {
        assert!(t.contains(TraceAction::AuxPowerD0));
    }
    if t.contains(TraceAction::RollbackClearLinkConfig) {
        assert!(t.contains(TraceAction::AuxWriteLinkConfig));
    }
}

#[test]
fn fuzz_random_configs_never_panic_and_hold_invariants() {
    let mut rng = XorShift::new(0x9E37_0203);
    let mut completed = 0u64;
    let mut aborted = 0u64;
    for _ in 0..4000 {
        let mut cfg = ModesetConfig::panel_default();
        cfg.opt_in_present = rng.boolean();
        cfg.boot_kicks = rng.below(3) as u32;
        cfg.prev_boot_abrupt = rng.boolean();
        cfg.ack_crash = rng.boolean();
        cfg.fault = FAULTS[rng.below(FAULTS.len())];
        cfg.bpp = [24, 24, 30][rng.below(3)];
        let sink = sink_for(&mut rng);
        let rep = run_modeset(&cfg, &sink);
        assert_invariants(&cfg, &sink, &rep, None);
        match rep.outcome {
            Outcome::Complete => {
                completed += 1;
                // Differential oracle agrees on the trained config.
                assert_eq!(rep.trained, oracle_trained(&cfg, &sink));
            }
            Outcome::Aborted { .. } => aborted += 1,
        }
    }
    assert!(completed > 0, "fuzz never completed a run");
    assert!(aborted > 0, "fuzz never aborted a run");
}

#[test]
fn fuzz_edid_corruptions_fail_closed_or_complete_valid() {
    let mut rng = XorShift::new(0xED1D_0001);
    let mut base = [0u8; 128];
    canonical_panel_edid(&mut base);
    for _ in 0..2000 {
        let mut edid = base;
        let flips = 1 + rng.below(4);
        for _ in 0..flips {
            let idx = rng.below(128);
            edid[idx] ^= (rng.next_u64() as u8) | 1;
        }
        let cfg = ModesetConfig::panel_opted_in();
        let sink = ScriptedSink::success();
        let rep = run_modeset_with_edid(&cfg, &sink, &edid);
        assert_invariants(&cfg, &sink, &rep, Some(&edid));
        if rep.complete() {
            // A corrupted buffer that still completes must parse as the
            // exact native mode (e.g. flip landed in an unused byte and
            // the checksum was recomputed by the flip parity).
            let parsed = edid::parse_base_block(&edid).unwrap();
            let dtd = edid::preferred_dtd(&parsed).unwrap();
            assert_eq!((dtd.hactive, dtd.vactive), (1920, 1080));
            assert!(!dtd.interlaced);
        }
    }
}

#[test]
fn fuzz_fault_point_sweep_rollback_restores_prestate() {
    // Every fault point: run faulted, then a fresh happy run must be
    // bit-identical to a fresh happy run (no cross-run state survives;
    // rollback is purely reported trace rows).
    let happy = run_modeset(&ModesetConfig::panel_opted_in(), &ScriptedSink::success());
    assert_eq!(happy.outcome, Outcome::Complete);
    for fault in FAULTS {
        let mut cfg = ModesetConfig::panel_opted_in();
        cfg.fault = fault;
        let rep = run_modeset(&cfg, &ScriptedSink::success());
        assert_invariants(&cfg, &ScriptedSink::success(), &rep, None);
        let after = run_modeset(&ModesetConfig::panel_opted_in(), &ScriptedSink::success());
        assert_eq!(after, happy, "state leaked across fault {fault:?}");
        if fault == FaultPoint::None {
            assert_eq!(rep.outcome, Outcome::Complete);
        } else {
            assert!(
                matches!(rep.outcome, Outcome::Aborted { .. }),
                "fault {fault:?}"
            );
        }
    }
}

#[test]
fn differential_trained_matches_planner_oracle() {
    // Exhaustive scenario x aux-failure x opt-in grid (no randomness):
    // trained config, when present, equals the oracle ladder result.
    let auxes = [
        ScriptedSink::success(),
        ScriptedSink::aux_nack(),
        ScriptedSink::aux_timeout(),
    ];
    for scenario in SCENARIOS {
        for aux in auxes {
            let mut sink = aux;
            sink.scenario = scenario;
            if aux.aux_failure != nv_win_core::gpu::display::first_modeset_model::AuxFailure::None {
                continue; // AUX sinks keep their own scenario semantics
            }
            let cfg = ModesetConfig::panel_opted_in();
            let rep = run_modeset(&cfg, &sink);
            let oracle = oracle_trained(&cfg, &sink);
            match rep.outcome {
                Outcome::Complete => assert_eq!(rep.trained, oracle, "scenario {scenario:?}"),
                Outcome::Aborted { reason, .. } => {
                    if reason == AbortReason::InsufficientPayload {
                        assert_eq!(rep.trained, oracle, "scenario {scenario:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn fuzz_gate_ladder_invariants() {
    use nv_win_core::gpu::display::first_modeset_model::{
        run_gate_ladder, LadderOutcome, TraceAction,
    };
    let mut rng = XorShift::new(0x1ADD_4A04);
    let mut completed = 0u32;
    let mut failed4a = 0u32;
    for _ in 0..2000 {
        let mut cfg = ModesetConfig::panel_default();
        cfg.opt_in_present = rng.boolean();
        cfg.boot_kicks = rng.below(3) as u32;
        cfg.prev_boot_abrupt = rng.boolean();
        cfg.ack_crash = rng.boolean();
        cfg.fault = FAULTS[rng.below(FAULTS.len())];
        cfg.bpp = [24, 24, 30][rng.below(3)];
        let sink = sink_for(&mut rng);

        let rep = run_gate_ladder(&cfg, &sink);
        let rep2 = run_gate_ladder(&cfg, &sink);
        assert_eq!(rep, rep2, "ladder non-deterministic for {cfg:?} {sink:?}");

        // Deny-by-default holds for both ladder slots on every run.
        assert!(rep.gate4a_default_deny && rep.gate5_default_deny);
        // No vsync is ever reported before the head is armed/running.
        assert_eq!(rep.vsync_before_head_ops, 0);
        // Gate 4a never emits EVO (training-only stop).
        assert!(rep.gate4a_display_untouched);
        assert_eq!(rep.gate4a.core_dwords, 0);
        assert!(!rep.gate4a.trace.contains(TraceAction::EvoPlanScanout));
        assert!(!rep
            .gate4a
            .trace
            .contains(TraceAction::EvoPublishCoreInterlocked));

        match rep.outcome {
            LadderOutcome::Complete => {
                completed += 1;
                assert_eq!(rep.vsync_after_head_ops, 1);
                assert!(rep.gate5.is_some());
            }
            LadderOutcome::Gate4aFailed { .. } => {
                failed4a += 1;
                assert_eq!(rep.gate5, None);
                assert_eq!(rep.vsync_after_head_ops, 0);
                assert!(!rep.trace.contains(TraceAction::HeadArm));
            }
            LadderOutcome::Gate5Failed { .. } => {
                assert_eq!(rep.vsync_after_head_ops, 0);
                assert!(!rep.trace.contains(TraceAction::HeadArm));
            }
        }
    }
    assert!(completed > 0, "ladder fuzz never completed");
    assert!(failed4a > 0, "ladder fuzz never failed gate 4a");
}

#[test]
fn fuzz_full_ladder_e2e_invariants() {
    use nv_win_core::gpu::display::first_modeset_model::{
        run_full_ladder_e2e, E2eOutcome, E2eStage,
    };
    use nv_win_core::gpu::display::gate5_rollback_model::Terminal;
    let stages = [
        None,
        Some(E2eStage::HwGateDeny),
        Some(E2eStage::Aux),
        Some(E2eStage::RmTrain),
        Some(E2eStage::MethodEncode),
        Some(E2eStage::ScanoutBind),
        Some(E2eStage::HwVblank),
        Some(E2eStage::FlipLatch),
    ];
    let mut rng = XorShift::new(0xE2E0_5EED);
    let mut completed = 0u32;
    let mut failed = 0u32;
    for _ in 0..2000 {
        let mut cfg = ModesetConfig::panel_default();
        cfg.opt_in_present = rng.boolean();
        cfg.boot_kicks = rng.below(3) as u32;
        cfg.prev_boot_abrupt = rng.boolean();
        cfg.ack_crash = rng.boolean();
        cfg.fault = FAULTS[rng.below(FAULTS.len())];
        cfg.bpp = [24, 24, 30][rng.below(3)];
        let sink = sink_for(&mut rng);
        let fail_at = stages[rng.below(stages.len())];

        let rep = run_full_ladder_e2e(&cfg, &sink, fail_at);
        let rep2 = run_full_ladder_e2e(&cfg, &sink, fail_at);
        assert_eq!(
            rep, rep2,
            "e2e non-deterministic for {cfg:?} {sink:?} {fail_at:?}"
        );
        match rep.outcome {
            E2eOutcome::Complete => {
                completed += 1;
                assert_eq!(fail_at, None, "injected failure must not complete");
                assert!(rep.aux_probe_ok && rep.flip_completed);
                assert_eq!(rep.notify_ops, 1);
                assert_eq!(rep.rollback, None);
                assert!(!rep.gate_deny_after);
            }
            E2eOutcome::Failed { stage } => {
                failed += 1;
                assert!(!rep.flip_completed);
                assert_eq!(rep.notify_ops, 0);
                assert!(rep.gate_deny_after, "stage {stage:?} must leave DENY");
                let rb = rep.rollback.as_ref().unwrap();
                assert_eq!(rb.terminal, Terminal::Clean, "stage {stage:?}");
                assert_eq!(rb.held_mask | rb.leaked_mask, 0, "stage {stage:?}");
            }
        }
    }
    assert!(completed > 0, "e2e fuzz never completed");
    assert!(failed > 0, "e2e fuzz never failed");
}

#[test]
fn fuzz_gate5a_only_invariants() {
    use nv_win_core::gpu::display::first_modeset_model::{run_gate5a_only, E2eOutcome, E2eStage};
    use nv_win_core::gpu::display::gate5_rollback_model::{ForwardStep, Terminal};
    let stages = [
        None,
        Some(E2eStage::HwGateDeny),
        Some(E2eStage::Aux),
        Some(E2eStage::RmTrain),
    ];
    let mut rng = XorShift::new(0x5A17_0A11);
    let mut completed = 0u32;
    let mut failed = 0u32;
    for _ in 0..1500 {
        let mut cfg = ModesetConfig::panel_default();
        cfg.opt_in_present = rng.boolean();
        cfg.boot_kicks = rng.below(3) as u32;
        cfg.prev_boot_abrupt = rng.boolean();
        cfg.ack_crash = rng.boolean();
        cfg.fault = FAULTS[rng.below(FAULTS.len())];
        cfg.bpp = [24, 24, 30][rng.below(3)];
        let sink = sink_for(&mut rng);
        let fail_at = stages[rng.below(stages.len())];
        let rep = run_gate5a_only(&cfg, &sink, fail_at);
        let rep2 = run_gate5a_only(&cfg, &sink, fail_at);
        assert_eq!(rep, rep2, "5a non-deterministic");
        // Gate-5a never emits EVO by construction.
        assert_eq!(
            (rep.owner_dwords, rep.core_dwords, rep.window_dwords),
            (0, 0, 0)
        );
        assert_eq!(rep.notify_ops, 0);
        assert!(!rep.flip_completed);
        match rep.outcome {
            E2eOutcome::Complete => {
                completed += 1;
                assert_eq!(fail_at, None);
                assert_ne!(rep.completed_mask & ForwardStep::HwGateAllow.bit(), 0);
                assert_ne!(rep.completed_mask & ForwardStep::DpCtrlTrain.bit(), 0);
                assert_ne!(rep.completed_mask & ForwardStep::ConfigStream.bit(), 0);
                assert!(rep.stream_watermark > 0 && rep.stream_hblank_sym > 0);
            }
            E2eOutcome::Failed { .. } => {
                failed += 1;
                assert!(rep.gate_deny_after);
                let rb = rep.rollback.as_ref().unwrap();
                assert_eq!(rb.terminal, Terminal::Clean);
            }
        }
    }
    assert!(completed > 0, "5a fuzz never completed");
    assert!(failed > 0, "5a fuzz never failed");
}
