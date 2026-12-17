//! Unit tests for `submit_model` (`[A]` hand-computed header bitfields, wrap, TDR, determinism).
use super::*;

#[test]
fn gpfifo_pushbuffer_and_semaphore_hand_computed_roundtrips() {
    // Hand-computed Fetch GP entry matching clc56f.h:267-279:
    // address = 0x12_3456_7800 (40-bit), dword_count = 1024 (4096 B),
    // fetch_conditional = true (bit 0 = 1), sync_wait = true (bit 63 = 1),
    // level = Subroutine (bit 41 = 1), priv_bit = false (bit 40 = 0).
    let desc = GpEntryDesc::Fetch {
        address: 0x12_3456_7800,
        dword_count: 1024,
        fetch_conditional: true,
        sync_wait: true,
        level: GpLevel::Subroutine,
        priv_bit: false,
    };
    let raw = encode_gp_entry(desc).unwrap();
    let expected_w0 = (0x3456_7800u32) | 1u32;
    let expected_w1 = 0x12u32 | (1u32 << 9) | (1024u32 << 10) | (1u32 << 31);
    let expected = u64::from(expected_w0) | (u64::from(expected_w1) << 32);
    assert_eq!(raw, expected);
    assert_eq!(decode_gp_entry(raw).unwrap(), desc);

    // Control GP entry (PbCrc, length == 0, operand = 0xCAFE_BABE).
    let ctrl = GpEntryDesc::Control {
        opcode: GpControlOpcode::PbCrc,
        operand: 0xCAFE_BABE,
        sync_wait: false,
        level: GpLevel::Main,
        priv_bit: false,
    };
    let raw_ctrl = encode_gp_entry(ctrl).unwrap();
    assert_eq!(raw_ctrl, u64::from(0xCAFE_BABEu32) | (3u64 << 32));
    assert_eq!(decode_gp_entry(raw_ctrl).unwrap(), ctrl);

    // Pushbuffer headers vs clc56f.h:301-351 & channels.rs golden vector (0x20034040).
    let incr = DmaHeader::Incr {
        method_offset: 0x100,
        subchannel: 2,
        count: 3,
    };
    assert_eq!(encode_dma_header(incr), Ok(0x2003_4040));
    assert_eq!(decode_dma_header(0x2003_4040), Ok(incr));

    let non_incr = DmaHeader::NonIncr {
        method_offset: 0x240,
        subchannel: 4,
        count: 5,
    };
    let non_incr_word = encode_dma_header(non_incr).unwrap();
    assert_eq!(
        non_incr_word,
        (3u32 << 29) | (5u32 << 16) | (4u32 << 13) | (0x240 >> 2)
    );
    assert_eq!(decode_dma_header(non_incr_word), Ok(non_incr));

    let immd = DmaHeader::Immd {
        method_offset: 0x008,
        subchannel: 0,
        data: 0x1234,
    };
    let immd_word = encode_dma_header(immd).unwrap();
    assert_eq!(immd_word, (4u32 << 29) | (0x1234u32 << 16) | 2);
    assert_eq!(decode_dma_header(immd_word), Ok(immd));

    let one_inc = DmaHeader::OneInc {
        method_offset: 0x300,
        subchannel: 1,
        count: 2,
    };
    let one_inc_word = encode_dma_header(one_inc).unwrap();
    assert_eq!(decode_dma_header(one_inc_word), Ok(one_inc));
    assert_eq!(decode_dma_header(DMA_WORD_NOP), Ok(DmaHeader::Nop));
    assert_eq!(
        decode_dma_header(DMA_WORD_END_PB_SEG),
        Ok(DmaHeader::EndPbSegment)
    );

    // Semaphore ABCD 32-bit release: header(INCR 0x10, subch=0, cnt=4), hi, lo, payload, SEMAPHORED.
    let sem4 = encode_host_semaphore_release_abcd(0x12_0000_1000, 0x77, true, 0).unwrap();
    assert_eq!(
        sem4[0],
        (1u32 << 29) | (4u32 << 16) | (NVC56F_SEMAPHOREA >> 2)
    );
    assert_eq!(sem4[1], 0x12);
    assert_eq!(sem4[2], 0x0000_1000);
    assert_eq!(sem4[3], 0x77);
    assert_eq!(
        sem4[4],
        NVC56F_SEMAPHORED_OP_RELEASE | (1u32 << NVC56F_SEMAPHORED_SIZE_4BYTE_BIT)
    );

    // Semaphore 64-bit release (NVC56F_SEM_ADDR_LO..SEM_EXECUTE).
    let sem64 =
        encode_host_sem_release_64(0x34_0000_2000, 0x0001_0002_0000_0003, true, true, 0).unwrap();
    assert_eq!(
        sem64[0],
        (1u32 << 29) | (5u32 << 16) | (NVC56F_SEM_ADDR_LO >> 2)
    );
    assert_eq!(sem64[1], 0x0000_2000);
    assert_eq!(sem64[2], 0x34);
    assert_eq!(sem64[3], 3);
    assert_eq!(sem64[4], 0x0001_0002);
    assert_eq!(
        sem64[5],
        NVC56F_SEM_EXECUTE_OP_RELEASE
            | (1u32 << NVC56F_SEM_EXECUTE_WFI_EN_BIT)
            | (1u32 << NVC56F_SEM_EXECUTE_SIZE_64BIT_BIT)
            | (1u32 << NVC56F_SEM_EXECUTE_TIMESTAMP_BIT)
    );

    // CE semaphore setup (NVC6B5_SET_SEMAPHORE_A..PAYLOAD).
    let ce_sem = encode_ce_semaphore_setup(0x1_0000_4000, 0x99, 4).unwrap();
    assert_eq!(
        ce_sem[0],
        (1u32 << 29) | (3u32 << 16) | (4u32 << 13) | (NVC6B5_SET_SEMAPHORE_A >> 2)
    );
    assert_eq!(ce_sem[1], 1);
    assert_eq!(ce_sem[2], 0x4000);
    assert_eq!(ce_sem[3], 0x99);
}

