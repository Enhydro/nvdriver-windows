//! Availability-transition klog markers for WDDM performance data.
//!
//! `DXGK_NODE_PERFDATA` / `DXGK_ADAPTER_PERFDATA` carry no validity
//! bits, so a wire zero could mean a real zero reading or an absent
//! live source. These helpers record availability transitions only
//! (field `a=1` unavailable, `a=0` live, field `b=value` at the
//! transition) using the shared change-filtered klog emitter.
//!
//! Clean-room provenance:
//! - `docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md` §3 rule 2 and §6 T2/T3
//!   (availability markers instead of fabricated currents).
//! - MS Learn `DXGK_NODE_PERFDATA` / `DXGK_ADAPTER_PERFDATA`
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_node_perfdata>
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmdt/ns-d3dkmdt-_dxgk_adapter_perfdata>
//!   (wire structs have no validity field).
//! - Pure logical value types in `nv-win-core`
//!   `src/nvidia/src/gpu/telemetry/perf.rs` (`NodePerfData`,
//!   `AdapterPerfData`).

use super::record_if_changed;

/// Records a transition-only availability marker for one wire perf-data
/// current (`docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md` §3 rule 2,
/// §6 T2/T3): field `a=1` unavailable / `a=0` live, field `b=value` at
/// the transition. The caller supplies a dedicated static slot.
fn record_perf_availability(
    last: &core::sync::atomic::AtomicU64,
    tag: &'static [u8],
    value: Option<u64>,
) {
    let unavailable = u64::from(value.is_none());
    record_if_changed(
        last,
        tag,
        unavailable,
        unavailable,
        value.unwrap_or(0),
        0,
        0,
    );
}

/// T2 availability marker for `DXGK_NODE_PERFDATA.Frequency` (Hz).
pub(super) fn record_node_perf_availability(node: &nv_win_core::gpu::telemetry::NodePerfData) {
    static NODE_AVAIL_LAST: core::sync::atomic::AtomicU64 =
        core::sync::atomic::AtomicU64::new(u64::MAX);
    record_perf_availability(&NODE_AVAIL_LAST, b"KdNodeNF", node.frequency_hz);
}

/// T3 availability markers for the live-only `DXGK_ADAPTER_PERFDATA`
/// currents: temperature (deci-C, existing `KdTempNA`), memory frequency
/// (Hz), power (tenths of a percent), and fan RPM.
pub(super) fn record_adapter_perf_availability(
    temp_deci_c: Option<u32>,
    perf: &nv_win_core::gpu::telemetry::AdapterPerfData,
) {
    static TEMP_AVAIL_LAST: core::sync::atomic::AtomicU64 =
        core::sync::atomic::AtomicU64::new(u64::MAX);
    static MEM_AVAIL_LAST: core::sync::atomic::AtomicU64 =
        core::sync::atomic::AtomicU64::new(u64::MAX);
    static PWR_AVAIL_LAST: core::sync::atomic::AtomicU64 =
        core::sync::atomic::AtomicU64::new(u64::MAX);
    static FAN_AVAIL_LAST: core::sync::atomic::AtomicU64 =
        core::sync::atomic::AtomicU64::new(u64::MAX);
    record_perf_availability(&TEMP_AVAIL_LAST, b"KdTempNA", temp_deci_c.map(u64::from));
    record_perf_availability(&MEM_AVAIL_LAST, b"KdMemNA", perf.memory_frequency_hz);
    record_perf_availability(
        &PWR_AVAIL_LAST,
        b"KdPwrNA",
        perf.power_tenths_percent.map(u64::from),
    );
    record_perf_availability(&FAN_AVAIL_LAST, b"KdFanNA", perf.fan_rpm.map(u64::from));
}
