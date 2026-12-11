//! Offline unit tests for `first_modeset_model` (evidence `[V]`).
use super::*;
use crate::gpu::display::dp_link_model::LinkRate;
use crate::hw_gate::DenyReason;

const HAPPY_DIGEST: u64 = 635708756351368045;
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
    assert_eq!(m.refresh_hz, 60);
    assert!(!m.interlaced);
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
    assert_eq!((mode.width, mode.height, mode.refresh_hz), (1920, 1080, 60));
    assert!(!mode.interlaced);
    assert_eq!(rep.gate_decision, GateDecision::Allow);
    assert_eq!(rep.gate_new_counter, 1);
    assert_eq!(rep.core_dwords, evo_method_stream::CORE_DWORDS);
    assert_eq!(rep.window_dwords, evo_method_stream::WINDOW_DWORDS);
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
    // This changed from the old 40/20 simplified planner to G5-2's complete
    // 68/68 method batches. The trace now includes hashes of those exact
    // dwords, so a method payload change also moves the digest.
    assert_eq!(rep.trace_digest, HAPPY_DIGEST);
    assert_eq!(rep.trace.len, HAPPY_STEPS);
}

#[test]
fn legacy_trace_pins_the_encoded_g5_method_dwords() {
    let cfg = happy_cfg();
    let rep = run_modeset(&cfg, &ScriptedSink::success());
    let row = (0..rep.trace.len)
        .filter_map(|i| rep.trace.get(i))
        .find(|s| s.action == TraceAction::EvoPlanScanout)
        .unwrap();
    let mut owner = [0; evo_method_stream::OWNER_DWORDS];
    let mut core = [0; evo_method_stream::CORE_DWORDS];
    let mut window = [0; evo_method_stream::WINDOW_DWORDS];
    let mut edid = [0; 128];
    canonical_panel_edid(&mut edid);
    let trained = TrainConfig {
        rate: LinkRate::Hbr2,
        lanes: 1,
        fec: false,
    };
    encode_rehearsal_method_stream(
        &cfg,
        trained,
        &edid,
        cfg.surface_gpu_va,
        &mut owner,
        &mut core,
        &mut window,
    )
    .unwrap();
    assert_eq!(row.detail, method_dwords_digest(&core));
    assert_eq!(row.expected, method_dwords_digest(&window));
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

#[test]
fn ladder_happy_path_gate4a_then_gate5_then_hw_vblank() {
    let rep = run_gate_ladder(&happy_cfg(), &ScriptedSink::success());
    assert_eq!(rep.outcome, LadderOutcome::Complete);
    assert!(rep.gate4a_default_deny && rep.gate5_default_deny);
    assert!(rep.gate4a.stopped_after_training);
    assert!(rep.gate4a_display_untouched);
    assert!(!rep.gate4a.trace.contains(TraceAction::EvoPlanScanout));
    assert!(!rep
        .gate4a
        .trace
        .contains(TraceAction::EvoPublishCoreInterlocked));
    assert_eq!(rep.gate4a.core_dwords, 0);
    let trained = rep.trained.unwrap();
    assert_eq!((trained.rate, trained.lanes), (LinkRate::Hbr2, 1));
    let gate5 = rep.gate5.unwrap();
    assert_eq!(gate5.outcome, Outcome::Complete);
    assert_eq!(gate5.trace_digest, HAPPY_DIGEST);
    // No vsync before the head runs; exactly one after the first hw vblank.
    assert_eq!(rep.vsync_before_head_ops, 0);
    assert_eq!(rep.vsync_after_head_ops, 1);
    assert!(rep.trace.contains(TraceAction::Gate4aBegin));
    assert!(rep.trace.contains(TraceAction::Gate4aTrained));
    assert!(rep.trace.contains(TraceAction::Gate5Begin));
    assert!(rep.trace.contains(TraceAction::HeadArm));
    assert!(rep.trace.contains(TraceAction::HardwareVblankNotify));
    assert!(rep.trace.contains(TraceAction::SoftwareTickIgnored));
}

#[test]
fn ladder_failed_training_fails_closed_and_never_reaches_gate5() {
    for sink in [
        ScriptedSink::aux_nack(),
        ScriptedSink::aux_timeout(),
        ScriptedSink::eq_fail(),
        ScriptedSink::never_trains(),
        ScriptedSink::lying_link_config(),
    ] {
        let rep = run_gate_ladder(&happy_cfg(), &sink);
        assert!(
            matches!(rep.outcome, LadderOutcome::Gate4aFailed { .. }),
            "sink {sink:?}"
        );
        assert_eq!(rep.gate5, None, "sink {sink:?}");
        assert!(rep.gate4a_display_untouched, "sink {sink:?}");
        assert_eq!(rep.vsync_before_head_ops, 0, "sink {sink:?}");
        assert_eq!(rep.vsync_after_head_ops, 0, "sink {sink:?}");
        assert!(!rep.gate4a.trace.contains(TraceAction::EvoPlanScanout));
        assert_eq!(rep.gate4a.core_dwords, 0);
    }
}

#[test]
fn ladder_gate5_failure_still_leaves_no_vsync() {
    // Training succeeds (4a passes) but the gate-5 hw_gate denies:
    // head never arms, so no hardware vsync notify either.
    let rep = run_gate_ladder(&ModesetConfig::panel_default(), &ScriptedSink::success());
    assert_eq!(
        rep.outcome,
        LadderOutcome::Gate5Failed {
            stage: Stage::HwGate,
            reason: AbortReason::HwGateDenied
        }
    );
    assert!(rep.gate4a.stopped_after_training);
    assert_eq!(rep.vsync_before_head_ops, 0);
    assert_eq!(rep.vsync_after_head_ops, 0);
    assert!(!rep.trace.contains(TraceAction::HeadArm));
}

#[test]
fn gate_default_denies_every_transition() {
    // Exhaustive over requested gate; representative kick counters.
    let kicks = [0u32, 1, 2, 7, 255, u32::MAX];
    let mut gate: u16 = 0;
    while gate <= 255 {
        let mut k = 0;
        while k < kicks.len() {
            if let Some(&boot) = kicks.get(k) {
                assert!(
                    gate_default_denies(gate as u8, boot),
                    "gate {gate} kicks {boot}"
                );
            }
            k += 1;
        }
        gate += 1;
    }
    // Abrupt-boot / unacked variants also deny without opt-in (the
    // evaluate_gate NoOptIn branch fires before any other rule).
    let r = hw_gate::evaluate_gate(&hw_gate::GateInputs {
        opt_in_present: false,
        boot_kicks: 5,
        prev_boot_abrupt: true,
        ack_crash: false,
        requested_gate: GATE4A_SLOT,
    });
    assert_eq!(r.decision, GateDecision::Deny(DenyReason::NoOptIn));
}

#[test]
fn ladder_determinism_two_runs_identical() {
    let a = run_gate_ladder(&happy_cfg(), &ScriptedSink::success());
    let b = run_gate_ladder(&happy_cfg(), &ScriptedSink::success());
    assert_eq!(a, b);
}

#[test]
fn gate4a_training_only_bypasses_channels_and_evo() {
    let mut e = [0u8; 128];
    canonical_panel_edid(&mut e);
    let rep = run_gate4a_training_only(&happy_cfg(), &ScriptedSink::success(), &e);
    assert_eq!(rep.outcome, Outcome::Complete);
    assert!(rep.stopped_after_training);
    assert_eq!(rep.core_dwords, 0);
    assert_eq!(rep.window_dwords, 0);
    assert_eq!(rep.vblank, 0);
    assert!(!rep.trace.contains(TraceAction::PresentVblankLatch));
}

#[test]
fn full_ladder_e2e_happy_path_real_builders() {
    let rep = run_full_ladder_e2e(&happy_cfg(), &ScriptedSink::success(), None);
    assert_eq!(rep.outcome, E2eOutcome::Complete);
    assert!(rep.aux_probe_ok);
    // G5-3c plan_sequence_with_options(GSP_RM): serializer MAIN_LINK
    // bracket (-2) vs the 23-step DEFAULT plan (NotifyLtStart/End +
    // DP_CONFIG_STREAM included) = 21 steps (legacy digest untouched).
    assert_eq!(rep.rm_plan_len, 21);
    assert_eq!(rep.rm_train_step_idx, Some(13));
    let trained = rep.trained.unwrap();
    assert_eq!((trained.rate, trained.lanes), (LinkRate::Hbr2, 1));
    // G5-2 encoder word counts (owner batch + interlocked pair).
    assert_eq!(rep.owner_dwords, 12);
    assert_eq!(rep.core_dwords, 68);
    assert_eq!(rep.window_dwords, 68);
    // Real notifier memory finished before the head was armed (Y4).
    assert_eq!(rep.updates_finished, Some(true));
    assert_eq!(rep.notify_ops, 1);
    assert!(rep.flip_completed);
    assert_eq!(rep.rollback, None);
}

#[test]
fn full_ladder_rm_train_is_gate5_only_not_aux() {
    // G5-3: DpCtrlTrain may first issue at Gate5, never at Gate4a —
    // AUX sink writes alone cannot train the source transmitter.
    let inp = gate5_rm_sequence_model::SequenceInputs {
        display_id: PANEL_DISPLAY_ID,
        supported_mask: PANEL_DISPLAY_ID,
        dfp_signal: gate5_rm_sequence_model::DFP_SIGNAL_DP,
        num_heads: 4,
        num_sors: 4,
        lane_count: 1,
        link_bw: 0x14,
        head_idx: 0,
        head_active: false,
        sor_number: 0,
        gcp_packet: [0; gate5_rm_sequence_model::MAX_OD_PACKET],
        avi_packet: [0; gate5_rm_sequence_model::MAX_OD_PACKET],
        supervisor: gate5_rm_sequence_model::SupervisorMode::FullRmInternal,
        sink_power_on_before_lt: false,
        fec_requested: false,
        post_lt_adjust_supported: false,
        train_type: gate5_rm_sequence_model::TrainType::Normal,
    };
    let plan = gate5_rm_sequence_model::plan_sequence(&inp).unwrap();
    let idx = plan
        .index_of(gate5_rm_sequence_model::StepKind::DpCtrlTrain)
        .unwrap();
    let step = plan.steps[idx];
    assert_eq!(step.min_gate(), gate5_rm_sequence_model::Gate::Gate5);
    assert!(!gate5_rm_sequence_model::can_issue_at(
        step.kind,
        gate5_rm_sequence_model::Gate::Gate4a
    ));
}

#[test]
fn full_ladder_failure_injection_each_step_rolls_back_clean_to_deny() {
    let stages = [
        E2eStage::HwGateDeny,
        E2eStage::Aux,
        E2eStage::RmTrain,
        E2eStage::MethodEncode,
        E2eStage::ScanoutBind,
        E2eStage::HwVblank,
        E2eStage::FlipLatch,
    ];
    for stage in stages {
        let rep = run_full_ladder_e2e(&happy_cfg(), &ScriptedSink::success(), Some(stage));
        assert_eq!(rep.outcome, E2eOutcome::Failed { stage }, "stage {stage:?}");
        assert!(!rep.flip_completed, "stage {stage:?}");
        assert_eq!(rep.notify_ops, 0, "stage {stage:?}");
        let rb = rep.rollback.unwrap();
        assert_eq!(
            rb.terminal,
            gate5_rollback_model::Terminal::Clean,
            "stage {stage:?}"
        );
        assert!(
            rep.gate_deny_after,
            "stage {stage:?} must leave hw_gate DENY"
        );
        assert!(gate5_rollback_model::fully_unwound(&rb), "stage {stage:?}");
    }
}

#[test]
fn full_ladder_natural_failures_match_injected() {
    // AUX NACK sink fails at the Aux stage without injection.
    let rep = run_full_ladder_e2e(&happy_cfg(), &ScriptedSink::aux_nack(), None);
    assert_eq!(
        rep.outcome,
        E2eOutcome::Failed {
            stage: E2eStage::Aux
        }
    );
    assert!(rep.gate_deny_after);
    // Never-trains sink fails at RmTrain (no source-side training).
    let rep = run_full_ladder_e2e(&happy_cfg(), &ScriptedSink::never_trains(), None);
    assert_eq!(
        rep.outcome,
        E2eOutcome::Failed {
            stage: E2eStage::RmTrain
        }
    );
    assert!(rep.gate_deny_after);
    // No opt-in: gate 5 denies at the hw_gate evaluation (MethodEncode stage slot).
    let rep = run_full_ladder_e2e(
        &ModesetConfig::panel_default(),
        &ScriptedSink::success(),
        None,
    );
    assert!(matches!(rep.outcome, E2eOutcome::Failed { .. }));
    assert!(rep.gate_deny_after);
    assert_eq!(
        rep.rollback.unwrap().terminal,
        gate5_rollback_model::Terminal::Clean
    );
}

#[test]
fn full_ladder_determinism_two_runs_identical() {
    let a = run_full_ladder_e2e(
        &happy_cfg(),
        &ScriptedSink::success(),
        Some(E2eStage::RmTrain),
    );
    let b = run_full_ladder_e2e(
        &happy_cfg(),
        &ScriptedSink::success(),
        Some(E2eStage::RmTrain),
    );
    assert_eq!(a, b);
}

#[test]
fn full_ladder_stream_params_match_dp_stream_vectors() {
    // HBR2x1 trained: G5-3d nouveau-unit vector (Z2-corrected; wm clamp 20).
    let rep = run_full_ladder_e2e(&happy_cfg(), &ScriptedSink::success(), None);
    assert_eq!(rep.outcome, E2eOutcome::Complete);
    assert_eq!(rep.stream_watermark, 20);
    assert_eq!(rep.stream_hblank_sym, 947);
    assert_eq!(rep.stream_vblank_sym, 6796);
}

#[test]
fn full_ladder_hbr3_sink_maps_and_streams() {
    // bpp 36 forces the planner to HBR3x1; DpRate::Hbr3 must map (not
    // only RBR/HBR2) and stream params must match the calculator.
    let mut cfg = happy_cfg();
    cfg.bpp = 36;
    let rep = run_full_ladder_e2e(&cfg, &ScriptedSink::success(), None);
    assert_eq!(rep.outcome, E2eOutcome::Complete);
    assert_eq!(rep.trained.unwrap().rate, LinkRate::Hbr3);
    let timing = crate::gpu::display::dp_stream_params::DpStreamTiming {
        pixel_clock_hz: 148_500_000,
        surface_width: 1920,
        raster_width: 2200,
        bits_per_component: 8,
        enhanced_framing: true,
        increased_watermark: false,
    };
    let want =
        crate::gpu::display::dp_stream_params::compute_dp_stream_watermark(&timing, 810_000_000, 1)
            .unwrap();
    assert_eq!(rep.stream_watermark, want.watermark);
    assert_eq!(rep.stream_hblank_sym, want.h_blank_sym);
    assert_eq!(rep.stream_vblank_sym, want.v_blank_sym);
}

#[test]
fn gate5a_only_stops_after_verify_with_no_evo() {
    let rep = run_gate5a_only(&happy_cfg(), &ScriptedSink::success(), None);
    assert_eq!(rep.outcome, E2eOutcome::Complete);
    assert_eq!(
        (rep.owner_dwords, rep.core_dwords, rep.window_dwords),
        (0, 0, 0)
    );
    assert_eq!(rep.updates_finished, None);
    assert_eq!(rep.notify_ops, 0);
    assert!(!rep.flip_completed);
    assert_eq!(rep.rollback, None);
    let want_mask = ForwardStep::HwGateAllow.bit()
        | ForwardStep::AllocRootCaps.bit()
        | ForwardStep::AssignSor.bit()
        | ForwardStep::DpCtrlTrain.bit()
        | ForwardStep::ConfigStream.bit();
    assert_eq!(rep.completed_mask, want_mask);
    assert_eq!(rep.stream_hblank_sym, 947);
}

#[test]
fn gate5a_only_failures_roll_back_clean_to_deny() {
    let rep = run_gate5a_only(
        &happy_cfg(),
        &ScriptedSink::success(),
        Some(E2eStage::RmTrain),
    );
    assert_eq!(
        rep.outcome,
        E2eOutcome::Failed {
            stage: E2eStage::RmTrain
        }
    );
    assert!(rep.gate_deny_after);
    assert_eq!(
        rep.rollback.unwrap().terminal,
        gate5_rollback_model::Terminal::Clean
    );
    let rep = run_gate5a_only(
        &ModesetConfig::panel_default(),
        &ScriptedSink::success(),
        None,
    );
    assert_eq!(
        rep.outcome,
        E2eOutcome::Failed {
            stage: E2eStage::HwGateDeny
        }
    );
    assert_eq!(rep.completed_mask, 0);
    assert!(rep.gate_deny_after);
}

#[test]
fn gate5_interleave_against_sim_sink_converges_with_eval() {
    // [V] G5-3 interleave shape against the byte-level scripted sink:
    // walk an AUX training plan over the real AUXCH wire format, run
    // `dp_sink_eval` on every live status/adjust readback, and require
    // trained-link agreement at the end. No `ScriptedSink` booleans: CR,
    // EQ, lock, and align all come out of DPCD bytes.
    use crate::gpu::display::dp_aux_train::{dp_aux_train_sequence, AuxTrainInputs, AuxTrainStep};
    use crate::gpu::display::dp_sink_eval::{
        decode_adjust_request, decode_lane_status, eval_cr_done, eval_eq_done, next_drive_levels,
    };
    use crate::gpu::display::dp_train_sequence::{dpcd_rate_code, LinkCaps};
    use crate::gpu::display::sim_dp_sink::{SimDpSink, SinkProfile};
    use nv_win_abi::rm_display_ctrl::{
        DpAuxchCtrl, NV0073_CTRL_DP_AUXCH_CMD_REQ_READ, NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX,
        NV0073_CTRL_DP_AUXCH_REPLY_ACK,
    };
    use nv_win_abi::Wire;

    fn aux_read(sink: &mut SimDpSink, addr: u32, len: u8) -> [u8; 16] {
        let req = DpAuxchCtrl {
            subdevice: 0,
            display_id: 0x800,
            addr_only: false,
            cmd: NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX | NV0073_CTRL_DP_AUXCH_CMD_REQ_READ,
            addr,
            data: [0u8; 16],
            size: (len - 1) as u32,
            reply: 0,
            retry_ms: 0,
        };
        let mut rq = [0u8; 48];
        req.encode(&mut rq).unwrap();
        let mut rp = [0u8; 48];
        sink.aux_transact(&rq, &mut rp).unwrap();
        let rep = DpAuxchCtrl::decode(&rp).unwrap();
        assert_eq!(rep.reply, NV0073_CTRL_DP_AUXCH_REPLY_ACK);
        rep.data
    }
    fn aux_write(sink: &mut SimDpSink, addr: u32, bytes: &[u8]) {
        let mut data = [0u8; 16];
        let mut i = 0;
        while i < bytes.len() && i < 16 {
            data[i] = bytes[i];
            i += 1;
        }
        let req = DpAuxchCtrl {
            subdevice: 0,
            display_id: 0x800,
            addr_only: false,
            cmd: NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX,
            addr,
            data,
            size: (bytes.len() - 1) as u32,
            reply: 0,
            retry_ms: 0,
        };
        let mut rq = [0u8; 48];
        req.encode(&mut rq).unwrap();
        let mut rp = [0u8; 48];
        sink.aux_transact(&rq, &mut rp).unwrap();
    }

    let plan = dp_aux_train_sequence(&AuxTrainInputs {
        pixel_clock_khz: 148_500,
        bpp: 24,
        caps: LinkCaps {
            max_rate: LinkRate::Hbr3,
            max_lanes: 4,
            fec: false,
        },
    })
    .unwrap();
    let mut sink = SimDpSink::new(SinkProfile::CleanHbr3x4);
    let mut vs = [0u8; 4];
    let mut pe = [0u8; 4];
    let mut lanes = 0u8;
    let mut cr_seen = false;
    let mut eq_seen = false;
    let mut eval_calls = 0u32;
    let mut trained_ok = false;
    let mut i = 0;
    let mut visits = 0u32;
    while i < plan.len && visits < 1000 {
        visits += 1;
        match plan.steps.get(i) {
            Some(Some(step)) => match step {
                AuxTrainStep::ReadCaps => {
                    aux_read(&mut sink, 0x000, 16);
                }
                AuxTrainStep::WritePowerD0 => {
                    aux_write(&mut sink, 0x600, &[0x01]);
                }
                AuxTrainStep::WriteLinkBw { rate } => {
                    aux_write(&mut sink, 0x100, &[dpcd_rate_code(*rate)]);
                }
                AuxTrainStep::WriteLaneCount { lanes: l } => {
                    lanes = *l;
                    aux_write(&mut sink, 0x101, &[*l]);
                }
                AuxTrainStep::WritePattern { tps } => {
                    aux_write(&mut sink, 0x102, &[*tps]);
                }
                AuxTrainStep::WriteLaneSetAll { vs: v, pe: p } => {
                    let b = *v | (*p << 2);
                    aux_write(&mut sink, 0x103, &[b, b, b, b]);
                    vs = [*v; 4];
                    pe = [*p; 4];
                }
                AuxTrainStep::ReadStatus { .. } => {
                    let b = aux_read(&mut sink, 0x202, 3);
                    let st = decode_lane_status(&[b[0], b[1], b[2]]);
                    eval_calls += 1;
                    if eval_cr_done(&st, lanes) {
                        cr_seen = true;
                    }
                    if eval_eq_done(&st, lanes) {
                        eq_seen = true;
                    }
                }
                AuxTrainStep::ReadAdjust { .. } => {
                    let b = aux_read(&mut sink, 0x206, 2);
                    let req = decode_adjust_request(&[b[0], b[1]]);
                    let _next = next_drive_levels(&req, lanes, vs, pe);
                    eval_calls += 1;
                }
                AuxTrainStep::ExpectTrained { rate, lanes: l } => {
                    assert_eq!(sink.trained_link(), Some((*rate, *l)));
                    trained_ok = true;
                    break;
                }
                AuxTrainStep::Fallback { .. } => {
                    panic!("clean first-try must not fall back")
                }
                AuxTrainStep::Abort => {
                    panic!("clean link must not abort")
                }
            },
            _ => panic!("gap in plan at {}", i),
        }
        i += 1;
    }
    assert!(trained_ok, "plan walk must reach ExpectTrained");
    assert!(cr_seen, "eval must observe CR during training");
    assert!(eq_seen, "eval must observe EQ during training");
    assert!(eval_calls >= 4);
}

#[test]
fn gate5_marginal_fallback_edge_with_live_eval() {
    // [V] P-Spark-20: the fallback path with live eval. A marginal sink
    // never clocks HBR3; `advance_train` must take the TrainNext
    // fallback edge (CR -> lower rate), and the HBR2 retry then trains
    // under live `dp_sink_eval` readbacks. The derived trained
    // (rate, lanes) is exactly what feeds the DP_CONFIG_STREAM
    // watermark below.
    use crate::gpu::display::dp_sink_eval::{decode_lane_status, eval_cr_done, eval_eq_done};
    use crate::gpu::display::dp_stream_params::{
        compute_dp_stream_watermark, dp1_symbol_rate_hz, DpStreamTiming,
    };
    use crate::gpu::display::gate5_rm_sequence_model::{
        advance_train, TrainNext, TrainOutcome, TrainState, TrainType, DP_ERR_CLOCK_RECOVERY,
    };
    use crate::gpu::display::sim_dp_sink::{SimDpSink, SinkProfile};
    use nv_win_abi::rm_display_ctrl::{
        DpAuxchCtrl, NV0073_CTRL_DP_AUXCH_CMD_REQ_READ, NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX,
        NV0073_CTRL_DP_AUXCH_REPLY_ACK,
    };
    use nv_win_abi::Wire;

    fn rd(sink: &mut SimDpSink, addr: u32, len: u8) -> [u8; 16] {
        let req = DpAuxchCtrl {
            subdevice: 0,
            display_id: 0x800,
            addr_only: false,
            cmd: NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX | NV0073_CTRL_DP_AUXCH_CMD_REQ_READ,
            addr,
            data: [0u8; 16],
            size: (len - 1) as u32,
            reply: 0,
            retry_ms: 0,
        };
        let mut rq = [0u8; 48];
        req.encode(&mut rq).unwrap();
        let mut rp = [0u8; 48];
        sink.aux_transact(&rq, &mut rp).unwrap();
        let rep = DpAuxchCtrl::decode(&rp).unwrap();
        assert_eq!(rep.reply, NV0073_CTRL_DP_AUXCH_REPLY_ACK);
        rep.data
    }
    fn wr(sink: &mut SimDpSink, addr: u32, bytes: &[u8]) {
        let mut data = [0u8; 16];
        let mut i = 0;
        while i < bytes.len() && i < 16 {
            match (data.get_mut(i), bytes.get(i)) {
                (Some(d), Some(&b)) => *d = b,
                _ => break,
            }
            i += 1;
        }
        let req = DpAuxchCtrl {
            subdevice: 0,
            display_id: 0x800,
            addr_only: false,
            cmd: NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX,
            addr,
            data,
            size: (bytes.len() - 1) as u32,
            reply: 0,
            retry_ms: 0,
        };
        let mut rq = [0u8; 48];
        req.encode(&mut rq).unwrap();
        let mut rp = [0u8; 48];
        sink.aux_transact(&rq, &mut rp).unwrap();
    }
    fn lanes_all(sink: &mut SimDpSink, vs: u8, pe: u8) {
        let b = vs | (pe << 2);
        wr(sink, 0x103, &[b, b, b, b]);
    }
    fn status(sink: &mut SimDpSink) -> crate::gpu::display::dp_sink_eval::LaneStatus {
        let b = rd(sink, 0x202, 3);
        decode_lane_status(&[b[0], b[1], b[2]])
    }

    let mut sink = SimDpSink::new(SinkProfile::MarginalCable);
    let mut st = TrainState::new(4, 0x1e, TrainType::Normal, false);
    wr(&mut sink, 0x600, &[0x01]);

    // Attempt 1 (HBR3 x4): CR never completes on a marginal cable.
    wr(&mut sink, 0x100, &[0x1e]);
    wr(&mut sink, 0x101, &[4]);
    wr(&mut sink, 0x102, &[0x01]);
    let mut cr = false;
    let mut round = 0u8;
    while round < 4 {
        lanes_all(&mut sink, round, 0);
        if eval_cr_done(&status(&mut sink), 4) {
            cr = true;
        }
        round += 1;
    }
    assert!(!cr, "HBR3 must not clock on a marginal cable");
    assert_eq!(sink.trained_link(), None);

    // The DPLib loop takes the fallback edge: CR -> lower rate.
    assert_eq!(
        advance_train(&mut st, false, 0, DP_ERR_CLOCK_RECOVERY, true),
        TrainNext::FallbackAttempt
    );
    assert_eq!(st.link_bw_code(), 0x14);
    assert_eq!(st.lane_count(), 4);

    // Attempt 2 (HBR2 x4): CR then EQ complete under live eval.
    wr(&mut sink, 0x100, &[0x14]);
    wr(&mut sink, 0x101, &[4]);
    wr(&mut sink, 0x102, &[0x01]);
    cr = false;
    round = 0;
    while round < 4 && !cr {
        lanes_all(&mut sink, round, 0);
        cr = eval_cr_done(&status(&mut sink), 4);
        round += 1;
    }
    assert!(cr, "HBR2 must clock on a marginal cable");
    wr(&mut sink, 0x102, &[0x02]);
    let mut eq = false;
    let mut peround = 0u8;
    while peround < 4 && !eq {
        lanes_all(&mut sink, 3, peround);
        eq = eval_eq_done(&status(&mut sink), 4);
        peround += 1;
    }
    assert!(eq, "HBR2 EQ must complete on a marginal cable");
    assert_eq!(
        advance_train(&mut st, true, 0, 0, true),
        TrainNext::Done(TrainOutcome::Trained)
    );

    // Trained-link agreement, then exactly that result feeds the stream
    // watermark calculation (DPCD code -> symbol rate -> lanes).
    let trained = sink.trained_link();
    assert_eq!(trained, Some((LinkRate::Hbr2, 4)));
    let (rate, lanes) = trained.unwrap();
    let code = u32::from(rate.dpcd_code());
    assert_eq!(code, st.link_bw_code());
    let sym = dp1_symbol_rate_hz(code).unwrap();
    assert_eq!(sym, 540_000_000);
    let timing = DpStreamTiming {
        pixel_clock_hz: 148_500_000,
        surface_width: 1920,
        raster_width: 2200,
        bits_per_component: 8,
        enhanced_framing: true,
        increased_watermark: false,
    };
    let p = compute_dp_stream_watermark(&timing, sym, u32::from(lanes)).unwrap();
    assert_eq!(p.tu_size, 64);
    assert!((20..=39).contains(&p.watermark));
}

#[test]
fn trained_link_crosscheck_all_dp1_codes() {
    // [V] P-Spark-20 cross-check: for every DP1 rate and lane count, the
    // sink-side trained derivation (LinkRate -> DPCD code ->
    // dp1_symbol_rate_hz) is exactly the divisor compute_dp_stream_watermark
    // accepts: symbol rate agrees with the raw link-rate table, the
    // result is never UnknownLinkRate, bandwidth-insufficient configs
    // refuse with BandwidthTooSmall, and feasible configs produce a
    // well-formed watermark (tuSize 64, watermark within [20, 39]).
    use crate::gpu::display::dp_link_model::LinkRate;
    use crate::gpu::display::dp_stream_params::{
        compute_dp_stream_watermark, dp1_symbol_rate_hz, DpStreamError, DpStreamTiming,
    };
    use crate::gpu::display::dp_train_sequence::dpcd_rate_code;

    let timing = DpStreamTiming {
        pixel_clock_hz: 148_500_000,
        surface_width: 1920,
        raster_width: 2200,
        bits_per_component: 8,
        enhanced_framing: true,
        increased_watermark: false,
    };
    let rates = [LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3];
    let mut ri = 0;
    while ri < rates.len() {
        let rate = rates[ri];
        // Two independent code tables must agree.
        assert_eq!(dpcd_rate_code(rate), rate.dpcd_code());
        let code = u32::from(rate.dpcd_code());
        let sym = dp1_symbol_rate_hz(code).expect("every DP1 code converts");
        // Symbol unit (Z2): raw Mbps per lane x 100_000 = symbols/s.
        assert_eq!(sym, u64::from(rate.raw_mbps_per_lane()) * 100_000);
        let lane_counts = [1u32, 2, 4];
        let mut li = 0;
        while li < lane_counts.len() {
            let lanes = lane_counts[li];
            // Independent bandwidth predicate (nouveau comment formula).
            let insufficient = 148_500_000u64 * 24 >= 8 * sym * u64::from(lanes);
            let r = compute_dp_stream_watermark(&timing, sym, lanes);
            assert_ne!(r, Err(DpStreamError::UnknownLinkRate));
            if insufficient {
                assert_eq!(r, Err(DpStreamError::BandwidthTooSmall));
            } else {
                let p = r.expect("bandwidth-feasible config must compute");
                assert_eq!(p.tu_size, 64);
                assert!((20..=39).contains(&p.watermark));
            }
            li += 1;
        }
        ri += 1;
    }
    // Non-DP1 codes refuse conversion (never a guessed rate).
    for bad in [0x00u32, 0x01, 0x07, 0x1f, 0x99] {
        assert_eq!(dp1_symbol_rate_hz(bad), None);
    }
}

// --- P-Spark-21: post-LT adjust rehearsal helpers ---------------------
//
// Byte-level driver over the real AUXCH wire format, mirroring the
// open DPLib loop bounds (dp_connectorimpl.cpp:6950+): poll 0x204
// bit 1, apply changed adjust requests (0x206), clear the 0x101
// grant bit on every exit. Divergence from DPLib, documented: the
// timer here is a strict total bound (DPLib resets it on each applied
// change); LIMIT/TIMER are the gate5_rm_sequence_model consts the
// AuxPostLtAdjust step budget already uses. Virtual time advances
// 2 ms per poll (DPLib's sleep), so termination is structural.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PostLtVerdict {
    Converged { requests: u32 },
    BoundExceeded { requests: u32, elapsed_ms: u32 },
}

