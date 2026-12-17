use super::*;

fn sample(values: &[(TelemetryField, u32)]) -> Telemetry {
    let mut telemetry = Telemetry::default();
    for (field, value) in values {
        match field {
            TelemetryField::TempC => telemetry.temp_c = Some(*value),
            TelemetryField::PowerMw => telemetry.power_mw = Some(*value),
            TelemetryField::PowerLimitMw => telemetry.power_limit_mw = Some(*value),
            TelemetryField::FanPct => telemetry.fan_pct = Some(*value),
            TelemetryField::SmClockMhz => telemetry.sm_clock_mhz = Some(*value),
            TelemetryField::MemClockMhz => telemetry.mem_clock_mhz = Some(*value),
            TelemetryField::VramUsedMb => telemetry.vram_used_mb = Some(*value),
            TelemetryField::VramTotalMb => telemetry.vram_total_mb = Some(*value),
            TelemetryField::Pstate => telemetry.pstate = Some(*value),
            TelemetryField::GpuUtilPct => telemetry.gpu_util_pct = Some(*value),
            TelemetryField::MemUtilPct => telemetry.mem_util_pct = Some(*value),
            TelemetryField::EncUtilPct => telemetry.enc_util_pct = Some(*value),
            TelemetryField::DecUtilPct => telemetry.dec_util_pct = Some(*value),
            TelemetryField::NvencSessionsMax => telemetry.nvenc_sessions_max = Some(*value),
            TelemetryField::PcieGen => telemetry.pcie_gen = Some(*value),
            TelemetryField::PcieWidth => telemetry.pcie_width = Some(*value),
            TelemetryField::EccErrors => telemetry.ecc_errors = Some(*value),
        }
    }
    telemetry
}

fn fixture_history() -> TelemetryHistory {
    let mut history = TelemetryHistory::new();
    history.push(TimedTelemetry {
        at_ms: 0,
        source: Source::Mock,
        sample: sample(&[
            (TelemetryField::TempC, 42),
            (TelemetryField::PowerMw, 80_000),
            (TelemetryField::FanPct, 30),
            (TelemetryField::SmClockMhz, 1_800),
            (TelemetryField::MemClockMhz, 7_000),
            (TelemetryField::VramUsedMb, 700),
            (TelemetryField::VramTotalMb, 8_192),
            (TelemetryField::GpuUtilPct, 10),
        ]),
    });
    history.push(TimedTelemetry {
        at_ms: 1_000,
        source: Source::Mock,
        sample: sample(&[
            (TelemetryField::PowerMw, 120_000),
            (TelemetryField::PowerLimitMw, 220_000),
            (TelemetryField::FanPct, 45),
            (TelemetryField::SmClockMhz, 1_950),
            (TelemetryField::MemClockMhz, 7_001),
            (TelemetryField::VramUsedMb, 1_500),
            (TelemetryField::VramTotalMb, 8_192),
            (TelemetryField::Pstate, 0),
            (TelemetryField::GpuUtilPct, 55),
            (TelemetryField::MemUtilPct, 20),
            (TelemetryField::EncUtilPct, 1),
            (TelemetryField::DecUtilPct, 2),
            (TelemetryField::NvencSessionsMax, 65_535),
        ]),
    });
    history.push(TimedTelemetry {
        at_ms: 2_000,
        source: Source::Mock,
        sample: sample(&[
            (TelemetryField::TempC, 50),
            (TelemetryField::PowerMw, 150_000),
            (TelemetryField::FanPct, 60),
            (TelemetryField::SmClockMhz, 2_100),
            (TelemetryField::MemClockMhz, 7_002),
            (TelemetryField::VramUsedMb, 2_300),
            (TelemetryField::VramTotalMb, 8_192),
            (TelemetryField::Pstate, 2),
            (TelemetryField::GpuUtilPct, 99),
            (TelemetryField::MemUtilPct, 40),
            (TelemetryField::EncUtilPct, 3),
            (TelemetryField::DecUtilPct, 4),
            (TelemetryField::NvencSessionsMax, 65_534),
        ]),
    });
    history
}

