use super::constants::{
    ASSIGN_SOR_AUDIO_DEFAULT, AUDIO_MUTE_ENABLE, DFP_SIGNAL_DP, DPCD_SET_POWER_ADDR,
    DPCD_SET_POWER_D0, DPCD_SET_POWER_D3, DP_CMD_DISABLE_LINK_CONFIG, MAIN_LINK_POWER_DOWN,
    MAIN_LINK_POWER_UP, MAX_OD_PACKET, MAX_SORS, MAX_STEPS, MONITOR_POWER_OFF, MONITOR_POWER_ON,
    NV04_DISPLAY_COMMON, OD_AVI_PACKET_SIZE, OD_GCP_PACKET_SIZE,
};
use super::gate_policy::{
    min_gate, step_class, step_cmd, Gate, PlanError, StepClass, StepKind, SupervisorMode, TrainType,
};
use super::params_control::dp_ctrl_words_full;
use super::params_route::SequenceOptions;

/// Planner inputs (all readback-derived; the planner performs no I/O).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SequenceInputs {
    pub display_id: u32,
    /// `NV0073_CTRL_CMD_SYSTEM_GET_SUPPORTED` displayMask.
    pub supported_mask: u32,
    /// `NV0073_CTRL_DFP_GET_INFO` flags & 0x7 (signal); must be DP (3).
    pub dfp_signal: u32,
    pub num_heads: u32,
    pub num_sors: u32,
    /// Requested link config (DPCD lane/BW codes).
    pub lane_count: u32,
    pub link_bw: u32,
    /// Head index the modeset targets (for OD_PACKET/monitor-power).
    pub head_idx: u32,
    /// Head already active (retrain): enter/exit SOR flush around DP_CTRL.
    pub head_active: bool,
    /// Assigned-SOR index from a prior ASSIGN_SOR readback (flush mode).
    pub sor_number: u32,
    /// GCP AVMute packet bytes (HDR+7); type byte is caller-supplied (OQ-6).
    pub gcp_packet: [u8; MAX_OD_PACKET],
    /// AVI infoframe bytes (HDR+14).
    pub avi_packet: [u8; MAX_OD_PACKET],
    pub supervisor: SupervisorMode,
    /// Sink needs explicit DPCD SET_POWER=D0 before LT
    /// (`powerOnMonitorBeforeLt`, `dp_connectorimpl.cpp:7257-7264`).
    pub sink_power_on_before_lt: bool,
    /// FEC required for the mode (DSC): DP_CTRL ENABLE_FEC + CONFIGURE_FEC.
    pub fec_requested: bool,
    /// Sink reports post-LT adjustment support: AUX adjust loop after LT
    /// (`postLTAdjustment`, `dp_connectorimpl.cpp:6950,7338-7341`).
    pub post_lt_adjust_supported: bool,
    pub train_type: TrainType,
}

/// One planned step: kind + the exact control word(s) the KMD sends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub kind: StepKind,
    /// Primary argument word (ctrl/mute/powerState/cmd/...), see planner.
    pub arg: u32,
    /// Secondary argument word (DP_CTRL data, packetSize, headMask...).
    pub arg2: u32,
}

impl Step {
    pub const fn cmd(self) -> u32 {
        step_cmd(self.kind)
    }
    pub const fn class(self) -> StepClass {
        step_class(self.kind)
    }
    pub const fn min_gate(self) -> Gate {
        min_gate(self.kind)
    }
}

/// Bounded ordered plan (no heap).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plan {
    pub steps: [Step; MAX_STEPS],
    pub len: usize,
}

impl Plan {
    pub const fn empty() -> Self {
        Self {
            steps: [Step {
                kind: StepKind::GetSupported,
                arg: 0,
                arg2: 0,
            }; MAX_STEPS],
            len: 0,
        }
    }
    pub fn kinds(&self) -> impl Iterator<Item = StepKind> + '_ {
        self.steps.iter().take(self.len).map(|s| s.kind)
    }
    /// Index of first occurrence of `kind`, if planned.
    pub fn index_of(&self, kind: StepKind) -> Option<usize> {
        self.steps
            .iter()
            .take(self.len)
            .position(|s| s.kind == kind)
    }
    fn push(&mut self, kind: StepKind, arg: u32, arg2: u32) -> Result<(), PlanError> {
        if self.len >= MAX_STEPS {
            return Err(PlanError::BadPacketSize);
        }
        if let Some(slot) = self.steps.get_mut(self.len) {
            *slot = Step { kind, arg, arg2 };
        }
        self.len += 1;
        Ok(())
    }
}

const fn popcount32(mut v: u32) -> u32 {
    let mut n = 0u32;
    while v != 0 {
        n += v & 1;
        v >>= 1;
    }
    n
}

