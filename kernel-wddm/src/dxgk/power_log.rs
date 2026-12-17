//! Log-only decoded decision glue for `DxgkDdiSetPowerState` (WI-06).
//!
//! Pure move out of the DDI handler, behavior unchanged: the handler
//! still decodes the three public DDI inputs once and passes the
//! `PowerDecisionFields` to `PresentGate::note_power`; these helpers own
//! only the fixed `DdiPower` / `SetPwr` / `PwrPlan` klog records so the
//! 9k-line `dxgk.rs` root stays focused on DDI control flow.
//!
//! Clean-room provenance (public contracts only):
//! - Microsoft Learn `DXGKDDI_SET_POWER_STATE` (`DeviceUid`,
//!   `DevicePowerState`, `ActionType`; PASSIVE_LEVEL, should never fail)
//! - Microsoft Learn `POWER_ACTION` (wdm.h enum order) and
//!   `_DEVICE_POWER_STATE`
//! - public WDK `video.h` `DISPLAY_ADAPTER_HW_ID` (`0xFFFFFFFF`,
//!   mirrored in `nv_win_abi::wddm_args::DISPLAY_ADAPTER_HW_ID`)
//! - `impl-spec-power-telemetry.md` WI-06 packing table; log-only, no
//!   branch on decoded fields, no new klog sites.
//!
//! IRQL: PASSIVE_LEVEL (called only from `DxgkDdiSetPowerState`; klog
//! takes its own lock; no adapter lock is taken here).

use super::kmdod::present_gate::PowerPlanLog;
use crate::klog;
use nv_win_core::gpu::power_lifecycle_model::{decode_power_decision, PowerDecisionFields};

/// Decode the `SetPowerState` inputs and emit the unchanged `DdiPower` and
/// `SetPwr` records. Returns the decoded decision for the handler's
/// model-consult call.
///
/// `SetPwr` packing table (log-only):
/// - `a` = action log code (0..=8 named; bit63|raw for `Unknown`)
/// - `b` = uid log code (0 = `DISPLAY_ADAPTER_HW_ID`; bit63|raw child)
/// - `c` = raw `DEVICE_POWER_STATE`
/// - `d` = raw `ActionType`
pub(super) fn decode_and_log_set_power(
    action_type: u32,
    hardware_uid: u32,
    device_power_state: u32,
) -> PowerDecisionFields {
    let decision = decode_power_decision(action_type, hardware_uid, device_power_state);
    klog::record(b"DdiPower", 0, 0, 0, 0);
    klog::record(
        b"SetPwr",
        decision.action.log_code(),
        decision.uid.log_code(),
        u64::from(decision.device_state_raw),
        u64::from(action_type),
    );
    decision
}

/// Emit the single `PwrPlan` record for a synchronous D0/D3 model plan.
///
/// `PwrPlan` packing table (log-only; unchanged single record site):
/// - `a` = packed plan word (bits 0..8 `from`, 8..24 `to` incl. `0xFFFF`,
///   24..32 `plan_len`, 32..40 `gpu_steps`)
/// - `b` = decoded action log code
/// - `c` = decoded uid log code
/// - `d` = raw `DEVICE_POWER_STATE`
pub(super) fn log_power_plan(plan: &PowerPlanLog) {
    klog::record(
        b"PwrPlan",
        plan.packed_plan_word(),
        plan.decision.action.log_code(),
        plan.decision.uid.log_code(),
        u64::from(plan.decision.device_state_raw),
    );
}
