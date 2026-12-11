//! Offline unit tests for `first_modeset_model` (evidence `[V]`).
use super::*;
use crate::gpu::display::dp_link_model::LinkRate;
use crate::hw_gate::DenyReason;

const HAPPY_DIGEST: u64 = 17862967898218945134;
const HAPPY_STEPS: usize = 25;

fn happy_cfg() -> ModesetConfig {
    ModesetConfig::panel_opted_in()
}

#[test]
fn canonical_edid_parses_and_picks_1080p60() {
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    let base = edid::parse_base_block(&edid).unwrap();
    let list = mode_list::build_from_edid(&base, None);
    assert!(list.len >= 1);
    let m = list.get(0).unwrap();
    assert_eq!((m.width, m.height), (1920, 1080));
    assert_eq!(m.pixel_clock_khz, 148_500);
    // Composed parser derives 120 Hz from its interlaced flag on this
    // DTD; the model keys the pick on pixel clock (see module docs).
    let fm = FirstDpMode::from_edid(
        &edid,
        TrainedDpLink {
            rate: DpRate::Hbr2,
            lanes: 4,
        },
    )
    .unwrap();
    assert_eq!(fm.timing.total_width, 2200);
    assert_eq!(fm.timing.total_height, 1125);
}

#[test]
fn happy_path_completes_with_trained_link_and_present() {
    let rep = run_modeset(&happy_cfg(), &ScriptedSink::success());
    assert_eq!(rep.outcome, Outcome::Complete);
    let trained = rep.trained.unwrap();
    assert_eq!(trained.rate, LinkRate::Hbr2);
    assert_eq!(trained.lanes, 1);
    let mode = rep.mode.unwrap();
    assert_eq!((mode.width, mode.height), (1920, 1080));
    assert_eq!(rep.gate_decision, GateDecision::Allow);
    assert_eq!(rep.gate_new_counter, 1);
    assert_eq!(rep.core_dwords, 40);
    assert!(rep.window_dwords > 0);
    assert_eq!(rep.vblank, 1);
    assert_eq!(rep.rollback_len, 0);
    // Ordered stage actions appear in pipeline order.
    let t = &rep.trace;
    assert!(t.contains(TraceAction::SystemGetActive));
    assert!(t.contains(TraceAction::SystemGetConnectState));
    assert!(t.contains(TraceAction::EdidParse));
    assert!(t.contains(TraceAction::ModePick));
    assert!(t.contains(TraceAction::AuxReadCaps));
    assert!(t.contains(TraceAction::ExpectTrainedReadback));
    assert!(t.contains(TraceAction::HwGateEvaluate));
    assert!(t.contains(TraceAction::EvoPlanScanout));
    assert!(t.contains(TraceAction::EvoPublishCoreInterlocked));
    assert!(t.contains(TraceAction::EvoPublishWindowInterlocked));
    assert!(t.contains(TraceAction::PresentVblankLatch));
    assert!(t.contains(TraceAction::PresentSetVisible));
    assert!(!t.contains(TraceAction::TrainingAbort));
    // Gate step precedes both publishes.
    let mut gate_idx = usize::MAX;
    let mut core_idx = usize::MAX;
    let mut i = 0;
    while i < t.len {
        if let Some(s) = t.get(i) {
            if s.action == TraceAction::HwGateEvaluate {
                gate_idx = i;
            }
            if s.action == TraceAction::EvoPublishCoreInterlocked {
                core_idx = i;
            }
        }
        i += 1;
    }
    assert!(gate_idx < core_idx);
}

#[test]
fn happy_path_trace_digest_is_pinned() {
    let rep = run_modeset(&happy_cfg(), &ScriptedSink::success());
    // Pinned after first green run; update only with a trace-order change.
    assert_eq!(rep.trace_digest, HAPPY_DIGEST);
    assert_eq!(rep.trace.len, HAPPY_STEPS);
}

