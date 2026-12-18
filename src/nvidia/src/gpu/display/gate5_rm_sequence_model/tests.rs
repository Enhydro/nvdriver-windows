use super::*;
use crate::hw_gate::{evaluate_gate, GateDecision, GateInputs};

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
        sink_power_on_before_lt: false,
        fec_requested: false,
        post_lt_adjust_supported: false,
        train_type: TrainType::Normal,
    }
}

fn u32b(b: &[u8], off: usize) -> u32 {
    match b.get(off..off + 4) {
        Some(s) => match <[u8; 4]>::try_from(s) {
            Ok(a) => u32::from_le_bytes(a),
            Err(_) => 0,
        },
        None => 0,
    }
}

#[test]
fn cmd_numbers_match_open_headers() {
    assert_eq!(CMD_SYSTEM_GET_NUM_HEADS, 0x730102);
    assert_eq!(CMD_SYSTEM_GET_SUPPORTED, 0x730107);
    assert_eq!(CMD_SYSTEM_GET_ACTIVE, 0x73010c);
    assert_eq!(CMD_SPECIFIC_GET_ALL_HEAD_MASK, 0x730287);
    assert_eq!(CMD_DFP_GET_INFO, 0x731140);
    assert_eq!(CMD_DP_GET_LINK_CONFIG, 0x731360);
    assert_eq!(CMD_DFP_ASSIGN_SOR, 0x731152);
    assert_eq!(CMD_DP_MAIN_LINK_CTRL, 0x731356);
    assert_eq!(CMD_DP_CTRL, 0x731343);
    assert_eq!(CMD_DP_SET_AUDIO_MUTESTREAM, 0x731359);
    assert_eq!(CMD_DFP_SET_AUDIO_ENABLE, 0x731150);
    assert_eq!(CMD_SPECIFIC_SET_MONITOR_POWER, 0x730295);
    assert_eq!(CMD_SPECIFIC_SET_OD_PACKET, 0x730288);
    assert_eq!(CMD_SPECIFIC_SET_OD_PACKET_CTRL, 0x730289);
    assert_eq!(CMD_SYSTEM_ARM_LIGHTWEIGHT_SUPERVISOR, 0x73012f);
    assert_eq!(CMD_SET_SOR_FLUSH_MODE, 0x50700457);
    assert_eq!(CMD_DP_NOTIFY_LT, 0x73138f);
    assert_eq!(CMD_DP_CONFIGURE_FEC, 0x73137a);
    assert_eq!(CMD_DP_AUXCH_CTRL, 0x731341);
    assert_eq!(NV04_DISPLAY_COMMON, 0x73);
    assert_eq!(NVC670_DISPLAY, 0xc670);
}

