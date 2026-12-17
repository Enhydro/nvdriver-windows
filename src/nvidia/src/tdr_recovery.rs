//! Pure TDR-recovery decisions shared by the WDDM kernel seats
//! (`docs/TDR_RECOVERY_KERNEL_SPEC.md` R1-R7): the fence-window clamp
//! and honest-failure verdict behind `DxgkDdiResetEngine` (R4), the
//! `TdrRst`/`TdrPlan` log record encoding (R1), the ordered
//! `ResetFromTimeout`/`RestartFromTimeout` drain/restart plans (R2),
//! the TDR-aware `QueryEngineStatus` decision (R3), the bounded
//! `CollectDbgInfo` payload and clamping decision (R5), the
//! mandatory-success `PreemptCommand` decision, the GSP/FLR exclusion
//! (`TdrReset`/`TdrRestart` never FLR; GA104 GSP-RM reset is a
//! log-only/no-op), and the fail-closed `SupportPerEngineTDR`
//! advertising gate (R7).
//!
//! Every function here is total, allocation-free and side-effect-free.
//! The KMD executes the returned decision/plan; no hardware or OS call
//! is made here. Offline-tested only (`[V]`); kernel wiring is
//! verified separately.

use crate::fence_tracker::is_stale;
use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::power_lifecycle_model::{self, LifecycleEvent, LifecycleState};
use nv_win_abi::wddm_args::ENGINESTATUS_RESPONSIVE;

/// Semantic DDI result; the KMD maps it onto `NTSTATUS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TdrDdiOutcome {
    Success,
    Unsuccessful,
    InvalidParameter,
}

/// Clamps a candidate `LastAbortedFenceId` into the serial fence
/// window `[last_notified, last_submitted]` (RFC 1982 order, as in
/// `fence_tracker`): a candidate at or before last-notified returns
/// last-notified (never a stale `0` once any fence completed), a
/// candidate ahead of last-submitted returns last-submitted, and an
/// in-window candidate passes through. This is the range the OS
/// validates after `DxgkDdiResetEngine`; out-of-range is bugcheck
/// `0x119` parameter `0xA` [D].
pub const fn clamp_last_aborted_fence(
    candidate: u32,
    last_notified: u32,
    last_submitted: u32,
) -> u32 {
    if is_stale(last_notified, candidate) {
        last_notified
    } else if !is_stale(last_submitted, candidate) {
        last_submitted
    } else {
        candidate
    }
}

/// Verdict for `DxgkDdiResetEngine`: reset the engine and report the
/// clamped aborted fence, or fail honestly so the OS promotes to an
/// adapter-wide reset [D]. Failure cases: the hardware executor is
/// absent (returning `LastAbortedFenceId = 0` then would be below
/// last-completed once any fence ever completed) or the node ordinal
/// is outside the tracked fence table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetEngineVerdict {
    /// Caller returns failure; OS performs the adapter-wide reset.
    Fail,
    /// Caller returns success with this `LastAbortedFenceId`.
    Reset { last_aborted: u32 },
}

/// Pure `DxgkDdiResetEngine` decision (R4).
pub const fn reset_engine_verdict(
    hw_exec_present: bool,
    node_in_range: bool,
    candidate: u32,
    last_notified: u32,
    last_submitted: u32,
) -> ResetEngineVerdict {
    if !hw_exec_present || !node_in_range {
        ResetEngineVerdict::Fail
    } else {
        ResetEngineVerdict::Reset {
            last_aborted: clamp_last_aborted_fence(candidate, last_notified, last_submitted),
        }
    }
}

/// Packs the pre-clamp fence window into one klog field:
/// `last_submitted` in the high dword, `last_notified` in the low
/// dword, so a would-be `0x119`/`0xA` violation is visible in the
/// `ResetEng` record before it happens (spec §6.2).
pub const fn pack_fence_window(last_notified: u32, last_submitted: u32) -> u64 {
    ((last_submitted as u64) << 32) | last_notified as u64
}

/// `TdrRst` klog fields for `DxgkDdiResetFromTimeout` (R1, spec
/// §6.2): every field carried the old all-zero record before; now
/// `a` = last `CollectDbgInfo` reason, `b` = flips retired by the
/// TDR drain, `c` = adapter reset sequence number (1-based), `d` =
/// watchdog TDR-reset count captured before this reset increments
/// it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TdrResetRecord {
    pub collect_reason: u64,
    pub flip_retired: u64,
    pub reset_seq: u64,
    pub watchdog_count_before: u64,
}

impl TdrResetRecord {
    pub const fn fields(self) -> (u64, u64, u64, u64) {
        (
            self.collect_reason,
            self.flip_retired,
            self.reset_seq,
            self.watchdog_count_before,
        )
    }
}

// ---------------------------------------------------------------------------
// R3: QueryEngineStatus
// ---------------------------------------------------------------------------

/// `DxgkDdiQueryEngineStatus` decision (`[D]` "should always succeed").
/// Responsiveness is the static `submit_model` node-table membership,
/// except that while `present_gate` lifecycle is `TdrResetting` the
/// node is reported not-responsive (R3). `engine_ordinal_valid`
/// reports the single-engine-per-node table's verifiable ordinal
/// (only 0); unknown/nonzero ordinals are logged as invalid without
/// changing the node-level status word (fail-closed observability).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QueryEngineStatusDecision {
    pub engine_status: u32,
    pub responsive: bool,
    pub tdr_resetting: bool,
    pub engine_ordinal_valid: bool,
}

