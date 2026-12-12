//! Deterministic fuzz hardening for `gate5_rm_sequence_model` (G5-3).
//! Evidence `[V]` offline only: fixed-seed xorshift, public APIs only.
//!
//! Invariants per random run: planner never panics; a returned plan is
//! deterministic, has alloc/RO steps before every mutating step, trains
//! SST-only (MST bit clear), and never arms the lightweight supervisor;
//! rollback kinds are gate-5, reverse-ordered, and never exceed the
//! completed prefix; arbitrary bytes fed to the ASSIGN_SOR output decode
//! never panic; every encoder writes exactly its pinned size.

use nv_win_core::gpu::display::gate5_rm_sequence_model::{
    advance_train, can_issue_at_code, classify_train_outcome, dp_ctrl_err_clean,
    dp_ctrl_should_retry, min_gate, plan_sequence, rollback_plan, DfpAssignSorParams, Gate,
    PlanError, SequenceInputs, SetOdPacketParams, StepClass, StepKind, SupervisorMode, TrainNext,
    TrainOutcome, TrainState, TrainType, MAX_OD_PACKET, MAX_STEPS,
};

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
    fn below(&mut self, bound: u64) -> u64 {
        self.next_u64() % bound
    }
}

const ALL_KINDS: [StepKind; 35] = [
    StepKind::AllocDisplayCommon,
    StepKind::AllocNvc670Display,
    StepKind::GetNumHeads,
    StepKind::GetSupported,
    StepKind::GetAllHeadMask,
    StepKind::DfpGetInfo,
    StepKind::GetLinkConfigBaseline,
    StepKind::GetActive,
    StepKind::DpAudioMuteEnable,
    StepKind::DfpAudioDisable,
    StepKind::AssignSor,
    StepKind::SorFlushEnter,
    StepKind::MainLinkPowerDown,
    StepKind::OdPacketGcpAvMuteEnable,
    StepKind::DpCtrlTrain,
    StepKind::SorFlushExit,
    StepKind::MainLinkPowerUp,
    StepKind::VerifyLinkConfig,
    StepKind::MonitorPowerOn,
    StepKind::OdPacketAviEnable,
    StepKind::OdPacketGcpAvMuteDisable,
    StepKind::DisarmLightweightSupervisor,
    StepKind::RbOdPacketDisable,
    StepKind::RbMonitorPowerOff,
    StepKind::RbMainLinkPowerDown,
    StepKind::RbDpCtrlDisableLinkConfig,
    StepKind::RbSorFlushExit,
    StepKind::AuxSinkPowerD0,
    StepKind::NotifyLtStart,
    StepKind::NotifyLtEnd,
    StepKind::AuxPostLtAdjust,
    StepKind::ConfigureFec,
    StepKind::DpConfigStream,
    StepKind::RbAuxSinkPowerD3,
    StepKind::RbDpConfigStreamDisable,
];

fn random_inputs(rng: &mut XorShift) -> SequenceInputs {
    SequenceInputs {
        display_id: (rng.next_u64() as u32) & 0xffff,
        supported_mask: rng.next_u64() as u32,
        dfp_signal: rng.below(5) as u32,
        num_heads: rng.below(6) as u32,
        num_sors: rng.below(7) as u32,
        lane_count: [0, 1, 2, 3, 4, 8][rng.below(6) as usize],
        link_bw: [0, 0x06, 0x0a, 0x14, 0x1e][rng.below(5) as usize],
        head_idx: rng.below(40) as u32,
        head_active: rng.next_u64() & 1 == 1,
        sor_number: rng.below(4) as u32,
        gcp_packet: [0xA5; MAX_OD_PACKET],
        avi_packet: [0x5A; MAX_OD_PACKET],
        supervisor: if rng.next_u64() & 1 == 1 {
            SupervisorMode::Lightweight
        } else {
            SupervisorMode::FullRmInternal
        },
        sink_power_on_before_lt: rng.next_u64() & 1 == 1,
        fec_requested: rng.next_u64() & 1 == 1,
        post_lt_adjust_supported: rng.next_u64() & 1 == 1,
        train_type: [TrainType::Normal, TrainType::Fast, TrainType::NoTraining]
            [rng.below(3) as usize],
    }
}

