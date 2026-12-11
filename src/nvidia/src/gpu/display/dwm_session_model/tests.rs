//! Offline unit tests for `dwm_session_model` (evidence `[V]`).
use super::*;

#[test]
fn healthy_session_progresses() {
    let rep = run_session(&SessionInputs::healthy());
    assert!(rep.progress());
    assert_eq!(rep.frames_completed, 3);
    assert_eq!(rep.flips_latched, 3);
    assert_eq!(rep.dma_events, 1);
    assert_eq!(rep.vblank_events, 1);
    assert!(rep.submissions_allowed);
}

#[test]
fn guest_evidence_hangs_silently_at_flip_vblank() {
    let rep = run_session(&SessionInputs::guest_evidence());
    assert_eq!(
        rep.outcome,
        SessionOutcome::SilentHang {
            wait: WaitKind::FlipVblank
        }
    );
    assert_eq!(rep.first_stalled, Some(WaitKind::FlipVblank));
    // DMA passed (no TDR), flip never latched, no frames completed.
    assert_eq!(rep.frames_completed, 0);
    assert_eq!(rep.flips_latched, 0);
    assert_eq!(rep.vsync_ticks, 0);
    assert_eq!(rep.fence_query_value, 0);
    let dma_row = rep.rows[0].unwrap();
    assert_eq!(dma_row.wait, WaitKind::DmaCompletion);
    assert_eq!(dma_row.outcome, WaitOutcomeKind::Passed);
}

#[test]
fn minimal_fixes_for_guest_evidence() {
    let (mask, rep) = minimal_fixes(&SessionInputs::guest_evidence());
    // VsyncDelivery + ScanoutProgrammed + FenceQuery, in stall order.
    // MonitoredFence is not needed (hw-queue present not used).
    let want = (1u32 << Fix::VsyncDelivery.code())
        | (1u32 << Fix::FenceQuery.code())
        | (1u32 << Fix::ScanoutProgrammed.code());
    assert_eq!(mask, want);
    assert!(rep.progress());
    assert_eq!(rep.frames_completed, 3);
}

#[test]
fn ranked_causes_first_fix_moves_stall() {
    let rows = ranked_causes();
    // Fixing vsync alone moves the stall to scanout programming.
    assert_eq!(rows[0].0, Fix::VsyncDelivery);
    assert_eq!(rows[0].1, Some(WaitKind::SourceVisibility));
    assert!(!rows[0].2);
    // Fixing scanout alone does not move the vsync stall.
    assert_eq!(rows[1].1, Some(WaitKind::FlipVblank));
    // Fixing the fence alone does not move the vsync stall.
    assert_eq!(rows[2].1, Some(WaitKind::FlipVblank));
    // Monitored-fence fix is inert on the legacy present path.
    assert_eq!(rows[3].1, Some(WaitKind::FlipVblank));
}

#[test]
fn dma_missing_is_tdr_not_silent_hang() {
    let mut inp = SessionInputs::healthy();
    inp.notif_mask &= !NOTIF_DMA_COMPLETED;
    inp.submit_completes_immediately = false;
    let rep = run_session(&inp);
    assert_eq!(
        rep.outcome,
        SessionOutcome::Tdr {
            wait: WaitKind::DmaCompletion,
            after_ms: TDR_DELAY_MS
        }
    );
}

#[test]
fn control_interrupt3_never_starts_timer() {
    let mut inp = SessionInputs::healthy();
    inp.enable_path = EnablePath::ControlInterrupt3;
    assert!(!inp.vsync_timer_runs());
    assert!(!inp.vsync_effective());
    let rep = run_session(&inp);
    assert_eq!(rep.first_stalled, Some(WaitKind::FlipVblank));
    assert!(matches!(rep.outcome, SessionOutcome::SilentHang { .. }));
}

#[test]
fn hw_queue_without_monitored_fence_is_tdr() {
    let mut inp = SessionInputs::healthy();
    inp.hw_queue_present_used = true;
    inp.notif_mask &= !NOTIF_MONITORED_FENCE;
    let rep = run_session(&inp);
    assert_eq!(
        rep.outcome,
        SessionOutcome::Tdr {
            wait: WaitKind::HwQueueMonitoredFence,
            after_ms: TDR_DELAY_MS
        }
    );
}

#[test]
fn visibility_without_scanout_hangs_silently() {
    let mut inp = SessionInputs::healthy();
    inp.scanout_programmed = false;
    inp.source_ever_visible = true;
    // Without a programmed address the flip cannot queue, so the stall
    // surfaces at the flip latch; with vsync fixed the visibility gate
    // still requires the address (blink rule).
    let rep = run_session(&inp);
    assert_eq!(
        rep.outcome,
        SessionOutcome::SilentHang {
            wait: WaitKind::SourceVisibility
        }
    );
}

#[test]
fn determinism_two_runs_identical() {
    let a = run_session(&SessionInputs::guest_evidence());
    let b = run_session(&SessionInputs::guest_evidence());
    assert_eq!(a, b);
}