fn post_lt_rd(
    sink: &mut crate::gpu::display::sim_dp_sink::SimDpSink,
    addr: u32,
    len: u8,
) -> [u8; 16] {
    use nv_win_abi::rm_display_ctrl::{
        DpAuxchCtrl, NV0073_CTRL_DP_AUXCH_CMD_REQ_READ, NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX,
        NV0073_CTRL_DP_AUXCH_REPLY_ACK,
    };
    use nv_win_abi::Wire;
    let req = DpAuxchCtrl {
        subdevice: 0,
        display_id: 0x800,
        addr_only: false,
        cmd: NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX | NV0073_CTRL_DP_AUXCH_CMD_REQ_READ,
        addr,
        data: [0u8; 16],
        size: (len - 1) as u32,
        reply: 0,
        retry_ms: 0,
    };
    let mut rq = [0u8; 48];
    req.encode(&mut rq).unwrap();
    let mut rp = [0u8; 48];
    sink.aux_transact(&rq, &mut rp).unwrap();
    let rep = DpAuxchCtrl::decode(&rp).unwrap();
    assert_eq!(rep.reply, NV0073_CTRL_DP_AUXCH_REPLY_ACK);
    rep.data
}

fn post_lt_wr(sink: &mut crate::gpu::display::sim_dp_sink::SimDpSink, addr: u32, bytes: &[u8]) {
    use nv_win_abi::rm_display_ctrl::{DpAuxchCtrl, NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX};
    use nv_win_abi::Wire;
    let mut data = [0u8; 16];
    let mut i = 0;
    while i < bytes.len() && i < 16 {
        match (data.get_mut(i), bytes.get(i)) {
            (Some(d), Some(&b)) => *d = b,
            _ => break,
        }
        i += 1;
    }
    let req = DpAuxchCtrl {
        subdevice: 0,
        display_id: 0x800,
        addr_only: false,
        cmd: NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX,
        addr,
        data,
        size: (bytes.len() - 1) as u32,
        reply: 0,
        retry_ms: 0,
    };
    let mut rq = [0u8; 48];
    req.encode(&mut rq).unwrap();
    let mut rp = [0u8; 48];
    sink.aux_transact(&rq, &mut rp).unwrap();
}

