//! User-facing bugcheck meanings for the TDR/engine-timeout family
//! (`0x116`, `0x117`, `0x119`, `0x141`) translated from public Microsoft
//! Learn pages and `docs/TDR_RECOVERY_KERNEL_SPEC.md` §1.6. Static text
//! only: no blame, no system-setting mutation guidance.

use super::explain::{Explanation, UnknownCause};

/// `VIDEO_TDR_FAILURE` (real bugcheck).
pub const BUGCHECK_VIDEO_TDR_FAILURE: u32 = 0x116;
/// `VIDEO_TDR_TIMEOUT_DETECTED` (live dump only).
pub const BUGCHECK_VIDEO_TDR_TIMEOUT_DETECTED: u32 = 0x117;
/// `VIDEO_SCHEDULER_INTERNAL_ERROR` (real bugcheck).
pub const BUGCHECK_VIDEO_SCHEDULER_INTERNAL_ERROR: u32 = 0x119;
/// `VIDEO_ENGINE_TIMEOUT_DETECTED` (live dump only).
pub const BUGCHECK_VIDEO_ENGINE_TIMEOUT_DETECTED: u32 = 0x141;

// ---------------------------------------------------------------------------
// Bugcheck meanings (public Learn facts translated to static text)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BugcheckKind {
    /// Real `KeBugCheckEx` bugcheck (crash dump).
    RealBugcheck,
    /// Live-dump-only diagnostic code; not a real bugcheck by itself.
    LiveDumpOnly,
    /// Not a TDR-family code known to this decoder.
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SchedulerViolation {
    /// Parameter 1 = `0x1`: invalid fence ID.
    InvalidFenceId,
    /// Parameter 1 = `0x2`: failed submit/preempt.
    FailedSubmitOrPreempt,
    /// Parameter 1 = `0x5`: failed system/paging command.
    FailedSystemOrPagingCommand,
    /// Parameter 1 = `0x9`: failed cancel.
    FailedCancel,
    /// Parameter 1 = `0xA`: invalid aborted fence.
    InvalidAbortedFence,
    /// Parameter 1 = `0x10`: unexpected interrupt after engine reset.
    UnexpectedInterruptAfterEngineReset,
    /// Parameter 1 = `0x11`: incorrect suspend fence.
    IncorrectSuspendFence,
    /// Parameter 1 = `0x12`: monitored fence update failure.
    MonitoredFenceUpdateFailure,
    /// Parameter 1 = `0x13`: current fence update failure.
    CurrentFenceUpdateFailure,
    /// Parameter 1 = `0x400`/`0x1000`/`0xA000`/`0x10000`: internal OS state.
    InternalOsStateError,
    /// Parameter 1 = `0xE00`: OS ran out of pre-allocated passive-flip packets.
    PassiveFlipPacketAllocationFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BugcheckEvent {
    /// Bugcheck/event code (`0x116`, `0x117`, `0x119`, `0x141`, or other).
    pub code: u32,
    /// Up to four bugcheck parameters.
    pub params: [u64; 4],
}

impl BugcheckEvent {
    pub const fn new(code: u32) -> Self {
        Self {
            code,
            params: [0; 4],
        }
    }

    pub const fn with_param1(code: u32, param1: u64) -> Self {
        Self {
            code,
            params: [param1, 0, 0, 0],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BugcheckExplanation {
    /// Supplied bugcheck/event code.
    pub code: u32,
    /// Bugcheck parameter 1 when supplied (use `with_param1`).
    pub param1: Option<u64>,
    /// Public classification: real bugcheck, live dump only, or unknown.
    pub kind: BugcheckKind,
    /// Public symbolic name when the code is in the TDR family.
    pub name: Explanation<&'static str>,
    /// Concise public meaning; `Unknown` for unrecognized codes.
    pub meaning: Explanation<&'static str>,
    /// Public-meaning-only guidance; never suggests mutating system settings.
    pub user_guidance: &'static str,
    /// Decoded for `0x119` parameter 1; otherwise Unknown(NotApplicable) or
    /// Unknown(NotProvided)/Unknown(UnrecognizedValue).
    pub scheduler_violation: Explanation<SchedulerViolation>,
}

/// Decode the `0x119` `VIDEO_SCHEDULER_INTERNAL_ERROR` parameter-1 classes
/// from `docs/TDR_RECOVERY_KERNEL_SPEC.md` §1.6 (public Learn meanings).
pub const fn decode_scheduler_violation(param1: u64) -> Option<SchedulerViolation> {
    match param1 {
        0x1 => Some(SchedulerViolation::InvalidFenceId),
        0x2 => Some(SchedulerViolation::FailedSubmitOrPreempt),
        0x5 => Some(SchedulerViolation::FailedSystemOrPagingCommand),
        0x9 => Some(SchedulerViolation::FailedCancel),
        0xA => Some(SchedulerViolation::InvalidAbortedFence),
        0x10 => Some(SchedulerViolation::UnexpectedInterruptAfterEngineReset),
        0x11 => Some(SchedulerViolation::IncorrectSuspendFence),
        0x12 => Some(SchedulerViolation::MonitoredFenceUpdateFailure),
        0x13 => Some(SchedulerViolation::CurrentFenceUpdateFailure),
        0x400 | 0x1000 | 0xA000 | 0x10000 => Some(SchedulerViolation::InternalOsStateError),
        0xE00 => Some(SchedulerViolation::PassiveFlipPacketAllocationFailed),
        _ => None,
    }
}

const GUIDANCE_BUGCHECK: &str =
    "keep the crash dump and note the driver and Windows versions; this tool does not suggest changing system settings";
const GUIDANCE_LIVE_DUMP: &str =
    "inspect the live dump for the stalled path; this tool does not suggest changing system settings";
const GUIDANCE_UNKNOWN: &str =
    "look up this code in the standard bugcheck reference; no meaning is inferred here";

/// Explain a supplied bugcheck/event code. Unknown codes stay explicit
/// `Unknown(UnrecognizedValue)` and never receive speculative blame.
pub const fn explain_bugcheck(event: BugcheckEvent) -> BugcheckExplanation {
    let param1 = event.params[0];
    match event.code {
        BUGCHECK_VIDEO_TDR_FAILURE => BugcheckExplanation {
            code: event.code,
            param1: Some(param1),
            kind: BugcheckKind::RealBugcheck,
            name: Explanation::Known("VIDEO_TDR_FAILURE"),
            meaning: Explanation::Known(
                "the GPU timed out and Windows could not recover the display driver (real bugcheck)",
            ),
            user_guidance: GUIDANCE_BUGCHECK,
            scheduler_violation: Explanation::Unknown(UnknownCause::NotApplicable),
        },
        BUGCHECK_VIDEO_TDR_TIMEOUT_DETECTED => BugcheckExplanation {
            code: event.code,
            param1: Some(param1),
            kind: BugcheckKind::LiveDumpOnly,
            name: Explanation::Known("VIDEO_TDR_TIMEOUT_DETECTED"),
            meaning: Explanation::Known(
                "Windows generated a live dump because the display driver did not respond in time; this code is a live dump, not a real bugcheck by itself",
            ),
            user_guidance: GUIDANCE_LIVE_DUMP,
            scheduler_violation: Explanation::Unknown(UnknownCause::NotApplicable),
        },
        BUGCHECK_VIDEO_SCHEDULER_INTERNAL_ERROR => {
            let scheduler_violation = if param1 == 0 {
                Explanation::Unknown(UnknownCause::UnrecognizedValue)
            } else if let Some(violation) = decode_scheduler_violation(param1) {
                Explanation::Known(violation)
            } else {
                Explanation::Unknown(UnknownCause::UnrecognizedValue)
            };
            BugcheckExplanation {
                code: event.code,
                param1: Some(param1),
                kind: BugcheckKind::RealBugcheck,
                name: Explanation::Known("VIDEO_SCHEDULER_INTERNAL_ERROR"),
                meaning: Explanation::Known(
                    "the GPU scheduler detected a fatal driver violation (real bugcheck); parameter 1 identifies the violation class",
                ),
                user_guidance: GUIDANCE_BUGCHECK,
                scheduler_violation,
            }
        }
        BUGCHECK_VIDEO_ENGINE_TIMEOUT_DETECTED => BugcheckExplanation {
            code: event.code,
            param1: Some(param1),
            kind: BugcheckKind::LiveDumpOnly,
            name: Explanation::Known("VIDEO_ENGINE_TIMEOUT_DETECTED"),
            meaning: Explanation::Known(
                "one GPU engine did not respond in time and Windows captured a live dump; this code is a live dump, not a real bugcheck by itself",
            ),
            user_guidance: GUIDANCE_LIVE_DUMP,
            scheduler_violation: Explanation::Unknown(UnknownCause::NotApplicable),
        },
        _ => BugcheckExplanation {
            code: event.code,
            param1: Some(param1),
            kind: BugcheckKind::Unknown,
            name: Explanation::Unknown(UnknownCause::UnrecognizedValue),
            meaning: Explanation::Unknown(UnknownCause::UnrecognizedValue),
            user_guidance: GUIDANCE_UNKNOWN,
            scheduler_violation: Explanation::Unknown(UnknownCause::NotApplicable),
        },
    }
}
