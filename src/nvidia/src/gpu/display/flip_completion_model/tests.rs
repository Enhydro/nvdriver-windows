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
    // Fresh count (A1 binding): the earlier count-1 proof was consumed.
    m.set_head_running(0, false);
    let report = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x0050_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: finished_notifier_record(2),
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
    // completes the OS view of the flip. Fresh count (A1 binding).
    m.step(DdiEvent::ControlInterrupt {
        source: VIDPN_SOURCE_ID,
        enable: true,
    });
    let report = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x0050_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: finished_notifier_record(2),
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
        notifier_words: finished_notifier_record(2),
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
    // A8: the reset abandoned the OS wait — terminal and counted,
    // never a silent hang (agrees with the flip-chain close).
    assert_eq!(
        m.wait_verdict(),
        WaitVerdict::AbandonedOnReset { failed: 1 }
    );
    assert!(!m.wait_verdict().held(), "abandoned wait is closed");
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
    for i in 0..super::super::vblank_notify_model::STORM_LIMIT {
        let report = m.step(DdiEvent::HardwareVblank {
            head: 0,
            hw_address: 0x0050_0000,
            notifier_class: NotifierClass::Ca7eWindow,
            // Advancing counts (A1 binding): identical snapshots would
            // stale-shed instead of exercising the storm guard.
            notifier_words: finished_notifier_record((i + 1) as u8),
        });
        assert_eq!(report.notified, 1);
    }
    // The next retrace is shed whole (storm guard): no notify, no
    // completion, flips wait intact, sticky counter.
    let report = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x0050_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: finished_notifier_record(
            super::super::vblank_notify_model::STORM_LIMIT as u8 + 1,
        ),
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
        notifier_words: finished_notifier_record(
            super::super::vblank_notify_model::STORM_LIMIT as u8 + 2,
        ),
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
    let mut shadow_stale = 0u32;
    let mut shadow_seen: Option<u8> = None;

    let drive = |m: &mut FlipCompletionModel,
                 plan_notifies: &mut u32,
                 plan_completions: &mut u32,
                 shadow_stale: &mut u32,
                 shadow_seen: &mut Option<u8>,
                 e: DdiEvent| {
        if let DdiEvent::HardwareVblank {
            head,
            hw_address,
            notifier_class,
            notifier_words,
        } = e
        {
            // A1 freshness shadow: independently replicate the model's
            // replay/older rejection so the recount stays aligned with
            // what the model actually forwards to its chain.
            let fresh = match decode_notifier(notifier_class, &notifier_words) {
                Ok(s) if s.status == NotifierStatus::Finished => match *shadow_seen {
                    None => {
                        *shadow_seen = Some(s.present_count);
                        true
                    }
                    Some(last) => {
                        let delta = s.present_count.wrapping_sub(last);
                        if delta == 0 || delta >= 128 {
                            *shadow_stale += 1;
                            false
                        } else {
                            *shadow_seen = Some(s.present_count);
                            true
                        }
                    }
                },
                _ => true,
            };
            if !fresh {
                m.step(e);
                return;
            }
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
    for (i, hw) in [0x0050_0000u64, 0x0051_0000, 0x0052_0000, 0x0053_0000]
        .iter()
        .enumerate()
    {
        drive(
            &mut m,
            &mut plan_notifies,
            &mut plan_completions,
            &mut shadow_stale,
            &mut shadow_seen,
            DdiEvent::HardwareVblank {
                head: 0,
                hw_address: *hw,
                notifier_class: NotifierClass::Ca7eWindow,
                // Advancing counts (A1 binding).
                notifier_words: finished_notifier_record((i + 1) as u8),
            },
        );
    }
    // Two sheds: 0x0052/0x0053 arrive with nothing queued, so the
    // expected latch is the programmed address 0x0051 (AddressMismatch).
    assert_eq!(m.hw_vblank_shed(), 2);
    assert_eq!(m.stale_proof_shed(), shadow_stale);
    assert_eq!(m.notify_emitted(), plan_notifies);
    assert_eq!(
        m.completions_notified() + m.completions_latched_only(),
        plan_completions,
        "model completions == chain CompleteFlip ops"
    );
    assert!(m.notify_emitted() <= m.hw_vblank_accepted());
    assert!(m.completions_notified() <= m.notify_emitted());
}

// ---------------------------------------------------------------------
// C-23 property sweeps (malformed-input / invariant hardening).
// ---------------------------------------------------------------------

#[test]
fn invalid_heads_never_panic_and_never_open_path() {
    // Every possible head byte: arm/set_running must be total, and
    // only head 0 opens the completion path (completion_held_reason
    // returns None only for head 0, the single-source head).
    for head in 0u32..=255 {
        let head = head as u8;
        let mut m = model();
        let mut tk = 1u64;
        m.arm_head(head);
        m.set_head_running(head, true);
        m.step(DdiEvent::ControlInterrupt {
            source: VIDPN_SOURCE_ID,
            enable: true,
        });
        let (report, id) = flip(&mut m, &mut tk, 0x0050_0000);
        assert_eq!(report.error, None, "queue must work head={head}");
        if head == 0 {
            assert_eq!(m.wait_verdict(), WaitVerdict::Progressing, "head 0");
            assert_eq!(m.flip_outcome(id), Some(FlipOutcome::Completable));
        } else {
            assert_eq!(
                m.wait_verdict(),
                WaitVerdict::HeldSilentHang {
                    reason: HeldReason::NoSourceArmed,
                    held_ms: 0,
                },
                "head {head} must not open the path"
            );
            assert_eq!(
                m.flip_outcome(id),
                Some(FlipOutcome::Held(HeldReason::NoSourceArmed))
            );
        }
        // Recovery: arming the real head 0 always opens the path.
        m.arm_head(0);
        m.set_head_running(0, true);
        assert_eq!(
            m.wait_verdict(),
            WaitVerdict::Progressing,
            "recover head={head}"
        );
    }
}

#[test]
fn wait_verdict_truth_table_and_held_saturation() {
    let mut m = model();
    let mut tk = 1u64;
    assert_eq!(m.wait_verdict(), WaitVerdict::NoWaitOpen);
    // A mode-change program alone opens no OS wait (is_flip=false),
    // even though a tracked flip is pending.
    let (_r, mode_id) = flip_kind(&mut m, &mut tk, 0x0060_0000, true);
    assert_eq!(m.wait_verdict(), WaitVerdict::NoWaitOpen);
    assert_eq!(
        m.flip_outcome(mode_id),
        Some(FlipOutcome::Held(HeldReason::NoSourceArmed))
    );
    // A real flip opens the wait; priority: source > head > interrupts.
    let (_r, id) = flip(&mut m, &mut tk, 0x0061_0000);
    assert_eq!(
        m.wait_verdict(),
        WaitVerdict::HeldSilentHang {
            reason: HeldReason::NoSourceArmed,
            held_ms: 0,
        }
    );
    m.step(DdiEvent::TdrTick { elapsed_ms: 500 });
    assert_eq!(m.wait_held_ms(), 500);
    assert_eq!(m.silent_ticks(), 1);
    // Wrong head armed+running: still NoSourceArmed (head 0 is the path).
    m.arm_head(1);
    m.set_head_running(1, true);
    m.step(DdiEvent::ControlInterrupt {
        source: VIDPN_SOURCE_ID,
        enable: true,
    });
    assert_eq!(
        m.wait_verdict(),
        WaitVerdict::HeldSilentHang {
            reason: HeldReason::NoSourceArmed,
            held_ms: 500,
        }
    );
    // Right head armed but not running beats disabled interrupts.
    m.arm_head(0);
    m.step(DdiEvent::ControlInterrupt {
        source: VIDPN_SOURCE_ID,
        enable: false,
    });
    assert_eq!(
        m.wait_verdict(),
        WaitVerdict::HeldSilentHang {
            reason: HeldReason::HeadNotRunning,
            held_ms: 500,
        }
    );
    m.set_head_running(0, true);
    assert_eq!(
        m.wait_verdict(),
        WaitVerdict::HeldSilentHang {
            reason: HeldReason::InterruptsDisabled,
            held_ms: 500,
        }
    );
    // Path open: Progressing; TDR ticks no longer accumulate held time.
    m.step(DdiEvent::ControlInterrupt {
        source: VIDPN_SOURCE_ID,
        enable: true,
    });
    assert_eq!(m.wait_verdict(), WaitVerdict::Progressing);
    assert_eq!(m.flip_outcome(id), Some(FlipOutcome::Completable));
    m.step(DdiEvent::TdrTick { elapsed_ms: 700 });
    assert_eq!(
        m.wait_held_ms(),
        500,
        "held_ms must freeze while progressing"
    );
    assert_eq!(m.silent_ticks(), 1);
    // Held again: saturation at u32::MAX, never wraps.
    m.step(DdiEvent::ControlInterrupt {
        source: VIDPN_SOURCE_ID,
        enable: false,
    });
    m.step(DdiEvent::TdrTick {
        elapsed_ms: u32::MAX,
    });
    assert_eq!(m.wait_held_ms(), u32::MAX);
    assert_eq!(m.silent_ticks(), 2);
    m.step(DdiEvent::TdrTick {
        elapsed_ms: u32::MAX,
    });
    assert_eq!(m.wait_held_ms(), u32::MAX, "held_ms saturates, never wraps");
    assert_eq!(m.silent_ticks(), 3);
    // Completing the flip closes the wait (held_ms retained as record).
    m.step(DdiEvent::ControlInterrupt {
        source: VIDPN_SOURCE_ID,
        enable: true,
    });
    let report = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x0060_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: FINISHED,
    });
    assert_eq!(report.completed, 1);
    // The second flip (0x0061_0000) is still pending behind the mode
    // change, so the wait remains open and progressing.
    assert_eq!(m.wait_verdict(), WaitVerdict::Progressing);
    let report = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x0061_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: finished_notifier_record(2),
    });
    assert_eq!(report.completed, 1);
    assert_eq!(m.wait_verdict(), WaitVerdict::NoWaitOpen);
}

