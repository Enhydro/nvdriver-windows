use super::constants::{
    CMD_DFP_ASSIGN_SOR, CMD_DFP_GET_INFO, CMD_DFP_SET_AUDIO_ENABLE, CMD_DP_AUXCH_CTRL,
    CMD_DP_CONFIGURE_FEC, CMD_DP_CONFIG_STREAM, CMD_DP_CTRL, CMD_DP_GET_LINK_CONFIG,
    CMD_DP_MAIN_LINK_CTRL, CMD_DP_NOTIFY_LT, CMD_DP_SET_AUDIO_MUTESTREAM, CMD_SET_SOR_FLUSH_MODE,
    CMD_SPECIFIC_GET_ALL_HEAD_MASK, CMD_SPECIFIC_SET_MONITOR_POWER, CMD_SPECIFIC_SET_OD_PACKET,
    CMD_SYSTEM_ARM_LIGHTWEIGHT_SUPERVISOR, CMD_SYSTEM_GET_ACTIVE, CMD_SYSTEM_GET_NUM_HEADS,
    CMD_SYSTEM_GET_SUPPORTED, NV04_DISPLAY_COMMON, NVC670_DISPLAY, POST_LT_ADJ_REQ_TIMER_MS,
};
use super::plan::Plan;

/// Gate ladder slot a step may first be issued at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Gate {
    Gate1 = 1,
    Gate4a = 4,
    Gate5 = 5,
}

impl Gate {
    pub const fn code(self) -> u8 {
        match self {
            Self::Gate1 => 1,
            Self::Gate4a => 4,
            Self::Gate5 => 5,
        }
    }
    pub const fn from_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::Gate1),
            4 => Some(Self::Gate4a),
            5 => Some(Self::Gate5),
            _ => None,
        }
    }
}

/// READ-ONLY vs MUTATING vs allocation classification.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepClass {
    ReadOnly,
    Mutating,
    Alloc,
}

/// One ordered step kind in the first-modeset RM sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepKind {
    AllocDisplayCommon,
    AllocNvc670Display,
    GetNumHeads,
    GetSupported,
    GetAllHeadMask,
    DfpGetInfo,
    GetLinkConfigBaseline,
    GetActive,
    DpAudioMuteEnable,
    DfpAudioDisable,
    AssignSor,
    SorFlushEnter,
    AuxSinkPowerD0,
    NotifyLtStart,
    MainLinkPowerDown,
    OdPacketGcpAvMuteEnable,
    DpCtrlTrain,
    NotifyLtEnd,
    AuxPostLtAdjust,
    DpConfigStream,
    SorFlushExit,
    MainLinkPowerUp,
    ConfigureFec,
    VerifyLinkConfig,
    MonitorPowerOn,
    OdPacketAviEnable,
    OdPacketGcpAvMuteDisable,
    DisarmLightweightSupervisor,
    // Rollback-only kinds (never in the happy-path plan).
    RbOdPacketDisable,
    RbMonitorPowerOff,
    RbMainLinkPowerDown,
    RbDpCtrlDisableLinkConfig,
    RbSorFlushExit,
    RbAuxSinkPowerD3,
    RbDpConfigStreamDisable,
}

/// DP_CTRL training-type flag selection (`dp_evoadapter.cpp:1400-1404`;
/// FAST/NO only when the sink supports no-handshake/no training and the
/// regkey enables it — `dp_connectorimpl.cpp:7266-7277`). Normal is the
/// first-modeset default.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrainType {
    Normal,
    Fast,
    NoTraining,
}

/// Supervisor expectation for the modeset. A first full modeset uses
/// `FullRmInternal`; `Lightweight` is refused by the planner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SupervisorMode {
    FullRmInternal,
    Lightweight,
}

/// Why planning was refused. Fail-closed: no partial plan is returned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanError {
    DisplayIdNotSingleBit,
    DisplayIdNotSupported,
    DfpSignalNotDp,
    ZeroHeads,
    ZeroSors,
    BadPacketSize,
    LightweightSupervisorForFullModeset,
    BadDpCtrlWord,
    HeadIdxOutOfRange,
}

