//! Offline unit tests for the flip-completion contract model.
//! Evidence `[V]` only: no VM, no hardware. Hand-built vectors.

use super::*;

const FINISHED: [u32; NOTIFIER_DWORDS] = finished_notifier_record(1);
/// A header with a NotBegun status (arm state): update not proven applied.
const NOT_BEGUN: [u32; NOTIFIER_DWORDS] = [0, 0, 0x89ab_cdef, 0x0000_0002];

fn model() -> FlipCompletionModel {
    FlipCompletionModel::new(2200, 1125, 1080)
}

fn armed_running_enabled(m: &mut FlipCompletionModel) {
    m.arm_head(0);
    m.set_head_running(0, true);
    m.step(DdiEvent::ControlInterrupt {
        source: VIDPN_SOURCE_ID,
        enable: true,
    });
}

fn flip(m: &mut FlipCompletionModel, tk: &mut u64, address: u64) -> (StepReport, u64) {
    flip_kind(m, tk, address, false)
}

/// Program an address. `tk` is the test-side stand-in for the single
/// flip-chain token allocator (ruling M5): each program mints the next
/// id. Returns the report and the minted token.
fn flip_kind(
    m: &mut FlipCompletionModel,
    tk: &mut u64,
    address: u64,
    mode_change: bool,
) -> (StepReport, u64) {
    let flip_token = *tk;
    *tk = tk.wrapping_add(1);
    let report = m.step(DdiEvent::SetVidPnSourceAddress {
        source: VIDPN_SOURCE_ID,
        segment: 1,
        address,
        pitch_bytes: 7680,
        mode_change,
        flip_immediate: false,
        flip_token,
        format: PresentFormat::B8G8R8A8,
    });
    (report, flip_token)
}

#[test]
fn flip_completes_only_from_hardware_vblank() {
    let mut m = model();
    let mut tk = 1u64;
    let (report, present_id) = flip(&mut m, &mut tk, 0x0050_0000);
    assert_eq!(report.error, None);
    assert_eq!(
        m.flip_outcome(present_id),
        Some(FlipOutcome::Held(HeldReason::NoSourceArmed))
    );

    // Software ticks and scanline queries advance nothing.
    for _ in 0..10 {
        let r = m.step(DdiEvent::SoftwareTimerTick);
        assert_eq!(r, StepReport::NONE);
        m.step(DdiEvent::GetScanLine);
    }
    assert_eq!(m.notify_emitted(), 0);
    assert_eq!(m.completions_notified(), 0);
    assert_eq!(
        m.flip_outcome(present_id),
        Some(FlipOutcome::Held(HeldReason::NoSourceArmed))
    );

    // A real retrace with proven latch evidence completes and notifies.
    armed_running_enabled(&mut m);
    let report = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x0050_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: FINISHED,
    });
    assert_eq!(report.notified, 1);
    assert_eq!(report.completed, 1);
    assert_eq!(report.error, None);
    assert_eq!(
        m.flip_outcome(present_id),
        Some(FlipOutcome::CompletedNotified)
    );
    assert_eq!(m.wait_verdict(), WaitVerdict::NoWaitOpen);
    assert_eq!(m.notify_emitted(), 1);
    assert_eq!(m.completions_notified(), 1);
    assert_eq!(m.hw_vblank_accepted(), 1);
}

#[test]
fn no_completion_without_proven_latch() {
    let mut m = model();
    let mut tk = 1u64;
    armed_running_enabled(&mut m);
    let (_, present_id) = flip(&mut m, &mut tk, 0x0050_0000);

    // Address mismatch: torn/stale latch — shed before any advance.
    let report = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x0060_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: FINISHED,
    });
    assert_eq!(report, StepReport::NONE);
    assert_eq!(m.hw_vblank_shed(), 1);
    assert_eq!(m.last_shed(), Some(ChainError::AddressMismatch));
    assert_eq!(m.flip_outcome(present_id), Some(FlipOutcome::Completable));
    assert_eq!(m.chain().vblank(), 0, "counters frozen on shed");

    // Notifier not Finished: the update carrying the address is not
    // proven applied (OQ-3 rule) — shed again.
    let report = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x0050_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: NOT_BEGUN,
    });
    assert_eq!(report, StepReport::NONE);
    assert_eq!(m.hw_vblank_shed(), 2);
    assert_eq!(m.last_shed(), Some(ChainError::UpdateNotComplete));
    assert_eq!(m.flip_outcome(present_id), Some(FlipOutcome::Completable));

    // Head not running: fail-closed even with perfect evidence.
    m.set_head_running(0, false);
    let report = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x0050_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: FINISHED,
    });
    assert_eq!(report, StepReport::NONE);
    assert_eq!(m.hw_vblank_shed(), 3);
    assert_eq!(m.last_shed(), Some(ChainError::HeadNotRunning));
    // Nothing completed; the verdict names the reason.
    assert_eq!(
        m.flip_outcome(present_id),
        Some(FlipOutcome::Held(HeldReason::HeadNotRunning))
    );
    assert!(m.wait_verdict().held());
}

