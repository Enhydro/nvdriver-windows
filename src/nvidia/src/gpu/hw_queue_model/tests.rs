use super::*;

fn setup_two_queues() -> (HwQueueScheduler, u32, u32, u32) {
    let mut sched = HwQueueScheduler::new();
    let ctx = sched.create_context(0, 0).unwrap();
    let qa = sched
        .create_queue(ctx, 0, 0, PriorityBand::Normal, 0x1000_0000, 0x2000_0000)
        .unwrap();
    let qb = sched
        .create_queue(ctx, 1, 0, PriorityBand::High, 0x1000_1000, 0x2000_1000)
        .unwrap();
    (sched, ctx, qa, qb)
}

#[test]
fn lifecycle_create_submit_poll_destroy() {
    let mut sched = HwQueueScheduler::new();
    // Queue before context must fail.
    assert_eq!(
        sched.create_queue(0x0800, 0, 0, PriorityBand::Normal, 0x1000, 0x2000),
        Err(HwQueueError::NotFound)
    );
    let ctx = sched.create_context(0, 0).unwrap();
    // Context with live queues cannot be destroyed.
    let q = sched
        .create_queue(ctx, 0, 0, PriorityBand::Normal, 0x1000_0000, 0x2000_0000)
        .unwrap();
    assert_eq!(sched.destroy_context(ctx), Err(HwQueueError::BadState));
    sched.submit_to_queue(q, 4096, 1).unwrap();
    sched.signal_monitored_fence(q, 512, 2).unwrap();
    sched.present_to_queue(q, 512, 3).unwrap();
    // Destroy with pending work must fail.
    assert_eq!(sched.destroy_queue(q), Err(HwQueueError::BadState));
    let mut out = HwNotificationList::empty();
    let summary = sched.poll_queue_completion(q, 3, 10, &mut out).unwrap();
    assert!(summary.advanced);
    assert_eq!(summary.retired, 3);
    assert_eq!(out.as_slice().len(), 1);
    assert!(!sched.queue_snapshot(q).unwrap().present_pending);
    sched.destroy_queue(q).unwrap();
    sched.destroy_context(ctx).unwrap();
    assert_eq!(sched.queue_count(), 0);
    assert_eq!(sched.context_count(), 0);
}

#[test]
fn fence_monotonic_wrap_and_stale_submit() {
    let (mut sched, _ctx, qa, _qb) = setup_two_queues();
    sched.submit_to_queue(qa, 256, u64::MAX - 1).unwrap();
    // Duplicate is stale.
    assert_eq!(
        sched.submit_to_queue(qa, 256, u64::MAX - 1),
        Err(HwQueueError::FenceNotMonotonic)
    );
    // Wrapping forward past zero is newer (wrap-safe).
    sched.submit_to_queue(qa, 256, u64::MAX).unwrap();
    sched.submit_to_queue(qa, 256, 2).unwrap();
    // A value behind the frontier is stale.
    assert_eq!(
        sched.submit_to_queue(qa, 256, 1),
        Err(HwQueueError::FenceNotMonotonic)
    );
    assert_eq!(sched.query_current_fence(qa).unwrap(), 0);
}

#[test]
fn completion_ahead_rejected_and_stale_filtered() {
    let (mut sched, _ctx, qa, _qb) = setup_two_queues();
    sched.submit_to_queue(qa, 256, 10).unwrap();
    sched.submit_to_queue(qa, 256, 11).unwrap();
    // Ahead of anything submitted is an error.
    let mut out = HwNotificationList::empty();
    assert_eq!(
        sched.poll_queue_completion(qa, 12, 1, &mut out),
        Err(HwQueueError::FenceAheadOfSubmitted)
    );
    let summary = sched.poll_queue_completion(qa, 10, 2, &mut out).unwrap();
    assert!(summary.advanced);
    assert_eq!(summary.retired, 1);
    // Stale duplicate: no advance, no notification.
    let summary = sched.poll_queue_completion(qa, 10, 3, &mut out).unwrap();
    assert!(!summary.advanced);
    assert_eq!(summary.retired, 0);
    assert_eq!(out.as_slice().len(), 0);
    assert_eq!(sched.query_current_fence(qa).unwrap(), 10);
}

