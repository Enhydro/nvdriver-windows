use super::*;
use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::display::present_model::InterruptKind;
use crate::gpu::hw_queue_model::HwNotificationKind;
use crate::gpu::submit_model::DmaInterruptNotify;

fn snapshot() -> IrqSnapshot {
    IrqSnapshot {
        node_ordinal: 2,
        engine_ordinal: 1,
        fence_id: 77,
        ..IrqSnapshot::empty()
    }
}

#[test]
fn tree_mode_by_architecture() {
    // [V] Legacy PMC tree through Turing; CPU-intr tree from Ampere.
    assert_eq!(
        IrqTreeMode::for_arch(ArchFamily::Maxwell1),
        IrqTreeMode::LegacyPmc
    );
    assert_eq!(
        IrqTreeMode::for_arch(ArchFamily::Turing),
        IrqTreeMode::LegacyPmc
    );
    assert_eq!(
        IrqTreeMode::for_arch(ArchFamily::Ampere),
        IrqTreeMode::ModernCpuIntr
    );
    assert_eq!(
        IrqTreeMode::for_arch(ArchFamily::Blackwell2),
        IrqTreeMode::ModernCpuIntr
    );
    assert_eq!(
        IrqTreeMode::for_arch(ArchFamily::Rubin),
        IrqTreeMode::ModernCpuIntr
    );
}

#[test]
fn empty_snapshot_is_not_ours() {
    // [V] Spurious/foreign snapshots claim nothing on either tree.
    let (claim, events, count) = classify(&IrqSnapshot::empty());
    assert_eq!(claim, IrqClaim::NotOurs);
    assert_eq!(count, 0);
    assert!(events.iter().all(|event| event.is_none()));
}

#[test]
fn classification_priority_and_payloads() {
    // [V] Faults first, then PB_DMA stall, nonstall, display, GSP, timer.
    let mut snap = snapshot();
    snap.fault_mask = FAULT_MMU_BIT | FAULT_PBDMA_BIT;
    snap.stall_mask = 0x20;
    snap.nonstall_mask = 0x4;
    snap.display_mask = DISPLAY_VSYNC_BIT | DISPLAY_HPD_BIT;
    snap.gsp_msgq_doorbell = true;
    snap.timer_rollover = true;
    let (claim, events, count) = classify(&snap);
    assert_eq!(claim, IrqClaim::Claimed);
    assert_eq!(count, 7);
    let stapled: [IrqWorkEvent; 6] = [
        IrqWorkEvent::MmuFault {
            mask: FAULT_MMU_BIT,
        },
        IrqWorkEvent::PbdmaFault {
            mask: FAULT_PBDMA_BIT | 0x20,
        },
        IrqWorkEvent::NonstallNotify {
            mask: 0x4,
            node_ordinal: 2,
            engine_ordinal: 1,
            fence_id: 77,
        },
        IrqWorkEvent::DisplayVblank,
        IrqWorkEvent::DisplayHpd,
        IrqWorkEvent::GspMsgqDoorbell,
    ];
    for (got, want) in events.iter().take(6).zip(stapled.iter()) {
        assert_eq!(*got, Some(*want));
    }
    assert_eq!(
        events.get(6).copied().flatten(),
        Some(IrqWorkEvent::TimerRollover)
    );
}

#[test]
fn legacy_pmc_word_alone_claims_nonstall() {
    // [V] A bare NV_PMC_INTR_0 pending word claims a nonstall notify.
    let mut snap = snapshot();
    snap.pmc_or_top_mask = 1 << 3;
    let (claim, events, count) = classify(&snap);
    assert_eq!(claim, IrqClaim::Claimed);
    assert_eq!(count, 1);
    assert_eq!(
        events.first().copied().flatten(),
        Some(IrqWorkEvent::NonstallNotify {
            mask: 1 << 3,
            node_ordinal: 2,
            engine_ordinal: 1,
            fence_id: 77,
        })
    );
}

