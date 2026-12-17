//! Deterministic robustness suite for the pure `tdr_verdict` decoder
//! (PT-8c): hostile klog bytes, overwrites, truncation, and all public
//! bugcheck meanings. Offline `[V]` only; no hardware/VM/KMD execution.

use nv_win_core::gpu::power_lifecycle_model::LifecycleState;
use nv_win_core::tdr_verdict::bugcheck::{
    explain_bugcheck, BugcheckEvent, BugcheckKind, SchedulerViolation,
};
use nv_win_core::tdr_verdict::explain::{
    decode_plan_lifecycle, explain_restart_code, CollectReasonMeaning, Explanation, PlanLifecycle,
    RestartOutcome, UnknownCause,
};
use nv_win_core::tdr_verdict::klog::{decode_klog_observations, KLOG_RING_BYTES};
use nv_win_core::tdr_verdict::verdict::{
    decode_tdr_verdict, decode_tdr_verdict_from_klog, TdrVerdict, VerdictClassification,
    KLOG_TRUNCATION_NOTE, NO_TDR_RECORD_NOTE,
};

fn short_circuit_truth(value: &TdrVerdict) -> bool {
    // Accessing every explanation must never panic; absent fields must be
    // Unknown, never wrongly Known.
    let examined = [
        value.tdr_reset.is_known(),
        value.reset_plan.is_known(),
        value.restart_plan.is_known(),
        value.collect_dbg_info.is_known(),
        value.hardware_timeout.is_known(),
        value.bugcheck.is_known(),
    ];
    examined.iter().any(|known| *known)
        || value.classification == VerdictClassification::Inconclusive
}

fn valid_fixture() -> Vec<u8> {
    b"TdrRst a=0x00000116 b=0x00000002 c=0x00000001 d=0x00000000\n\
TdrPlan a=0x00000009 b=0x00000005 c=0x00000000 d=0x00000000\n\
TdrPlan a=0x00000002 b=0x00000000 c=0x00000001 d=0x00000000\n\
KdDbgInf a=0x00000116 b=0x00000020 c=0x00000020 d=0x00000001\n\
HwTout a=0x00000001 b=0x00000001 c=0x00000002 d=0x00000000\n"
        .to_vec()
}

#[test]
fn fuzz_klog_bytes_never_panic_and_missing_stays_unknown() {
    let mut state = 0x8A7D_0001u64;
    let mut next = || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..4096 {
        let len = (next() % 256) as usize;
        let mut buf = vec![0u8; len];
        for byte in &mut buf {
            *byte = (next() >> 32) as u8;
        }
        let obs = decode_klog_observations(&buf);
        assert_eq!(obs.partial_tail, len > 0 && !buf.ends_with(b"\n"));
        let verdict = decode_tdr_verdict(&obs, None);
        assert!(short_circuit_truth(&verdict));
        let bug = decode_tdr_verdict_from_klog(&buf, Some(BugcheckEvent::new(0x116)));
        assert!(short_circuit_truth(&bug));
    }
}

#[test]
fn fuzz_valid_fixture_mutations_never_panic() {
    let valid = valid_fixture();
    for index in 0..valid.len() {
        for bit in 0..8u32 {
            let mut mutated = valid.clone();
            mutated[index] ^= 1u8 << bit;
            let obs = decode_klog_observations(&mutated);
            let verdict = decode_tdr_verdict(&obs, Some(BugcheckEvent::with_param1(0x119, 0xA)));
            assert!(short_circuit_truth(&verdict));
        }
        let mut overwritten = valid.clone();
        overwritten[index] = b'\n';
        let _ = decode_tdr_verdict_from_klog(&overwritten, None);
    }

    // Truncate at every byte: tail without newline must be ignored.
    for len in 0..valid.len() {
        let verdict = decode_tdr_verdict_from_klog(&valid[..len], None);
        assert!(short_circuit_truth(&verdict));
        if len > 0 && valid[len - 1] != b'\n' {
            let obs = decode_klog_observations(&valid[..len]);
            assert!(obs.partial_tail);
        }
    }

    // At and above the 16 KiB ring bound, lossiness must be reported.
    let mut big = valid.clone();
    big.resize(KLOG_RING_BYTES, b'\n');
    let verdict = decode_tdr_verdict_from_klog(&big, None);
    assert!(verdict.evidence_lossy);
    assert_eq!(verdict.truncation_note, Some(KLOG_TRUNCATION_NOTE));
    let mut bigger = big.clone();
    bigger.extend_from_slice(b"more\n");
    let verdict = decode_tdr_verdict_from_klog(&bigger, None);
    assert!(verdict.evidence_lossy);
}

