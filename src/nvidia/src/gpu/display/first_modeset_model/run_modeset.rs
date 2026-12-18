use super::config::{AbortReason, FaultPoint, ModesetConfig, Outcome};
use super::method_stream::{encode_rehearsal_method_stream, lane_mask, method_dwords_digest};
use super::report::{lane_code, panel_replies, rate_code, rollback, step, ModesetReport};
use super::sink::{canonical_panel_edid, ScriptedSink};
use super::trace::{trace_digest, Trace};
use super::types::{
    Stage, StepTag, TraceAction, GATE_SLOT, TARGET_HEIGHT, TARGET_REFRESH_HZ, TARGET_WIDTH,
};
use crate::gpu::display::dp_link_model;
use crate::gpu::display::dp_link_model::LinkRate;
use crate::gpu::display::dp_train_sequence;
use crate::gpu::display::dp_train_sequence::FallbackTarget;
use crate::gpu::display::dp_train_sequence::TrainConfig;
use crate::gpu::display::dp_train_sequence::TrainInputs;
use crate::gpu::display::dp_train_sequence::TrainStep;
use crate::gpu::display::edid;
use crate::gpu::display::evo_core;
use crate::gpu::display::evo_core::DpRate;
use crate::gpu::display::evo_core::FirstDpMode;
use crate::gpu::display::evo_core::Generation;
use crate::gpu::display::evo_core::TrainedDpLink;
use crate::gpu::display::evo_method_stream;
use crate::gpu::display::evo_window;
use crate::gpu::display::head_readback as hr;
use crate::gpu::display::mode_list;
use crate::gpu::display::mode_list::Mode;
use crate::gpu::display::present_model::FlipRequest;
use crate::gpu::display::present_model::InterruptKind;
use crate::gpu::display::present_model::PresentFormat;
use crate::gpu::display::present_model::Presenter;
use crate::hw_gate;
use crate::hw_gate::GateDecision;
use crate::hw_gate::GateInputs;
use nv_win_abi::rm_display_ctrl;
use nv_win_abi::rm_display_ctrl::DpAuxchCtrl;
use nv_win_abi::rm_display_ctrl::DpCtrl;
use nv_win_abi::rm_display_ctrl::DpGetLinkConfig;
use nv_win_abi::Wire;

/// RAII-free abort helper: appends rollback rows and freezes the report.
struct Run<'a> {
    _cfg: &'a ModesetConfig,
    trace: Trace,
    trained: Option<TrainConfig>,
    mode: Option<Mode>,
    gate_decision: GateDecision,
    gate_new_counter: u32,
    core_dwords: usize,
    window_dwords: usize,
    vblank: u32,
    evo_ran: bool,
    powered: bool,
    configured: bool,
    stopped_after_training: bool,
}

impl<'a> Run<'a> {
    fn new(cfg: &'a ModesetConfig) -> Self {
        Self {
            _cfg: cfg,
            trace: Trace::empty(),
            trained: None,
            mode: None,
            gate_decision: GateDecision::Deny(hw_gate::DenyReason::NoOptIn),
            gate_new_counter: cfg.boot_kicks,
            core_dwords: 0,
            window_dwords: 0,
            vblank: 0,
            evo_ran: false,
            powered: false,
            configured: false,
            stopped_after_training: false,
        }
    }

    fn abort(&mut self, stage: Stage, reason: AbortReason) -> ModesetReport {
        let rb = rollback(&mut self.trace, self.evo_ran, self.powered, self.configured);
        ModesetReport {
            outcome: Outcome::Aborted { stage, reason },
            trace_digest: trace_digest(&self.trace),
            trace: self.trace,
            trained: self.trained,
            mode: self.mode,
            gate_decision: self.gate_decision,
            gate_new_counter: self.gate_new_counter,
            core_dwords: self.core_dwords,
            window_dwords: self.window_dwords,
            vblank: self.vblank,
            rollback_len: rb,
            stopped_after_training: self.stopped_after_training,
        }
    }

    fn finish(mut self, outcome: Outcome) -> ModesetReport {
        let rb = if matches!(outcome, Outcome::Aborted { .. }) {
            rollback(&mut self.trace, self.evo_ran, self.powered, self.configured)
        } else {
            0
        };
        ModesetReport {
            outcome,
            trace_digest: trace_digest(&self.trace),
            trace: self.trace,
            trained: self.trained,
            mode: self.mode,
            gate_decision: self.gate_decision,
            gate_new_counter: self.gate_new_counter,
            core_dwords: self.core_dwords,
            window_dwords: self.window_dwords,
            vblank: self.vblank,
            rollback_len: rb,
            stopped_after_training: self.stopped_after_training,
        }
    }
}

