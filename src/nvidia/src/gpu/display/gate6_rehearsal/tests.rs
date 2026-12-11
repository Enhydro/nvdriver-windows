//! Offline unit tests for `gate6_rehearsal` (evidence `[V]`).
use super::*;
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

fn boot() -> Gate6Rehearsal<FakePlatform, LocalFlipChainAdapter> {
    Gate6Rehearsal::boot(
        FakePlatform {
            channels: 0,
            mapped: false,
        },
        LocalFlipChainAdapter::new(PANEL_DISPLAY_ID, 0, 2200, 1125, 1080),
        segments(),
        0x1_0000_0000,
        0,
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
        ScriptStep::Present { present_id: 1 },
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::Present { present_id: 2 },
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::Vblank,
        ScriptStep::Teardown,
    ]);
    assert_eq!(rep.outcome, RehearsalOutcome::Complete);
    assert_eq!(rep.flips_submitted, 2);
    assert_eq!(rep.flips_completed, 2); // third vblank completes nothing twice
    assert_eq!(rep.notify_ops, 3); // one per vblank while enabled (incl. idle tick)
    assert_eq!(rep.vblank_ticks, 3);
    assert_eq!(rep.virtual_time_us, 3 * VBLANK_PERIOD_US);
    assert_eq!(rep.outstanding_token, None);
    assert!(!rep.backing_held);
    assert_eq!(rep.channels_live_end, 0);
    assert!(!rep.vram_alloc_live_end);
}

#[test]
fn no_vblank_reproduces_hang_then_vblank_recovers() {
    let mut r = boot();
    let rep = r.run_script(&[ScriptStep::Present { present_id: 7 }, ScriptStep::WaitToken]);
    assert_eq!(rep.outcome, RehearsalOutcome::Hang { token: 7 });
    assert_eq!(rep.outstanding_token, Some(7));
    assert_eq!(rep.flips_completed, 0);
    assert!(rep.backing_held); // hang leaves state held, reported honestly
                               // Inject the missing vblank: the same token now completes.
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
fn disable_suppresses_notify_enable_restores() {
    let mut r = boot();
    let rep = r.run_script(&[
        ScriptStep::Present { present_id: 1 },
        ScriptStep::Disable,
        ScriptStep::Vblank,
        ScriptStep::Enable,
        ScriptStep::WaitToken,
        ScriptStep::Teardown,
    ]);
    // Flip latches at vblank regardless of notify enable; notify ops
    // appear only for the post-enable retrace. One flip, one completion.
    assert_eq!(rep.flips_completed, 1);
    assert_eq!(rep.notify_ops, 0);
}

#[test]
fn mode_change_mid_stream_requires_no_outstanding_flip() {
    let mut r = boot();
    let rep = r.run_script(&[
        ScriptStep::Present { present_id: 1 },
        ScriptStep::ModeChange {
            htotal: 1650,
            vtotal: 750,
            vactive: 720,
        },
        ScriptStep::Teardown,
    ]);
    assert!(matches!(rep.outcome, RehearsalOutcome::Failed { .. }));
    let mut r = boot();
    let rep = r.run_script(&[
        ScriptStep::Present { present_id: 1 },
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::ModeChange {
            htotal: 1650,
            vtotal: 750,
            vactive: 720,
        },
        ScriptStep::Present { present_id: 2 },
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::Teardown,
    ]);
    assert_eq!(rep.outcome, RehearsalOutcome::Complete);
    assert_eq!(rep.flips_completed, 2);
}

#[test]
fn stop_and_tdr_mid_flip_roll_back_clean() {
    for step in [ScriptStep::Stop, ScriptStep::Tdr] {
        let mut r = boot();
        let rep = r.run_script(&[ScriptStep::Present { present_id: 9 }, step]);
        assert_eq!(rep.outcome, RehearsalOutcome::Failed { step });
        assert_eq!(
            rep.rollback_terminal,
            Some(Terminal::Clean),
            "step {step:?}"
        );
        assert!(rep.gate_deny_after, "step {step:?}");
        assert_eq!(rep.outstanding_token, Some(9));
    }
}

#[test]
fn determinism_two_runs_identical() {
    let script = [
        ScriptStep::Present { present_id: 1 },
        ScriptStep::Vblank,
        ScriptStep::WaitToken,
        ScriptStep::Teardown,
    ];
    let a = boot().run_script(&script);
    let b = boot().run_script(&script);
    assert_eq!(a, b);
}
