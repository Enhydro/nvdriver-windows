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

use crate::gpu::power_lifecycle_model::LifecycleState;
use crate::tdr_recovery::TdrResetRecord;

/// Fixed klog ring capacity (`kernel-wddm/src/klog.rs` `KLOG_CAP`).
pub const KLOG_RING_BYTES: usize = 16 * 1024;
/// Maximum accepted klog tag length for this structural decoder.
pub const MAX_KLOG_TAG_BYTES: usize = 32;

pub const BUGCHECK_VIDEO_TDR_FAILURE: u32 = 0x116;
pub const BUGCHECK_VIDEO_TDR_TIMEOUT_DETECTED: u32 = 0x117;
pub const BUGCHECK_VIDEO_SCHEDULER_INTERNAL_ERROR: u32 = 0x119;
pub const BUGCHECK_VIDEO_ENGINE_TIMEOUT_DETECTED: u32 = 0x141;

/// Limitation always attached to a verdict.
pub const KLOG_LIMITATION_NOTE: &str = "klog is a fixed 16 KiB ring and can wrap or drop capped noisy tags; absence of a record is not proof that no TDR or hang occurred";
/// Extra note when the supplied log looks truncated/lossy.
pub const KLOG_TRUNCATION_NOTE: &str = "input reached the 16 KiB ring bound, contains malformed lines, or ends with a partial line; earlier records may have been overwritten";
/// Neutral note for an empty/unknown retained log.
pub const NO_TDR_RECORD_NOTE: &str =
    "no TDR or hang record was found in the retained klog; the verdict is inconclusive";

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
    Known(T),
    Unknown(UnknownCause),
}

impl<T> Explanation<T> {
    pub const fn is_known(&self) -> bool {
        matches!(self, Self::Known(_))
    }