fn post_lt_status(
    sink: &mut crate::gpu::display::sim_dp_sink::SimDpSink,
) -> crate::gpu::display::dp_sink_eval::LaneStatus {
    use crate::gpu::display::dp_sink_eval::decode_lane_status;
    let b = post_lt_rd(sink, 0x202, 3);
    decode_lane_status(&[b[0], b[1], b[2]])
}

fn post_lt_lanes_all(sink: &mut crate::gpu::display::sim_dp_sink::SimDpSink, vs: u8, pe: u8) {
    let b = vs | (pe << 2);
    post_lt_wr(sink, 0x103, &[b, b, b, b]);
}

/// Train a post-LT-scripted sink at HBR2 x4 the DPLib way: caps bit 5
/// gates the grant (0x101 bit 5 alongside the lane count), CR, then
/// EQ under live eval. Returns the programmed (vs, pe) at train end.
fn train_post_lt_sink(
    sink: &mut crate::gpu::display::sim_dp_sink::SimDpSink,
) -> ([u8; 4], [u8; 4]) {
    use crate::gpu::display::dp_sink_eval::{eval_cr_done, eval_eq_done};
    use crate::gpu::display::gate5_rm_sequence_model::{
        advance_train, TrainNext, TrainOutcome, TrainState, TrainType,
    };
    // DPLib: grant only when the sink reports post-LT support
    // (dp_configcaps.cpp:398-402) — caps 0x002 bit 5 (dpcd.h:50).
    let caps = post_lt_rd(sink, 0x002, 1)[0];
    assert_ne!(caps & 0x20, 0, "sink must advertise post-LT support");
    post_lt_wr(sink, 0x600, &[0x01]);
    post_lt_wr(sink, 0x100, &[0x14]);
    post_lt_wr(sink, 0x101, &[4 | 0x20]);
    post_lt_wr(sink, 0x102, &[0x01]);
    let mut cr = false;
    let mut round = 0u8;
    while round < 4 && !cr {
        post_lt_lanes_all(sink, round, 0);
        cr = eval_cr_done(&post_lt_status(sink), 4);
        round += 1;
    }
    assert!(cr, "HBR2 CR must complete");
    post_lt_wr(sink, 0x102, &[0x02]);
    let mut eq = false;
    let mut peround = 0u8;
    let mut cur_pe = 0u8;
    while peround < 4 && !eq {
        post_lt_lanes_all(sink, 3, peround);
        cur_pe = peround;
        eq = eval_eq_done(&post_lt_status(sink), 4);
        peround += 1;
    }
    assert!(eq, "HBR2 EQ must complete");
    let mut st = TrainState::new(4, 0x14, TrainType::Normal, false);
    assert_eq!(
        advance_train(&mut st, true, 0, 0, true),
        TrainNext::Done(TrainOutcome::Trained)
    );
    assert_eq!(sink.trained_link(), Some((LinkRate::Hbr2, 4)));
    ([3; 4], [cur_pe; 4])
}