#[test]
fn wait_blocks_until_target_completes() {
    let (mut sched, _ctx, qa, qb) = setup_two_queues();
    sched.submit_to_queue(qa, 256, 5).unwrap();
    sched.submit_to_queue(qb, 256, 7).unwrap();
    // qb waits on qa fence 5 -> blocked.
    assert_eq!(
        sched.wait_for_fence(qb, 7, qa, 5).unwrap(),
        WaitDisposition::Blocked
    );
    // Duplicate edge stays blocked without growing the table.
    assert_eq!(
        sched.wait_for_fence(qb, 7, qa, 5).unwrap(),
        WaitDisposition::Blocked
    );
    // Completing the unrelated queue does not unblock.
    let mut out = HwNotificationList::empty();
    let summary = sched.poll_queue_completion(qb, 7, 4, &mut out).unwrap();
    assert_eq!(summary.unblocked_waits, 0);
    // Completing qa unblocks exactly one waiter.
    let summary = sched.poll_queue_completion(qa, 5, 5, &mut out).unwrap();
    assert_eq!(summary.unblocked_waits, 1);
    assert!(out
        .as_slice()
        .iter()
        .any(|n| n.kind == HwNotificationKind::WaitUnblocked && n.queue_handle == qb));
    // Now the wait is already satisfied.
    assert_eq!(
        sched.wait_for_fence(qb, 8, qa, 5).unwrap(),
        WaitDisposition::Satisfied
    );
}

#[test]
fn out_of_order_across_queues_stays_independent() {
    let (mut sched, _ctx, qa, qb) = setup_two_queues();
    // Higher fence on qb submitted first; qa lags behind: both track alone.
    sched.submit_to_queue(qb, 256, 100).unwrap();
    sched.submit_to_queue(qa, 256, 3).unwrap();
    let mut out = HwNotificationList::empty();
    let s = sched.poll_queue_completion(qb, 100, 6, &mut out).unwrap();
    assert_eq!(s.retired, 1);
    assert_eq!(sched.query_current_fence(qa).unwrap(), 0);
    let s = sched.poll_queue_completion(qa, 3, 7, &mut out).unwrap();
    assert_eq!(s.retired, 1);
}

#[test]
fn preempt_suspends_submit_and_resumes() {
    let (mut sched, _ctx, qa, _qb) = setup_two_queues();
    sched.request_preempt(qa).unwrap();
    assert_eq!(
        sched.submit_to_queue(qa, 256, 1),
        Err(HwQueueError::BadState)
    );
    // The rejected submit must not advance the fence timeline.
    assert!(!sched.queue_snapshot(qa).unwrap().fence.has_submitted);
    // Double preempt fails; completing without request fails on the other queue.
    assert_eq!(sched.request_preempt(qa), Err(HwQueueError::BadState));
    sched.complete_preempt(qa).unwrap();
    sched.submit_to_queue(qa, 256, 1).unwrap();
    assert_eq!(sched.complete_preempt(qa), Err(HwQueueError::BadState));
}

