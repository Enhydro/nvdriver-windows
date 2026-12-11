//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` model of the GSP-RM control
//! sequence around a first (gate-5) modeset on one DP display — everything
//! *except* the EVO pushbuffer kick, which lives in `evo_bringup` /
//! `scanout_plan`. No I/O: the KMD executes the planned controls.
//!
//! Evidence: **[A]** open-gpu-kernel-modules 620.85 headers + `nvidia-modeset`
//! call sites only (cited `file:line` per control); **[V]** offline tests.
//! No VM/hardware run is claimed. Negative evidence **[A]**: there is no
//! `NV0073_CTRL_CMD_DP_SET_POWER` and no `NV0073_CTRL_CMD_DP_SET_LINK_CONFIG`
//! in `ctrl0073dp.h` (grep count 0). Link power is
//! `NV0073_CTRL_CMD_DP_MAIN_LINK_CTRL`; link config + training is
//! `NV0073_CTRL_CMD_DP_CTRL`. There is no SOR power control either: SOR
//! quiesce for retraining is `NV5070_CTRL_CMD_SET_SOR_FLUSH_MODE` on the
//! NV50 display handle, and panel power is
//! `NV0073_CTRL_CMD_SPECIFIC_SET_MONITOR_POWER`.
//!
//! Source-side training (extension, G5-3 follow-up): **[A]** the host
//! DPLib in `nvidia-modeset` (`src/common/displayport`, built into the
//! modeset driver per `srcs.mk:98+`) drives training only through RM
//! controls — `DP_NOTIFY_LT` bracket, `DP_CTRL` (RM/GSP then performs the
//! actual source training: DPCD link-config writes, training patterns,
//! CR/EQ adjustment loops), and `DP_CONFIGURE_FEC` after training.
//! Host AUX writes (`DP_AUXCH_CTRL`) only configure the sink (power
//! D0/D3 at DPCD 0x600, MST mode) and read status; they cannot make the
//! transmitter emit training patterns. Gate 4a therefore stays
//! deny-only for training. The exact DPLib retry/fallback loop is
//! modeled by [`TrainState`]/[`advance_train`].
//!
//! Supervisor interrupts (SV1/SV2/SV3): **[A]** no SV constants and no
//! host-side SV handler exist in open `nvidia-modeset` (searched
//! `src/nvidia-modeset/src/*.c`); the only host-visible supervisor surface
//! is `NV0073_CTRL_CMD_SYSTEM_ARM_LIGHTWEIGHT_SUPERVISOR` plus RM-internal
//! modeset start/end notification (`kern_disp.c:1968`). A first *full*
//! modeset must therefore not arm the lightweight supervisor; see
//! [`SupervisorMode`] and `docs/GATE5_RM_SEQUENCE.md` OQ-1.

/// `NV04_DISPLAY_COMMON` allocation class (`class/cl0073.h:38`).
pub const NV04_DISPLAY_COMMON: u32 = 0x73;
/// `NVC670_DISPLAY` allocation class (`class/clc670.h:32`).
pub const NVC670_DISPLAY: u32 = 0xc670;

// Read-only query controls (gate-1 eligible per docs/GATE1_RM_CONTROL_AUDIT.md).
/// `NV0073_CTRL_CMD_SYSTEM_GET_NUM_HEADS` (`ctrl0073system.h:132`); 12 B.
pub const CMD_SYSTEM_GET_NUM_HEADS: u32 = 0x730102;
/// `NV0073_CTRL_CMD_SYSTEM_GET_SUPPORTED` (`ctrl0073system.h:311`); 12 B.
pub const CMD_SYSTEM_GET_SUPPORTED: u32 = 0x730107;
/// `NV0073_CTRL_CMD_SYSTEM_GET_ACTIVE` (`ctrl0073system.h:660`); 20 B.
pub const CMD_SYSTEM_GET_ACTIVE: u32 = 0x73010c;
/// `NV0073_CTRL_CMD_SPECIFIC_GET_ALL_HEAD_MASK` (`ctrl0073specific.h:1666`); 8 B.
pub const CMD_SPECIFIC_GET_ALL_HEAD_MASK: u32 = 0x730287;
/// `NV0073_CTRL_CMD_DFP_GET_INFO` (`ctrl0073dfp.h:123`); 16 B.
pub const CMD_DFP_GET_INFO: u32 = 0x731140;
/// `NV0073_CTRL_CMD_DP_GET_LINK_CONFIG` (`ctrl0073dp.h:1319`); 24 B.
pub const CMD_DP_GET_LINK_CONFIG: u32 = 0x731360;

