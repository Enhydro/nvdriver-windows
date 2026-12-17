use super::*;
use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::telemetry::GpuTelemetrySnapshot;

const ALL_ARCHES: [ArchFamily; 10] = [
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
];

#[test]
fn policy_rows_well_formed_and_rubin_zeroed() {
    // [V] Every non-Rubin row has an ordered power range and positive
    // thermal trips; Rubin is the explicit zeroed/UNVERIFIED row.
    for arch in ALL_ARCHES {
        let policy = policy_for(arch);
        assert_eq!(policy.arch, arch);
        assert!(policy.power.present());
        assert!(policy.power.min_mw <= policy.power.default_mw);
        assert!(policy.power.default_mw <= policy.power.max_mw);
        assert!(policy.thermal.slowdown_deci_c < policy.thermal.shutdown_deci_c);
        assert!(policy.max_pcie_gen.is_some());
        assert!(policy.clocks.graphics_max_khz > 0);
        assert!(policy.clocks.memory_max_khz > 0);
    }
    let rubin = policy_for(ArchFamily::Rubin);
    assert!(!rubin.power.present());
    assert_eq!(rubin.max_pcie_gen, None);
    assert_eq!(rubin.clocks.graphics_max_khz, 0);
}

#[test]
fn power_clamp_passes_in_range_and_bounds_out_of_range() {
    // [V] Unlock parity: in-range requests are untouched; only the
    // policy bounds themselves clamp.
    let policy = policy_for(ArchFamily::Ada).power;
    assert_eq!(
        clamp_power_limit(policy.default_mw, policy),
        Some(policy.default_mw)
    );
    assert_eq!(
        clamp_power_limit(policy.min_mw, policy),
        Some(policy.min_mw)
    );
    assert_eq!(
        clamp_power_limit(policy.max_mw, policy),
        Some(policy.max_mw)
    );
    assert_eq!(
        clamp_power_limit(policy.min_mw - 1, policy),
        Some(policy.min_mw)
    );
    assert_eq!(
        clamp_power_limit(policy.max_mw + 1, policy),
        Some(policy.max_mw)
    );
    assert_eq!(
        clamp_power_limit(123_456, policy_for(ArchFamily::Rubin).power),
        None
    );
    // No hidden cap below the policy max on any generation.
    for arch in ALL_ARCHES {
        let row = policy_for(arch).power;
        assert_eq!(clamp_power_limit(row.max_mw, row), Some(row.max_mw));
    }
}

#[test]
fn pstate_range_and_clock_domain_mapping() {
    // [V] P0..P15 parse; P16+ rejected. RUSD domain order per cl00de.h.
    assert_eq!(PState::new(0).map(|state| state.index()), Some(0));
    assert_eq!(PState::new(15).map(|state| state.index()), Some(15));
    assert_eq!(PState::new(16), None);
    assert_eq!(PState::from_raw(8).map(|state| state.index()), Some(8));
    assert_eq!(PState::from_raw(16), None);
    assert_eq!(ClockDomain::Graphics.rusd_index(), 0);
    assert_eq!(ClockDomain::Memory.rusd_index(), 1);
    assert_eq!(ClockDomain::Video.rusd_index(), 2);
    assert_eq!(ClockDomain::Sm.rusd_index(), 3);
    assert_eq!(ClockDomain::from_rusd(2), Some(ClockDomain::Video));
    assert_eq!(ClockDomain::from_rusd(4), None);
    for domain in ClockDomain::ALL {
        assert_eq!(ClockDomain::from_rusd(domain.rusd_index()), Some(domain));
    }
}