#[test]
fn hang_detection_and_tdr_recovery_roundtrip() {
    let (mut sched, _ctx, qa, qb) = setup_two_queues();
    sched.submit_to_queue(qa, 256, 9).unwrap();
    sched.submit_to_queue(qb, 256, 4).unwrap();
    let mut out = HwNotificationList::empty();
    sched.poll_queue_completion(qa, 8, 100, &mut out).unwrap();
    // Not hung before the deadline.
    assert_eq!(
        sched.check_hang(qa, 100 + 5, 16).unwrap(),
        HangVerdict::Healthy
    );
    // Hung once the deadline passes with no progress.
    assert!(matches!(
        sched.check_hang(qa, 100 + 16, 16).unwrap(),
        HangVerdict::Hung {
            node_ordinal: 0,
            ..
        }
    ));
    // Idle queue never hangs.
    let mut out2 = HwNotificationList::empty();
    sched.poll_queue_completion(qb, 4, 200, &mut out2).unwrap();
    assert_eq!(
        sched.check_hang(qb, 200 + 1000, 16).unwrap(),
        HangVerdict::Healthy
    );

    let mut plan = HwTdrPlan::empty();
    sched.plan_tdr_reset(qa, &mut plan).unwrap();
    assert!(sched.tdr_in_progress());
    // Deterministic order: suspends first (Realtime..Low: qb then qa),
    // doorbell, then per-queue fail/synth. qb already drained, so it emits
    // only a synth; qa emits fail + synth. Then reinits and ready.
    let kinds: [u8; 8] = [1, 1, 2, 5, 4, 5, 6, 6];
    assert!(plan.len >= kinds.len());
    for (i, want) in kinds.iter().enumerate() {
        let tag = match plan.as_slice()[i] {
            HwTdrStep::SuspendQueue { .. } => 1,
            HwTdrStep::DisableDoorbell => 2,
            HwTdrStep::StopQueue { .. } => 3,
            HwTdrStep::FailPending { .. } => 4,
            HwTdrStep::SynthesizeCompletion { .. } => 5,
            HwTdrStep::ReinitQueue { .. } => 6,
            HwTdrStep::MarkRestartReady => 7,
            HwTdrStep::None => 0,
        };
        assert_eq!(tag, *want);
    }
    // Submits freeze during TDR.
    assert_eq!(
        sched.submit_to_queue(qa, 256, 10),
        Err(HwQueueError::TdrInProgress)
    );
    // Export into submit_model steps for shared recovery paths.
    let mut submit_plan = TdrResetPlan::empty();
    sched
        .export_tdr_into_submit(&plan, &mut submit_plan)
        .unwrap();
    assert!(!submit_plan.as_slice().is_empty());
    assert!(submit_plan
        .as_slice()
        .iter()
        .any(|s| matches!(s, TdrResetStep::MarkRestartReady)));
    // Restart clears the freeze and drains pending work.
    sched.restart_from_timeout();
    assert!(!sched.tdr_in_progress());
    sched.submit_to_queue(qa, 256, 10).unwrap();
    assert_eq!(sched.queue_snapshot(qa).unwrap().pending_count(), 1);
}