// Mutating controls (gate 5 only; AUX at gate 4a is the separate
// `dp_train_sequence` planner and never appears here).
/// `NV0073_CTRL_CMD_DFP_ASSIGN_SOR` (`ctrl0073dfp.h:602`); 80 B.
pub const CMD_DFP_ASSIGN_SOR: u32 = 0x731152;
/// `NV0073_CTRL_CMD_DP_MAIN_LINK_CTRL` (`ctrl0073dp.h:1038`); 12 B.
pub const CMD_DP_MAIN_LINK_CTRL: u32 = 0x731356;
/// `NV0073_CTRL_CMD_DP_CTRL` (`ctrl0073dp.h:441`); 28 B.
pub const CMD_DP_CTRL: u32 = 0x731343;
/// `NV0073_CTRL_CMD_DP_SET_AUDIO_MUTESTREAM` (`ctrl0073dp.h:1092`); 12 B.
pub const CMD_DP_SET_AUDIO_MUTESTREAM: u32 = 0x731359;
/// `NV0073_CTRL_CMD_DFP_SET_AUDIO_ENABLE` (`ctrl0073dfp.h:477`); 12 B.
pub const CMD_DFP_SET_AUDIO_ENABLE: u32 = 0x731150;
/// `NV0073_CTRL_CMD_SPECIFIC_SET_MONITOR_POWER` (`ctrl0073specific.h:2319`); 20 B.
pub const CMD_SPECIFIC_SET_MONITOR_POWER: u32 = 0x730295;
/// `NV0073_CTRL_CMD_SPECIFIC_SET_OD_PACKET` (`ctrl0073specific.h:1766`); 60 B.
pub const CMD_SPECIFIC_SET_OD_PACKET: u32 = 0x730288;
/// `NV0073_CTRL_CMD_SPECIFIC_SET_OD_PACKET_CTRL` (`ctrl0073specific.h:1872`);
/// 16 B. HDMI-only in open nvkms (`nvkms-evo1.c:251`); excluded from the
/// DP sequence — rollback disables packets via SET_OD_PACKET instead.
pub const CMD_SPECIFIC_SET_OD_PACKET_CTRL: u32 = 0x730289;
/// `NV0073_CTRL_CMD_SYSTEM_ARM_LIGHTWEIGHT_SUPERVISOR`
/// (`ctrl0073system.h:1625`); 20 B.
pub const CMD_SYSTEM_ARM_LIGHTWEIGHT_SUPERVISOR: u32 = 0x73012f;
/// `NV5070_CTRL_CMD_SET_SOR_FLUSH_MODE` (`ctrl/ctrl5070/ctrl5070or.h:427`);
/// 20 B, issued on the NV50 display handle, not NV04_DISPLAY_COMMON.
pub const CMD_SET_SOR_FLUSH_MODE: u32 = 0x50700457;
/// `NV0073_CTRL_CMD_DP_NOTIFY_LT` (`ctrl0073dp.h:3689`); 12 B. Issued by
/// DPLib (`dp_evoadapter.cpp:1448,1680`) to bracket RM link training.
pub const CMD_DP_NOTIFY_LT: u32 = 0x73138f;
/// `NV0073_CTRL_CMD_DP_CONFIGURE_FEC` (`ctrl0073dp.h:2296`); 12 B. GPU-side
/// FEC enable after LT (`ctrl0073dp.h:356-359`); sink FEC-ready is set by
/// RM during DP_CTRL when cmd ENABLE_FEC is set.
pub const CMD_DP_CONFIGURE_FEC: u32 = 0x73137a;
/// `NV0073_CTRL_CMD_DP_AUXCH_CTRL` (`ctrl0073dp.h:151`); 48 B (abi codec
/// `DpAuxchCtrl`). Host sink configuration/status only — never trains.
pub const CMD_DP_AUXCH_CTRL: u32 = 0x731341;
/// `NV0073_CTRL_CMD_DP_CONFIG_STREAM` (`ctrl0073dp.h:1473`); 84 B. SST
/// stream params after training, before the core update (nouveau
/// `nouveau_dp_train` then `nv50_sor_dp_watermark_sst`).
pub const CMD_DP_CONFIG_STREAM: u32 = 0x731362;

/// DPCD `SET_POWER` register (`dpcd.h:993`); D0_NORMAL=1, D3_PWRDWN=2
/// (`dpcd.h:996-997`). Written via AUX by DPLib `setPowerState`
/// (`dp_configcaps.cpp:1998`) before LT for sleepy panels.
pub const DPCD_SET_POWER_ADDR: u32 = 0x600;
pub const DPCD_SET_POWER_D0: u8 = 0x01;
pub const DPCD_SET_POWER_D3: u8 = 0x02;
/// Max CR-failure RBR fallback rounds (`NV_DP_RBR_FALLBACK_MAX_TRIES`,
/// `src/common/inc/displayport/displayport.h:870`).
pub const MAX_RBR_FALLBACK_TRIES: u32 = 3;

/// Max SORs (`NV0073_CTRL_CMD_DFP_ASSIGN_SOR_MAX_SORS`, `ctrl0073dfp.h:604`).
pub const MAX_SORS: usize = 4;
/// Max OD packet bytes (`NV0073_CTRL_SET_OD_MAX_PACKET_SIZE`,
/// `ctrl0073specific.h:1768`).
pub const MAX_OD_PACKET: usize = 36;
/// Max planned steps (happy path + rollback headroom).
pub const MAX_STEPS: usize = 32;
/// Hard cap on DP_CTRL retries on `NVOS_STATUS_ERROR_RETRY` (model bound;
/// open nvkms force-falls-back to fake training instead — see OQ-7).
pub const MAX_DP_CTRL_ATTEMPTS: u32 = 3;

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

/// Optional planner switches (G5-3c, additive). Defaults preserve the
/// pre-existing plan byte-for-byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SequenceOptions {
    /// Emit the serializer-path MAIN_LINK_POWER_DOWN/UP bracket.
    /// **Non-default for new wiring**: under GSP-RM, nouveau trains via
    /// DP_CTRL only with no MAIN_LINK_CTRL call (`r535_dp_train_target`),
    /// i.e. RM powers the transmitter inside DP_CTRL (OQ-2). Default
    /// `true` only pins the historical serializer-derived plan; KMD
    /// wiring for gate 5a should pass `false`.
    pub serializer_main_link_power: bool,
}

impl SequenceOptions {
    pub const DEFAULT: Self = Self {
        serializer_main_link_power: true,
    };
    /// GSP-RM path per OQ-2: no explicit main-link power bracket.
    pub const GSP_RM: Self = Self {
        serializer_main_link_power: false,
    };
}

fn put_u32(out: &mut [u8], off: usize, v: u32) {
    if let Some(s) = out.get_mut(off..off.saturating_add(4)) {
        s.copy_from_slice(&v.to_le_bytes());
    }
}
fn put_u8(out: &mut [u8], off: usize, v: u8) {
    if let Some(s) = out.get_mut(off) {
        *s = v;
    }
}
fn get_u32(b: &[u8], off: usize) -> u32 {
    match b.get(off..off.saturating_add(4)) {
        Some(s) => match <[u8; 4]>::try_from(s) {
            Ok(a) => u32::from_le_bytes(a),
            Err(_) => 0,
        },
        _ => 0,
    }
}