#[test]
fn param_layouts_pinned() {
    // ASSIGN_SOR: 80 B, flags @76, excludeMask @8, lists @24/@40.
    let mut b = [0u8; DfpAssignSorParams::SIZE];
    let mut p = DfpAssignSorParams::new(0x800);
    p.sor_exclude_mask = 0x5;
    p.slave_display_id = 0x400;
    p.force_sublink_config = 2;
    p.encode(&mut b);
    assert_eq!(u32b(&b, 4), 0x800);
    assert_eq!(b[8], 0x5);
    assert_eq!(u32b(&b, 12), 0x400);
    assert_eq!(u32b(&b, 16), 2);
    assert_eq!(u32b(&b, 76), ASSIGN_SOR_AUDIO_DEFAULT);
    // RM-style output: sorAssignList[1] is at offset 28.
    b[28..32].copy_from_slice(&0x800u32.to_le_bytes());
    assert!(DfpAssignSorParams::covers_display(&b, 0x800));
    assert!(!DfpAssignSorParams::covers_display(&b, 0x100));
    assert_eq!(DfpAssignSorParams::assigned_masks(&b)[1], 0x800);

    // NVC670 alloc: 12 B @0/4/8.
    let mut a = [0u8; Nvc670AllocParams::SIZE];
    Nvc670AllocParams {
        num_heads: 4,
        num_sors: 3,
        num_dsis: 2,
    }
    .encode(&mut a);
    assert_eq!(u32b(&a, 0), 4);
    assert_eq!(u32b(&a, 4), 3);
    assert_eq!(u32b(&a, 8), 2);

    // OD_PACKET: 60 B, packet @21 tight after NvBool @20.
    let mut o = [0u8; SetOdPacketParams::SIZE];
    SetOdPacketParams {
        subdevice: 0,
        display_id: 0x800,
        transmit_control: OD_TRANSMIT_ENABLE,
        packet_size: OD_GCP_PACKET_SIZE,
        target_head: 0,
        packet: [0xEE; MAX_OD_PACKET],
    }
    .encode(&mut o);
    assert_eq!(u32b(&o, 8), OD_TRANSMIT_ENABLE);
    assert_eq!(u32b(&o, 12), OD_GCP_PACKET_SIZE);
    assert_eq!(o[20], 0);
    assert_eq!(o[21], 0xEE);
    assert_eq!(o[30], 0xEE);
    assert_eq!(o[31], 0);

    // 12 B three-word params.
    let mut m = [0u8; DpMainLinkCtrlParams::SIZE];
    DpMainLinkCtrlParams {
        subdevice: 0,
        display_id: 0x800,
        ctrl: MAIN_LINK_POWER_UP,
    }
    .encode(&mut m);
    assert_eq!(u32b(&m, 8), MAIN_LINK_POWER_UP);
    let mut mu = [0u8; DpSetAudioMuteParams::SIZE];
    DpSetAudioMuteParams {
        subdevice: 0,
        display_id: 0x800,
        mute: AUDIO_MUTE_ENABLE,
    }
    .encode(&mut mu);
    assert_eq!(u32b(&mu, 8), 1);
    let mut ae = [0u8; DfpSetAudioEnableParams::SIZE];
    DfpSetAudioEnableParams {
        subdevice: 0,
        display_id: 0x800,
        enable: false,
    }
    .encode(&mut ae);
    assert_eq!(ae[8], 0);

    // Monitor power 20 B: powerState @8, headIdx @12, force @16.
    let mut mp = [0u8; SetMonitorPowerParams::SIZE];
    SetMonitorPowerParams {
        subdevice: 0,
        display_id: 0x800,
        power_state: MONITOR_POWER_ON,
        head_idx: 2,
        force: false,
    }
    .encode(&mut mp);
    assert_eq!(u32b(&mp, 8), 1);
    assert_eq!(u32b(&mp, 12), 2);
    assert_eq!(mp[16], 0);

    // LWSV 20 B: two tight NvBools @8/@9, vActive @12, vfp @16.
    let mut lv = [0u8; ArmLightweightSupervisorParams::SIZE];
    ArmLightweightSupervisorParams {
        subdevice: 0,
        display_id: 0x800,
        arm: false,
        vrr_state: false,
        v_active: 1080,
        vfp: 3,
    }
    .encode(&mut lv);
    assert_eq!(lv[8], 0);
    assert_eq!(lv[9], 0);
    assert_eq!(u32b(&lv, 12), 1080);
    assert_eq!(u32b(&lv, 16), 3);

    // SOR flush 20 B: sorNumber @4, enable @8, headMask @12.
    let mut fl = [0u8; SetSorFlushModeParams::SIZE];
    SetSorFlushModeParams {
        subdevice_index: 0,
        sor_number: 2,
        enable: true,
        immediate: false,
        head_mask: 0x5,
    }
    .encode(&mut fl);
    assert_eq!(u32b(&fl, 4), 2);
    assert_eq!(fl[8], 1);
    assert_eq!(fl[9], 0);
    assert_eq!(u32b(&fl, 12), 0x5);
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
    StepKind::AuxSinkPowerD0,
    StepKind::NotifyLtStart,
    StepKind::MainLinkPowerDown,
    StepKind::OdPacketGcpAvMuteEnable,
    StepKind::DpCtrlTrain,
    StepKind::NotifyLtEnd,
    StepKind::AuxPostLtAdjust,
    StepKind::SorFlushExit,
    StepKind::MainLinkPowerUp,
    StepKind::ConfigureFec,
    StepKind::DpConfigStream,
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
    StepKind::RbAuxSinkPowerD3,
    StepKind::RbDpConfigStreamDisable,
];