#[test]
fn disarm_failed_only_wait_is_abandoned_on_reset() {
    let mut m = model();
    let mut tk = 1u64;
    let (_r, id) = flip(&mut m, &mut tk, 0x0070_0000);
    m.disarm();
    assert_eq!(m.flip_outcome(id), Some(FlipOutcome::FailedHonest));
    assert_eq!(m.failed_honest(), 1);
    // A8: reset abandons the OS wait explicitly (terminal + counted),
    // instead of holding it open as a silent hang.
    assert_eq!(
        m.wait_verdict(),
        WaitVerdict::AbandonedOnReset { failed: 1 }
    );
    // Disarming again does not double-count the failure.
    m.disarm();
    assert_eq!(m.failed_honest(), 1);
    assert_eq!(
        m.wait_verdict(),
        WaitVerdict::AbandonedOnReset { failed: 1 }
    );
}

#[test]
fn scanline_accounting_frozen_until_tick_advances() {
    let mut m = model();
    let mut tk = 1u64;
    // Initial raster (0,false) equals the model's initial last_scanline,
    // so even the first query counts as frozen.
    for _ in 0..3 {
        m.step(DdiEvent::GetScanLine);
    }
    assert_eq!(m.scanline_queries(), 3);
    assert_eq!(m.scanline_frozen_ticks(), 3);
    assert_eq!(m.last_scanline(), (0, false));
    armed_running_enabled(&mut m);
    let (_r, _id) = flip(&mut m, &mut tk, 0x0080_0000);
    m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x0080_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: FINISHED,
    });
    m.step(DdiEvent::GetScanLine);
    assert_eq!(
        m.last_scanline(),
        (1, false),
        "one accepted retrace = tick 1"
    );
    assert_eq!(
        m.scanline_frozen_ticks(),
        3,
        "advanced raster is not frozen"
    );
    m.step(DdiEvent::GetScanLine);
    assert_eq!(m.scanline_frozen_ticks(), 4);
    // Software ticks never advance the raster.
    for _ in 0..5 {
        m.step(DdiEvent::SoftwareTimerTick);
    }
    m.step(DdiEvent::GetScanLine);
    assert_eq!(m.last_scanline(), (1, false));
    assert_eq!(m.scanline_frozen_ticks(), 5);
    assert_eq!(m.scanline_queries(), 6);
}