#[test]
fn pcie_generation_rates_widths_and_arch_ceilings() {
    // [V] Rate table and bandwidth arithmetic; per-arch ceilings.
    assert_eq!(PcieGen::Gen1.bandwidth_gbit_s(16), 40);
    assert_eq!(PcieGen::Gen3.bandwidth_gbit_s(16), 128);
    assert_eq!(PcieGen::Gen4.bandwidth_gbit_s(16), 256);
    assert_eq!(PcieGen::Gen5.bandwidth_gbit_s(16), 512);
    assert_eq!(PcieGen::Gen5.bandwidth_gbit_s(8), 256);
    assert_eq!(PcieGen::from_speed_code(3), Some(PcieGen::Gen3));
    assert_eq!(PcieGen::from_speed_code(6), None, "Gen6+ not modeled");
    assert_eq!(
        policy_for(ArchFamily::Maxwell1).max_pcie_gen,
        Some(PcieGen::Gen3)
    );
    assert_eq!(
        policy_for(ArchFamily::Ada).max_pcie_gen,
        Some(PcieGen::Gen4)
    );
    assert_eq!(
        policy_for(ArchFamily::Blackwell2).max_pcie_gen,
        Some(PcieGen::Gen5)
    );
}

#[test]
fn throttle_evaluator_sets_header_bits() {
    // [V] Bit positions follow cl00de.h (idle=0, sw power cap=2,
    // hw slowdown=3, sw thermal=5, hw thermal=6).
    let thermal = ThermalPolicy {
        slowdown_deci_c: 850,
        shutdown_deci_c: 950,
        acoustic_deci_c: None,
    };
    let idle = ThrottleInputs {
        idle: true,
        ..ThrottleInputs::default()
    };
    assert_eq!(evaluate_throttle(thermal, idle), THROTTLE_REASON_GPU_IDLE);

    let warm = ThrottleInputs {
        temperature_deci_c: Some(900),
        ..ThrottleInputs::default()
    };
    assert_eq!(
        evaluate_throttle(thermal, warm),
        THROTTLE_REASON_SW_THERMAL_SLOWDOWN
    );

    let hot = ThrottleInputs {
        temperature_deci_c: Some(950),
        ..ThrottleInputs::default()
    };
    assert_eq!(
        evaluate_throttle(thermal, hot),
        THROTTLE_REASON_SW_THERMAL_SLOWDOWN | THROTTLE_REASON_HW_THERMAL_SLOWDOWN
    );

    let over_power = ThrottleInputs {
        power_draw_mw: Some(400_001),
        power_limit_mw: Some(400_000),
        ..ThrottleInputs::default()
    };
    assert_eq!(
        evaluate_throttle(thermal, over_power),
        THROTTLE_REASON_SW_POWER_CAP
    );

    let busy_and_slow = ThrottleInputs {
        hw_slowdown: true,
        idle: true,
        ..ThrottleInputs::default()
    };
    assert_eq!(
        evaluate_throttle(thermal, busy_and_slow),
        THROTTLE_REASON_HW_SLOWDOWN,
        "idle bit does not combine with active reasons in this model"
    );

    assert_eq!(evaluate_throttle(thermal, ThrottleInputs::default()), 0);
}

#[test]
fn clock_clamp_respects_domain_and_thermal_caps() {
    // [V] Domain ceiling always applies; the slowdown cap applies only
    // while a thermal bit is active.
    let limits = policy_for(ArchFamily::Ada).clocks;
    let requested = limits.graphics_max_khz + 500_000;
    assert_eq!(
        clamp_clock_khz(requested, ClockDomain::Graphics, limits, 0, 1_000_000),
        limits.graphics_max_khz
    );
    assert_eq!(
        clamp_clock_khz(
            requested,
            ClockDomain::Graphics,
            limits,
            THROTTLE_REASON_SW_THERMAL_SLOWDOWN,
            1_000_000
        ),
        1_000_000
    );
    assert_eq!(
        clamp_clock_khz(1_650_000, ClockDomain::Sm, limits, 0, 1_000_000),
        1_650_000
    );
    assert_eq!(
        clamp_clock_khz(1_650_000, ClockDomain::Memory, limits, 0, 1_000_000),
        limits.memory_max_khz.min(1_650_000)
    );
}