/// Minimum gate at which a step kind may be issued.
pub const fn min_gate(kind: StepKind) -> Gate {
    match kind {
        StepKind::AllocDisplayCommon
        | StepKind::AllocNvc670Display
        | StepKind::GetNumHeads
        | StepKind::GetSupported
        | StepKind::GetAllHeadMask
        | StepKind::DfpGetInfo
        | StepKind::GetLinkConfigBaseline
        | StepKind::GetActive
        | StepKind::VerifyLinkConfig => Gate::Gate1,
        // Every other step mutates RM/GPU/link state: gate 5. In
        // particular DP_CTRL and MAIN_LINK_CTRL are never gate-4a/AUX.
        _ => Gate::Gate5,
    }
}

/// Classification of a step kind.
pub const fn step_class(kind: StepKind) -> StepClass {
    match kind {
        StepKind::AllocDisplayCommon | StepKind::AllocNvc670Display => StepClass::Alloc,
        StepKind::GetNumHeads
        | StepKind::GetSupported
        | StepKind::GetAllHeadMask
        | StepKind::DfpGetInfo
        | StepKind::GetLinkConfigBaseline
        | StepKind::GetActive
        | StepKind::VerifyLinkConfig => StepClass::ReadOnly,
        _ => StepClass::Mutating,
    }
}

/// RM control number for a step kind (0 for allocations, which are
/// `NVOS` object creations keyed by class, not controls).
pub const fn step_cmd(kind: StepKind) -> u32 {
    match kind {
        StepKind::AllocDisplayCommon => NV04_DISPLAY_COMMON,
        StepKind::AllocNvc670Display => NVC670_DISPLAY,
        StepKind::GetNumHeads => CMD_SYSTEM_GET_NUM_HEADS,
        StepKind::GetSupported => CMD_SYSTEM_GET_SUPPORTED,
        StepKind::GetAllHeadMask => CMD_SPECIFIC_GET_ALL_HEAD_MASK,
        StepKind::DfpGetInfo => CMD_DFP_GET_INFO,
        StepKind::GetLinkConfigBaseline | StepKind::VerifyLinkConfig => CMD_DP_GET_LINK_CONFIG,
        StepKind::GetActive => CMD_SYSTEM_GET_ACTIVE,
        StepKind::DpAudioMuteEnable => CMD_DP_SET_AUDIO_MUTESTREAM,
        StepKind::DfpAudioDisable => CMD_DFP_SET_AUDIO_ENABLE,
        StepKind::AssignSor => CMD_DFP_ASSIGN_SOR,
        StepKind::SorFlushEnter | StepKind::SorFlushExit | StepKind::RbSorFlushExit => {
            CMD_SET_SOR_FLUSH_MODE
        }
        StepKind::MainLinkPowerDown | StepKind::MainLinkPowerUp | StepKind::RbMainLinkPowerDown => {
            CMD_DP_MAIN_LINK_CTRL
        }
        StepKind::OdPacketGcpAvMuteEnable
        | StepKind::OdPacketAviEnable
        | StepKind::OdPacketGcpAvMuteDisable
        | StepKind::RbOdPacketDisable => CMD_SPECIFIC_SET_OD_PACKET,
        StepKind::DpCtrlTrain | StepKind::RbDpCtrlDisableLinkConfig => CMD_DP_CTRL,
        StepKind::MonitorPowerOn | StepKind::RbMonitorPowerOff => CMD_SPECIFIC_SET_MONITOR_POWER,
        StepKind::DisarmLightweightSupervisor => CMD_SYSTEM_ARM_LIGHTWEIGHT_SUPERVISOR,
        StepKind::NotifyLtStart | StepKind::NotifyLtEnd => CMD_DP_NOTIFY_LT,
        StepKind::ConfigureFec => CMD_DP_CONFIGURE_FEC,
        StepKind::DpConfigStream | StepKind::RbDpConfigStreamDisable => CMD_DP_CONFIG_STREAM,
        StepKind::AuxSinkPowerD0 | StepKind::AuxPostLtAdjust | StepKind::RbAuxSinkPowerD3 => {
            CMD_DP_AUXCH_CTRL
        }
    }
}

/// True iff `kind` may be issued at ladder `gate` (deny below min gate).
pub const fn can_issue_at(kind: StepKind, gate: Gate) -> bool {
    // Gate is ordered Gate1 < Gate4a < Gate5 by declaration.
    (gate as u8) >= (min_gate(kind) as u8)
}

/// True iff `kind` may be issued at numeric ladder code `gate_code`.
/// Unknown codes (0, 2, 3, >=6) may issue nothing — deny by default.
pub const fn can_issue_at_code(kind: StepKind, gate_code: u8) -> bool {
    match Gate::from_code(gate_code) {
        Some(g) => can_issue_at(kind, g),
        None => false,
    }
}

