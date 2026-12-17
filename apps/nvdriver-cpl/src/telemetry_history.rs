//! Bounded, source-labelled telemetry history and threshold state machine.
//!
//! This is a pure in-memory model: callers push [`TimedTelemetry`] records
//! sampled from an existing read-only backend query. Nothing here samples,
//! sleeps, writes files, or interpolates missing values. JSON `null` is
//! preserved as a gap and never rendered as zero.
//!
//! Threshold rules are caller-supplied UI preferences, not hardware thermal
//! or power policy claims. Missing values always evaluate to
//! [`ThresholdState::Unknown`] rather than carrying over a previous state.

use crate::backend::Telemetry;
use crate::json::quote;
use crate::source::Source;
use std::collections::VecDeque;

/// Maximum number of samples retained in memory. Older samples are dropped.
pub const HISTORY_CAPACITY: usize = 600;

/// Telemetry fields available for stats, series, and threshold rules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TelemetryField {
    TempC,
    PowerMw,
    PowerLimitMw,
    FanPct,
    SmClockMhz,
    MemClockMhz,
    VramUsedMb,
    VramTotalMb,
    Pstate,
    GpuUtilPct,
    MemUtilPct,
    EncUtilPct,
    DecUtilPct,
    NvencSessionsMax,
    PcieGen,
    PcieWidth,
    EccErrors,
}

impl TelemetryField {
    pub const ALL: [TelemetryField; 17] = [
        TelemetryField::TempC,
        TelemetryField::PowerMw,
        TelemetryField::PowerLimitMw,
        TelemetryField::FanPct,
        TelemetryField::SmClockMhz,
        TelemetryField::MemClockMhz,
        TelemetryField::VramUsedMb,
        TelemetryField::VramTotalMb,
        TelemetryField::Pstate,
        TelemetryField::GpuUtilPct,
        TelemetryField::MemUtilPct,
        TelemetryField::EncUtilPct,
        TelemetryField::DecUtilPct,
        TelemetryField::NvencSessionsMax,
        TelemetryField::PcieGen,
        TelemetryField::PcieWidth,
        TelemetryField::EccErrors,
    ];

    pub const fn key(self) -> &'static str {
        match self {
            TelemetryField::TempC => "temp_c",
            TelemetryField::PowerMw => "power_mw",
            TelemetryField::PowerLimitMw => "power_limit_mw",
            TelemetryField::FanPct => "fan_pct",
            TelemetryField::SmClockMhz => "sm_clock_mhz",
            TelemetryField::MemClockMhz => "mem_clock_mhz",
            TelemetryField::VramUsedMb => "vram_used_mb",
            TelemetryField::VramTotalMb => "vram_total_mb",
            TelemetryField::Pstate => "pstate",
            TelemetryField::GpuUtilPct => "gpu_util_pct",
            TelemetryField::MemUtilPct => "mem_util_pct",
            TelemetryField::EncUtilPct => "enc_util_pct",
            TelemetryField::DecUtilPct => "dec_util_pct",
            TelemetryField::NvencSessionsMax => "nvenc_sessions_max",
            TelemetryField::PcieGen => "pcie_gen",
            TelemetryField::PcieWidth => "pcie_width",
            TelemetryField::EccErrors => "ecc_errors",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            TelemetryField::TempC => "Temperature (C)",
            TelemetryField::PowerMw => "Power (mW)",
            TelemetryField::PowerLimitMw => "Power limit (mW)",
            TelemetryField::FanPct => "Fan (%)",
            TelemetryField::SmClockMhz => "SM clock (MHz)",
            TelemetryField::MemClockMhz => "Memory clock (MHz)",
            TelemetryField::VramUsedMb => "VRAM used (MiB)",
            TelemetryField::VramTotalMb => "VRAM total (MiB)",
            TelemetryField::Pstate => "P-state",
            TelemetryField::GpuUtilPct => "GPU utilization (%)",
            TelemetryField::MemUtilPct => "Memory utilization (%)",
            TelemetryField::EncUtilPct => "Encoder utilization (%)",
            TelemetryField::DecUtilPct => "Decoder utilization (%)",
            TelemetryField::NvencSessionsMax => "NVENC session limit",
            TelemetryField::PcieGen => "PCIe generation",
            TelemetryField::PcieWidth => "PCIe link width",
            TelemetryField::EccErrors => "ECC errors",
        }
    }

    pub const fn value(self, sample: &Telemetry) -> Option<u32> {
        match self {
            TelemetryField::TempC => sample.temp_c,
            TelemetryField::PowerMw => sample.power_mw,
            TelemetryField::PowerLimitMw => sample.power_limit_mw,
            TelemetryField::FanPct => sample.fan_pct,
            TelemetryField::SmClockMhz => sample.sm_clock_mhz,
            TelemetryField::MemClockMhz => sample.mem_clock_mhz,
            TelemetryField::VramUsedMb => sample.vram_used_mb,
            TelemetryField::VramTotalMb => sample.vram_total_mb,
            TelemetryField::Pstate => sample.pstate,
            TelemetryField::GpuUtilPct => sample.gpu_util_pct,
            TelemetryField::MemUtilPct => sample.mem_util_pct,
            TelemetryField::EncUtilPct => sample.enc_util_pct,
            TelemetryField::DecUtilPct => sample.dec_util_pct,
            TelemetryField::NvencSessionsMax => sample.nvenc_sessions_max,
            TelemetryField::PcieGen => sample.pcie_gen,
            TelemetryField::PcieWidth => sample.pcie_width,
            TelemetryField::EccErrors => sample.ecc_errors,
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        Self::ALL
            .into_iter()
            .find(|field| field.key() == raw)
            .ok_or_else(|| format!("unknown telemetry field {raw:?}"))
    }
}

