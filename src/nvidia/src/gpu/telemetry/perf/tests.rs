//! Unit tests for the pure PT-2 performance-data builders.
//!
//! Offline `[V]` only: synthetic policy/snapshot values, no GSP/MMIO.

use super::*;
use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::nvml_policy_model::policy_for;

#[test]
fn node_perf_from_separates_live_current_from_policy_ceiling() {
    let ampere = policy_for(ArchFamily::Ampere);
    let expected_max = Some(u64::from(ampere.clocks.graphics_max_khz) * 1_000);

    let live = node_perf_from(&ampere, Some(1_650_000));
    assert_eq!(live.frequency_hz, Some(1_650_000_000));
    assert_eq!(live.max_frequency_hz, expected_max);
    assert_eq!(live.max_frequency_oc_hz, expected_max);
    assert_eq!(live.voltage_mv, None);
    assert_eq!(live.voltage_max_mv, None);
    assert_eq!(live.voltage_max_oc_mv, None);
    assert_eq!(live.max_transition_latency, None);

    let unavailable = node_perf_from(&ampere, None);
    assert_eq!(unavailable.frequency_hz, None);
    assert_eq!(unavailable.max_frequency_hz, expected_max);
    assert_eq!(unavailable.max_frequency_oc_hz, expected_max);
    assert_eq!(node_perf_from(&ampere, Some(0)).frequency_hz, None);

    // Rubin zero row: no policy ceiling and no live sample -> all None.
    let rubin = policy_for(ArchFamily::Rubin);
    assert_eq!(node_perf_from(&rubin, None), NodePerfData::default());
    assert_eq!(
        node_perf_from(&rubin, Some(1_800_000)).frequency_hz,
        Some(1_800_000_000)
    );
    assert_eq!(
        node_perf_from(&rubin, Some(1_800_000)).max_frequency_hz,
        None
    );
}

#[test]
fn power_tenths_percent_is_checked_and_unavailable_on_missing_inputs() {
    assert_eq!(power_tenths_percent(Some(0), Some(575_000)), Some(0));
    assert_eq!(
        power_tenths_percent(Some(575_000), Some(575_000)),
        Some(1000)
    );
    assert_eq!(power_tenths_percent(Some(90_000), Some(250_000)), Some(360));
    // draw * 1000 / 1 overflows the 32-bit wire field -> unavailable.
    assert_eq!(power_tenths_percent(Some(u32::MAX), Some(1)), None);
    // Missing draw/limit or zero limit -> unavailable, never a default.
    assert_eq!(power_tenths_percent(Some(90_000), None), None);
    assert_eq!(power_tenths_percent(None, Some(250_000)), None);
    assert_eq!(power_tenths_percent(Some(90_000), Some(0)), None);
    assert_eq!(power_tenths_percent(None, None), None);
}

#[test]
fn adapter_perfdata_from_keeps_current_live_and_maxima_policy() {
    let ampere = policy_for(ArchFamily::Ampere);
    let policy_max = Some(u64::from(ampere.clocks.memory_max_khz) * 1_000);

    let absent = adapter_perfdata_from(&ampere, &GpuTelemetrySnapshot::default());
    assert_eq!(absent.memory_frequency_hz, None);
    assert_eq!(absent.max_memory_frequency_hz, policy_max);
    assert_eq!(absent.max_memory_frequency_oc_hz, policy_max);
    assert_eq!(absent.memory_bandwidth_bytes, None);
    assert_eq!(absent.pcie_bandwidth_bytes, None);
    assert_eq!(absent.fan_rpm, None);
    assert_eq!(absent.power_tenths_percent, None);
    assert_eq!(absent.temperature_deci_c, None);

    let snapshot = GpuTelemetrySnapshot {
        temperature_deci_c: Some(420),
        memory_clock_khz: Some(7_000_000),
        fan_rpm: Some(1240),
        power_draw_mw: Some(90_000),
        power_limit_mw: Some(250_000),
        ..GpuTelemetrySnapshot::default()
    };
    let live = adapter_perfdata_from(&ampere, &snapshot);
    assert_eq!(live.memory_frequency_hz, Some(7_000_000_000));
    assert_eq!(live.max_memory_frequency_hz, policy_max);
    assert_eq!(live.max_memory_frequency_oc_hz, policy_max);
    assert_eq!(live.fan_rpm, Some(1240));
    assert_eq!(live.power_tenths_percent, Some(360));
    assert_eq!(live.temperature_deci_c, Some(420));

    // A live draw without a limit cannot produce a percent.
    let no_limit = GpuTelemetrySnapshot {
        power_draw_mw: Some(90_000),
        ..GpuTelemetrySnapshot::default()
    };
    assert_eq!(
        adapter_perfdata_from(&ampere, &no_limit).power_tenths_percent,
        None
    );

    // Rubin zero row: policy maxima stay unavailable.
    let rubin = policy_for(ArchFamily::Rubin);
    assert_eq!(
        adapter_perfdata_from(&rubin, &GpuTelemetrySnapshot::default()),
        AdapterPerfData::default()
    );
}
