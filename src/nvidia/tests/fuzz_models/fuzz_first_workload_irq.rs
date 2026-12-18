// ---------------------------------------------------------------------------
// P-Muse-15: first_workload_model / irq_demux_model / dma_sg_iommu_model /
// panel_edp_psr_model deterministic fuzz (public APIs, fixed seeds).
// ---------------------------------------------------------------------------

/// Heap-construct `WorkloadBuffers` without a by-value temporary in
/// the caller's frame: the struct is ~733 KiB (v1 arena grew with
/// Pi-1's gmmu_v1 sizing fix), and debug test frames that held two
/// `boxed_workload_buffers()` temporaries overflowed the
/// 2 MiB test-thread stack (P-Muse-19 follow-up). The temporary
/// lives only in this helper's frame.
fn boxed_workload_buffers() -> Box<nv_win_core::gpu::first_workload_model::WorkloadBuffers> {
    Box::new(nv_win_core::gpu::first_workload_model::WorkloadBuffers::new())
}

fn wl_assert_rolled_back(
    outcome: &nv_win_core::gpu::first_workload_model::WorkloadOutcome,
    stage: nv_win_core::gpu::first_workload_model::WorkloadStage,
) {
    use nv_win_core::gpu::first_workload_model::{WorkloadOutcome, WorkloadStage};
    match outcome {
        WorkloadOutcome::FaultRolledBack {
            stage: got,
            rollback,
        } => {
            assert_eq!(*got, stage);
            let k = stage.index();
            assert_eq!(rollback.undone_len, k, "fault at {stage:?}");
            for (i, undone) in rollback.undone_slice().iter().copied().enumerate() {
                assert_eq!(undone, WorkloadStage::ORDER[k - 1 - i]);
            }
            // Rollback-to-zero invariant: nothing live survives.
            assert_eq!(rollback.gsp_handles_left, 0);
            assert_eq!(rollback.hw_queues_left, 0);
            assert!(!rollback.vidmm_alloc_live);
        }
        other => panic!("expected FaultRolledBack at {stage:?}, got {other:?}"),
    }
}

fn wl_assert_completed(outcome: &nv_win_core::gpu::first_workload_model::WorkloadOutcome) {
    use nv_win_core::gpu::first_workload_model::{RollbackReport, WorkloadOutcome, FENCE_ID};
    match outcome {
        WorkloadOutcome::Completed(rep) => {
            assert_eq!(
                rep.stage_count,
                nv_win_core::gpu::first_workload_model::WorkloadStage::ORDER.len()
            );
            assert_eq!(rep.bytes_copied, 4096);
            assert!(rep.fill_verified);
            assert_eq!(rep.fence_id, FENCE_ID);
            assert_eq!(rep.irq_dpc_events, 1);
            assert_eq!(rep.rollback, RollbackReport::empty());
        }
        other => panic!("expected Completed, got {other:?}"),
    }
}

#[test]
fn fuzz_first_workload_fault_at_every_stage() {
    use nv_win_core::gpu::first_workload_model::{run_workload, WorkloadStage};
    // Every fault stage on fresh buffers, plus the no-fault run.
    // (One buffer per test fn: WorkloadBuffers is 528 KiB, and a debug
    // test frame accumulating several by-value/temporary instances
    // overflows the 2 MiB test-thread stack — P-Muse-19. Buffers are
    // heap-boxed here as in `first_workload.rs`.)
    for stage in WorkloadStage::ORDER {
        let mut buf = boxed_workload_buffers();
        let outcome = run_workload(&mut buf, Some(stage)).expect("fault run must not Err");
        wl_assert_rolled_back(&outcome, stage);
    }
    let mut buf = boxed_workload_buffers();
    let outcome = run_workload(&mut buf, None).expect("clean run");
    wl_assert_completed(&outcome);
}

#[test]
fn fuzz_first_workload_reused_buffer_sequences() {
    use nv_win_core::gpu::first_workload_model::{run_workload, WorkloadStage};
    // Seeded random fault sequence over REUSED buffers (tick-like replay):
    // a completed or rolled-back run must leave buffers reusable, and every
    // rolled-back run must still reach exactly zero live handles.
    let mut rng = XorShift::new(0xD0_0015);
    let mut buf = boxed_workload_buffers();
    for _ in 0..48 {
        let pick = rng.below(11);
        let fault = if pick == 10 {
            None
        } else {
            Some(WorkloadStage::ORDER[pick])
        };
        let outcome = run_workload(&mut buf, fault).expect("reused-buffer run must not Err");
        match fault {
            None => wl_assert_completed(&outcome),
            Some(stage) => wl_assert_rolled_back(&outcome, stage),
        }
    }
}