#[test]
fn finished_notifier_record_sweep() {
    use super::super::evo_notifier::{decode_notifier, NotifierStatus};
    // finished_notifier_record: header = 2<<30 | present_count (bits
    // 7:0), reserved word 0, timestamp halves 0x89ab_cdef/0x0000_0002.
    // Field/immediate bits are NOT set by the record builder.
    for count in 0u32..=255 {
        let rec = finished_notifier_record(count as u8);
        assert_eq!(rec.len(), NOTIFIER_DWORDS);
        assert_eq!(rec[0], 0x8000_0000 | count);
        assert_eq!(rec[1], 0);
        assert_eq!(rec[2], 0x89ab_cdef);
        assert_eq!(rec[3], 0x0000_0002);
        for class in [
            NotifierClass::C67dCore,
            NotifierClass::C67eWindow,
            NotifierClass::Ca7dCore,
            NotifierClass::Ca7eWindow,
        ] {
            let st = decode_notifier(class, &rec).unwrap();
            assert_eq!(st.status, NotifierStatus::Finished, "count {count}");
            assert_eq!(st.present_count, count as u8);
            assert!(!st.field);
            assert!(!st.immediate_flip);
            assert_eq!(st.timestamp, Some(0x0000_0002_89ab_cdef));
        }
    }
}