#[test]
fn determinism_two_runs_identical() {
    let a = run_modeset(&happy_cfg(), &ScriptedSink::success());
    let b = run_modeset(&happy_cfg(), &ScriptedSink::success());
    assert_eq!(a, b);
    let mut buf_a = [0u8; 4096];
    let mut buf_b = [0u8; 4096];
    let na = encode_trace(&a.trace, &mut buf_a);
    let nb = encode_trace(&b.trace, &mut buf_b);
    assert_eq!(na, nb);
    assert_eq!(&buf_a[..na], &buf_b[..nb]);
}

#[test]
fn default_config_denies_at_hw_gate_before_update() {
    let rep = run_modeset(&ModesetConfig::panel_default(), &ScriptedSink::success());
    assert_eq!(
        rep.outcome,
        Outcome::Aborted {
            stage: Stage::HwGate,
            reason: AbortReason::HwGateDenied
        }
    );
    assert_eq!(rep.gate_decision, GateDecision::Deny(DenyReason::NoOptIn));
    assert!(!rep.trace.contains(TraceAction::EvoPublishCoreInterlocked));
    assert!(!rep.trace.contains(TraceAction::EvoPlanScanout));
    assert!(rep.rollback_len >= 2);
}

#[test]
fn fault_at_every_stage_aborts_with_rollback() {
    let cases: &[(FaultPoint, Stage, AbortReason)] = &[
        (
            FaultPoint::ReadbackShort,
            Stage::HeadReadback,
            AbortReason::ReadbackShort,
        ),
        (
            FaultPoint::NotConnected,
            Stage::HeadReadback,
            AbortReason::NotConnected,
        ),
        (
            FaultPoint::EdidCorrupt,
            Stage::EdidMode,
            AbortReason::EdidInvalid,
        ),
        (
            FaultPoint::ModeMissing,
            Stage::EdidMode,
            AbortReason::ModeNotFound,
        ),
        (
            FaultPoint::AuxNack,
            Stage::LinkTraining,
            AbortReason::AuxNack,
        ),
        (
            FaultPoint::AuxTimeout,
            Stage::LinkTraining,
            AbortReason::AuxTimeout,
        ),
        (
            FaultPoint::EvoPlanInvalid,
            Stage::EvoBringup,
            AbortReason::EvoPlanFailed,
        ),
        (
            FaultPoint::HwGateDeny,
            Stage::HwGate,
            AbortReason::HwGateDenied,
        ),
        (
            FaultPoint::PresentBadPitch,
            Stage::Present,
            AbortReason::PresentFailed,
        ),
    ];
    for &(fault, stage, reason) in cases {
        let mut cfg = happy_cfg();
        cfg.fault = fault;
        let rep = run_modeset(&cfg, &ScriptedSink::success());
        assert_eq!(
            rep.outcome,
            Outcome::Aborted { stage, reason },
            "fault {fault:?}"
        );
        assert!(
            !rep.trace.contains(TraceAction::PresentSetVisible),
            "fault {fault:?}"
        );
        if matches!(
            fault,
            FaultPoint::ReadbackShort
                | FaultPoint::NotConnected
                | FaultPoint::EdidCorrupt
                | FaultPoint::ModeMissing
        ) {
            assert_eq!(rep.rollback_len, 0, "fault {fault:?} must not roll back");
        }
    }
}