/// The bounded post-LT driver loop (see section note above). Every
/// exit clears the grant with a same-lane-count 0x101 rewrite.
fn run_post_lt_adjust(
    sink: &mut crate::gpu::display::sim_dp_sink::SimDpSink,
    lanes: u8,
    cur_vs: [u8; 4],
    cur_pe: [u8; 4],
) -> (PostLtVerdict, [u8; 4], [u8; 4]) {
    use crate::gpu::display::dp_sink_eval::{decode_adjust_request, next_drive_levels};
    use crate::gpu::display::gate5_rm_sequence_model::{
        POST_LT_ADJ_REQ_LIMIT, POST_LT_ADJ_REQ_TIMER_MS,
    };
    let mut vs = cur_vs;
    let mut pe = cur_pe;
    let mut requests = 0u32;
    let mut elapsed_ms = 0u32;
    loop {
        let st = post_lt_status(sink);
        if !st.post_lt_adj_req_in_progress {
            post_lt_wr(sink, 0x101, &[lanes]);
            return (PostLtVerdict::Converged { requests }, vs, pe);
        }
        if elapsed_ms > POST_LT_ADJ_REQ_TIMER_MS {
            post_lt_wr(sink, 0x101, &[lanes]);
            return (
                PostLtVerdict::BoundExceeded {
                    requests,
                    elapsed_ms,
                },
                vs,
                pe,
            );
        }
        elapsed_ms += 2;
        let b = post_lt_rd(sink, 0x206, 2);
        let req = decode_adjust_request(&[b[0], b[1]]);
        let next = next_drive_levels(&req, lanes, vs, pe);
        if !next.unchanged {
            if requests >= POST_LT_ADJ_REQ_LIMIT {
                // Fail closed: never apply request LIMIT+1.
                post_lt_wr(sink, 0x101, &[lanes]);
                return (
                    PostLtVerdict::BoundExceeded {
                        requests,
                        elapsed_ms,
                    },
                    vs,
                    pe,
                );
            }
            requests += 1;
            let mut lane = 0u32;
            while lane < 4 {
                let byte = next.vs[lane as usize] | (next.pe[lane as usize] << 2);
                post_lt_wr(sink, 0x103 + lane, &[byte]);
                lane += 1;
            }
            vs = next.vs;
            pe = next.pe;
        }
    }
}