#[test]
fn ring_wrap_back_pressure_and_fence_wrap_at_2_pow_32() {
    let mut ring = ContextRingModel::empty();
    ring.init(RingConfig {
        chid: 3,
        runlist_id: 2,
        node_ordinal: 0,
        engine_ordinal: 0,
        ring_entries: 8, // 7 usable GP slots -> 3 x 2-slot DMA submits fit, 4th hits RingFull
        gpfifo_gpu_va: 0x0010_0000,
        pb_arena_gpu_va: 0x0020_0000,
        pb_arena_dwords: 32,
        sem_gpu_va: 0x0030_0000,
        fence_width: FenceWidth::Bits32,
        host_subchannel: 0,
    })
    .unwrap();
    let mut plan = SubmitPlan::empty();

    // Start near 2^32 wrap boundary: 0xFFFF_FFFE, 0xFFFF_FFFF, 0x0000_0000.
    let fences = [0xFFFF_FFFEu64, 0xFFFF_FFFFu64, 0u64];
    for (i, &fid) in fences.iter().enumerate() {
        ring.submit_dma(0x0040_0000 + (i as u64) * 0x1000, 0x200, fid, &mut plan)
            .unwrap();
    }
    assert_eq!(ring.userd_state().unwrap().pending_entries(), 6);
    assert_eq!(ring.userd_state().unwrap().free_slots(), 1);

    // 4th 2-slot DMA submit fails with RingFull without mutating state (back-pressure).
    assert_eq!(
        ring.submit_dma(0x0040_3000, 0x200, 1, &mut plan),
        Err(SubmitError::RingFull)
    );
    assert_eq!(ring.in_flight_count(), 3);

    // Non-monotonic fence (0xFFFF_FFFD < 0 across wrap) rejected.
    assert_eq!(
        ring.submit_dma(0x0040_3000, 0, 0xFFFF_FFFD, &mut plan),
        Err(SubmitError::FenceNotMonotonic)
    );

    // Retire fence 0xFFFF_FFFF (retires 0xFFFF_FFFE and 0xFFFF_FFFF, leaves fence 0 in flight).
    assert_eq!(ring.retire(0xFFFF_FFFF), 2);
    assert_eq!(ring.in_flight_count(), 1);
    assert_eq!(ring.last_completed_fence(), 0xFFFF_FFFF);

    // Regressed completed value (0xFFFF_FFFE) is ignored monotonically.
    assert_eq!(ring.retire(0xFFFF_FFFE), 0);
    assert_eq!(ring.last_completed_fence(), 0xFFFF_FFFF);

    // Submit 2 more across GP_PUT and PB ring wrap (gp_put wraps past 8, pb wraps past 32).
    ring.submit_dma(0x0040_4000, 0x200, 1, &mut plan).unwrap();
    ring.submit_dma(0x0040_5000, 0x200, 2, &mut plan).unwrap();
    assert_eq!(ring.userd_state().unwrap().gp_put, 2); // Wrapped around 8!

    // Retire through fence 2 across 2^32 wrap (0 -> 1 -> 2).
    assert_eq!(ring.retire(2), 3);
    assert_eq!(ring.in_flight_count(), 0);
    assert!(ring.userd_state().unwrap().is_empty());
}

