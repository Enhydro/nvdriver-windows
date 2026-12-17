//! Pure frame-cadence estimator for an offline overlay design study.
//!
//! This module consumes caller-supplied timestamps and estimates displayed
//! frame cadence (`displayed_frame_cadence`), 1% low, and jitter. It does not
//! capture frames, inject code, hook Present, or call Desktop Duplication /
//! Game Bar. Duplicate and non-monotonic timestamps are dropped and counted;
//! `ModeSwitch` entries split segments so no interval spans a mode change.
//!
//! The semantic label is always `displayed_frame_cadence`: even when stamps
//! come from Desktop Duplication, they describe composited desktop frame
//! cadence, never app-present timing or input-to-display latency.

/// Fixed semantic label for every estimator result.
pub const FRAME_SEMANTIC: &str = "displayed_frame_cadence";

/// Origin/type of a supplied timestamp marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameStampKind {
    Presented,
    Duplicated,
    ModeSwitch,
}

impl FrameStampKind {
    pub const fn label(self) -> &'static str {
        match self {
            FrameStampKind::Presented => "presented",
            FrameStampKind::Duplicated => "duplicated",
            FrameStampKind::ModeSwitch => "mode_switch",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "presented" => Ok(FrameStampKind::Presented),
            "duplicated" => Ok(FrameStampKind::Duplicated),
            "mode_switch" | "mode-switch" | "modeswitch" => Ok(FrameStampKind::ModeSwitch),
            other => Err(format!(
                "unknown frame stamp kind {other:?}; expected presented|duplicated|mode_switch"
            )),
        }
    }
}

/// One caller-supplied timestamp marker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameStamp {
    pub t_ns: u64,
    pub kind: FrameStampKind,
}

/// Estimator result. Floating-point fields are rounded at the presentation
/// boundary to three decimals for deterministic goldens.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameStats {
    pub fps: Option<f64>,
    pub one_pct_low: Option<f64>,
    pub jitter_ms: Option<f64>,
    pub samples: usize,
    pub semantic: &'static str,
    pub duplicates_dropped: usize,
    pub stale_dropped: usize,
    pub gaps_noted: usize,
    pub segments: usize,
}

impl FrameStats {
    pub fn render_text(&self) -> String {
        let number = |value: Option<f64>| {
            value.map_or_else(|| "N/A".to_owned(), |value| format!("{value:.3}"))
        };
        format!(
            "Frame cadence estimate (semantic: {}; source: synthetic_offline_model; capture performed: no)\n  samples: {}; segments: {}; duplicates dropped: {}; stale dropped: {}; gaps noted: {}\n  fps: {}\n  1% low: {}\n  jitter: {} ms\n",
            self.semantic,
            self.samples,
            self.segments,
            self.duplicates_dropped,
            self.stale_dropped,
            self.gaps_noted,
            number(self.fps),
            number(self.one_pct_low),
            number(self.jitter_ms)
        )
    }
}

fn round_three(value: f64) -> f64 {
    let rounded = (value * 1000.0).round() / 1000.0;
    if rounded == 0.0 {
        0.0
    } else {
        rounded
    }
}

fn median_ns(sorted: &[u64]) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let middle = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        sorted.get(middle).copied().unwrap_or(0)
    } else {
        let left = sorted.get(middle - 1).copied().unwrap_or(0) as u128;
        let right = sorted.get(middle).copied().unwrap_or(0) as u128;
        u64::try_from((left + right) / 2).unwrap_or(u64::MAX)
    }
}

