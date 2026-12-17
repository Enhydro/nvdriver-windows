//! Tuning (read-only) page, backed by the backend tuning-state and
//! tuning-limits query models when a backend implements them.

use super::{source, PageModel, QuerySource, ViewRow};
use crate::backend::{TuningLimits, TuningState};

/// Current tuning-state rows, or per-field `not available` with the
/// backend error when the state query is not wired.
fn push_tuning_state_rows(
    page: &mut PageModel,
    state: Option<TuningState>,
    state_error: Option<&str>,
    mock: bool,
) {
    let missing = state_error.unwrap_or("live tuning state query unavailable");
    let rows = [
        (
            "Power limit",
            state.map(|value| value.power_limit_mw),
            " mW",
        ),
        ("Fan", state.map(|value| u32::from(value.fan_pct)), "%"),
        ("SM clock", state.map(|value| value.sm_clock_mhz), " MHz"),
        (
            "Memory clock",
            state.map(|value| value.mem_clock_mhz),
            " MHz",
        ),
    ];
    for (label, value, suffix) in rows {
        match value {
            Some(value) => page.rows.push(ViewRow::available(
                label,
                format!("{value}{suffix}"),
                source(mock, QuerySource::BackendTuningState),
            )),
            None => page.rows.push(ViewRow::not_available(
                label,
                source(mock, QuerySource::BackendTuningState),
                missing.to_owned(),
            )),
        }
    }
}

/// Tuning-limit rows, or per-field `not available` with the error.
fn push_tuning_limit_rows(
    page: &mut PageModel,
    limits: Option<TuningLimits>,
    limits_error: Option<&str>,
    mock: bool,
) {
    let missing = limits_error.unwrap_or("live tuning limits query unavailable");
    let rows = [
        (
            "Minimum power limit",
            limits.map(|value| value.min_power_mw),
            " mW",
        ),
        (
            "Maximum power limit",
            limits.map(|value| value.max_power_mw),
            " mW",
        ),
        (
            "Maximum fan",
            limits.map(|value| u32::from(value.max_fan_pct)),
            "%",
        ),
        (
            "Maximum SM clock",
            limits.map(|value| value.max_sm_clock_mhz),
            " MHz",
        ),
        (
            "Maximum memory clock",
            limits.map(|value| value.max_mem_clock_mhz),
            " MHz",
        ),
    ];
    for (label, value, suffix) in rows {
        match value {
            Some(value) => page.rows.push(ViewRow::available(
                label,
                format!("{value}{suffix}"),
                source(mock, QuerySource::BackendTuningLimits),
            )),
            None => page.rows.push(ViewRow::not_available(
                label,
                source(mock, QuerySource::BackendTuningLimits),
                missing.to_owned(),
            )),
        }
    }
}

pub fn tuning_page(
    state: Option<TuningState>,
    limits: Option<TuningLimits>,
    state_error: Option<&str>,
    limits_error: Option<&str>,
    mock: bool,
) -> PageModel {
    let mut page = PageModel::new("Tuning (read-only)");
    push_tuning_state_rows(&mut page, state, state_error, mock);
    push_tuning_limit_rows(&mut page, limits, limits_error, mock);
    page.notices.push(
        "Live fan, power, and clock writes are disabled until verified KMD write escapes exist."
            .to_owned(),
    );
    page
}
