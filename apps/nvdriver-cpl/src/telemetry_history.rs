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

mod model;
mod threshold;

/// Maximum number of samples retained in memory. Older samples are dropped.
pub const HISTORY_CAPACITY: usize = 600;

pub use model::{FieldStats, SeriesPoint, TelemetryField, TelemetryHistory, TimedTelemetry};
pub use threshold::{evaluate, ThresholdRule, ThresholdState};

#[cfg(test)]
use crate::backend::Telemetry;
#[cfg(test)]
use crate::source::Source;

#[cfg(test)]
#[path = "telemetry_history_tests.rs"]
mod tests;