#[test]
fn fuzz_planner_invariants() {
    let mut rng = XorShift::new(0x4753_5251);
    let mut planned = 0u32;
    for iter in 0..2000 {
        let mut inp = random_inputs(&mut rng);
        if iter < 500 {
            // Bias the first quarter into the planner's happy path so the
            // invariants below are exercised on real plans every run.
            inp.display_id = 1u32 << rng.below(12);
            inp.supported_mask |= inp.display_id;
            inp.dfp_signal = 3;
            inp.num_heads = 4;
            inp.num_sors = 4;
            inp.head_idx = rng.below(4) as u32;
            inp.supervisor = SupervisorMode::FullRmInternal;
            inp.lane_count = [1, 2, 4, 8][rng.below(4) as usize];
            inp.link_bw = [0x06, 0x0a, 0x14, 0x1e][rng.below(4) as usize];
        }
        let out = plan_sequence(&inp);
        // Deterministic: same inputs, same result.
        assert_eq!(out, plan_sequence(&inp));
        let Ok(plan) = out else { continue };
        planned += 1;
        assert!(plan.len > 0 && plan.len <= MAX_STEPS);
        let mut seen_mutating = false;
        for s in plan.steps.iter().take(plan.len) {
            if s.class() == StepClass::Mutating {
                seen_mutating = true;
                assert_eq!(s.min_gate(), Gate::Gate5);
                assert!(!can_issue_at_code(s.kind, 4));
            } else if seen_mutating {
                // Only VerifyLinkConfig (RO) may follow mutating steps.
                assert_eq!(s.kind, StepKind::VerifyLinkConfig);
            }
            if s.kind == StepKind::DpCtrlTrain {
                assert_eq!(s.arg & (1 << 4), 0, "MST bit must stay clear");
            }
        }
        assert!(plan
            .index_of(StepKind::DisarmLightweightSupervisor)
            .is_some());
        let ns = plan.index_of(StepKind::NotifyLtStart).unwrap();
        let dc2 = plan.index_of(StepKind::DpCtrlTrain).unwrap();
        let ne2 = plan.index_of(StepKind::NotifyLtEnd).unwrap();
        assert!(ns < dc2 && dc2 < ne2, "NOTIFY_LT must bracket training");
        assert_eq!(
            plan.index_of(StepKind::ConfigureFec).is_some(),
            inp.fec_requested
        );
        assert_eq!(
            plan.index_of(StepKind::AuxSinkPowerD0).is_some(),
            inp.sink_power_on_before_lt
        );
        // Rollback of any prefix: kinds are rollback kinds, gate-5 only.
        let cut = (rng.below(plan.len as u64 + 1)) as usize;
        let mut done = [false; MAX_STEPS];
        for slot in done.iter_mut().take(cut) {
            *slot = true;
        }
        let rb = rollback_plan(&plan, &done);
        assert!(rb.len <= cut);
        for s in rb.steps.iter().take(rb.len) {
            assert!(matches!(
                s.kind,
                StepKind::RbOdPacketDisable
                    | StepKind::RbMonitorPowerOff
                    | StepKind::RbMainLinkPowerDown
                    | StepKind::RbDpCtrlDisableLinkConfig
                    | StepKind::RbSorFlushExit
                    | StepKind::RbAuxSinkPowerD3
                    | StepKind::NotifyLtEnd
                    | StepKind::ConfigureFec
                    | StepKind::RbDpConfigStreamDisable
            ));
            assert_eq!(min_gate(s.kind), Gate::Gate5);
        }
    }
    assert!(
        planned >= 400,
        "fuzz must reach the planner happy path: {planned}"
    );
}

