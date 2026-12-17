//! Reusable `Known`/`Unknown` explanations and labelled record decoding
//! for TDR lifecycle states, restart codes, and collect-debug-info reasons
//! (`[A]` static model over public Learn/spec facts).

use crate::gpu::power_lifecycle_model::LifecycleState;
use crate::tdr_recovery::TdrResetRecord;

use super::klog::{DbgInfoRecord, HwTimeoutRecord, TdrPlanRecord};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnknownCause {
    /// Record was not present in the retained input.
    MissingRecord,
    /// Caller supplied no value (e.g. no bugcheck code).
    NotProvided,
    /// Field does not apply to this record/code.
    NotApplicable,
    /// Value/opcode is outside the documented set.
    UnrecognizedValue,
    /// The input is lossy/truncated, so absence is not evidence.
    IncompleteRing,
}

/// `Known(value)` or `Unknown(reason)` explanation wrapper.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Explanation<T> {
    /// Value decoded to a known documented meaning.
    Known(T),
    /// Missing/unrecognized/incomplete evidence with the cause recorded.
    Unknown(UnknownCause),
}

impl<T> Explanation<T> {
    /// True for `Explanation::Known`.
    pub const fn is_known(&self) -> bool {
        matches!(self, Self::Known(_))
    }

    /// True for `Explanation::Unknown`.
    pub const fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown(_))
    }

    /// Unknown cause when the value is `Unknown`.
    pub const fn cause(&self) -> Option<UnknownCause> {
        match self {
            Self::Known(_) => None,
            Self::Unknown(cause) => Some(*cause),
        }
    }
}

// ---------------------------------------------------------------------------
// Raw klog observations / structural parser
// ---------------------------------------------------------------------------

// ---------------------------------------------------------------------------
// Labeled record explanations
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanLifecycle {
    /// Decoded lifecycle state code `0..=9`.
    State(LifecycleState),
    /// `0xFFFF` emitted by `present_gate::note_tdr` on a rejected transition.
    InvalidTransitionMarker,
}

impl PlanLifecycle {
    /// Short human-readable label for status lines.
    pub const fn label(self) -> &'static str {
        match self {
            Self::State(LifecycleState::Uninitialized) => "Uninitialized",
            Self::State(LifecycleState::Starting) => "Starting",
            Self::State(LifecycleState::RunningD0) => "RunningD0",
            Self::State(LifecycleState::TransitioningD3) => "TransitioningD3",
            Self::State(LifecycleState::SleepingD3) => "SleepingD3",
            Self::State(LifecycleState::ResumingD0) => "ResumingD0",
            Self::State(LifecycleState::Stopping) => "Stopping",
            Self::State(LifecycleState::Stopped) => "Stopped",
            Self::State(LifecycleState::SurpriseRemoved) => "SurpriseRemoved",
            Self::State(LifecycleState::TdrResetting) => "TdrResetting",
            Self::InvalidTransitionMarker => "InvalidTransitionMarker(0xFFFF)",
        }
    }
}

