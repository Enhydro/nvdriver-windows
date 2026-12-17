//! Normative reset/restart drain order and GSP/FLR exclusion (R2, spec
//! §4/§5).
//!
//! Public contract sources (Microsoft Learn): `DxgkDdiResetFromTimeout`,
//! `DxgkDdiRestartFromTimeout`, "Thread synchronization and TDR", and
//! `DxgkDdiResetEngine` (fence-advance rules). Open-source reference for
//! the GA10x channel-recovery mapping: `NVIDIA/open-gpu-kernel-modules`
//! `kernel/gpu/rc/kernel_rc.c`. No proprietary NVIDIA code was consulted.

use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::power_lifecycle_model::{self, LifecycleEvent, LifecycleState};

use super::TdrDdiOutcome;

/// Which TDR path the decision models.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TdrResetScope {
    /// Adapter-wide reset (`DxgkDdiResetFromTimeout`).
    AdapterWide,
    /// Per-engine reset (`DxgkDdiResetEngine`).
    PerEngine,
}

/// Fence disposition at §4 step 6 (`[D]`): adapter-wide advances
/// completed to submitted on all nodes; per-engine clamps the
/// reported aborted fence into the node's fence window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TdrFenceDisposition {
    /// Adapter-wide: advance last-completed to last-submitted.
    AdvanceToSubmittedAdapterWide,
    /// Per-engine: clamp `LastAbortedFenceId` into the node window.
    ClampAbortedFence,
}

/// GSP-RM reset action (spec §5). `ResetGspRm` has no GA104
/// executor: on non-GSP-RM architectures it is log-only/no-op. On
/// GSP-RM architectures it requires the gated open GSP-RM RPC
/// sequence; until wired the decision fails closed. FLR is never a
/// TDR mechanism.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TdrGspResetAction {
    /// Architecture has no GSP-RM TDR executor (e.g. GA104): no-op.
    LogOnlyNoOp,
    /// GSP-RM architecture with the gated RPC reset path wired.
    GspRmRpc,
    /// GSP-RM architecture with no wired executor: fail closed.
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
    /// True when the transition was accepted.
    pub ok: bool,
    /// Lifecycle state before the event.
    pub from: LifecycleState,
    /// Lifecycle state after the event (unchanged on failure).
    pub to: LifecycleState,
    /// Model plan length (0 on failure).
    pub plan_len: u64,
}

/// Pure lifecycle transition for `TdrReset` (`reset = true`) or
/// `TdrRestart` (`reset = false`).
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

/// Number of steps in [`TDR_RESET_ORDER`].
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
    /// Ordered §4 steps.
    pub steps: [TdrResetOrderStep; TDR_RESET_ORDER_LEN],
    /// Number of valid entries in [`Self::steps`].
    pub len: usize,
    /// Adapter-wide or per-engine scope.
    pub scope: TdrResetScope,
    /// §4 step 6 disposition.
    pub fence_disposition: TdrFenceDisposition,
    /// §5 GSP-RM reset action (never FLR).
    pub gsp_action: TdrGspResetAction,
    /// True always: FLR is forbidden on TDR paths.
    pub flr_forbidden: bool,
    /// False while OPEN O7 hardware quiesce remains unwired.
    pub quiesce_hw_wired: bool,
}

/// Pure §4 reset-order decision for `scope` and `arch` (spec §4/§5).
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
    /// Semantic DDI result.
    pub outcome: TdrDdiOutcome,
    /// Lifecycle flip (`note_tdr(true)`) outcome.
    pub lifecycle: TdrLifecycleOutcome,
    /// Ordered reset plan.
    pub order: TdrResetOrderDecision,
}

/// Pure `DxgkDdiResetFromTimeout` decision.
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
    /// `present_gate.note_tdr(false)`.
    LifecycleFlipRestart,
    /// Re-arm the proof chain first.
    RearmProofChain,
    /// Reopen the flip chain second.
    RearmFlipChain,
    /// `wddm_state.restart_from_timeout`.
    CoreStateRestart,
}

/// Number of steps in [`TDR_RESTART_ORDER`].
pub const TDR_RESTART_ORDER_LEN: usize = 4;

/// The §4 restart order.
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
    /// Semantic DDI result.
    pub outcome: TdrDdiOutcome,
    /// Lifecycle restart (`note_tdr(false)`) outcome.
    pub lifecycle: TdrLifecycleOutcome,
    /// §4 restart order.
    pub order: [TdrRestartOrderStep; TDR_RESTART_ORDER_LEN],
    /// Verbatim `restart_after_tdr` return code logged in `TdrPlan.d`.
    pub chain_restart_code: u64,
    /// True: the non-null DDI path must return `STATUS_SUCCESS` [D].
    pub must_return_success: bool,
}

/// Pure `DxgkDdiRestartFromTimeout` decision.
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

#[cfg(test)]
#[path = "reset_order/tests.rs"]
mod tests;