#[test]
fn duplicate_token_aliasing_is_counted_exactly() {
    // M5 promises unique allocator tokens; a duplicated token is
    // malformed input. The model must stay total and count each
    // retire op once (matching is by present_id AND address).
    let mut m = model();
    armed_running_enabled(&mut m);
    let ev = |address: u64| DdiEvent::SetVidPnSourceAddress {
        source: VIDPN_SOURCE_ID,
        segment: 1,
        address,
        pitch_bytes: 7680,
        mode_change: false,
        flip_immediate: false,
        flip_token: 42,
        format: PresentFormat::B8G8R8A8,
    };
    assert_eq!(m.step(ev(0x0090_0000)).error, None);
    assert_eq!(m.step(ev(0x0091_0000)).error, None);
    let tracked = m.flips();
    assert_eq!(tracked[0].unwrap().present_id, 42);
    assert_eq!(tracked[1].unwrap().present_id, 42);
    for (i, addr) in [0x0090_0000u64, 0x0091_0000].iter().enumerate() {
        let r = m.step(DdiEvent::HardwareVblank {
            head: 0,
            hw_address: *addr,
            notifier_class: NotifierClass::Ca7eWindow,
            // Advancing counts (A1 binding).
            notifier_words: finished_notifier_record((i + 1) as u8),
        });
        assert_eq!(r.completed, 1, "one retire per vblank addr={addr:#x}");
    }
    assert_eq!(m.completions_notified(), 2);
    assert_eq!(m.flip_outcome(42), Some(FlipOutcome::CompletedNotified));
    assert!(m
        .flips()
        .iter()
        .flatten()
        .all(|f| f.state == FlipState::CompletedNotified));
}

#[test]
fn encode_state_truncation_prefix_property() {
    let mut m = model();
    let mut tk = 1u64;
    armed_running_enabled(&mut m);
    let (_r, _a) = flip(&mut m, &mut tk, 0x00a0_0000);
    let (_r, _b) = flip(&mut m, &mut tk, 0x00a1_0000);
    m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x00a0_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: FINISHED,
    });
    m.step(DdiEvent::SoftwareTimerTick);
    m.step(DdiEvent::GetScanLine);
    m.step(DdiEvent::TdrTick { elapsed_ms: 42 });
    let mut full = [0u8; 512];
    let full_len = m.encode_state(&mut full);
    assert!(full_len >= 68);
    for len in 0..=(full_len + 16) {
        let mut out = [0xaau8; 600];
        let n = m.encode_state(&mut out[..len]);
        let want_n = core::cmp::min(full_len, (len / 4) * 4);
        assert_eq!(n, want_n, "len {len}");
        assert_eq!(&out[..n], &full[..n], "prefix property len {len}");
        assert!(
            out[n..len].iter().all(|&b| b == 0xaa),
            "bytes past returned pos must be untouched (len {len})"
        );
    }
}

#[test]
fn successful_eviction_only_completed_slots() {
    // Normal eviction path: a full table evicts the oldest
    // CompletedNotified slot (compacting FIFO order); the evicted
    // completion remains counted.
    let mut m = model();
    armed_running_enabled(&mut m);
    let mut tk = 1u64;
    let mut addr = 0x00b0_0000u64;
    let mut ids = [(0u64, 0u64); 3];
    for slot in ids.iter_mut() {
        let (_r, id) = flip(&mut m, &mut tk, addr);
        *slot = (id, addr);
        addr += 0x10000;
    }
    // Complete the head flip; queue a fourth to fill all slots.
    m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: ids[0].1,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: FINISHED,
    });
    let (_r, id4) = flip(&mut m, &mut tk, addr);
    addr += 0x10000;
    assert_eq!(
        m.flip_outcome(ids[0].0),
        Some(FlipOutcome::CompletedNotified)
    );
    // Complete the second; queue a fifth -> evicts the first completed.
    m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: ids[1].1,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: finished_notifier_record(2),
    });
    let (_r, id5) = flip(&mut m, &mut tk, addr);
    assert_eq!(m.flip_outcome(ids[0].0), None, "oldest completed evicted");
    assert_eq!(
        m.flip_outcome(ids[1].0),
        Some(FlipOutcome::CompletedNotified)
    );
    assert_eq!(
        m.completions_notified(),
        2,
        "evicted completion stays counted"
    );
    let mut slot_ids = [0u64; 4];
    for (i, f) in m.flips().iter().flatten().enumerate() {
        slot_ids[i] = f.present_id;
    }
    assert_eq!(
        slot_ids,
        [ids[1].0, ids[2].0, id4, id5],
        "FIFO order preserved"
    );
    assert_eq!(m.flip_outcome(ids[2].0), Some(FlipOutcome::Completable));
    assert_eq!(m.flip_outcome(id4), Some(FlipOutcome::Completable));
}

