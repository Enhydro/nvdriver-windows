//! Gate-6 end-to-end rehearsal on the real `SimGpuDevice` oracle
//! (G6-7/G6-14). Evidence `[V]` offline only.
//!
//! Sequence: boot (sim channel + pinned VRAM backing via VidMm + sim
//! GMMU map) -> gate-5a RM-only -> gate-5b first modeset -> flips
//! through the real G6-1 flip chain (+ G6-2 window flip stream encode
//! on ProgramFlip) -> hang repro (no vblank) -> ISR-latch vblank ->
//! mode change -> stop/TDR rollback -> disable/enable -> teardown
//! with zero leaks.

use nv_win_core::gpu::display::first_modeset_model::{
    run_full_ladder_e2e, run_gate5a_only, E2eOutcome, ModesetConfig, ScriptedSink,
};
use nv_win_core::gpu::display::flip_chain_model::FlipTiming;
use nv_win_core::gpu::display::gate6_rehearsal::{
    FlipChainAdapter, Gate6Rehearsal, PlatformError, RehearsalOutcome, RehearsalPlatform,
    ScriptStep, PANEL_DISPLAY_ID, VBLANK_PERIOD_US,
};
use nv_win_core::gpu::gmmu_ga10x::{EntryWrite, MapAttr, PageSize, PdeAperture};
use nv_win_core::gpu::sim_gpu_model::SimGpuDevice;
use nv_win_core::gpu::submit_model::{FenceWidth, RingConfig};
use nv_win_core::gpu::vidmm_model::{SegmentConfig, SegmentKind};

const VRAM_BYTES: usize = 16 * 1024 * 1024;
const GPU_VA: u64 = 0x1_0000_0000;
const ISO_BASE: u64 = 0x1_0000_0000;
const PITCH: u32 = 7680;
const FRAME: u64 = 8294400;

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

struct SimAdapter<'a> {
    sim: SimGpuDevice<'a>,
    channels: u32,
}

impl<'a> SimAdapter<'a> {
    fn ring_cfg() -> RingConfig {
        RingConfig {
            chid: 0x1001,
            runlist_id: 0,
            node_ordinal: 0,
            engine_ordinal: 0,
            ring_entries: 16,
            gpfifo_gpu_va: 0x3000_0000,
            pb_arena_gpu_va: 0x3100_0000,
            pb_arena_dwords: 1024,
            sem_gpu_va: 0x3200_0000,
            fence_width: FenceWidth::Bits64,
            host_subchannel: 0,
        }
    }
}

impl RehearsalPlatform for SimAdapter<'_> {
    fn map_surface(&mut self, va: u64, pa: u64, size: u64) -> Result<(), PlatformError> {
        let mut attr = MapAttr::default_vram(PageSize::K4);
        attr.aperture = nv_win_core::gpu::gmmu_ga10x::PteAperture::Video;
        let mut off = 0u64;
        while off < size {
            let step = (size - off).min(32 * 4096);
            let mut chunk = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            self.sim
                .map_va(va + off, pa + off, step, attr, &mut chunk)
                .map_err(|_| PlatformError)?;
            off += step;
        }
        Ok(())
    }
    fn unmap_surface(&mut self, va: u64, size: u64) -> Result<(), PlatformError> {
        self.sim
            .unmap_va(va, size, PageSize::K4, &mut [])
            .map_err(|_| PlatformError)?;
        Ok(())
    }
    fn register_channel(&mut self) -> Result<(), PlatformError> {
        self.sim
            .register_channel(&Self::ring_cfg())
            .map_err(|_| PlatformError)?;
        self.channels += 1;
        Ok(())
    }
    fn unregister_channel(&mut self) -> Result<(), PlatformError> {
        self.sim
            .unregister_channel(0x1001)
            .map_err(|_| PlatformError)?;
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
            size_bytes: VRAM_BYTES as u64,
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

fn boot_rehearsal<'a>(
    vram: &'a mut [u8],
    sysmem: &'a mut [u8],
    pt_arena: &'a mut [u64],
) -> Gate6Rehearsal<SimAdapter<'a>, FlipChainAdapter> {
    let sim = SimGpuDevice::new(
        vram,
        0x10_0000,
        sysmem,
        0x2000_0000,
        pt_arena,
        0x3000_0000,
        PdeAperture::SystemCoherent,
    )
    .unwrap();
    let adapter =
        FlipChainAdapter::new(0, PANEL_DISPLAY_ID, 2, timing_1080p60(), 0xbeef_0001).unwrap();
    Gate6Rehearsal::boot(
        SimAdapter { sim, channels: 0 },
        adapter,
        segments(),
        GPU_VA,
        ISO_BASE,
        PITCH,
        1920,
        1080,
        FRAME,
    )
    .unwrap()
}