#[test]
fn no_mutating_step_reachable_below_gate5() {
    for k in ALL_KINDS {
        if step_class(k) == StepClass::Mutating {
            assert_eq!(min_gate(k), Gate::Gate5, "{k:?}");
            assert!(!can_issue_at(k, Gate::Gate1));
            assert!(!can_issue_at(k, Gate::Gate4a));
            assert!(can_issue_at(k, Gate::Gate5));
            assert!(!can_issue_at_code(k, 0));
            assert!(!can_issue_at_code(k, 2));
            assert!(!can_issue_at_code(k, 3));
            assert!(!can_issue_at_code(k, 4));
            assert!(can_issue_at_code(k, 5));
        } else {
            // RO/Alloc: gate-1 eligible, never gate-4a-only.
            assert_eq!(min_gate(k), Gate::Gate1, "{k:?}");
        }
        // No step is ever classified gate-4a in this model: gate 4a
        // is AUX-only and owned by dp_train_sequence.
        assert_ne!(min_gate(k), Gate::Gate4a, "{k:?}");
    }
}

#[test]
fn hw_gate_deny_by_default_even_at_gate5() {
    // No opt-in: deny regardless of slot.
    let r = evaluate_gate(&GateInputs {
        opt_in_present: false,
        boot_kicks: 0,
        prev_boot_abrupt: false,
        ack_crash: false,
        requested_gate: 5,
    });
    assert_eq!(
        r.decision,
        GateDecision::Deny(crate::hw_gate::DenyReason::NoOptIn)
    );
    // Even when hw_gate allows, model gate checks still apply:
    // gate code 4 (4a) allows hw_gate slot 4 but no mutating step.
    let r4 = evaluate_gate(&GateInputs {
        opt_in_present: true,
        boot_kicks: 4,
        prev_boot_abrupt: false,
        ack_crash: false,
        requested_gate: 4,
    });
    assert_eq!(r4.decision, GateDecision::Allow);
    for k in ALL_KINDS {
        if step_class(k) == StepClass::Mutating {
            assert!(!can_issue_at_code(k, 4), "{k:?} issuable at 4a");
        }
    }
}

#[test]
fn happy_path_ordering_and_words() {
    let p = plan_sequence(&good_inputs()).unwrap();
    let a = p.index_of(StepKind::AssignSor).unwrap();
    let dc = p.index_of(StepKind::DpCtrlTrain).unwrap();
    let gcp_on = p.index_of(StepKind::OdPacketGcpAvMuteEnable).unwrap();
    let avi = p.index_of(StepKind::OdPacketAviEnable).unwrap();
    let gcp_off = p.index_of(StepKind::OdPacketGcpAvMuteDisable).unwrap();
    let mute = p.index_of(StepKind::DpAudioMuteEnable).unwrap();
    let aud = p.index_of(StepKind::DfpAudioDisable).unwrap();
    assert!(mute < aud && aud < a && a < dc, "audio < assign < train");
    assert!(gcp_on < dc && dc < avi && avi < gcp_off, "GCP/AVI window");
    let ns = p.index_of(StepKind::NotifyLtStart).unwrap();
    let ne = p.index_of(StepKind::NotifyLtEnd).unwrap();
    assert!(ns < dc && dc < ne, "NOTIFY_LT brackets training");
    assert!(p.index_of(StepKind::AuxSinkPowerD0).is_none());
    assert!(p.index_of(StepKind::ConfigureFec).is_none());
    // X1: NVC670 root alloc carries empty params.
    let alloc = p.steps[p.index_of(StepKind::AllocNvc670Display).unwrap()];
    assert_eq!((alloc.arg, alloc.arg2), (0, 0));
    // X2: CONFIG_STREAM after training, before flush exit / verify.
    let cfg = p.index_of(StepKind::DpConfigStream).unwrap();
    assert!(dc < cfg && cfg < p.index_of(StepKind::VerifyLinkConfig).unwrap());
    assert_eq!(p.steps[cfg].cmd(), CMD_DP_CONFIG_STREAM);
    // Allocs + RO queries precede every mutating step.
    let first_mut = p
        .kinds()
        .position(|k| step_class(k) == StepClass::Mutating)
        .unwrap();
    assert_eq!(first_mut, mute);
    // No flush steps when head inactive; DP_CTRL is SST + EF.
    assert!(p.index_of(StepKind::SorFlushEnter).is_none());
    let s = p.steps[dc];
    assert_eq!(s.arg & DP_CMD_SET_FORMAT_MODE_MST, 0, "MST must be off");
    assert_ne!(s.arg & DP_CMD_SET_ENHANCED_FRAMING, 0);
    assert_eq!(s.arg2 & 0x1f, 4);
    assert_eq!((s.arg2 >> 8) & 0xff, 0x1e);
    assert_ne!(s.arg2 & DP_DATA_ENHANCED_FRAMING, 0);
    assert_eq!(s.cmd(), CMD_DP_CTRL);
    assert_eq!(min_gate(StepKind::DpCtrlTrain), Gate::Gate5);
    // Deterministic.
    assert_eq!(p, plan_sequence(&good_inputs()).unwrap());
}