#[test]
fn push_flip_without_completed_slot_eviction_reproducer() {
    // C-23 reproducer (fix: typed back-pressure refusal). With
    // interrupts disabled, two latched-awaiting flips + two pending
    // fill all 4 slots with NO terminal entry. The next program must
    // be REFUSED with `TrackerFull` before the chain queues anything
    // — never accepted by silently evicting slot 0 (the old bug left
    // `flip_outcome(A) == None` with no completion counted).
    let mut m = model();
    m.arm_head(0);
    m.set_head_running(0, true);
    // vsync reporting stays DISABLED (default): latches retire to
    // LatchedAwaitingNotify, never CompletedNotified.
    let mut tk = 1u64;
    let (_r, a) = flip(&mut m, &mut tk, 0x00c0_0000);
    let (_r, b) = flip(&mut m, &mut tk, 0x00c1_0000);
    let proven = |addr: u64, count: u8| DdiEvent::HardwareVblank {
        head: 0,
        hw_address: addr,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: finished_notifier_record(count),
    };
    let r = m.step(proven(0x00c0_0000, 1));
    assert_eq!((r.latched, r.completed), (1, 0));
    assert_eq!(m.flip_outcome(a), Some(FlipOutcome::LatchedAwaitingNotify));
    let (_r, c) = flip(&mut m, &mut tk, 0x00c2_0000);
    let (_r, d) = flip(&mut m, &mut tk, 0x00c3_0000);
    // Slots: [A latched, B pending, C pending, D pending]; presenter
    // queue holds B,C,D. Latch B (latched-only), freeing a presenter
    // slot so the chain WOULD accept the next flip.
    let r = m.step(proven(0x00c1_0000, 2));
    assert_eq!((r.latched, r.completed), (1, 0));
    // The fix: E is refused with typed back-pressure even though the
    // presenter has room — the tracker cannot hold it.
    let (report_e, e) = flip(&mut m, &mut tk, 0x00c4_0000);
    assert_eq!(report_e.error, Some(FlipModelError::TrackerFull));
    assert_eq!(m.last_error(), Some(FlipModelError::TrackerFull));
    assert_eq!(m.tracker_full_refusals(), 1);
    // Nothing tracked was lost; the refused id was never stored.
    assert_eq!(m.flip_outcome(a), Some(FlipOutcome::LatchedAwaitingNotify));
    assert_eq!(m.flip_outcome(b), Some(FlipOutcome::LatchedAwaitingNotify));
    assert_eq!(
        m.flip_outcome(c),
        Some(FlipOutcome::Held(HeldReason::InterruptsDisabled))
    );
    assert_eq!(
        m.flip_outcome(d),
        Some(FlipOutcome::Held(HeldReason::InterruptsDisabled))
    );
    assert_eq!(m.flip_outcome(e), None, "refused flip is untracked");
    assert_eq!(m.flips().iter().flatten().count(), 4);
    // No chain divergence: the refused flip never reached the
    // presenter — re-enable and latch C, and exactly C completes.
    m.step(DdiEvent::ControlInterrupt {
        source: VIDPN_SOURCE_ID,
        enable: true,
    });
    let r = m.step(proven(0x00c2_0000, 3));
    assert_eq!((r.latched, r.completed), (0, 1));
    assert_eq!(m.flip_outcome(c), Some(FlipOutcome::CompletedNotified));
    assert_eq!(m.flip_outcome(e), None);
}

#[test]
fn tracker_full_all_latched() {
    // All 4 slots LatchedAwaitingNotify (reporting disabled throughout):
    // the 5th program refuses; every latched flip stays tracked.
    let mut m = model();
    m.arm_head(0);
    m.set_head_running(0, true);
    let mut tk = 1u64;
    let mut ids = [0u64; 4];
    for (i, id) in ids.iter_mut().enumerate() {
        let addr = 0x00d0_0000 + 0x1_0000 * i as u64;
        let (report, token) = flip(&mut m, &mut tk, addr);
        assert_eq!(report.error, None);
        *id = token;
        let r = m.step(DdiEvent::HardwareVblank {
            head: 0,
            hw_address: addr,
            notifier_class: NotifierClass::Ca7eWindow,
            // Advancing counts (A1 binding).
            notifier_words: finished_notifier_record((i + 1) as u8),
        });
        assert_eq!((r.latched, r.completed), (1, 0));
    }
    for id in ids {
        assert_eq!(m.flip_outcome(id), Some(FlipOutcome::LatchedAwaitingNotify));
    }
    let (report, refused) = flip(&mut m, &mut tk, 0x00d4_0000);
    assert_eq!(report.error, Some(FlipModelError::TrackerFull));
    assert_eq!(m.tracker_full_refusals(), 1);
    assert_eq!(m.flip_outcome(refused), None);
    for id in ids {
        assert_eq!(
            m.flip_outcome(id),
            Some(FlipOutcome::LatchedAwaitingNotify),
            "no latched flip lost to back-pressure"
        );
    }
}

