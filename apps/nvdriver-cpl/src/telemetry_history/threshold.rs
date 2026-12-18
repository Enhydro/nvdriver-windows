use super::model::TelemetryField;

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
