//! Pure `NodePerfData` / adapter performance-data builders (PT-2 core, T2/T3).
//!
//! Clean-room public-contract provenance:
//! - MS Learn `DXGK_NODE_PERFDATA`
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_node_perfdata>
//!   (`Frequency`, `MaxFrequency`, `MaxFrequencyOC` in Hz; `Voltage`,
//!   `VoltageMax`, `VoltageMaxOC` in mV; `MaxTransitionLatency` unit
//!   unstated on the page).
//! - MS Learn `DXGK_ADAPTER_PERFDATA` and `DXGK_ADAPTER_PERFDATACAPS`
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_adapter_perfdata>
//!   (`Power` in tenths of percent, `Temperature` in deci-Celsius,
//!   frequency/bandwidth fields in bytes/Hz units as mirrored in-repo).
//! - In-repo public-layout mirrors: `src/common/abi/src/wddm_args.rs`
//!   (`DxgkNodePerfData`, `DxgkAdapterPerfData`).
//! - Policy rows: `src/nvidia/src/gpu/nvml_policy_model.rs::policy_for`
//!   (generation reference defaults; values UNVERIFIED per SKU).
//! - Wiring rules: `docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md` §6 T2/T3
//!   and `docs/TASKMGR_GPU_TELEMETRY.md`.
//!
//! Current readings come only from live inputs; policy rows supply only
//! labelled maxima. Absent inputs remain `None` (the KMD maps them to
//! wire zero plus an availability-transition marker), never a policy
//! number presented as a measurement.

#[cfg(test)]
mod tests;

use super::{to_adapter_perfdata, AdapterPerfData, GpuTelemetrySnapshot};
use crate::gpu::nvml_policy_model::NvmlPolicy;

/// Logical values used to populate WDDM node performance information.
///
/// Mirrors `DXGK_NODE_PERFDATA` units (Hz for frequencies, mV for
/// voltages; `max_transition_latency` unit is unstated on the Learn
/// page). Every field is optional: `None` means no validated live
/// source backs the value and the KMD emits wire zero with an
/// availability marker, never a policy ceiling presented as a current
/// measurement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NodePerfData {
    /// Live current graphics clock sample in Hz; `None` when unavailable.
    pub frequency_hz: Option<u64>,
    /// Static policy graphics ceiling in Hz (POLICY, UNVERIFIED per SKU).
    pub max_frequency_hz: Option<u64>,
    /// Static policy graphics ceiling in Hz until an OC source exists.
    pub max_frequency_oc_hz: Option<u64>,
    /// Live voltage sample in mV; no pinned GSP-RM source yet.
    pub voltage_mv: Option<u32>,
    /// Live maximum voltage in mV; no pinned GSP-RM source yet.
    pub voltage_max_mv: Option<u32>,
    /// Live maximum OC voltage in mV; no pinned GSP-RM source yet.
    pub voltage_max_oc_mv: Option<u32>,
    /// Maximum transition latency (unit unstated on the Learn page).
    pub max_transition_latency: Option<u64>,
}

/// T2 builder (`docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md` §6/T2): map a
/// policy row plus an optional live graphics clock sample into
/// `DXGK_NODE_PERFDATA` logical values.
///
/// - `frequency_hz` comes ONLY from `live_graphics_khz`; `None` or a
///   zero sample is unavailable (never the policy ceiling).
/// - `max_frequency_hz` / `max_frequency_oc_hz` are the labelled policy
///   graphics ceiling (zero policy row -> unavailable). No OC source
///   exists yet, so the OC ceiling mirrors the policy maximum.
/// - Voltage and latency fields stay unavailable until a GSP-RM
///   telemetry source is pinned (open headers: `ctrl2080perf.h` /
///   `ctrl2080clk.h` additions would need their own clean-room audit;
///   see `docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md` §8 items 3 and 4).
pub fn node_perf_from(policy: &NvmlPolicy, live_graphics_khz: Option<u32>) -> NodePerfData {
    let frequency_hz = match live_graphics_khz {
        Some(khz) if khz != 0 => Some(u64::from(khz) * 1_000),
        _ => None,
    };
    let max_frequency_hz = match policy.clocks.graphics_max_khz {
        0 => None,
        khz => Some(u64::from(khz) * 1_000),
    };
    NodePerfData {
        frequency_hz,
        max_frequency_hz,
        // No OC source exists yet: the policy ceiling is the maximum,
        // never a measured current frequency.
        max_frequency_oc_hz: max_frequency_hz,
        voltage_mv: None,
        voltage_max_mv: None,
        voltage_max_oc_mv: None,
        max_transition_latency: None,
    }
}

/// Convert a live power draw and limit (mW) into `DXGK_ADAPTER_PERFDATA.Power`
/// (tenths of a percent: 1000 = 100%). Checked and fail-closed: `None` when
/// either input is absent, the limit is zero, or the result would overflow
/// the 32-bit wire field. Never substitutes a policy or default percent.
///
/// Formula per `docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md` §6/T3:
/// `power_tenths_percent = draw_mw * 1000 / limit_mw`.
pub fn power_tenths_percent(draw_mw: Option<u32>, limit_mw: Option<u32>) -> Option<u32> {
    let draw_mw = draw_mw?;
    let limit_mw = limit_mw?;
    if limit_mw == 0 {
        return None;
    }
    let scaled = u64::from(draw_mw).checked_mul(1_000)?;
    let tenths = scaled / u64::from(limit_mw);
    u32::try_from(tenths).ok()
}

/// T3 builder (`docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md` §6/T3):
/// assemble WDDM adapter performance values from a policy row plus live
/// telemetry snapshot fields.
///
/// - Current fields (memory frequency, fan RPM, power, temperature)
///   come only from live snapshot values; absent inputs stay `None`.
/// - `max_memory_frequency_hz` / `max_memory_frequency_oc_hz` use a
///   snapshot maximum if a validated live source supplied one, else
///   the labelled policy ceiling (zero policy row -> unavailable; the
///   OC ceiling mirrors the policy maximum until an OC source exists).
/// - Power percent is derived only when both draw and limit are present
///   (see [`power_tenths_percent`]); memory/PCIe bandwidth stay
///   unavailable until a cumulative-counter source is pinned
///   (`docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md` §8 item 10).
pub fn adapter_perfdata_from(
    policy: &NvmlPolicy,
    snapshot: &GpuTelemetrySnapshot,
) -> AdapterPerfData {
    let policy_max_memory_hz = match policy.clocks.memory_max_khz {
        0 => None,
        khz => Some(u64::from(khz) * 1_000),
    };
    let mut perf = to_adapter_perfdata(snapshot);
    if perf.max_memory_frequency_hz.is_none() {
        perf.max_memory_frequency_hz = policy_max_memory_hz;
    }
    if perf.max_memory_frequency_oc_hz.is_none() {
        // No OC source exists yet: mirror the labelled policy maximum.
        perf.max_memory_frequency_oc_hz = policy_max_memory_hz;
    }
    if perf.power_tenths_percent.is_none() {
        perf.power_tenths_percent =
            power_tenths_percent(snapshot.power_draw_mw, snapshot.power_limit_mw);
    }
    perf
}