#[test]
fn tracker_full_mixed_with_terminal_recycles() {
    // Full table WITH a terminal entry: the next program is accepted
    // and evicts only the terminal slot (counted outcome preserved).
    let mut m = model();
    armed_running_enabled(&mut m);
    let mut tk = 1u64;
    let (_r, a) = flip(&mut m, &mut tk, 0x00e0_0000);
    let r = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x00e0_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: FINISHED,
    });
    assert_eq!((r.latched, r.completed), (0, 1));
    let (_r, b) = flip(&mut m, &mut tk, 0x00e1_0000);
    let (_r, c) = flip(&mut m, &mut tk, 0x00e2_0000);
    let (_r, d) = flip(&mut m, &mut tk, 0x00e3_0000);
    // Latch B too (completes; frees a presenter slot): slots are now
    // [A completed, B completed, C/D pending]. Fresh count (A1 binding).
    let r = m.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: 0x00e1_0000,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: finished_notifier_record(2),
    });
    assert_eq!((r.latched, r.completed), (0, 1));
    // E is accepted, recycling only the OLDEST terminal slot (A); both
    // completions stay counted and B's history survives.
    let (report, e) = flip(&mut m, &mut tk, 0x00e4_0000);
    assert_eq!(report.error, None);
    assert_eq!(m.tracker_full_refusals(), 0);
    assert_eq!(m.flip_outcome(a), None, "oldest terminal slot recycled");
    assert_eq!(m.completions_notified(), 2, "outcomes stayed counted");
    assert_eq!(
        m.flip_outcome(b),
        Some(FlipOutcome::CompletedNotified),
        "newer terminal history survives"
    );
    assert_eq!(m.flip_outcome(c), Some(FlipOutcome::Completable));
    assert_eq!(m.flip_outcome(d), Some(FlipOutcome::Completable));
    assert_eq!(m.flip_outcome(e), Some(FlipOutcome::Completable));
}

#[test]
fn tracker_full_failed_honest_recycles_no_deadlock() {
    // Disarm turns pending flips FailedHonest (terminal + counted);
    // re-armed programs recycle those slots instead of refusing
    // forever — no post-disarm deadlock.
    let mut m = model();
    armed_running_enabled(&mut m);
    let mut tk = 1u64;
    let proven = |addr: u64, count: u8| DdiEvent::HardwareVblank {
        head: 0,
        hw_address: addr,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: finished_notifier_record(count),
    };
    // Fill: A completes, B/C/D stay pending (presenter depth is 3).
    let (_r, a) = flip(&mut m, &mut tk, 0x00f0_0000);
    let r = m.step(proven(0x00f0_0000, 1));
    assert_eq!((r.latched, r.completed), (0, 1));
    let (_r, b) = flip(&mut m, &mut tk, 0x00f1_0000);
    let (_r, c) = flip(&mut m, &mut tk, 0x00f2_0000);
    let (_r, d) = flip(&mut m, &mut tk, 0x00f3_0000);
    // Disarm: B/C/D fail honestly (A already completed).
    m.disarm();
    assert_eq!(m.failed_honest(), 3);
    assert_eq!(m.flip_outcome(a), Some(FlipOutcome::CompletedNotified));
    // Re-arm. The chain keeps its stale presenter queue across
    // disarm, so latch B/C/D out first (their model slots are
    // FailedHonest, so the model ignores the retirements).
    m.arm_head(0);
    m.set_head_running(0, true);
    m.step(DdiEvent::ControlInterrupt {
        source: VIDPN_SOURCE_ID,
        enable: true,
    });
    for (i, addr) in [0x00f1_0000, 0x00f2_0000, 0x00f3_0000].iter().enumerate() {
        // Advancing counts (A1 binding); A already consumed count 1.
        let r = m.step(proven(*addr, (i + 2) as u8));
        assert_eq!((r.latched, r.completed), (0, 0));
    }
    assert_eq!(m.flip_outcome(b), Some(FlipOutcome::FailedHonest));
    // E recycles the oldest terminal slot (A, completed); F recycles
    // a FailedHonest slot — terminal recycling, no deadlock, and the
    // failure count is preserved.
    let (report, e) = flip(&mut m, &mut tk, 0x00f4_0000);
    assert_eq!(report.error, None);
    let (report, f) = flip(&mut m, &mut tk, 0x00f5_0000);
    assert_eq!(report.error, None);
    assert_eq!(m.tracker_full_refusals(), 0);
    assert_eq!(m.failed_honest(), 3, "failures stayed counted");
    assert_eq!(m.flip_outcome(a), None, "oldest terminal recycled");
    assert_eq!(m.flip_outcome(b), None, "failed slot recycled");
    assert_eq!(m.flip_outcome(c), Some(FlipOutcome::FailedHonest));
    assert_eq!(m.flip_outcome(d), Some(FlipOutcome::FailedHonest));
    assert_eq!(m.flip_outcome(e), Some(FlipOutcome::Completable));
    assert_eq!(m.flip_outcome(f), Some(FlipOutcome::Completable));
}