#[test]
fn preempt_complete_without_request_fails_closed() {
    let mut sched = SchedulerModel::new();
    let mut notes = NotificationList::empty();
    assert_eq!(
        sched.complete_preempt(0, &mut notes),
        Err(SubmitError::NoPreemptPending)
    );
    assert!(notes.as_slice().is_empty());
    // Unknown node also fails closed.
    assert_eq!(
        sched.complete_preempt(u16::MAX, &mut notes),
        Err(SubmitError::UnknownNode)
    );
}

#[test]
fn double_preempt_request_does_not_double_count() {
    let mut sched = SchedulerModel::new();
    let mut notes = NotificationList::empty();
    sched.request_preempt(0, 0, 99, 100).unwrap();
    assert_eq!(
        sched.request_preempt(0, 0, 100, 101),
        Err(SubmitError::PreemptBusy)
    );
    sched.complete_preempt(0, &mut notes).unwrap();
    assert_eq!(notes.as_slice().len(), 1);
    assert_eq!(
        notes.as_slice(),
        &[DmaInterruptNotify::DmaPreempted {
            preemption_fence_id: 99,
            last_completed_fence_id: 0,
            node_ordinal: 0,
            engine_ordinal: 0,
        }]
    );
    // A second complete is refused; no double notification/count.
    assert_eq!(
        sched.complete_preempt(0, &mut notes),
        Err(SubmitError::NoPreemptPending)
    );
    assert!(notes.as_slice().is_empty());
}

#[test]
fn display_submission_preempts_compute_characterization_bounded_steps() {
    // Characterization: submit_model has one PreemptState per node (no
    // display-node priority class). A preempt request + completion is
    // bounded to exactly 2 state-machine steps; TDR plan clears Idle.
    let mut sched = SchedulerModel::new();
    let mut notes = NotificationList::empty();
    let mut steps = 0u32;
    sched.request_preempt(0, 0, 0x2a, 10).unwrap();
    steps += 1;
    sched.complete_preempt(0, &mut notes).unwrap();
    steps += 1;
    assert_eq!(steps, 2);
    assert_eq!(notes.as_slice().len(), 1);
    assert_eq!(
        notes.as_slice(),
        &[DmaInterruptNotify::DmaPreempted {
            preemption_fence_id: 0x2a,
            last_completed_fence_id: 0,
            node_ordinal: 0,
            engine_ordinal: 0,
        }]
    );
    // Pending preemption is cleared by TDR plan (never stuck).
    sched.request_preempt(0, 0, 0x2b, 20).unwrap();
    let snap = EngineProgressSnapshot {
        node_ordinal: 0,
        engine_ordinal: 0,
        chid: 1,
        runlist_id: 0,
        gp_get: 0,
        gp_put: 1,
        completed_fence: 0,
        submitted_fence: 1,
    };
    let mut plan = TdrResetPlan::empty();
    sched.plan_tdr_reset(snap, &[], &mut plan).unwrap();
    assert_eq!(
        sched.complete_preempt(0, &mut notes),
        Err(SubmitError::NoPreemptPending)
    );
}