#[test]
fn retrain_inserts_flush_pair() {
    let mut inp = good_inputs();
    inp.head_active = true;
    inp.sor_number = 2;
    let p = plan_sequence(&inp).unwrap();
    let fe = p.index_of(StepKind::SorFlushEnter).unwrap();
    let dc = p.index_of(StepKind::DpCtrlTrain).unwrap();
    let fx = p.index_of(StepKind::SorFlushExit).unwrap();
    assert!(fe < dc && dc < fx);
    assert_eq!(p.steps[fe].cmd(), CMD_SET_SOR_FLUSH_MODE);
}

#[test]
fn planner_rejects_bad_inputs() {
    let mut i = good_inputs();
    i.display_id = 0x1800;
    assert_eq!(plan_sequence(&i), Err(PlanError::DisplayIdNotSingleBit));
    let mut i = good_inputs();
    i.supported_mask = 0x100;
    assert_eq!(plan_sequence(&i), Err(PlanError::DisplayIdNotSupported));
    let mut i = good_inputs();
    i.dfp_signal = 0;
    assert_eq!(plan_sequence(&i), Err(PlanError::DfpSignalNotDp));
    let mut i = good_inputs();
    i.num_heads = 0;
    assert_eq!(plan_sequence(&i), Err(PlanError::ZeroHeads));
    let mut i = good_inputs();
    i.supervisor = SupervisorMode::Lightweight;
    assert_eq!(
        plan_sequence(&i),
        Err(PlanError::LightweightSupervisorForFullModeset)
    );
    let mut i = good_inputs();
    i.head_idx = 32;
    assert_eq!(plan_sequence(&i), Err(PlanError::HeadIdxOutOfRange));
    let mut i = good_inputs();
    i.lane_count = 3;
    assert_eq!(plan_sequence(&i), Err(PlanError::BadDpCtrlWord));
    let mut i = good_inputs();
    i.link_bw = 0;
    assert_eq!(plan_sequence(&i), Err(PlanError::BadDpCtrlWord));
}

#[test]
fn rollback_is_reverse_prefix_only() {
    let p = plan_sequence(&good_inputs()).unwrap();
    // Fail right after DpCtrlTrain: completed = prefix through it.
    let dc = p.index_of(StepKind::DpCtrlTrain).unwrap();
    let mut done = [false; MAX_STEPS];
    for slot in done.iter_mut().take(dc + 1) {
        *slot = true;
    }
    let rb = rollback_plan(&p, &done);
    // Reverse: DP_CTRL disable-link, GCP disable, main-link down.
    // (Audio/assign intentionally have no rollback step.)
    assert_eq!(rb.len, 4);
    assert_eq!(rb.steps[0].kind, StepKind::RbDpCtrlDisableLinkConfig);
    assert_eq!(rb.steps[1].kind, StepKind::RbOdPacketDisable);
    assert_eq!(rb.steps[2].kind, StepKind::RbMainLinkPowerDown);
    assert_eq!(rb.steps[3].kind, StepKind::NotifyLtEnd);
    assert_eq!(rb.steps[0].arg, DP_CMD_DISABLE_LINK_CONFIG);
    // Nothing completed -> empty rollback.
    assert_eq!(rollback_plan(&p, &[false; MAX_STEPS]).len, 0);
}

#[test]
fn dp_ctrl_err_and_retry() {
    assert!(dp_ctrl_err_clean(0));
    assert!(!dp_ctrl_err_clean(1 << 31));
    assert!(!dp_ctrl_err_clean(1 << 29));
    assert!(dp_ctrl_should_retry(1 << 31, 0));
    assert!(!dp_ctrl_should_retry(1 << 31, MAX_DP_CTRL_ATTEMPTS - 1));
    assert!(!dp_ctrl_should_retry(1 << 30, 0), "invalid-param: no retry");
    assert!(!dp_ctrl_should_retry(0, 0));
}

