use super::config::{FaultPoint, ModesetConfig, Outcome};
use super::sink::put_u32_le;
use super::trace::{Trace, TraceStep};
use super::types::{Stage, StepTag, TraceAction};
use crate::gpu::display::dp_link_model;
use crate::gpu::display::dp_link_model::LinkRate;
use crate::gpu::display::dp_train_sequence::TrainConfig;
use crate::gpu::display::head_readback as hr;
use crate::gpu::display::mode_list::Mode;
use crate::hw_gate::GateDecision;

/// Rehearsal report: outcome, trained link, picked mode, gate result,
/// present progress, rollback count, and the full trace + digest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModesetReport {
    pub outcome: Outcome,
    pub trace: Trace,
    pub trace_digest: u64,
    pub trained: Option<TrainConfig>,
    pub mode: Option<Mode>,
    pub gate_decision: GateDecision,
    pub gate_new_counter: u32,
    pub core_dwords: usize,
    pub window_dwords: usize,
    pub vblank: u32,
    pub rollback_len: usize,
    /// True only for the gate-4a training-only stop (no EVO emitted).
    pub stopped_after_training: bool,
}

impl ModesetReport {
    pub const fn complete(&self) -> bool {
        matches!(self.outcome, Outcome::Complete)
    }
}

pub(super) fn step(
    trace: &mut Trace,
    stage: Stage,
    action: TraceAction,
    tag: StepTag,
    detail: u32,
    expected: u32,
) {
    let _ = trace.push(TraceStep {
        stage,
        action,
        tag,
        detail,
        expected,
    });
}

/// Reverse-order rollback for exactly the mutating prefix that ran:
/// EVO teardown first (if any EVO step ran), then AUX power D3 (if the
/// sink was powered), then link-config clear (if a config was written).
pub(super) fn rollback(trace: &mut Trace, evo_ran: bool, powered: bool, configured: bool) -> usize {
    let mut n = 0usize;
    if evo_ran {
        step(
            trace,
            Stage::Rollback,
            TraceAction::RollbackEvoTeardown,
            StepTag::Rollback,
            2,
            0,
        );
        n += 1;
    }
    if powered {
        step(
            trace,
            Stage::Rollback,
            TraceAction::RollbackAuxPowerD3,
            StepTag::Rollback,
            dp_link_model::DPCD_SET_POWER as u32,
            u32::from(dp_link_model::DPCD_SET_POWER_D3),
        );
        n += 1;
    }
    if configured {
        step(
            trace,
            Stage::Rollback,
            TraceAction::RollbackClearLinkConfig,
            StepTag::Rollback,
            dp_link_model::DPCD_LINK_BW_SET as u32,
            0,
        );
        n += 1;
    }
    n
}

pub(super) fn rate_code(rate: LinkRate) -> u32 {
    u32::from(rate.dpcd_code())
}

pub(super) fn lane_code(lanes: u8) -> u32 {
    match lanes {
        1 => 0x1,
        2 => 0x2,
        4 => 0x4,
        _ => 0,
    }
}

/// Synthetic recorded guest replies for the head-readback stage. Built
/// with the real encoders, then decoded with the real decoders in
/// `run_modeset_with_edid`; faults mutate the buffers before decoding.
pub(super) struct PanelReplies {
    pub(super) active_ok: bool,
    pub(super) active_display_id: u32,
    pub(super) connected: bool,
    pub(super) or_protocol: u32,
    pub(super) dfp_flags: u32,
}

pub(super) fn panel_replies(cfg: &ModesetConfig) -> PanelReplies {
    let mut buf = [0u8; 56];
    // SYSTEM_GET_ACTIVE reply: display_id field at 12 (0 = no active
    // head after reset), stale SOR index at 16.
    let req = hr::SystemGetActiveReq {
        subdevice: cfg.subdevice,
        head: cfg.head,
        flags: 0,
    };
    let _ = hr::encode_system_get_active(&req, &mut buf);
    let active_display_id = match hr::decode_system_get_active_reply(&buf) {
        Some(r) => r.display_id,
        None => 0,
    };
    // CONNECT_STATE reply: display mask at 8.
    let mask = if cfg.fault == FaultPoint::NotConnected {
        0
    } else {
        1u32 << cfg.head.min(31)
    };
    let _ = hr::encode_connect_state(
        cfg.subdevice,
        hr::CONNECT_STATE_FLAGS_CACHED_NO_DDC,
        mask,
        &mut buf,
    );
    let connected = match hr::decode_connect_state_reply(&buf) {
        Some(r) => r.display_mask & (1u32 << cfg.head.min(31)) != 0,
        None => false,
    };
    // SPECIFIC_OR_GET_INFO reply: protocol at 16 (8 = DP scope value used
    // by the scanout encoder golden).
    for slot in buf.iter_mut() {
        *slot = 0;
    }
    let or_req = hr::OrGetInfoReq {
        subdevice: cfg.subdevice,
        display_id: cfg.display_id,
    };
    let _ = hr::encode_or_get_info_req(&or_req, &mut buf);
    let _ = put_u32_le(&mut buf, 16, cfg.sor_protocol as u32);
    let or_protocol = match hr::decode_or_get_info_reply(&buf) {
        Some(r) => r.protocol,
        None => 0,
    };
    // DFP_GET_INFO reply: flags at 8 (signal DP = 3), UHBR flag at 12.
    for slot in buf.iter_mut() {
        *slot = 0;
    }
    let dfp_req = hr::DfpGetInfoReq {
        subdevice: cfg.subdevice,
        display_id: cfg.display_id,
    };
    let _ = hr::encode_dfp_get_info_req(&dfp_req, &mut buf);
    let _ = put_u32_le(&mut buf, 8, 0x3);
    let _ = put_u32_le(&mut buf, 12, 1);
    let dfp_flags = match hr::decode_dfp_get_info_reply(&buf) {
        Some(r) => r.flags,
        None => 0,
    };
    PanelReplies {
        active_ok: active_display_id == 0 || active_display_id == cfg.display_id,
        active_display_id,
        connected,
        or_protocol,
        dfp_flags,
    }
}