#[test]
fn ramping_values_produce_min_avg_max_and_gap_age() {
    let history = fixture_history();
    let temperature = history.stats(TelemetryField::TempC);
    assert_eq!(temperature.samples, 3);
    assert_eq!(temperature.present, 2);
    assert_eq!(temperature.min, Some(42));
    assert_eq!(temperature.max, Some(50));
    assert_eq!(temperature.avg, Some(46));
    assert_eq!(temperature.latest, Some(50));
    assert_eq!(temperature.latest_at_ms, Some(2_000));
    assert_eq!(temperature.age_ms, Some(0));
    assert_eq!(temperature.latest_source, Some(Source::Mock));
    assert_eq!(temperature.sources, vec![Source::Mock]);

    let gpu = history.stats(TelemetryField::GpuUtilPct);
    assert_eq!(gpu.present, 3);
    assert_eq!(gpu.min, Some(10));
    assert_eq!(gpu.max, Some(99));
    assert_eq!(gpu.avg, Some(54));
    assert_eq!(gpu.latest, Some(99));

    let power_limit = history.stats(TelemetryField::PowerLimitMw);
    assert_eq!(power_limit.present, 1);
    assert_eq!(power_limit.latest, Some(220_000));
    assert_eq!(power_limit.age_ms, Some(1_000));
}

#[test]
fn gappy_series_keeps_nulls_and_never_treats_gaps_as_zero() {
    let history = fixture_history();
    let points = history.points(TelemetryField::TempC);
    assert_eq!(points.len(), 3);
    assert_eq!(points[0].value, Some(42));
    assert_eq!(points[1].value, None);
    assert_eq!(points[2].value, Some(50));
    let temperature = history.stats(TelemetryField::TempC);
    assert_eq!(temperature.min, Some(42));
    assert_eq!(temperature.avg, Some(46));
    assert_eq!(temperature.present, 2);
    assert_eq!(temperature.samples, 3);

    let missing = history.stats(TelemetryField::PowerLimitMw);
    assert_eq!(missing.min, Some(220_000));
    assert_eq!(missing.avg, Some(220_000));
}

#[test]
fn all_none_sample_yields_none_stats_and_unknown_threshold() {
    let mut history = TelemetryHistory::new();
    history.push(TimedTelemetry {
        at_ms: 10,
        source: Source::Mock,
        sample: Telemetry::default(),
    });
    for field in TelemetryField::ALL {
        let stats = history.stats(field);
        assert_eq!(stats.samples, 1);
        assert_eq!(stats.present, 0);
        assert_eq!(stats.min, None);
        assert_eq!(stats.max, None);
        assert_eq!(stats.avg, None);
        assert_eq!(stats.latest, None);
        assert_eq!(stats.latest_source, None);
        assert_eq!(stats.age_ms, None);
        assert!(stats.sources.is_empty());
        let point = &history.points(field)[0];
        assert_eq!(point.value, None);
    }
    let rule = ThresholdRule::new(TelemetryField::TempC, 80, 70);
    assert_eq!(
        evaluate(&rule, None, ThresholdState::Clear),
        ThresholdState::Unknown
    );
    assert_eq!(
        evaluate(&rule, None, ThresholdState::Warn),
        ThresholdState::Unknown
    );
    assert!(history.export_json().contains("\"value\":null"));
}

#[test]
fn ring_is_bounded_and_drops_oldest_samples() {
    let mut history = TelemetryHistory::new();
    for index in 0..(HISTORY_CAPACITY as u32 + 5) {
        history.push(TimedTelemetry {
            at_ms: u64::from(index) * 1_000,
            source: Source::Mock,
            sample: sample(&[(TelemetryField::TempC, index)]),
        });
    }
    assert_eq!(history.len(), HISTORY_CAPACITY);
    let points = history.points(TelemetryField::TempC);
    assert_eq!(points.len(), HISTORY_CAPACITY);
    assert_eq!(points.first().unwrap().at_ms, 5_000);
    assert_eq!(points.first().unwrap().value, Some(5));
    assert_eq!(points.last().unwrap().at_ms, 604_000);
    assert_eq!(points.last().unwrap().value, Some(604));
}