#[test]
fn notify_and_fec_layouts_and_aux_write() {
    let mut n = [0u8; DpNotifyLtParams::SIZE];
    DpNotifyLtParams {
        subdevice: 0,
        display_id: 0x800,
        lt_in_progress: true,
    }
    .encode(&mut n);
    assert_eq!(u32b(&n, 4), 0x800);
    assert_eq!(n[8], 1);
    let mut f = [0u8; ConfigureFecParams::SIZE];
    ConfigureFecParams {
        subdevice: 0,
        display_id: 0x800,
        enable: true,
    }
    .encode(&mut f);
    assert_eq!(f[8], 1);
    // AUX write: cmd=AUX|WRITE @12, addr=0x600 @16, data[0]=D0 @20, size0 @36.
    let mut a = [0u8; 48];
    encode_aux_write_u8(0x800, DPCD_SET_POWER_ADDR, DPCD_SET_POWER_D0, &mut a);
    assert_eq!(u32b(&a, 4), 0x800);
    assert_eq!(u32b(&a, 12), 1 << 3);
    assert_eq!(u32b(&a, 16), 0x600);
    assert_eq!(a[20], 1);
    assert_eq!(u32b(&a, 36), 0);
}

#[test]
fn conditional_steps_follow_inputs() {
    let mut inp = good_inputs();
    inp.sink_power_on_before_lt = true;
    inp.fec_requested = true;
    inp.post_lt_adjust_supported = true;
    let p = plan_sequence(&inp).unwrap();
    let aux = p.index_of(StepKind::AuxSinkPowerD0).unwrap();
    let ns = p.index_of(StepKind::NotifyLtStart).unwrap();
    let dc = p.index_of(StepKind::DpCtrlTrain).unwrap();
    let ne = p.index_of(StepKind::NotifyLtEnd).unwrap();
    let post = p.index_of(StepKind::AuxPostLtAdjust).unwrap();
    let fec = p.index_of(StepKind::ConfigureFec).unwrap();
    let ver = p.index_of(StepKind::VerifyLinkConfig).unwrap();
    assert!(aux < ns && ns < dc && dc < ne && ne < post && post < fec && fec < ver);
    assert_eq!(p.steps[aux].arg2, DPCD_SET_POWER_D0 as u32);
    assert_eq!(p.steps[aux].cmd(), CMD_DP_AUXCH_CTRL);
    assert_eq!(p.steps[dc].arg & DP_CMD_ENABLE_FEC, DP_CMD_ENABLE_FEC);
    // FAST / NO_TRAINING flag selection.
    let mut inp2 = good_inputs();
    inp2.train_type = TrainType::Fast;
    let p2 = plan_sequence(&inp2).unwrap();
    let dc2 = p2.index_of(StepKind::DpCtrlTrain).unwrap();
    assert_ne!(p2.steps[dc2].arg & DP_CMD_FAST_LINK_TRAINING, 0);
}