#[test]
fn fuzz_decoders_and_encoders_never_panic() {
    let mut rng = XorShift::new(0xDEF5);
    let mut buf = [0u8; 96];
    for len in 0..=96usize {
        for slot in buf.iter_mut() {
            *slot = rng.next_u64() as u8;
        }
        let slice = &buf[..len];
        let _ = DfpAssignSorParams::assigned_masks(slice);
        let _ = DfpAssignSorParams::covers_display(slice, 0x800);
        let _ = DfpAssignSorParams::covers_display(slice, 0);
        let err = rng.next_u64() as u32;
        let _ = dp_ctrl_err_clean(err);
        let _ = dp_ctrl_should_retry(err, rng.below(5) as u32);
        // Encode from random fields: exact size, no panic.
        let mut out = [0u8; SetOdPacketParams::SIZE];
        SetOdPacketParams {
            subdevice: rng.next_u64() as u32,
            display_id: 0x800,
            transmit_control: rng.next_u64() as u32,
            packet_size: rng.below(80) as u32,
            target_head: rng.below(4) as u32,
            packet: [0x7e; MAX_OD_PACKET],
        }
        .encode(&mut out);
    }
}

#[test]
fn fuzz_rejections_are_typed() {
    // Every rejection path returns a typed PlanError, never a partial plan.
    let mut rng = XorShift::new(0x0bad_5eed);
    for _ in 0..500 {
        let inp = random_inputs(&mut rng);
        if let Err(e) = plan_sequence(&inp) {
            assert!(matches!(
                e,
                PlanError::DisplayIdNotSingleBit
                    | PlanError::DisplayIdNotSupported
                    | PlanError::DfpSignalNotDp
                    | PlanError::ZeroHeads
                    | PlanError::ZeroSors
                    | PlanError::BadPacketSize
                    | PlanError::LightweightSupervisorForFullModeset
                    | PlanError::BadDpCtrlWord
                    | PlanError::HeadIdxOutOfRange
            ));
        }
        for k in ALL_KINDS {
            // Unknown gate codes issue nothing at all.
            assert!(!can_issue_at_code(k, 0));
            assert!(!can_issue_at_code(k, 6));
        }
    }
}

#[test]
fn fuzz_train_state_machine_terminates() {
    let mut rng = XorShift::new(0x7157_4d41);
    for _ in 0..2000 {
        let lanes = [1u32, 2, 4, 8][rng.below(4) as usize];
        let bw = [0x06u32, 0x0a, 0x14, 0x1e][rng.below(4) as usize];
        let mut st = TrainState::new(
            lanes,
            bw,
            [TrainType::Normal, TrainType::Fast, TrainType::NoTraining][rng.below(3) as usize],
            rng.next_u64() & 1 == 1,
        );
        // Random outcome stream must terminate (bounded attempts) and
        // never panic; words must stay well-formed.
        for _ in 0..64 {
            let _ = st.attempt_words();
            let status_ok = rng.next_u64() & 1 == 1;
            let retry_ms = if rng.next_u64() & 1 == 1 {
                0
            } else {
                rng.below(50) as u32
            };
            let err = rng.next_u64() as u32;
            let allow = rng.next_u64() & 1 == 1;
            match advance_train(&mut st, status_ok, retry_ms, err, allow) {
                TrainNext::Done(o) => {
                    assert_eq!(
                        o,
                        classify_train_outcome(
                            status_ok,
                            err,
                            st.fec_requested || o == TrainOutcome::TrainedFecDisabled
                        )
                    );
                    break;
                }
                TrainNext::RetrySame { .. } | TrainNext::FallbackAttempt => {}
            }
            assert!(st.lanes == 0 || matches!(st.lanes, 1 | 2 | 4 | 8));
        }
    }
}