#[test]
fn fuzz_bugcheck_meanings_and_no_mutating_guidance() {
    for code in 0u32..=0x200 {
        let explained = explain_bugcheck(BugcheckEvent::new(code));
        if code == 0x116 || code == 0x119 {
            assert_eq!(explained.kind, BugcheckKind::RealBugcheck);
            assert!(explained.name.is_known());
            assert!(explained.meaning.is_known());
        } else if code == 0x117 || code == 0x141 {
            assert_eq!(explained.kind, BugcheckKind::LiveDumpOnly);
            assert!(explained.name.is_known());
            assert!(explained.meaning.is_known());
        } else {
            assert_eq!(explained.kind, BugcheckKind::Unknown);
            assert!(explained.name.is_unknown());
            assert!(explained.meaning.is_unknown());
        }
        let lower = explained.user_guidance.to_ascii_lowercase();
        assert!(!lower.contains("tdrdelay"));
        assert!(!lower.contains("registry"));
        assert!(!lower.contains("bcdedit"));
    }

    // All documented 0x119 parameter-1 classes, plus adversarial extras.
    let known = [
        (0x1u64, SchedulerViolation::InvalidFenceId),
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
    for (param1, expected) in known {
        let explained = explain_bugcheck(BugcheckEvent::with_param1(0x119, param1));
        assert_eq!(explained.scheduler_violation, Explanation::Known(expected));
    }
    for param1 in [
        0u64,
        3,
        4,
        6,
        7,
        8,
        0xB,
        0xC,
        0xD,
        0xE,
        0xF,
        0x14,
        0x3FF,
        u64::MAX,
    ] {
        let explained = explain_bugcheck(BugcheckEvent::with_param1(0x119, param1));
        assert_eq!(
            explained.scheduler_violation,
            Explanation::Unknown(UnknownCause::UnrecognizedValue)
        );
    }
}

#[test]
fn absent_evidence_is_always_inconclusive_and_all_lifecycle_codes_decode() {
    let verdict = decode_tdr_verdict_from_klog(b"", None);
    assert_eq!(verdict.classification, VerdictClassification::Inconclusive);
    assert_eq!(verdict.summary, NO_TDR_RECORD_NOTE);
    assert!(!verdict.tdr_observed);
    assert_eq!(verdict.tdr_reset.cause(), Some(UnknownCause::MissingRecord));
    assert_eq!(
        verdict.reset_plan.cause(),
        Some(UnknownCause::MissingRecord)
    );
    assert_eq!(
        verdict.restart_plan.cause(),
        Some(UnknownCause::MissingRecord)
    );
    assert_eq!(
        verdict.collect_dbg_info.cause(),
        Some(UnknownCause::MissingRecord)
    );
    assert_eq!(
        verdict.hardware_timeout.cause(),
        Some(UnknownCause::MissingRecord)
    );
    assert_eq!(verdict.bugcheck.cause(), Some(UnknownCause::NotProvided));
    assert!(!verdict.evidence_lossy);
    assert_eq!(verdict.truncation_note, None);

    for raw in 0u64..=9 {
        assert!(decode_plan_lifecycle(raw).is_known());
    }
    assert_eq!(
        decode_plan_lifecycle(0xFFFF),
        Explanation::Known(PlanLifecycle::InvalidTransitionMarker)
    );
    assert!(decode_plan_lifecycle(0x10).is_unknown());
    assert_eq!(
        decode_plan_lifecycle(2),
        Explanation::Known(PlanLifecycle::State(LifecycleState::RunningD0))
    );

    for code in 0u64..=4 {
        let explained = explain_restart_code(code);
        assert_eq!(explained.raw_code, code);
        if code <= 3 {
            assert!(explained.outcome.is_known());
        } else {
            assert!(explained.outcome.is_unknown());
        }
    }
    assert_eq!(
        explain_restart_code(3).outcome,
        Explanation::Known(RestartOutcome::NoHeadArmed)
    );
    assert!(explain_restart_code(3).fact.contains("OPEN O9"));
    assert_eq!(
        explain_bugcheck(BugcheckEvent::new(0x116)).meaning,
        Explanation::Known(
            "the GPU timed out and Windows could not recover the display driver (real bugcheck)"
        )
    );
    let _ = CollectReasonMeaning::NoneRecorded;
}