#[test]
fn train_state_machine_mirrors_dplib() {
    // Success judged by status only: err!=0 still Trained.
    let mut st = TrainState::new(4, 0x1e, TrainType::Normal, false);
    assert_eq!(
        advance_train(&mut st, true, 0, 1 << 5, true),
        TrainNext::Done(TrainOutcome::Trained)
    );
    // FEC err on success clears FEC.
    let mut st = TrainState::new(4, 0x1e, TrainType::Normal, true);
    assert_eq!(
        advance_train(&mut st, true, 0, DP_ERR_ENABLE_FEC, true),
        TrainNext::Done(TrainOutcome::TrainedFecDisabled)
    );
    assert!(!st.fec_requested);
    // RetrySame while retryTimeMs>0, max 3 calls per config, then fallback.
    let mut st = TrainState::new(4, 0x1e, TrainType::Normal, false);
    assert_eq!(
        advance_train(&mut st, false, 7, DP_ERR_CLOCK_RECOVERY, true),
        TrainNext::RetrySame { delay_ms: 7 }
    );
    assert_eq!(
        advance_train(&mut st, false, 7, DP_ERR_CLOCK_RECOVERY, true),
        TrainNext::RetrySame { delay_ms: 7 }
    );
    assert_eq!(
        advance_train(&mut st, false, 7, DP_ERR_CLOCK_RECOVERY, true),
        TrainNext::FallbackAttempt
    );
    assert_eq!(st.link_bw_code(), 0x14, "CR fail lowers rate first");
    let (cmd, _) = st.attempt_words().unwrap();
    assert_ne!(cmd & DP_CMD_FALLBACK_CONFIG, 0);
    // Disconnected: no fallback.
    let mut st = TrainState::new(4, 0x1e, TrainType::Normal, false);
    assert_eq!(
        advance_train(&mut st, false, 0, DP_ERR_DISCONNECTED, true),
        TrainNext::Done(TrainOutcome::Failed)
    );
    // No-fallback policy stops.
    let mut st = TrainState::new(4, 0x1e, TrainType::Normal, false);
    assert_eq!(
        advance_train(&mut st, false, 0, DP_ERR_CLOCK_RECOVERY, false),
        TrainNext::Done(TrainOutcome::Failed)
    );
    // EQ fail with CR-done lanes lowers lanes only.
    let mut st = TrainState::new(4, 0x1e, TrainType::Normal, false);
    let eq = DP_ERR_CHANNEL_EQUALIZATION | (4 << DP_ERR_CR_DONE_LANE_SHIFT);
    assert_eq!(
        advance_train(&mut st, false, 0, eq, true),
        TrainNext::FallbackAttempt
    );
    assert_eq!((st.lane_count(), st.link_bw_code()), (2, 0x1e));
    // EQ fail, zero CR lanes: lowers rate.
    let mut st = TrainState::new(4, 0x1e, TrainType::Normal, false);
    assert_eq!(
        advance_train(&mut st, false, 0, DP_ERR_CHANNEL_EQUALIZATION, true),
        TrainNext::FallbackAttempt
    );
    assert_eq!((st.lane_count(), st.link_bw_code()), (4, 0x14));
    // CR fail at RBR: lanes from CR_DONE_LANE at original rate.
    let mut st = TrainState::new(4, 0x06, TrainType::Normal, false);
    let cr = DP_ERR_CLOCK_RECOVERY | (2 << DP_ERR_CR_DONE_LANE_SHIFT);
    assert_eq!(
        advance_train(&mut st, false, 0, cr, true),
        TrainNext::FallbackAttempt
    );
    assert_eq!((st.lane_count(), st.link_bw_code()), (2, 0x06));
    // Rate ladder exhausts: 8.10->5.40->2.70->1.62 then lanes 4->2->1->fail.
    let mut st = TrainState::new(4, 0x1e, TrainType::Normal, false);
    for want in [0x14u32, 0x0a, 0x06] {
        assert_eq!(
            advance_train(&mut st, false, 0, DP_ERR_CLOCK_RECOVERY, true),
            TrainNext::FallbackAttempt
        );
        assert_eq!(st.link_bw_code(), want);
    }
    // FAST failure falls back as NORMAL.
    let mut st = TrainState::new(4, 0x1e, TrainType::Fast, false);
    let _ = advance_train(&mut st, false, 0, DP_ERR_CLOCK_RECOVERY, true);
    assert_eq!(st.train_type, TrainType::Normal);
}

#[test]
fn config_stream_layout_and_glue() {
    use super::super::evo_method_stream::DpProtocol;
    // 84 B; SST block @68, tuSize @72 = 64 by default.
    let mut b = [0u8; DpConfigStreamParams::SIZE];
    DpConfigStreamParams::sst_default(0, 2, true).encode(&mut b);
    assert_eq!(u32b(&b, 4), 0);
    assert_eq!(u32b(&b, 8), 2);
    assert_eq!(u32b(&b, 12), 1, "dpLink B");
    assert_eq!(b[16], 1, "bEnableOverride");
    assert_eq!(b[17], 0, "SST");
    assert_eq!(b[68], 1, "enhanced framing");
    assert_eq!(u32b(&b, 72), 64);
    // Undo encoding: override off, everything else inert.
    let mut u = [0u8; DpConfigStreamParams::SIZE];
    let mut off = DpConfigStreamParams::sst_default(0, 2, true);
    off.enable_override = false;
    off.encode(&mut u);
    assert_eq!(u[16], 0);

    // X8 glue: tagged readback SOR2 SINGLE for 0x800, link 2 -> B.
    let mut rb = [0u8; DfpAssignSorParams::SIZE];
    rb[40 + 16..40 + 20].copy_from_slice(&0x800u32.to_le_bytes());
    rb[40 + 20..40 + 24].copy_from_slice(&SOR_TYPE_SINGLE.to_le_bytes());
    assert_eq!(assigned_sor_index(&rb, 0x800), Ok(2));
    assert_eq!(
        route_sor_and_protocol(&rb, 0x800, &[1, 1, 2, 1]),
        Ok((2, DpProtocol::B))
    );
    assert_eq!(dp_protocol_from_sor_link(1), DpProtocol::A);
    assert!(dp_link_b_from_sor_link(2));
    assert!(!dp_link_b_from_sor_link(1));
    assert_eq!(
        assigned_sor_index(&rb, 0x100),
        Err(AssignRouteError::DisplayNotAssigned)
    );
    // Rollback of a completed CONFIG_STREAM emits its disable step.
    let plan = plan_sequence(&good_inputs()).unwrap();
    let at = plan.index_of(StepKind::DpConfigStream).unwrap();
    let mut done = [false; MAX_STEPS];
    for slot in done.iter_mut().take(at + 1) {
        *slot = true;
    }
    let rbk = rollback_plan(&plan, &done);
    assert_eq!(rbk.steps[0].kind, StepKind::RbDpConfigStreamDisable);
    assert_eq!(rbk.steps[0].cmd(), CMD_DP_CONFIG_STREAM);
}