/// One `AMPERE_WDDM_NODES` entry carries one hardware engine, so engine
/// ordinal 0 is the only verifiable ordinal; nonzero is unproven.
pub const fn engine_ordinal_valid(node_in_table: bool, engine_ordinal: u32) -> bool {
    node_in_table && engine_ordinal == 0
}

pub const fn query_engine_status_decision(
    node_in_table: bool,
    lifecycle: LifecycleState,
    engine_ordinal: u32,
) -> QueryEngineStatusDecision {
    let tdr_resetting = matches!(lifecycle, LifecycleState::TdrResetting);
    let responsive = node_in_table && !tdr_resetting;
    QueryEngineStatusDecision {
        engine_status: if responsive {
            ENGINESTATUS_RESPONSIVE
        } else {
            0
        },
        responsive,
        tdr_resetting,
        engine_ordinal_valid: engine_ordinal_valid(node_in_table, engine_ordinal),
    }
}

// ---------------------------------------------------------------------------
// R2 / §4: normative reset and restart drain order, GSP/FLR exclusion
// ---------------------------------------------------------------------------

/// Which TDR path the decision models.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TdrResetScope {
    AdapterWide,
    PerEngine,
}

/// Fence disposition at §4 step 6 (`[D]`): adapter-wide advances
/// completed to submitted on all nodes; per-engine clamps the
/// reported aborted fence into the node's fence window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TdrFenceDisposition {
    AdvanceToSubmittedAdapterWide,
    ClampAbortedFence,
}

/// GSP-RM reset action (spec §5). `ResetGspRm` has no GA104
/// executor: on non-GSP-RM architectures it is log-only/no-op. On
/// GSP-RM architectures it requires the gated open GSP-RM RPC
/// sequence; until wired the decision fails closed. FLR is never a
/// TDR mechanism.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TdrGspResetAction {
    LogOnlyNoOp,
    GspRmRpc,
    FailClosedUnwired,
}

/// FLR is a PnP device reset, not a TDR engine/adapter reset; no TDR
/// path may ever call `try_function_level_reset` (spec §5).
pub const fn tdr_may_use_flr() -> bool {
    false
}

/// Pure GSP-RM TDR action for an architecture (spec §5).
pub const fn tdr_gsp_reset_action(arch: ArchFamily, gsp_rpc_wired: bool) -> TdrGspResetAction {
    if !arch.requires_gsp() {
        TdrGspResetAction::LogOnlyNoOp
    } else if gsp_rpc_wired {
        TdrGspResetAction::GspRmRpc
    } else {
        TdrGspResetAction::FailClosedUnwired
    }
}

/// Lifecycle transition decision matching `present_gate::note_tdr`:
/// success advances the lifecycle; failure keeps the current state
/// (the KMD logs `0xFFFF, 0`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TdrLifecycleOutcome {
    pub ok: bool,
    pub from: LifecycleState,
    pub to: LifecycleState,
    pub plan_len: u64,
}

pub fn tdr_lifecycle_transition(state: LifecycleState, reset: bool) -> TdrLifecycleOutcome {
    let event = if reset {
        LifecycleEvent::TdrReset
    } else {
        LifecycleEvent::TdrRestart
    };
    match power_lifecycle_model::transition(state, event) {
        Ok((to, plan)) => TdrLifecycleOutcome {
            ok: true,
            from: state,
            to,
            plan_len: plan.len as u64,
        },
        Err(_) => TdrLifecycleOutcome {
            ok: false,
            from: state,
            to: state,
            plan_len: 0,
        },
    }
}

/// §4 normative adapter/per-engine reset order (13 steps). The
/// hardware execution of the quiesce block (steps 5 sub-steps) is
/// OPEN O7; the model emits the required order, and
/// [`TDR_QUIESCE_HW_WIRED`] stays false until that spec lands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TdrResetOrderStep {
    /// §4 step 1: `present_gate.note_tdr(true)` (permits cleared,
    /// epoch advanced, lifecycle -> `TdrResetting`) BEFORE any
    /// completion is synthesized.
    LifecycleFlipFirst,
    /// §4 step 2: CRTC_VSYNC EN clear, unconditional (de-init/K3).
    ClearCrtcVsyncEnable,
    /// §4 step 3: flip-chain `drain(TdrReset)` exactly-once while
    /// buffers are still owned.
    DrainFlipChain,
    /// §4 step 4: notifier unbind/readiness clear (inside
    /// `tdr_reset` via `clear_readiness(..., true)`).
    UnbindNotifier,
    /// §4 step 5a: runlist doorbell off.
    DisableRunlistDoorbell,
    /// §4 step 5b: stop channel.
    StopChannel,
    /// §4 step 5c: preempt runlist.
    PreemptRunlist,
    /// §4 step 5d: reset engine (node scope).
    ResetEngine,
    /// §4 step 6: fence disposition (`[D]`).
    FenceDisposition,
    /// §4 step 7: `wddm_state.reset_from_timeout` in the same lock
    /// hold as steps 1-4 (watchdog begin + clear pending fences).
    CoreStateFlip,
    /// §4 step 8a: reinit channel rings.
    ReinitializeChannelRings,
    /// §4 step 8b: restore head state.
    RestoreHeadState,
    /// §4 step 8c: mark restart ready.
    MarkRestartReady,
}

pub const TDR_RESET_ORDER_LEN: usize = 13;

