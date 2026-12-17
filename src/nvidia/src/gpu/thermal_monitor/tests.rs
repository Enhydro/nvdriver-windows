//! Unit and property tests for the pure graded thermal/throttle monitor.
use super::*;
use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::nvml_policy_model::{evaluate_throttle, policy_for, ThrottleInputs};

const ALL_ARCHES: [ArchFamily; 11] = [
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

#[test]
fn absent_inputs_are_unknown_not_false() {
    let policy = policy_for(ArchFamily::Ampere);
    let snapshot = GpuTelemetrySnapshot::default();
    let report = ThrottleReport::from_policy_and_snapshot(&policy, &snapshot);
    assert_eq!(report.sw_thermal_slowdown, ReasonKnowledge::Unknown);
    assert_eq!(report.hw_thermal_slowdown, ReasonKnowledge::Unknown);
    assert_eq!(report.sw_power_cap, ReasonKnowledge::Unknown);
    // Mutant pin: feeding hw_slowdown=false / idle=false as Known(false)
    // must go RED; both live sources are unpinned in this WI.
    assert_eq!(report.hw_slowdown, ReasonKnowledge::Unknown);
    assert_eq!(report.idle, ReasonKnowledge::Unknown);
    assert_ne!(report.hw_slowdown, ReasonKnowledge::Known(false));
    assert_ne!(report.idle, ReasonKnowledge::Known(false));
    assert_eq!(
        report.policy_trip_slowdown_deci_c,
        Some(policy.thermal.slowdown_deci_c)
    );
    assert_eq!(
        report.policy_trip_shutdown_deci_c,
        Some(policy.thermal.shutdown_deci_c)
    );
    assert_eq!(report.active_mask(), 0);
}

#[test]
fn thermal_reasons_follow_policy_trips_with_saturating_compare() {
    let policy = policy_for(ArchFamily::Ada);
    let slowdown = policy.thermal.slowdown_deci_c;
    let shutdown = policy.thermal.shutdown_deci_c;
    for temp in [0u32, slowdown - 1] {
        let report = ThrottleReport::from_policy_and_snapshot(
            &policy,
            &GpuTelemetrySnapshot {
                temperature_deci_c: Some(temp),
                ..GpuTelemetrySnapshot::default()
            },
        );
        assert_eq!(report.sw_thermal_slowdown, ReasonKnowledge::Known(false));
        assert_eq!(report.hw_thermal_slowdown, ReasonKnowledge::Known(false));
        assert_eq!(report.active_mask(), 0);
    }
    for temp in [slowdown, shutdown - 1] {
        let report = ThrottleReport::from_policy_and_snapshot(
            &policy,
            &GpuTelemetrySnapshot {
                temperature_deci_c: Some(temp),
                ..GpuTelemetrySnapshot::default()
            },
        );
        assert_eq!(report.sw_thermal_slowdown, ReasonKnowledge::Known(true));
        assert_eq!(report.hw_thermal_slowdown, ReasonKnowledge::Known(false));
    }
    for temp in [shutdown, u32::MAX] {
        let report = ThrottleReport::from_policy_and_snapshot(
            &policy,
            &GpuTelemetrySnapshot {
                temperature_deci_c: Some(temp),
                ..GpuTelemetrySnapshot::default()
            },
        );
        assert_eq!(report.sw_thermal_slowdown, ReasonKnowledge::Known(true));
        assert_eq!(report.hw_thermal_slowdown, ReasonKnowledge::Known(true));
        assert_eq!(
            report.active_mask(),
            THROTTLE_REASON_SW_THERMAL_SLOWDOWN | THROTTLE_REASON_HW_THERMAL_SLOWDOWN
        );
    }
}

#[test]
fn power_cap_requires_both_live_draw_and_live_limit() {
    let policy = policy_for(ArchFamily::Ampere);
    let cases = [
        (Some(100), None, ReasonKnowledge::Unknown),
        (None, Some(100), ReasonKnowledge::Unknown),
        (None, None, ReasonKnowledge::Unknown),
        (Some(0), Some(0), ReasonKnowledge::Known(false)),
        (Some(100), Some(100), ReasonKnowledge::Known(false)),
        (Some(101), Some(100), ReasonKnowledge::Known(true)),
        (
            Some(u32::MAX),
            Some(u32::MAX),
            ReasonKnowledge::Known(false),
        ),
        (Some(u32::MAX), Some(0), ReasonKnowledge::Known(true)),
    ];
    for (draw, limit, want) in cases {
        let report = ThrottleReport::from_policy_and_snapshot(
            &policy,
            &GpuTelemetrySnapshot {
                power_draw_mw: draw,
                power_limit_mw: limit,
                ..GpuTelemetrySnapshot::default()
            },
        );
        assert_eq!(report.sw_power_cap, want, "draw={draw:?} limit={limit:?}");
        assert_eq!(
            report.active_mask() & THROTTLE_REASON_SW_POWER_CAP != 0,
            want == ReasonKnowledge::Known(true)
        );
    }
}

#[test]
fn zero_policy_row_marks_everything_unknown_even_with_inputs() {
    let policy = policy_for(ArchFamily::Rubin);
    let snapshot = GpuTelemetrySnapshot {
        temperature_deci_c: Some(u32::MAX),
        power_draw_mw: Some(u32::MAX),
        power_limit_mw: Some(0),
        ..GpuTelemetrySnapshot::default()
    };
    let report = ThrottleReport::from_policy_and_snapshot(&policy, &snapshot);
    assert_eq!(report.sw_thermal_slowdown, ReasonKnowledge::Unknown);
    assert_eq!(report.hw_thermal_slowdown, ReasonKnowledge::Unknown);
    assert_eq!(report.sw_power_cap, ReasonKnowledge::Unknown);
    assert_eq!(report.hw_slowdown, ReasonKnowledge::Unknown);
    assert_eq!(report.idle, ReasonKnowledge::Unknown);
    assert_eq!(report.policy_trip_slowdown_deci_c, None);
    assert_eq!(report.policy_trip_shutdown_deci_c, None);
    assert_eq!(report.active_mask(), 0);
}

#[test]
fn active_mask_matches_evaluate_throttle_for_all_known_input_combinations() {
    let policy = policy_for(ArchFamily::Ada);
    let temps = [
        None,
        Some(0),
        Some(849),
        Some(850),
        Some(949),
        Some(950),
        Some(u32::MAX),
    ];
    let draws = [None, Some(0), Some(100), Some(u32::MAX)];
    let limits = [None, Some(0), Some(100), Some(u32::MAX)];
    for temp in temps {
        for draw in draws {
            for limit in limits {
                let snapshot = GpuTelemetrySnapshot {
                    temperature_deci_c: temp,
                    power_draw_mw: draw,
                    power_limit_mw: limit,
                    ..GpuTelemetrySnapshot::default()
                };
                let report = ThrottleReport::from_policy_and_snapshot(&policy, &snapshot);
                let expected = evaluate_throttle(
                    policy.thermal,
                    ThrottleInputs {
                        temperature_deci_c: temp,
                        power_draw_mw: draw,
                        power_limit_mw: limit,
                        hw_slowdown: false,
                        idle: false,
                    },
                );
                assert_eq!(
                    report.active_mask(),
                    expected,
                    "temp={temp:?} draw={draw:?} limit={limit:?}"
                );
                if temp.is_none() {
                    assert_eq!(report.sw_thermal_slowdown, ReasonKnowledge::Unknown);
                    assert_eq!(report.hw_thermal_slowdown, ReasonKnowledge::Unknown);
                }
                if draw.is_none() || limit.is_none() {
                    assert_eq!(report.sw_power_cap, ReasonKnowledge::Unknown);
                }
            }
        }
    }
}

#[test]
fn random_snapshots_never_claim_known_without_inputs() {
    let mut state = 0x9e37_79b9_7f4a_7c15u64;
    let mut next = || {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (state >> 33) as u32
    };
    for _ in 0..4_000 {
        let arch = ALL_ARCHES[(next() as usize) % ALL_ARCHES.len()];
        let policy = policy_for(arch);
        let temp = match next() % 4 {
            0 => None,
            _ => Some([0, 849, 850, 950, u32::MAX][(next() as usize) % 5]),
        };
        let draw = match next() % 3 {
            0 => None,
            _ => Some(next()),
        };
        let limit = match next() % 3 {
            0 => None,
            _ => Some(next()),
        };
        let snapshot = GpuTelemetrySnapshot {
            temperature_deci_c: temp,
            power_draw_mw: draw,
            power_limit_mw: limit,
            ..GpuTelemetrySnapshot::default()
        };
        let report = ThrottleReport::from_policy_and_snapshot(&policy, &snapshot);
        assert_eq!(report.hw_slowdown, ReasonKnowledge::Unknown);
        assert_eq!(report.idle, ReasonKnowledge::Unknown);
        if !policy.power.present() {
            assert_eq!(report.sw_thermal_slowdown, ReasonKnowledge::Unknown);
            assert_eq!(report.hw_thermal_slowdown, ReasonKnowledge::Unknown);
            assert_eq!(report.sw_power_cap, ReasonKnowledge::Unknown);
            assert_eq!(report.policy_trip_slowdown_deci_c, None);
            assert_eq!(report.policy_trip_shutdown_deci_c, None);
            assert_eq!(report.active_mask(), 0);
            continue;
        }
        if temp.is_none() {
            assert_eq!(report.sw_thermal_slowdown, ReasonKnowledge::Unknown);
            assert_eq!(report.hw_thermal_slowdown, ReasonKnowledge::Unknown);
        } else {
            assert!(matches!(
                report.sw_thermal_slowdown,
                ReasonKnowledge::Known(_)
            ));
            assert!(matches!(
                report.hw_thermal_slowdown,
                ReasonKnowledge::Known(_)
            ));
        }
        if draw.is_none() || limit.is_none() {
            assert_eq!(report.sw_power_cap, ReasonKnowledge::Unknown);
        } else {
            assert!(matches!(report.sw_power_cap, ReasonKnowledge::Known(_)));
        }
        let expected = evaluate_throttle(
            policy.thermal,
            ThrottleInputs {
                temperature_deci_c: temp,
                power_draw_mw: draw,
                power_limit_mw: limit,
                hw_slowdown: false,
                idle: false,
            },
        );
        assert_eq!(report.active_mask(), expected);
    }
}