#[test]
fn gate_tier_classification_and_aliasing() {
    // 5a membership (ticket list + bracket/AUXCH/undos).
    for k in [
        StepKind::AssignSor,
        StepKind::DpCtrlTrain,
        StepKind::DpConfigStream,
        StepKind::VerifyLinkConfig,
        StepKind::RbDpCtrlDisableLinkConfig,
        StepKind::RbDpConfigStreamDisable,
    ] {
        assert!(is_gate5a_rm_step(k), "{k:?} must be 5a");
    }
    // No 5a step is an EVO-envelope step: no flush, audio, OD packet,
    // monitor power, FEC switch, supervisor or serializer power kind.
    for k in ALL_KINDS {
        if is_gate5a_rm_step(k) {
            assert_ne!(step_cmd(k), CMD_SET_SOR_FLUSH_MODE, "{k:?}");
            assert!(
                !matches!(
                    k,
                    StepKind::DpAudioMuteEnable
                        | StepKind::DfpAudioDisable
                        | StepKind::SorFlushEnter
                        | StepKind::SorFlushExit
                        | StepKind::MainLinkPowerDown
                        | StepKind::MainLinkPowerUp
                        | StepKind::ConfigureFec
                        | StepKind::OdPacketGcpAvMuteEnable
                        | StepKind::OdPacketAviEnable
                        | StepKind::OdPacketGcpAvMuteDisable
                        | StepKind::MonitorPowerOn
                        | StepKind::DisarmLightweightSupervisor
                ),
                "{k:?} is EVO-envelope, must not be 5a"
            );
            // 5a mutating steps are gate-5; VerifyLinkConfig is the
            // RO readback (gate-1 control used in 5a context).
            assert!(
                min_gate(k) == Gate::Gate5 || k == StepKind::VerifyLinkConfig,
                "{k:?}"
            );
        }
        // Tier codes never alias Gate/hw_gate numbers (X6).
        let c = gate_tier(k).code();
        assert!(
            c != 0 && c != 1 && c != 4 && c != 5,
            "tier code {c} aliases"
        );
    }
    assert_eq!(GateTier::Gate5aRm.code(), 0x5a);
    assert_eq!(GateTier::Gate5bModeset.code(), 0x5b);
    // Serializer main-link power is 5b envelope (OQ-2), not 5a RM train.
    assert!(is_gate5b_modeset_step(StepKind::MainLinkPowerDown));
    assert!(is_gate5b_modeset_step(StepKind::MainLinkPowerUp));
    // Happy plan: every 5a step appears in train order, 5b after/around.
    let plan = plan_sequence(&good_inputs()).unwrap();
    let a = plan.index_of(StepKind::AssignSor).unwrap();
    let d = plan.index_of(StepKind::DpCtrlTrain).unwrap();
    let c = plan.index_of(StepKind::DpConfigStream).unwrap();
    let v = plan.index_of(StepKind::VerifyLinkConfig).unwrap();
    assert!(a < d && d < c && c < v);
}