#[test]
fn software_tick_never_notifies_or_completes() {
    let mut m = model();
    let mut tk = 1u64;
    armed_running_enabled(&mut m);
    let (_, present_id) = flip(&mut m, &mut tk, 0x0050_0000);
    let v_before = m.chain().vblank();
    let scan_before = m.last_scanline;
    for _ in 0..100 {
        assert_eq!(m.step(DdiEvent::SoftwareTimerTick), StepReport::NONE);
    }
    assert_eq!(m.software_ticks_ignored(), 100);
    assert_eq!(m.chain().vblank(), v_before);
    assert_eq!(m.notify_emitted(), 0);
    assert_eq!(m.completions_notified(), 0);
    assert_eq!(m.last_scanline, scan_before);
    // 100 frozen scanline queries would also prove the raster is dead,
    // but the timer ticks alone must leave the flip pending.
    assert_eq!(
        m.flip_outcome(present_id),
        Some(FlipOutcome::Completable),
        "armed+running+enabled: completable, never timer-completed"
    );
}

#[test]
fn interrupts_disabled_latch_awaits_then_completes_on_enable() {
    let mut m = model();
    let mut tk = 1u64;
    armed_running_enabled(&mut m);
    let (_, present_id) = flip(&mut m, &mut tk, 0x0050_0000);

    // OS disables CRTC_VSYNC reporting (it is not required to be told).
    m.step(DdiEvent::ControlInterrupt {
        source: VIDPN_SOURCE_ID,
        enable: false,
    });
    let report = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x0050_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: FINISHED,
    });
    assert_eq!(report.notified, 0, "no notify while disabled");
    assert_eq!(report.latched, 1, "hardware latched, OS not told");
    assert_eq!(m.completions_latched_only(), 1);
    assert_eq!(
        m.flip_outcome(present_id),
        Some(FlipOutcome::LatchedAwaitingNotify)
    );
    assert_eq!(
        m.wait_verdict(),
        WaitVerdict::HeldSilentHang {
            reason: HeldReason::InterruptsDisabled,
            held_ms: 0
        }
    );

    // Re-enable: the contract says reporting resumes. The next retrace's
    // CRTC_VSYNC carries the effective scan address (the latched one) and
    // completes the OS view of the flip.
    m.step(DdiEvent::ControlInterrupt {
        source: VIDPN_SOURCE_ID,
        enable: true,
    });
    let report = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x0050_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: FINISHED,
    });
    assert_eq!(report.notified, 1);
    assert_eq!(report.completed, 1);
    assert_eq!(
        m.flip_outcome(present_id),
        Some(FlipOutcome::CompletedNotified)
    );
    assert_eq!(m.wait_verdict(), WaitVerdict::NoWaitOpen);
}