#[test]
fn ring_fifo_wrap_and_overflow_drop_counter() {
    // [V] FIFO order across wrap; overflow drops count sticky, no panic.
    let mut ring = IrqRing::new();
    let mut snap = snapshot();
    snap.timer_rollover = true;
    for _ in 0..IRQ_RING_CAP {
        let outcome = ring.enqueue_from_isr(&snap);
        assert_eq!(outcome.claim, IrqClaim::Claimed);
        assert_eq!(outcome.enqueued, 1);
        assert_eq!(outcome.dropped_now, 0);
    }
    assert!(ring.is_full());
    assert_eq!(ring.len(), IRQ_RING_CAP);
    let overflow = ring.enqueue_from_isr(&snap);
    assert_eq!(overflow.enqueued, 0);
    assert_eq!(overflow.dropped_now, 1);
    assert_eq!(ring.dropped_events(), 1);
    // NotOurs snapshots enqueue nothing and do not change the counter.
    let empty = ring.enqueue_from_isr(&IrqSnapshot::empty());
    assert_eq!(empty.claim, IrqClaim::NotOurs);
    assert_eq!(ring.dropped_events(), 1);
    assert_eq!(ring.dequeue_dpc(), Some(IrqWorkEvent::TimerRollover));
    assert_eq!(ring.len(), IRQ_RING_CAP - 1);
    ring.enqueue_from_isr(&snap);
    assert_eq!(ring.len(), IRQ_RING_CAP);
    for _ in 0..IRQ_RING_CAP {
        assert_eq!(ring.dequeue_dpc(), Some(IrqWorkEvent::TimerRollover));
    }
    assert!(ring.is_empty());
    assert_eq!(ring.dequeue_dpc(), None);
    assert_eq!(ring.dropped_events(), 1, "sticky counter survives draining");
}

#[test]
fn ring_multi_event_snapshot_and_drop_accounting() {
    // [V] One snapshot can enqueue several events; drops count events.
    let mut ring = IrqRing::new();
    let mut snap = snapshot();
    snap.display_mask = DISPLAY_VSYNC_BIT | DISPLAY_HPD_BIT;
    snap.gsp_msgq_doorbell = true;
    let outcome = ring.enqueue_from_isr(&snap);
    assert_eq!(outcome.enqueued, 3);
    assert_eq!(ring.dequeue_dpc(), Some(IrqWorkEvent::DisplayVblank));
    assert_eq!(ring.dequeue_dpc(), Some(IrqWorkEvent::DisplayHpd));
    assert_eq!(ring.dequeue_dpc(), Some(IrqWorkEvent::GspMsgqDoorbell));
}