fn vblank_with_count(addr: u64, count: u8) -> DdiEvent {
    DdiEvent::HardwareVblank {
        head: 0,
        hw_address: addr,
        notifier_class: NotifierClass::Ca7eWindow,
        notifier_words: finished_notifier_record(count),
    }
}

#[test]
fn stale_replay_sheds_counted_without_chain_advance() {
    // G5-7 A1: the exact replay that used to complete flip 2 now sheds
    // before the chain (counters frozen there), counted, flips intact.
    let mut m = model();
    armed_running_enabled(&mut m);
    let mut tk = 1u64;
    let (_r, a) = flip(&mut m, &mut tk, 0x0100_0000);
    let r = m.step(vblank_with_count(0x0100_0000, 1));
    assert_eq!((r.notified, r.completed), (1, 1));
    assert_eq!(m.flip_outcome(a), Some(FlipOutcome::CompletedNotified));
    let (_r, b) = flip(&mut m, &mut tk, 0x0101_0000);
    let vblank_before = m.chain().vblank();
    let r = m.step(vblank_with_count(0x0101_0000, 1));
    assert_eq!(r, StepReport::NONE);
    assert_eq!(m.hw_vblank_shed(), 1);
    assert_eq!(m.stale_proof_shed(), 1);
    assert_eq!(m.chain().vblank(), vblank_before, "chain untouched");
    assert_eq!(m.flip_outcome(b), Some(FlipOutcome::Completable));
    // A fresh count completes normally: the gate blocks replays, not
    // genuine proofs.
    let r = m.step(vblank_with_count(0x0101_0000, 2));
    assert_eq!((r.notified, r.completed), (1, 1));
    assert_eq!(m.flip_outcome(b), Some(FlipOutcome::CompletedNotified));
}

#[test]
fn older_count_sheds_first_proof_accepts_any_count() {
    // First proof ever: any count validates (tracker starts empty).
    // Afterwards, an older count sheds even with a matching address.
    let mut m = model();
    armed_running_enabled(&mut m);
    let mut tk = 1u64;
    let (_r, a) = flip(&mut m, &mut tk, 0x0110_0000);
    let r = m.step(vblank_with_count(0x0110_0000, 5));
    assert_eq!(r.completed, 1);
    assert_eq!(m.flip_outcome(a), Some(FlipOutcome::CompletedNotified));
    let (_r, b) = flip(&mut m, &mut tk, 0x0111_0000);
    let r = m.step(vblank_with_count(0x0111_0000, 3));
    assert_eq!(r, StepReport::NONE, "older count must shed");
    assert_eq!(m.stale_proof_shed(), 1);
    assert_eq!(m.flip_outcome(b), Some(FlipOutcome::Completable));
    let r = m.step(vblank_with_count(0x0111_0000, 6));
    assert_eq!(r.completed, 1);
}

#[test]
fn present_count_wrap_around_accepts() {
    // u8 serial wrap (RFC-1982, fence_tracker idiom): 255 -> 0 is a
    // forward step of 1, accepted; the pre-wrap count stays stale.
    let mut m = model();
    armed_running_enabled(&mut m);
    let mut tk = 1u64;
    let (_r, a) = flip(&mut m, &mut tk, 0x0120_0000);
    let r = m.step(vblank_with_count(0x0120_0000, 255));
    assert_eq!(r.completed, 1);
    assert_eq!(m.flip_outcome(a), Some(FlipOutcome::CompletedNotified));
    let (_r, b) = flip(&mut m, &mut tk, 0x0121_0000);
    let r = m.step(vblank_with_count(0x0121_0000, 0));
    assert_eq!(r.completed, 1, "wrap step accepted");
    assert_eq!(m.flip_outcome(b), Some(FlipOutcome::CompletedNotified));
    let (_r, c) = flip(&mut m, &mut tk, 0x0122_0000);
    let r = m.step(vblank_with_count(0x0122_0000, 255));
    assert_eq!(r, StepReport::NONE, "pre-wrap count is stale now");
    assert_eq!(m.stale_proof_shed(), 1);
    assert_eq!(m.flip_outcome(c), Some(FlipOutcome::Completable));
}