/// The normative §4 order, index 0..13.
pub const TDR_RESET_ORDER: [TdrResetOrderStep; TDR_RESET_ORDER_LEN] = [
    TdrResetOrderStep::LifecycleFlipFirst,
    TdrResetOrderStep::ClearCrtcVsyncEnable,
    TdrResetOrderStep::DrainFlipChain,
    TdrResetOrderStep::UnbindNotifier,
    TdrResetOrderStep::DisableRunlistDoorbell,
    TdrResetOrderStep::StopChannel,
    TdrResetOrderStep::PreemptRunlist,
    TdrResetOrderStep::ResetEngine,
    TdrResetOrderStep::FenceDisposition,
    TdrResetOrderStep::CoreStateFlip,
    TdrResetOrderStep::ReinitializeChannelRings,
    TdrResetOrderStep::RestoreHeadState,
    TdrResetOrderStep::MarkRestartReady,
];

/// OPEN O7: hardware quiesce sequence is not wired; model/log only.
pub const TDR_QUIESCE_HW_WIRED: bool = false;

/// Complete reset-order decision for an adapter-wide or per-engine
/// reset, including the GSP/FLR exclusion result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TdrResetOrderDecision {
    pub steps: [TdrResetOrderStep; TDR_RESET_ORDER_LEN],
    pub len: usize,
    pub scope: TdrResetScope,
    pub fence_disposition: TdrFenceDisposition,
    pub gsp_action: TdrGspResetAction,
    pub flr_forbidden: bool,
    pub quiesce_hw_wired: bool,
}

pub const fn tdr_reset_order_decision(
    scope: TdrResetScope,
    arch: ArchFamily,
    gsp_rpc_wired: bool,
) -> TdrResetOrderDecision {
    let fence_disposition = match scope {
        TdrResetScope::AdapterWide => TdrFenceDisposition::AdvanceToSubmittedAdapterWide,
        TdrResetScope::PerEngine => TdrFenceDisposition::ClampAbortedFence,
    };
    TdrResetOrderDecision {
        steps: TDR_RESET_ORDER,
        len: TDR_RESET_ORDER_LEN,
        scope,
        fence_disposition,
        gsp_action: tdr_gsp_reset_action(arch, gsp_rpc_wired),
        flr_forbidden: !tdr_may_use_flr(),
        quiesce_hw_wired: TDR_QUIESCE_HW_WIRED,
    }
}

/// Pure `DxgkDdiResetFromTimeout` decision: status, lifecycle flip
/// (first) and the ordered drain plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResetFromTimeoutDecision {
    pub outcome: TdrDdiOutcome,
    pub lifecycle: TdrLifecycleOutcome,
    pub order: TdrResetOrderDecision,
}

pub fn reset_from_timeout_decision(
    args_present: bool,
    lifecycle: LifecycleState,
    scope: TdrResetScope,
    arch: ArchFamily,
    gsp_rpc_wired: bool,
) -> ResetFromTimeoutDecision {
    ResetFromTimeoutDecision {
        outcome: if args_present {
            TdrDdiOutcome::Success
        } else {
            TdrDdiOutcome::InvalidParameter
        },
        lifecycle: tdr_lifecycle_transition(lifecycle, true),
        order: tdr_reset_order_decision(scope, arch, gsp_rpc_wired),
    }
}

/// §4 restart order: lifecycle flip first, then proof-chain re-arm,
/// then flip-chain reopen, then core state restart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TdrRestartOrderStep {
    LifecycleFlipRestart,
    RearmProofChain,
    RearmFlipChain,
    CoreStateRestart,
}

pub const TDR_RESTART_ORDER_LEN: usize = 4;
pub const TDR_RESTART_ORDER: [TdrRestartOrderStep; TDR_RESTART_ORDER_LEN] = [
    TdrRestartOrderStep::LifecycleFlipRestart,
    TdrRestartOrderStep::RearmProofChain,
    TdrRestartOrderStep::RearmFlipChain,
    TdrRestartOrderStep::CoreStateRestart,
];

/// Pure `DxgkDdiRestartFromTimeout` decision: the non-null path must
/// return success; the `restart_after_tdr` code is carried into
/// `TdrPlan.d` (R1) rather than discarded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestartFromTimeoutDecision {
    pub outcome: TdrDdiOutcome,
    pub lifecycle: TdrLifecycleOutcome,
    pub order: [TdrRestartOrderStep; TDR_RESTART_ORDER_LEN],
    pub chain_restart_code: u64,
    pub must_return_success: bool,
}

pub fn restart_from_timeout_decision(
    args_present: bool,
    lifecycle: LifecycleState,
    chain_restart_code: u64,
) -> RestartFromTimeoutDecision {
    RestartFromTimeoutDecision {
        outcome: if args_present {
            TdrDdiOutcome::Success
        } else {
            TdrDdiOutcome::InvalidParameter
        },
        lifecycle: tdr_lifecycle_transition(lifecycle, false),
        order: TDR_RESTART_ORDER,
        chain_restart_code,
        must_return_success: true,
    }
}

/// Combined per-engine reset decision (R4 verdict + per-engine order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResetEngineDecision {
    pub verdict: ResetEngineVerdict,
    pub order: TdrResetOrderDecision,
}

pub fn reset_engine_decision(
    hw_exec_present: bool,
    node_in_range: bool,
    candidate: u32,
    last_notified: u32,
    last_submitted: u32,
    arch: ArchFamily,
    gsp_rpc_wired: bool,
) -> ResetEngineDecision {
    ResetEngineDecision {
        verdict: reset_engine_verdict(
            hw_exec_present,
            node_in_range,
            candidate,
            last_notified,
            last_submitted,
        ),
        order: tdr_reset_order_decision(TdrResetScope::PerEngine, arch, gsp_rpc_wired),
    }
}