#[test]
fn control_interrupt_gates_ack_steps() {
    // [V] Disabled kinds produce no ack step for their class; fault
    // ack is unconditional; legacy mode acks the PMC top word.
    let mut snap = snapshot();
    snap.display_mask = DISPLAY_VSYNC_BIT;
    snap.nonstall_mask = 0x8;
    snap.fault_mask = FAULT_MMU_BIT;
    let mut state = ControlInterruptState::new();
    let (steps, count) = ack_and_rearm_steps(IrqTreeMode::ModernCpuIntr, &state, &snap);
    // Fault leaf step only: display and nonstall are masked off.
    assert_eq!(count, 1);
    assert_eq!(
        steps.first().copied().flatten(),
        Some(AckStep {
            register: AckRegister::CpuIntrLeafBase,
            clear_mask: FAULT_MMU_BIT,
        })
    );
    state.control(ControlInterruptKind::Vsync, true);
    state.control(ControlInterruptKind::Fences, true);
    let (steps, count) = ack_and_rearm_steps(IrqTreeMode::ModernCpuIntr, &state, &snap);
    assert_eq!(count, 3);
    assert!(steps
        .iter()
        .take(count)
        .flatten()
        .any(|step| step.register == AckRegister::CpuIntrTopBase
            && step.clear_mask == DISPLAY_VSYNC_BIT));
    state.control(ControlInterruptKind::Vsync, false);
    let (_, count) = ack_and_rearm_steps(IrqTreeMode::ModernCpuIntr, &state, &snap);
    assert_eq!(count, 2, "vsync ack disappears when masked again");

    // Legacy mode: PMC top word ack, display ack shares the register.
    let mut legacy = snapshot();
    legacy.pmc_or_top_mask = 0x10;
    legacy.display_mask = DISPLAY_VSYNC_BIT;
    let mut legacy_state = ControlInterruptState::new();
    let (steps, count) = ack_and_rearm_steps(IrqTreeMode::LegacyPmc, &legacy_state, &legacy);
    assert_eq!(count, 1);
    assert_eq!(
        steps.first().copied().flatten(),
        Some(AckStep {
            register: AckRegister::PmcIntr0,
            clear_mask: 0x10,
        })
    );
    legacy_state.control(ControlInterruptKind::DisplayOnly, true);
    let (_, count) = ack_and_rearm_steps(IrqTreeMode::LegacyPmc, &legacy_state, &legacy);
    assert_eq!(count, 2);

    // Empty snapshot: NotOurs, no steps.
    let (_, count) = ack_and_rearm_steps(IrqTreeMode::ModernCpuIntr, &state, &IrqSnapshot::empty());
    assert_eq!(count, 0);
}

#[test]
fn routing_adapters_to_sibling_models() {
    // [V] Nonstall notify routes to submit/hw_queue; vblank to present.
    let notify = IrqWorkEvent::NonstallNotify {
        mask: 0x2,
        node_ordinal: 4,
        engine_ordinal: 1,
        fence_id: 99,
    };
    assert_eq!(
        notify.to_submit_notify(),
        Some(DmaInterruptNotify::DmaCompleted {
            node_ordinal: 4,
            engine_ordinal: 1,
            fence_id: 99,
        })
    );
    let hw = notify.to_hw_notification(7).unwrap();
    assert_eq!(hw.kind, HwNotificationKind::DmaCompleted);
    assert_eq!(hw.queue_handle, 7);
    assert_eq!(hw.fence_id, 99);
    assert_eq!(notify.to_present_interrupt(), None);

    assert_eq!(
        IrqWorkEvent::DisplayVblank.to_present_interrupt(),
        Some(InterruptKind::CrtcVsync)
    );
    assert_eq!(IrqWorkEvent::DisplayHpd.to_present_interrupt(), None);
    assert_eq!(IrqWorkEvent::MmuFault { mask: 1 }.to_submit_notify(), None);
    assert_eq!(IrqWorkEvent::TimerRollover.to_hw_notification(0), None);
    assert_eq!(
        InterruptKind::CrtcVsync.wdk_type(),
        3,
        "present_model CRTC_VSYNC code preserved through the seam"
    );
}

#[test]
fn deterministic_classification() {
    // [V] Identical snapshots classify to identical event arrays.
    let mut snap = snapshot();
    snap.nonstall_mask = 0x40;
    snap.timer_rollover = true;
    let first = classify(&snap);
    let second = classify(&snap);
    assert_eq!(first, second);
}

fn head_timing_snapshot(dispatch: u32, stat_words: &[(usize, u32)]) -> HeadTimingSnapshot {
    let mut snap = HeadTimingSnapshot::empty();
    snap.dispatch = dispatch;
    for (head, word) in stat_words {
        if let Some(slot) = snap.stat.get_mut(*head) {
            *slot = *word;
        }
    }
    snap
}

