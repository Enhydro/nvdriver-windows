use super::*;

fn full_telemetry() -> Telemetry {
    Telemetry {
        temp_c: Some(42),
        power_mw: Some(85_000),
        sm_clock_mhz: Some(1_800),
        mem_clock_mhz: Some(7_000),
        vram_used_mb: Some(772),
        vram_total_mb: Some(8_192),
        gpu_util_pct: Some(14),
        ..Telemetry::default()
    }
}

#[test]
fn fixed_row_order_and_values_from_full_sample() {
    let model = HudModel::from_telemetry(&full_telemetry(), Source::Mock, false);
    assert_eq!(model.rows.len(), 6);
    assert_eq!(
        model
            .rows
            .iter()
            .map(|row| row.label)
            .collect::<Vec<_>>(),
        vec![
            "Temperature",
            "GPU utilization",
            "VRAM used/total",
            "Power",
            "SM clock",
            "Memory clock",
        ]
    );
    assert_eq!(model.rows[0].value_text, "42 C");
    assert_eq!(model.rows[1].value_text, "14%");
    assert_eq!(model.rows[2].value_text, "772 / 8192 MiB");
    assert_eq!(model.rows[3].value_text, "85000 mW");
    assert_eq!(model.rows[4].value_text, "1800 MHz");
    assert_eq!(model.rows[5].value_text, "7000 MHz");
    assert!(model.rows.iter().all(|row| row.source == Source::Mock));
    assert!(!model.stale);
    assert!(model.source_banner.contains("Source: mock"));
    assert!(!model.render_lines().iter().any(|line| line.contains("42 C [unavailable]")));
}

#[test]
fn all_none_sample_renders_every_row_n_a_never_zero() {
    let model = HudModel::from_telemetry(&Telemetry::default(), Source::Mock, true);
    for row in &model.rows {
        assert_eq!(row.value_text, "N/A", "row {}", row.label);
        assert_eq!(row.source, Source::Unavailable);
        assert!(!row.value_text.contains('0'));
    }
    let text = model.render_lines().join("\n");
    assert!(text.contains("Stale: yes"));
    assert_eq!(text.matches(": N/A [unavailable]").count(), 6);
    assert!(!text.contains(": 0"));
}

#[test]
fn partial_none_marks_only_missing_rows_unavailable() {
    let mut telemetry = full_telemetry();
    telemetry.temp_c = None;
    telemetry.vram_total_mb = None;
    let model = HudModel::from_telemetry(&telemetry, Source::BackendQuery, false);
    assert_eq!(model.rows[0].value_text, "N/A");
    assert_eq!(model.rows[0].source, Source::Unavailable);
    assert_eq!(model.rows[1].value_text, "14%");
    assert_eq!(model.rows[1].source, Source::BackendQuery);
    assert_eq!(model.rows[2].value_text, "N/A");
    assert_eq!(model.rows[2].source, Source::Unavailable);
    assert_eq!(model.rows[4].value_text, "1800 MHz");
    assert_eq!(model.rows[4].source, Source::BackendQuery);
}

#[test]
fn stale_badge_and_source_banners_cover_all_labels() {
    for (source, expected) in [
        (Source::BackendQuery, "Source: backend_query"),
        (Source::Mock, "Source: mock"),
        (
            Source::SyntheticOfflineModel,
            "Source: synthetic_offline_model",
        ),
        (Source::Unavailable, "Source: unavailable"),
    ] {
        let model = HudModel::from_telemetry(&Telemetry::default(), source, false);
        assert!(model.source_banner.starts_with(expected));
        let lines = model.render_lines();
        assert_eq!(lines[1], model.source_banner);
        assert_eq!(lines[2], "Stale: no");
    }
    let stale = HudModel::from_telemetry(&Telemetry::default(), Source::Unavailable, true);
    assert!(stale.render_lines()[2].contains("Stale: yes"));
}

#[test]
fn golden_text_matches_fixture() {
    let model = HudModel::from_telemetry(&full_telemetry(), Source::Mock, false);
    let text = model.render_lines().join("\n") + "\n";
    assert_eq!(text, include_str!("../tests/fixtures/hud_model_golden.txt"));
}
