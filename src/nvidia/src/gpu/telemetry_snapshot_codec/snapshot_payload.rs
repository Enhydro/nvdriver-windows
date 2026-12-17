//! Logical snapshot payload and policy-label separation for the graded
//! `GET_TELEMETRY_SNAPSHOT` codec (`[A]` model, `[V]` host tests; unwired).

use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::ecc_report::EccReport;
use crate::gpu::nvml_policy_model::{evaluate_throttle, NvmlPolicy, PcieGen, ThrottleInputs};
use crate::gpu::telemetry::GpuTelemetrySnapshot;

/// Policy-sourced maxima/trips, kept in dedicated labelled slots so a
/// client can never mistake a policy ceiling for a live clock reading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PolicyLimits {
    /// Policy graphics clock ceiling in kHz (not a live clock sample).
    pub graphics_max_khz: Option<u32>,
    /// Policy memory clock ceiling in kHz (not a live clock sample).
    pub memory_max_khz: Option<u32>,
    /// Policy SM clock ceiling in kHz (not a live clock sample).
    pub sm_max_khz: Option<u32>,
    /// Policy video clock ceiling in kHz (not a live clock sample).
    pub video_max_khz: Option<u32>,
    /// Policy minimum power limit in mW.
    pub power_min_mw: Option<u32>,
    /// Policy default power limit in mW.
    pub power_default_mw: Option<u32>,
    /// Policy maximum power limit in mW.
    pub power_max_mw: Option<u32>,
    /// Policy thermal slowdown trip in deci-Celsius (model policy row).
    pub thermal_slowdown_deci_c: Option<u32>,
    /// Policy thermal shutdown trip in deci-Celsius (model policy row).
    pub thermal_shutdown_deci_c: Option<u32>,
    /// Policy acoustic trip in deci-Celsius when a row carries one.
    pub thermal_acoustic_deci_c: Option<u32>,
    /// Policy maximum PCIe generation ceiling.
    pub max_pcie_gen: Option<PcieGen>,
}

const fn nonzero(value: u32) -> Option<u32> {
    if value == 0 {
        None
    } else {
        Some(value)
    }
}

impl PolicyLimits {
    /// Extract policy labels from the generation policy row. A zeroed row
    /// (Rubin, `!power.present()`) yields all `None`: the shared thermal
    /// defaults on that row are not a validated policy for the arch.
    pub const fn from_policy(policy: &NvmlPolicy) -> Self {
        if !policy.power.present() {
            return Self {
                graphics_max_khz: None,
                memory_max_khz: None,
                sm_max_khz: None,
                video_max_khz: None,
                power_min_mw: None,
                power_default_mw: None,
                power_max_mw: None,
                thermal_slowdown_deci_c: None,
                thermal_shutdown_deci_c: None,
                thermal_acoustic_deci_c: None,
                max_pcie_gen: None,
            };
        }
        Self {
            graphics_max_khz: nonzero(policy.clocks.graphics_max_khz),
            memory_max_khz: nonzero(policy.clocks.memory_max_khz),
            sm_max_khz: nonzero(policy.clocks.sm_max_khz),
            video_max_khz: nonzero(policy.clocks.video_max_khz),
            power_min_mw: nonzero(policy.power.min_mw),
            power_default_mw: nonzero(policy.power.default_mw),
            power_max_mw: nonzero(policy.power.max_mw),
            thermal_slowdown_deci_c: nonzero(policy.thermal.slowdown_deci_c),
            thermal_shutdown_deci_c: nonzero(policy.thermal.shutdown_deci_c),
            thermal_acoustic_deci_c: match policy.thermal.acoustic_deci_c {
                Some(value) if value != 0 => Some(value),
                _ => None,
            },
            max_pcie_gen: policy.max_pcie_gen,
        }
    }
}

/// Logical snapshot record carried by the codec. Every optional field keeps
/// its `Option` distinction; `None` becomes validity=0 with a zero slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TelemetrySnapshotPayload {
    /// Decoded architecture; `None` when identity was unavailable.
    pub arch: Option<ArchFamily>,
    /// True when the adapter identity was absent and the arch is a fallback
    /// flag, never a claimed probed identity.
    pub identity_missing: bool,
    /// Live telemetry snapshot fields; every `Option` is preserved on wire.
    pub snapshot: GpuTelemetrySnapshot,
    /// Derived throttle mask from `evaluate_throttle`; `None` when policy is
    /// unavailable so a zero cannot be mistaken for "no known reason".
    pub throttle_mask: Option<u64>,
    /// Effective power limit only when backed by a validated source; the
    /// builder does not promote a policy default into this field.
    pub effective_power_limit_mw: Option<u32>,
    /// PCIe generation decoded from the live link speed code.
    pub pcie_gen: Option<PcieGen>,
    /// PCIe bandwidth derived from a known generation and lane count.
    pub pcie_bandwidth_gbit_s: Option<u32>,
    /// Policy maxima/trips in dedicated labelled slots.
    pub policy: PolicyLimits,
    /// Read-only ECC tri-state report (PT-5).
    pub ecc: EccReport,
}

impl Default for TelemetrySnapshotPayload {
    fn default() -> Self {
        Self {
            arch: None,
            identity_missing: false,
            snapshot: GpuTelemetrySnapshot::default(),
            throttle_mask: None,
            effective_power_limit_mw: None,
            pcie_gen: None,
            pcie_bandwidth_gbit_s: None,
            policy: PolicyLimits::default(),
            ecc: EccReport::unavailable(),
        }
    }
}

impl TelemetrySnapshotPayload {
    /// Pure composition helper from a snapshot + policy + ECC report.
    ///
    /// - Live sensor fields come only from `snapshot` (never policy).
    /// - Policy fields go through `PolicyLimits::from_policy` (zero row →
    ///   all absent).
    /// - `effective_power_limit_mw` is only `snapshot.power_limit_mw`
    ///   (never the generation policy default).
    /// - `throttle_mask` is evaluated only when the policy row is present,
    ///   and only thermal/power inputs are fed; hardware-slowdown/idle live
    ///   sources are currently unknown, so those bits are not claimed.
    pub fn from_snapshot(
        arch: Option<ArchFamily>,
        identity_missing: bool,
        snapshot: GpuTelemetrySnapshot,
        policy: &NvmlPolicy,
        ecc: EccReport,
    ) -> Self {
        let policy_limits = PolicyLimits::from_policy(policy);
        let throttle_mask = if policy.power.present() {
            Some(evaluate_throttle(
                policy.thermal,
                ThrottleInputs {
                    temperature_deci_c: snapshot.temperature_deci_c,
                    power_draw_mw: snapshot.power_draw_mw,
                    power_limit_mw: snapshot.power_limit_mw,
                    hw_slowdown: false,
                    idle: false,
                },
            ))
        } else {
            None
        };
        let pcie_gen = snapshot
            .pcie_link_speed_code
            .and_then(PcieGen::from_speed_code);
        let pcie_bandwidth_gbit_s = match (pcie_gen, snapshot.pcie_link_width_lanes) {
            (Some(generation), Some(lanes)) => Some(generation.bandwidth_gbit_s(lanes)),
            _ => None,
        };
        Self {
            arch,
            identity_missing,
            snapshot,
            throttle_mask,
            effective_power_limit_mw: snapshot.power_limit_mw,
            pcie_gen,
            pcie_bandwidth_gbit_s,
            policy: policy_limits,
            ecc,
        }
    }
}