#[test]
fn head_timing_decode_needs_dispatch_and_stat() {
    // [V] Mirrors kheadReadPendingVblank_v03_00 / tu102_disp_intr:
    // DISPATCH bit AND STAT LAST_DATA bit, ascending heads.
    let snap = head_timing_snapshot(0b101, &[(0, 0x2), (2, 0x2)]);
    let (claim, events, count) = classify_head_timing(&snap, false);
    assert_eq!(claim, IrqClaim::Claimed);
    assert_eq!(count, 2);
    assert_eq!(
        events.first().copied().flatten(),
        Some(IrqWorkEvent::DisplayHeadVblank { head: 0 })
    );
    assert_eq!(
        events.get(1).copied().flatten(),
        Some(IrqWorkEvent::DisplayHeadVblank { head: 2 })
    );

    // STAT predicate without DISPATCH bit: stale/torn, ignored.
    let torn = head_timing_snapshot(0, &[(0, 0x2)]);
    assert_eq!(classify_head_timing(&torn, false).0, IrqClaim::NotOurs);
    assert_eq!(classify_head_timing(&torn, false).2, 0);

    // DISPATCH bit without STAT predicate (RG line / RG sem
    // sub-event): ignored by the vblank decode.
    let rgline = head_timing_snapshot(0b1, &[(0, 1 << PDISP_RG_LINE_A_BIT)]);
    assert_eq!(classify_head_timing(&rgline, false).0, IrqClaim::NotOurs);

    // Empty snapshot claims nothing (spurious/foreign).
    let (claim, _, count) = classify_head_timing(&HeadTimingSnapshot::empty(), false);
    assert_eq!(claim, IrqClaim::NotOurs);
    assert_eq!(count, 0);

    // DISPATCH bits past the STAT array are unaddressable: no event.
    let wide = head_timing_snapshot(1 << 31, &[]);
    assert_eq!(classify_head_timing(&wide, false).2, 0);
}

#[test]
fn head_timing_panel_replay_uses_vblank_bit() {
    // [V] Panel-replay predicate is STAT bit 2 (VBLANK), not LAST_DATA.
    let snap = head_timing_snapshot(0b1, &[(0, 1 << PDISP_VBLANK_BIT)]);
    assert_eq!(classify_head_timing(&snap, true).2, 1);
    assert_eq!(classify_head_timing(&snap, false).2, 0);
    let last_data = head_timing_snapshot(0b1, &[(0, 1 << PDISP_LAST_DATA_BIT)]);
    assert_eq!(classify_head_timing(&last_data, true).2, 0);
    assert_eq!(classify_head_timing(&last_data, false).2, 1);
}

#[test]
fn head_timing_ack_offsets_and_values() {
    // [V] Ack overwrites the per-head EVT word with LAST_DATA RESET.
    for head in 0..8u8 {
        let ack = ack_head_timing(head).expect("head in DISPATCH word");
        assert_eq!(ack.head, head);
        assert_eq!(
            ack.evt_offset,
            NV_PDISP_FE_EVT_STAT_HEAD_TIMING_BASE + u32::from(head) * 4
        );
        assert_eq!(ack.clear_value, 0x2);
        assert_eq!(
            pdisp_stat_offset(head),
            Some(NV_PDISP_FE_RM_INTR_STAT_HEAD_TIMING_BASE + u32::from(head) * 4)
        );
        assert_eq!(
            pdisp_enable_offset(head),
            Some(NV_PDISP_FE_RM_INTR_EN_HEAD_TIMING_BASE + u32::from(head) * 4)
        );
        assert_eq!(
            pdisp_head_state_offset(head),
            Some(NV_PDISP_FE_CORE_HEAD_STATE_BASE + u32::from(head) * 2048)
        );
    }
    assert_eq!(NV_PDISP_FE_RM_INTR_DISPATCH, 0x0061_1EC0);
    // Out-of-word heads fail closed: no guessed addresses.
    assert_eq!(ack_head_timing(8), None);
    assert_eq!(ack_head_timing(u8::MAX), None);
    assert_eq!(pdisp_stat_offset(8), None);
    assert_eq!(pdisp_evt_offset(255), None);
    assert_eq!(pdisp_enable_offset(9), None);
    assert_eq!(pdisp_head_state_offset(10), None);
}

