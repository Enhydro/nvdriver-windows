use super::*;

fn frames(step_ns: u64, count: usize, kind: FrameStampKind) -> Vec<FrameStamp> {
    (0..count)
        .map(|index| FrameStamp {
            t_ns: index as u64 * step_ns,
            kind,
        })
        .collect()
}

fn assert_close(actual: Option<f64>, expected: f64) {
    let actual = actual.expect("expected some statistic");
    assert!(
        (actual - expected).abs() < 0.1,
        "expected {expected}, got {actual}"
    );
}

#[test]
fn steady_60hz_series_has_stable_stats() {
    let stamps = frames(16_666_667, 61, FrameStampKind::Duplicated);
    let stats = estimate(&stamps);
    assert_eq!(stats.semantic, "displayed_frame_cadence");
    assert_eq!(stats.samples, 61);
    assert_eq!(stats.segments, 1);
    assert_eq!(stats.duplicates_dropped, 0);
    assert_eq!(stats.stale_dropped, 0);
    assert_eq!(stats.gaps_noted, 0);
    assert_close(stats.fps, 60.0);
    assert_close(stats.one_pct_low, 60.0);
    assert_eq!(stats.jitter_ms, Some(0.0));
}

#[test]
fn dropped_frames_lower_fps_and_are_noted_as_gaps() {
    let mut stamps = frames(16_666_667, 10, FrameStampKind::Duplicated);
    let dropped_start = stamps[4].t_ns;
    for stamp in &mut stamps[5..] {
        stamp.t_ns += 16_666_667;
    }
    assert_eq!(stamps[4].t_ns, dropped_start);
    let stats = estimate(&stamps);
    assert_eq!(stats.samples, 10);
    assert_eq!(stats.segments, 1);
    assert_eq!(stats.gaps_noted, 1);
    assert!(stats.fps.unwrap() < 60.0);
    assert!(stats.one_pct_low.unwrap() < 60.0);
    assert!(stats.jitter_ms.unwrap() > 0.0);
}

#[test]
fn duplicate_flood_and_stale_timestamps_are_dropped_and_counted() {
    let stamps = vec![
        FrameStamp {
            t_ns: 1_000,
            kind: FrameStampKind::Duplicated,
        },
        FrameStamp {
            t_ns: 1_000,
            kind: FrameStampKind::Duplicated,
        },
        FrameStamp {
            t_ns: 1_000,
            kind: FrameStampKind::Duplicated,
        },
        FrameStamp {
            t_ns: 500,
            kind: FrameStampKind::Duplicated,
        },
        FrameStamp {
            t_ns: 17_000_000,
            kind: FrameStampKind::Duplicated,
        },
    ];
    let stats = estimate(&stamps);
    assert_eq!(stats.duplicates_dropped, 2);
    assert_eq!(stats.stale_dropped, 1);
    assert_eq!(stats.samples, 2);
    assert_eq!(stats.segments, 1);
    assert_close(stats.fps, 58.827);
    assert_close(stats.one_pct_low, 58.827);
}

#[test]
fn mode_switch_breaks_segments_without_interpolating_across_it() {
    let stamps = vec![
        FrameStamp {
            t_ns: 0,
            kind: FrameStampKind::Presented,
        },
        FrameStamp {
            t_ns: 16_000_000,
            kind: FrameStampKind::Presented,
        },
        FrameStamp {
            t_ns: 100_000_000,
            kind: FrameStampKind::ModeSwitch,
        },
        FrameStamp {
            t_ns: 200_000_000,
            kind: FrameStampKind::Duplicated,
        },
        FrameStamp {
            t_ns: 216_000_000,
            kind: FrameStampKind::Duplicated,
        },
    ];
    let stats = estimate(&stamps);
    assert_eq!(stats.segments, 2);
    assert_eq!(stats.samples, 4);
    assert_eq!(stats.semantic, "displayed_frame_cadence");
    assert_close(stats.fps, 62.5);
    assert_eq!(stats.gaps_noted, 0);
}

#[test]
fn degenerate_series_returns_none_stats_with_reason_counts() {
    let empty = estimate(&[]);
    assert_eq!(empty.fps, None);
    assert_eq!(empty.one_pct_low, None);
    assert_eq!(empty.jitter_ms, None);
    assert_eq!(empty.samples, 0);
    assert_eq!(empty.semantic, "displayed_frame_cadence");

    let single = estimate(&[FrameStamp {
        t_ns: 5,
        kind: FrameStampKind::Duplicated,
    }]);
    assert_eq!(single.fps, None);
    assert_eq!(single.one_pct_low, None);
    assert_eq!(single.jitter_ms, None);
    assert_eq!(single.samples, 1);

    let same_timestamp = estimate(&[
        FrameStamp {
            t_ns: 5,
            kind: FrameStampKind::Duplicated,
        },
        FrameStamp {
            t_ns: 5,
            kind: FrameStampKind::Duplicated,
        },
    ]);
    assert_eq!(same_timestamp.fps, None);
    assert_eq!(same_timestamp.samples, 1);
    assert_eq!(same_timestamp.duplicates_dropped, 1);
}

#[test]
fn one_percent_low_averages_slowest_percent_of_intervals() {
    let mut stamps = Vec::new();
    let mut timestamp = 0u64;
    for index in 0..200u64 {
        stamps.push(FrameStamp {
            t_ns: timestamp,
            kind: FrameStampKind::Duplicated,
        });
        timestamp += if index == 50 || index == 150 {
            33_000_000
        } else {
            16_000_000
        };
    }
    let stats = estimate(&stamps);
    assert_eq!(stats.samples, 200);
    assert_eq!(stats.gaps_noted, 2);
    // Slowest 1% of 200 intervals = the two 33 ms frames -> 30.303 FPS.
    assert_close(stats.one_pct_low, 30.303);
    assert!(stats.fps.unwrap() > 50.0);
}

#[test]
fn frame_stamp_line_parser_accepts_comments_and_rejects_malformed() {
    let stamps = parse_frame_stamp_lines(
        "# synthetic fixture\n0 presented\n16666667 duplicated # trailing note\n\n50000000 mode_switch\n",
    )
    .unwrap();
    assert_eq!(stamps.len(), 3);
    assert_eq!(stamps[1].kind, FrameStampKind::Duplicated);
    assert_eq!(stamps[2].kind, FrameStampKind::ModeSwitch);
    assert!(parse_frame_stamp_lines("abc duplicated").is_err());
    assert!(parse_frame_stamp_lines("10").is_err());
    assert!(parse_frame_stamp_lines("10 bogus").is_err());
    assert!(parse_frame_stamp_lines("10 presented extra").is_err());
    assert_eq!(
        FrameStampKind::parse("mode_switch").unwrap().label(),
        "mode_switch"
    );
}

#[test]
fn render_text_carries_semantic_label_and_n_a_for_degenerate_series() {
    let stats = estimate(&[]);
    let text = stats.render_text();
    assert!(text.contains("semantic: displayed_frame_cadence"));
    assert!(text.contains("capture performed: no"));
    assert!(text.contains("fps: N/A"));
    assert!(text.contains("1% low: N/A"));
    assert!(text.contains("jitter: N/A ms"));
}

#[test]
fn golden_steady_series_json_matches_fixture() {
    let stamps = frames(16_666_667, 6, FrameStampKind::Duplicated);
    let stats = estimate(&stamps);
    let json = crate::json::frame_stats(&stats);
    assert_eq!(
        json,
        include_str!("../tests/fixtures/frame_stats_golden.json")
    );
}
