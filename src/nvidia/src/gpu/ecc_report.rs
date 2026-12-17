//! Pure, read-only ECC health report tri-state (`[A]` model, `[V]` host
//! tests; not wired into the KMD and not hardware-verified).
//!
//! Feature plan PT-5 (`docs/NVML_POLICY_MODEL.md`): an ECC report has three
//! distinct answers — **unsupported** (the SKU/device explicitly says ECC is
//! not supported), **unavailable** (capability is unknown or the live read
//! failed / was malformed), and **reported** (a validated live read supplied
//! counters). A failed read or unknown capability must **never** be encoded
//! as all-zero counts with status `Healthy`: unavailable is not a measured
//! zero, and zero-filling healthy is the old local-dispatcher lie that
//! `rmapi/controls.rs` already refuses with `NOT_SUPPORTED`.
//!
//! Provenance: clean-room values already in `nvml_policy_model.rs`
//! (`EccCounters`, `EccState`, `EccStatus`); `RUSD_MEM_ERROR_COUNTS` layout
//! (`cl00de.h:176-181`), `NV2080_CTRL_CMD_ECC_GET_AGGREGATE_ERROR_COUNTS
//! 0x2080_3403`, and `NV2080_CTRL_FB_INFO_INDEX_ALLOW_PAGE_RETIREMENT`
//! (`ctrl2080fb.h:364`) as cited in `docs/NVML_POLICY_MODEL.md`. The live
//! ECC capability query/reply shape is **OPEN** and is not guessed here.
//!
//! Read-only guarantees:
//! - No reset API (no volatile-counter clear) and no page-retire API.
//! - Retired-page counts are **not** part of this report: the model's
//!   "one page per double-bit error" rule is model policy, not hardware
//!   fact, and no validated read-only source for retired pages is pinned.
//! - All exposed arithmetic is checked; overflowing totals fail closed to
//!   `None` instead of wrapping.

use super::nvml_policy_model::{EccCounters, EccState, EccStatus};

/// Read-only ECC report. The three variants are deliberately distinct
/// discriminants so clients cannot collapse "not supported" or "read
/// unavailable" into a zeroed healthy reading.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EccReport {
    /// The device/capability query explicitly reports ECC is not supported.
    Unsupported,
    /// ECC capability is unknown, or the live read failed / was truncated /
    /// malformed. This is not a measured zero count.
    Unavailable,
    /// A validated read supplied counters.
    Reported(EccReported),
}

/// Validated ECC readings and their status. Fields are private so the
/// status/counter invariants cannot be bypassed by struct literals.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EccReported {
    counters: EccCounters,
    status: EccStatus,
    retirement_threshold: Option<u32>,
}

impl EccReported {
    /// Raw volatile/aggregate corrected/uncorrected counters.
    pub const fn counters(self) -> EccCounters {
        self.counters
    }

    /// Health status derived from the counters and model-policy threshold.
    pub const fn status(self) -> EccStatus {
        self.status
    }

    /// Retirement threshold label only (`None` when unknown / zero). This is
    /// a model-policy input, not a claim that hardware retired any pages.
    pub const fn retirement_threshold(self) -> Option<u32> {
        self.retirement_threshold
    }

    /// Sum of volatile + aggregate corrected (single-bit) counts, or `None`
    /// on `u64` overflow (fail-closed, never wrapping).
    pub const fn total_corrected_errors(self) -> Option<u64> {
        match self
            .counters
            .volatile_single_bit
            .checked_add(self.counters.aggregate_single_bit)
        {
            Some(total) => Some(total),
            None => None,
        }
    }

    /// Sum of volatile + aggregate uncorrected (double-bit) counts, or
    /// `None` on `u64` overflow (fail-closed, never wrapping).
    pub const fn total_uncorrected_errors(self) -> Option<u64> {
        match self
            .counters
            .volatile_double_bit
            .checked_add(self.counters.aggregate_double_bit)
        {
            Some(total) => Some(total),
            None => None,
        }
    }

    /// Both checked totals; `None` if either sum would overflow.
    pub const fn totals(self) -> Option<(u64, u64)> {
        match (
            self.total_corrected_errors(),
            self.total_uncorrected_errors(),
        ) {
            (Some(corrected), Some(uncorrected)) => Some((corrected, uncorrected)),
            _ => None,
        }
    }
}

const fn normalized_threshold(retirement_threshold: Option<u32>) -> Option<u32> {
    match retirement_threshold {
        Some(value) if value != 0 => Some(value),
        _ => None,
    }
}

const fn status_from_counters(counters: EccCounters) -> EccStatus {
    if counters.volatile_double_bit > 0 || counters.aggregate_double_bit > 0 {
        EccStatus::Degraded
    } else {
        EccStatus::Healthy
    }
}