#[test]
fn head_state_awake_predicate() {
    // [V] OPERATING_MODE bits 9:8 == AWAKE(2) means driving.
    assert!(head_state_is_awake(0x200));
    assert!(head_state_is_awake(0xFFFF_FE00 | 0x200));
    assert!(!head_state_is_awake(0x000));
    assert!(!head_state_is_awake(0x100));
    assert!(!head_state_is_awake(0x300));
    assert!(!head_state_is_awake(!0x200));
}

#[test]
fn head_timing_ring_enqueue_and_storm_overflow() {
    // [V] ISR decode enqueues per-head events FIFO; a storm sheds
    // whole vblanks with a sticky counter instead of panicking.
    let mut ring = IrqRing::new();
    let snap = head_timing_snapshot(0b11, &[(0, 0x2), (1, 0x2)]);
    let outcome = ring.enqueue_head_timing(&snap, false);
    assert_eq!(outcome.claim, IrqClaim::Claimed);
    assert_eq!(outcome.enqueued, 2);
    assert_eq!(outcome.dropped_now, 0);
    assert_eq!(
        ring.dequeue_dpc(),
        Some(IrqWorkEvent::DisplayHeadVblank { head: 0 })
    );
    assert_eq!(
        ring.dequeue_dpc(),
        Some(IrqWorkEvent::DisplayHeadVblank { head: 1 })
    );
    // Spurious decode enqueues nothing.
    let spurious = ring.enqueue_head_timing(&HeadTimingSnapshot::empty(), false);
    assert_eq!(spurious.claim, IrqClaim::NotOurs);
    assert_eq!(spurious.enqueued, 0);

    // Storm: 200 single-head snapshots into a 64-slot ring.
    let storm = head_timing_snapshot(0b1, &[(0, 0x2)]);
    let mut shed = 0usize;
    for _ in 0..200 {
        shed += ring.enqueue_head_timing(&storm, false).dropped_now;
    }
    assert_eq!(ring.len(), IRQ_RING_CAP);
    assert_eq!(shed, 200 - IRQ_RING_CAP);
    assert_eq!(ring.dropped_events(), (200 - IRQ_RING_CAP) as u64);
    for _ in 0..IRQ_RING_CAP {
        assert_eq!(
            ring.dequeue_dpc(),
            Some(IrqWorkEvent::DisplayHeadVblank { head: 0 })
        );
    }
    assert_eq!(ring.dropped_events(), (200 - IRQ_RING_CAP) as u64);
}

#[test]
fn head_vblank_routing_requires_head_evidence() {
    // [V] The head-carrying event routes to CRTC_VSYNC and exposes
    // its head; the legacy model-local bit has no head evidence.
    let head = IrqWorkEvent::DisplayHeadVblank { head: 3 };
    assert_eq!(head.to_present_interrupt(), Some(InterruptKind::CrtcVsync));
    assert_eq!(head.to_vblank_head(), Some(3));
    assert_eq!(head.to_submit_notify(), None);
    assert_eq!(head.to_hw_notification(0), None);

    assert_eq!(IrqWorkEvent::DisplayVblank.to_vblank_head(), None);
    assert_eq!(IrqWorkEvent::DisplayHpd.to_vblank_head(), None);
    assert_eq!(IrqWorkEvent::TimerRollover.to_vblank_head(), None);
    assert_eq!(MC_ENGINE_IDX_DISP, 2);
    assert_eq!(MC_ENGINE_IDX_DISP_GSP, 169);
    assert_eq!(MC_ENGINE_IDX_DISP_LOW, 181);
}