/// One timestamped telemetry sample with its evidence source label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimedTelemetry {
    pub at_ms: u64,
    pub source: Source,
    pub sample: Telemetry,
}

/// One plotted point per retained sample; `value` is `None` for gaps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SeriesPoint {
    pub at_ms: u64,
    pub source: Source,
    pub value: Option<u32>,
}

/// Per-field statistics over the retained history window.
///
/// `avg` is an integer mean truncated toward zero over present values only;
/// missing samples are gaps and are never treated as zero. `age_ms` is the
/// age of the latest present value relative to the newest retained sample.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldStats {
    pub field: TelemetryField,
    pub samples: usize,
    pub present: usize,
    pub min: Option<u32>,
    pub max: Option<u32>,
    pub avg: Option<u32>,
    pub latest: Option<u32>,
    pub latest_source: Option<Source>,
    pub latest_at_ms: Option<u64>,
    pub age_ms: Option<u64>,
    pub sources: Vec<Source>,
}

impl FieldStats {
    pub fn summary_line(&self) -> String {
        let number = |value: Option<u32>| {
            value.map_or_else(|| "N/A".to_owned(), |value| value.to_string())
        };
        let source = self
            .latest_source
            .map_or_else(|| Source::Unavailable.label(), Source::label);
        let sources = if self.sources.is_empty() {
            Source::Unavailable.label().to_owned()
        } else {
            self.sources
                .iter()
                .map(|source| source.label())
                .collect::<Vec<_>>()
                .join(",")
        };
        format!(
            "  {} ({}): min={} avg={} max={} present={}/{} latest={} source={} sources=[{}] age_ms={}",
            self.field.key(),
            self.field.label(),
            number(self.min),
            number(self.avg),
            number(self.max),
            self.present,
            self.samples,
            number(self.latest),
            source,
            sources,
            number(self.age_ms.map(|age| age.min(u32::MAX as u64) as u32)),
        )
    }
}

/// Fixed-capacity telemetry ring buffer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TelemetryHistory {
    samples: VecDeque<TimedTelemetry>,
}

impl TelemetryHistory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, sample: TimedTelemetry) {
        if self.samples.len() == HISTORY_CAPACITY {
            self.samples.pop_front();
        }
        self.samples.push_back(sample);
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &TimedTelemetry> {
        self.samples.iter()
    }

    pub fn latest(&self) -> Option<&TimedTelemetry> {
        self.samples.back()
    }

    pub fn points(&self, field: TelemetryField) -> Vec<SeriesPoint> {
        self.samples
            .iter()
            .map(|timed| SeriesPoint {
                at_ms: timed.at_ms,
                source: timed.source,
                value: field.value(&timed.sample),
            })
            .collect()
    }

    pub fn stats(&self, field: TelemetryField) -> FieldStats {
        let mut present = 0usize;
        let mut sum = 0u128;
        let mut min = None;
        let mut max = None;
        let mut latest = None;
        let mut latest_source = None;
        let mut latest_at_ms = None;
        let mut sources = Vec::new();
        let newest_at_ms = self
            .samples
            .iter()
            .map(|timed| timed.at_ms)
            .max()
            .unwrap_or_default();
        for timed in &self.samples {
            let Some(value) = field.value(&timed.sample) else {
                continue;
            };
            present += 1;
            sum += u128::from(value);
            min = Some(min.map_or(value, |current: u32| current.min(value)));
            max = Some(max.map_or(value, |current: u32| current.max(value)));
            latest = Some(value);
            latest_source = Some(timed.source);
            latest_at_ms = Some(timed.at_ms);
            if !sources.contains(&timed.source) {
                sources.push(timed.source);
            }
        }
        let avg = if present == 0 {
            None
        } else {
            Some((sum / present as u128) as u32)
        };
        let age_ms = latest_at_ms.map(|at_ms| newest_at_ms.saturating_sub(at_ms));
        FieldStats {
            field,
            samples: self.samples.len(),
            present,
            min,
            max,
            avg,
            latest,
            latest_source,
            latest_at_ms,
            age_ms,
            sources,
        }
    }