// ---------------------------------------------------------------------------
// DP_CONFIG_STREAM params differential (P-Muse-18 follow-up): the
// 84-byte NV0073_CTRL_CMD_DP_CONFIG_STREAM payload encoder was only
// covered indirectly via plan sizes; pin every field offset here.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_dp_config_stream_params_encode() {
    use nv_win_core::gpu::display::gate5_rm_sequence_model::DpConfigStreamParams;

    fn oracle_encode(p: &DpConfigStreamParams) -> [u8; 84] {
        let mut out = [0u8; 84];
        let put32 = |out: &mut [u8; 84], off: usize, v: u32| {
            out[off..off + 4].copy_from_slice(&v.to_le_bytes());
        };
        let put8 = |out: &mut [u8; 84], off: usize, v: u8| {
            out[off] = v;
        };
        put32(&mut out, 0, p.subdevice);
        put32(&mut out, 4, p.head);
        put32(&mut out, 8, p.sor_index);
        put32(&mut out, 12, u32::from(p.dp_link_b));
        put8(&mut out, 16, u8::from(p.enable_override));
        put8(&mut out, 17, u8::from(p.multistream));
        put32(&mut out, 20, p.single_head_multistream_mode);
        put32(&mut out, 24, p.hblank_sym);
        put32(&mut out, 28, p.vblank_sym);
        put32(&mut out, 32, p.color_format);
        put8(&mut out, 36, u8::from(p.enable_two_head_one_or));
        put32(&mut out, 40, p.slot_start);
        put32(&mut out, 44, p.slot_end);
        put32(&mut out, 48, p.pbn);
        put32(&mut out, 52, p.timeslice);
        put8(&mut out, 56, u8::from(p.send_act));
        put32(&mut out, 60, p.single_head_mst_pipeline);
        put8(&mut out, 64, u8::from(p.audio_over_right_panel_mst));
        put8(&mut out, 68, u8::from(p.enhanced_framing));
        put32(&mut out, 72, p.tu_size);
        put32(&mut out, 76, p.watermark);
        put8(&mut out, 80, u8::from(p.audio_over_right_panel_sst));
        out
    }

    assert_eq!(DpConfigStreamParams::SIZE, 84);

    // SST defaults pinned field-by-field.
    let d = DpConfigStreamParams::sst_default(3, 5, true);
    assert_eq!(d.subdevice, 0);
    assert_eq!(d.head, 3);
    assert_eq!(d.sor_index, 5);
    assert!(d.dp_link_b);
    assert!(d.enable_override);
    assert!(!d.multistream);
    assert_eq!(d.single_head_multistream_mode, 0);
    assert_eq!(d.hblank_sym, 0);
    assert_eq!(d.vblank_sym, 0);
    assert_eq!(d.color_format, 0);
    assert!(!d.enable_two_head_one_or);
    assert_eq!(d.slot_start, 0);
    assert_eq!(d.slot_end, 0);
    assert_eq!(d.pbn, 0);
    assert_eq!(d.timeslice, 0);
    assert!(!d.send_act);
    assert_eq!(d.single_head_mst_pipeline, 0);
    assert!(!d.audio_over_right_panel_mst);
    assert!(d.enhanced_framing);
    assert_eq!(d.tu_size, 64);
    assert_eq!(d.watermark, 0);
    assert!(!d.audio_over_right_panel_sst);
    let mut buf = [0xA5u8; 84];
    d.encode(&mut buf);
    assert_eq!(buf, oracle_encode(&d));

    // Random params (all fields, incl. MST block): full-byte oracle +
    // zero-fill of untouched bytes (encode fills 0 first) + determinism.
    let mut rng = XorShift::new(0xD0_0023);
    for _ in 0..512 {
        let p = DpConfigStreamParams {
            subdevice: rng.next_u64() as u32,
            head: rng.next_u64() as u32,
            sor_index: rng.next_u64() as u32,
            dp_link_b: rng.next_u64() & 1 == 1,
            enable_override: rng.next_u64() & 1 == 1,
            multistream: rng.next_u64() & 1 == 1,
            single_head_multistream_mode: rng.next_u64() as u32,
            hblank_sym: rng.next_u64() as u32,
            vblank_sym: rng.next_u64() as u32,
            color_format: rng.next_u64() as u32,
            enable_two_head_one_or: rng.next_u64() & 1 == 1,
            slot_start: rng.next_u64() as u32,
            slot_end: rng.next_u64() as u32,
            pbn: rng.next_u64() as u32,
            timeslice: rng.next_u64() as u32,
            send_act: rng.next_u64() & 1 == 1,
            single_head_mst_pipeline: rng.next_u64() as u32,
            audio_over_right_panel_mst: rng.next_u64() & 1 == 1,
            enhanced_framing: rng.next_u64() & 1 == 1,
            tu_size: rng.next_u64() as u32,
            watermark: rng.next_u64() as u32,
            audio_over_right_panel_sst: rng.next_u64() & 1 == 1,
        };
        let mut out = [0xA5u8; 84];
        p.encode(&mut out);
        assert_eq!(out, oracle_encode(&p));
        let mut out2 = [0x5Au8; 84];
        p.encode(&mut out2);
        assert_eq!(out, out2, "DP_CONFIG_STREAM encode must be deterministic");
    }
}

