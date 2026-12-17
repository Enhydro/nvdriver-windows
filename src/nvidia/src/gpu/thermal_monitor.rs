//! Pure read-only thermal / fan / throttle monitor (PT-4).
//!
//! Evidence `[A]` static model + public contracts only. Implements
//! `docs/NVML_POLICY_MODEL.md` and spec WI-02 of
//! `impl-spec-power-telemetry.md` §6: every throttle reason is either
//! `Known(bool)` when both its inputs and the generation policy row are
//! present, or `Unknown` (never silently fed as `false`). Policy thermal
//! trips are labelled POLICY. No fan writes and no MMIO live here; the
//! existing `fan_cooler` PWM/tach helpers have zero KMD callers.
//!
//! Zero heap, zero `unsafe`, zero allocation, no state: a pure function of
//! a policy row and a telemetry snapshot.

use super::nvml_policy_model::{
    NvmlPolicy, THROTTLE_REASON_GPU_IDLE, THROTTLE_REASON_HW_SLOWDOWN,
    THROTTLE_REASON_HW_THERMAL_SLOWDOWN, THROTTLE_REASON_SW_POWER_CAP,
    THROTTLE_REASON_SW_THERMAL_SLOWDOWN,
};
use super::telemetry::GpuTelemetrySnapshot;

/// Tri-state knowledge for one throttle reason. `Unknown` means an input
/// is absent or its live source is unpinned; callers must render it as
/// unavailable, never as "no"/inactive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReasonKnowledge {
    Known(bool),
    Unknown,
}

/// Graded throttle/thermal report for one snapshot + policy pair.
///
/// `sw_thermal_slowdown`, `hw_thermal_slowdown`, and `sw_power_cap` are
/// `Known` only when the snapshot input and policy row are both present.
/// `hw_slowdown` and `idle` stay `Unknown` until a cited live source is
/// pinned; policy trips are labelled POLICY fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThrottleReport {
    pub sw_thermal_slowdown: ReasonKnowledge,
    pub hw_thermal_slowdown: ReasonKnowledge,
    pub sw_power_cap: ReasonKnowledge,
    /// LIVE SOURCE UNPINNED => Unknown.
    pub hw_slowdown: ReasonKnowledge,
    /// LIVE SOURCE UNPINNED => Unknown.
    pub idle: ReasonKnowledge,
    /// POLICY trip in 0.1 Celsius; `None` for zero/unavailable rows.
    pub policy_trip_slowdown_deci_c: Option<u32>,
    /// POLICY trip in 0.1 Celsius; `None` for zero/unavailable rows.
    pub policy_trip_shutdown_deci_c: Option<u32>,
}

impl ThrottleReport {
    /// Build the graded report. A zero-power policy row (Rubin rule) has
    /// no policy data: every reason is `Unknown` and trips are `None`.
    /// Power-cap evaluation uses only the live snapshot limit (never a
    /// policy default).
    pub fn from_policy_and_snapshot(policy: &NvmlPolicy, snapshot: &GpuTelemetrySnapshot) -> Self {
        if !policy.power.present() {
            return Self {
                sw_thermal_slowdown: ReasonKnowledge::Unknown,
                hw_thermal_slowdown: ReasonKnowledge::Unknown,
                sw_power_cap: ReasonKnowledge::Unknown,
                hw_slowdown: ReasonKnowledge::Unknown,
                idle: ReasonKnowledge::Unknown,
                policy_trip_slowdown_deci_c: None,
                policy_trip_shutdown_deci_c: None,
            };
        }
        let slowdown_trip = policy.thermal.slowdown_deci_c;
        let shutdown_trip = policy.thermal.shutdown_deci_c;
        let (sw_thermal_slowdown, hw_thermal_slowdown) = match snapshot.temperature_deci_c {
            Some(temp) => (
                ReasonKnowledge::Known(temp >= slowdown_trip),
                ReasonKnowledge::Known(temp >= shutdown_trip),
            ),
            None => (ReasonKnowledge::Unknown, ReasonKnowledge::Unknown),
        };
        let sw_power_cap = match (snapshot.power_draw_mw, snapshot.power_limit_mw) {
            (Some(draw), Some(limit)) => ReasonKnowledge::Known(draw > limit),
            _ => ReasonKnowledge::Unknown,
        };
        Self {
            sw_thermal_slowdown,
            hw_thermal_slowdown,
            sw_power_cap,
            hw_slowdown: ReasonKnowledge::Unknown,
            idle: ReasonKnowledge::Unknown,
            policy_trip_slowdown_deci_c: Some(slowdown_trip),
            policy_trip_shutdown_deci_c: Some(shutdown_trip),
        }
    }

    /// Mask of known-active reasons only, using `THROTTLE_REASON_*` bit
    /// positions. Equals `evaluate_throttle` restricted to known inputs:
    /// unknown reasons contribute no bit.
    pub fn active_mask(&self) -> u64 {
        let mut mask = 0u64;
        if matches!(self.sw_thermal_slowdown, ReasonKnowledge::Known(true)) {
            mask |= THROTTLE_REASON_SW_THERMAL_SLOWDOWN;
        }
        if matches!(self.hw_thermal_slowdown, ReasonKnowledge::Known(true)) {
            mask |= THROTTLE_REASON_HW_THERMAL_SLOWDOWN;
        }
        if matches!(self.sw_power_cap, ReasonKnowledge::Known(true)) {
            mask |= THROTTLE_REASON_SW_POWER_CAP;
        }
        if matches!(self.hw_slowdown, ReasonKnowledge::Known(true)) {
            mask |= THROTTLE_REASON_HW_SLOWDOWN;
        }
        if matches!(self.idle, ReasonKnowledge::Known(true)) {
            mask |= THROTTLE_REASON_GPU_IDLE;
        }
        mask
    }
}

#[cfg(test)]
#[path = "thermal_monitor/tests.rs"]
mod tests;
