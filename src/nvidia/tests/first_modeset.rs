//! End-to-end offline `first_modeset` integration tests (P-Pi-02).
//! Evidence `[V]` offline only: no hardware, no external crates, fixed
//! fixtures, deterministic replay of the gate-5 first-modeset rehearsal.

use nv_win_core::gpu::display::dp_link_model::LinkRate;
use nv_win_core::gpu::display::first_modeset_model::{
    canonical_panel_edid, encode_trace, run_modeset, run_modeset_with_edid, AbortReason,
    FaultPoint, ModesetConfig, Outcome, ScriptedSink, Stage, TraceAction,
};

fn assert_before(
    trace: &nv_win_core::gpu::display::first_modeset_model::Trace,
    a: TraceAction,
    b: TraceAction,
) {
    let mut ia = usize::MAX;
    let mut ib = usize::MAX;
    let mut i = 0;
    while i < trace.len {
        if let Some(s) = trace.get(i) {
            if s.action == a && ia == usize::MAX {
                ia = i;
            }
            if s.action == b && ib == usize::MAX {
                ib = i;
            }
        }
        i += 1;
    }
    assert!(ia < ib, "{a:?} must precede {b:?}");
}

#[test]
fn happy_path_trace_order_and_digest() {
    let rep = run_modeset(&ModesetConfig::panel_opted_in(), &ScriptedSink::success());
    assert_eq!(rep.outcome, Outcome::Complete);
    assert_eq!(rep.trace.len, 25);
    assert_eq!(rep.trace_digest, 17862967898218945134);
    let trained = rep.trained.unwrap();
    assert_eq!((trained.rate, trained.lanes), (LinkRate::Hbr2, 1));
    let t = &rep.trace;
    // Pipeline order: readback -> EDID -> training -> gate -> EVO -> present.
    assert_before(t, TraceAction::SystemGetActive, TraceAction::EdidParse);
    assert_before(t, TraceAction::EdidParse, TraceAction::ModePick);
    assert_before(t, TraceAction::ModePick, TraceAction::AuxReadCaps);
    assert_before(
        t,
        TraceAction::AuxReadCaps,
        TraceAction::ExpectTrainedReadback,
    );
    assert_before(
        t,
        TraceAction::ExpectTrainedReadback,
        TraceAction::HwGateEvaluate,
    );
    assert_before(t, TraceAction::HwGateEvaluate, TraceAction::EvoPlanScanout);
    assert_before(
        t,
        TraceAction::EvoPlanScanout,
        TraceAction::EvoPublishCoreInterlocked,
    );
    assert_before(
        t,
        TraceAction::EvoPublishWindowInterlocked,
        TraceAction::PresentQueueFlip,
    );
    // Interlocked pair: Core publish immediately before Window publish.
    assert_eq!(t.count(TraceAction::EvoPublishCoreInterlocked), 1);
    assert_eq!(t.count(TraceAction::EvoPublishWindowInterlocked), 1);
}

#[test]
fn gate_denies_update_until_trained_and_opted_in() {
    // Default deny: no opt-in, UPDATE never planned or published.
    let rep = run_modeset(&ModesetConfig::panel_default(), &ScriptedSink::success());
    assert_eq!(
        rep.outcome,
        Outcome::Aborted {
            stage: Stage::HwGate,
            reason: AbortReason::HwGateDenied
        }
    );
    assert!(!rep.trace.contains(TraceAction::EvoPublishCoreInterlocked));

    // Never-trains sink: gate never even evaluated, no UPDATE anywhere.
    let rep = run_modeset(
        &ModesetConfig::panel_opted_in(),
        &ScriptedSink::never_trains(),
    );
    assert_eq!(
        rep.outcome,
        Outcome::Aborted {
            stage: Stage::LinkTraining,
            reason: AbortReason::TrainingExhausted
        }
    );
    assert!(!rep.trace.contains(TraceAction::HwGateEvaluate));
    assert!(!rep.trace.contains(TraceAction::EvoPublishWindowInterlocked));

    // Lying readback: trained claim is rejected before the gate.
    let rep = run_modeset(
        &ModesetConfig::panel_opted_in(),
        &ScriptedSink::lying_link_config(),
    );
    assert_eq!(
        rep.outcome,
        Outcome::Aborted {
            stage: Stage::LinkTraining,
            reason: AbortReason::LinkConfigMismatch
        }
    );
}