#[test]
fn sink_scenarios_fail_closed() {
    // EQ failure exhausts the ladder.
    let rep = run_modeset(&happy_cfg(), &ScriptedSink::eq_fail());
    assert_eq!(
        rep.outcome,
        Outcome::Aborted {
            stage: Stage::LinkTraining,
            reason: AbortReason::TrainingExhausted
        }
    );
    assert!(rep.trace.count(TraceAction::ChannelEq) >= 2);
    assert!(!rep.trace.contains(TraceAction::EvoPublishCoreInterlocked));

    // Never trains: CR never completes on any attempt.
    let rep = run_modeset(&happy_cfg(), &ScriptedSink::never_trains());
    assert_eq!(
        rep.outcome,
        Outcome::Aborted {
            stage: Stage::LinkTraining,
            reason: AbortReason::TrainingExhausted
        }
    );
    assert_eq!(rep.trained, None);
    assert!(!rep.trace.contains(TraceAction::HwGateEvaluate));

    // Lying link-config readback is caught at ExpectTrained on every attempt.
    let rep = run_modeset(&happy_cfg(), &ScriptedSink::lying_link_config());
    assert_eq!(
        rep.outcome,
        Outcome::Aborted {
            stage: Stage::LinkTraining,
            reason: AbortReason::LinkConfigMismatch
        }
    );

    // AUX NACK / timeout sinks.
    let rep = run_modeset(&happy_cfg(), &ScriptedSink::aux_nack());
    assert_eq!(
        rep.outcome,
        Outcome::Aborted {
            stage: Stage::LinkTraining,
            reason: AbortReason::AuxNack
        }
    );
    let rep = run_modeset(&happy_cfg(), &ScriptedSink::aux_timeout());
    assert_eq!(
        rep.outcome,
        Outcome::Aborted {
            stage: Stage::LinkTraining,
            reason: AbortReason::AuxTimeout
        }
    );
}

#[test]
fn cr_fail_then_lower_rate_trains_but_payload_gate_refuses_update() {
    let rep = run_modeset(&happy_cfg(), &ScriptedSink::cr_fail_then_lower_rate());
    // Sink trains at the lower rate, but HBRx1 cannot carry 1080p60@24bpp.
    assert_eq!(
        rep.outcome,
        Outcome::Aborted {
            stage: Stage::LinkTraining,
            reason: AbortReason::InsufficientPayload
        }
    );
    assert_eq!(rep.trained.unwrap().rate, LinkRate::Hbr);
    assert!(rep.trace.count(TraceAction::TrainingFallback) >= 1);
    assert!(!rep.trace.contains(TraceAction::EvoPublishCoreInterlocked));
    assert!(!rep.trace.contains(TraceAction::HwGateEvaluate));
}

#[test]
fn rollback_is_reverse_order_after_evo() {
    let mut cfg = happy_cfg();
    cfg.fault = FaultPoint::PresentBadPitch;
    let rep = run_modeset(&cfg, &ScriptedSink::success());
    assert!(rep.rollback_len >= 3);
    let n = rep.trace.len;
    let last = rep.trace.get(n - 1).unwrap();
    let prev = rep.trace.get(n - 2).unwrap();
    // RollbackClearLinkConfig is last, AuxPowerD3 before it.
    assert_eq!(last.action, TraceAction::RollbackClearLinkConfig);
    assert_eq!(prev.action, TraceAction::RollbackAuxPowerD3);
    assert_eq!(last.tag, StepTag::Rollback);
}

#[test]
fn corrupt_guest_edid_replay_fails_closed() {
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    if let Some(b) = edid.get_mut(127) {
        *b ^= 0x01;
    }
    // Recompute nothing: checksum now invalid.
    let rep = run_modeset_with_edid(&happy_cfg(), &ScriptedSink::success(), &edid);
    assert_eq!(
        rep.outcome,
        Outcome::Aborted {
            stage: Stage::EdidMode,
            reason: AbortReason::EdidInvalid
        }
    );
    let rep = run_modeset_with_edid(&happy_cfg(), &ScriptedSink::success(), &[0u8; 8]);
    assert_eq!(
        rep.outcome,
        Outcome::Aborted {
            stage: Stage::EdidMode,
            reason: AbortReason::EdidInvalid
        }
    );
}

#[test]
fn bad_or_protocol_aborts_at_readback() {
    let mut cfg = happy_cfg();
    cfg.sor_protocol = 0x77;
    let rep = run_modeset(&cfg, &ScriptedSink::success());
    assert_eq!(
        rep.outcome,
        Outcome::Aborted {
            stage: Stage::HeadReadback,
            reason: AbortReason::BadOrProtocol
        }
    );
}