#[test]
fn ecc_accounting_threshold_and_volatile_reset() {
    // [V] Volatile vs aggregate counters, retired-page policy at the
    // threshold, and reset_volatile preserving aggregate state.
    let mut ecc = EccState::new(3);
    assert_eq!(ecc.status(), EccStatus::Healthy);
    assert_eq!(
        ecc.record(EccVolatility::Volatile, 2, 0),
        Ok(EccStatus::Healthy)
    );
    assert_eq!(ecc.counters.volatile_single_bit, 2);
    assert_eq!(
        ecc.record(EccVolatility::Aggregate, 1, 1),
        Ok(EccStatus::Degraded)
    );
    assert_eq!(ecc.counters.aggregate_double_bit, 1);
    assert_eq!(ecc.retired_pages, 1);
    ecc.record(EccVolatility::Volatile, 0, 1).unwrap();
    assert_eq!(ecc.retired_pages, 2);
    assert_eq!(
        ecc.record(EccVolatility::Aggregate, 0, 1),
        Ok(EccStatus::RetirementThresholdExceeded)
    );
    assert_eq!(ecc.retired_pages, 3);

    ecc.reset_volatile();
    assert_eq!(ecc.counters.volatile_single_bit, 0);
    assert_eq!(ecc.counters.volatile_double_bit, 0);
    assert_eq!(ecc.counters.aggregate_single_bit, 1);
    assert_eq!(ecc.counters.aggregate_double_bit, 2);
    assert_eq!(
        ecc.retired_pages, 3,
        "retired pages persist across volatile reset"
    );
    assert_eq!(ecc.status(), EccStatus::RetirementThresholdExceeded);

    // Zero threshold never triggers the retirement status.
    let mut no_threshold = EccState::new(0);
    assert_eq!(
        no_threshold.record(EccVolatility::Aggregate, 0, 5),
        Ok(EccStatus::Degraded)
    );
}

#[test]
fn ecc_overflow_fails_closed_without_partial_update() {
    // [V] Counter overflow errors and leaves prior state intact where
    // the failing delta was not applied.
    let mut ecc = EccState::new(100);
    ecc.record(EccVolatility::Volatile, u64::MAX - 1, 0)
        .unwrap();
    assert_eq!(
        ecc.record(EccVolatility::Volatile, 2, 0),
        Err(NvmlPolicyError::ArithmeticOverflow)
    );
    assert_eq!(ecc.counters.volatile_single_bit, u64::MAX - 1);
}

#[test]
fn pstate_reply_decoder_accepts_only_single_low_bit() {
    // [V] Fail-closed intersection: exactly one bit within 0..=15.
    for index in 0..=15u8 {
        assert_eq!(
            decode_pstate_reply(1u32 << index).map(PState::index),
            Some(index)
        );
    }
    for rejected in [
        0u32,
        3,
        1 << 16,
        (1 << 15) | (1 << 14),
        u32::MAX,
        0x8000_0001,
        0x0001_0001,
    ] {
        assert_eq!(decode_pstate_reply(rejected), None, "mask={rejected:#x}");
    }
}

#[test]
fn power_limit_report_separates_live_from_policy_and_zero_row() {
    // [V] Live limit is current; policy bounds stay labeled; no promotion.
    let ampere = policy_for(ArchFamily::Ampere);
    let live = power_limit_report(&ampere, Some(275_000));
    assert_eq!(live.current_mw, Some(275_000));
    assert_eq!(live.source, PowerLimitSource::Live);
    assert_eq!(live.policy_min_mw, Some(ampere.power.min_mw));
    assert_eq!(live.policy_default_mw, Some(ampere.power.default_mw));
    assert_eq!(live.policy_max_mw, Some(ampere.power.max_mw));

    let policy_only = power_limit_report(&ampere, None);
    assert_eq!(policy_only.current_mw, None);
    assert_eq!(policy_only.source, PowerLimitSource::PolicyDefault);
    assert_eq!(policy_only.policy_default_mw, Some(ampere.power.default_mw));

    let rubin = policy_for(ArchFamily::Rubin);
    let unavailable = power_limit_report(&rubin, None);
    assert_eq!(unavailable.current_mw, None);
    assert_eq!(unavailable.source, PowerLimitSource::Unavailable);
    assert_eq!(unavailable.policy_min_mw, None);
    assert_eq!(unavailable.policy_default_mw, None);
    assert_eq!(unavailable.policy_max_mw, None);

    let rubin_live = power_limit_report(&rubin, Some(100_000));
    assert_eq!(rubin_live.current_mw, Some(100_000));
    assert_eq!(rubin_live.source, PowerLimitSource::Live);
    assert_eq!(rubin_live.policy_min_mw, None);
    assert_eq!(rubin_live.policy_default_mw, None);
    assert_eq!(rubin_live.policy_max_mw, None);
}

