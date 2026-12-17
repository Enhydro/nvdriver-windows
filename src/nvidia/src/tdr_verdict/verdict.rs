//! Verdict classification over parsed klog observations and optional
//! bugcheck code (`[A]` static model; missing records stay `Unknown`,
//! never "no hang").

use super::bugcheck::{
    explain_bugcheck, BugcheckEvent, BugcheckExplanation, BUGCHECK_VIDEO_ENGINE_TIMEOUT_DETECTED,
    BUGCHECK_VIDEO_TDR_TIMEOUT_DETECTED,
};
use super::explain::{
    explain_dbg_info, explain_hw_timeout, explain_plan, explain_tdr_reset, DbgInfoAssessment,
    Explanation, HwTimeoutAssessment, TdrPlanExplanation, TdrResetExplanation, UnknownCause,
};
use super::klog::{decode_klog_observations, KlogTdrObservations};

/// Limitation always attached to a verdict.
pub const KLOG_LIMITATION_NOTE: &str = "klog is a fixed 16 KiB ring and can wrap or drop capped noisy tags; absence of a record is not proof that no TDR or hang occurred";
/// Extra note when the supplied log looks truncated/lossy.
pub const KLOG_TRUNCATION_NOTE: &str = "input reached the 16 KiB ring bound, contains malformed lines, or ends with a partial line; earlier records may have been overwritten";
/// Neutral note for an empty/unknown retained log.
pub const NO_TDR_RECORD_NOTE: &str =
    "no TDR or hang record was found in the retained klog; the verdict is inconclusive";

// ---------------------------------------------------------------------------
// Verdict
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerdictClassification {
    /// TDR reset/restart records observed; no bugcheck code supplied.
    TdrRecoveryObserved,
    /// A real bugcheck code supplied; no TDR records in retained klog.
    BugcheckObserved,
    /// A real bugcheck code and TDR records both observed.
    TdrAndBugcheckObserved,
    /// TDR records plus a live-dump-only code (`0x117`/`0x141`).
    TdrAndLiveDumpObserved,
    /// Only a live-dump-only code (`0x117`/`0x141`) supplied.
    LiveDumpTimeoutObserved,
    /// Only HwTout / KdDbgInf evidence in the retained klog.
    HangEvidenceObserved,
    /// No TDR/hang evidence in retained klog; never means "no hang".
    Inconclusive,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TdrVerdict {
    /// Primary verdict classification.
    pub classification: VerdictClassification,
    /// Human-facing one-line summary (static text).
    pub summary: &'static str,
    /// True when any valid TDR reset/restart record was observed.
    pub tdr_observed: bool,
    /// `TdrRst` assessment or Unknown when absent.
    pub tdr_reset: Explanation<TdrResetExplanation>,
    /// Reset `TdrPlan` assessment or Unknown when absent.
    pub reset_plan: Explanation<TdrPlanExplanation>,
    /// Restart `TdrPlan` assessment or Unknown when absent.
    pub restart_plan: Explanation<TdrPlanExplanation>,
    /// `KdDbgInf` assessment or Unknown when absent.
    pub collect_dbg_info: Explanation<DbgInfoAssessment>,
    /// `HwTout` assessment or Unknown when absent.
    pub hardware_timeout: Explanation<HwTimeoutAssessment>,
    /// Supplied bugcheck explanation or Unknown(NotProvided).
    pub bugcheck: Explanation<BugcheckExplanation>,
    /// True when input length/malformed/partial-tail indicates the retained
    /// ring may be truncated or overwritten.
    pub evidence_lossy: bool,
    /// Always present: fixed-ring absence caveat.
    pub limitation_note: &'static str,
    /// Present when evidence_lossy is true.
    pub truncation_note: Option<&'static str>,
}

fn missing_cause(observations: &KlogTdrObservations) -> UnknownCause {
    if observations.evidence_lossy() {
        UnknownCause::IncompleteRing
    } else {
        UnknownCause::MissingRecord
    }
}

fn classify(
    observations: &KlogTdrObservations,
    bugcheck: Option<BugcheckEvent>,
) -> VerdictClassification {
    let tdr_observed = observations.has_tdr_record();
    let has_bugcheck = bugcheck.is_some();
    let live_dump_only = matches!(
        bugcheck.map(|event| event.code),
        Some(BUGCHECK_VIDEO_TDR_TIMEOUT_DETECTED | BUGCHECK_VIDEO_ENGINE_TIMEOUT_DETECTED)
    );
    let real_bugcheck = has_bugcheck && !live_dump_only;
    let hang_evidence = observations.hw_timeout.is_some() || observations.dbg_info.is_some();
    match (tdr_observed, real_bugcheck, live_dump_only, hang_evidence) {
        (true, true, _, _) => VerdictClassification::TdrAndBugcheckObserved,
        (true, false, true, _) => VerdictClassification::TdrAndLiveDumpObserved,
        (true, false, false, _) => VerdictClassification::TdrRecoveryObserved,
        (false, true, _, _) => VerdictClassification::BugcheckObserved,
        (false, false, true, _) => VerdictClassification::LiveDumpTimeoutObserved,
        (false, false, false, true) => VerdictClassification::HangEvidenceObserved,
        (false, false, false, false) => VerdictClassification::Inconclusive,
    }
}

const fn summary_for(classification: VerdictClassification) -> &'static str {
    match classification {
        VerdictClassification::TdrRecoveryObserved => {
            "TDR reset/restart activity observed in the retained klog"
        }
        VerdictClassification::BugcheckObserved => {
            "a bugcheck code was supplied; no TDR record was present in the retained klog"
        }
        VerdictClassification::TdrAndBugcheckObserved => {
            "TDR reset/restart activity and a real bugcheck code were both observed"
        }
        VerdictClassification::TdrAndLiveDumpObserved => {
            "TDR reset/restart activity and a live-dump-only timeout code were both observed"
        }
        VerdictClassification::LiveDumpTimeoutObserved => {
            "a live-dump-only timeout code (0x117/0x141) was supplied; this is not a real bugcheck by itself"
        }
        VerdictClassification::HangEvidenceObserved => {
            "hang-related debug-info or hardware-timeout evidence observed without a TDR/restart record"
        }
        VerdictClassification::Inconclusive => NO_TDR_RECORD_NOTE,
    }
}