#[test]
fn capacities_and_bad_arguments_return_err() {
    let mut sched = HwQueueScheduler::new();
    // Bad node ordinal.
    assert_eq!(
        sched.create_context(99, 0),
        Err(HwQueueError::InvalidArgument)
    );
    let ctx = sched.create_context(0, 0).unwrap();
    // Zero / misaligned / duplicate fence VAs.
    assert_eq!(
        sched.create_queue(ctx, 0, 0, PriorityBand::Normal, 0, 0x2000),
        Err(HwQueueError::InvalidArgument)
    );
    assert_eq!(
        sched.create_queue(ctx, 0, 0, PriorityBand::Normal, 0x1001, 0x2000),
        Err(HwQueueError::Alignment)
    );
    assert_eq!(
        PriorityBand::from_u32(9),
        Err(HwQueueError::InvalidArgument)
    );
    // Fill the context table.
    for _ in 1..MAX_HW_CONTEXTS {
        sched.create_context(1, 0).unwrap();
    }
    assert_eq!(sched.create_context(1, 0), Err(HwQueueError::TableFull));
    let q = sched
        .create_queue(ctx, 0, 0, PriorityBand::Normal, 0x3000_0000, 0x4000_0000)
        .unwrap();
    // Bad DMA sizes.
    assert_eq!(
        sched.submit_to_queue(q, 0, 1),
        Err(HwQueueError::InvalidArgument)
    );
    assert_eq!(
        sched.submit_to_queue(q, MAX_DMA_BUFFER_BYTES + 1, 1),
        Err(HwQueueError::InvalidArgument)
    );
    assert_eq!(
        sched.submit_to_queue(0xdead, 256, 1),
        Err(HwQueueError::NotFound)
    );
    // Fill the queue.
    for i in 0..MAX_QUEUE_PENDING {
        sched.submit_to_queue(q, 256, 100 + i as u64).unwrap();
    }
    assert_eq!(
        sched.submit_to_queue(q, 256, 100 + MAX_QUEUE_PENDING as u64),
        Err(HwQueueError::QueueFull)
    );
    // Wait table exhaustion.
    let ctx2 = sched.create_context(2, 0).unwrap_or(ctx);
    let _ = ctx2;
    for i in 0..MAX_WAIT_EDGES {
        let r = sched.wait_for_fence(q, 1000 + i as u64, q, u64::MAX - 1);
        assert!(r.is_ok());
    }
    assert_eq!(
        sched.wait_for_fence(q, 0xabcd, q, u64::MAX - 2),
        Err(HwQueueError::WaitTableFull)
    );
}

#[test]
fn tdr_plan_encoding_is_deterministic() {
    let (mut sched_a, _c, qa_a, _b) = setup_two_queues();
    let (mut sched_b, _c, qa_b, _d) = setup_two_queues();
    for (s, q) in [(&mut sched_a, qa_a), (&mut sched_b, qa_b)] {
        s.submit_to_queue(q, 256, 9).unwrap();
        let mut o = HwNotificationList::empty();
        s.poll_queue_completion(q, 8, 100, &mut o).unwrap();
    }
    let mut pa = HwTdrPlan::empty();
    let mut pb = HwTdrPlan::empty();
    sched_a.plan_tdr_reset(qa_a, &mut pa).unwrap();
    sched_b.plan_tdr_reset(qa_b, &mut pb).unwrap();
    let mut ba = [0u8; 256];
    let mut bb = [0u8; 256];
    let na = encode_tdr_plan(&pa, &mut ba).unwrap();
    let nb = encode_tdr_plan(&pb, &mut bb).unwrap();
    assert_eq!(na, nb);
    assert_eq!(&ba[..na], &bb[..nb]);
    assert_eq!(na % 8, 0);
    assert!(na > 0);
    // Short buffer fails cleanly.
    let mut tiny = [0u8; 7];
    assert_eq!(
        encode_tdr_plan(&pa, &mut tiny),
        Err(HwQueueError::BufferTooSmall)
    );
}

#[test]
fn integration_seams_submit_snapshot_and_channel_request() {
    let (mut sched, _ctx, qa, qb) = setup_two_queues();
    sched.submit_to_queue(qa, 512, 21).unwrap();
    sched.submit_to_queue(qb, 512, 22).unwrap();
    let snap = sched.snapshot_for_submit(qa).unwrap();
    assert_eq!(snap.node_ordinal, 0);
    assert_eq!(snap.submitted_fence, 21);
    assert_eq!(snap.gp_put - snap.gp_get, 1);
    let req = sched.channel_request_for_queue(qa, 0x42).unwrap();
    assert_eq!(req.target_engine, TargetEngine::Graphics3D);
    assert_eq!(req.fence_width, FenceWidth::Bits64);
    assert_eq!(req.gpfifo_entries, MAX_QUEUE_PENDING as u32);
    let req_b = sched.channel_request_for_queue(qb, 0x42).unwrap();
    assert_eq!(req_b.target_engine, TargetEngine::Copy(0));
    assert_eq!(
        sched.channel_request_for_queue(0xdead, 0x42),
        Err(HwQueueError::NotFound)
    );
}