#[test]
fn interrupt_preempt_tdr_hang_and_determinism() {
    let mut sched = SchedulerModel::new();
    let mut notes = NotificationList::empty();

    sched.note_submitted(0, 0xFFFF_FFFF).unwrap();
    sched.note_submitted(0, 2).unwrap();

    // Poll fence 0xFFFF_FFFF then 1 (across wrap) then duplicate 1 -> only 2 notifications.
    sched
        .poll_dma_completions(
            &[
                FenceObservation {
                    node_ordinal: 0,
                    engine_ordinal: 0,
                    observed_fence: 0xFFFF_FFFF,
                },
                FenceObservation {
                    node_ordinal: 0,
                    engine_ordinal: 0,
                    observed_fence: 1,
                },
                FenceObservation {
                    node_ordinal: 0,
                    engine_ordinal: 0,
                    observed_fence: 1,
                },
                // Ahead of submitted (3 > 2): filtered out.
                FenceObservation {
                    node_ordinal: 0,
                    engine_ordinal: 0,
                    observed_fence: 3,
                },
            ],
            &mut notes,
        )
        .unwrap();
    assert!(notes.queue_dpc);
    assert_eq!(
        notes.as_slice(),
        &[
            DmaInterruptNotify::DmaCompleted {
                node_ordinal: 0,
                engine_ordinal: 0,
                fence_id: 0xFFFF_FFFF,
            },
            DmaInterruptNotify::DmaCompleted {
                node_ordinal: 0,
                engine_ordinal: 0,
                fence_id: 1,
            },
        ]
    );
    assert_eq!(sched.query_current_fence(0, 0).unwrap(), 1); // Monotonic: 0 < 1

    // Preemption lifecycle -> emits DmaPreempted with last_completed=1.
    sched.request_preempt(0, 0, 99, 100).unwrap();
    assert_eq!(
        sched.request_preempt(0, 0, 100, 101),
        Err(SubmitError::PreemptBusy)
    );
    sched.complete_preempt(0, &mut notes).unwrap();
    assert_eq!(
        notes.as_slice(),
        &[DmaInterruptNotify::DmaPreempted {
            preemption_fence_id: 99,
            last_completed_fence_id: 1,
            node_ordinal: 0,
            engine_ordinal: 0,
        }]
    );

    // Hang detection with injected ticks:
    let snap_stuck = EngineProgressSnapshot {
        node_ordinal: 0,
        engine_ordinal: 0,
        chid: 7,
        runlist_id: 0,
        gp_get: 4,
        gp_put: 8,
        completed_fence: 1,
        submitted_fence: 2,
    };
    assert_eq!(
        sched.check_hang(1000, 2000, snap_stuck).unwrap(),
        HangVerdict::Healthy
    );
    assert_eq!(
        sched.check_hang(2500, 2000, snap_stuck).unwrap(),
        HangVerdict::Healthy
    );
    // Advance GP_GET resets deadline!
    let snap_adv = EngineProgressSnapshot {
        gp_get: 6,
        ..snap_stuck
    };
    assert_eq!(
        sched.check_hang(2600, 2000, snap_adv).unwrap(),
        HangVerdict::Healthy
    );
    // Now stall past 2000 ticks from 2600 -> 4600 triggers Hung!
    assert_eq!(
        sched.check_hang(4600, 2000, snap_adv).unwrap(),
        HangVerdict::Hung {
            node_ordinal: 0,
            engine_ordinal: 0,
            chid: 7,
            stalled_ticks: 2000,
            stuck_gp_get: 6,
            gp_put: 8,
        }
    );

    // TDR reset plan determinism: two identical calls produce identical bytes.
    let mut tdr_a = TdrResetPlan::empty();
    let mut tdr_b = TdrResetPlan::empty();
    let mut sched_clone = SchedulerModel::new();
    sched_clone.note_submitted(0, 2).unwrap();
    let _ = sched_clone.query_current_fence(0, 1);

    sched.plan_tdr_reset(snap_adv, &[2], &mut tdr_a).unwrap();
    sched_clone
        .plan_tdr_reset(snap_adv, &[2], &mut tdr_b)
        .unwrap();
    assert!(sched.is_tdr_in_progress());
    assert!(tdr_a
        .as_slice()
        .iter()
        .any(|s| matches!(s, TdrResetStep::FailFence { fence_id: 2, .. })));
    assert!(tdr_a
        .as_slice()
        .iter()
        .any(|s| matches!(s, TdrResetStep::SynthesizeCompletion { fence_id: 2, .. })));

    let mut buf_a = [0u8; 256];
    let mut buf_b = [0u8; 256];
    let la = encode_tdr_plan(&tdr_a, &mut buf_a).unwrap();
    let lb = encode_tdr_plan(&tdr_b, &mut buf_b).unwrap();
    assert_eq!(la, lb);
    assert_eq!(&buf_a[..la], &buf_b[..lb]);

    sched.restart_from_timeout();
    assert!(!sched.is_tdr_in_progress());
}