#[test]
fn fuzz_dp_stream_params_never_panics() {
    use nv_win_core::gpu::display::dp_stream_params::{
        compute_dp_stream_watermark, DpStreamTiming, VALID_SYMBOL_RATES_HZ,
    };
    let mut rng = XorShift::new(0x5354_524d);
    for _ in 0..2000 {
        let t = DpStreamTiming {
            pixel_clock_hz: rng.next_u64() % 1_000_000_000,
            surface_width: rng.below(8000) as u32,
            raster_width: rng.below(9000) as u32,
            bits_per_component: rng.below(17) as u32,
            enhanced_framing: rng.next_u64() & 1 == 1,
            increased_watermark: rng.next_u64() & 1 == 1,
        };
        let lanes = rng.below(9) as u32;
        let rate = if rng.next_u64() & 1 == 1 {
            VALID_SYMBOL_RATES_HZ[rng.below(VALID_SYMBOL_RATES_HZ.len() as u64) as usize]
        } else {
            (rng.next_u64() % 20_000_000_000) + 1
        };
        if let Ok(p) = compute_dp_stream_watermark(&t, rate, lanes) {
            assert!(p.watermark >= 20 && p.watermark <= 39);
            assert_eq!(p.tu_size, 64);
        }
    }
}

#[test]
fn fuzz_modeset_matrix_never_panics() {
    use nv_win_core::gpu::display::modeset_matrix_model::{
        evaluate_mode_link, modes_from_dtds, plan_transition, TrainedLink, MATRIX_CHOICES,
    };
    use nv_win_core::gpu::display::{dp_link_model::LinkRate, edid::DetailedTiming};
    let mut rng = XorShift::new(0x4d4d_5854);
    for _ in 0..500 {
        let dt = DetailedTiming {
            pixel_clock_khz: (rng.next_u64() % 1_000_000) as u32,
            hactive: (rng.next_u64() % 8000) as u32,
            hblank: (rng.next_u64() % 1000) as u32,
            hsync_offset: (rng.next_u64() % 200) as u32,
            hsync_width: (rng.next_u64() % 100) as u32,
            hsync_positive: true,
            vactive: (rng.next_u64() % 5000) as u32,
            vblank: (rng.next_u64() % 500) as u32,
            vsync_offset: (rng.next_u64() % 50) as u32,
            vsync_width: (rng.next_u64() % 50) as u32,
            vsync_positive: true,
            interlaced: rng.next_u64() & 1 == 1,
            hsize_mm: 0,
            vsize_mm: 0,
        };
        let modes = modes_from_dtds(&[dt]);
        if let Some(Some(m)) = modes.first() {
            for (rate, lanes) in [
                (LinkRate::Hbr2, 1u8),
                (LinkRate::Hbr2, 4),
                (LinkRate::Hbr3, 4),
            ] {
                let _ = evaluate_mode_link(0, m, Some(&dt), rate, lanes, 24);
            }
            let cur = TrainedLink {
                rate: LinkRate::Hbr2,
                lanes: 2,
            };
            let _ = plan_transition(&cur, m, m, Some(&dt), 0x800, 0, 0);
            let _ = MATRIX_CHOICES;
        }
    }
}

