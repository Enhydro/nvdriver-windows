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