    /// Deterministic text report for the CLI: one stats row per field.
    pub fn render_text(&self, adapter_id: u32) -> String {
        let latest_source = self
            .latest()
            .map_or(Source::Unavailable, |sample| sample.source);
        let mut output = format!(
            "Telemetry history for adapter {adapter_id:#06x} (source: {}; samples: {}/{HISTORY_CAPACITY}; process-local memory only, no file persistence)\nMissing readings are N/A gaps and are never interpolated or treated as zero.\n",
            latest_source.label(),
            self.len()
        );
        for field in TelemetryField::ALL {
            output.push_str(&self.stats(field).summary_line());
            output.push('\n');
        }
        output
    }

    /// Deterministic JSON export bounded by [`HISTORY_CAPACITY`].
    ///
    /// Each sample keeps its `source` label; each series point keeps a
    /// `null` value for missing readings so graphs render a gap instead of
    /// interpolating.
    pub fn export_json(&self) -> String {
        let samples = self
            .samples
            .iter()
            .map(|timed| {
                let fields = TelemetryField::ALL
                    .iter()
                    .map(|field| {
                        format!(
                            "{}:{}",
                            quote(field.key()),
                            json_optional_u32(field.value(&timed.sample))
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                format!(
                    "{{\"at_ms\":{},\"source\":{},\"fields\":{{{}}}}}",
                    timed.at_ms,
                    quote(timed.source.label()),
                    fields
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        let series = TelemetryField::ALL
            .iter()
            .map(|field| {
                let stats = self.stats(*field);
                let points = self
                    .points(*field)
                    .iter()
                    .map(|point| {
                        format!(
                            "{{\"at_ms\":{},\"source\":{},\"value\":{}}}",
                            point.at_ms,
                            quote(point.source.label()),
                            json_optional_u32(point.value)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                let sources = stats
                    .sources
                    .iter()
                    .map(|source| quote(source.label()))
                    .collect::<Vec<_>>()
                    .join(",");
                format!(
                    "{}:{{\"samples\":{},\"present\":{},\"min\":{},\"avg\":{},\"max\":{},\"latest\":{},\"latest_source\":{},\"latest_at_ms\":{},\"age_ms\":{},\"sources\":[{}],\"points\":[{}]}}",
                    quote(field.key()),
                    stats.samples,
                    stats.present,
                    json_optional_u32(stats.min),
                    json_optional_u32(stats.avg),
                    json_optional_u32(stats.max),
                    json_optional_u32(stats.latest),
                    stats.latest_source.map_or_else(
                        || "null".to_owned(),
                        |source| quote(source.label())
                    ),
                    stats.latest_at_ms.map_or_else(
                        || "null".to_owned(),
                        |value| value.to_string()
                    ),
                    stats.age_ms.map_or_else(
                        || "null".to_owned(),
                        |value| value.to_string()
                    ),
                    sources,
                    points
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "{{\"capacity\":{HISTORY_CAPACITY},\"count\":{},\"samples\":[{}],\"series\":{{{}}}}}",
            self.samples.len(),
            samples,
            series
        )
    }
}

fn json_optional_u32(value: Option<u32>) -> String {
    value.map_or_else(|| "null".to_owned(), |value| value.to_string())
}

/// Threshold badge state for one field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThresholdState {
    Clear,
    Warn,
    Unknown,
}

impl ThresholdState {
    pub const fn label(self) -> &'static str {
        match self {
            ThresholdState::Clear => "clear",
            ThresholdState::Warn => "warn",
            ThresholdState::Unknown => "unknown",
        }
    }
}

/// Caller-supplied hysteresis rule: enter `Warn` at or above `warn_at`, leave
/// it only at or below `clear_below`, and retain the previous state inside
/// the band. `clear_below` must be less than `warn_at`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThresholdRule {
    pub field: TelemetryField,
    pub warn_at: u32,
    pub clear_below: u32,
}

impl ThresholdRule {
    pub const fn new(field: TelemetryField, warn_at: u32, clear_below: u32) -> Self {
        Self {
            field,
            warn_at,
            clear_below,
        }
    }

    pub const fn is_valid(&self) -> bool {
        self.clear_below < self.warn_at
    }
}

/// Evaluate a hysteresis threshold against one reading.
///
/// A missing value is always `Unknown`, never carried-over `Clear`. An
/// invalid rule (`clear_below >= warn_at`) also fails closed to `Unknown`.
pub fn evaluate(rule: &ThresholdRule, value: Option<u32>, prev: ThresholdState) -> ThresholdState {
    if !rule.is_valid() {
        return ThresholdState::Unknown;
    }
    let Some(value) = value else {
        return ThresholdState::Unknown;
    };
    if value >= rule.warn_at {
        ThresholdState::Warn
    } else if value <= rule.clear_below {
        ThresholdState::Clear
    } else {
        prev
    }
}

#[cfg(test)]
#[path = "telemetry_history_tests.rs"]
mod tests;