#[test]
fn fuzz_first_workload_determinism() {
    use nv_win_core::gpu::first_workload_model::{run_workload, WorkloadStage};
    // Identical fault on two fresh buffer sets -> identical outcome.
    for stage in WorkloadStage::ORDER {
        let mut a = boxed_workload_buffers();
        let mut b = boxed_workload_buffers();
        let ra = run_workload(&mut a, Some(stage)).expect("run a");
        let rb = run_workload(&mut b, Some(stage)).expect("run b");
        assert_eq!(ra, rb, "fault at {stage:?} must replay identically");
    }
}

#[test]
fn fuzz_first_workload_tdr_path() {
    use nv_win_core::gpu::first_workload_model::{run_tdr_path, run_workload};
    // TDR path on a dirty (previously run) buffer converges to the
    // same recovered report as on a fresh buffer.
    let mut buf = boxed_workload_buffers();
    let _ = run_workload(&mut buf, None).expect("dirtying run");
    let rep1 = run_tdr_path(&mut buf).expect("tdr on dirty buffers");
    let mut fresh = boxed_workload_buffers();
    let rep2 = run_tdr_path(&mut fresh).expect("tdr on fresh buffers");
    assert_eq!(rep1, rep2);
    assert!(rep1.hung_detected);
    assert!(rep1.tdr_steps >= 8);
    assert_eq!(rep1.recovered_fence, 0x2002);
    assert!(rep1.lifecycle_roundtrip);
}

#[test]
fn fuzz_first_workload_small_stack_regression() {
    use nv_win_core::gpu::first_workload_model::{run_tdr_path, run_workload};
    // Regression (P-Muse-19) the whole workload + TDR path must run
    // comfortably on a 384 KiB stack thread — the owned Run state
    // lives in caller scratch (`WorkloadBuffers.run_owned`), not in a
    // by-value stack frame, and the buffer is heap-boxed outside the
    // thread and moved in (no 528 KiB temporary on the small stack).
    // Measured debug call depth is 128-192 KiB; before the fix a
    // by-value Run frame plus co-live stack buffers overflowed even
    // the default 2 MiB test-thread stack.
    let mut buf = boxed_workload_buffers();
    let small_stack = std::thread::Builder::new()
        .stack_size(384 * 1024)
        .spawn(move || {
            let done = run_workload(&mut buf, None).expect("clean run on small stack");
            wl_assert_completed(&done);
            let rep = run_tdr_path(&mut buf).expect("tdr on small stack");
            assert!(rep.hung_detected && rep.lifecycle_roundtrip);
        })
        .expect("spawn small-stack thread");
    small_stack
        .join()
        .expect("small-stack workload must not overflow");
}