// ---------------------------------------------------------------------------
// R5: CollectDbgInfo bounded 32-byte payload and verdicts
// ---------------------------------------------------------------------------

/// Fixed payload bound (`[D]` no system maximum; spec §2.7/§6.2).
pub const DBGINFO_PAYLOAD_LEN: usize = 32;
/// Existing record magic (`NVDBG101` big-endian label).
pub const DBGINFO_MAGIC: u64 = 0x4E56_4442_4731_3031;

/// Byte offsets of the 32-byte payload: magic u64, then six u32
/// fields (reason, reset count, RC triggers, node-0 completed /
/// notified / submitted fence triple).
pub const DBGINFO_OFF_MAGIC: usize = 0;
pub const DBGINFO_OFF_REASON: usize = 8;
pub const DBGINFO_OFF_RESET_COUNT: usize = 12;
pub const DBGINFO_OFF_RC_TRIGGERS: usize = 16;
pub const DBGINFO_OFF_COMPLETED: usize = 20;
pub const DBGINFO_OFF_NOTIFIED: usize = 24;
pub const DBGINFO_OFF_SUBMITTED: usize = 28;

/// Lock-free mirror snapshot encoded into `CollectDbgInfo` (R5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct TdrDbgInfoRecord {
    pub reason: u32,
    pub reset_count: u32,
    pub rc_triggers: u32,
    pub node0_last_completed: u32,
    pub node0_last_notified: u32,
    pub node0_last_submitted: u32,
}

impl TdrDbgInfoRecord {
    pub const fn empty() -> Self {
        Self {
            reason: 0,
            reset_count: 0,
            rc_triggers: 0,
            node0_last_completed: 0,
            node0_last_notified: 0,
            node0_last_submitted: 0,
        }
    }
}

/// `DxgkDdiCollectDbgInfo` verdict: null args return
/// `Unsuccessful` (a Learn-documented return; the old
/// `INVALID_PARAMETER` was not in the documented set), otherwise
/// success with the clamped byte count.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectDbgInfoVerdict {
    Success { written: u32 },
    Unsuccessful,
}

pub const fn collect_dbg_info_decision(
    args_present: bool,
    buffer_present: bool,
    buffer_size: u64,
) -> CollectDbgInfoVerdict {
    if !args_present {
        return CollectDbgInfoVerdict::Unsuccessful;
    }
    let written = if buffer_present {
        if buffer_size > DBGINFO_PAYLOAD_LEN as u64 {
            DBGINFO_PAYLOAD_LEN as u32
        } else {
            buffer_size as u32
        }
    } else {
        0
    };
    CollectDbgInfoVerdict::Success { written }
}

/// Encodes the 32-byte little-endian payload into `out` (exact size;
/// no partial encoding).
pub fn encode_collect_dbg_info_payload(
    record: TdrDbgInfoRecord,
    out: &mut [u8; DBGINFO_PAYLOAD_LEN],
) {
    out[DBGINFO_OFF_MAGIC..DBGINFO_OFF_REASON].copy_from_slice(&DBGINFO_MAGIC.to_le_bytes());
    out[DBGINFO_OFF_REASON..DBGINFO_OFF_RESET_COUNT].copy_from_slice(&record.reason.to_le_bytes());
    out[DBGINFO_OFF_RESET_COUNT..DBGINFO_OFF_RC_TRIGGERS]
        .copy_from_slice(&record.reset_count.to_le_bytes());
    out[DBGINFO_OFF_RC_TRIGGERS..DBGINFO_OFF_COMPLETED]
        .copy_from_slice(&record.rc_triggers.to_le_bytes());
    out[DBGINFO_OFF_COMPLETED..DBGINFO_OFF_NOTIFIED]
        .copy_from_slice(&record.node0_last_completed.to_le_bytes());
    out[DBGINFO_OFF_NOTIFIED..DBGINFO_OFF_SUBMITTED]
        .copy_from_slice(&record.node0_last_notified.to_le_bytes());
    out[DBGINFO_OFF_SUBMITTED..DBGINFO_PAYLOAD_LEN]
        .copy_from_slice(&record.node0_last_submitted.to_le_bytes());
}

// ---------------------------------------------------------------------------
// PreemptCommand (mandatory success) and R7 advertise gate
// ---------------------------------------------------------------------------

/// `DxgkDdiPreemptCommand` action shape (§1.4). Success is mandatory
/// on every path; a null args/context is logged and still returns
/// success (the old `INVALID_PARAMETER` is the `0x119` p1=`0x2` shape).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreemptAction {
    MissingArguments,
    ReportCompletedOnly { last_completed_fence: u32 },
    SubmitPreempt { preemption_fence_id: u32 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreemptCommandDecision {
    pub outcome: TdrDdiOutcome,
    pub action: PreemptAction,
    pub notify_dma_preempted: bool,
}

pub const fn preempt_command_decision(
    args_present: bool,
    context_present: bool,
    preemption_fence_id: u32,
    work_pending: bool,
    last_completed_fence: u32,
) -> PreemptCommandDecision {
    if !args_present || !context_present {
        PreemptCommandDecision {
            outcome: TdrDdiOutcome::Success,
            action: PreemptAction::MissingArguments,
            notify_dma_preempted: false,
        }
    } else if !work_pending {
        PreemptCommandDecision {
            outcome: TdrDdiOutcome::Success,
            action: PreemptAction::ReportCompletedOnly {
                last_completed_fence,
            },
            notify_dma_preempted: true,
        }
    } else {
        PreemptCommandDecision {
            outcome: TdrDdiOutcome::Success,
            action: PreemptAction::SubmitPreempt {
                preemption_fence_id,
            },
            notify_dma_preempted: true,
        }
    }
}

/// Prerequisites for advertising `DXGK_DRIVERCAPS.SupportPerEngineTDR`
/// (spec §7 R7). O1 (caps offset) and O2 (VM-observed call pattern)
/// are OPEN; all fields start false, so the default is fail-closed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PerEngineTdrAdvertisePrereqs {
    pub caps_offset_confirmed: bool,
    pub vm_call_pattern_confirmed: bool,
    pub query_status_r3_landed: bool,
    pub reset_engine_r4_landed: bool,
    pub qdeg_dependencies_audited: bool,
    pub node_count_reconciled: bool,
}