    pub const fn is_unknown(&self) -> bool {
        matches!(self, Self::Unknown(_))
    }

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TdrPlanRecord {
    /// `TdrPlan.a`: lifecycle `to_state` code (`present_gate::state_code`).
    pub to_state: u64,
    /// `TdrPlan.b`: plan length.
    pub plan_len: u64,
    /// `TdrPlan.c`: 0 reset plan, 1 restart plan.
    pub is_restart: u64,
    /// `TdrPlan.d`: `restart_after_tdr` code on restart, else 0.
    pub restart_code: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DbgInfoRecord {
    /// `KdDbgInf.a`: `DXGKARG_COLLECTDBGINFO.Reason`.
    pub reason: u64,
    /// `KdDbgInf.b`: requested buffer size.
    pub buffer_size: u64,
    /// `KdDbgInf.c`: bytes written.
    pub written: u64,
    /// `KdDbgInf.d`: monotonic call counter.
    pub call_no: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HwTimeoutRecord {
    /// `HwTout.a`: `GP_GET` pointer value at timeout.
    pub gp_get: u64,
    /// `HwTout.b`: `GP_PUT_READ` pointer value at timeout.
    pub gp_put_rd: u64,
    /// `HwTout.c`: `PB_GET` value at timeout.
    pub pb_get: u64,
    /// `HwTout.d`: node ordinal.
    pub node: u64,
}

/// Last-observed raw records plus structural parser health. `None` means no
/// valid record of that tag was present; counts keep overwrite visibility.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KlogTdrObservations {
    pub tdr_reset: Option<TdrResetRecord>,
    pub tdr_reset_count: u32,
    pub tdr_plan_reset: Option<TdrPlanRecord>,
    pub tdr_plan_restart: Option<TdrPlanRecord>,
    pub tdr_plan_count: u32,
    pub dbg_info: Option<DbgInfoRecord>,
    pub dbg_info_count: u32,
    pub hw_timeout: Option<HwTimeoutRecord>,
    pub hw_timeout_count: u32,
    /// Valid structured klog lines seen (including non-TDR tags).
    pub parsed_records: u32,
    /// Lines that looked like klog records but failed structural parse, or
    /// structural errors in recognized TDR tags.
    pub malformed_records: u32,
    /// Final line had no terminating newline and was ignored as partial.
    pub partial_tail: bool,
    /// Input length reached/exceeded the fixed 16 KiB ring capacity.
    pub input_at_ring_bound: bool,
}

impl KlogTdrObservations {
    /// True when missing records cannot be trusted as absence.
    pub const fn evidence_lossy(self) -> bool {
        self.input_at_ring_bound || self.partial_tail || self.malformed_records > 0
    }

    pub const fn has_tdr_record(self) -> bool {
        self.tdr_reset.is_some() || self.tdr_plan_reset.is_some() || self.tdr_plan_restart.is_some()
    }
}

fn ascii_hex_digit(byte: u8) -> Option<u64> {
    match byte {
        b'0'..=b'9' => Some(u64::from(byte - b'0')),
        b'a'..=b'f' => Some(u64::from(byte - b'a') + 10),
        b'A'..=b'F' => Some(u64::from(byte - b'A') + 10),
        _ => None,
    }
}

fn parse_hex_u64(token: &[u8]) -> Option<u64> {
    let digits = token
        .strip_prefix(b"0x")
        .or_else(|| token.strip_prefix(b"0X"))?;
    if digits.is_empty() || digits.len() > 16 {
        return None;
    }
    let mut value = 0u64;
    for digit in digits {
        value = value
            .checked_mul(16)?
            .checked_add(ascii_hex_digit(*digit)?)?;
    }
    Some(value)
}

fn parse_field(token: Option<&[u8]>, prefix: &[u8]) -> Option<u64> {
    let value = token?.strip_prefix(prefix)?;
    parse_hex_u64(value)
}

fn parse_four_fields(rest: &[u8]) -> Option<[u64; 4]> {
    let mut tokens = rest
        .split(|byte| byte.is_ascii_whitespace())
        .filter(|token| !token.is_empty());
    let a = parse_field(tokens.next(), b"a=")?;
    let b = parse_field(tokens.next(), b"b=")?;
    let c = parse_field(tokens.next(), b"c=")?;
    let d = parse_field(tokens.next(), b"d=")?;
    if tokens.next().is_some() {
        return None;
    }
    Some([a, b, c, d])
}

fn valid_tag(tag: &[u8]) -> bool {
    if tag.is_empty() || tag.len() > MAX_KLOG_TAG_BYTES {
        return false;
    }
    let Some((first, rest)) = tag.split_first() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    rest.iter()
        .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

fn all_printable_ascii(rest: &[u8]) -> bool {
    rest.iter()
        .all(|byte| *byte == b'\t' || (0x20..=0x7e).contains(byte))
}

fn saturating_inc(value: &mut u32) {
    *value = value.saturating_add(1);
}

fn observe_line(line: &[u8], obs: &mut KlogTdrObservations) {
    if line.is_empty() {
        return;
    }
    let split_at = line.iter().position(|byte| *byte == b' ' || *byte == b'\t');
    let Some(index) = split_at else {
        saturating_inc(&mut obs.malformed_records);
        return;
    };
    let Some(tag) = line.get(..index) else {
        saturating_inc(&mut obs.malformed_records);
        return;
    };
    if !valid_tag(tag) {
        saturating_inc(&mut obs.malformed_records);
        return;
    }
    let Some(mut rest) = line.get(index..) else {
        saturating_inc(&mut obs.malformed_records);
        return;
    };
    while let Some((first, tail)) = rest.split_first() {
        if *first == b' ' || *first == b'\t' {
            rest = tail;
        } else {
            break;
        }
    }
    match tag {
        b"TdrRst" => match parse_four_fields(rest) {
            Some([a, b, c, d]) => {
                saturating_inc(&mut obs.parsed_records);
                saturating_inc(&mut obs.tdr_reset_count);
                obs.tdr_reset = Some(TdrResetRecord {
                    collect_reason: a,
                    flip_retired: b,
                    reset_seq: c,
                    watchdog_count_before: d,
                });
            }
            None => saturating_inc(&mut obs.malformed_records),
        },
        b"TdrPlan" => match parse_four_fields(rest) {
            Some([a, b, c, d]) if c == 0 || c == 1 => {
                let record = TdrPlanRecord {
                    to_state: a,
                    plan_len: b,
                    is_restart: c,
                    restart_code: d,
                };
                saturating_inc(&mut obs.parsed_records);
                saturating_inc(&mut obs.tdr_plan_count);
                if c == 0 {
                    obs.tdr_plan_reset = Some(record);
                } else {
                    obs.tdr_plan_restart = Some(record);
                }
            }
            _ => saturating_inc(&mut obs.malformed_records),
        },
        b"KdDbgInf" => match parse_four_fields(rest) {
            Some([a, b, c, d]) => {
                saturating_inc(&mut obs.parsed_records);
                saturating_inc(&mut obs.dbg_info_count);
                obs.dbg_info = Some(DbgInfoRecord {
                    reason: a,
                    buffer_size: b,
                    written: c,
                    call_no: d,
                });
            }
            None => saturating_inc(&mut obs.malformed_records),
        },
        b"HwTout" => match parse_four_fields(rest) {
            Some([a, b, c, d]) => {
                saturating_inc(&mut obs.parsed_records);
                saturating_inc(&mut obs.hw_timeout_count);
                obs.hw_timeout = Some(HwTimeoutRecord {
                    gp_get: a,
                    gp_put_rd: b,
                    pb_get: c,
                    node: d,
                });
            }
            None => saturating_inc(&mut obs.malformed_records),
        },
        _ => {
            if all_printable_ascii(rest) {
                saturating_inc(&mut obs.parsed_records);
            } else {
                saturating_inc(&mut obs.malformed_records);
            }
        }
    }
}

/// Parse bounded klog text bytes into last-observed TDR records plus
/// structural health. Allocation-free and panic-free on arbitrary bytes.
/// Only newline-terminated lines are trusted; a final unterminated segment
/// is marked `partial_tail` and ignored (it may be a cut mid-record).
pub fn decode_klog_observations(bytes: &[u8]) -> KlogTdrObservations {
    let mut obs = KlogTdrObservations {
        input_at_ring_bound: bytes.len() >= KLOG_RING_BYTES,
        ..KlogTdrObservations::default()
    };
    let mut start = 0usize;
    for (index, byte) in bytes.iter().enumerate() {
        if *byte != b'\n' {
            continue;
        }
        let Some(mut line) = bytes.get(start..index) else {
            saturating_inc(&mut obs.malformed_records);
            start = index.saturating_add(1);
            continue;
        };
        if let Some(stripped) = line.strip_suffix(b"\r") {
            line = stripped;
        }
        observe_line(line, &mut obs);
        start = index.saturating_add(1);
    }
    if start < bytes.len() {
        obs.partial_tail = true;
    }
    obs
}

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
    InvalidFenceId,
    FailedSubmitOrPreempt,
    FailedSystemOrPagingCommand,
    FailedCancel,
    InvalidAbortedFence,
    UnexpectedInterruptAfterEngineReset,
    IncorrectSuspendFence,
    MonitoredFenceUpdateFailure,
    CurrentFenceUpdateFailure,
    InternalOsStateError,
    PassiveFlipPacketAllocationFailed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BugcheckEvent {
    pub code: u32,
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
    pub code: u32,
    /// Bugcheck parameter 1 when supplied (use `with_param1`).
    pub param1: Option<u64>,
    pub kind: BugcheckKind,
    pub name: Explanation<&'static str>,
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

// ---------------------------------------------------------------------------
// Labeled record explanations
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanLifecycle {
    State(LifecycleState),
    /// `0xFFFF` emitted by `present_gate::note_tdr` on a rejected transition.
    InvalidTransitionMarker,
}

impl PlanLifecycle {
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
    pub raw_code: u64,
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
    VideoTdrFailure,
    VideoTdrTimeoutDetected,
    VideoSchedulerInternalError,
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
    pub collect_reason_raw: u64,
    pub collect_reason: Explanation<CollectReasonMeaning>,
    pub flip_retired: u64,
    pub reset_seq: u64,
    pub watchdog_count_before: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TdrPlanExplanation {
    pub to_state_raw: u64,
    pub lifecycle: Explanation<PlanLifecycle>,
    pub plan_len: u64,
    pub is_restart: bool,
    pub restart_code: RestartCodeExplanation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DbgInfoAssessment {
    pub reason_raw: u64,
    pub reason: Explanation<CollectReasonMeaning>,
    pub buffer_size: u64,
    pub written: u64,
    pub call_no: u64,
    /// True when the record's written count exceeds its requested buffer.
    pub written_exceeds_buffer: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HwTimeoutAssessment {
    pub gp_get: u64,
    pub gp_put_rd: u64,
    pub pb_get: u64,
    pub node: u64,
    /// Whether `GP_GET == GP_PUT_READ` at the snapshot (raw fact only; it
    /// does not by itself prove work completed or hung).
    pub pointers_equal: bool,
}

fn explain_tdr_reset(record: TdrResetRecord) -> TdrResetExplanation {
    TdrResetExplanation {
        collect_reason_raw: record.collect_reason,
        collect_reason: explain_collect_reason(record.collect_reason),
        flip_retired: record.flip_retired,
        reset_seq: record.reset_seq,
        watchdog_count_before: record.watchdog_count_before,
    }
}

fn explain_plan(record: TdrPlanRecord) -> TdrPlanExplanation {
    TdrPlanExplanation {
        to_state_raw: record.to_state,
        lifecycle: decode_plan_lifecycle(record.to_state),
        plan_len: record.plan_len,
        is_restart: record.is_restart == 1,
        restart_code: explain_restart_code(record.restart_code),
    }
}

fn explain_dbg_info(record: DbgInfoRecord) -> DbgInfoAssessment {
    DbgInfoAssessment {
        reason_raw: record.reason,
        reason: explain_collect_reason(record.reason),
        buffer_size: record.buffer_size,
        written: record.written,
        call_no: record.call_no,
        written_exceeds_buffer: record.written > record.buffer_size,
    }
}

fn explain_hw_timeout(record: HwTimeoutRecord) -> HwTimeoutAssessment {
    HwTimeoutAssessment {
        gp_get: record.gp_get,
        gp_put_rd: record.gp_put_rd,
        pb_get: record.pb_get,
        node: record.node,
        pointers_equal: record.gp_get == record.gp_put_rd,
    }
}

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
    pub classification: VerdictClassification,
    /// Human-facing one-line summary (static text).
    pub summary: &'static str,
    pub tdr_observed: bool,
    pub tdr_reset: Explanation<TdrResetExplanation>,
    pub reset_plan: Explanation<TdrPlanExplanation>,
    pub restart_plan: Explanation<TdrPlanExplanation>,
    pub collect_dbg_info: Explanation<DbgInfoAssessment>,
    pub hardware_timeout: Explanation<HwTimeoutAssessment>,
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

#[cfg(test)]
mod tests {
    use super::*;

    const CAPTURED_FIXTURE: &[u8] = b"TdrRst a=0x00000117 b=0x00000003 c=0x00000002 d=0x00000001\n\
TdrPlan a=0x00000009 b=0x00000005 c=0x00000000 d=0x00000000\n\
TdrPlan a=0x00000002 b=0x00000000 c=0x00000001 d=0x00000003\n\
KdDbgInf a=0x00000117 b=0x00000020 c=0x00000020 d=0x00000004\n\
HwTout a=0x00001abc b=0x00001abd c=0x00000000 d=0x00000001\n";

    #[test]
    fn parses_captured_klog_shapes_and_explains_all_fields() {
        let obs = decode_klog_observations(CAPTURED_FIXTURE);
        assert_eq!(obs.tdr_reset_count, 1);
        assert_eq!(obs.tdr_plan_count, 2);
        assert_eq!(obs.dbg_info_count, 1);
        assert_eq!(obs.hw_timeout_count, 1);
        assert_eq!(obs.malformed_records, 0);
        assert!(!obs.partial_tail);
        assert!(!obs.input_at_ring_bound);
        assert!(!obs.evidence_lossy());
        assert_eq!(
            obs.tdr_reset,
            Some(TdrResetRecord {
                collect_reason: 0x117,
                flip_retired: 3,
                reset_seq: 2,
                watchdog_count_before: 1,
            })
        );
        assert_eq!(
            obs.tdr_plan_restart,
            Some(TdrPlanRecord {
                to_state: 2,
                plan_len: 0,
                is_restart: 1,
                restart_code: 3,
            })
        );

        let verdict = decode_tdr_verdict(&obs, Some(BugcheckEvent::with_param1(0x119, 0xA)));
        assert_eq!(
            verdict.classification,
            VerdictClassification::TdrAndBugcheckObserved
        );
        assert!(verdict.tdr_observed);
        let Explanation::Known(reset) = verdict.tdr_reset else {
            panic!("reset record should be known");
        };
        assert_eq!(reset.flip_retired, 3);
        assert_eq!(reset.reset_seq, 2);
        assert_eq!(reset.watchdog_count_before, 1);
        assert_eq!(
            reset.collect_reason,
            Explanation::Known(CollectReasonMeaning::VideoTdrTimeoutDetected)
        );
        let Explanation::Known(reset_plan) = verdict.reset_plan else {
            panic!("reset plan should be known");
        };
        assert_eq!(
            reset_plan.lifecycle,
            Explanation::Known(PlanLifecycle::State(LifecycleState::TdrResetting))
        );
        assert_eq!(reset_plan.plan_len, 5);
        assert!(!reset_plan.is_restart);
        let Explanation::Known(restart_plan) = verdict.restart_plan else {
            panic!("restart plan should be known");
        };
        assert_eq!(
            restart_plan.lifecycle,
            Explanation::Known(PlanLifecycle::State(LifecycleState::RunningD0))
        );
        assert!(restart_plan.is_restart);
        assert_eq!(restart_plan.restart_code.raw_code, 3);
        assert_eq!(
            restart_plan.restart_code.outcome,
            Explanation::Known(RestartOutcome::NoHeadArmed)
        );
        assert!(restart_plan.restart_code.fact.contains("OPEN O9"));
        let Explanation::Known(dbg) = verdict.collect_dbg_info else {
            panic!("dbg info should be known");
        };
        assert_eq!(dbg.buffer_size, 0x20);
        assert_eq!(dbg.written, 0x20);
        assert_eq!(dbg.call_no, 4);
        assert!(!dbg.written_exceeds_buffer);
        assert_eq!(
            dbg.reason,
            Explanation::Known(CollectReasonMeaning::VideoTdrTimeoutDetected)
        );
        let Explanation::Known(hw) = verdict.hardware_timeout else {
            panic!("hw timeout should be known");
        };
        assert_eq!(hw.node, 1);
        assert_eq!(hw.gp_get, 0x1abc);
        assert_eq!(hw.gp_put_rd, 0x1abd);
        assert!(!hw.pointers_equal);
        let Explanation::Known(bugcheck) = verdict.bugcheck else {
            panic!("bugcheck should be known");
        };
        assert_eq!(bugcheck.kind, BugcheckKind::RealBugcheck);
        assert_eq!(
            bugcheck.name,
            Explanation::Known("VIDEO_SCHEDULER_INTERNAL_ERROR")
        );
        assert_eq!(
            bugcheck.scheduler_violation,
            Explanation::Known(SchedulerViolation::InvalidAbortedFence)
        );
        assert!(!verdict.evidence_lossy);
        assert_eq!(verdict.truncation_note, None);
        assert_eq!(verdict.limitation_note, KLOG_LIMITATION_NOTE);
    }

    #[test]
    fn absence_is_inconclusive_not_no_hang() {
        let obs = decode_klog_observations(b"EnumCofn a=0x0 b=0x0 c=0x0 d=0x0\n");
        assert!(!obs.has_tdr_record());
        let verdict = decode_tdr_verdict(&obs, None);
        assert_eq!(verdict.classification, VerdictClassification::Inconclusive);
        assert!(!verdict.tdr_observed);
        assert_eq!(verdict.summary, NO_TDR_RECORD_NOTE);
        assert_eq!(
            verdict.tdr_reset,
            Explanation::Unknown(UnknownCause::MissingRecord)
        );
        assert_eq!(
            verdict.bugcheck,
            Explanation::Unknown(UnknownCause::NotProvided)
        );
        assert_eq!(verdict.truncation_note, None);

        let empty = decode_tdr_verdict_from_klog(b"", None);
        assert_eq!(empty.classification, VerdictClassification::Inconclusive);
    }

    #[test]
    fn truncated_or_malformed_input_marks_evidence_lossy_and_unknown_cause() {
        // 16 KiB bound trips truncation note even with a valid record.
        let mut big = [b'\n'; KLOG_RING_BYTES];
        big[..CAPTURED_FIXTURE.len()].copy_from_slice(CAPTURED_FIXTURE);
        let obs = decode_klog_observations(&big);
        assert!(obs.input_at_ring_bound);
        assert!(obs.evidence_lossy());
        let verdict = decode_tdr_verdict(&obs, None);
        assert!(verdict.evidence_lossy);
        assert_eq!(verdict.truncation_note, Some(KLOG_TRUNCATION_NOTE));

        // Partial tail: final line without newline is ignored, not parsed.
        const PARTIAL: &[u8] = b"TdrRst a=0x116 b=0x1 c=0x2 d=0x3";
        let mut partial = [0u8; CAPTURED_FIXTURE.len() + PARTIAL.len()];
        partial[..CAPTURED_FIXTURE.len()].copy_from_slice(CAPTURED_FIXTURE);
        partial[CAPTURED_FIXTURE.len()..].copy_from_slice(PARTIAL);
        let obs = decode_klog_observations(&partial);
        assert!(obs.partial_tail);
        assert_eq!(obs.tdr_reset_count, 1, "partial tail not counted");
        assert_eq!(obs.tdr_reset.unwrap().collect_reason, 0x117);

        // Missing record with lossy ring yields IncompleteRing, never MissingRecord.
        let only_partial = b"TdrRst a=0x116";
        let verdict = decode_tdr_verdict_from_klog(only_partial, None);
        assert_eq!(verdict.classification, VerdictClassification::Inconclusive);
        assert_eq!(
            verdict.tdr_reset.cause(),
            Some(UnknownCause::IncompleteRing)
        );
    }

    #[test]
    fn bugcheck_meanings_and_scheduler_violation_table() {
        let tdr_failure = explain_bugcheck(BugcheckEvent::with_param1(0x116, 7));
        assert_eq!(tdr_failure.kind, BugcheckKind::RealBugcheck);
        assert_eq!(tdr_failure.name, Explanation::Known("VIDEO_TDR_FAILURE"));
        assert!(tdr_failure.user_guidance.contains("does not suggest"));
        assert_eq!(
            tdr_failure.scheduler_violation,
            Explanation::Unknown(UnknownCause::NotApplicable)
        );

        let timeout = explain_bugcheck(BugcheckEvent::new(0x117));
        assert_eq!(timeout.kind, BugcheckKind::LiveDumpOnly);
        assert_eq!(
            timeout.name,
            Explanation::Known("VIDEO_TDR_TIMEOUT_DETECTED")
        );
        let engine = explain_bugcheck(BugcheckEvent::new(0x141));
        assert_eq!(engine.kind, BugcheckKind::LiveDumpOnly);
        assert_eq!(
            engine.name,
            Explanation::Known("VIDEO_ENGINE_TIMEOUT_DETECTED")
        );

        let pairs = [
            (0x1, SchedulerViolation::InvalidFenceId),
            (0x2, SchedulerViolation::FailedSubmitOrPreempt),
            (0x5, SchedulerViolation::FailedSystemOrPagingCommand),
            (0x9, SchedulerViolation::FailedCancel),
            (0xA, SchedulerViolation::InvalidAbortedFence),
            (
                0x10,
                SchedulerViolation::UnexpectedInterruptAfterEngineReset,
            ),
            (0x11, SchedulerViolation::IncorrectSuspendFence),
            (0x12, SchedulerViolation::MonitoredFenceUpdateFailure),
            (0x13, SchedulerViolation::CurrentFenceUpdateFailure),
            (0x400, SchedulerViolation::InternalOsStateError),
            (0x1000, SchedulerViolation::InternalOsStateError),
            (0xA000, SchedulerViolation::InternalOsStateError),
            (0x10000, SchedulerViolation::InternalOsStateError),
            (0xE00, SchedulerViolation::PassiveFlipPacketAllocationFailed),
        ];
        for (param1, expected) in pairs {
            assert_eq!(decode_scheduler_violation(param1), Some(expected));
            let explained = explain_bugcheck(BugcheckEvent::with_param1(0x119, param1));
            assert_eq!(
                explained.scheduler_violation,
                Explanation::Known(expected),
                "param1={param1:#x}"
            );
        }
        for unknown in [0u64, 3, 4, 0x6, 0x7, 0x8, 0xB, 0xE, 0xF, 0x14, 0x401] {
            assert_eq!(decode_scheduler_violation(unknown), None);
            let explained = explain_bugcheck(BugcheckEvent::with_param1(0x119, unknown));
            assert_eq!(
                explained.scheduler_violation,
                Explanation::Unknown(UnknownCause::UnrecognizedValue)
            );
        }
        let zero_param = explain_bugcheck(BugcheckEvent::new(0x119));
        assert_eq!(
            zero_param.scheduler_violation,
            Explanation::Unknown(UnknownCause::UnrecognizedValue)
        );

        let other = explain_bugcheck(BugcheckEvent::new(0x1e));
        assert_eq!(other.kind, BugcheckKind::Unknown);
        assert_eq!(
            other.meaning,
            Explanation::Unknown(UnknownCause::UnrecognizedValue)
        );
        assert_eq!(
            other.name,
            Explanation::Unknown(UnknownCause::UnrecognizedValue)
        );

        // Guidance never implies a registry/timeout-settings edit.
        for code in [0x116, 0x117, 0x119, 0x141, 0x1337] {
            let explained = explain_bugcheck(BugcheckEvent::new(code));
            let text = explained.user_guidance;
            assert!(!text.to_ascii_lowercase().contains("tdrdelay"));
            assert!(!text.to_ascii_lowercase().contains("registry"));
        }
    }

    #[test]
    fn classification_distinguishes_tdr_bugcheck_live_dump_and_evidence() {
        let tdr = decode_klog_observations(CAPTURED_FIXTURE);
        let only_tdr = decode_tdr_verdict(&tdr, None);
        assert_eq!(
            only_tdr.classification,
            VerdictClassification::TdrRecoveryObserved
        );
        assert!(only_tdr.bugcheck.is_unknown());

        let no_tdr = decode_klog_observations(b"");
        let bugcheck = decode_tdr_verdict(&no_tdr, Some(BugcheckEvent::new(0x116)));
        assert_eq!(
            bugcheck.classification,
            VerdictClassification::BugcheckObserved
        );

        let live = decode_tdr_verdict(&no_tdr, Some(BugcheckEvent::new(0x141)));
        assert_eq!(
            live.classification,
            VerdictClassification::LiveDumpTimeoutObserved
        );
        let live_with_tdr = decode_tdr_verdict(&tdr, Some(BugcheckEvent::new(0x117)));
        assert_eq!(
            live_with_tdr.classification,
            VerdictClassification::TdrAndLiveDumpObserved
        );
        let unknown_code = decode_tdr_verdict(&no_tdr, Some(BugcheckEvent::new(0x9f)));
        assert_eq!(
            unknown_code.classification,
            VerdictClassification::BugcheckObserved
        );
        let Explanation::Known(unknown_expl) = unknown_code.bugcheck else {
            panic!("provided code should be known");
        };
        assert_eq!(unknown_expl.kind, BugcheckKind::Unknown);

        let hw_only = decode_klog_observations(b"HwTout a=0x1 b=0x2 c=0x3 d=0x0\n");
        let hw_verdict = decode_tdr_verdict(&hw_only, None);
        assert_eq!(
            hw_verdict.classification,
            VerdictClassification::HangEvidenceObserved
        );
        assert_eq!(
            hw_verdict.tdr_reset.cause(),
            Some(UnknownCause::MissingRecord)
        );

        let dbg_only = decode_klog_observations(b"KdDbgInf a=0x116 b=0x20 c=0x10 d=0x1\n");
        let dbg_verdict = decode_tdr_verdict(&dbg_only, None);
        assert_eq!(
            dbg_verdict.classification,
            VerdictClassification::HangEvidenceObserved
        );
        let Explanation::Known(dbg) = dbg_verdict.collect_dbg_info else {
            panic!("dbg info should be known");
        };
        assert!(!dbg.written_exceeds_buffer);
    }

    #[test]
    fn lifecycle_and_restart_codes_are_known_or_unknown_without_guessing() {
        for (raw, expected) in [
            (0, LifecycleState::Uninitialized),
            (1, LifecycleState::Starting),
            (2, LifecycleState::RunningD0),
            (3, LifecycleState::TransitioningD3),
            (4, LifecycleState::SleepingD3),
            (5, LifecycleState::ResumingD0),
            (6, LifecycleState::Stopping),
            (7, LifecycleState::Stopped),
            (8, LifecycleState::SurpriseRemoved),
            (9, LifecycleState::TdrResetting),
        ] {
            assert_eq!(
                decode_plan_lifecycle(raw),
                Explanation::Known(PlanLifecycle::State(expected))
            );
            assert!(!PlanLifecycle::State(expected).label().is_empty());
        }
        assert_eq!(
            decode_plan_lifecycle(0xFFFF),
            Explanation::Known(PlanLifecycle::InvalidTransitionMarker)
        );
        assert_eq!(
            decode_plan_lifecycle(10),
            Explanation::Unknown(UnknownCause::UnrecognizedValue)
        );

        assert_eq!(
            explain_restart_code(0).outcome,
            Explanation::Known(RestartOutcome::RearmedChains)
        );
        assert_eq!(
            explain_restart_code(1).outcome,
            Explanation::Known(RestartOutcome::NoFlipChain)
        );
        assert_eq!(
            explain_restart_code(2).outcome,
            Explanation::Known(RestartOutcome::FlipChainRejected)
        );
        let code3 = explain_restart_code(3);
        assert_eq!(
            code3.outcome,
            Explanation::Known(RestartOutcome::NoHeadArmed)
        );
        assert_eq!(code3.raw_code, 3);
        assert!(code3.fact.contains("OPEN O9"));
        assert!(!code3.fact.contains("benign"));
        let weird = explain_restart_code(99);
        assert_eq!(weird.raw_code, 99);
        assert_eq!(
            weird.outcome,
            Explanation::Unknown(UnknownCause::UnrecognizedValue)
        );
    }

    #[test]
    fn malformed_lines_are_rejected_without_panicking() {
        let cases: &[&[u8]] = &[
            b"\n",
            b" \n",
            b"no-fields\n",
            b"1Bad a=0x1 b=0x2 c=0x3 d=0x4\n",
            b"TdrRst a=0x1 b=0x2 c=0x3\n",
            b"TdrRst a=0x1 b=0x2 c=0x3 d=0x4 e=0x5\n",
            b"TdrRst a=0x1 b=0x2 c=0x3 d=0x\n",
            b"TdrRst a=0x1 b=0x2 c=0x3 d=0x10000000000000000\n",
            b"TdrRst a=0x1 b=0x2 c=0x3 d=0xzz\n",
            b"TdrRst a=0x1 b=0x2 c=0x3 d=0x4\x00\n",
            b"TdrPlan a=0x1 b=0x2 c=0x2 d=0x3\n",
            b"KdDbgInf a=0x1 b=0x2 c=0x3 d=0x\n",
            b"HwTout a=0x1 b=0x2 c=0x3 d=0x4 trailing\n",
            b"TdrRst a=0x1 b=0x2 c=0x3 d=0x4\r\n",
            b"Other\x01 a=0x1\n",
        ];
        for case in cases {
            let obs = decode_klog_observations(case);
            if *case == b"TdrRst a=0x1 b=0x2 c=0x3 d=0x4\r\n" {
                assert_eq!(obs.tdr_reset_count, 1, "CRLF is accepted");
                assert_eq!(obs.malformed_records, 0);
            } else if *case == b"\n" || *case == b" \n" {
                // blank/space lines are structural noise, not records.
                assert_eq!(obs.tdr_reset_count, 0);
            } else {
                assert!(
                    obs.malformed_records > 0 || obs.tdr_plan_count == 0,
                    "malformed klog case must not become a valid record"
                );
            }
        }
        // A malformed recognized line must not overwrite a valid earlier one.
        let mixed = b"TdrRst a=0x116 b=0x1 c=0x2 d=0x3\nTdrRst a=0xzz\n";
        let obs = decode_klog_observations(mixed);
        assert_eq!(obs.tdr_reset_count, 1);
        assert_eq!(obs.malformed_records, 1);
        assert_eq!(obs.tdr_reset.unwrap().collect_reason, 0x116);
    }

    #[test]
    fn parser_handles_overwrites_and_saturating_counts() {
        let input = b"TdrRst a=0x0 b=0x1 c=0x2 d=0x3\nTdrPlan a=0x9 b=0x5 c=0x0 d=0x0\n\
TdrRst a=0x1 b=0x1 c=0x2 d=0x3\nTdrPlan a=0x9 b=0x5 c=0x0 d=0x0\n\
TdrRst a=0x2 b=0x1 c=0x2 d=0x3\nTdrPlan a=0x9 b=0x5 c=0x0 d=0x0\n\
TdrRst a=0x3 b=0x1 c=0x2 d=0x3\nTdrPlan a=0x9 b=0x5 c=0x0 d=0x0\n\
TdrRst a=0x4 b=0x1 c=0x2 d=0x3\nTdrPlan a=0x9 b=0x5 c=0x0 d=0x0\n";
        let obs = decode_klog_observations(input);
        assert_eq!(obs.tdr_reset_count, 5);
        assert_eq!(obs.tdr_reset.unwrap().collect_reason, 4);
        assert_eq!(obs.tdr_plan_count, 5);
        assert_eq!(obs.parsed_records, 10);
        assert_eq!(obs.malformed_records, 0);
    }
}