#[test]
fn chain_sheds_advance_observed_tracker_no_false_stale() {
    // Genuine counts the chain sheds for other reasons (address) still
    // advance the OBSERVED tracker: otherwise a >127-count shed gap
    // would make the next genuine proof look "older" (false stale). The
    // accepted baseline does not advance on a shed (R2), so the shed
    // record itself remains retryable.
    let mut m = model();
    armed_running_enabled(&mut m);
    let mut tk = 1u64;
    let (_r, a) = flip(&mut m, &mut tk, 0x0130_0000);
    let r = m.step(vblank_with_count(0x0130_0000, 10));
    assert_eq!(r.completed, 1);
    assert_eq!(m.flip_outcome(a), Some(FlipOutcome::CompletedNotified));
    let (_r, b) = flip(&mut m, &mut tk, 0x0131_0000);
    // 130 mismatched sheds observe 11..=140, none accepted.
    for count in 11u8..=140 {
        let r = m.step(vblank_with_count(0x09ee_0000, count));
        assert_eq!(r, StepReport::NONE);
    }
    assert_eq!(m.stale_proof_shed(), 0, "fresh counts, chain-shed");
    assert_eq!(m.hw_vblank_shed(), 130);
    // Genuine proof past the gap is fresh (delta 1 from observed 140).
    let r = m.step(vblank_with_count(0x0131_0000, 141));
    assert_eq!(r.completed, 1);
    assert_eq!(m.flip_outcome(b), Some(FlipOutcome::CompletedNotified));
}

#[test]
fn shed_retry_same_record_completes_r2() {
    // G5-7 R2: an address-mismatch shed observes count 2 but must not
    // accept it; retrying the same region at the right address completes.
    let mut m = model();
    armed_running_enabled(&mut m);
    let mut tk = 1u64;
    let (_r, a) = flip(&mut m, &mut tk, 0x0140_0000);
    let r = m.step(vblank_with_count(0x0141_0000, 2));
    assert_eq!(r, StepReport::NONE);
    assert_eq!(m.last_shed(), Some(ChainError::AddressMismatch));
    assert_eq!(m.stale_proof_shed(), 0, "shed was not stale");
    let r = m.step(vblank_with_count(0x0140_0000, 2));
    assert_eq!(r.completed, 1, "the shed record retry must complete");
    assert_eq!(m.flip_outcome(a), Some(FlipOutcome::CompletedNotified));
}

#[test]
fn two_queued_flips_with_a_shed_retry_head_first_r4() {
    // G5-7 R4 kernel-interleave analogue: two queued flips (A head,
    // B behind). A wrong-address shed observes the count but accepts
    // nothing; retrying the same record at the head completes A only,
    // then a newer count completes B. No flip completes out of order.
    let mut m = model();
    armed_running_enabled(&mut m);
    let mut tk = 1u64;
    let (_r, a) = flip(&mut m, &mut tk, 0x0160_0000);
    let (_r, b) = flip(&mut m, &mut tk, 0x0161_0000);
    let r = m.step(vblank_with_count(0x9999_0000, 3));
    assert_eq!(r, StepReport::NONE);
    assert_eq!(m.last_shed(), Some(ChainError::AddressMismatch));
    let r = m.step(vblank_with_count(0x0160_0000, 3));
    assert_eq!(r.completed, 1, "retry proves the head");
    assert_eq!(m.flip_outcome(a), Some(FlipOutcome::CompletedNotified));
    assert_eq!(m.flip_outcome(b), Some(FlipOutcome::Completable));
    let r = m.step(vblank_with_count(0x0161_0000, 4));
    assert_eq!(r.completed, 1, "B completes on the next record");
    assert_eq!(m.flip_outcome(b), Some(FlipOutcome::CompletedNotified));
}

#[test]
fn notifier_rearm_resets_the_model_epoch_r1() {
    // G5-7 R1: the S1b re-arm may reset PRESENT_COUNT; the model epoch
    // reset lets the first post-rearm record (count 0) prove. Without
    // it, 0 vs observed 7 would stale-shed and the flip would wait.
    let mut m = model();
    armed_running_enabled(&mut m);
    let mut tk = 1u64;
    let (_r, a) = flip(&mut m, &mut tk, 0x0150_0000);
    let r = m.step(vblank_with_count(0x0150_0000, 7));
    assert_eq!(r.completed, 1);
    assert_eq!(m.flip_outcome(a), Some(FlipOutcome::CompletedNotified));
    let (_r, b) = flip(&mut m, &mut tk, 0x0151_0000);
    m.note_notifier_rearmed();
    let r = m.step(vblank_with_count(0x0151_0000, 0));
    assert_eq!(r.completed, 1, "post-rearm count 0 proves");
    assert_eq!(m.flip_outcome(b), Some(FlipOutcome::CompletedNotified));
    // Same-count retry after a second re-arm pins the ACCEPTED baseline
    // reset: a partial reset that clears only the observed tracker
    // would stale-shed this as a replay of the accepted count.
    let (_r, c) = flip(&mut m, &mut tk, 0x0152_0000);
    m.note_notifier_rearmed();
    let r = m.step(vblank_with_count(0x0152_0000, 0));
    assert_eq!(r.completed, 1, "same-count re-arm retry proves");
    assert_eq!(m.flip_outcome(c), Some(FlipOutcome::CompletedNotified));
}