#[test]
fn gate5_post_lt_adjust_converges_with_live_eval() {
    // [V] P-Spark-21: after a verified train, the sink requests new
    // drive levels via the post-LT adjust path (0x204 bit 1 + 0x206
    // bytes); the bounded driver applies them through live
    // dp_sink_eval decisions, the flag clears, the grant is cleared
    // without dropping the latched training, and the same derived
    // trained link feeds the stream watermark as in P-Spark-20.
    use crate::gpu::display::dp_stream_params::{
        compute_dp_stream_watermark, dp1_symbol_rate_hz, DpStreamTiming,
    };
    use crate::gpu::display::gate5_rm_sequence_model::{
        plan_sequence_with_options, step_budget, SequenceInputs, SequenceOptions, StepKind,
        SupervisorMode, TrainType, DFP_SIGNAL_DP, MAX_OD_PACKET, POST_LT_ADJ_REQ_TIMER_MS,
    };
    use crate::gpu::display::sim_dp_sink::{SimDpSink, SinkProfile};

    // Planner shape: the AuxPostLtAdjust step sits after training and
    // before stream config, carries the 200 ms budget, and vanishes
    // when the sink does not report support.
    let mut inp = SequenceInputs {
        display_id: 0x800,
        supported_mask: 0x800 | 0x100,
        dfp_signal: DFP_SIGNAL_DP,
        num_heads: 4,
        num_sors: 4,
        lane_count: 4,
        link_bw: 0x14,
        head_idx: 0,
        head_active: false,
        sor_number: 0,
        gcp_packet: [0xA5; MAX_OD_PACKET],
        avi_packet: [0x5A; MAX_OD_PACKET],
        supervisor: SupervisorMode::FullRmInternal,
        sink_power_on_before_lt: false,
        fec_requested: false,
        post_lt_adjust_supported: true,
        train_type: TrainType::Normal,
    };
    let plan = plan_sequence_with_options(&inp, &SequenceOptions::GSP_RM).unwrap();
    let dc = plan.index_of(StepKind::DpCtrlTrain).unwrap();
    let ne = plan.index_of(StepKind::NotifyLtEnd).unwrap();
    let post = plan.index_of(StepKind::AuxPostLtAdjust).unwrap();
    let stream = plan.index_of(StepKind::DpConfigStream).unwrap();
    assert!(dc < ne && ne < post && post < stream);
    assert_eq!(
        step_budget(StepKind::AuxPostLtAdjust).worst_case_ms,
        POST_LT_ADJ_REQ_TIMER_MS
    );
    inp.post_lt_adjust_supported = false;
    let plan2 = plan_sequence_with_options(&inp, &SequenceOptions::GSP_RM).unwrap();
    assert_eq!(plan2.index_of(StepKind::AuxPostLtAdjust), None);

    // Train, then adjust: sink wants (vs 1, pe 2) uniform.
    let mut sink = SimDpSink::new(SinkProfile::PostLtAdjustOnce { vs: 1, pe: 2 });
    let (cur_vs, cur_pe) = train_post_lt_sink(&mut sink);
    assert_eq!(cur_vs, [3; 4]);
    // Grant is latched in 0x101 bit 5 and the request is pending.
    assert_eq!(post_lt_rd(&mut sink, 0x101, 1)[0], 4 | 0x20);
    assert!(post_lt_status(&mut sink).post_lt_adj_req_in_progress);

    let (verdict, vs, pe) = run_post_lt_adjust(&mut sink, 4, cur_vs, cur_pe);
    assert_eq!(verdict, PostLtVerdict::Converged { requests: 1 });
    assert_eq!((vs, pe), ([1; 4], [2; 4]));

    // Grant cleared by a same-lane-count rewrite; training latched.
    assert_eq!(post_lt_rd(&mut sink, 0x101, 1)[0], 4);
    assert_eq!(sink.trained_link(), Some((LinkRate::Hbr2, 4)));
    // Adjust bytes now echo the applied levels (no pending request).
    let b = post_lt_rd(&mut sink, 0x206, 2);
    let echo = crate::gpu::display::dp_sink_eval::decode_adjust_request(&[b[0], b[1]]);
    assert_eq!((echo.vs, echo.pe), ([1; 4], [2; 4]));

    // The unchanged trained (rate, lanes) feeds the watermark exactly
    // as in the P-Spark-20 cross-check.
    let (rate, lanes) = sink.trained_link().unwrap();
    let code = u32::from(rate.dpcd_code());
    assert_eq!(code, 0x14);
    let sym = dp1_symbol_rate_hz(code).unwrap();
    assert_eq!(sym, 540_000_000);
    let timing = DpStreamTiming {
        pixel_clock_hz: 148_500_000,
        surface_width: 1920,
        raster_width: 2200,
        bits_per_component: 8,
        enhanced_framing: true,
        increased_watermark: false,
    };
    let p = compute_dp_stream_watermark(&timing, sym, u32::from(lanes)).unwrap();
    assert_eq!(p.tu_size, 64);
    assert!((20..=39).contains(&p.watermark));
}