/// `NV0073_CTRL_DFP_ASSIGN_SOR_FLAGS_AUDIO_DEFAULT` (`ctrl0073dfp.h:620`):
/// RM does not check audio capability. Used here because audio is disabled
/// for the first modeset; `_AUDIO_OPTIMAL` (1) would fail the call when no
/// audio-capable SOR exists.
pub const ASSIGN_SOR_AUDIO_DEFAULT: u32 = 0;
/// `NV0073_CTRL_DFP_SOR_TYPE_SINGLE` (`ctrl0073dfp.h:535`).
pub const SOR_TYPE_SINGLE: u32 = 1;
/// `NV0073_CTRL_DFP_SOR_TYPE_2H1OR_PRIMARY` (`ctrl0073dfp.h:536`).
pub const SOR_TYPE_PRIMARY: u32 = 2;
/// `NV0073_CTRL_DFP_FLAGS_SIGNAL_DISPLAYPORT` (`ctrl0073dfp.h:140`).
pub const DFP_SIGNAL_DP: u32 = 3;
/// `NV0073_CTRL_DP_MAIN_LINK_CTRL_POWER_STATE_POWERDOWN` (`ctrl0073dp.h:1056`).
pub const MAIN_LINK_POWER_DOWN: u32 = 0;
/// `NV0073_CTRL_DP_MAIN_LINK_CTRL_POWER_STATE_POWERUP` (`ctrl0073dp.h:1057`).
pub const MAIN_LINK_POWER_UP: u32 = 1;
/// `NV0073_CTRL_DP_AUDIO_MUTESTREAM_MUTE_ENABLE` (`ctrl0073dp.h:1104`).
pub const AUDIO_MUTE_ENABLE: u32 = 1;
/// `NV0073_CTRL_SPECIFIC_SET_MONITOR_POWER_OFF` (`ctrl0073specific.h:2332`).
pub const MONITOR_POWER_OFF: u32 = 0;
/// `NV0073_CTRL_SPECIFIC_SET_MONITOR_POWER_ON` (`ctrl0073specific.h:2333`).
pub const MONITOR_POWER_ON: u32 = 1;
/// DP_CTRL `cmd` bit 31 `DISABLE_LINK_CONFIG` (`ctrl0073dp.h:516-518`),
/// rollback only.
pub const DP_CMD_DISABLE_LINK_CONFIG: u32 = 1 << 31;
/// DP_CTRL `cmd` bit 7 `SET_ENHANCED_FRAMING` (`ctrl0073dp.h:475`).
pub const DP_CMD_SET_ENHANCED_FRAMING: u32 = 1 << 7;
/// DP_CTRL `cmd` bit 4 `SET_FORMAT_MODE` (`ctrl0073dp.h:462`); 0 = single
/// stream (MST off), 1 = multi-stream. First modeset is SST-only.
pub const DP_CMD_SET_FORMAT_MODE_MST: u32 = 1 << 4;
/// DP_CTRL `cmd` bit 5 `FAST_LINK_TRAINING` (`ctrl0073dp.h:463`).
pub const DP_CMD_FAST_LINK_TRAINING: u32 = 1 << 5;
/// DP_CTRL `cmd` bit 6 `NO_LINK_TRAINING` (`ctrl0073dp.h:466`).
pub const DP_CMD_NO_LINK_TRAINING: u32 = 1 << 6;
/// DP_CTRL `cmd` bit 9 `SKIP_HW_PROGRAMMING` (`ctrl0073dp.h:484`); DPLib
/// `bSkipLt` (e.g. after flush shutdown, `dp_connectorimpl.cpp:7504-7507`).
pub const DP_CMD_SKIP_HW_PROGRAMMING: u32 = 1 << 9;
/// DP_CTRL `cmd` bit 14 `FALLBACK_CONFIG` (`ctrl0073dp.h:505`); set on every
/// attempt after the first failure (`dp_evoadapter.cpp:1593`).
pub const DP_CMD_FALLBACK_CONFIG: u32 = 1 << 14;
/// DP_CTRL `cmd` bit 15 `ENABLE_FEC` (`ctrl0073dp.h:508`).
pub const DP_CMD_ENABLE_FEC: u32 = 1 << 15;
/// DP_CTRL `cmd` bit 2 `DISABLE_DOWNSPREAD` (`ctrl0073dp.h:459`).
pub const DP_CMD_DISABLE_DOWNSPREAD: u32 = 1 << 2;
/// DP_CTRL `cmd` bit 8 `USE_DOWNSPREAD_SETTING_FORCE` (`ctrl0073dp.h:478`).
pub const DP_CMD_USE_DOWNSPREAD_FORCE: u32 = 1 << 8;
/// Post-LT adjustment bounds (`displayport.h:881-882`): at most 6 adjust
/// requests, 200 ms total timer (`dp_connectorimpl.cpp:6995-7010`).
pub const POST_LT_ADJ_REQ_LIMIT: u32 = 6;
pub const POST_LT_ADJ_REQ_TIMER_MS: u32 = 200;
/// DP_CTRL `err` bit 4 `CLOCK_RECOVERY` (`ctrl0073dp.h:554`).
pub const DP_ERR_CLOCK_RECOVERY: u32 = 1 << 4;
/// DP_CTRL `err` bit 5 `CHANNEL_EQUALIZATION` (`ctrl0073dp.h:557`).
pub const DP_ERR_CHANNEL_EQUALIZATION: u32 = 1 << 5;
/// DP_CTRL `err` bit 7 `ENABLE_FEC` (`ctrl0073dp.h:563`).
pub const DP_ERR_ENABLE_FEC: u32 = 1 << 7;
/// DP_CTRL `err` bit 29 `LINK_STATUS_DISCONNECTED` (`ctrl0073dp.h:569`).
pub const DP_ERR_DISCONNECTED: u32 = 1 << 29;
/// DP_CTRL `err` bits 11:8 `CR_DONE_LANE` (`ctrl0073dp.h:566`).
pub const DP_ERR_CR_DONE_LANE_SHIFT: u32 = 8;
/// DP_CTRL `data` bit 18 `SET_ENHANCED_FRAMING_YES` (`ctrl0073dp.h:531`).
pub const DP_DATA_ENHANCED_FRAMING: u32 = 1 << 18;
/// OD_PACKET `transmitControl` ENABLE bit 0 (`ctrl0073specific.h:1782`).
pub const OD_TRANSMIT_ENABLE: u32 = 1;
/// OD_PACKET GCP AVMute packet payload length incl. 3-byte HDR
/// (`ctrl0073specific.h:1682`: "HDR + 7 bytes"). The HDR type byte value
/// itself is caller-supplied; see OQ-6.
pub const OD_GCP_PACKET_SIZE: u32 = 10;
/// OD_PACKET AVI infoframe payload length incl. HDR
/// (`ctrl0073specific.h:1684`: "HDR + 14 bytes").
pub const OD_AVI_PACKET_SIZE: u32 = 17;