#[test]
fn ownership_resolution_per_architecture() {
    // [V] Host-direct where nouveau proves GSP leaves head-timing to
    // the host (or where GSP-RM predates the chip); Unknown where no
    // open ownership evidence was surveyed — never guessed.
    for arch in [
        ArchFamily::Maxwell1,
        ArchFamily::Maxwell2,
        ArchFamily::Pascal,
        ArchFamily::Volta,
        ArchFamily::Turing,
        ArchFamily::Ampere,
        ArchFamily::Ada,
        ArchFamily::Blackwell1,
        ArchFamily::Blackwell2,
    ] {
        assert_eq!(
            resolve_ownership(arch),
            DisplayIrqOwnership::HostDirectPdisp,
            "arch {arch:?}"
        );
        assert_eq!(
            DisplayIrqRouter::for_arch(arch).ownership(),
            DisplayIrqOwnership::HostDirectPdisp
        );
    }
    for arch in [ArchFamily::Hopper, ArchFamily::Rubin] {
        assert_eq!(
            resolve_ownership(arch),
            DisplayIrqOwnership::Unknown,
            "arch {arch:?}"
        );
    }
    // RM-event fallback constants pinned from the open headers.
    assert_eq!(NVC370_NOTIFIERS_RG_SEM_NOTIFICATION, 1);
    assert_eq!(NVC370_NOTIFIERS_WIN_SEM_NOTIFICATION, 2);
    assert_eq!(NVC370_CTRL_CMD_EVENT_SET_NOTIFICATION, 0xc370_0901);
    assert_eq!(NV0073_CTRL_CMD_EVENT_SET_NOTIFICATION, 0x0073_0301);
    assert_eq!(
        (
            RM_EVENT_ACTION_DISABLE,
            RM_EVENT_ACTION_SINGLE,
            RM_EVENT_ACTION_REPEAT
        ),
        (0, 1, 2)
    );
    assert_eq!(NV2080_NOTIFIERS_HOTPLUG, 1);
    assert_eq!(NV2080_NOTIFIERS_DP_IRQ, 7);
}

#[test]
fn rm_vblank_event_decode_keeps_only_vblank_semaphore() {
    // [V] Mirrors nvkms RgVBlankDeferredWork: only rgSemId 5 of a
    // DISPATCH-addressable head is a vblank.
    assert_eq!(classify_rm_vblank_event(RmVblankEvent::new(0, 5)), Some(0));
    assert_eq!(classify_rm_vblank_event(RmVblankEvent::new(3, 5)), Some(3));
    assert_eq!(classify_rm_vblank_event(RmVblankEvent::new(0, 0)), None);
    assert_eq!(classify_rm_vblank_event(RmVblankEvent::new(0, 4)), None);
    assert_eq!(classify_rm_vblank_event(RmVblankEvent::new(1, 6)), None);
    assert_eq!(classify_rm_vblank_event(RmVblankEvent::new(8, 5)), None);
    assert_eq!(
        classify_rm_vblank_event(RmVblankEvent::new(u32::MAX, 5)),
        None
    );
}

#[test]
fn router_sheds_foreign_source_and_counts_sticky() {
    // [V] GA104 (HostDirectPdisp): host heads route, RM events shed.
    let mut host = DisplayIrqRouter::for_arch(ArchFamily::Ampere);
    assert_eq!(host.ownership(), DisplayIrqOwnership::HostDirectPdisp);
    assert_eq!(
        host.route_host_timing(0),
        Some(IrqWorkEvent::DisplayHeadVblank { head: 0 })
    );
    assert_eq!(host.route_host_timing(8), None);
    assert_eq!(host.dropped_host_events(), 1);
    assert_eq!(host.route_rm_event(RmVblankEvent::new(0, 5)), None);
    assert_eq!(host.route_rm_event(RmVblankEvent::new(0, 0)), None);
    assert_eq!(host.dropped_rm_events(), 2);

    // Fallback ownership: RM vblank events route, host words shed.
    let mut fw = DisplayIrqRouter::new(DisplayIrqOwnership::GspRmEvents);
    assert_eq!(
        fw.route_rm_event(RmVblankEvent::new(2, 5)),
        Some(IrqWorkEvent::DisplayHeadVblank { head: 2 })
    );
    assert_eq!(fw.route_rm_event(RmVblankEvent::new(2, 4)), None);
    assert_eq!(fw.dropped_rm_events(), 1);
    assert_eq!(fw.route_host_timing(0), None);
    assert_eq!(fw.dropped_host_events(), 1);

    // Unknown sheds both, sticky across calls.
    let mut unknown = DisplayIrqRouter::for_arch(ArchFamily::Hopper);
    assert_eq!(unknown.route_host_timing(0), None);
    assert_eq!(unknown.route_rm_event(RmVblankEvent::new(0, 5)), None);
    assert_eq!(unknown.route_host_timing(1), None);
    assert_eq!(unknown.dropped_host_events(), 2);
    assert_eq!(unknown.dropped_rm_events(), 1);
}