impl EccReport {
    /// Capability was not determined (or capability query is unpinned):
    /// fail closed to `Unavailable`, never a fabricated healthy zero.
    pub const fn capability_unknown() -> Self {
        Self::Unavailable
    }

    /// Explicit capability answer: ECC is not supported on this device.
    pub const fn unsupported() -> Self {
        Self::Unsupported
    }

    /// Live read failed, reply was truncated/malformed, or no valid source
    /// exists. Distinct from a `Reported` all-zero counter set.
    pub const fn unavailable() -> Self {
        Self::Unavailable
    }

    /// Build a report from validated live counters and an optional
    /// retirement-threshold label.
    ///
    /// `retirement_threshold` is `None` when unknown or zero. When the
    /// threshold is unknown, the status is `Degraded` only when a double-bit
    /// (uncorrected) counter is above zero; otherwise `Healthy`. With no
    /// validated retired-page source, this constructor never claims
    /// `RetirementThresholdExceeded`.
    pub const fn reported(counters: EccCounters, retirement_threshold: Option<u32>) -> Self {
        Self::Reported(EccReported {
            counters,
            status: status_from_counters(counters),
            retirement_threshold: normalized_threshold(retirement_threshold),
        })
    }

    /// Adapter from the existing pure `EccState` model.
    ///
    /// The returned report exposes the model's counters, status and threshold
    /// label, but **not** the model's `retired_pages` count: that field is
    /// model policy ("one retired page per double-bit error"), not a pinned
    /// hardware report. `EccState::record` overflow already fails closed in
    /// the model; this adapter performs no mutation, reset, or retirement.
    pub fn reported_from_model_state(state: &EccState) -> Self {
        Self::Reported(EccReported {
            counters: state.counters,
            status: state.status(),
            retirement_threshold: normalized_threshold(Some(state.retirement_threshold)),
        })
    }

    /// Rebuild a `Reported` report from decoded wire fields while enforcing
    /// the honesty invariants: a zero-filled "healthy" reading with any
    /// double-bit error is rejected, and `RetirementThresholdExceeded`
    /// requires a known non-zero threshold label.
    pub const fn reported_validated(
        counters: EccCounters,
        status: EccStatus,
        retirement_threshold: Option<u32>,
    ) -> Option<Self> {
        let threshold = normalized_threshold(retirement_threshold);
        let any_double = counters.volatile_double_bit > 0 || counters.aggregate_double_bit > 0;
        let valid = match status {
            EccStatus::Healthy => !any_double,
            EccStatus::Degraded => any_double,
            EccStatus::RetirementThresholdExceeded => threshold.is_some(),
        };
        if !valid {
            return None;
        }
        Some(Self::Reported(EccReported {
            counters,
            status,
            retirement_threshold: threshold,
        }))
    }

    /// Resolve a read attempt from `(capability, read_counts, threshold)`.
    ///
    /// Precedence is fail-closed:
    /// 1. capability `Some(false)` → `Unsupported`;
    /// 2. capability `None` (unknown) → `Unavailable` **even if** a zero
    ///    count buffer was supplied;
    /// 3. capability `Some(true)` with no valid read → `Unavailable`;
    /// 4. capability `Some(true)` with a read → `Reported` (where a real
    ///    all-zero read is `Reported` + `Healthy`, distinct from absence).
    pub const fn resolve(
        capability_supported: Option<bool>,
        read_counts: Option<EccCounters>,
        retirement_threshold: Option<u32>,
    ) -> Self {
        match capability_supported {
            Some(false) => Self::Unsupported,
            Some(true) => match read_counts {
                Some(counters) => Self::reported(counters, retirement_threshold),
                None => Self::Unavailable,
            },
            None => Self::Unavailable,
        }
    }

    /// Status for a reported reading, or `None` for Unsupported/Unavailable.
    pub const fn status(self) -> Option<EccStatus> {
        match self {
            Self::Reported(reported) => Some(reported.status()),
            _ => None,
        }
    }

    /// Counters for a reported reading, or `None` for Unsupported/Unavailable.
    pub const fn counters(self) -> Option<EccCounters> {
        match self {
            Self::Reported(reported) => Some(reported.counters()),
            _ => None,
        }
    }

    /// True only for an explicit unsupported capability answer.
    pub const fn is_unsupported(self) -> bool {
        matches!(self, Self::Unsupported)
    }

    /// True only for unavailable capability/read.
    pub const fn is_unavailable(self) -> bool {
        matches!(self, Self::Unavailable)
    }

    /// True only for a validated reading.
    pub const fn is_reported(self) -> bool {
        matches!(self, Self::Reported(_))
    }
}

#[cfg(test)]
mod tests;