#[test]
fn fuzz_irq_demux_classify_ring_ack() {
    use nv_win_core::gpu::chip_arch::ArchFamily;
    use nv_win_core::gpu::irq_demux_model::{
        ack_and_rearm_steps, classify, AckRegister, ControlInterruptKind, ControlInterruptState,
        IrqClaim, IrqRing, IrqSnapshot, IrqTreeMode, IrqWorkEvent, DISPLAY_HPD_BIT,
        DISPLAY_VSYNC_BIT, FAULT_MMU_BIT, FAULT_PBDMA_BIT, IRQ_RING_CAP, MAX_ACK_STEPS,
        MAX_EVENTS_PER_SNAPSHOT,
    };

    fn random_snapshot(rng: &mut XorShift) -> IrqSnapshot {
        // Mix full-random words with small-mask words and the empty case.
        let word = |rng: &mut XorShift| match rng.below(4) {
            0 => 0,
            1 => rng.u32v() & 0xF,
            2 => rng.u32v(),
            _ => rng.u32v() & 0x3FF,
        };
        IrqSnapshot {
            pmc_or_top_mask: word(rng),
            stall_mask: word(rng),
            nonstall_mask: word(rng),
            display_mask: word(rng),
            fault_mask: word(rng) & 0x3,
            gsp_msgq_doorbell: rng.boolean(),
            timer_rollover: rng.boolean(),
            node_ordinal: rng.next_u64() as u16,
            engine_ordinal: rng.next_u64() as u16,
            fence_id: rng.next_u64(),
        }
    }

    // for_arch totality oracle over every family.
    let families = [
        ArchFamily::Maxwell1,
        ArchFamily::Maxwell2,
        ArchFamily::Pascal,
        ArchFamily::Volta,
        ArchFamily::Turing,
        ArchFamily::Ampere,
        ArchFamily::Hopper,
        ArchFamily::Ada,
        ArchFamily::Blackwell1,
        ArchFamily::Blackwell2,
        ArchFamily::Rubin,
    ];
    for fam in families {
        let modern = matches!(
            fam,
            ArchFamily::Ampere
                | ArchFamily::Hopper
                | ArchFamily::Ada
                | ArchFamily::Blackwell1
                | ArchFamily::Blackwell2
                | ArchFamily::Rubin
        );
        let want = if modern {
            IrqTreeMode::ModernCpuIntr
        } else {
            IrqTreeMode::LegacyPmc
        };
        assert_eq!(IrqTreeMode::for_arch(fam), want, "arch {fam:?}");
    }

    let mut rng = XorShift::new(0xD0_0016);
    let kinds = [
        ControlInterruptKind::Vsync,
        ControlInterruptKind::DisplayOnly,
        ControlInterruptKind::Nonstall,
        ControlInterruptKind::Fences,
    ];

    for _ in 0..512 {
        let snap = random_snapshot(&mut rng);
        let (claim, events, count) = classify(&snap);
        assert!(count <= MAX_EVENTS_PER_SNAPSHOT);
        assert_eq!(claim == IrqClaim::NotOurs, count == 0, "snap={snap:?}");
        assert_eq!(snap.is_empty(), count == 0, "snap={snap:?}");

        // Independent oracle for the masked event families.
        let has = |pred: &dyn Fn(&IrqWorkEvent) -> bool| events[..count].iter().flatten().any(pred);
        assert_eq!(
            has(&|e| matches!(e, IrqWorkEvent::MmuFault { .. })),
            snap.fault_mask & FAULT_MMU_BIT != 0
        );
        assert_eq!(
            has(&|e| matches!(e, IrqWorkEvent::PbdmaFault { .. })),
            snap.fault_mask & FAULT_PBDMA_BIT != 0 || snap.stall_mask != 0
        );
        assert_eq!(
            has(&|e| matches!(e, IrqWorkEvent::NonstallNotify { .. })),
            snap.nonstall_mask != 0 || snap.pmc_or_top_mask != 0
        );
        assert_eq!(
            has(&|e| matches!(e, IrqWorkEvent::DisplayVblank)),
            snap.display_mask & DISPLAY_VSYNC_BIT != 0
        );
        assert_eq!(
            has(&|e| matches!(e, IrqWorkEvent::DisplayHpd)),
            snap.display_mask & DISPLAY_HPD_BIT != 0
        );
        assert_eq!(
            has(&|e| matches!(e, IrqWorkEvent::GspMsgqDoorbell)),
            snap.gsp_msgq_doorbell
        );
        assert_eq!(
            has(&|e| matches!(e, IrqWorkEvent::TimerRollover)),
            snap.timer_rollover
        );
        // Seam adapters are total and agree with the event kind.
        for event in events[..count].iter().flatten() {
            let is_notify = matches!(event, IrqWorkEvent::NonstallNotify { .. });
            assert_eq!(event.to_submit_notify().is_some(), is_notify);
            assert_eq!(event.to_hw_notification(7).is_some(), is_notify);
            assert_eq!(
                event.to_present_interrupt().is_some(),
                matches!(event, IrqWorkEvent::DisplayVblank)
            );
            if let IrqWorkEvent::NonstallNotify {
                node_ordinal,
                engine_ordinal,
                fence_id,
                ..
            } = event
            {
                assert_eq!(*node_ordinal, snap.node_ordinal);
                assert_eq!(*engine_ordinal, snap.engine_ordinal);
                assert_eq!(*fence_id, snap.fence_id);
            }
        }

        // Ack/rearm: deterministic, bounded, empty when NotOurs.
        let mode = if rng.boolean() {
            IrqTreeMode::LegacyPmc
        } else {
            IrqTreeMode::ModernCpuIntr
        };
        let mut state = ControlInterruptState::new();
        for kind in kinds {
            let on = rng.boolean();
            state.control(kind, on);
            assert_eq!(state.enabled(kind), on);
        }
        let (steps_a, n_a) = ack_and_rearm_steps(mode, &state, &snap);
        let (steps_b, n_b) = ack_and_rearm_steps(mode, &state, &snap);
        assert_eq!((steps_a, n_a), (steps_b, n_b));
        assert!(n_a <= MAX_ACK_STEPS);
        if claim == IrqClaim::NotOurs {
            assert_eq!(n_a, 0);
        }
        for step in steps_a[..n_a].iter().flatten() {
            let want_offset = match step.register {
                AckRegister::PmcIntr0 => 0x100,
                AckRegister::PmcIntrEn0 => 0x140,
                AckRegister::CpuIntrLeafBase => 0x1000,
                AckRegister::CpuIntrTopBase => 0x1600,
            };
            assert_eq!(step.register.offset(), want_offset);
            assert!(step.clear_mask != 0);
        }
    }

    // Ring: enqueue/dequeue accounting under overflow. Total classified
    // events == dequeued + still-queued + dropped, at every step.
    let mut ring = IrqRing::new();
    let mut total_classified = 0usize;
    let mut total_dequeued = 0usize;
    for _ in 0..200 {
        let snap = random_snapshot(&mut rng);
        let (_, _, count) = classify(&snap);
        total_classified += count;
        let outcome = ring.enqueue_from_isr(&snap);
        assert_eq!(outcome.enqueued + outcome.dropped_now, count);
        assert!(ring.len() <= IRQ_RING_CAP);
        assert_eq!(ring.is_full(), ring.len() >= IRQ_RING_CAP);
        for _ in 0..rng.below(4) {
            if ring.dequeue_dpc().is_some() {
                total_dequeued += 1;
            }
        }
        assert_eq!(
            total_classified,
            total_dequeued + ring.len() + outcome_dropped(&ring),
            "event accounting must be exact"
        );
    }
    fn outcome_dropped(ring: &IrqRing) -> usize {
        ring.dropped_events() as usize
    }
    while ring.dequeue_dpc().is_some() {
        total_dequeued += 1;
    }
    assert_eq!(total_classified, total_dequeued + outcome_dropped(&ring));
    assert!(ring.is_empty());
    assert_eq!(ring.dequeue_dpc(), None);
}