/// `NV0073_CTRL_DFP_ASSIGN_SOR_PARAMS` (`ctrl0073dfp.h:608-619`), 80 B.
/// Offsets gcc-verified: sub 0, displayId 4, sorExcludeMask 8 (u8),
/// slaveDisplayId 12, forceSublinkConfig 16, bIs2Head1Or 20 (NvBool),
/// sorAssignList 24, sorAssignListWithTag 40, reservedSorMask 72 (u8),
/// flags 76. Mutating; output lists are RM-filled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DfpAssignSorParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub sor_exclude_mask: u8,
    pub slave_display_id: u32,
    pub force_sublink_config: u32,
    pub is_2head_1or: bool,
    pub flags: u32,
}

impl DfpAssignSorParams {
    pub const SIZE: usize = 80;
    pub const fn new(display_id: u32) -> Self {
        Self {
            subdevice: 0,
            display_id,
            sor_exclude_mask: 0,
            slave_display_id: 0,
            force_sublink_config: 0,
            is_2head_1or: false,
            flags: ASSIGN_SOR_AUDIO_DEFAULT,
        }
    }
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u8(out, 8, self.sor_exclude_mask);
        put_u32(out, 12, self.slave_display_id);
        put_u32(out, 16, self.force_sublink_config);
        put_u8(out, 20, u8::from(self.is_2head_1or));
        put_u32(out, 76, self.flags);
    }
    /// Assigned SOR display masks from `sorAssignList` (offset 24).
    pub fn assigned_masks(bytes: &[u8]) -> [u32; MAX_SORS] {
        let mut m = [0u32; MAX_SORS];
        let mut i = 0;
        while i < MAX_SORS {
            if let Some(slot) = m.get_mut(i) {
                *slot = get_u32(bytes, 24 + i * 4);
            }
            i += 1;
        }
        m
    }
    /// Tagged readback `(displayMask, sorType)` per SOR index from
    /// `sorAssignListWithTag` (offset 40, 8 B entries, `ctrl0073dfp.h:529-539`).
    pub fn tagged_assignments(bytes: &[u8]) -> [(u32, u32); MAX_SORS] {
        let mut out = [(0u32, 0u32); MAX_SORS];
        let mut i = 0;
        while i < MAX_SORS {
            if let Some(slot) = out.get_mut(i) {
                *slot = (get_u32(bytes, 40 + i * 8), get_u32(bytes, 40 + i * 8 + 4));
            }
            i += 1;
        }
        out
    }
    /// True iff any assigned mask carries `display_id`'s bit.
    pub fn covers_display(bytes: &[u8], display_id: u32) -> bool {
        if display_id == 0 {
            return false;
        }
        let mut i = 0;
        while i < MAX_SORS {
            if get_u32(bytes, 24 + i * 4) & display_id != 0 {
                return true;
            }
            i += 1;
        }
        false
    }
}

/// Why ASSIGN_SOR readback could not be turned into a route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AssignRouteError {
    /// No tagged entry carries this displayId bit.
    DisplayNotAssigned,
    /// A matching entry exists but is neither SINGLE nor PRIMARY.
    NoSingleOrPrimarySor,
}

/// SOR index assigned to `display_id` from the tagged ASSIGN_SOR readback
/// (X8 glue). Prefers a SINGLE SOR, else the 2H1OR PRIMARY entry.
pub fn assigned_sor_index(bytes: &[u8], display_id: u32) -> Result<u32, AssignRouteError> {
    if display_id == 0 {
        return Err(AssignRouteError::DisplayNotAssigned);
    }
    let tagged = DfpAssignSorParams::tagged_assignments(bytes);
    let mut primary: Option<u32> = None;
    for (i, &(mask, ty)) in tagged.iter().enumerate() {
        if mask & display_id == 0 {
            continue;
        }
        if ty == SOR_TYPE_SINGLE {
            return Ok(i as u32);
        }
        if ty == SOR_TYPE_PRIMARY && primary.is_none() {
            primary = Some(i as u32);
        }
    }
    match primary {
        Some(i) => Ok(i),
        None => {
            if tagged.iter().any(|&(m, _)| m & display_id != 0) {
                Err(AssignRouteError::NoSingleOrPrimarySor)
            } else {
                Err(AssignRouteError::DisplayNotAssigned)
            }
        }
    }
}

/// DP protocol for an assigned SOR's link, mirroring nouveau
/// (`dispnv50/disp.c`: `(link & 1) ? DP_A : DP_B`, link in {1,2}):
/// link 1 -> A, link 2 -> B.
pub fn dp_protocol_from_sor_link(link: u32) -> super::evo_method_stream::DpProtocol {
    use super::evo_method_stream::DpProtocol;
    if link & 1 != 0 {
        DpProtocol::A
    } else {
        DpProtocol::B
    }
}

/// `dpLink` field (0=A, 1=B, `ctrl0073dp.h:1438`) for CONFIG_STREAM.
pub const fn dp_link_b_from_sor_link(link: u32) -> bool {
    link & 1 == 0
}

/// X8 glue: turn an ASSIGN_SOR readback into `(route.sor, route.protocol)`
/// for `evo_method_stream::Route`. `sor_links[i]` is SOR i's DP link
/// (1 or 2) from the caller's OR readback (DCB/OR_GET_INFO); the SOR
/// index itself comes from the tagged readback.
pub fn route_sor_and_protocol(
    bytes: &[u8],
    display_id: u32,
    sor_links: &[u32; MAX_SORS],
) -> Result<(u8, super::evo_method_stream::DpProtocol), AssignRouteError> {
    let sor = assigned_sor_index(bytes, display_id)?;
    let link = match sor_links.get(sor as usize) {
        Some(l) => *l,
        None => return Err(AssignRouteError::DisplayNotAssigned),
    };
    Ok((sor as u8, dp_protocol_from_sor_link(link)))
}