#[test]
fn guest_evidence_is_named_silent_hang() {
    // The user's scenario ([O] docs/PRESENT_HANG_AUDIT.md,
    // docs/DWM_SESSION_MODEL.md): adapter up, desktop visible via
    // firmware scanout, DWM flips into an adapter with NO hardware
    // vblank source. The wait never completes and no TDR bounds it.
    let mut m = model();
    let mut tk = 1u64;
    // Mode program first (ContextCount == 0): no DWM flip wait opens.
    let (report, mode_id) = flip_kind(&mut m, &mut tk, 0x0050_0000, true);
    assert_eq!(report.error, None);
    assert!(mode_id > 0);
    assert_eq!(m.wait_verdict(), WaitVerdict::NoWaitOpen, "no flips yet");

    // A real context flip: the DWM flip wait opens.
    let (report, present_id) = flip(&mut m, &mut tk, 0x0060_0000);
    assert_eq!(report.error, None);
    assert!(present_id > mode_id);
    assert!(m.wait_verdict().held());

    // DWM composition ticks: software vsync flood (the removed F1 bug),
    // scanline polls, scheduler ticks far past TdrDelay.
    for _ in 0..300 {
        m.step(DdiEvent::SoftwareTimerTick);
    }
    for _ in 0..60 {
        m.step(DdiEvent::GetScanLine);
    }
    m.step(DdiEvent::TdrTick {
        elapsed_ms: TDR_DELAY_MS,
    });
    m.step(DdiEvent::TdrTick {
        elapsed_ms: TDR_DELAY_MS * 30,
    });

    assert!(m.wait_verdict().held());
    match m.wait_verdict() {
        WaitVerdict::HeldSilentHang { reason, held_ms } => {
            assert_eq!(reason, HeldReason::NoSourceArmed);
            assert!(held_ms >= TDR_DELAY_MS * 31, "held time accounted");
        }
        other => panic!("expected HeldSilentHang, got {other:?}"),
    }
    // No TDR row: the verdict stays held (no GPU work to time out).
    assert_eq!(m.notify_emitted(), 0);
    assert_eq!(m.completions_notified(), 0);
    // One silent tick per TDR tick while the wait is held.
    assert_eq!(m.silent_ticks(), 2);
    // Flip is held, never completed or failed by a fake event.
    assert_eq!(
        m.flip_outcome(present_id),
        Some(FlipOutcome::Held(HeldReason::NoSourceArmed))
    );
    // The mode program never opened a wait of its own.
    assert_eq!(
        m.flip_outcome(mode_id),
        Some(FlipOutcome::Held(HeldReason::NoSourceArmed))
    );
    assert_eq!(m.software_ticks_ignored(), 300);
}

#[test]
fn healthy_gate5_progressing_then_complete() {
    let mut m = model();
    let mut tk = 1u64;
    armed_running_enabled(&mut m);
    let (_, f1) = flip(&mut m, &mut tk, 0x0050_0000);
    let (_, f2) = flip(&mut m, &mut tk, 0x0051_0000);
    assert_eq!(m.wait_verdict(), WaitVerdict::Progressing);

    let report = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x0050_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: FINISHED,
    });
    assert_eq!(report.completed, 1);
    assert_eq!(report.notified, 1);
    // The queue head latched; the second flip still waits (one latch per
    // retrace) and the hardware path is open: Progressing, not Held.
    assert_eq!(m.flip_outcome(f1), Some(FlipOutcome::CompletedNotified));
    assert_eq!(m.flip_outcome(f2), Some(FlipOutcome::Completable));
    assert_eq!(m.wait_verdict(), WaitVerdict::Progressing);

    let report = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x0051_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: FINISHED,
    });
    assert_eq!(report.completed, 1);
    assert_eq!(m.wait_verdict(), WaitVerdict::NoWaitOpen);
}

#[test]
fn flip_immediate_refused_when_not_advertised() {
    let mut m = model();
    let report = m.step(DdiEvent::SetVidPnSourceAddress {
        source: VIDPN_SOURCE_ID,
        segment: 1,
        address: 0x0050_0000,
        pitch_bytes: 7680,
        mode_change: false,
        flip_immediate: true,
        flip_token: 7,
        format: PresentFormat::B8G8R8A8,
    });
    assert_eq!(
        report.error,
        Some(FlipModelError::FlipImmediateNotAdvertised)
    );
    assert_eq!(
        m.last_error(),
        Some(FlipModelError::FlipImmediateNotAdvertised)
    );
    assert!(m.flips().iter().all(|s| s.is_none()), "nothing queued");
}

#[test]
fn ddi_rejections_are_honest() {
    let mut m = model();
    // Foreign source id.
    let report = m.step(DdiEvent::SetVidPnSourceAddress {
        source: 3,
        segment: 1,
        address: 0x0050_0000,
        pitch_bytes: 7680,
        mode_change: false,
        flip_immediate: false,
        flip_token: 7,
        format: PresentFormat::B8G8R8A8,
    });
    assert_eq!(report.error, Some(FlipModelError::BadSource));
    // Null address (blink rule: nothing programmed, nothing visible).
    let report = m.step(DdiEvent::SetVidPnSourceAddress {
        source: VIDPN_SOURCE_ID,
        segment: 1,
        address: 0,
        pitch_bytes: 7680,
        mode_change: false,
        flip_immediate: false,
        flip_token: 7,
        format: PresentFormat::B8G8R8A8,
    });
    assert_eq!(report.error, Some(FlipModelError::NullAddress));
    // Zero / unaligned pitch.
    for bad_pitch in [0, 3, 2] {
        let report = m.step(DdiEvent::SetVidPnSourceAddress {
            source: VIDPN_SOURCE_ID,
            segment: 1,
            address: 0x0050_0000,
            pitch_bytes: bad_pitch,
            mode_change: false,
            flip_immediate: false,
            flip_token: 7,
            format: PresentFormat::B8G8R8A8,
        });
        assert_eq!(report.error, Some(FlipModelError::BadPitch));
    }
    assert!(m.flips().iter().all(|s| s.is_none()));
}

