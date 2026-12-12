//! Offline unit tests for `gate6_rehearsal` (evidence `[V]`).
use super::*;
use crate::gpu::display::flip_chain_model::FlipTiming;
use crate::gpu::vidmm_model::{SegmentConfig, SegmentKind};

struct FakePlatform {
    channels: u32,
    mapped: bool,
}

impl RehearsalPlatform for FakePlatform {
    fn map_surface(&mut self, _va: u64, _pa: u64, _size: u64) -> Result<(), PlatformError> {
        self.mapped = true;
        Ok(())
    }
    fn unmap_surface(&mut self, _va: u64, _size: u64) -> Result<(), PlatformError> {
        self.mapped = false;
        Ok(())
    }
    fn register_channel(&mut self) -> Result<(), PlatformError> {
        self.channels += 1;
        Ok(())
    }
    fn unregister_channel(&mut self) -> Result<(), PlatformError> {
        self.channels = self.channels.saturating_sub(1);
        Ok(())
    }
    fn channels_live(&self) -> u32 {
        self.channels
    }
}

fn segments() -> [SegmentConfig; 3] {
    [
        SegmentConfig {
            kind: SegmentKind::Vram,
            base_pa: 0x10_0000,
            size_bytes: 16 * 1024 * 1024,
            page_size_bytes: 4096,
        },
        SegmentConfig {
            kind: SegmentKind::CpuVisibleAperture,
            base_pa: 0x1000_0000,
            size_bytes: 16 * 4096,
            page_size_bytes: 4096,
        },
        SegmentConfig {
            kind: SegmentKind::SystemMemory,
            base_pa: 0x2000_0000,
            size_bytes: 16 * 1024 * 1024,
            page_size_bytes: 4096,
        },
    ]
}

fn timing_1080p60() -> FlipTiming {
    FlipTiming {
        active_width: 1920,
        active_height: 1080,
        htotal: 2200,
        vtotal: 1125,
        vactive: 1080,
        pixel_clock_khz: 148_500,
    }
}

fn adapter() -> FlipChainAdapter {
    FlipChainAdapter::new(0, 2, timing_1080p60(), 0xbeef_0001).unwrap()
}

fn boot() -> Gate6Rehearsal<FakePlatform, FlipChainAdapter> {
    Gate6Rehearsal::boot(
        FakePlatform {
            channels: 0,
            mapped: false,
        },
        adapter(),
        segments(),
        0x1_0000_0000,
        0x1_0000_0000,
        7680,
        1920,
        1080,
        8294400,
    )
    .unwrap()
}

#[test]
fn happy_flips_complete_exactly_once_each() {
    let mut r = boot();
    let rep = r.run_script(&[
        ScriptStep::Present { token: 1 },
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::Present { token: 2 },
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::Vblank,
        ScriptStep::Teardown,
    ]);
    assert_eq!(rep.outcome, RehearsalOutcome::Complete);
    assert_eq!(rep.flips_submitted, 2);
    assert_eq!(rep.flips_completed, 2); // idle vblank completes nothing twice
    assert_eq!(rep.notify_ops, 3); // one per vblank while enabled
    assert_eq!(rep.vblank_ticks, 3);
    assert_eq!(rep.virtual_time_us, 3 * VBLANK_PERIOD_US);
    assert_eq!(rep.outstanding_token, None);
    assert_eq!(rep.programmed_dwords, 20); // G6-2 window flip stream words
    assert!(!rep.backing_held);
    assert_eq!(rep.channels_live_end, 0);
    assert!(!rep.vram_alloc_live_end);
}

#[test]
fn no_vblank_reproduces_hang_then_vblank_recovers() {
    let mut r = boot();
    let rep = r.run_script(&[ScriptStep::Present { token: 7 }, ScriptStep::WaitToken]);
    assert_eq!(rep.outcome, RehearsalOutcome::Hang { token: 1 }); // chain token 1
    assert_eq!(rep.outstanding_token, Some(1));
    assert_eq!(rep.flips_completed, 0);
    assert!(rep.backing_held);
    let rep2 = r.run_script(&[
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::Teardown,
    ]);
    assert_eq!(rep2.outcome, RehearsalOutcome::Complete);
    assert_eq!(rep2.flips_completed, 1);
    assert!(!rep2.backing_held);
}

#[test]
fn isr_latch_vblank_completes_and_stale_snapshot_rejected() {
    let mut r = boot();
    // Wrong-head ISR latch: rejected, token stays blocked (no completion).
    let rep = r.run_script(&[
        ScriptStep::Present { token: 1 },
        ScriptStep::VblankFromIsr { head: 1 },
        ScriptStep::WaitToken,
    ]);
    assert_eq!(rep.outcome, RehearsalOutcome::Hang { token: 1 });
    assert_eq!(rep.flips_completed, 0);
    assert!(rep.invalid_events >= 1);
    // Correct-head latch unblocks within the same frame.
    let rep2 = r.run_script(&[
        ScriptStep::VblankFromIsr { head: 0 },
        ScriptStep::WaitToken,
        ScriptStep::Teardown,
    ]);
    assert_eq!(rep2.outcome, RehearsalOutcome::Complete);
    assert_eq!(rep2.flips_completed, 1);
    assert_eq!(rep2.notify_ops, 1);
}