impl PerEngineTdrAdvertisePrereqs {
    /// Default open state: every prerequisite unconfirmed.
    pub const OPEN: Self = Self {
        caps_offset_confirmed: false,
        vm_call_pattern_confirmed: false,
        query_status_r3_landed: false,
        reset_engine_r4_landed: false,
        qdeg_dependencies_audited: false,
        node_count_reconciled: false,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PerEngineTdrAdvertiseVerdict {
    DenyFailClosed,
    Allow,
}

/// Never advertises per-engine TDR silently: Allow requires every
/// prerequisite confirmed (R7).
pub const fn per_engine_tdr_advertise_verdict(
    prereqs: PerEngineTdrAdvertisePrereqs,
) -> PerEngineTdrAdvertiseVerdict {
    if prereqs.caps_offset_confirmed
        && prereqs.vm_call_pattern_confirmed
        && prereqs.query_status_r3_landed
        && prereqs.reset_engine_r4_landed
        && prereqs.qdeg_dependencies_audited
        && prereqs.node_count_reconciled
    {
        PerEngineTdrAdvertiseVerdict::Allow
    } else {
        PerEngineTdrAdvertiseVerdict::DenyFailClosed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_ARCH: [ArchFamily; 11] = [
        ArchFamily::Maxwell1,
        ArchFamily::Maxwell2,
        ArchFamily::Pascal,
        ArchFamily::Volta,
        ArchFamily::Turing,
        ArchFamily::Ampere,
        ArchFamily::Hopper,
        ArchFamily::Ada,
        ArchFamily::Blackwell1,
        ArchFamily::Blackwell2,
        ArchFamily::Rubin,
    ];

    const ALL_STATES: [LifecycleState; 10] = [
        LifecycleState::Uninitialized,
        LifecycleState::Starting,
        LifecycleState::RunningD0,
        LifecycleState::TransitioningD3,
        LifecycleState::SleepingD3,
        LifecycleState::ResumingD0,
        LifecycleState::Stopping,
        LifecycleState::Stopped,
        LifecycleState::SurpriseRemoved,
        LifecycleState::TdrResetting,
    ];

    #[test]
    fn clamp_passes_in_window_candidate_through() {
        assert_eq!(clamp_last_aborted_fence(8, 7, 9), 8);
        assert_eq!(clamp_last_aborted_fence(7, 7, 9), 7);
        assert_eq!(clamp_last_aborted_fence(9, 7, 9), 9);
    }

    #[test]
    fn clamp_never_returns_zero_when_completions_exist() {
        // The 0x119/0xA hazard: no channel matched (candidate 0)
        // while fences 7..9 already completed/submitted.
        assert_eq!(clamp_last_aborted_fence(0, 7, 9), 7);
        assert_eq!(clamp_last_aborted_fence(3, 7, 9), 7);
    }

    #[test]
    fn clamp_caps_candidate_above_last_submitted() {
        assert_eq!(clamp_last_aborted_fence(99, 7, 9), 9);
    }

    #[test]
    fn clamp_is_serial_across_the_wrap() {
        let notified = 0xffff_fffe;
        let submitted = 1; // two fences ahead, across the wrap
        assert_eq!(clamp_last_aborted_fence(0, notified, submitted), 0);
        assert_eq!(
            clamp_last_aborted_fence(0xffff_ffff, notified, submitted),
            0xffff_ffff
        );
        assert_eq!(clamp_last_aborted_fence(5, notified, submitted), submitted);
        assert_eq!(
            clamp_last_aborted_fence(0xffff_fffd, notified, submitted),
            notified
        );
    }

    #[test]
    fn clamp_empty_window_is_zero() {
        assert_eq!(clamp_last_aborted_fence(0, 0, 0), 0);
    }

    #[test]
    fn verdict_fails_without_hw_exec() {
        assert_eq!(
            reset_engine_verdict(false, true, 0, 7, 9),
            ResetEngineVerdict::Fail
        );
    }

    #[test]
    fn verdict_fails_for_out_of_range_node() {
        assert_eq!(
            reset_engine_verdict(true, false, 9, 7, 9),
            ResetEngineVerdict::Fail
        );
    }

    #[test]
    fn verdict_resets_with_clamped_fence() {
        assert_eq!(
            reset_engine_verdict(true, true, 0, 7, 9),
            ResetEngineVerdict::Reset { last_aborted: 7 }
        );
        assert_eq!(
            reset_engine_verdict(true, true, 8, 7, 9),
            ResetEngineVerdict::Reset { last_aborted: 8 }
        );
        assert_eq!(
            reset_engine_verdict(true, true, 99, 7, 9),
            ResetEngineVerdict::Reset { last_aborted: 9 }
        );
    }

    #[test]
    fn window_packing_puts_submitted_high() {
        assert_eq!(pack_fence_window(7, 9), (9u64 << 32) | 7);
        assert_eq!(pack_fence_window(0, 0), 0);
    }

    #[test]
    fn tdr_reset_record_fields_are_reason_retired_seq_watchdog() {
        let r = TdrResetRecord {
            collect_reason: 0x117,
            flip_retired: 3,
            reset_seq: 2,
            watchdog_count_before: 1,
        };
        assert_eq!(r.fields(), (0x117, 3, 2, 1));
    }

    #[test]
    fn query_engine_status_full_matrix() {
        for node in [false, true] {
            for state in ALL_STATES {
                for engine in [0u32, 1, 2, 0xffff_ffff] {
                    let d = query_engine_status_decision(node, state, engine);
                    let tdr = matches!(state, LifecycleState::TdrResetting);
                    let want_responsive = node && !tdr;
                    assert_eq!(d.tdr_resetting, tdr);
                    assert_eq!(d.responsive, want_responsive, "{state:?} node={node}");
                    assert_eq!(
                        d.engine_status,
                        if want_responsive { 1 } else { 0 },
                        "{state:?} node={node}"
                    );
                    assert_eq!(
                        d.engine_status,
                        if d.responsive {
                            ENGINESTATUS_RESPONSIVE
                        } else {
                            0
                        }
                    );
                    assert_eq!(d.engine_ordinal_valid, node && engine == 0);
                }
            }
        }
    }

    #[test]
    fn query_engine_status_tdr_resetting_forces_not_responsive() {
        let d = query_engine_status_decision(true, LifecycleState::TdrResetting, 0);
        assert!(d.tdr_resetting);
        assert!(!d.responsive);
        assert_eq!(d.engine_status, 0);
        assert!(d.engine_ordinal_valid);
    }

    #[test]
    fn engine_ordinal_validity_is_single_engine_ordinal_zero() {
        assert!(engine_ordinal_valid(true, 0));
        for e in [1u32, 2, 7, 0x8000_0000, u32::MAX] {
            assert!(!engine_ordinal_valid(true, e), "engine {e}");
        }
        assert!(!engine_ordinal_valid(false, 0));
        assert!(!engine_ordinal_valid(false, 1));
    }

    #[test]
    fn reset_order_pins_spec_section_4_sequence() {
        use TdrResetOrderStep::*;
        assert_eq!(
            TDR_RESET_ORDER,
            [
                LifecycleFlipFirst,
                ClearCrtcVsyncEnable,
                DrainFlipChain,
                UnbindNotifier,
                DisableRunlistDoorbell,
                StopChannel,
                PreemptRunlist,
                ResetEngine,
                FenceDisposition,
                CoreStateFlip,
                ReinitializeChannelRings,
                RestoreHeadState,
                MarkRestartReady,
            ]
        );
        assert_eq!(TDR_RESET_ORDER.len(), TDR_RESET_ORDER_LEN);
        let pos = |step| TDR_RESET_ORDER.iter().position(|s| *s == step).unwrap();
        assert_eq!(pos(LifecycleFlipFirst), 0);
        assert!(pos(LifecycleFlipFirst) < pos(ClearCrtcVsyncEnable));
        assert!(pos(ClearCrtcVsyncEnable) < pos(DrainFlipChain));
        assert!(pos(DrainFlipChain) < pos(UnbindNotifier));
        assert!(pos(UnbindNotifier) < pos(DisableRunlistDoorbell));
        assert!(pos(DisableRunlistDoorbell) < pos(StopChannel));
        assert!(pos(StopChannel) < pos(PreemptRunlist));
        assert!(pos(PreemptRunlist) < pos(ResetEngine));
        assert!(pos(ResetEngine) < pos(FenceDisposition));
        assert!(pos(FenceDisposition) < pos(CoreStateFlip));
        assert!(pos(CoreStateFlip) < pos(ReinitializeChannelRings));
        assert!(pos(ReinitializeChannelRings) < pos(RestoreHeadState));
        assert!(pos(RestoreHeadState) < pos(MarkRestartReady));
    }

    #[test]
    fn reset_order_decisions_scope_disp_gsp_and_never_flr() {
        for scope in [TdrResetScope::AdapterWide, TdrResetScope::PerEngine] {
            for arch in ALL_ARCH {
                for wired in [false, true] {
                    let d = tdr_reset_order_decision(scope, arch, wired);
                    assert_eq!(d.steps, TDR_RESET_ORDER);
                    assert_eq!(d.len, TDR_RESET_ORDER_LEN);
                    assert_eq!(d.scope, scope);
                    assert!(d.flr_forbidden);
                    assert_eq!(d.quiesce_hw_wired, TDR_QUIESCE_HW_WIRED);
                    assert_eq!(d.gsp_action, tdr_gsp_reset_action(arch, wired));
                    assert_eq!(
                        d.fence_disposition,
                        match scope {
                            TdrResetScope::AdapterWide => {
                                TdrFenceDisposition::AdvanceToSubmittedAdapterWide
                            }
                            TdrResetScope::PerEngine => TdrFenceDisposition::ClampAbortedFence,
                        }
                    );
                }
            }
        }
    }

    #[test]
    fn gsp_reset_is_ga104_noop_never_flr_and_fail_closed_unwired() {
        assert!(!tdr_may_use_flr());
        for arch in ALL_ARCH {
            for wired in [false, true] {
                let action = tdr_gsp_reset_action(arch, wired);
                let want = if !arch.requires_gsp() {
                    TdrGspResetAction::LogOnlyNoOp
                } else if wired {
                    TdrGspResetAction::GspRmRpc
                } else {
                    TdrGspResetAction::FailClosedUnwired
                };
                assert_eq!(action, want, "{arch:?} wired={wired}");
            }
        }
        // GA104 (Ampere) has no GSP-RM TDR executor: log-only/no-op
        // regardless of the GSP-RM RPC gate state; never FLR.
        assert_eq!(
            tdr_gsp_reset_action(ArchFamily::Ampere, false),
            TdrGspResetAction::LogOnlyNoOp
        );
        assert_eq!(
            tdr_gsp_reset_action(ArchFamily::Ampere, true),
            TdrGspResetAction::LogOnlyNoOp
        );
        // Hopper+ requires GSP-RM; unwired must fail closed, never FLR.
        assert_eq!(
            tdr_gsp_reset_action(ArchFamily::Hopper, false),
            TdrGspResetAction::FailClosedUnwired
        );
        assert_eq!(
            tdr_gsp_reset_action(ArchFamily::Hopper, true),
            TdrGspResetAction::GspRmRpc
        );
    }

    #[test]
    fn lifecycle_transition_matrix_matches_power_model() {
        for state in ALL_STATES {
            let reset = tdr_lifecycle_transition(state, true);
            let want_reset = power_lifecycle_model::transition(state, LifecycleEvent::TdrReset);
            assert_eq!(reset.ok, want_reset.is_ok());
            match want_reset {
                Ok((to, plan)) => {
                    assert_eq!(reset.from, state);
                    assert_eq!(reset.to, to);
                    assert_eq!(reset.to, LifecycleState::TdrResetting);
                    assert_eq!(reset.plan_len, plan.len as u64);
                    assert_eq!(reset.plan_len, 5);
                }
                Err(_) => {
                    assert_eq!(reset.from, state);
                    assert_eq!(reset.to, state);
                    assert_eq!(reset.plan_len, 0);
                }
            }
            let restart = tdr_lifecycle_transition(state, false);
            let want_restart = power_lifecycle_model::transition(state, LifecycleEvent::TdrRestart);
            assert_eq!(restart.ok, want_restart.is_ok());
            match want_restart {
                Ok((to, plan)) => {
                    assert_eq!(restart.from, state);
                    assert_eq!(restart.to, to);
                    assert_eq!(restart.to, LifecycleState::RunningD0);
                    assert_eq!(restart.plan_len, plan.len as u64);
                    assert_eq!(restart.plan_len, 2);
                }
                Err(_) => {
                    assert_eq!(restart.from, state);
                    assert_eq!(restart.to, state);
                    assert_eq!(restart.plan_len, 0);
                }
            }
        }
    }

    #[test]
    fn reset_from_timeout_decision_status_lifecycle_and_order() {
        for state in ALL_STATES {
            for scope in [TdrResetScope::AdapterWide, TdrResetScope::PerEngine] {
                for args in [false, true] {
                    let d =
                        reset_from_timeout_decision(args, state, scope, ArchFamily::Ampere, false);
                    assert_eq!(
                        d.outcome,
                        if args {
                            TdrDdiOutcome::Success
                        } else {
                            TdrDdiOutcome::InvalidParameter
                        }
                    );
                    assert_eq!(d.lifecycle, tdr_lifecycle_transition(state, true));
                    assert_eq!(
                        d.order,
                        tdr_reset_order_decision(scope, ArchFamily::Ampere, false)
                    );
                    assert!(d.order.flr_forbidden);
                }
            }
        }
        let ok = reset_from_timeout_decision(
            true,
            LifecycleState::RunningD0,
            TdrResetScope::AdapterWide,
            ArchFamily::Ampere,
            false,
        );
        assert!(ok.lifecycle.ok);
        assert_eq!(ok.lifecycle.to, LifecycleState::TdrResetting);
    }

    #[test]
    fn restart_order_and_decision_matrix() {
        use TdrRestartOrderStep::*;
        assert_eq!(
            TDR_RESTART_ORDER,
            [
                LifecycleFlipRestart,
                RearmProofChain,
                RearmFlipChain,
                CoreStateRestart,
            ]
        );
        for state in ALL_STATES {
            for args in [false, true] {
                for code in [0u64, 1, 2, 3, 99, u64::MAX] {
                    let d = restart_from_timeout_decision(args, state, code);
                    assert_eq!(
                        d.outcome,
                        if args {
                            TdrDdiOutcome::Success
                        } else {
                            TdrDdiOutcome::InvalidParameter
                        }
                    );
                    assert_eq!(d.order, TDR_RESTART_ORDER);
                    assert_eq!(d.chain_restart_code, code);
                    assert!(d.must_return_success);
                    assert_eq!(d.lifecycle, tdr_lifecycle_transition(state, false));
                }
            }
        }
    }

    #[test]
    fn reset_engine_decision_combines_verdict_with_engine_order() {
        for hw in [false, true] {
            for node in [false, true] {
                for (candidate, notified, submitted) in [
                    (0u32, 0u32, 0u32),
                    (0, 7, 9),
                    (8, 7, 9),
                    (9, 7, 9),
                    (99, 7, 9),
                    (0xffff_ffff, 0xffff_fffe, 1),
                ] {
                    for arch in ALL_ARCH {
                        for wired in [false, true] {
                            let d = reset_engine_decision(
                                hw, node, candidate, notified, submitted, arch, wired,
                            );
                            assert_eq!(
                                d.verdict,
                                reset_engine_verdict(hw, node, candidate, notified, submitted)
                            );
                            assert_eq!(
                                d.order,
                                tdr_reset_order_decision(TdrResetScope::PerEngine, arch, wired,)
                            );
                            assert!(d.order.flr_forbidden);
                            assert_eq!(
                                d.order.fence_disposition,
                                TdrFenceDisposition::ClampAbortedFence
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn collect_dbg_info_payload_exact_layout() {
        assert_eq!(DBGINFO_PAYLOAD_LEN, 32);
        let rec = TdrDbgInfoRecord {
            reason: 0x0000_0117,
            reset_count: 0x0102_0304,
            rc_triggers: 0x0506_0708,
            node0_last_completed: 0x1112_1314,
            node0_last_notified: 0x2122_2324,
            node0_last_submitted: 0x3132_3334,
        };
        let mut out = [0u8; DBGINFO_PAYLOAD_LEN];
        encode_collect_dbg_info_payload(rec, &mut out);
        // NVDBG101 magic, little-endian in memory.
        assert_eq!(
            &out[0..8],
            &[0x31, 0x30, 0x31, 0x47, 0x42, 0x44, 0x56, 0x4E]
        );
        assert_eq!(&out[8..12], &0x0000_0117u32.to_le_bytes());
        assert_eq!(&out[12..16], &0x0102_0304u32.to_le_bytes());
        assert_eq!(&out[16..20], &0x0506_0708u32.to_le_bytes());
        assert_eq!(&out[20..24], &0x1112_1314u32.to_le_bytes());
        assert_eq!(&out[24..28], &0x2122_2324u32.to_le_bytes());
        assert_eq!(&out[28..32], &0x3132_3334u32.to_le_bytes());

        let mut empty = [0xffu8; DBGINFO_PAYLOAD_LEN];
        encode_collect_dbg_info_payload(TdrDbgInfoRecord::empty(), &mut empty);
        assert_eq!(&empty[0..8], &DBGINFO_MAGIC.to_le_bytes());
        assert!(empty[8..].iter().all(|b| *b == 0));
    }

    #[test]
    fn collect_dbg_info_decision_clamps_and_null_args_unsuccessful() {
        assert_eq!(
            collect_dbg_info_decision(false, true, 32),
            CollectDbgInfoVerdict::Unsuccessful
        );
        assert_eq!(
            collect_dbg_info_decision(false, false, 0),
            CollectDbgInfoVerdict::Unsuccessful
        );
        for buffer_present in [false, true] {
            for size in [0u64, 1, 7, 8, 15, 16, 31, 32, 33, 64, u64::MAX] {
                let d = collect_dbg_info_decision(true, buffer_present, size);
                let written = match d {
                    CollectDbgInfoVerdict::Success { written } => written,
                    CollectDbgInfoVerdict::Unsuccessful => panic!("args present"),
                };
                if !buffer_present {
                    assert_eq!(written, 0);
                } else {
                    let want = size.min(DBGINFO_PAYLOAD_LEN as u64) as u32;
                    assert_eq!(written, want, "size={size}");
                    assert!(written <= DBGINFO_PAYLOAD_LEN as u32);
                    assert!(u64::from(written) <= size);
                }
            }
        }
    }

    #[test]
    fn preempt_command_always_succeeds() {
        for args in [false, true] {
            for ctx in [false, true] {
                for pending in [false, true] {
                    for fence in [0u32, 1, 7, 0xffff_ffff] {
                        for completed in [0u32, 7, 0xffff_ffff] {
                            let d = preempt_command_decision(args, ctx, fence, pending, completed);
                            assert_eq!(d.outcome, TdrDdiOutcome::Success);
                            if !args || !ctx {
                                assert_eq!(d.action, PreemptAction::MissingArguments);
                                assert!(!d.notify_dma_preempted);
                            } else if !pending {
                                assert_eq!(
                                    d.action,
                                    PreemptAction::ReportCompletedOnly {
                                        last_completed_fence: completed,
                                    }
                                );
                                assert!(d.notify_dma_preempted);
                            } else {
                                assert_eq!(
                                    d.action,
                                    PreemptAction::SubmitPreempt {
                                        preemption_fence_id: fence,
                                    }
                                );
                                assert!(d.notify_dma_preempted);
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn per_engine_tdr_advertise_is_fail_closed() {
        assert_eq!(
            per_engine_tdr_advertise_verdict(PerEngineTdrAdvertisePrereqs::OPEN),
            PerEngineTdrAdvertiseVerdict::DenyFailClosed
        );
        for mask in 0u32..64 {
            let p = PerEngineTdrAdvertisePrereqs {
                caps_offset_confirmed: mask & 1 != 0,
                vm_call_pattern_confirmed: mask & 2 != 0,
                query_status_r3_landed: mask & 4 != 0,
                reset_engine_r4_landed: mask & 8 != 0,
                qdeg_dependencies_audited: mask & 16 != 0,
                node_count_reconciled: mask & 32 != 0,
            };
            let want = if mask == 63 {
                PerEngineTdrAdvertiseVerdict::Allow
            } else {
                PerEngineTdrAdvertiseVerdict::DenyFailClosed
            };
            assert_eq!(per_engine_tdr_advertise_verdict(p), want, "mask={mask}");
        }
    }
}