#[test]
fn serializer_main_link_power_is_optional_default_pinned() {
    let inp = good_inputs();
    let default = plan_sequence(&inp).unwrap();
    // Default plan pinned: identical via options API, contains both
    // serializer power steps (historical behavior).
    assert_eq!(
        default,
        plan_sequence_with_options(&inp, &SequenceOptions::DEFAULT).unwrap()
    );
    assert!(default.index_of(StepKind::MainLinkPowerDown).is_some());
    assert!(default.index_of(StepKind::MainLinkPowerUp).is_some());
    // GSP-RM path (OQ-2): exactly those two steps drop out.
    let gsp = plan_sequence_with_options(&inp, &SequenceOptions::GSP_RM).unwrap();
    assert_eq!(gsp.len, default.len - 2);
    assert!(gsp.index_of(StepKind::MainLinkPowerDown).is_none());
    assert!(gsp.index_of(StepKind::MainLinkPowerUp).is_none());
    assert!(gsp.index_of(StepKind::DpCtrlTrain).is_some());
    // Rollback of the GSP-RM plan never emits main-link undo.
    let mut done = [false; MAX_STEPS];
    for slot in done.iter_mut().take(gsp.len) {
        *slot = true;
    }
    let rb = rollback_plan(&gsp, &done);
    for s in rb.steps.iter().take(rb.len) {
        assert_ne!(s.kind, StepKind::RbMainLinkPowerDown);
    }
}

#[test]
fn step_budget_table_bounds_and_hung_classification() {
    for k in ALL_KINDS {
        let b = step_budget(k);
        assert!(b.worst_case_ms > 0, "{k:?}");
        assert!(b.worst_case_ms <= MAX_STEP_BUDGET_MS, "{k:?}");
    }
    // Wait classes pinned for the retry-protocol steps.
    assert_eq!(
        step_budget(StepKind::DpCtrlTrain).wait_class,
        RmWaitClass::RetryAfterMs
    );
    assert_eq!(
        step_budget(StepKind::AuxSinkPowerD0).wait_class,
        RmWaitClass::AuxDeferRetry
    );
    assert_eq!(
        step_budget(StepKind::AuxPostLtAdjust).worst_case_ms,
        POST_LT_ADJ_REQ_TIMER_MS
    );
    assert_eq!(
        step_budget(StepKind::AssignSor).worst_case_ms,
        BUDGET_STATE_MS
    );
    // Hand sum, GSP_RM good plan 5a steps:
    // AssignSor250 + NotifyStart50 + DpCtrl2000 + NotifyEnd50
    // + DpConfigStream50 + Verify50 = 2450.
    let gsp = plan_sequence_with_options(&good_inputs(), &SequenceOptions::GSP_RM).unwrap();
    assert_eq!(plan_gate5a_worst_case_ms(&gsp), 2450);
    // Default (serializer) plan: main-link steps are 5b, sum unchanged.
    let def = plan_sequence(&good_inputs()).unwrap();
    assert_eq!(plan_gate5a_worst_case_ms(&def), 2450);
    // Boundary: == budget within, budget+1 saturated.
    assert_eq!(
        classify_hung_call(StepKind::DpCtrlTrain, 2000),
        HungVerdict::WithinBudget
    );
    assert_eq!(
        classify_hung_call(StepKind::DpCtrlTrain, 2001),
        HungVerdict::OverBudgetSaturated
    );
    assert_eq!(
        classify_hung_call(StepKind::AssignSor, 0),
        HungVerdict::WithinBudget
    );
    // Downspread force bits (OQ-9).
    let (cmd, _) = dp_ctrl_words_full_ds(4, 0x1e, TrainType::Normal, false, false, true).unwrap();
    assert_ne!(cmd & DP_CMD_USE_DOWNSPREAD_FORCE, 0);
    assert_ne!(cmd & DP_CMD_DISABLE_DOWNSPREAD, 0);
    let (cmd2, _) = dp_ctrl_words_full_ds(4, 0x1e, TrainType::Normal, false, false, false).unwrap();
    assert_eq!(cmd2 & DP_CMD_USE_DOWNSPREAD_FORCE, 0);
    assert_eq!(cmd2 & DP_CMD_DISABLE_DOWNSPREAD, 0);
}

#[test]
fn od_sizes_bounded() {
    assert!(od_packet_size_ok(OD_GCP_PACKET_SIZE));
    assert!(od_packet_size_ok(OD_AVI_PACKET_SIZE));
    assert!(od_packet_size_ok(MAX_OD_PACKET as u32));
    assert!(!od_packet_size_ok(0));
    assert!(!od_packet_size_ok(MAX_OD_PACKET as u32 + 1));
}