/// Plan the happy-path gate-5 RM sequence (allocations + read-only queries
/// first, then mutating steps in open-nvkms order). Fail-closed on any
/// invalid input; never returns a partial plan.
///
/// Ordering evidence **[A]**:
/// - ASSIGN_SOR "should be called before a modeset … and also before
///   LinkTraining for DP displays" (`ctrl0073dfp.h:545-547`), via
///   `AssignSor` in the modeset path (`nvkms-modeset.c:2420`).
/// - Audio: mute before disable (`nvkms-hdmi.c:913-915`, SetDpAudioEnable).
/// - GCP AVMute enable before modeset start, AVI after modeset and before
///   AVMute disable, AVMute disable after modeset end
///   (`ctrl0073specific.h:1680-1686`).
/// - DP_CTRL words as `nvkms-evo.c:9458-9476`; SOR flush enter/exit only on
///   retrain with an attached head (`nvkms-evo.c:9440-9510`).
/// - LWSV disarm: a full modeset never arms; explicit disarm after every
///   modeset is recommended (`ctrl0073system.h:1585-1592`).
pub fn plan_sequence(inp: &SequenceInputs) -> Result<Plan, PlanError> {
    plan_sequence_with_options(inp, &SequenceOptions::DEFAULT)
}

/// [`plan_sequence`] with explicit options. With
/// [`SequenceOptions::DEFAULT`] the result is identical to
/// `plan_sequence` (pinned by test); with `serializer_main_link_power`
/// off the two MAIN_LINK_CTRL steps are omitted (OQ-2 GSP-RM path).
pub fn plan_sequence_with_options(
    inp: &SequenceInputs,
    opts: &SequenceOptions,
) -> Result<Plan, PlanError> {
    if popcount32(inp.display_id) != 1 {
        return Err(PlanError::DisplayIdNotSingleBit);
    }
    if inp.supported_mask & inp.display_id == 0 {
        return Err(PlanError::DisplayIdNotSupported);
    }
    if inp.dfp_signal != DFP_SIGNAL_DP {
        return Err(PlanError::DfpSignalNotDp);
    }
    if inp.num_heads == 0 {
        return Err(PlanError::ZeroHeads);
    }
    if inp.num_sors == 0 || inp.num_sors as usize > MAX_SORS {
        return Err(PlanError::ZeroSors);
    }
    if inp.head_idx >= 32 {
        return Err(PlanError::HeadIdxOutOfRange);
    }
    if inp.supervisor == SupervisorMode::Lightweight {
        return Err(PlanError::LightweightSupervisorForFullModeset);
    }
    let (dp_cmd, dp_data) = dp_ctrl_words_full(
        inp.lane_count,
        inp.link_bw,
        inp.train_type,
        inp.fec_requested,
        false,
    )?;
    let mut p = Plan::empty();
    // Allocations + read-only preconditions (gate 1 eligible).
    p.push(StepKind::AllocDisplayCommon, NV04_DISPLAY_COMMON, 0)?;
    // X1: NVC670 root alloc carries NO params (nouveau argc=0,
    // r535/disp.c:1428-1429; KMD ampere_rm_alloc_r570(.., &[])).
    p.push(StepKind::AllocNvc670Display, 0, 0)?;
    p.push(StepKind::GetNumHeads, 0, 0)?;
    p.push(StepKind::GetSupported, 0, 0)?;
    p.push(StepKind::GetAllHeadMask, 0, 0)?;
    p.push(StepKind::DfpGetInfo, inp.display_id, 0)?;
    p.push(StepKind::GetLinkConfigBaseline, inp.display_id, 0)?;
    p.push(StepKind::GetActive, inp.head_idx, 0)?;
    // Mutating prefix (gate 5). Audio off first: mute, then disable.
    p.push(StepKind::DpAudioMuteEnable, AUDIO_MUTE_ENABLE, 0)?;
    p.push(StepKind::DfpAudioDisable, 0, 0)?;
    p.push(
        StepKind::AssignSor,
        inp.display_id,
        ASSIGN_SOR_AUDIO_DEFAULT,
    )?;
    if inp.head_active {
        p.push(StepKind::SorFlushEnter, inp.sor_number, 1 << inp.head_idx)?;
    }
    if inp.sink_power_on_before_lt {
        p.push(
            StepKind::AuxSinkPowerD0,
            DPCD_SET_POWER_ADDR,
            DPCD_SET_POWER_D0 as u32,
        )?;
    }
    p.push(StepKind::NotifyLtStart, 1, 0)?;
    if opts.serializer_main_link_power {
        p.push(StepKind::MainLinkPowerDown, MAIN_LINK_POWER_DOWN, 0)?;
    }
    p.push(
        StepKind::OdPacketGcpAvMuteEnable,
        OD_GCP_PACKET_SIZE,
        inp.head_idx,
    )?;
    p.push(StepKind::DpCtrlTrain, dp_cmd, dp_data)?;
    p.push(StepKind::NotifyLtEnd, 0, 0)?;
    if inp.post_lt_adjust_supported {
        p.push(StepKind::AuxPostLtAdjust, 0, 0)?;
    }
    // X2: SST stream config after training, before flush exit / core
    // update (nouveau train then watermark_sst, dispnv50/disp.c:1823-1826).
    p.push(StepKind::DpConfigStream, inp.head_idx, inp.sor_number)?;
    if inp.head_active {
        p.push(StepKind::SorFlushExit, inp.sor_number, 1 << inp.head_idx)?;
    }
    if opts.serializer_main_link_power {
        p.push(StepKind::MainLinkPowerUp, MAIN_LINK_POWER_UP, 0)?;
    }
    if inp.fec_requested {
        p.push(StepKind::ConfigureFec, 1, 0)?;
    }
    p.push(StepKind::VerifyLinkConfig, inp.display_id, inp.lane_count)?;
    p.push(StepKind::MonitorPowerOn, MONITOR_POWER_ON, inp.head_idx)?;
    p.push(
        StepKind::OdPacketAviEnable,
        OD_AVI_PACKET_SIZE,
        inp.head_idx,
    )?;
    p.push(
        StepKind::OdPacketGcpAvMuteDisable,
        OD_GCP_PACKET_SIZE,
        inp.head_idx,
    )?;
    p.push(StepKind::DisarmLightweightSupervisor, 0, 0)?;
    Ok(p)
}