/// `NVC670_ALLOCATION_PARAMETERS` (`class/clc670.h:36-40`), 12 B:
/// numHeads 0, numSors 4, numDsis 8. NOTE (X1): despite this struct
/// existing, open RM clients allocate the NVC670 root with empty params
/// (nouveau `nvkm_gsp_rm_alloc(..., 0, ...)`, `r535/disp.c:1428-1429`;
/// this repo's KMD passes `&[]`). Kept for layout reference only; the
/// planner emits `(0, 0)` for AllocNvc670Display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nvc670AllocParams {
    pub num_heads: u32,
    pub num_sors: u32,
    pub num_dsis: u32,
}

impl Nvc670AllocParams {
    pub const SIZE: usize = 12;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.num_heads);
        put_u32(out, 4, self.num_sors);
        put_u32(out, 8, self.num_dsis);
    }
}

/// `NV0073_CTRL_SPECIFIC_SET_OD_PACKET_PARAMS`
/// (`ctrl0073specific.h:1772-1780`), 60 B. Offsets gcc-verified: sub 0,
/// displayId 4, transmitControl 8, packetSize 12, targetHead 16,
/// bUsePsrHeadforSdp 20 (NvBool), aPacket 21 (tight, 36 B, tail-padded).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetOdPacketParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub transmit_control: u32,
    pub packet_size: u32,
    pub target_head: u32,
    pub packet: [u8; MAX_OD_PACKET],
}

impl SetOdPacketParams {
    pub const SIZE: usize = 60;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u32(out, 8, self.transmit_control);
        put_u32(out, 12, self.packet_size);
        put_u32(out, 16, self.target_head);
        // bUsePsrHeadforSdp = false (0) for the derived-head path.
        let n = self.packet_size.min(MAX_OD_PACKET as u32) as usize;
        if let (Some(dst), Some(src)) = (out.get_mut(21..21 + n), self.packet.get(..n)) {
            for (d, v) in dst.iter_mut().zip(src.iter()) {
                *d = *v;
            }
        }
    }
}

/// `NV0073_CTRL_DP_MAIN_LINK_CTRL_PARAMS` (`ctrl0073dp.h:1044-1048`), 12 B:
/// sub 0, displayId 4, ctrl 8.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpMainLinkCtrlParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub ctrl: u32,
}
impl DpMainLinkCtrlParams {
    pub const SIZE: usize = 12;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u32(out, 8, self.ctrl);
    }
}

/// `NV0073_CTRL_DP_SET_AUDIO_MUTESTREAM_PARAMS` (`ctrl0073dp.h:1098-1102`),
/// 12 B: sub 0, displayId 4, mute 8.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpSetAudioMuteParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub mute: u32,
}
impl DpSetAudioMuteParams {
    pub const SIZE: usize = 12;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u32(out, 8, self.mute);
    }
}

/// `NV0073_CTRL_DFP_SET_AUDIO_ENABLE_PARAMS` (`ctrl0073dfp.h:483-487`),
/// 12 B: sub 0, displayId 4, enable 8 (NvBool).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DfpSetAudioEnableParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub enable: bool,
}
impl DfpSetAudioEnableParams {
    pub const SIZE: usize = 12;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u8(out, 8, u8::from(self.enable));
    }
}

/// `NV0073_CTRL_SPECIFIC_SET_MONITOR_POWER_PARAMS`
/// (`ctrl0073specific.h:2325-2331`), 20 B: sub 0, displayId 4,
/// powerState 8, headIdx 12, bForceMonitorState 16 (NvBool).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetMonitorPowerParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub power_state: u32,
    pub head_idx: u32,
    pub force: bool,
}
impl SetMonitorPowerParams {
    pub const SIZE: usize = 20;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u32(out, 8, self.power_state);
        put_u32(out, 12, self.head_idx);
        put_u8(out, 16, u8::from(self.force));
    }
}

/// `NV0073_CTRL_SYSTEM_ARM_LIGHTWEIGHT_SUPERVISOR_PARAMS`
/// (`ctrl0073system.h:1629-1636`), 20 B: sub 0, displayId 4,
/// bArmLWSV 8 (NvBool), bVrrState 9 (NvBool), vActive 12, vfp 16.
/// Only the disarm encoding (`bArmLWSV=false`) is used for a full modeset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArmLightweightSupervisorParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub arm: bool,
    pub vrr_state: bool,
    pub v_active: u32,
    pub vfp: u32,
}
impl ArmLightweightSupervisorParams {
    pub const SIZE: usize = 20;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u8(out, 8, u8::from(self.arm));
        put_u8(out, 9, u8::from(self.vrr_state));
        put_u32(out, 12, self.v_active);
        put_u32(out, 16, self.vfp);
    }
}

/// `NV5070_CTRL_SET_SOR_FLUSH_MODE_PARAMS`
/// (`ctrl/ctrl5070/ctrl5070or.h:431-440`), 20 B: base.subdeviceIndex 0,
/// sorNumber 4, bEnable 8, bImmediate 9, headMask 12 (gcc-verified).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SetSorFlushModeParams {
    pub subdevice_index: u32,
    pub sor_number: u32,
    pub enable: bool,
    pub immediate: bool,
    pub head_mask: u32,
}
impl SetSorFlushModeParams {
    pub const SIZE: usize = 20;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice_index);
        put_u32(out, 4, self.sor_number);
        put_u8(out, 8, u8::from(self.enable));
        put_u8(out, 9, u8::from(self.immediate));
        put_u32(out, 12, self.head_mask);
    }
}

/// `NV0073_CTRL_DP_NOTIFY_LT_PARAMS` (`ctrl0073dp.h:3683-3687`), 12 B:
/// sub 0, displayId 4, bLTInProgress 8 (NvBool). Mutating: informs RM that
/// training is in progress (RM may e.g. enable audio/flush handling).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpNotifyLtParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub lt_in_progress: bool,
}
impl DpNotifyLtParams {
    pub const SIZE: usize = 12;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u8(out, 8, u8::from(self.lt_in_progress));
    }
}