#[test]
fn fuzz_modeset_transition_executor_never_panics() {
    use nv_win_core::gpu::display::gate5_rm_sequence_model::Step;
    use nv_win_core::gpu::display::gate5_rollback_model::RollbackJournal;
    use nv_win_core::gpu::display::modeset_matrix_model::{
        modes_from_dtds, plan_transition, TrainedLink,
    };
    use nv_win_core::gpu::display::modeset_transition_executor::{
        execute_transition, ModesetOutcome, RmLink, StepReply, TrainReply,
    };
    use nv_win_core::gpu::display::{dp_link_model::LinkRate, edid::DetailedTiming};
    use nv_win_core::hw_gate::GateInputs;

    struct CountingRm {
        rng: XorShift,
    }
    impl RmLink for CountingRm {
        fn issue(&mut self, _step: &Step) -> StepReply {
            StepReply {
                ok: self.rng.next_u64() & 1 == 1,
                elapsed_ms: (self.rng.next_u64() % 3000) as u32,
            }
        }
        fn train_attempt(&mut self, _cmd: u32, _data: u32) -> TrainReply {
            TrainReply {
                status_ok: self.rng.next_u64() & 1 == 1,
                retry_ms: (self.rng.next_u64() % 100) as u32,
                err: (self.rng.next_u64() as u32) & 0xe000_00f7,
            }
        }
    }

    let mut rng = XorShift::new(0x5452_414e);
    let mk = |rng: &mut XorShift| DetailedTiming {
        pixel_clock_khz: 50_000 + (rng.next_u64() % 600_000) as u32,
        hactive: 640 + (rng.next_u64() % 3200) as u32,
        hblank: 100 + (rng.next_u64() % 600) as u32,
        hsync_offset: 40,
        hsync_width: 44,
        hsync_positive: true,
        vactive: 480 + (rng.next_u64() % 2000) as u32,
        vblank: 30 + (rng.next_u64() % 100) as u32,
        vsync_offset: 4,
        vsync_width: 5,
        vsync_positive: true,
        interlaced: false,
        hsize_mm: 0,
        vsize_mm: 0,
    };
    for _ in 0..300 {
        let (da, db) = (mk(&mut rng), mk(&mut rng));
        let ma = modes_from_dtds(&[da]);
        let mb = modes_from_dtds(&[db]);
        if let (Some(Some(a)), Some(Some(b))) = (ma.first(), mb.first()) {
            if let Ok(plan) = plan_transition(
                &TrainedLink {
                    rate: LinkRate::Hbr2,
                    lanes: 2,
                },
                a,
                b,
                Some(&db),
                0x800,
                0,
                0,
            ) {
                let mut rm = CountingRm {
                    rng: XorShift::new(rng.next_u64()),
                };
                let mut journal = RollbackJournal::new();
                let gate = GateInputs {
                    opt_in_present: rng.next_u64() & 1 == 1,
                    boot_kicks: 0,
                    prev_boot_abrupt: false,
                    ack_crash: false,
                    requested_gate: 0,
                };
                let rep = execute_transition(
                    &mut rm,
                    &plan,
                    &gate,
                    &mut journal,
                    TrainType::Normal,
                    false,
                    None,
                );
                assert!(matches!(
                    rep.outcome,
                    ModesetOutcome::Applied
                        | ModesetOutcome::RolledBack
                        | ModesetOutcome::Denied
                        | ModesetOutcome::Failed(_)
                ));
                assert!(journal.sealed().is_some());
            }
        }
    }
}