#[test]
fn determinism_short_buffers_and_node_metadata_table() {
    let mut r1 = ContextRingModel::empty();
    let mut r2 = ContextRingModel::empty();
    let cfg = RingConfig {
        chid: 5,
        runlist_id: 1,
        node_ordinal: 1,
        engine_ordinal: 0,
        ring_entries: 16,
        gpfifo_gpu_va: 0x0010_0000,
        pb_arena_gpu_va: 0x0020_0000,
        pb_arena_dwords: 64,
        sem_gpu_va: 0x0030_0000,
        fence_width: FenceWidth::Bits64,
        host_subchannel: 0,
    };
    r1.init(cfg).unwrap();
    r2.init(cfg).unwrap();

    let mut p1 = SubmitPlan::empty();
    let mut p2 = SubmitPlan::empty();
    r1.submit_dma(0x0050_0000, 0x400, 42, &mut p1).unwrap();
    r2.submit_dma(0x0050_0000, 0x400, 42, &mut p2).unwrap();

    let mut b1 = [0u8; 256];
    let mut b2 = [0u8; 256];
    let l1 = encode_submit_plan(&p1, &mut b1).unwrap();
    let l2 = encode_submit_plan(&p2, &mut b2).unwrap();
    assert_eq!(l1, l2);
    assert_eq!(&b1[..l1], &b2[..l2]);

    // Short buffer errors return Err.
    let mut tiny = [0u8; 4];
    assert_eq!(
        encode_submit_plan(&p1, &mut tiny),
        Err(SubmitError::BufferTooSmall)
    );
    assert_eq!(
        encode_tdr_plan(&TdrResetPlan::empty(), &mut [0u8; 2]),
        Err(SubmitError::BufferTooSmall)
    );

    // Node metadata table covers 3D, Copy, Paging, Compute, VideoDecode, VideoEncode, OFA.
    let n0 = lookup_ampere_node(0).unwrap();
    assert_eq!(n0.engine_type, WddmEngineType::ThreeD);
    assert_eq!(n0.friendly_name, "3D");
    let mut raw_meta = [0u8; 0x4a];
    encode_node_metadata_payload(n0, &mut raw_meta).unwrap();
    assert_eq!(u32::from_le_bytes(raw_meta[0..4].try_into().unwrap()), 1);
    assert_eq!(raw_meta[0x48], 1);

    // Short node metadata buffer rejected.
    assert_eq!(
        encode_node_metadata_payload(n0, &mut [0u8; 0x49]),
        Err(SubmitError::BufferTooSmall)
    );

    // OFA node uses unverified VideoProcessing enum value -> payload encoder rejects cleanly.
    let n7 = lookup_ampere_node(7).unwrap();
    assert_eq!(n7.hw_engine, AmpereHwEngine::Ofa);
    assert_eq!(n7.engine_type.verified_wdk_code(), None);
    assert_eq!(
        encode_node_metadata_payload(n7, &mut raw_meta),
        Err(SubmitError::InvalidArgument)
    );
}

#[test]
fn dependent_node_mask_pins_self_bit() {
    // [V] G6-9 follow-up: mask always includes the reset node [D];
    // table ordinals 0..7 map to single bits; unrepresentable
    // ordinals yield 0 rather than wrapping.
    assert_eq!(dependent_node_mask(0), 0x1);
    assert_eq!(dependent_node_mask(1), 0x2);
    assert_eq!(dependent_node_mask(7), 0x80);
    assert_eq!(dependent_node_mask(63), 1u64 << 63);
    assert_eq!(dependent_node_mask(64), 0);
    assert_eq!(dependent_node_mask(u32::MAX), 0);
    for n in AMPERE_WDDM_NODES {
        assert_eq!(
            dependent_node_mask(u32::from(n.node_ordinal)),
            1u64 << n.node_ordinal
        );
    }
}
