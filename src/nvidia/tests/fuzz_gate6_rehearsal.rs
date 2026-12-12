//! Deterministic fuzz for `gate6_rehearsal` (G6-7/G6-14). Evidence
//! `[V]` offline only: fixed xorshift seed, public APIs only.

use nv_win_core::gpu::display::flip_chain_model::FlipTiming;
use nv_win_core::gpu::display::gate6_rehearsal::{
    FlipChainAdapter, Gate6Rehearsal, PlatformError, RehearsalOutcome, RehearsalPlatform,
    ScriptStep,
};
use nv_win_core::gpu::vidmm_model::{SegmentConfig, SegmentKind};

struct XorShift(u64);
impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
}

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

fn timing() -> FlipTiming {
    FlipTiming {
        active_width: 1920,
        active_height: 1080,
        htotal: 2200,
        vtotal: 1125,
        vactive: 1080,
        pixel_clock_khz: 148_500,
    }
}

fn boot() -> Gate6Rehearsal<FakePlatform, FlipChainAdapter> {
    Gate6Rehearsal::boot(
        FakePlatform {
            channels: 0,
            mapped: false,
        },
        FlipChainAdapter::new(0, 2, timing(), 0xbeef_0001).unwrap(),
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
fn fuzz_random_scripts_hold_exactly_once_and_leak_invariants() {
    let mut rng = XorShift::new(0x6A17_E014);
    let mut completed_runs = 0u32;
    let mut hangs = 0u32;
    for _ in 0..1500 {
        let mut script: Vec<ScriptStep> = Vec::new();
        let mut next_id = 1u64;
        let steps = rng.below(10);
        for _ in 0..steps {
            match rng.below(10) {
                0 => {
                    script.push(ScriptStep::Present { token: next_id });
                    next_id += 1;
                }
                1 => script.push(ScriptStep::Vblank),
                2 => script.push(ScriptStep::WaitToken),
                3 => script.push(ScriptStep::VblankFromIsr {
                    head: rng.below(3) as u8,
                }),
                4 => script.push(if rng.boolean() {
                    ScriptStep::Disable
                } else {
                    ScriptStep::Enable
                }),
                5 => script.push(ScriptStep::CursorMove {
                    x: rng.below(1920) as u32,
                    y: rng.below(1080) as u32,
                }),
                6 => script.push(ScriptStep::ModeChange {
                    timing: FlipTiming {
                        active_width: 1280,
                        active_height: 720,
                        htotal: 1650,
                        vtotal: 750,
                        vactive: 720,
                        pixel_clock_khz: 74_250,
                    },
                }),
                7 => script.push(ScriptStep::PowerCycleD3),
                8 => script.push(ScriptStep::RestartAfterTdr),
                _ => script.push(ScriptStep::Vblank),
            }
        }
        script.push(ScriptStep::Teardown);
        let mut r = boot();
        let rep = r.run_script(&script);
        let rep2 = boot().run_script(&script);
        assert_eq!(rep, rep2, "non-deterministic for script {script:?}");
        assert!(
            rep.flips_completed <= rep.flips_submitted,
            "script {script:?}"
        );
        if rep.outstanding_token.is_some() {
            // Outstanding token plus drain-cancelled tokens account for the gap.
            assert!(
                rep.flips_completed < rep.flips_submitted,
                "script {script:?}"
            );
        }
        assert!(rep.cursor_applied + rep.cursor_dropped <= rep.vblank_ticks + 1);
        match rep.outcome {
            RehearsalOutcome::Complete => {
                completed_runs += 1;
                assert!(!rep.backing_held, "script {script:?}");
                assert_eq!(rep.channels_live_end, 0);
                assert!(!rep.vram_alloc_live_end);
            }
            RehearsalOutcome::Hang { token } => {
                hangs += 1;
                assert_eq!(rep.outstanding_token, Some(token));
            }
            RehearsalOutcome::Failed { .. } => {}
        }
    }
    assert!(completed_runs > 0, "fuzz never completed");
    assert!(hangs > 0, "fuzz never reproduced the hang");
}