/// `NV0073_CTRL_CMD_DP_CONFIGURE_FEC_PARAMS` (`ctrl0073dp.h:2300-2304`),
/// 12 B: sub 0, displayId 4, bEnableFec 8 (NvBool). GPU-side FEC switch after
/// LT; called by DPLib `configureFec` (`dp_evoadapter.cpp:2357`) following
/// the LT-to-FEC latency sleep when FEC was trained (`dp_connectorimpl.cpp:7358`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ConfigureFecParams {
    pub subdevice: u32,
    pub display_id: u32,
    pub enable: bool,
}
impl ConfigureFecParams {
    pub const SIZE: usize = 12;
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.display_id);
        put_u8(out, 8, u8::from(self.enable));
    }
}

/// `NV0073_CTRL_CMD_DP_CONFIG_STREAM_PARAMS` (`ctrl0073dp.h:1477-1505`),
/// 84 B (gcc-verified): sub@0 head@4 sorIndex@8 dpLink@12 (0=A, 1=B),
/// bEnableOverride@16, bMST@17, singleHeadMultistreamMode@20,
/// hBlankSym@24, vBlankSym@28, colorFormat@32, bEnableTwoHeadOneOr@36,
/// MST block@40 (slotStart40 slotEnd44 PBN48 Timeslice52 sendACT56
/// pipeline60 audioRight64), SST block@68 (enhancedFraming68 tuSize72
/// waterMark76 audioRight80). With `bEnableOverride=0` no other field
/// has effect (header doc) — the rollback undo encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DpConfigStreamParams {
    pub subdevice: u32,
    pub head: u32,
    pub sor_index: u32,
    pub dp_link_b: bool,
    pub enable_override: bool,
    pub multistream: bool,
    pub single_head_multistream_mode: u32,
    pub hblank_sym: u32,
    pub vblank_sym: u32,
    pub color_format: u32,
    pub enable_two_head_one_or: bool,
    // MST block (unused for SST).
    pub slot_start: u32,
    pub slot_end: u32,
    pub pbn: u32,
    pub timeslice: u32,
    pub send_act: bool,
    pub single_head_mst_pipeline: u32,
    pub audio_over_right_panel_mst: bool,
    // SST block.
    pub enhanced_framing: bool,
    pub tu_size: u32,
    pub watermark: u32,
    pub audio_over_right_panel_sst: bool,
}

impl DpConfigStreamParams {
    pub const SIZE: usize = 84;
    /// SST defaults mirroring nouveau `r535_dp_sst` (`r535/disp.c:444-470`):
    /// override on, MST off, tuSize=64, audio-over-right off. Watermark/
    /// blank symbols are caller timing values (0 = unset, OQ-12).
    pub const fn sst_default(head: u32, sor_index: u32, dp_link_b: bool) -> Self {
        Self {
            subdevice: 0,
            head,
            sor_index,
            dp_link_b,
            enable_override: true,
            multistream: false,
            single_head_multistream_mode: 0,
            hblank_sym: 0,
            vblank_sym: 0,
            color_format: 0,
            enable_two_head_one_or: false,
            slot_start: 0,
            slot_end: 0,
            pbn: 0,
            timeslice: 0,
            send_act: false,
            single_head_mst_pipeline: 0,
            audio_over_right_panel_mst: false,
            enhanced_framing: true,
            tu_size: 64,
            watermark: 0,
            audio_over_right_panel_sst: false,
        }
    }
    /// Fill watermark/blank symbols from the nouveau-ported calculator
    /// (`dp_stream_params`, G5-3d/Y6). Does not change the plan shape:
    /// `sst_default` still encodes zeroes until this is applied.
    pub fn apply_stream_params(&mut self, p: &super::dp_stream_params::DpStreamParams) {
        self.watermark = p.watermark;
        self.hblank_sym = p.h_blank_sym;
        self.vblank_sym = p.v_blank_sym;
        self.tu_size = p.tu_size;
    }
    pub fn encode(&self, out: &mut [u8; Self::SIZE]) {
        out.fill(0);
        put_u32(out, 0, self.subdevice);
        put_u32(out, 4, self.head);
        put_u32(out, 8, self.sor_index);
        put_u32(out, 12, u32::from(self.dp_link_b));
        put_u8(out, 16, u8::from(self.enable_override));
        put_u8(out, 17, u8::from(self.multistream));
        put_u32(out, 20, self.single_head_multistream_mode);
        put_u32(out, 24, self.hblank_sym);
        put_u32(out, 28, self.vblank_sym);
        put_u32(out, 32, self.color_format);
        put_u8(out, 36, u8::from(self.enable_two_head_one_or));
        put_u32(out, 40, self.slot_start);
        put_u32(out, 44, self.slot_end);
        put_u32(out, 48, self.pbn);
        put_u32(out, 52, self.timeslice);
        put_u8(out, 56, u8::from(self.send_act));
        put_u32(out, 60, self.single_head_mst_pipeline);
        put_u8(out, 64, u8::from(self.audio_over_right_panel_mst));
        put_u8(out, 68, u8::from(self.enhanced_framing));
        put_u32(out, 72, self.tu_size);
        put_u32(out, 76, self.watermark);
        put_u8(out, 80, u8::from(self.audio_over_right_panel_sst));
    }
}

/// Encode one native-AUX write of a single byte (DPCD sink power), via the
/// abi `DpAuxchCtrl` codec: cmd = AUX-read/write bits, size 0-based
/// (`dp_evoadapter.cpp:1038-1110` — size = requested-1).
pub fn encode_aux_write_u8(display_id: u32, addr: u32, value: u8, out: &mut [u8; 48]) {
    use nv_win_abi::Wire as _;
    let mut data = [0u8; nv_win_abi::rm_display_ctrl::NV0073_CTRL_DP_AUXCH_MAX_DATA_SIZE];
    data[0] = value;
    let c = nv_win_abi::rm_display_ctrl::DpAuxchCtrl {
        subdevice: 0,
        display_id,
        addr_only: false,
        cmd: nv_win_abi::rm_display_ctrl::NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX
            | nv_win_abi::rm_display_ctrl::NV0073_CTRL_DP_AUXCH_CMD_REQ_WRITE,
        addr: addr & nv_win_abi::rm_display_ctrl::NV0073_CTRL_DP_AUXCH_ADDR_MASK,
        data,
        size: 0,
        reply: 0,
        retry_ms: 0,
    };
    let _ = c.encode(out);
}