/// Build the pure verdict from parsed observations and an optional
/// bugcheck/event code. Missing fields stay `Unknown` with the ring-loss
/// cause when the input is incomplete.
pub fn decode_tdr_verdict(
    observations: &KlogTdrObservations,
    bugcheck: Option<BugcheckEvent>,
) -> TdrVerdict {
    let classification = classify(observations, bugcheck);
    let cause = missing_cause(observations);
    let evidence_lossy = observations.evidence_lossy();
    TdrVerdict {
        classification,
        summary: summary_for(classification),
        tdr_observed: observations.has_tdr_record(),
        tdr_reset: match observations.tdr_reset {
            Some(record) => Explanation::Known(explain_tdr_reset(record)),
            None => Explanation::Unknown(cause),
        },
        reset_plan: match observations.tdr_plan_reset {
            Some(record) => Explanation::Known(explain_plan(record)),
            None => Explanation::Unknown(cause),
        },
        restart_plan: match observations.tdr_plan_restart {
            Some(record) => Explanation::Known(explain_plan(record)),
            None => Explanation::Unknown(cause),
        },
        collect_dbg_info: match observations.dbg_info {
            Some(record) => Explanation::Known(explain_dbg_info(record)),
            None => Explanation::Unknown(cause),
        },
        hardware_timeout: match observations.hw_timeout {
            Some(record) => Explanation::Known(explain_hw_timeout(record)),
            None => Explanation::Unknown(cause),
        },
        bugcheck: match bugcheck {
            Some(event) => Explanation::Known(explain_bugcheck(event)),
            None => Explanation::Unknown(UnknownCause::NotProvided),
        },
        evidence_lossy,
        limitation_note: KLOG_LIMITATION_NOTE,
        truncation_note: if evidence_lossy {
            Some(KLOG_TRUNCATION_NOTE)
        } else {
            None
        },
    }
}

/// Convenience: parse klog text bytes and immediately decode the verdict.
pub fn decode_tdr_verdict_from_klog(klog: &[u8], bugcheck: Option<BugcheckEvent>) -> TdrVerdict {
    let observations = decode_klog_observations(klog);
    decode_tdr_verdict(&observations, bugcheck)
}