#[test]
fn queue_backpressure_is_honest() {
    let mut m = model();
    armed_running_enabled(&mut m);
    for (i, addr) in [0x0050_0000u64, 0x0051_0000, 0x0052_0000]
        .iter()
        .enumerate()
    {
        let report = m.step(DdiEvent::SetVidPnSourceAddress {
            source: VIDPN_SOURCE_ID,
            segment: 1,
            address: *addr,
            pitch_bytes: 7680,
            mode_change: false,
            flip_immediate: false,
            flip_token: 1 + i as u64,
            format: PresentFormat::B8G8R8A8,
        });
        assert_eq!(report.error, None);
    }
    // Presenter depth is 3; the fourth request is refused.
    let report = m.step(DdiEvent::SetVidPnSourceAddress {
        source: VIDPN_SOURCE_ID,
        segment: 1,
        address: 0x0053_0000,
        pitch_bytes: 7680,
        mode_change: false,
        flip_immediate: false,
        flip_token: 4,
        format: PresentFormat::B8G8R8A8,
    });
    assert_eq!(report.error, Some(FlipModelError::QueueFull));
    assert_eq!(m.hw_vblank_accepted(), 0);
}

#[test]
fn disarm_fails_pending_flips_honestly() {
    let mut m = model();
    let mut tk = 1u64;
    armed_running_enabled(&mut m);
    let (_, present_id) = flip(&mut m, &mut tk, 0x0050_0000);
    assert_eq!(m.flip_outcome(present_id), Some(FlipOutcome::Completable));
    m.disarm();
    assert_eq!(m.flip_outcome(present_id), Some(FlipOutcome::FailedHonest));
    assert_eq!(m.failed_honest(), 1);
    assert_eq!(m.notify_emitted(), 0);
    // The OS wait is still open (nothing told dxgkrnl) and named.
    match m.wait_verdict() {
        WaitVerdict::HeldSilentHang { reason, .. } => assert_eq!(reason, HeldReason::NoSourceArmed),
        other => panic!("expected HeldSilentHang, got {other:?}"),
    }
}

#[test]
fn scanline_freezes_without_hardware_vblank() {
    let mut m = model();
    armed_running_enabled(&mut m);
    for _ in 0..5 {
        m.step(DdiEvent::GetScanLine);
    }
    assert_eq!(m.scanline_queries(), 5);
    // Raster starts at line 0 and the probe seeds from it: every query
    // without a hardware vblank sees the same frozen raster.
    assert_eq!(
        m.scanline_frozen_ticks(),
        5,
        "frozen without hardware vblank"
    );
    // One accepted retrace moves the raster (nothing queued, programmed
    // address 0: the latch matches trivially and the tick advances).
    let report = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: FINISHED,
    });
    assert_eq!(report.notified, 1, "retrace accepted");
    m.step(DdiEvent::GetScanLine);
    assert_eq!(m.scanline_frozen_ticks(), 5, "raster moved, not frozen");
    // More queries keep seeing the (now frozen at line 1) raster until
    // the next retrace: still no per-call motion.
    m.step(DdiEvent::GetScanLine);
    assert_eq!(m.scanline_frozen_ticks(), 6);
}

#[test]
fn storm_shed_keeps_flips_waiting_intact() {
    let mut m = model();
    let mut tk = 1u64;
    armed_running_enabled(&mut m);
    let (_, present_id) = flip(&mut m, &mut tk, 0x0050_0000);
    // Fill the DPC backlog to the storm limit with retraces that cannot
    // retire anything new (no second flip queued): each still notifies.
    for _ in 0..super::super::vblank_notify_model::STORM_LIMIT {
        let report = m.step(DdiEvent::HardwareVblank {
            head: 0,
            hw_address: 0x0050_0000,
            notifier_class: NotifierClass::Ca7eWindow,
            notifier_words: FINISHED,
        });
        assert_eq!(report.notified, 1);
    }
    // The next retrace is shed whole (storm guard): no notify, no
    // completion, flips wait intact, sticky counter.
    let report = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x0050_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: FINISHED,
    });
    assert_eq!(report, StepReport::NONE);
    assert_eq!(m.chain().storm_dropped(), 1);
    assert!(m.flip_outcome(present_id).is_some());
    // DPC drain resumes notifies.
    m.step(DdiEvent::DpcDrained);
    let report = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x0050_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: FINISHED,
    });
    assert_eq!(report.notified, 1);
}

