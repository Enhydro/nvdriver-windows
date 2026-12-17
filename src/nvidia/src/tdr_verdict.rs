//! Pure TDR / hang verdict decoder and user-facing bugcheck meanings
//! (`[A]` static model derived from public specs + in-repo klog shapes;
//! `[V]` host tests; unwired — no KMD/CPL consumer yet).
//!
//! Feature plan PT-8c (`docs/TDR_RECOVERY_KERNEL_SPEC.md` §1.6, §6,
//! `docs/ETW_BUGCHECK_DIAG_SPEC.md` §2.4): users see only a flicker and
//! generic Windows text after a recovery or bugcheck. This module decodes
//! the existing bounded klog record text shapes (`TdrRst`, `TdrPlan`,
//! `KdDbgInf`, `HwTout`) plus an optional bugcheck code into labelled facts
//! and a `Known`/`Unknown` explanation. It does not touch hardware, issue
//! commands, or replace any OS diagnostic surface.
//!
//! Provenance:
//! - klog text format: `kernel-wddm/src/klog.rs` (16 KiB ring,
//!   `<tag> a=0x... b=0x... c=0x... d=0x...`, `record_str` capped at 160).
//! - field meanings: `kernel-wddm/src/dxgk.rs` `TdrRst`/`TdrPlan`/`KdDbgInf`
//!   and `kernel-wddm/src/hw_exec.rs` `HwTout`, specified in
//!   `docs/TDR_RECOVERY_KERNEL_SPEC.md` §6.1.
//! - restart codes: `kernel-wddm/src/vblank_chain.rs::restart_after_tdr`
//!   (0 success, 1 no flip chain, 2 model reject, 3 no head armed) — raw
//!   values only; code 3 classification is OPEN O9 in the spec.
//! - bugcheck meanings: public Microsoft Learn bugcheck reference pages
//!   `0x116`, `0x117`, `0x119`, `0x141` (URLs in the spec §8); parameter-1
//!   scheduler violations table copied as facts from spec §1.6.
//!
//! Honesty rules:
//! - Absence is inconclusive: the klog ring is fixed 16 KiB and lossy /
//!   noisy-tag capped, so missing or overwritten records stay `Unknown`;
//!   never infer "no hang" from absence.
//! - Malformed/truncated lines never become facts; a partial tail is noted
//!   and ignored.
//! - `0x117`/`0x141` are live-dump-only codes, distinguished from real
//!   bugchecks `0x116`/`0x119`.
//! - Restart code 3 is shown as raw code + neutral fact text (OPEN O9).
//! - Guidance uses public meanings only and never suggests mutating system
//!   settings (no registry timeout edits).

pub mod bugcheck;
pub mod explain;
pub mod klog;
pub mod verdict;

pub use bugcheck::{
    decode_scheduler_violation, explain_bugcheck, BugcheckEvent, BugcheckExplanation, BugcheckKind,
    SchedulerViolation, BUGCHECK_VIDEO_ENGINE_TIMEOUT_DETECTED,
    BUGCHECK_VIDEO_SCHEDULER_INTERNAL_ERROR, BUGCHECK_VIDEO_TDR_FAILURE,
    BUGCHECK_VIDEO_TDR_TIMEOUT_DETECTED,
};
pub use explain::{
    decode_plan_lifecycle, explain_collect_reason, explain_restart_code, CollectReasonMeaning,
    DbgInfoAssessment, Explanation, HwTimeoutAssessment, PlanLifecycle, RestartCodeExplanation,
    RestartOutcome, TdrPlanExplanation, TdrResetExplanation, UnknownCause,
};
pub use klog::{
    decode_klog_observations, DbgInfoRecord, HwTimeoutRecord, KlogTdrObservations, TdrPlanRecord,
    KLOG_RING_BYTES, MAX_KLOG_TAG_BYTES,
};
pub use verdict::{
    decode_tdr_verdict, decode_tdr_verdict_from_klog, TdrVerdict, VerdictClassification,
    KLOG_LIMITATION_NOTE, KLOG_TRUNCATION_NOTE, NO_TDR_RECORD_NOTE,
};

#[cfg(test)]
mod tests;