#[test]
fn gate5_post_lt_adjust_bounds_fail_closed() {
    // [V] P-Spark-21 bounds: a sink that never settles must terminate
    // the driver structurally — by the request LIMIT (cycle script)
    // or by the TIMER (stuck-flag script) — with the grant cleared
    // and no levels beyond the bound ever applied. The trained link
    // itself stays latched either way (bound exit != link failure).
    use crate::gpu::display::gate5_rm_sequence_model::{
        POST_LT_ADJ_REQ_LIMIT, POST_LT_ADJ_REQ_TIMER_MS,
    };
    use crate::gpu::display::sim_dp_sink::{SimDpSink, SinkProfile};

    // Cycle script: VS requests 1,2,3,0,... forever. Exactly LIMIT
    // requests are applied (1,2,3,0,1,2); the next change is refused.
    let mut sink = SimDpSink::new(SinkProfile::PostLtAdjustCycle);
    let (cur_vs, cur_pe) = train_post_lt_sink(&mut sink);
    let (verdict, vs, pe) = run_post_lt_adjust(&mut sink, 4, cur_vs, cur_pe);
    assert_eq!(
        verdict,
        PostLtVerdict::BoundExceeded {
            requests: POST_LT_ADJ_REQ_LIMIT,
            elapsed_ms: 14,
        }
    );
    assert_eq!((vs, pe), ([2; 4], [0; 4]));
    assert_eq!(post_lt_rd(&mut sink, 0x101, 1)[0] & 0x20, 0);
    assert_eq!(sink.trained_link(), Some((LinkRate::Hbr2, 4)));

    // Stuck-flag script: (3,3) applied once, flag never clears; the
    // unchanged-request polls run the timer out within one 2 ms step.
    let mut sink = SimDpSink::new(SinkProfile::PostLtAdjustStuck);
    let (cur_vs, cur_pe) = train_post_lt_sink(&mut sink);
    let (verdict, vs, pe) = run_post_lt_adjust(&mut sink, 4, cur_vs, cur_pe);
    match verdict {
        PostLtVerdict::BoundExceeded {
            requests,
            elapsed_ms,
        } => {
            assert_eq!(requests, 1);
            assert!(elapsed_ms > POST_LT_ADJ_REQ_TIMER_MS);
            assert!(elapsed_ms <= POST_LT_ADJ_REQ_TIMER_MS + 2);
        }
        other => panic!("stuck sink must exceed the timer bound, got {:?}", other),
    }
    assert_eq!((vs, pe), ([3; 4], [3; 4]));
    assert_eq!(post_lt_rd(&mut sink, 0x101, 1)[0] & 0x20, 0);
    assert_eq!(sink.trained_link(), Some((LinkRate::Hbr2, 4)));
}

