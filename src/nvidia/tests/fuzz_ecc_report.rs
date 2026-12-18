//! Deterministic robustness / honesty tests for the pure `ecc_report`
//! module (PT-5) plus a source pin that the local RM dispatcher still
//! refuses the ECC aggregate control instead of zero-filling healthy.
//! Offline `[V]` only; no hardware, no GPU, no KMD execution.

#[path = "support/source_pins.rs"]
mod source_pins;

use nv_win_core::gpu::ecc_report::{EccReport, EccReported};
use nv_win_core::gpu::nvml_policy_model::{EccCounters, EccState, EccStatus, EccVolatility};

struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn bool(&mut self) -> bool {
        (self.next_u64() & 1) != 0
    }
}

#[test]
fn fuzz_ecc_report_never_zero_fills_healthy_on_failure() {
    let mut rng = XorShift::new(0xECC0_0001);
    for _ in 0..4096 {
        let capability = match rng.next_u64() % 3 {
            0 => None,
            1 => Some(false),
            _ => Some(true),
        };
        let read = if rng.bool() {
            Some(EccCounters {
                volatile_single_bit: rng.next_u64(),
                volatile_double_bit: rng.next_u64(),
                aggregate_single_bit: rng.next_u64(),
                aggregate_double_bit: rng.next_u64(),
            })
        } else {
            None
        };
        let threshold = if rng.bool() {
            Some(rng.next_u64() as u32)
        } else {
            None
        };
        let report = EccReport::resolve(capability, read, threshold);
        match capability {
            None => assert_eq!(report, EccReport::Unavailable),
            Some(false) => assert_eq!(report, EccReport::Unsupported),
            Some(true) => match read {
                None => assert_eq!(report, EccReport::Unavailable),
                Some(counters) => {
                    let EccReport::Reported(data) = report else {
                        panic!("expected reported");
                    };
                    assert_eq!(data.counters(), counters);
                    let any_double =
                        counters.volatile_double_bit != 0 || counters.aggregate_double_bit != 0;
                    if data.status() == EccStatus::Healthy {
                        assert!(!any_double, "healthy claim with uncorrected error");
                    }
                    if data.status() == EccStatus::Degraded {
                        assert!(any_double);
                    }
                    // Totals are either exact checked sums or absent; never wrapped.
                    let expected_corrected = counters
                        .volatile_single_bit
                        .checked_add(counters.aggregate_single_bit);
                    let expected_uncorrected = counters
                        .volatile_double_bit
                        .checked_add(counters.aggregate_double_bit);
                    assert_eq!(data.total_corrected_errors(), expected_corrected);
                    assert_eq!(data.total_uncorrected_errors(), expected_uncorrected);
                    if expected_corrected.is_none() || expected_uncorrected.is_none() {
                        assert_eq!(data.totals(), None);
                    }
                }
            },
        }
    }
}

#[test]
fn fuzz_ecc_model_adapter_matches_counters_and_never_retires() {
    let mut rng = XorShift::new(0xECC0_0002);
    for _ in 0..2048 {
        let threshold = match rng.next_u64() % 4 {
            0 => 0,
            1 => 1,
            _ => (rng.next_u64() % 512) as u32,
        };
        let mut state = EccState::new(threshold);
        let mut iterations = 0u32;
        while iterations < 4 {
            let volatility = if rng.bool() {
                EccVolatility::Volatile
            } else {
                EccVolatility::Aggregate
            };
            let single = match rng.next_u64() % 4 {
                0 => u64::MAX,
                1 => 0,
                _ => rng.next_u64() % 7,
            };
            let double = match rng.next_u64() % 4 {
                0 => u64::MAX,
                1 => 0,
                _ => rng.next_u64() % 3,
            };
            let retired_before = state.retired_pages;
            let after = state.record(volatility, single, double);
            if after.is_ok() {
                // The model only retires on accepted double-bit deltas.
                assert!(state.retired_pages >= retired_before);
            }
            iterations += 1;
        }
        let before = state;
        let report = EccReport::reported_from_model_state(&state);
        // Adapter is read-only: model state is unchanged by reading it.
        assert_eq!(state, before);
        let EccReport::Reported(data) = report else {
            panic!("model adapter must produce Reported");
        };
        assert_eq!(data.counters(), state.counters);
        assert_eq!(data.status(), state.status());
        // No accessor exposes the model-policy retired-page count.
        let expected_threshold = if state.retirement_threshold == 0 {
            None
        } else {
            Some(state.retirement_threshold)
        };
        assert_eq!(data.retirement_threshold(), expected_threshold);
        // The type has no retired-page report field; verify the only
        // available report data is counters/status/threshold by copy.
        let _: EccReported = data;
    }
}

#[test]
fn fuzz_ecc_resolve_distinguishes_zero_reading_from_unavailable() {
    let zero = EccCounters::default();
    let reported = EccReport::resolve(Some(true), Some(zero), None);
    assert!(reported.is_reported());
    assert_eq!(reported.status(), Some(EccStatus::Healthy));
    assert_ne!(reported, EccReport::Unavailable);
    assert_ne!(reported, EccReport::Unsupported);
    assert_eq!(
        EccReport::resolve(None, Some(zero), None),
        EccReport::Unavailable
    );
    assert_eq!(
        EccReport::resolve(Some(true), None, None),
        EccReport::Unavailable
    );
}

#[test]
fn source_pin_local_dispatcher_ecc_remains_not_supported() {
    let source = source_pins::source("src/nvidia/src/rmapi/controls.rs");
    let start = source
        .find("cmd::NV2080_CTRL_CMD_ECC_GET_AGGREGATE_ERROR_COUNTS => {")
        .expect("ECC arm missing");
    let rest = &source[start..];
    let end = rest
        .find("cmd::NV90F1_CTRL_CMD_VASPACE_GET_GMMU_FORMAT")
        .expect("next arm missing");
    let arm = &rest[..end];
    assert!(
        arm.contains("NvStatus::NOT_SUPPORTED"),
        "ECC arm must stay refused"
    );
    assert!(
        !arm.contains("NvStatus::OK"),
        "ECC arm must not fabricate OK"
    );
    assert!(
        !arm.contains("params.fill(0)"),
        "ECC arm must leave caller params untouched on refusal"
    );
}