/// Estimate displayed-frame cadence statistics from supplied timestamps.
pub fn estimate(stamps: &[FrameStamp]) -> FrameStats {
    let mut segments: Vec<Vec<u64>> = Vec::new();
    let mut current: Vec<u64> = Vec::new();
    let mut duplicates_dropped = 0usize;
    let mut stale_dropped = 0usize;
    for stamp in stamps {
        if stamp.kind == FrameStampKind::ModeSwitch {
            if !current.is_empty() {
                segments.push(std::mem::take(&mut current));
            }
            continue;
        }
        if let Some(last) = current.last().copied() {
            if stamp.t_ns == last {
                duplicates_dropped += 1;
                continue;
            }
            if stamp.t_ns < last {
                stale_dropped += 1;
                continue;
            }
        }
        current.push(stamp.t_ns);
    }
    if !current.is_empty() {
        segments.push(current);
    }

    let samples: usize = segments.iter().map(Vec::len).sum();
    let mut intervals: Vec<u64> = Vec::new();
    for segment in &segments {
        for pair in segment.windows(2) {
            intervals.push(pair[1].saturating_sub(pair[0]));
        }
    }
    let segments_count = segments.len();
    if samples < 2 || intervals.is_empty() {
        return FrameStats {
            fps: None,
            one_pct_low: None,
            jitter_ms: None,
            samples,
            semantic: FRAME_SEMANTIC,
            duplicates_dropped,
            stale_dropped,
            gaps_noted: 0,
            segments: segments_count,
        };
    }

    let mut sorted = intervals.clone();
    sorted.sort_unstable();
    let median = median_ns(&sorted);
    let gaps_noted = intervals
        .iter()
        .filter(|interval| u128::from(**interval) * 2 > u128::from(median) * 3)
        .count();

    let total_ns: u128 = intervals.iter().map(|interval| u128::from(*interval)).sum();
    let count = intervals.len() as f64;
    let fps = if total_ns == 0 {
        None
    } else {
        Some(round_three(count * 1_000_000_000.0 / total_ns as f64))
    };

    let slow_count = intervals.len().div_ceil(100).max(1);
    let slow_sum: u128 = sorted
        .iter()
        .rev()
        .take(slow_count)
        .map(|interval| u128::from(*interval))
        .sum();
    let mean_slow_ns = slow_sum as f64 / slow_count as f64;
    let one_pct_low = if mean_slow_ns == 0.0 {
        None
    } else {
        Some(round_three(1_000_000_000.0 / mean_slow_ns))
    };

    let intervals_f64: Vec<f64> = intervals.iter().map(|interval| *interval as f64).collect();
    let mean_ns = intervals_f64.iter().sum::<f64>() / count;
    let variance = intervals_f64
        .iter()
        .map(|interval| {
            let delta = interval - mean_ns;
            delta * delta
        })
        .sum::<f64>()
        / count;
    let jitter_ms = Some(round_three(variance.sqrt() / 1_000_000.0));

    FrameStats {
        fps,
        one_pct_low,
        jitter_ms,
        samples,
        semantic: FRAME_SEMANTIC,
        duplicates_dropped,
        stale_dropped,
        gaps_noted,
        segments: segments_count,
    }
}

/// Parse a simple caller-supplied timestamp fixture: one `t_ns kind` per
/// nonblank line; `#` starts a comment. Unknown tokens fail closed.
pub fn parse_frame_stamp_lines(text: &str) -> Result<Vec<FrameStamp>, String> {
    let mut stamps = Vec::new();
    for (index, raw_line) in text.lines().enumerate() {
        let line = raw_line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split_whitespace();
        let timestamp = parts
            .next()
            .ok_or_else(|| format!("line {}: missing timestamp", index + 1))?;
        let kind = parts
            .next()
            .ok_or_else(|| format!("line {}: missing stamp kind", index + 1))?;
        if parts.next().is_some() {
            return Err(format!("line {}: unexpected extra token", index + 1));
        }
        let t_ns = timestamp
            .parse::<u64>()
            .map_err(|_| format!("line {}: invalid timestamp {timestamp:?}", index + 1))?;
        let kind =
            FrameStampKind::parse(kind).map_err(|error| format!("line {}: {error}", index + 1))?;
        stamps.push(FrameStamp { t_ns, kind });
    }
    Ok(stamps)
}

#[cfg(test)]
#[path = "frame_stats_tests.rs"]
mod tests;