#[test]
fn vector_table_lookup_skips_invalid_grants() {
    // [V] Mirrors the r535 table walk: nth valid grant per engine.
    let table = [
        IntrTableEntry::new(9, 0x1, 40, 8),
        IntrTableEntry::new(MC_ENGINE_IDX_DISP, 0x2, NV_INTR_VECTOR_INVALID, 9),
        IntrTableEntry::new(MC_ENGINE_IDX_DISP, 0x2, 193, 10),
        IntrTableEntry::new(MC_ENGINE_IDX_DISP, 0x2, 201, 11),
    ];
    assert_eq!(find_stall_vector(&table, MC_ENGINE_IDX_DISP, 0), Some(193));
    assert_eq!(find_stall_vector(&table, MC_ENGINE_IDX_DISP, 1), Some(201));
    assert_eq!(find_stall_vector(&table, MC_ENGINE_IDX_DISP, 2), None);
    assert_eq!(find_stall_vector(&table, 9, 0), Some(40));
    assert_eq!(find_stall_vector(&table, 9, 1), None);
    assert_eq!(find_stall_vector(&table, 77, 0), None);
    assert_eq!(find_stall_vector(&[], MC_ENGINE_IDX_DISP, 0), None);
    assert_eq!(NV2080_CTRL_CMD_INTERNAL_INTR_GET_KERNEL_TABLE, 0x2080_0a5c);
    assert_eq!(NV2080_CTRL_INTERNAL_INTR_MAX_TABLE_SIZE, 128);
    assert_eq!(NV_INTR_VECTOR_INVALID, u32::MAX);
}

#[test]
fn vector_leaf_subtree_math_matches_open_macros() {
    // [V] reg = v/32, bit = v%32, subtree = reg/2; INVALID and
    // past-the-array vectors fail closed.
    assert_eq!(vector_to_leaf(0), Some((0, 0)));
    assert_eq!(vector_to_leaf(31), Some((0, 31)));
    assert_eq!(vector_to_leaf(32), Some((1, 0)));
    assert_eq!(vector_to_leaf(193), Some((6, 1)));
    assert_eq!(vector_to_leaf(511), Some((15, 31)));
    assert_eq!(vector_to_leaf(512), None);
    assert_eq!(vector_to_leaf(NV_INTR_VECTOR_INVALID), None);
    assert_eq!(vector_to_subtree(0), Some(0));
    assert_eq!(vector_to_subtree(63), Some(0));
    assert_eq!(vector_to_subtree(64), Some(1));
    assert_eq!(vector_to_subtree(193), Some(3));
    assert_eq!(vector_to_subtree(NV_INTR_VECTOR_INVALID), None);
    assert_eq!(vector_to_subtree(u32::MAX - 1), None);
    assert_eq!(NV_MAX_INTR_LEAVES, 16);
    assert_eq!(NV_VF_CPU_INTR_LEAF_EN_CLEAR_BASE_GA102, 0x1400);
    assert_eq!(NV_VF_CPU_INTR_LEAF_TRIGGER_GA102, 0x1640);
    assert_eq!(NV_VF_CPU_INTR_DOORBELL_GA102, 0x2200);
}
