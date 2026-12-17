//! Pure desktop mini-HUD view model.
//!
//! The model renders a fixed row order from an injected `Telemetry`
//! snapshot and `Source` label. It opens no window, registers no hotkey,
//! captures no input, and never touches an overlay injection path. Missing
//! fields render `N/A` (never zero). A later Windows-only chrome module may
//! draw these rows; this module is the testable text model.

use crate::backend::Telemetry;
use crate::source::Source;

/// One fixed HUD row with its source label.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HudRow {
    pub label: &'static str,
    pub value_text: String,
    pub source: Source,
}

/// Desktop HUD view model: six ordered rows plus stale/source badges.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HudModel {
    pub rows: Vec<HudRow>,
    pub stale: bool,
    pub source_banner: String,
}

impl HudModel {
    pub fn from_telemetry(telemetry: &Telemetry, source: Source, stale: bool) -> Self {
        let row = |label: &'static str, value: Option<String>| HudRow {
            label,
            value_text: value.clone().unwrap_or_else(|| "N/A".to_owned()),
            source: if value.is_some() {
                source
            } else {
                Source::Unavailable
            },
        };
        let vram = match (telemetry.vram_used_mb, telemetry.vram_total_mb) {
            (Some(used), Some(total)) => Some(format!("{used} / {total} MiB")),
            _ => None,
        };
        let rows = vec![
            row(
                "Temperature",
                telemetry.temp_c.map(|value| format!("{value} C")),
            ),
            row(
                "GPU utilization",
                telemetry.gpu_util_pct.map(|value| format!("{value}%")),
            ),
            row("VRAM used/total", vram),
            row(
                "Power",
                telemetry.power_mw.map(|value| format!("{value} mW")),
            ),
            row(
                "SM clock",
                telemetry.sm_clock_mhz.map(|value| format!("{value} MHz")),
            ),
            row(
                "Memory clock",
                telemetry
                    .mem_clock_mhz
                    .map(|value| format!("{value} MHz")),
            ),
        ];
        Self {
            rows,
            stale,
            source_banner: source_banner(source),
        }
    }

    pub fn render_lines(&self) -> Vec<String> {
        let mut lines = vec![
            "Desktop HUD view model (no window opened; no capture, injection, or input hook)".to_owned(),
            self.source_banner.clone(),
            format!(
                "Stale: {}",
                if self.stale {
                    "yes (refresh failed or late result invalidated)"
                } else {
                    "no"
                }
            ),
        ];
        for row in &self.rows {
            lines.push(format!(
                "  {}: {} [{}]",
                row.label,
                row.value_text,
                row.source.label()
            ));
        }
        lines
    }
}

fn source_banner(source: Source) -> String {
    match source {
        Source::BackendQuery => "Source: backend_query (live read-only query)".to_owned(),
        Source::Mock => "Source: mock (deterministic offline fixture)".to_owned(),
        Source::SyntheticOfflineModel => {
            "Source: synthetic_offline_model (offline model)".to_owned()
        }
        Source::Unavailable => {
            "Source: unavailable (no current telemetry sample; values are N/A)".to_owned()
        }
    }
}

#[cfg(test)]
#[path = "hud_tests.rs"]
mod tests;