#[test]
fn every_fault_stage_aborts_fail_closed() {
    let faults = [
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
    for fault in faults {
        let mut cfg = ModesetConfig::panel_opted_in();
        cfg.fault = fault;
        let rep = run_modeset(&cfg, &ScriptedSink::success());
        assert!(
            matches!(rep.outcome, Outcome::Aborted { .. }),
            "fault {fault:?} must abort, got {:?}",
            rep.outcome
        );
        assert!(
            !rep.trace.contains(TraceAction::PresentSetVisible),
            "fault {fault:?}"
        );
    }
}

#[test]
fn determinism_and_trace_encoding() {
    let a = run_modeset(&ModesetConfig::panel_opted_in(), &ScriptedSink::success());
    let b = run_modeset(&ModesetConfig::panel_opted_in(), &ScriptedSink::success());
    assert_eq!(a, b);
    let mut buf_a = vec![0u8; 8192];
    let mut buf_b = vec![0u8; 8192];
    let na = encode_trace(&a.trace, &mut buf_a);
    let nb = encode_trace(&b.trace, &mut buf_b);
    assert_eq!(na, 25 * 20);
    assert_eq!(&buf_a[..na], &buf_b[..nb]);
}

#[test]
fn guest_edid_replay() {
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    let rep = run_modeset_with_edid(
        &ModesetConfig::panel_opted_in(),
        &ScriptedSink::success(),
        &edid,
    );
    assert_eq!(rep.outcome, Outcome::Complete);
    if let Some(b) = edid.get_mut(127) {
        *b ^= 0x40;
    }
    let rep = run_modeset_with_edid(
        &ModesetConfig::panel_opted_in(),
        &ScriptedSink::success(),
        &edid,
    );
    assert_eq!(
        rep.outcome,
        Outcome::Aborted {
            stage: Stage::EdidMode,
            reason: AbortReason::EdidInvalid
        }
    );
}

#[test]
fn gate_ladder_happy_path_and_fail_closed_training() {
    use nv_win_core::gpu::display::first_modeset_model::{
        run_gate_ladder, LadderOutcome, TraceAction as TA,
    };
    let rep = run_gate_ladder(&ModesetConfig::panel_opted_in(), &ScriptedSink::success());
    assert_eq!(rep.outcome, LadderOutcome::Complete);
    assert_eq!(rep.vsync_before_head_ops, 0);
    assert_eq!(rep.vsync_after_head_ops, 1);
    assert!(rep.gate4a_display_untouched);
    assert!(rep.trace.contains(TA::Gate4aTrained));
    assert!(rep.trace.contains(TA::HardwareVblankNotify));

    // Failed AUX training: gate 5 never runs, display untouched.
    let rep = run_gate_ladder(
        &ModesetConfig::panel_opted_in(),
        &ScriptedSink::never_trains(),
    );
    assert!(matches!(rep.outcome, LadderOutcome::Gate4aFailed { .. }));
    assert_eq!(rep.gate5, None);
    assert_eq!(rep.vsync_after_head_ops, 0);
    assert!(!rep.gate4a.trace.contains(TA::EvoPublishCoreInterlocked));
}

#[test]
fn full_ladder_e2e_real_builders_and_rollback() {
    use nv_win_core::gpu::display::first_modeset_model::{
        run_full_ladder_e2e, E2eOutcome, E2eStage,
    };
    use nv_win_core::gpu::display::gate5_rollback_model::Terminal;
    // Happy: AUX/RM training -> SOR/head streams -> hw vblank -> flip.
    let rep = run_full_ladder_e2e(
        &ModesetConfig::panel_opted_in(),
        &ScriptedSink::success(),
        None,
    );
    assert_eq!(rep.outcome, E2eOutcome::Complete);
    assert_eq!(rep.rm_train_step_idx, Some(13)); // G5-3c GSP_RM plan
    assert_eq!(
        (rep.owner_dwords, rep.core_dwords, rep.window_dwords),
        (12, 68, 68)
    );
    assert_eq!(rep.notify_ops, 1);
    assert!(rep.flip_completed);
    assert_eq!(rep.rollback, None);
    // Every injected step rolls back Clean with hw_gate back at DENY.
    for stage in [
        E2eStage::HwGateDeny,
        E2eStage::Aux,
        E2eStage::RmTrain,
        E2eStage::MethodEncode,
        E2eStage::ScanoutBind,
        E2eStage::HwVblank,
        E2eStage::FlipLatch,
    ] {
        let rep = run_full_ladder_e2e(
            &ModesetConfig::panel_opted_in(),
            &ScriptedSink::success(),
            Some(stage),
        );
        assert_eq!(rep.outcome, E2eOutcome::Failed { stage });
        assert!(rep.gate_deny_after, "stage {stage:?}");
        assert_eq!(
            rep.rollback.unwrap().terminal,
            Terminal::Clean,
            "stage {stage:?}"
        );
    }
}

#[test]
fn gate5a_only_rm_only_and_stream_words() {
    use nv_win_core::gpu::display::first_modeset_model::{run_gate5a_only, E2eOutcome};
    let rep = run_gate5a_only(
        &ModesetConfig::panel_opted_in(),
        &ScriptedSink::success(),
        None,
    );
    assert_eq!(rep.outcome, E2eOutcome::Complete);
    assert_eq!(
        (rep.owner_dwords, rep.core_dwords, rep.window_dwords),
        (0, 0, 0)
    );
    assert_eq!(
        (
            rep.stream_watermark,
            rep.stream_hblank_sym,
            rep.stream_vblank_sym
        ),
        (20, 9732, 68323)
    );
}