/// Build the DP_CTRL `cmd`/`data` words for SST training, mirroring
/// `nvkms-evo.c:9458-9476`: SET_LANE_COUNT | SET_LINK_BW |
/// SET_ENHANCED_FRAMING, FORMAT_MODE single-stream (MST bit clear),
/// data = linkBW<<8 | laneCount | target=sink(0) | enhanced-framing data
/// bit. Returns `Err(BadDpCtrlWord)` for lane counts outside {1,2,4,8} or
/// a zero link-BW code (DPCD codes: 0x06/0x0a/0x14/0x1e per
/// `ctrl0073dp.h:519-524`; the full DP2 set is the caller's `link_bw`).
pub fn dp_ctrl_train_words(lane_count: u32, link_bw: u32) -> Result<(u32, u32), PlanError> {
    match lane_count {
        1 | 2 | 4 | 8 => {}
        _ => return Err(PlanError::BadDpCtrlWord),
    }
    if link_bw == 0 {
        return Err(PlanError::BadDpCtrlWord);
    }
    let cmd = nv_win_abi::rm_display_ctrl::NV0073_CTRL_DP_CMD_SET_LANE_COUNT
        | nv_win_abi::rm_display_ctrl::NV0073_CTRL_DP_CMD_SET_LINK_BW
        | DP_CMD_SET_ENHANCED_FRAMING;
    let data = (link_bw << 8) | lane_count | DP_DATA_ENHANCED_FRAMING;
    Ok((cmd, data))
}

/// Full DP_CTRL words mirroring `EvoMainLink::train` cmd assembly
/// (`dp_evoadapter.cpp:1385-1410`): base SST words plus FAST/NO flag,
/// FEC enable bit, and FALLBACK bit on fallback attempts. Downspread
/// force bits are leave-default here (sink/GPU support-dependent, OQ-9).
pub fn dp_ctrl_words_full(
    lane_count: u32,
    link_bw: u32,
    train_type: TrainType,
    fec_requested: bool,
    is_fallback: bool,
) -> Result<(u32, u32), PlanError> {
    dp_ctrl_words_full_ds(
        lane_count,
        link_bw,
        train_type,
        fec_requested,
        is_fallback,
        false,
    )
}

/// Full words with downspread control (OQ-9): when the GPU/sink does not
/// support downspread, the sink disables it, or the regkey forces it,
/// DPLib sets USE_DOWNSPREAD_SETTING=FORCE (bit 8) + DISABLE_DOWNSPREAD
/// (bit 2) (`dp_evoadapter.cpp:1422-1427`).
pub fn dp_ctrl_words_full_ds(
    lane_count: u32,
    link_bw: u32,
    train_type: TrainType,
    fec_requested: bool,
    is_fallback: bool,
    force_disable_downspread: bool,
) -> Result<(u32, u32), PlanError> {
    let (mut cmd, data) = dp_ctrl_train_words(lane_count, link_bw)?;
    match train_type {
        TrainType::Normal => {}
        TrainType::Fast => cmd |= DP_CMD_FAST_LINK_TRAINING,
        TrainType::NoTraining => cmd |= DP_CMD_NO_LINK_TRAINING,
    }
    if fec_requested {
        cmd |= DP_CMD_ENABLE_FEC;
    }
    if is_fallback {
        cmd |= DP_CMD_FALLBACK_CONFIG;
    }
    if force_disable_downspread {
        cmd |= DP_CMD_USE_DOWNSPREAD_FORCE | DP_CMD_DISABLE_DOWNSPREAD;
    }
    Ok((cmd, data))
}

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

/// DP_CTRL `err` word is clean iff no error bit is set (`ctrl0073dp.h:545-575`:
/// bits 0,1,2,4,5,6,7,29,30,31 are errors; done-lane fields are status).
pub const fn dp_ctrl_err_clean(err: u32) -> bool {
    // Error bits 0,1,2,4,5,6,7 (0xF7) and 29,30,31 (0xE000_0000); bit 3 is
    // unused and bits 8..16 are done-lane status fields.
    err & 0xe000_00f7 == 0
}

/// Retry decision after a DP_CTRL attempt: retry only while attempts
/// remain and the error is not a hard invalid-parameter (bit 30).
pub const fn dp_ctrl_should_retry(err: u32, attempt: u32) -> bool {
    if dp_ctrl_err_clean(err) {
        return false;
    }
    if err & (1 << 30) != 0 {
        return false;
    }
    attempt + 1 < MAX_DP_CTRL_ATTEMPTS
}

/// Final outcome of a training loop. Mirrors the DPLib rule **[A]**
/// (`dp_evoadapter.cpp:1689-1699`): success is the control-call *status*,
/// not the `err` word — `err != 0` on success is diagnostic only, except
/// the FEC error bit, which clears `bEnableFEC` in the returned config.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrainOutcome {
    Trained,
    TrainedFecDisabled,
    Failed,
}

/// Classify one DP_CTRL attempt result the DPLib way.
pub const fn classify_train_outcome(
    status_success: bool,
    err: u32,
    fec_requested: bool,
) -> TrainOutcome {
    if !status_success {
        return TrainOutcome::Failed;
    }
    if fec_requested && err & DP_ERR_ENABLE_FEC != 0 {
        return TrainOutcome::TrainedFecDisabled;
    }
    TrainOutcome::Trained
}

/// What the trainer does next after an attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrainNext {
    /// Same config again after `delay_ms` (RM `retryTimeMs`; KMD sleeps).
    RetrySame {
        delay_ms: u32,
    },
    /// Next attempt uses the fallback config (FALLBACK_CONFIG bit set).
    FallbackAttempt,
    Done(TrainOutcome),
}

/// DPLib `EvoMainLink::train` loop state (`dp_evoadapter.cpp:1356-1675`).
/// `link_bw`/`lanes` mutate only via [`advance_train`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrainState {
    pub lanes: u32,
    pub link_bw: u32,
    pub orig_link_bw: u32,
    pub train_type: TrainType,
    pub fec_requested: bool,
    /// Total attempts issued (fallback attempts included).
    pub attempt: u32,
    /// Calls made for the current config (reset on fallback; cap 3).
    pub retries: u32,
    pub cr_rbr_fallback_count: u32,
}