#[test]
fn determinism_encode_state() {
    let run = |seed_events: &[DdiEvent]| {
        let mut m = model();
        for e in seed_events {
            m.step(*e);
        }
        let mut buf = [0u8; 256];
        let len = m.encode_state(&mut buf);
        (len, buf)
    };
    let events = [
        DdiEvent::SetVidPnSourceAddress {
            source: VIDPN_SOURCE_ID,
            segment: 1,
            address: 0x0050_0000,
            pitch_bytes: 7680,
            mode_change: false,
            flip_immediate: false,
            flip_token: 1,
            format: PresentFormat::B8G8R8A8,
        },
        DdiEvent::ControlInterrupt {
            source: VIDPN_SOURCE_ID,
            enable: true,
        },
        DdiEvent::HardwareVblank {
            head: 0,
            hw_address: 0x0050_0000,
            notifier_class: NotifierClass::Ca7eWindow,
            notifier_words: FINISHED,
        },
        DdiEvent::SoftwareTimerTick,
        DdiEvent::TdrTick { elapsed_ms: 100 },
    ];
    let (l1, b1) = run(&events);
    let (l2, b2) = run(&events);
    assert_eq!(l1, l2);
    assert_eq!(&b1[..l1], &b2[..l2]);
}

#[test]
fn differential_chain_ops_equal_model_counters() {
    // Every model counter delta must come from chain ops: run a fixed
    // mixed sequence and recount the plans independently.
    let mut m = model();
    let mut tk = 1u64;
    armed_running_enabled(&mut m);
    let mut plan_notifies = 0u32;
    let mut plan_completions = 0u32;

    let drive = |m: &mut FlipCompletionModel,
                 plan_notifies: &mut u32,
                 plan_completions: &mut u32,
                 e: DdiEvent| {
        if let DdiEvent::HardwareVblank {
            head,
            hw_address,
            notifier_class,
            notifier_words,
        } = e
        {
            // Independent recount via a throwaway chain copy.
            let shadow = m.chain();
            let mut shadow = *shadow;
            if let Ok(plan) =
                shadow.hardware_vblank_proven(head, hw_address, notifier_class, &notifier_words)
            {
                let mut i = 0;
                while i < plan.len {
                    match plan.ops.get(i) {
                        Some(Some(NotifyOp::NotifyInterrupt { kind, .. }))
                            if *kind == InterruptKind::CrtcVsync =>
                        {
                            *plan_notifies += 1;
                        }
                        Some(Some(NotifyOp::CompleteFlip { .. })) => {
                            *plan_completions += 1;
                        }
                        _ => {}
                    }
                    i += 1;
                }
            }
        }
        m.step(e);
    };

    let (_, f1) = flip(&mut m, &mut tk, 0x0050_0000);
    let (_, f2) = flip(&mut m, &mut tk, 0x0051_0000);
    let _ = (f1, f2);
    for hw in [0x0050_0000u64, 0x0051_0000, 0x0052_0000, 0x0053_0000] {
        drive(
            &mut m,
            &mut plan_notifies,
            &mut plan_completions,
            DdiEvent::HardwareVblank {
                head: 0,
                hw_address: hw,
                notifier_class: NotifierClass::Ca7eWindow,
                notifier_words: FINISHED,
            },
        );
    }
    // Two sheds: 0x0052/0x0053 arrive with nothing queued, so the
    // expected latch is the programmed address 0x0051 (AddressMismatch).
    assert_eq!(m.hw_vblank_shed(), 2);
    assert_eq!(m.notify_emitted(), plan_notifies);
    assert_eq!(
        m.completions_notified() + m.completions_latched_only(),
        plan_completions,
        "model completions == chain CompleteFlip ops"
    );
    assert!(m.notify_emitted() <= m.hw_vblank_accepted());
    assert!(m.completions_notified() <= m.notify_emitted());
}