fn word_at(words: &[u32], idx: usize) -> u32 {
    match words.get(idx) {
        Some(&v) => v,
        None => 0,
    }
}

fn u32_of(v: u64) -> u32 {
    u32::try_from(v).unwrap_or(u32::MAX)
}

/// Run the rehearsal against the canonical panel EDID.
pub fn run_modeset(cfg: &ModesetConfig, sink: &ScriptedSink) -> ModesetReport {
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    run_modeset_with_edid(cfg, sink, &edid)
}

/// Run the rehearsal against a caller-supplied EDID buffer (guest capture
/// replay). Buffers shorter than 128 bytes fail the EDID stage closed.
pub fn run_modeset_with_edid(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    edid_bytes: &[u8],
) -> ModesetReport {
    run_inner(cfg, sink, edid_bytes, false)
}

/// Training-only (gate 4a) rehearsal: identical pipeline stopped right
/// after the payload gate — channel allocation and every EVO step are
/// bypassed, so a gate-4a run cannot emit an EVO UPDATE by construction.
pub fn run_gate4a_training_only(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    edid_bytes: &[u8],
) -> ModesetReport {
    run_inner(cfg, sink, edid_bytes, true)
}

pub(super) fn run_inner(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    edid_bytes: &[u8],
    stop_after_training: bool,
) -> ModesetReport {
    let mut run = Run::new(cfg);
    let fault = cfg.fault;
    let read_fails = sink.read_fails() || fault == FaultPoint::AuxTimeout;
    let write_fails =
        sink.write_fails() || fault == FaultPoint::AuxTimeout || fault == FaultPoint::AuxNack;

    // ---- Stage 1: head readback decode (all read-only) ----------------
    if fault == FaultPoint::ReadbackShort {
        step(
            &mut run.trace,
            Stage::HeadReadback,
            TraceAction::SystemGetActive,
            StepTag::ReadOnly,
            cfg.head,
            hr::SYSTEM_GET_ACTIVE_SIZE as u32,
        );
        return run.abort(Stage::HeadReadback, AbortReason::ReadbackShort);
    }
    let replies = panel_replies(cfg);
    step(
        &mut run.trace,
        Stage::HeadReadback,
        TraceAction::SystemGetActive,
        StepTag::ReadOnly,
        cfg.head,
        replies.active_display_id,
    );
    if !replies.active_ok {
        return run.abort(Stage::HeadReadback, AbortReason::ReadbackShort);
    }
    step(
        &mut run.trace,
        Stage::HeadReadback,
        TraceAction::SystemGetConnectState,
        StepTag::ReadOnly,
        1u32 << cfg.head.min(31),
        1u32 << cfg.head.min(31),
    );
    if !replies.connected {
        return run.abort(Stage::HeadReadback, AbortReason::NotConnected);
    }
    step(
        &mut run.trace,
        Stage::HeadReadback,
        TraceAction::SpecificOrGetInfo,
        StepTag::ReadOnly,
        replies.or_protocol,
        8,
    );
    if replies.or_protocol != 8 {
        return run.abort(Stage::HeadReadback, AbortReason::BadOrProtocol);
    }
    step(
        &mut run.trace,
        Stage::HeadReadback,
        TraceAction::DfpGetInfo,
        StepTag::ReadOnly,
        replies.dfp_flags,
        0x3,
    );
    if replies.dfp_flags & 0x3 != 0x3 {
        return run.abort(Stage::HeadReadback, AbortReason::DfpNotDp);
    }

    // ---- Stage 2: EDID parse + exact mode pick ------------------------
    let mut owned = [0u8; 128];
    for (dst, src) in owned.iter_mut().zip(edid_bytes.iter()) {
        *dst = *src;
    }
    if fault == FaultPoint::EdidCorrupt {
        if let Some(b) = owned.get_mut(127) {
            *b ^= 0x01;
        }
    }
    let base = match edid::parse_base_block(&owned) {
        Ok(b) => {
            step(
                &mut run.trace,
                Stage::EdidMode,
                TraceAction::EdidParse,
                StepTag::ReadOnly,
                u32::from(match owned.first() {
                    Some(&b) => b,
                    None => 0,
                }),
                0,
            );
            b
        }
        Err(_) => {
            step(
                &mut run.trace,
                Stage::EdidMode,
                TraceAction::EdidParse,
                StepTag::ReadOnly,
                0,
                0,
            );
            return run.abort(Stage::EdidMode, AbortReason::EdidInvalid);
        }
    };
    let list = mode_list::build_from_edid(&base, None);
    let (want_w, want_h) = if fault == FaultPoint::ModeMissing {
        (1280u32, 720u32)
    } else {
        (TARGET_WIDTH, TARGET_HEIGHT)
    };
    let mut picked: Option<Mode> = None;
    let mut i = 0;
    while i < list.len {
        if let Some(m) = list.get(i) {
            if m.width == want_w
                && m.height == want_h
                && m.refresh_hz == TARGET_REFRESH_HZ
                && !m.interlaced
            {
                picked = Some(m);
                break;
            }
        }
        i += 1;
    }
    let mode = match picked {
        Some(m) => {
            step(
                &mut run.trace,
                Stage::EdidMode,
                TraceAction::ModePick,
                StepTag::Decision,
                m.pixel_clock_khz,
                TARGET_REFRESH_HZ,
            );
            m
        }
        None => {
            step(
                &mut run.trace,
                Stage::EdidMode,
                TraceAction::ModePick,
                StepTag::Decision,
                0,
                TARGET_REFRESH_HZ,
            );
            return run.abort(Stage::EdidMode, AbortReason::ModeNotFound);
        }
    };
    run.mode = Some(mode);
    if mode.pixel_clock_khz == 0 {
        return run.abort(Stage::EdidMode, AbortReason::ModeNotFound);
    }

    // ---- Stage 3: training planner executed against the sink ----------
    let inputs = TrainInputs {
        subdevice: cfg.subdevice,
        display_id: cfg.display_id,
        pixel_clock_khz: mode.pixel_clock_khz,
        bpp: cfg.bpp,
        caps: cfg.caps,
    };
    let plan = match dp_train_sequence::dp_train_sequence(&inputs) {
        Ok(p) => p,
        Err(_) => return run.abort(Stage::LinkTraining, AbortReason::BadTrainPlan),
    };
    if dp_train_sequence::validate_plan(&plan).is_err() {
        return run.abort(Stage::LinkTraining, AbortReason::BadTrainPlan);
    }
    let mut current: Option<TrainConfig> = None;
    let mut pc = 0usize;
    let mut guard = 0usize;
    let mut aborted: Option<AbortReason> = None;
    while pc < plan.len && guard < 256 {
        guard += 1;
        let step_opt = match plan.steps.get(pc) {
            Some(s) => *s,
            None => None,
        };
        let train_step = match step_opt {
            Some(s) => s,
            None => {
                aborted = Some(AbortReason::BadTrainPlan);
                break;
            }
        };
        match train_step {
            TrainStep::AuxReadCaps => {
                let mut dpcd = [0u8; 16];
                let built = sink.caps_dpcd(&mut dpcd);
                let parsed = dp_link_model::parse_receiver_caps(&dpcd);
                match (built, parsed) {
                    (true, Ok(rx)) => {
                        step(
                            &mut run.trace,
                            Stage::LinkTraining,
                            TraceAction::AuxReadCaps,
                            StepTag::ReadOnly,
                            rate_code(rx.max_rate),
                            rate_code(cfg.caps.max_rate),
                        );
                        if read_fails {
                            aborted = Some(AbortReason::AuxTimeout);
                            break;
                        }
                    }
                    _ => {
                        step(
                            &mut run.trace,
                            Stage::LinkTraining,
                            TraceAction::AuxReadCaps,
                            StepTag::ReadOnly,
                            0,
                            rate_code(cfg.caps.max_rate),
                        );
                        aborted = Some(AbortReason::AuxTimeout);
                        break;
                    }
                }
                pc += 1;
            }
            TrainStep::AuxPowerD0 => {
                // Exercise the AUXCH codec for the power write.
                let ctrl = DpAuxchCtrl {
                    subdevice: cfg.subdevice,
                    display_id: cfg.display_id,
                    addr_only: false,
                    cmd: rm_display_ctrl::NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX
                        | rm_display_ctrl::NV0073_CTRL_DP_AUXCH_CMD_REQ_WRITE,
                    addr: dp_link_model::DPCD_SET_POWER as u32,
                    data: [
                        dp_link_model::DPCD_SET_POWER_D0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                    size: 1,
                    reply: rm_display_ctrl::NV0073_CTRL_DP_AUXCH_REPLY_ACK,
                    retry_ms: 0,
                };
                let mut wire = [0u8; DpAuxchCtrl::SIZE];
                let codec_ok = ctrl.encode(&mut wire).is_ok()
                    && DpAuxchCtrl::decode(&wire).map(|d| d.addr) == Ok(ctrl.addr);
                step(
                    &mut run.trace,
                    Stage::LinkTraining,
                    TraceAction::AuxPowerD0,
                    StepTag::Mutating,
                    dp_link_model::DPCD_SET_POWER as u32,
                    u32::from(dp_link_model::DPCD_SET_POWER_D0),
                );
                if !codec_ok {
                    aborted = Some(AbortReason::BadTrainPlan);
                    break;
                }
                if write_fails {
                    aborted = Some(if read_fails {
                        AbortReason::AuxTimeout
                    } else {
                        AbortReason::AuxNack
                    });
                    break;
                }
                run.powered = true;
                pc += 1;
            }
            TrainStep::AuxWriteLinkConfig { rate, lanes } => {
                step(
                    &mut run.trace,
                    Stage::LinkTraining,
                    TraceAction::AuxWriteLinkConfig,
                    StepTag::Mutating,
                    (rate_code(rate) << 8) | u32::from(lanes),
                    (rate_code(rate) << 8) | u32::from(lanes),
                );
                if write_fails {
                    aborted = Some(if read_fails {
                        AbortReason::AuxTimeout
                    } else {
                        AbortReason::AuxNack
                    });
                    break;
                }
                run.configured = true;
                current = Some(TrainConfig {
                    rate,
                    lanes,
                    fec: cfg.caps.fec,
                });
                pc += 1;
            }
            TrainStep::DpCtrlSetLink { rate, lanes, fec } => {
                let cmd = dp_train_sequence::dp_ctrl_set_cmd(fec);
                let data = dp_train_sequence::dp_ctrl_set_data(rate, lanes);
                let ctrl = DpCtrl {
                    subdevice: cfg.subdevice,
                    display_id: cfg.display_id,
                    cmd,
                    data,
                    err: 0,
                    retry_ms: 0,
                    eight_lane_dpcd_base: 0,
                };
                let mut wire = [0u8; DpCtrl::SIZE];
                let codec_ok = ctrl.encode(&mut wire).is_ok()
                    && DpCtrl::decode(&wire).map(|d| (d.cmd, d.data)) == Ok((cmd, data));
                step(
                    &mut run.trace,
                    Stage::LinkTraining,
                    TraceAction::DpCtrlSetLink,
                    StepTag::Mutating,
                    cmd,
                    data,
                );
                if !codec_ok {
                    aborted = Some(AbortReason::BadTrainPlan);
                    break;
                }
                current = Some(TrainConfig { rate, lanes, fec });
                pc += 1;
            }
            TrainStep::ClockRecovery { .. } => {
                let rate = match current {
                    Some(c) => c.rate,
                    None => LinkRate::Rbr,
                };
                let done = sink.cr_done(rate);
                step(
                    &mut run.trace,
                    Stage::LinkTraining,
                    TraceAction::ClockRecovery,
                    StepTag::Mutating,
                    rate_code(rate),
                    u32::from(done),
                );
                if done {
                    pc += 1;
                } else {
                    match dp_train_sequence::next_fallback_from(&plan, pc) {
                        FallbackTarget::Step(idx) => {
                            step(
                                &mut run.trace,
                                Stage::LinkTraining,
                                TraceAction::TrainingFallback,
                                StepTag::Decision,
                                idx as u32,
                                rate_code(rate),
                            );
                            pc = idx;
                        }
                        FallbackTarget::Abort => {
                            step(
                                &mut run.trace,
                                Stage::LinkTraining,
                                TraceAction::TrainingAbort,
                                StepTag::Decision,
                                rate_code(rate),
                                0,
                            );
                            aborted = Some(AbortReason::TrainingExhausted);
                            break;
                        }
                    }
                }
            }
            TrainStep::ChannelEq { .. } => {
                let rate = match current {
                    Some(c) => c.rate,
                    None => LinkRate::Rbr,
                };
                let done = sink.eq_done(rate);
                step(
                    &mut run.trace,
                    Stage::LinkTraining,
                    TraceAction::ChannelEq,
                    StepTag::Mutating,
                    rate_code(rate),
                    u32::from(done),
                );
                if done {
                    pc += 1;
                } else {
                    match dp_train_sequence::next_fallback_from(&plan, pc) {
                        FallbackTarget::Step(idx) => {
                            step(
                                &mut run.trace,
                                Stage::LinkTraining,
                                TraceAction::TrainingFallback,
                                StepTag::Decision,
                                idx as u32,
                                rate_code(rate),
                            );
                            pc = idx;
                        }
                        FallbackTarget::Abort => {
                            step(
                                &mut run.trace,
                                Stage::LinkTraining,
                                TraceAction::TrainingAbort,
                                StepTag::Decision,
                                rate_code(rate),
                                0,
                            );
                            aborted = Some(AbortReason::TrainingExhausted);
                            break;
                        }
                    }
                }
            }
            TrainStep::ExpectTrained { rate, lanes, fec } => {
                let want = TrainConfig { rate, lanes, fec };
                let got = sink.link_config_readback(want);
                let readback = DpGetLinkConfig {
                    subdevice: cfg.subdevice,
                    display_id: cfg.display_id,
                    lane_count: lane_code(got.lanes),
                    link_bw: rate_code(got.rate),
                    dp2_link_bw: 0,
                    fec_enabled: got.fec,
                };
                let mut wire = [0u8; DpGetLinkConfig::SIZE];
                let codec_ok = readback.encode(&mut wire).is_ok()
                    && DpGetLinkConfig::decode(&wire).map(|d| (d.lane_count, d.link_bw))
                        == Ok((lane_code(got.lanes), rate_code(got.rate)));
                let mut dpcd = [0u8; 0x205];
                let built = sink.lane_status_dpcd(rate, lanes, &mut dpcd);
                let aligned = built
                    && matches!(dp_link_model::parse_lane_status(&dpcd, lanes), Ok(v)
                        if v.cr_done_mask & lane_mask(lanes) == lane_mask(lanes)
                            && v.eq_done_mask & lane_mask(lanes) == lane_mask(lanes)
                            && v.symbol_lock_mask & lane_mask(lanes) == lane_mask(lanes)
                            && v.interlane_align);
                step(
                    &mut run.trace,
                    Stage::LinkTraining,
                    TraceAction::ExpectTrainedReadback,
                    StepTag::ReadOnly,
                    (lane_code(got.lanes) << 8) | rate_code(got.rate),
                    (lane_code(want.lanes) << 8) | rate_code(want.rate),
                );
                if !codec_ok {
                    aborted = Some(AbortReason::BadTrainPlan);
                    break;
                }
                if got != want {
                    match dp_train_sequence::next_fallback_from(&plan, pc) {
                        FallbackTarget::Step(idx) => {
                            step(
                                &mut run.trace,
                                Stage::LinkTraining,
                                TraceAction::TrainingFallback,
                                StepTag::Decision,
                                idx as u32,
                                rate_code(rate),
                            );
                            pc = idx;
                            continue;
                        }
                        FallbackTarget::Abort => {
                            step(
                                &mut run.trace,
                                Stage::LinkTraining,
                                TraceAction::TrainingAbort,
                                StepTag::Decision,
                                rate_code(rate),
                                0,
                            );
                            aborted = Some(AbortReason::LinkConfigMismatch);
                            break;
                        }
                    }
                }
                if !aligned {
                    match dp_train_sequence::next_fallback_from(&plan, pc) {
                        FallbackTarget::Step(idx) => {
                            step(
                                &mut run.trace,
                                Stage::LinkTraining,
                                TraceAction::TrainingFallback,
                                StepTag::Decision,
                                idx as u32,
                                rate_code(rate),
                            );
                            pc = idx;
                            continue;
                        }
                        FallbackTarget::Abort => {
                            step(
                                &mut run.trace,
                                Stage::LinkTraining,
                                TraceAction::TrainingAbort,
                                StepTag::Decision,
                                rate_code(rate),
                                0,
                            );
                            aborted = Some(AbortReason::NotAligned);
                            break;
                        }
                    }
                }
                // Planner is a branch chart: ExpectTrained success is
                // terminal (the following Fallback marker only labels
                // the CR/EQ failure edge, it is not executed linearly).
                run.trained = Some(want);
                current = Some(want);
                pc = plan.len;
            }
            TrainStep::Fallback { rate, lanes } => {
                step(
                    &mut run.trace,
                    Stage::LinkTraining,
                    TraceAction::TrainingFallback,
                    StepTag::Decision,
                    (rate_code(rate) << 8) | u32::from(lanes),
                    0,
                );
                pc += 1;
            }
            TrainStep::Abort => {
                step(
                    &mut run.trace,
                    Stage::LinkTraining,
                    TraceAction::TrainingAbort,
                    StepTag::Decision,
                    0,
                    0,
                );
                aborted = Some(AbortReason::TrainingExhausted);
                break;
            }
            TrainStep::Done => {
                run.trained = current;
                pc = plan.len;
            }
        }
    }
    if let Some(reason) = aborted {
        return run.abort(Stage::LinkTraining, reason);
    }
    let trained = match run.trained {
        Some(t) => t,
        None => return run.abort(Stage::LinkTraining, AbortReason::TrainingExhausted),
    };
    // Payload gate: a fallback config that trains but cannot carry the
    // mode must never reach UPDATE.
    let required = dp_link_model::required_mbps(mode.pixel_clock_khz, cfg.bpp);
    let available =
        dp_train_sequence::effective_available(trained.rate, trained.lanes, trained.fec);
    if available < required {
        step(
            &mut run.trace,
            Stage::LinkTraining,
            TraceAction::TrainingAbort,
            StepTag::Decision,
            u32_of(available),
            u32_of(required),
        );
        return run.abort(Stage::LinkTraining, AbortReason::InsufficientPayload);
    }
    if stop_after_training {
        // Gate 4a ends here: trained + payload-fit proven, display state
        // beyond AUX link training untouched (no allocs, no EVO).
        run.stopped_after_training = true;
        return run.finish(Outcome::Complete);
    }

    // ---- Stage 4a: EVO allocation prefix (no UPDATE submitted) --------
    run.evo_ran = true;
    step(
        &mut run.trace,
        Stage::EvoBringup,
        TraceAction::EvoValidateClasses,
        StepTag::Decision,
        4,
        4,
    );
    step(
        &mut run.trace,
        Stage::EvoBringup,
        TraceAction::EvoAllocRootCaps,
        StepTag::Mutating,
        0x5070_0709,
        0,
    );
    step(
        &mut run.trace,
        Stage::EvoBringup,
        TraceAction::EvoRegisterPushBuffers,
        StepTag::Mutating,
        2,
        2,
    );
    step(
        &mut run.trace,
        Stage::EvoBringup,
        TraceAction::EvoAllocChannels,
        StepTag::Mutating,
        2,
        2,
    );
    step(
        &mut run.trace,
        Stage::EvoBringup,
        TraceAction::EvoArmNotifiers,
        StepTag::Decision,
        u32::from(cfg.window),
        0,
    );

    // ---- Stage 4b: hw_gate (deny by default) before any UPDATE --------
    let opt_in = cfg.opt_in_present && fault != FaultPoint::HwGateDeny;
    let gate = hw_gate::evaluate_gate(&GateInputs {
        opt_in_present: opt_in,
        boot_kicks: cfg.boot_kicks,
        prev_boot_abrupt: cfg.prev_boot_abrupt,
        ack_crash: cfg.ack_crash,
        requested_gate: GATE_SLOT,
    });
    run.gate_decision = gate.decision;
    run.gate_new_counter = gate.new_counter;
    let allowed = matches!(gate.decision, GateDecision::Allow);
    step(
        &mut run.trace,
        Stage::HwGate,
        TraceAction::HwGateEvaluate,
        StepTag::Decision,
        u32::from(allowed),
        1,
    );
    if !allowed {
        return run.abort(Stage::HwGate, AbortReason::HwGateDenied);
    }

    // ---- Stage 4c: scanout plan + interlocked publish -----------------
    let timing = match FirstDpMode::from_edid(
        &owned,
        TrainedDpLink {
            rate: DpRate::Hbr2,
            lanes: 4,
        },
    ) {
        Ok(fm) => fm.timing,
        Err(_) => {
            step(
                &mut run.trace,
                Stage::EvoBringup,
                TraceAction::EvoPlanScanout,
                StepTag::Decision,
                0,
                1,
            );
            return run.abort(Stage::EvoBringup, AbortReason::EvoPlanFailed);
        }
    };
    let surface_address = if fault == FaultPoint::EvoPlanInvalid {
        0
    } else {
        cfg.surface_gpu_va
    };
    let mut owner_words = [0u32; evo_method_stream::OWNER_DWORDS];
    let mut core_words = [0u32; evo_method_stream::CORE_DWORDS];
    let mut window_words = [0u32; evo_method_stream::WINDOW_DWORDS];
    match encode_rehearsal_method_stream(
        cfg,
        trained,
        &owned,
        surface_address,
        &mut owner_words,
        &mut core_words,
        &mut window_words,
    ) {
        Ok(_) => {
            run.core_dwords = evo_method_stream::CORE_DWORDS;
            run.window_dwords = evo_method_stream::WINDOW_DWORDS;
            step(
                &mut run.trace,
                Stage::EvoBringup,
                TraceAction::EvoPlanScanout,
                StepTag::Mutating,
                method_dwords_digest(&core_words),
                method_dwords_digest(&window_words),
            );
        }
        Err(_) => {
            step(
                &mut run.trace,
                Stage::EvoBringup,
                TraceAction::EvoPlanScanout,
                StepTag::Decision,
                0,
                1,
            );
            return run.abort(Stage::EvoBringup, AbortReason::EvoPlanFailed);
        }
    }
    let core_masks = evo_core::window_interlock(cfg.generation, cfg.window);
    let window_masks =
        evo_window::interlock(cfg.generation == Generation::Blackwell, Some(cfg.window));
    let (core_mask, window_mask) = match (core_masks, window_masks) {
        (Some(c), Some(w)) => (word_at(&c, 0), word_at(&w, 0)),
        _ => {
            return run.abort(Stage::EvoBringup, AbortReason::EvoInterlockFailed);
        }
    };
    step(
        &mut run.trace,
        Stage::EvoBringup,
        TraceAction::EvoPublishCoreInterlocked,
        StepTag::Mutating,
        core_mask,
        word_at(&core_masks.unwrap_or_default(), 2),
    );
    step(
        &mut run.trace,
        Stage::EvoBringup,
        TraceAction::EvoPublishWindowInterlocked,
        StepTag::Mutating,
        window_mask,
        u32::from(cfg.window),
    );

    // ---- Stage 5: present latch (blink rules via present_model) -------
    let mut presenter = Presenter::new(
        cfg.display_id,
        u32::from(timing.total_width),
        u32::from(timing.total_height),
        u32::from(timing.active_height),
    );
    presenter.retime(
        u32::from(timing.total_width),
        u32::from(timing.total_height),
        u32::from(timing.active_height),
    );
    let pitch = if fault == FaultPoint::PresentBadPitch {
        0
    } else {
        cfg.surface_pitch_bytes
    };
    let queued = presenter.request_flip(
        0,
        FlipRequest {
            present_id: cfg.present_id,
            address: cfg.surface_gpu_va,
            segment: 0,
            pitch_bytes: pitch,
            format: PresentFormat::X8R8G8B8,
        },
        1,
    );
    step(
        &mut run.trace,
        Stage::Present,
        TraceAction::PresentQueueFlip,
        StepTag::Decision,
        pitch,
        cfg.surface_pitch_bytes,
    );
    if queued.is_err() {
        return run.abort(Stage::Present, AbortReason::PresentFailed);
    }
    presenter.control_interrupt(InterruptKind::CrtcVsync, true);
    match presenter.on_vblank(0) {
        Ok(plan) => {
            run.vblank = presenter.vblank;
            step(
                &mut run.trace,
                Stage::Present,
                TraceAction::PresentVblankLatch,
                StepTag::Mutating,
                plan.len as u32,
                4,
            );
        }
        Err(_) => return run.abort(Stage::Present, AbortReason::PresentFailed),
    }
    if presenter.set_visibility(0, true).is_err() {
        return run.abort(Stage::Present, AbortReason::PresentFailed);
    }
    step(
        &mut run.trace,
        Stage::Present,
        TraceAction::PresentSetVisible,
        StepTag::Mutating,
        u32_of(cfg.surface_gpu_va),
        1,
    );
    run.finish(Outcome::Complete)
}