impl TrainState {
    pub const fn new(lanes: u32, link_bw: u32, train_type: TrainType, fec_requested: bool) -> Self {
        Self {
            lanes,
            link_bw,
            orig_link_bw: link_bw,
            train_type,
            fec_requested,
            attempt: 0,
            retries: 0,
            cr_rbr_fallback_count: 0,
        }
    }
    /// (cmd, data) for the current attempt; FALLBACK bit set after attempt 0.
    pub fn attempt_words(&self) -> Result<(u32, u32), PlanError> {
        dp_ctrl_words_full(
            self.lanes,
            self.link_bw,
            self.train_type,
            self.fec_requested,
            self.attempt > 0,
        )
    }
    pub const fn lane_count(&self) -> u32 {
        self.lanes
    }
    pub const fn link_bw_code(&self) -> u32 {
        self.link_bw
    }
}

const fn lower_rate_code(link_bw: u32) -> Option<u32> {
    // DP1 DPCD ladder descending (`ctrl0073dp.h:519-524`); DP2 128b/132b
    // codes are outside this ladder (OQ-10).
    match link_bw {
        0x1e => Some(0x14),
        0x14 => Some(0x0a),
        0x0a => Some(0x06),
        _ => None,
    }
}

const fn valid_lane_floor(mut lanes: u32) -> u32 {
    // DPLib: decrement until valid lane count (`dp_evoadapter.cpp:1622-1625`).
    while lanes != 0 && lanes != 1 && lanes != 2 && lanes != 4 && lanes != 8 {
        lanes -= 1;
    }
    lanes
}

/// `lowerConfig(false)`: rate down if possible, else lanes/2; false at 0
/// (`dp_linkconfig.cpp:36-73`).
fn lower_config_rate_first(st: &mut TrainState) -> bool {
    if let Some(r) = lower_rate_code(st.link_bw) {
        st.link_bw = r;
    } else {
        st.lanes /= 2;
    }
    st.lanes != 0
}

/// `lowerConfig(true)`: lanes/2 (1 lane wraps to 4 at the lower rate);
/// false when lanes reach 0.
fn lower_config_lanes_first(st: &mut TrainState) -> bool {
    if st.lanes == 1 {
        if let Some(r) = lower_rate_code(st.link_bw) {
            st.lanes = 4;
            st.link_bw = r;
        } else {
            st.lanes = 0;
        }
    } else {
        st.lanes /= 2;
    }
    st.lanes != 0
}

/// Advance the training loop after one DP_CTRL attempt, exactly per
/// `dp_evoadapter.cpp:1510-1675`: success ends (status rules); failure
/// retries the same config while RM asks (`retryTimeMs > 0`, < 3 calls),
/// then falls back — CR failure lowers rate (at RBR, lanes from
/// CR_DONE_LANE at the original rate, ≤3 rounds), EQ failure lowers
/// lanes (rate instead when no lane passed CR); disconnected or
/// no-fallback policy stops immediately.
pub fn advance_train(
    st: &mut TrainState,
    status_success: bool,
    retry_ms: u32,
    err: u32,
    allow_fallback: bool,
) -> TrainNext {
    st.attempt = st.attempt.saturating_add(1);
    st.retries = st.retries.saturating_add(1);
    if status_success {
        let o = classify_train_outcome(true, err, st.fec_requested);
        if o == TrainOutcome::TrainedFecDisabled {
            st.fec_requested = false;
        }
        return TrainNext::Done(o);
    }
    if retry_ms > 0 && st.retries < MAX_DP_CTRL_ATTEMPTS {
        return TrainNext::RetrySame { delay_ms: retry_ms };
    }
    if !allow_fallback || err & DP_ERR_DISCONNECTED != 0 {
        return TrainNext::Done(TrainOutcome::Failed);
    }
    let cr_done = (err >> DP_ERR_CR_DONE_LANE_SHIFT) & 0xf;
    let mut fell_back = false;
    if err & DP_ERR_CLOCK_RECOVERY != 0 {
        if st.link_bw != 0x06 {
            fell_back = lower_config_rate_first(st);
        } else {
            // At RBR: lanes = CR_DONE_LANE↓, else half the lanes, rate restored.
            let mut lanes = valid_lane_floor(cr_done);
            if lanes == 0 {
                lanes = valid_lane_floor(st.lanes / 2);
            }
            if lanes == 0 {
                return TrainNext::Done(TrainOutcome::Failed);
            }
            st.lanes = lanes;
            st.link_bw = st.orig_link_bw;
            st.cr_rbr_fallback_count = st.cr_rbr_fallback_count.saturating_add(1);
            fell_back = st.cr_rbr_fallback_count < MAX_RBR_FALLBACK_TRIES;
            if !fell_back {
                return TrainNext::Done(TrainOutcome::Failed);
            }
        }
    }
    if err & DP_ERR_CHANNEL_EQUALIZATION != 0 {
        if cr_done == 0 {
            fell_back = st.link_bw != 0x06 && lower_config_rate_first(st);
        } else {
            fell_back = lower_config_lanes_first(st);
        }
    }
    if !fell_back {
        return TrainNext::Done(TrainOutcome::Failed);
    }
    // FLT/NLT failure retries as NORMAL training (`dp_connectorimpl.cpp:7296`).
    st.train_type = TrainType::Normal;
    st.retries = 0;
    TrainNext::FallbackAttempt
}

/// Packet-size guard for OD_PACKET steps (header or explicit size).
pub const fn od_packet_size_ok(packet_size: u32) -> bool {
    packet_size != 0 && packet_size as usize <= MAX_OD_PACKET
}

#[cfg(test)]
mod tests {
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
        // RM-style output: mask @27? no: sorAssignList[1] @28.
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
        let (cmd, _) =
            dp_ctrl_words_full_ds(4, 0x1e, TrainType::Normal, false, false, true).unwrap();
        assert_ne!(cmd & DP_CMD_USE_DOWNSPREAD_FORCE, 0);
        assert_ne!(cmd & DP_CMD_DISABLE_DOWNSPREAD, 0);
        let (cmd2, _) =
            dp_ctrl_words_full_ds(4, 0x1e, TrainType::Normal, false, false, false).unwrap();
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
}