#[test]
fn disable_withholds_vblank_enable_restores() {
    let mut r = boot();
    let rep = r.run_script(&[
        ScriptStep::Present { token: 1 },
        ScriptStep::Disable,
        ScriptStep::Vblank,
        ScriptStep::Enable,
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::Teardown,
    ]);
    assert_eq!(rep.outcome, RehearsalOutcome::Complete);
    assert_eq!(rep.flips_completed, 1);
    assert_eq!(rep.notify_ops, 1); // only the post-enable retrace notifies
}

#[test]
fn mode_change_mid_stream_requires_no_outstanding_flip() {
    let t720 = FlipTiming {
        active_width: 1280,
        active_height: 720,
        htotal: 1650,
        vtotal: 750,
        vactive: 720,
        pixel_clock_khz: 74_250,
    };
    let mut r = boot();
    let rep = r.run_script(&[
        ScriptStep::Present { token: 1 },
        ScriptStep::ModeChange { timing: t720 },
        ScriptStep::Teardown,
    ]);
    assert!(matches!(rep.outcome, RehearsalOutcome::Failed { .. }));
    let mut r = boot();
    let rep = r.run_script(&[
        ScriptStep::Present { token: 1 },
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::ModeChange { timing: t720 },
        ScriptStep::Present { token: 2 },
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::Teardown,
    ]);
    assert_eq!(rep.outcome, RehearsalOutcome::Complete);
    assert_eq!(rep.flips_completed, 2);
}

#[test]
fn stop_and_tdr_mid_flip_with_pending_cursor_roll_back_clean() {
    for step in [ScriptStep::Stop, ScriptStep::Tdr] {
        let mut r = boot();
        let rep = r.run_script(&[
            ScriptStep::Present { token: 9 },
            ScriptStep::CursorMove { x: 100, y: 50 },
            step,
        ]);
        assert_eq!(rep.outcome, RehearsalOutcome::Failed { step });
        assert_eq!(
            rep.rollback_terminal,
            Some(Terminal::Clean),
            "step {step:?}"
        );
        assert!(rep.gate_deny_after, "step {step:?}");
        assert_eq!(
            rep.cursor_dropped, 1,
            "pending cursor must drop on {step:?}"
        );
        assert_eq!(rep.cursor_applied, 0);
        assert_eq!(rep.outstanding_token, None); // drained as cancelled
        assert_eq!(rep.flips_completed, 0); // cancelled != flipped
    }
}

#[test]
fn cursor_applies_at_next_vblank() {
    let mut r = boot();
    let rep = r.run_script(&[
        ScriptStep::CursorMove { x: 10, y: 10 },
        ScriptStep::Vblank,
        ScriptStep::Teardown,
    ]);
    assert_eq!(rep.cursor_applied, 1);
    assert_eq!(rep.cursor_dropped, 0);
}

#[test]
fn determinism_two_runs_identical() {
    let script = [
        ScriptStep::Present { token: 1 },
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::Teardown,
    ];
    let a = boot().run_script(&script);
    let b = boot().run_script(&script);
    assert_eq!(a, b);
}

#[test]
fn stop_is_terminal_restart_and_submit_refused() {
    let mut r = boot();
    let rep = r.run_script(&[
        ScriptStep::Present { token: 1 },
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::Present { token: 2 },
        ScriptStep::Stop,
    ]);
    assert_eq!(
        rep.outcome,
        RehearsalOutcome::Failed {
            step: ScriptStep::Stop
        }
    );
    assert_eq!(rep.flips_completed, 1);
    assert_eq!(rep.rollback_terminal, Some(Terminal::Clean));
    // Terminal: restart refused, further submits/vblanks refuse, and
    // the first-failure outcome stays Stop. Fresh chain required:
    // PowerCycleD3 (fresh chain at D0) is the recovery path.
    let rep2 = r.run_script(&[
        ScriptStep::RestartAfterTdr,
        ScriptStep::Present { token: 3 },
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
    ]);
    assert_eq!(rep2.flips_submitted, 2); // refused submit never counted
    assert_eq!(rep2.flips_completed, 1);
    let rep3 = r.run_script(&[
        ScriptStep::PowerCycleD3,
        ScriptStep::Present { token: 4 },
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::Teardown,
    ]);
    assert_eq!(rep3.outcome, RehearsalOutcome::Complete);
    assert_eq!(rep3.flips_completed, 2);
    assert!(!rep3.backing_held);
    assert_eq!(rep3.channels_live_end, 0);
}