#[test]
fn fuzz_irq_head_timing_decode_properties() {
    use nv_win_core::gpu::display::present_model::InterruptKind;
    use nv_win_core::gpu::irq_demux_model::{
        ack_head_timing, classify_head_timing, find_stall_vector, head_state_is_awake,
        pdisp_enable_offset, pdisp_evt_offset, pdisp_head_state_offset, pdisp_stat_offset,
        vector_to_leaf, vector_to_subtree, HeadTimingSnapshot, IntrTableEntry, IrqClaim, IrqRing,
        IrqWorkEvent, MAX_DISP_TIMING_HEADS, MC_ENGINE_IDX_DISP, NV_INTR_VECTOR_INVALID,
        NV_MAX_INTR_LEAVES, NV_PDISP_FE_EVT_STAT_HEAD_TIMING_BASE, PDISP_LAST_DATA_BIT,
        PDISP_VBLANK_BIT,
    };

    let mut rng = XorShift::new(0xD0_005A);
    // Offset helpers are total over u8 and exact over the DISPATCH word.
    for head in 0..=u8::MAX {
        let in_word = (head as usize) < MAX_DISP_TIMING_HEADS;
        assert_eq!(pdisp_stat_offset(head).is_some(), in_word);
        assert_eq!(pdisp_evt_offset(head).is_some(), in_word);
        assert_eq!(pdisp_enable_offset(head).is_some(), in_word);
        assert_eq!(pdisp_head_state_offset(head).is_some(), in_word);
        assert_eq!(ack_head_timing(head).is_some(), in_word);
        if in_word {
            let ack = ack_head_timing(head).unwrap();
            assert_eq!(ack.head, head);
            assert_eq!(
                ack.evt_offset,
                NV_PDISP_FE_EVT_STAT_HEAD_TIMING_BASE + u32::from(head) * 4
            );
            assert_eq!(ack.clear_value, 1 << PDISP_LAST_DATA_BIT);
        }
    }

    // Awake predicate is exactly OPERATING_MODE bits 9:8 == 2.
    for _ in 0..256 {
        let word = rng.u32v();
        assert_eq!(
            head_state_is_awake(word),
            (word >> 8) & 0x3 == 2,
            "word={word:#x}"
        );
    }

    // Random snapshots: decode invariants + deterministic replay.
    let mut ring = IrqRing::new();
    let mut total_classified = 0usize;
    let mut total_dequeued = 0usize;
    for _ in 0..512 {
        let dispatch = match rng.below(4) {
            0 => 0,
            1 => rng.u32v() & 0xFF,
            2 => rng.u32v(),
            _ => 1 << rng.below(32),
        };
        let mut stat = [0u32; MAX_DISP_TIMING_HEADS];
        for slot in stat.iter_mut() {
            *slot = match rng.below(4) {
                0 => 0,
                1 => rng.u32v() & 0x66,
                2 => rng.u32v(),
                _ => 1 << rng.below(8),
            };
        }
        let snap = HeadTimingSnapshot { dispatch, stat };
        for panel_replay in [false, true] {
            let predicate: u32 = if panel_replay {
                1 << PDISP_VBLANK_BIT
            } else {
                1 << PDISP_LAST_DATA_BIT
            };
            let (claim, events, count) = classify_head_timing(&snap, panel_replay);
            // Deterministic replay.
            let again = classify_head_timing(&snap, panel_replay);
            assert_eq!((claim, events, count), (again.0, again.1, again.2));
            assert!(count <= MAX_DISP_TIMING_HEADS);
            assert_eq!(claim == IrqClaim::NotOurs, count == 0);
            // Heads ascending, unique, each with DISPATCH + STAT evidence.
            let mut prev: Option<u8> = None;
            for event in events[..count].iter().flatten() {
                let head = match event {
                    IrqWorkEvent::DisplayHeadVblank { head } => *head,
                    other => panic!("unexpected head-timing event {other:?}"),
                };
                assert!((head as usize) < MAX_DISP_TIMING_HEADS);
                assert_eq!((dispatch >> head) & 1, 1, "dispatch evidence");
                assert_ne!(stat[head as usize] & predicate, 0, "STAT evidence");
                if let Some(p) = prev {
                    assert!(head > p, "ascending heads");
                }
                prev = Some(head);
                assert_eq!(event.to_vblank_head(), Some(head));
                assert_eq!(event.to_present_interrupt(), Some(InterruptKind::CrtcVsync));
                assert!(ack_head_timing(head).is_some());
            }
            // Independent oracle: every (dispatch, stat) pair accounted.
            let mut want = 0usize;
            for (head, word) in stat.iter().enumerate() {
                if (dispatch >> head) & 1 == 1 && word & predicate != 0 {
                    want += 1;
                }
            }
            assert_eq!(count, want, "dispatch={dispatch:#x} replay={panel_replay}");
        }

        // Ring accounting under head-timing storms.
        let (_, _, count) = classify_head_timing(&snap, false);
        total_classified += count;
        let outcome = ring.enqueue_head_timing(&snap, false);
        assert_eq!(outcome.enqueued + outcome.dropped_now, count);
        for _ in 0..rng.below(4) {
            if ring.dequeue_dpc().is_some() {
                total_dequeued += 1;
            }
        }
        assert_eq!(
            total_classified,
            total_dequeued + ring.len() + ring.dropped_events() as usize,
            "head-timing event accounting must be exact"
        );
    }
    // Vector-table lookup + leaf math (OQ-2): random tables and
    // vectors against independent oracles.
    for _ in 0..256 {
        let len = rng.below(9);
        let mut table = Vec::new();
        for _ in 0..len {
            let engine = [0u16, 2, 2, 9, 181, 169, 200][rng.below(7)];
            let stall = match rng.below(4) {
                0 => NV_INTR_VECTOR_INVALID,
                1 => rng.u32v() % 512,
                2 => rng.u32v(),
                _ => (rng.below(16) * 32 + rng.below(32)) as u32,
            };
            table.push(IntrTableEntry::new(engine, rng.u32v(), stall, rng.u32v()));
        }
        for engine in [MC_ENGINE_IDX_DISP, 9u16, 181u16] {
            // Oracle: collect valid grants in order.
            let mut grants = Vec::new();
            for entry in table.iter() {
                if entry.engine_idx == engine && entry.vector_stall != NV_INTR_VECTOR_INVALID {
                    grants.push(entry.vector_stall);
                }
            }
            for n in 0..grants.len() + 2 {
                assert_eq!(find_stall_vector(&table, engine, n), grants.get(n).copied());
            }
        }
    }
    for _ in 0..512 {
        let vector = match rng.below(5) {
            0 => NV_INTR_VECTOR_INVALID,
            1 => rng.u32v() % 512,
            2 => rng.u32v(),
            3 => (rng.below(16) * 32) as u32,
            _ => 0,
        };
        let want_leaf = if vector == NV_INTR_VECTOR_INVALID || vector / 32 >= 16 {
            None
        } else {
            Some((vector / 32, vector % 32))
        };
        assert_eq!(vector_to_leaf(vector), want_leaf);
        assert_eq!(vector_to_subtree(vector), want_leaf.map(|(r, _)| r / 2));
        if let Some((reg, bit)) = want_leaf {
            assert!(reg < NV_MAX_INTR_LEAVES as u32);
            assert!(bit < 32);
        }
    }
    while ring.dequeue_dpc().is_some() {
        total_dequeued += 1;
    }
    assert_eq!(
        total_classified,
        total_dequeued + ring.dropped_events() as usize
    );
}