#[test]
fn modeset_config_arch_maps_generation() {
    let amp = ModesetConfig::panel_default();
    assert_eq!(
        amp.arch(),
        ScanoutArch::Ampere {
            context_dma_iso: 0xbeef_0001,
            context_dma_base: 0x1000_0000,
        }
    );
    let mut bw = amp;
    bw.generation = Generation::Blackwell;
    assert_eq!(bw.arch(), ScanoutArch::Blackwell { aperture: 0xc });
}

#[test]
fn gate_ladder_with_edid_matches_canonical_and_rejects_blank_edid() {
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    let via = run_gate_ladder_with_edid(&happy_cfg(), &ScriptedSink::success(), &edid);
    assert_eq!(via.outcome, LadderOutcome::Complete);
    // The convenience wrapper delegates with the canonical panel EDID,
    // so both entry points must produce byte-identical reports.
    assert_eq!(via, run_gate_ladder(&happy_cfg(), &ScriptedSink::success()));
    // A caller-supplied blank EDID cannot pick a mode: fail-closed,
    // never Complete.
    let blank = run_gate_ladder_with_edid(&happy_cfg(), &ScriptedSink::success(), &[0u8; 128]);
    assert_ne!(blank.outcome, LadderOutcome::Complete);
    assert_eq!(blank.gate5, None);
}

#[test]
fn full_ladder_e2e_with_edid_matches_canonical_and_honors_fail_at() {
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    let via = run_full_ladder_e2e_with_edid(&happy_cfg(), &ScriptedSink::success(), &edid, None);
    assert_eq!(
        via,
        run_full_ladder_e2e(&happy_cfg(), &ScriptedSink::success(), None)
    );
    assert_eq!(via.outcome, E2eOutcome::Complete);
    assert!(via.flip_completed);
    // Injected failure through the with-edid entry point surfaces at
    // the same stage as the convenience wrapper.
    let failed = run_full_ladder_e2e_with_edid(
        &happy_cfg(),
        &ScriptedSink::success(),
        &edid,
        Some(E2eStage::Aux),
    );
    assert_eq!(
        failed.outcome,
        E2eOutcome::Failed {
            stage: E2eStage::Aux
        }
    );
    assert!(!failed.flip_completed);
    assert_eq!(failed.notify_ops, 0);
}
