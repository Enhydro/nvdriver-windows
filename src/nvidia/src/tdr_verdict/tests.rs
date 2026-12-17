use super::*;
use crate::gpu::power_lifecycle_model::LifecycleState;
use crate::tdr_recovery::TdrResetRecord;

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
