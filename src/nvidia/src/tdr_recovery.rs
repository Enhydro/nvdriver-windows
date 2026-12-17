//! Pure TDR-recovery decisions shared by the WDDM kernel seats
//! (`docs/TDR_RECOVERY_KERNEL_SPEC.md` R1-R7).
//!
//! Clean-room provenance: derived from the public Microsoft Learn WDK
//! DDI documentation (`DxgkDdiQueryEngineStatus`, `DxgkDdiResetEngine`,
//! `DxgkDdiResetFromTimeout`, `DxgkDdiRestartFromTimeout`,
//! `DxgkDdiCollectDbgInfo`, `DxgkDdiPreemptCommand`), the in-repo
//! static specification `docs/TDR_RECOVERY_KERNEL_SPEC.md`, and the
//! open-source `NVIDIA/open-gpu-kernel-modules` RC recovery mapping
//! (`kernel/gpu/rc/kernel_rc.c`). No proprietary NVIDIA code, headers,
//! or binaries were consulted.
//!
//! Every function and decision here is total, allocation-free, and
//! side-effect-free. The KMD executes the returned decision/plan; no
//! hardware or OS call is made here. Evidence: static `[A]` plus
//! offline unit/fuzz tests `[V]`; no VM or hardware execution.
//!
//! Submodules:
//! - [`query_status`] — `DxgkDdiQueryEngineStatus` decision (R3).
//! - [`reset_engine`] — `DxgkDdiResetEngine` clamp/verdict (R4).
//! - [`reset_order`] — `DxgkDdiResetFromTimeout`/`DxgkDdiRestartFromTimeout`
//!   drain/restart order, lifecycle, and GSP/FLR exclusion (R2/§5).
//! - [`collect_dbg_info`] — bounded `DxgkDdiCollectDbgInfo` payload (R5).
//! - [`preempt`] — mandatory-success `DxgkDdiPreemptCommand` decision.
//! - [`advertise`] — fail-closed `SupportPerEngineTDR` gate (R7).

pub mod advertise;
pub mod collect_dbg_info;
pub mod preempt;
pub mod query_status;
pub mod reset_engine;
pub mod reset_order;

pub use advertise::{
    per_engine_tdr_advertise_verdict, PerEngineTdrAdvertisePrereqs, PerEngineTdrAdvertiseVerdict,
};
pub use collect_dbg_info::{
    collect_dbg_info_decision, encode_collect_dbg_info_payload, CollectDbgInfoVerdict,
    TdrDbgInfoRecord, DBGINFO_MAGIC, DBGINFO_OFF_COMPLETED, DBGINFO_OFF_MAGIC,
    DBGINFO_OFF_NOTIFIED, DBGINFO_OFF_RC_TRIGGERS, DBGINFO_OFF_REASON, DBGINFO_OFF_RESET_COUNT,
    DBGINFO_OFF_SUBMITTED, DBGINFO_PAYLOAD_LEN,
};
pub use preempt::{preempt_command_decision, PreemptAction, PreemptCommandDecision};
pub use query_status::{
    engine_ordinal_valid, query_engine_status_decision, QueryEngineStatusDecision,
};
pub use reset_engine::{
    clamp_last_aborted_fence, pack_fence_window, reset_engine_decision, reset_engine_verdict,
    ResetEngineDecision, ResetEngineVerdict,
};
pub use reset_order::{
    reset_from_timeout_decision, restart_from_timeout_decision, tdr_gsp_reset_action,
    tdr_lifecycle_transition, tdr_may_use_flr, tdr_reset_order_decision, ResetFromTimeoutDecision,
    RestartFromTimeoutDecision, TdrFenceDisposition, TdrGspResetAction, TdrLifecycleOutcome,
    TdrResetOrderDecision, TdrResetOrderStep, TdrResetScope, TdrRestartOrderStep,
    TDR_QUIESCE_HW_WIRED, TDR_RESET_ORDER, TDR_RESET_ORDER_LEN, TDR_RESTART_ORDER,
    TDR_RESTART_ORDER_LEN,
};

/// Semantic DDI result; the KMD maps it onto `NTSTATUS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TdrDdiOutcome {
    /// Caller returns `STATUS_SUCCESS`.
    Success,
    /// Caller returns a documented failure (`STATUS_UNSUCCESSFUL`).
    Unsuccessful,
    /// Caller returns `STATUS_INVALID_PARAMETER` for missing arguments.
    InvalidParameter,
}

/// `TdrRst` klog fields for `DxgkDdiResetFromTimeout` (R1, spec §6.2).
/// The old all-zero record is replaced by: `a` = last
/// `CollectDbgInfo` reason, `b` = flips retired by the TDR drain,
/// `c` = adapter reset sequence number (1-based), `d` = watchdog
/// TDR-reset count captured before this reset increments it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TdrResetRecord {
    /// Last `CollectDbgInfo` reason (`TdrRst.a`).
    pub collect_reason: u64,
    /// Flips retired by `vblank_chain::tdr_reset` (`TdrRst.b`).
    pub flip_retired: u64,
    /// 1-based adapter reset sequence number (`TdrRst.c`).
    pub reset_seq: u64,
    /// Watchdog reset count before this reset (`TdrRst.d`).
    pub watchdog_count_before: u64,
}

impl TdrResetRecord {
    /// Returns `(a, b, c, d)` for the `TdrRst` klog record.
    pub const fn fields(self) -> (u64, u64, u64, u64) {
        (
            self.collect_reason,
            self.flip_retired,
            self.reset_seq,
            self.watchdog_count_before,
        )
    }
}

#[cfg(test)]
#[path = "tdr_recovery/tests.rs"]
mod tests;