#[test]
fn mixed_sources_are_recorded_per_sample_and_in_stats() {
    let mut history = TelemetryHistory::new();
    history.push(TimedTelemetry {
        at_ms: 0,
        source: Source::BackendQuery,
        sample: sample(&[(TelemetryField::TempC, 40)]),
    });
    history.push(TimedTelemetry {
        at_ms: 1_000,
        source: Source::Unavailable,
        sample: Telemetry::default(),
    });
    history.push(TimedTelemetry {
        at_ms: 2_000,
        source: Source::SyntheticOfflineModel,
        sample: sample(&[(TelemetryField::TempC, 60)]),
    });
    let stats = history.stats(TelemetryField::TempC);
    assert_eq!(
        stats.sources,
        vec![Source::BackendQuery, Source::SyntheticOfflineModel]
    );
    assert_eq!(stats.latest_source, Some(Source::SyntheticOfflineModel));
    assert_eq!(stats.age_ms, Some(0));
    let points = history.points(TelemetryField::TempC);
    assert_eq!(points[1].source, Source::Unavailable);
    assert_eq!(points[1].value, None);
    assert!(history.export_json().contains("\"source\":\"unavailable\""));
}

#[test]
fn hysteresis_walk_enters_stays_and_clears() {
    let rule = ThresholdRule::new(TelemetryField::TempC, 80, 70);
    assert_eq!(
        evaluate(&rule, Some(60), ThresholdState::Clear),
        ThresholdState::Clear
    );
    assert_eq!(
        evaluate(&rule, Some(80), ThresholdState::Clear),
        ThresholdState::Warn
    );
    assert_eq!(
        evaluate(&rule, Some(75), ThresholdState::Warn),
        ThresholdState::Warn
    );
    assert_eq!(
        evaluate(&rule, Some(70), ThresholdState::Warn),
        ThresholdState::Clear
    );
    assert_eq!(
        evaluate(&rule, Some(75), ThresholdState::Clear),
        ThresholdState::Clear
    );
    assert_eq!(
        evaluate(&rule, None, ThresholdState::Clear),
        ThresholdState::Unknown
    );
    assert_eq!(
        evaluate(&rule, Some(75), ThresholdState::Unknown),
        ThresholdState::Unknown
    );
}

#[test]
fn invalid_threshold_rule_fails_closed_to_unknown() {
    let invalid = ThresholdRule::new(TelemetryField::TempC, 70, 70);
    assert!(!invalid.is_valid());
    assert_eq!(
        evaluate(&invalid, Some(90), ThresholdState::Warn),
        ThresholdState::Unknown
    );
    let inverted = ThresholdRule::new(TelemetryField::TempC, 60, 70);
    assert_eq!(
        evaluate(&inverted, Some(50), ThresholdState::Clear),
        ThresholdState::Unknown
    );
}

#[test]
fn telemetry_field_keys_round_trip_and_reject_unknown() {
    for field in TelemetryField::ALL {
        assert_eq!(TelemetryField::parse(field.key()), Ok(field));
        assert!(!field.label().is_empty());
    }
    assert_eq!(
        TelemetryField::parse("bogus"),
        Err("unknown telemetry field \"bogus\"".to_owned())
    );
}

#[test]
fn export_json_matches_golden_fixture() {
    let history = fixture_history();
    let expected = include_str!("../tests/fixtures/telemetry_history_export.json");
    assert_eq!(history.export_json(), expected);
}

#[test]
fn render_text_shows_stats_and_n_a_without_interpolation() {
    let history = fixture_history();
    let text = history.render_text(0x0600);
    assert!(text.contains("source: mock; samples: 3/600"));
    assert!(text.contains("temp_c (Temperature (C)): min=42 avg=46 max=50 present=2/3 latest=50 source=mock sources=[mock] age_ms=0"));
    assert!(text.contains("power_limit_mw (Power limit (mW)): min=220000 avg=220000 max=220000 present=1/3 latest=220000 source=mock sources=[mock] age_ms=1000"));
    assert!(!text.contains("power_limit_mw (Power limit (mW)): min=0"));
}