/// Rollback plan for a failed sequence: reverse order over exactly the
/// completed mutating prefix. `completed` bit `i` = happy-path step `i`
/// completed. Audio stays disabled and SOR assignment stays in place
/// (no unassign control exists **[A]**); allocations are intentionally
/// left for the KMD's normal teardown. GCP AVMute *enable* is undone by
/// disabling packet transmission.
pub fn rollback_plan(happy: &Plan, completed: &[bool; MAX_STEPS]) -> Plan {
    let mut rb = Plan::empty();
    let mut i = happy.len;
    while i > 0 {
        i -= 1;
        let done = completed.get(i).copied().unwrap_or(false);
        if !done {
            continue;
        }
        let s = match happy.steps.get(i) {
            Some(s) => *s,
            None => continue,
        };
        let mapped = match s.kind {
            StepKind::OdPacketGcpAvMuteEnable | StepKind::OdPacketAviEnable => {
                Some((StepKind::RbOdPacketDisable, 0, s.arg2))
            }
            StepKind::OdPacketGcpAvMuteDisable
            | StepKind::DpAudioMuteEnable
            | StepKind::DfpAudioDisable
            | StepKind::AssignSor
            | StepKind::GetNumHeads
            | StepKind::GetSupported
            | StepKind::GetAllHeadMask
            | StepKind::DfpGetInfo
            | StepKind::GetLinkConfigBaseline
            | StepKind::GetActive
            | StepKind::VerifyLinkConfig
            | StepKind::AllocDisplayCommon
            | StepKind::AllocNvc670Display
            | StepKind::DisarmLightweightSupervisor => None,
            StepKind::MonitorPowerOn => {
                Some((StepKind::RbMonitorPowerOff, MONITOR_POWER_OFF, s.arg2))
            }
            StepKind::MainLinkPowerUp | StepKind::MainLinkPowerDown => {
                Some((StepKind::RbMainLinkPowerDown, MAIN_LINK_POWER_DOWN, 0))
            }
            StepKind::DpCtrlTrain => Some((
                StepKind::RbDpCtrlDisableLinkConfig,
                DP_CMD_DISABLE_LINK_CONFIG,
                0,
            )),
            StepKind::SorFlushEnter => Some((StepKind::RbSorFlushExit, s.arg, s.arg2)),
            StepKind::NotifyLtStart => Some((StepKind::NotifyLtEnd, 0, 0)),
            StepKind::AuxSinkPowerD0 => Some((
                StepKind::RbAuxSinkPowerD3,
                DPCD_SET_POWER_ADDR,
                DPCD_SET_POWER_D3 as u32,
            )),
            StepKind::ConfigureFec => Some((StepKind::ConfigureFec, 0, 0)),
            StepKind::DpConfigStream => Some((StepKind::RbDpConfigStreamDisable, 0, s.arg)),
            StepKind::AuxPostLtAdjust => None,
            StepKind::SorFlushExit
            | StepKind::RbOdPacketDisable
            | StepKind::RbMonitorPowerOff
            | StepKind::RbMainLinkPowerDown
            | StepKind::RbDpCtrlDisableLinkConfig
            | StepKind::RbSorFlushExit
            | StepKind::RbAuxSinkPowerD3
            | StepKind::RbDpConfigStreamDisable
            | StepKind::NotifyLtEnd => None,
        };
        if let Some((k, a, a2)) = mapped {
            if rb.push(k, a, a2).is_err() {
                break;
            }
        }
    }
    rb
}