#[test]
fn d3_power_cycle_mid_stream_recovers_with_fresh_chain() {
    let mut r = boot();
    let rep = r.run_script(&[
        ScriptStep::Present { token: 1 },
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::Present { token: 2 },
        ScriptStep::CursorMove { x: 3, y: 4 },
        ScriptStep::PowerCycleD3,
        ScriptStep::Present { token: 3 },
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::Teardown,
    ]);
    assert_eq!(rep.outcome, RehearsalOutcome::Complete);
    assert_eq!(rep.flips_submitted, 3);
    assert_eq!(rep.flips_completed, 2); // token 2 drained-cancelled at D3, not flipped
    assert_eq!(rep.cursor_dropped, 1);
    assert_eq!(rep.outstanding_token, None);
    assert_eq!(rep.channels_live_end, 0);
    assert!(!rep.backing_held);
}

#[test]
fn tdr_restart_recovers_same_chain() {
    let mut r = boot();
    let rep = r.run_script(&[
        ScriptStep::Present { token: 1 },
        ScriptStep::Tdr,
        ScriptStep::RestartAfterTdr,
        ScriptStep::Present { token: 2 },
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::Teardown,
    ]);
    assert_eq!(rep.flips_submitted, 2);
    assert_eq!(rep.flips_completed, 1); // only token 2 flipped
    assert_eq!(rep.rollback_terminal, Some(Terminal::Clean));
}

#[test]
fn stop_drain_is_terminal_fresh_chain_required() {
    // G5-5 hardening gate (75e564b): after DrainReason::Stop, further
    // drains and restart_after_tdr refuse WrongState; only a fresh
    // FlipChain::new (reset_fresh) re-arms. TDR drain stays restartable.
    use crate::gpu::display::flip_chain_model::{DrainReason, FlipChainError};
    let mut a = adapter();
    let backing = crate::gpu::display::scanout_backing::ScanoutBacking {
        alloc_id: 1,
        gpu_va: 0x1_0000_0000,
        pa: 0x10_0000,
        size_bytes: 8294400,
        pitch_bytes: 7680,
        format: PresentFormat::X8R8G8B8,
    };
    a.register_buffer(0, backing).unwrap();
    a.note_resident(0, true).unwrap();
    let token = a.submit_flip(0, 0x1_0000_0000, 7680).unwrap();
    assert_eq!(a.drain(100, DrainReason::Stop), Ok(0)); // notify ops; token cancelled
    assert_eq!(a.poll_completed(), Some((token, false)));
    // Terminal: second drain and TDR-restart both refuse.
    assert_eq!(
        a.drain(200, DrainReason::Stop),
        Err(FlipChainError::WrongState)
    );
    assert_eq!(
        a.drain(200, DrainReason::TdrReset),
        Err(FlipChainError::WrongState)
    );
    assert_eq!(a.restart_after_tdr(), Err(FlipChainError::WrongState));
    assert_eq!(
        a.submit_flip(0, 0x1_0000_0000, 7680),
        Err(FlipChainError::Stopped)
    );
    // Fresh chain re-arms (D3/D0 re-entry shape).
    a.reset_fresh().unwrap();
    a.register_buffer(0, backing).unwrap();
    a.note_resident(0, true).unwrap();
    let token2 = a.submit_flip(0, 0x1_0000_0000, 7680).unwrap();
    assert_eq!(a.on_hardware_vblank(300), Ok(1));
    assert_eq!(a.poll_completed(), Some((token2, true)));
}

#[test]
fn timestamps_convert_us_to_ns_at_adapter_edge() {
    // R-G61 M3 / H2-5 N1: driver time is microseconds, the chain is
    // nanoseconds. A completion stamped from a vblank injected at
    // ts_us=16_667 must read back exactly 16_667_000 ns — this fails
    // on the old direct passthrough (would read 16_667).
    assert_eq!(us_to_ns(16_667), 16_667_000);
    assert_eq!(us_to_ns(u64::MAX), u64::MAX); // saturating, never wraps
    let mut a = adapter();
    let backing = crate::gpu::display::scanout_backing::ScanoutBacking {
        alloc_id: 1,
        gpu_va: 0x1_0000_0000,
        pa: 0x10_0000,
        size_bytes: 8294400,
        pitch_bytes: 7680,
        format: PresentFormat::X8R8G8B8,
    };
    a.register_buffer(0, backing).unwrap();
    a.note_resident(0, true).unwrap();
    let token = a.submit_flip(0, 0x1_0000_0000, 7680).unwrap();
    assert_eq!(a.on_hardware_vblank(16_667), Ok(1));
    assert_eq!(a.last_completion_ts_ns(), 16_667_000);
    assert_eq!(a.poll_completed(), Some((token, true)));
    // Drain timestamps convert too (second frame drained at 33_334us).
    let backing1 = crate::gpu::display::scanout_backing::ScanoutBacking {
        alloc_id: 2,
        gpu_va: 0x1_0000_0000 + 8294400,
        pa: 0x10_0000 + 8294400,
        size_bytes: 8294400,
        pitch_bytes: 7680,
        format: PresentFormat::X8R8G8B8,
    };
    a.register_buffer(1, backing1).unwrap();
    a.note_resident(1, true).unwrap();
    let token2 = a.submit_flip(1, 0x1_0000_0000 + 8294400, 7680).unwrap();
    let _ = token2;
    assert!(a
        .drain(
            33_334,
            crate::gpu::display::flip_chain_model::DrainReason::Stop
        )
        .is_ok());
}