/// Decode the `TdrPlan.a` lifecycle `to_state` code (matches
/// `present_gate.rs::state_code`; 0..=9 states, 0xFFFF rejected transition).
pub const fn decode_plan_lifecycle(raw: u64) -> Explanation<PlanLifecycle> {
    match raw {
        0 => Explanation::Known(PlanLifecycle::State(LifecycleState::Uninitialized)),
        1 => Explanation::Known(PlanLifecycle::State(LifecycleState::Starting)),
        2 => Explanation::Known(PlanLifecycle::State(LifecycleState::RunningD0)),
        3 => Explanation::Known(PlanLifecycle::State(LifecycleState::TransitioningD3)),
        4 => Explanation::Known(PlanLifecycle::State(LifecycleState::SleepingD3)),
        5 => Explanation::Known(PlanLifecycle::State(LifecycleState::ResumingD0)),
        6 => Explanation::Known(PlanLifecycle::State(LifecycleState::Stopping)),
        7 => Explanation::Known(PlanLifecycle::State(LifecycleState::Stopped)),
        8 => Explanation::Known(PlanLifecycle::State(LifecycleState::SurpriseRemoved)),
        9 => Explanation::Known(PlanLifecycle::State(LifecycleState::TdrResetting)),
        0xFFFF => Explanation::Known(PlanLifecycle::InvalidTransitionMarker),
        _ => Explanation::Unknown(UnknownCause::UnrecognizedValue),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartOutcome {
    /// Code 0: both chains re-armed (fact from `restart_after_tdr`).
    RearmedChains,
    /// Code 1: no flip chain existed.
    NoFlipChain,
    /// Code 2: flip-chain re-arm was rejected.
    FlipChainRejected,
    /// Code 3: no head was armed before reset (OPEN O9 classification).
    NoHeadArmed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RestartCodeExplanation {
    /// Raw `TdrPlan.d` restart code as logged.
    pub raw_code: u64,
    /// Known outcome for codes 0..=3; unknown otherwise.
    pub outcome: Explanation<RestartOutcome>,
    /// Neutral fact text; never classifies code 3 as benign.
    pub fact: &'static str,
}

/// Decode the `TdrPlan.d` restart code. Always preserves the raw code;
/// unrecognized codes stay Unknown. Code 3's impact is OPEN O9.
pub const fn explain_restart_code(raw_code: u64) -> RestartCodeExplanation {
    match raw_code {
        0 => RestartCodeExplanation {
            raw_code,
            outcome: Explanation::Known(RestartOutcome::RearmedChains),
            fact: "restart_after_tdr re-armed the proof and flip chains (raw code 0)",
        },
        1 => RestartCodeExplanation {
            raw_code,
            outcome: Explanation::Known(RestartOutcome::NoFlipChain),
            fact: "restart_after_tdr found no flip chain to re-arm (raw code 1)",
        },
        2 => RestartCodeExplanation {
            raw_code,
            outcome: Explanation::Known(RestartOutcome::FlipChainRejected),
            fact: "restart_after_tdr was rejected by the flip chain (raw code 2)",
        },
        3 => RestartCodeExplanation {
            raw_code,
            outcome: Explanation::Known(RestartOutcome::NoHeadArmed),
            fact: "no head was armed before the reset (raw model code 3; impact classification is OPEN O9)",
        },
        _ => RestartCodeExplanation {
            raw_code,
            outcome: Explanation::Unknown(UnknownCause::UnrecognizedValue),
            fact: "unrecognized restart_after_tdr code; raw value shown only",
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CollectReasonMeaning {
    /// `0`: no CollectDbgInfo reason was recorded before reset.
    NoneRecorded,
    /// `0x116` VIDEO_TDR_FAILURE.
    VideoTdrFailure,
    /// `0x117` VIDEO_TDR_TIMEOUT_DETECTED.
    VideoTdrTimeoutDetected,
    /// `0x119` VIDEO_SCHEDULER_INTERNAL_ERROR.
    VideoSchedulerInternalError,
    /// `0x141` VIDEO_ENGINE_TIMEOUT_DETECTED.
    VideoEngineTimeoutDetected,
}

/// Decode `TdrRst.a` / `KdDbgInf.a` reason codes against the public
/// bugcheck-family meanings. Unknown codes stay Unknown.
pub const fn explain_collect_reason(raw: u64) -> Explanation<CollectReasonMeaning> {
    match raw {
        0 => Explanation::Known(CollectReasonMeaning::NoneRecorded),
        0x116 => Explanation::Known(CollectReasonMeaning::VideoTdrFailure),
        0x117 => Explanation::Known(CollectReasonMeaning::VideoTdrTimeoutDetected),
        0x119 => Explanation::Known(CollectReasonMeaning::VideoSchedulerInternalError),
        0x141 => Explanation::Known(CollectReasonMeaning::VideoEngineTimeoutDetected),
        _ => Explanation::Unknown(UnknownCause::UnrecognizedValue),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TdrResetExplanation {
    /// Raw `TdrRst.a` collect reason value.
    pub collect_reason_raw: u64,
    /// Decoded meaning of `TdrRst.a`.
    pub collect_reason: Explanation<CollectReasonMeaning>,
    /// `TdrRst.b`: flips retired by the TDR drain.
    pub flip_retired: u64,
    /// `TdrRst.c`: 1-based adapter reset sequence number.
    pub reset_seq: u64,
    /// `TdrRst.d`: watchdog reset count captured before this reset.
    pub watchdog_count_before: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TdrPlanExplanation {
    /// Raw `TdrPlan.a` lifecycle to-state code.
    pub to_state_raw: u64,
    /// Decoded lifecycle state or rejected-transition marker.
    pub lifecycle: Explanation<PlanLifecycle>,
    /// `TdrPlan.b`: number of plan steps logged.
    pub plan_len: u64,
    /// `TdrPlan.c`: false for reset plan, true for restart plan.
    pub is_restart: bool,
    /// Decoded `TdrPlan.d` restart code and neutral fact text.
    pub restart_code: RestartCodeExplanation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DbgInfoAssessment {
    /// Raw `KdDbgInf.a` reason value.
    pub reason_raw: u64,
    /// Decoded reason meaning or Unknown.
    pub reason: Explanation<CollectReasonMeaning>,
    /// `KdDbgInf.b`: requested debug buffer size.
    pub buffer_size: u64,
    /// `KdDbgInf.c`: bytes written.
    pub written: u64,
    /// `KdDbgInf.d`: monotonic call counter.
    pub call_no: u64,
    /// True when the record's written count exceeds its requested buffer.
    pub written_exceeds_buffer: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HwTimeoutAssessment {
    /// Raw `HwTout.a` `GP_GET` value.
    pub gp_get: u64,
    /// Raw `HwTout.b` `GP_PUT_READ` value.
    pub gp_put_rd: u64,
    /// Raw `HwTout.c` `PB_GET` value.
    pub pb_get: u64,
    /// Raw `HwTout.d` node ordinal.
    pub node: u64,
    /// Whether `GP_GET == GP_PUT_READ` at the snapshot (raw fact only; it
    /// does not by itself prove work completed or hung).
    pub pointers_equal: bool,
}

pub(super) fn explain_tdr_reset(record: TdrResetRecord) -> TdrResetExplanation {
    TdrResetExplanation {
        collect_reason_raw: record.collect_reason,
        collect_reason: explain_collect_reason(record.collect_reason),
        flip_retired: record.flip_retired,
        reset_seq: record.reset_seq,
        watchdog_count_before: record.watchdog_count_before,
    }
}

pub(super) fn explain_plan(record: TdrPlanRecord) -> TdrPlanExplanation {
    TdrPlanExplanation {
        to_state_raw: record.to_state,
        lifecycle: decode_plan_lifecycle(record.to_state),
        plan_len: record.plan_len,
        is_restart: record.is_restart == 1,
        restart_code: explain_restart_code(record.restart_code),
    }
}

pub(super) fn explain_dbg_info(record: DbgInfoRecord) -> DbgInfoAssessment {
    DbgInfoAssessment {
        reason_raw: record.reason,
        reason: explain_collect_reason(record.reason),
        buffer_size: record.buffer_size,
        written: record.written,
        call_no: record.call_no,
        written_exceeds_buffer: record.written > record.buffer_size,
    }
}

pub(super) fn explain_hw_timeout(record: HwTimeoutRecord) -> HwTimeoutAssessment {
    HwTimeoutAssessment {
        gp_get: record.gp_get,
        gp_put_rd: record.gp_put_rd,
        pb_get: record.pb_get,
        node: record.node,
        pointers_equal: record.gp_get == record.gp_put_rd,
    }
}