#[test]
fn report_from_snapshot_seam() {
    // [V] Snapshot fields flow into the report; PCIe codes decode per
    // ctrl2080bus.h (3 = 8 GT/s Gen3, width_code = lane count).
    let snapshot = GpuTelemetrySnapshot {
        temperature_deci_c: Some(900),
        power_draw_mw: Some(500_000),
        graphics_clock_khz: Some(1_800_000),
        memory_clock_khz: Some(10_000_000),
        pcie_link_speed_code: Some(3),
        pcie_link_width_lanes: Some(16),
        ..GpuTelemetrySnapshot::default()
    };
    let ada = policy_for(ArchFamily::Ada);
    let report = report_from_snapshot(ArchFamily::Ada, &snapshot, false, false);
    assert_eq!(report.arch, ArchFamily::Ada);
    assert_eq!(report.temperature_deci_c, Some(900));
    assert_eq!(
        report.throttle_mask & THROTTLE_REASON_SW_THERMAL_SLOWDOWN,
        THROTTLE_REASON_SW_THERMAL_SLOWDOWN
    );
    assert_eq!(
        report.effective_power_limit_mw, None,
        "snapshot without a limit must not promote the policy default"
    );
    assert_eq!(report.power_limit_source, PowerLimitSource::PolicyDefault);
    assert_eq!(report.policy_power_limit.current_mw, None);
    assert_eq!(
        report.policy_power_limit.policy_default_mw,
        Some(ada.power.default_mw)
    );
    assert!(
        report.throttle_mask & THROTTLE_REASON_SW_POWER_CAP == 0,
        "SW power cap needs a live limit; policy default is not a limit"
    );
    assert_eq!(report.pcie_gen, Some(PcieGen::Gen3));
    assert_eq!(report.pcie_bandwidth_gbit_s, Some(128));

    // Snapshot-provided limit is live and wins; idle sets only the idle bit.
    let idle_snapshot = GpuTelemetrySnapshot {
        power_limit_mw: Some(123_000),
        ..GpuTelemetrySnapshot::default()
    };
    let idle_report = report_from_snapshot(ArchFamily::Pascal, &idle_snapshot, false, true);
    assert_eq!(idle_report.effective_power_limit_mw, Some(123_000));
    assert_eq!(idle_report.power_limit_source, PowerLimitSource::Live);
    assert_eq!(idle_report.policy_power_limit.current_mw, Some(123_000));
    assert_eq!(idle_report.throttle_mask, THROTTLE_REASON_GPU_IDLE);
    assert_eq!(idle_report.pcie_gen, None);

    // Draw above a live limit sets SW power cap.
    let over_power = GpuTelemetrySnapshot {
        power_draw_mw: Some(124_000),
        power_limit_mw: Some(123_000),
        ..GpuTelemetrySnapshot::default()
    };
    assert!(
        report_from_snapshot(ArchFamily::Pascal, &over_power, false, false).throttle_mask
            & THROTTLE_REASON_SW_POWER_CAP
            != 0
    );

    // Unknown future speed codes decode to None instead of panicking.
    let future = GpuTelemetrySnapshot {
        pcie_link_speed_code: Some(6),
        pcie_link_width_lanes: Some(16),
        ..GpuTelemetrySnapshot::default()
    };
    assert_eq!(
        report_from_snapshot(ArchFamily::Ada, &future, true, false).pcie_gen,
        None
    );
}