/// Gate-5 split (G5-3c, decision for review finding X6): **5a** is the
/// RM-only link bring-up a driver client may issue without any EVO
/// channel work — SOR assignment, sink power via AUXCH, the NOTIFY_LT
/// bracket, DP_CTRL source training, DP_CONFIG_STREAM, post-LT adjust,
/// link-config verify, and their undos. **5b** is the modeset envelope
/// around it (audio, SOR flush, serializer main-link power, OD packets,
/// monitor power, FEC switch, supervisor disarm, remaining undos) that
/// belongs with EVO head setup / the pushbuffer kick owned elsewhere.
/// Tier codes deliberately do NOT alias `Gate` codes (1/4/5) or hw_gate
/// kick slots (X6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateTier {
    /// Allocations + read-only preconditions (also gate-1 eligible).
    PreGate5,
    /// RM-only link bring-up (no EVO alloc/kick/UPDATE step exists here).
    Gate5aRm,
    /// Modeset envelope belonging with EVO head setup (gate 5b).
    Gate5bModeset,
}

impl GateTier {
    /// Non-aliasing tier codes (never 0,1,4,5 — see X6).
    pub const fn code(self) -> u8 {
        match self {
            Self::PreGate5 => 0x50,
            Self::Gate5aRm => 0x5a,
            Self::Gate5bModeset => 0x5b,
        }
    }
}

/// Tier of a step kind (exhaustive; adding a kind forces a decision).
pub const fn gate_tier(kind: StepKind) -> GateTier {
    match kind {
        StepKind::AllocDisplayCommon
        | StepKind::AllocNvc670Display
        | StepKind::GetNumHeads
        | StepKind::GetSupported
        | StepKind::GetAllHeadMask
        | StepKind::DfpGetInfo
        | StepKind::GetLinkConfigBaseline
        | StepKind::GetActive => GateTier::PreGate5,
        StepKind::AssignSor
        | StepKind::AuxSinkPowerD0
        | StepKind::NotifyLtStart
        | StepKind::NotifyLtEnd
        | StepKind::DpCtrlTrain
        | StepKind::AuxPostLtAdjust
        | StepKind::DpConfigStream
        | StepKind::VerifyLinkConfig
        | StepKind::RbDpCtrlDisableLinkConfig
        | StepKind::RbDpConfigStreamDisable
        | StepKind::RbAuxSinkPowerD3 => GateTier::Gate5aRm,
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
        | StepKind::RbOdPacketDisable
        | StepKind::RbMonitorPowerOff
        | StepKind::RbMainLinkPowerDown
        | StepKind::RbSorFlushExit => GateTier::Gate5bModeset,
    }
}

/// True iff `kind` is a gate-5a RM-only step (never an EVO envelope step).
pub const fn is_gate5a_rm_step(kind: StepKind) -> bool {
    matches!(gate_tier(kind), GateTier::Gate5aRm)
}

/// True iff `kind` belongs to the gate-5b modeset envelope.
pub const fn is_gate5b_modeset_step(kind: StepKind) -> bool {
    matches!(gate_tier(kind), GateTier::Gate5bModeset)
}

/// How an RM wait for a step completes (executor classification).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RmWaitClass {
    /// Synchronous GSP-RM control; returns when RM answers (or the KMD
    /// RPC deadline fires — the call itself cannot be cancelled).
    SynchronousControl,
    /// RM may return `NVOS_STATUS_ERROR_RETRY` + `retryTimeMs`; the
    /// executor sleeps that long and re-issues (bounded, see TrainState).
    RetryAfterMs,
    /// AUX transaction; defer replies retry inside the bound
    /// (`EvoAuxBus`, `dp_evoadapter.cpp:1038-1110`).
    AuxDeferRetry,
}

/// Per-step worst-case time budget for the KMD executor (additive,
/// G5-3e). Values are executor POLICY bounds, grounded in open retry
/// bounds (post-LT 200 ms timer; DP_CTRL retryTimeMs protocol; AUX
/// defer retries) and capped below the KMD GSP poll ceiling
/// (4 s, `kernel-wddm` POLL_LIMIT). They are not RM guarantees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepBudget {
    pub worst_case_ms: u32,
    pub wait_class: RmWaitClass,
}