#[test]
fn gate6_full_sequence_on_sim_gpu() {
    let cfg = ModesetConfig::panel_opted_in();
    let sink = ScriptedSink::success();
    let a = run_gate5a_only(&cfg, &sink, None);
    assert_eq!(a.outcome, E2eOutcome::Complete);
    assert_eq!((a.owner_dwords, a.core_dwords, a.window_dwords), (0, 0, 0));
    let b = run_full_ladder_e2e(&cfg, &sink, None);
    assert_eq!(b.outcome, E2eOutcome::Complete);
    assert!(b.flip_completed);

    let mut vram = vec![0u8; VRAM_BYTES];
    let mut sysmem = vec![0u8; 64 * 1024];
    let mut pt_arena = vec![0u64; 8192];
    let mut rehearsal = boot_rehearsal(&mut vram, &mut sysmem, &mut pt_arena);

    // Real-world hang repro: DWM token wait with NO hardware vblank
    // blocks forever (bounded model polls exhaust -> Hang verdict).
    let hang = rehearsal.run_script(&[ScriptStep::Present { token: 41 }, ScriptStep::WaitToken]);
    assert_eq!(hang.outcome, RehearsalOutcome::Hang { token: 1 });
    assert_eq!(hang.flips_completed, 0);

    // Hardware vblank unblocks within one frame; then 4 more flips.
    let mut script = vec![ScriptStep::Vblank, ScriptStep::WaitToken];
    let mut id = 42u64;
    while id <= 45 {
        script.push(ScriptStep::Present { token: id });
        script.push(ScriptStep::Vblank);
        script.push(ScriptStep::WaitToken);
        id += 1;
    }
    script.push(ScriptStep::Teardown);
    let rep = rehearsal.run_script(&script);
    assert_eq!(rep.outcome, RehearsalOutcome::Complete);
    assert_eq!(rep.flips_submitted, 5);
    assert_eq!(rep.flips_completed, 5);
    assert_eq!(rep.vblank_ticks, 5);
    assert_eq!(rep.virtual_time_us, 5 * VBLANK_PERIOD_US);
    assert_eq!(rep.programmed_dwords, 20);
    assert_eq!(rep.outstanding_token, None);
    assert!(!rep.backing_held);
    assert_eq!(rep.channels_live_end, 0);
    assert!(!rep.vram_alloc_live_end);
}

#[test]
fn gate6_isr_latch_mode_change_and_tdr_cursor_on_sim() {
    let mut vram = vec![0u8; VRAM_BYTES];
    let mut sysmem = vec![0u8; 64 * 1024];
    let mut pt_arena = vec![0u64; 8192];
    let mut rehearsal = boot_rehearsal(&mut vram, &mut sysmem, &mut pt_arena);
    // ISR->DPC latch interleaving: wrong-head snapshot rejected, then
    // correct-head latch completes the flip.
    let rep = rehearsal.run_script(&[
        ScriptStep::Present { token: 1 },
        ScriptStep::VblankFromIsr { head: 1 },
        ScriptStep::WaitToken,
    ]);
    assert_eq!(rep.outcome, RehearsalOutcome::Hang { token: 1 });
    assert!(rep.invalid_events >= 1);
    let rep = rehearsal.run_script(&[ScriptStep::VblankFromIsr { head: 0 }, ScriptStep::WaitToken]);
    assert_eq!(rep.outcome, RehearsalOutcome::Complete);
    assert_eq!(rep.flips_completed, 1);
    // Mode change between flips, then TDR mid-flip with cursor pending.
    let t720 = FlipTiming {
        active_width: 1280,
        active_height: 720,
        htotal: 1650,
        vtotal: 750,
        vactive: 720,
        pixel_clock_khz: 74_250,
    };
    let rep = rehearsal.run_script(&[
        ScriptStep::ModeChange { timing: t720 },
        ScriptStep::Present { token: 2 },
        ScriptStep::CursorMove { x: 5, y: 5 },
        ScriptStep::Tdr,
    ]);
    assert_eq!(
        rep.rollback_terminal,
        Some(nv_win_core::gpu::display::gate5_rollback_model::Terminal::Clean)
    );
    assert!(rep.gate_deny_after);
    assert_eq!(rep.cursor_dropped, 1);
    assert_eq!(rep.channels_live_end, 0);
}
