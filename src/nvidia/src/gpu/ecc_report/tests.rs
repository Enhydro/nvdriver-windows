use super::super::nvml_policy_model::EccVolatility;
use super::*;

fn zero_counts() -> EccCounters {
    EccCounters::default()
}

#[test]
fn tri_state_discriminants_are_distinct() {
    let unsupported = EccReport::unsupported();
    let unknown = EccReport::capability_unknown();
    let failed = EccReport::unavailable();
    let reported = EccReport::reported(zero_counts(), None);

    assert_ne!(unsupported, unknown);
    assert_ne!(unsupported, failed);
    assert_ne!(unsupported, reported);
    assert_ne!(unknown, reported);
    assert!(unsupported.is_unsupported() && !unsupported.is_unavailable());
    assert!(unknown.is_unavailable() && !unknown.is_reported());
    assert!(reported.is_reported() && !reported.is_unavailable());
    assert_eq!(reported.status(), Some(EccStatus::Healthy));
    assert_eq!(unsupported.status(), None);
    assert_eq!(unknown.counters(), None);
    assert_eq!(reported.counters(), Some(zero_counts()));
}

#[test]
fn unknown_capability_never_zero_fills_healthy() {
    // A zero buffer must not become a healthy report when capability is
    // unknown or the read failed.
    assert_eq!(EccReport::capability_unknown(), EccReport::Unavailable);
    assert_eq!(
        EccReport::resolve(None, Some(zero_counts()), None),
        EccReport::Unavailable
    );
    assert_eq!(
        EccReport::resolve(Some(true), None, None),
        EccReport::Unavailable
    );
    assert_eq!(
        EccReport::resolve(Some(false), Some(zero_counts()), None),
        EccReport::Unsupported
    );
    assert_eq!(
        EccReport::resolve(Some(true), Some(zero_counts()), Some(16)),
        EccReport::reported(zero_counts(), Some(16))
    );
    // A genuine all-zero read is reported and distinguishable from absence.
    assert_ne!(
        EccReport::resolve(Some(true), Some(zero_counts()), None),
        EccReport::Unavailable
    );
}

#[test]
fn threshold_unknown_degrades_only_on_double_bit_errors() {
    let single_only = EccCounters {
        volatile_single_bit: 7,
        aggregate_single_bit: 9,
        ..EccCounters::default()
    };
    let report = EccReport::reported(single_only, None);
    assert_eq!(report.status(), Some(EccStatus::Healthy));

    let double_volatile = EccCounters {
        volatile_double_bit: 1,
        ..EccCounters::default()
    };
    let report = EccReport::reported(double_volatile, None);
    assert_eq!(report.status(), Some(EccStatus::Degraded));

    let double_aggregate = EccCounters {
        aggregate_double_bit: u64::MAX,
        ..EccCounters::default()
    };
    assert_eq!(
        EccReport::reported(double_aggregate, None).status(),
        Some(EccStatus::Degraded)
    );

    // Zero threshold is the same as unknown, not a threshold of zero.
    let report = EccReport::reported(double_volatile, Some(0));
    let EccReport::Reported(data) = report else {
        panic!("expected reported");
    };
    assert_eq!(data.retirement_threshold(), None);
    assert_eq!(data.status(), EccStatus::Degraded);
}

#[test]
fn model_state_adapter_exposes_no_retired_count() {
    let mut state = EccState::new(2);
    state.record(EccVolatility::Aggregate, 1, 1).unwrap();
    let report = EccReport::reported_from_model_state(&state);
    let EccReport::Reported(data) = report else {
        panic!("expected reported");
    };
    assert_eq!(data.counters(), state.counters);
    assert_eq!(data.status(), EccStatus::Degraded);
    assert_eq!(data.retirement_threshold(), Some(2));
    // The state's model-policy retired_pages (1) is not exposed.
    assert_eq!(state.retired_pages, 1);

    let mut reached = EccState::new(1);
    reached.record(EccVolatility::Aggregate, 0, 1).unwrap();
    let report = EccReport::reported_from_model_state(&reached);
    let EccReport::Reported(data) = report else {
        panic!("expected reported");
    };
    assert_eq!(data.status(), EccStatus::RetirementThresholdExceeded);
}

#[test]
fn validated_constructor_rejects_dishonest_states() {
    let double = EccCounters {
        volatile_double_bit: 1,
        ..EccCounters::default()
    };
    // Never encode "healthy" while an uncorrected error is present.
    assert_eq!(
        EccReport::reported_validated(double, EccStatus::Healthy, None),
        None
    );
    assert_eq!(
        EccReport::reported_validated(double, EccStatus::Degraded, None),
        Some(EccReport::reported(double, None))
    );
    // Never claim the retirement threshold is exceeded without a known
    // non-zero threshold label.
    assert_eq!(
        EccReport::reported_validated(double, EccStatus::RetirementThresholdExceeded, None),
        None
    );
    assert_eq!(
        EccReport::reported_validated(double, EccStatus::RetirementThresholdExceeded, Some(0)),
        None
    );
    assert!(
        EccReport::reported_validated(double, EccStatus::RetirementThresholdExceeded, Some(4))
            .is_some()
    );
    // "Degraded" with no double-bit error is not a model state.
    assert_eq!(
        EccReport::reported_validated(zero_counts(), EccStatus::Degraded, None),
        None
    );
}

#[test]
fn totals_overflow_fails_closed_without_wrapping() {
    let max_single = EccCounters {
        volatile_single_bit: u64::MAX,
        aggregate_single_bit: 1,
        volatile_double_bit: 2,
        aggregate_double_bit: 3,
    };
    let EccReport::Reported(data) = EccReport::reported(max_single, None) else {
        panic!("expected reported");
    };
    assert_eq!(data.total_corrected_errors(), None);
    assert_eq!(data.total_uncorrected_errors(), Some(5));
    assert_eq!(data.totals(), None);

    let max_double = EccCounters {
        volatile_double_bit: u64::MAX,
        aggregate_double_bit: u64::MAX,
        ..EccCounters::default()
    };
    let EccReport::Reported(data) = EccReport::reported(max_double, None) else {
        panic!("expected reported");
    };
    assert_eq!(data.total_uncorrected_errors(), None);
    assert_eq!(data.totals(), None);
    assert_eq!(data.status(), EccStatus::Degraded);

    let exact = EccCounters {
        volatile_single_bit: 5,
        aggregate_single_bit: 7,
        volatile_double_bit: 11,
        aggregate_double_bit: 13,
    };
    let EccReport::Reported(data) = EccReport::reported(exact, Some(9)) else {
        panic!("expected reported");
    };
    assert_eq!(data.totals(), Some((12, 24)));
    assert_eq!(data.retirement_threshold(), Some(9));
    assert_eq!(data.status(), EccStatus::Degraded);
}