/// Executor ceiling every budget must stay under (ms): the KMD GSP-RM
/// poll limit is 4_000_000 us; keep one RPC inside it with margin.
pub const MAX_STEP_BUDGET_MS: u32 = 4_000;

/// Simple synchronous control budget.
pub const BUDGET_SIMPLE_MS: u32 = 50;

/// RM allocation budget (object creation on GSP).
pub const BUDGET_ALLOC_MS: u32 = 1_000;

/// State-changing RM control budget (assign/flush/power/monitor).
pub const BUDGET_STATE_MS: u32 = 250;

/// One DP_CTRL training attempt budget (RM-internal CR/EQ loops).
pub const BUDGET_TRAIN_ATTEMPT_MS: u32 = 2_000;

/// Worst-case budget + wait class for a step kind (exhaustive).
pub const fn step_budget(kind: StepKind) -> StepBudget {
    let (worst_case_ms, wait_class) = match kind {
        StepKind::AllocDisplayCommon | StepKind::AllocNvc670Display => {
            (BUDGET_ALLOC_MS, RmWaitClass::SynchronousControl)
        }
        StepKind::DpCtrlTrain | StepKind::RbDpCtrlDisableLinkConfig => {
            (BUDGET_TRAIN_ATTEMPT_MS, RmWaitClass::RetryAfterMs)
        }
        StepKind::AuxSinkPowerD0 | StepKind::AuxPostLtAdjust | StepKind::RbAuxSinkPowerD3 => {
            // Post-LT loop is bounded by the evidenced 200 ms timer.
            let ms = if matches!(kind, StepKind::AuxPostLtAdjust) {
                POST_LT_ADJ_REQ_TIMER_MS
            } else {
                150
            };
            (ms, RmWaitClass::AuxDeferRetry)
        }
        StepKind::AssignSor
        | StepKind::SorFlushEnter
        | StepKind::SorFlushExit
        | StepKind::MainLinkPowerDown
        | StepKind::MainLinkPowerUp
        | StepKind::MonitorPowerOn
        | StepKind::RbMonitorPowerOff
        | StepKind::RbMainLinkPowerDown
        | StepKind::RbSorFlushExit => (BUDGET_STATE_MS, RmWaitClass::SynchronousControl),
        StepKind::GetNumHeads
        | StepKind::GetSupported
        | StepKind::GetAllHeadMask
        | StepKind::DfpGetInfo
        | StepKind::GetLinkConfigBaseline
        | StepKind::GetActive
        | StepKind::VerifyLinkConfig
        | StepKind::DpAudioMuteEnable
        | StepKind::DfpAudioDisable
        | StepKind::NotifyLtStart
        | StepKind::NotifyLtEnd
        | StepKind::OdPacketGcpAvMuteEnable
        | StepKind::OdPacketAviEnable
        | StepKind::OdPacketGcpAvMuteDisable
        | StepKind::ConfigureFec
        | StepKind::DpConfigStream
        | StepKind::DisarmLightweightSupervisor
        | StepKind::RbOdPacketDisable
        | StepKind::RbDpConfigStreamDisable => (BUDGET_SIMPLE_MS, RmWaitClass::SynchronousControl),
    };
    StepBudget {
        worst_case_ms,
        wait_class,
    }
}

/// Saturating worst-case sum over the Gate5aRm steps present in `plan`.
pub fn plan_gate5a_worst_case_ms(plan: &Plan) -> u32 {
    let mut total: u32 = 0;
    for s in plan.steps.iter().take(plan.len) {
        if is_gate5a_rm_step(s.kind) {
            total = total.saturating_add(step_budget(s.kind).worst_case_ms);
        }
    }
    total
}

/// Verdict for an in-flight RM call that has taken `elapsed_ms`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HungVerdict {
    WithinBudget,
    /// Over budget: classify as failure, do NOT blindly retry a
    /// synchronous control (it may still complete in RM); the executor
    /// journals intent before issuing (KMD wiring design), so the safe
    /// state is Held + rollback of the completed prefix.
    OverBudgetSaturated,
}

/// Classify a call against its step budget (boundary: == budget is within).
pub const fn classify_hung_call(kind: StepKind, elapsed_ms: u32) -> HungVerdict {
    if elapsed_ms > step_budget(kind).worst_case_ms {
        HungVerdict::OverBudgetSaturated
    } else {
        HungVerdict::WithinBudget
    }
}
