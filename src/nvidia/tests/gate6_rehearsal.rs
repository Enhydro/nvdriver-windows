//! Gate-6 end-to-end rehearsal on the real `SimGpuDevice` oracle
//! (G6-7). Evidence `[V]` offline only.
//!
//! Sequence: boot (sim channel + pinned VRAM backing via VidMm + sim
//! GMMU map) -> gate-5a RM-only -> gate-5b first modeset -> N flips
//! with harness-injected hardware vblanks at 16.667 ms -> hang
//! reproduction (no vblank) -> mode change -> stop/TDR rollback ->
//! disable/enable -> teardown with zero leaks. The flip chain runs
//! behind the `FlipChainSeam` adapter in `gate6_rehearsal` until the
//! G6-1/G6-2 lanes land.

use nv_win_core::gpu::display::first_modeset_model::{
    run_full_ladder_e2e, run_gate5a_only, E2eOutcome, ModesetConfig, ScriptedSink,
};
use nv_win_core::gpu::display::gate6_rehearsal::{
    Gate6Rehearsal, LocalFlipChainAdapter, PlatformError, RehearsalOutcome, RehearsalPlatform,
    ScriptStep, PANEL_DISPLAY_ID, VBLANK_PERIOD_US,
};
use nv_win_core::gpu::gmmu_ga10x::{EntryWrite, MapAttr, PageSize, PdeAperture};
use nv_win_core::gpu::sim_gpu_model::SimGpuDevice;
use nv_win_core::gpu::submit_model::{FenceWidth, RingConfig};
use nv_win_core::gpu::vidmm_model::{SegmentConfig, SegmentKind};

const VRAM_BYTES: usize = 16 * 1024 * 1024;
const GPU_VA: u64 = 0x1_0000_0000;
const ISO_BASE: u64 = 0;
const PITCH: u32 = 7680;
const FRAME: u64 = 8294400;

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
    fn map_surface(
        &mut self,
        va: u64,
        pa: u64,
        size: u64,
    ) -> Result<(), nv_win_core::gpu::display::gate6_rehearsal::PlatformError> {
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
    fn unmap_surface(
        &mut self,
        va: u64,
        size: u64,
    ) -> Result<(), nv_win_core::gpu::display::gate6_rehearsal::PlatformError> {
        self.sim
            .unmap_va(va, size, PageSize::K4, &mut [])
            .map_err(|_| PlatformError)?;
        Ok(())
    }
    fn register_channel(
        &mut self,
    ) -> Result<(), nv_win_core::gpu::display::gate6_rehearsal::PlatformError> {
        self.sim
            .register_channel(&Self::ring_cfg())
            .map_err(|_| PlatformError)?;
        self.channels += 1;
        Ok(())
    }
    fn unregister_channel(
        &mut self,
    ) -> Result<(), nv_win_core::gpu::display::gate6_rehearsal::PlatformError> {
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

#[test]
fn gate6_full_sequence_on_sim_gpu() {
    // 5a RM-only, then 5b first modeset (real G5 builders).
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
    let sim = SimGpuDevice::new(
        &mut vram,
        0x10_0000,
        &mut sysmem,
        0x2000_0000,
        &mut pt_arena,
        0x3000_0000,
        PdeAperture::SystemCoherent,
    )
    .unwrap();
    let platform = SimAdapter { sim, channels: 0 };
    let mut rehearsal = Gate6Rehearsal::boot(
        platform,
        LocalFlipChainAdapter::new(PANEL_DISPLAY_ID, 0, 2200, 1125, 1080),
        segments(),
        GPU_VA,
        ISO_BASE,
        PITCH,
        1920,
        1080,
        FRAME,
    )
    .unwrap();

    // Hang reproduction: present with NO vblank -> waiter blocks.
    let hang =
        rehearsal.run_script(&[ScriptStep::Present { present_id: 1 }, ScriptStep::WaitToken]);
    assert_eq!(hang.outcome, RehearsalOutcome::Hang { token: 1 });
    assert_eq!(hang.flips_completed, 0);

    // Recover with injected vblanks; flip 1 completes exactly once,
    // then 4 more frames at 60 Hz cadence.
    let mut script = vec![ScriptStep::Vblank, ScriptStep::WaitToken];
    let mut id = 2u64;
    while id <= 5 {
        script.push(ScriptStep::Present { present_id: id });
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
    assert_eq!(rep.outstanding_token, None);
    assert!(!rep.backing_held);
    assert_eq!(rep.channels_live_end, 0);
    assert!(!rep.vram_alloc_live_end);
}

#[test]
fn gate6_stop_tdr_and_disable_cycles_on_sim() {
    let mut vram = vec![0u8; 1024 * 1024];
    let mut sysmem = vec![0u8; 64 * 1024];
    let mut pt_arena = vec![0u64; 8192];
    let sim = SimGpuDevice::new(
        &mut vram,
        0x10_0000,
        &mut sysmem,
        0x2000_0000,
        &mut pt_arena,
        0x3000_0000,
        PdeAperture::SystemCoherent,
    )
    .unwrap();
    let mut rehearsal = Gate6Rehearsal::boot(
        SimAdapter { sim, channels: 0 },
        LocalFlipChainAdapter::new(PANEL_DISPLAY_ID, 0, 2200, 1125, 1080),
        segments(),
        GPU_VA,
        ISO_BASE,
        PITCH,
        1920,
        1080,
        FRAME,
    )
    .unwrap();
    // Disable: vblank produces no notify; enable restores delivery.
    let rep = rehearsal.run_script(&[
        ScriptStep::Present { present_id: 1 },
        ScriptStep::Disable,
        ScriptStep::Vblank,
        ScriptStep::Enable,
        ScriptStep::WaitToken,
        ScriptStep::Teardown,
    ]);
    assert_eq!(rep.notify_ops, 0);
    assert_eq!(rep.flips_completed, 1);

    // TDR mid-flip on a fresh boot: Clean rollback (BasicDisplay
    // runbook terminal), no guest restart needed by construction.
    let mut vram2 = vec![0u8; 1024 * 1024];
    let mut sysmem2 = vec![0u8; 64 * 1024];
    let mut pt2 = vec![0u64; 8192];
    let sim2 = SimGpuDevice::new(
        &mut vram2,
        0x10_0000,
        &mut sysmem2,
        0x2000_0000,
        &mut pt2,
        0x3000_0000,
        PdeAperture::SystemCoherent,
    )
    .unwrap();
    let mut r2 = Gate6Rehearsal::boot(
        SimAdapter {
            sim: sim2,
            channels: 0,
        },
        LocalFlipChainAdapter::new(PANEL_DISPLAY_ID, 0, 2200, 1125, 1080),
        segments(),
        GPU_VA,
        ISO_BASE,
        PITCH,
        1920,
        1080,
        FRAME,
    )
    .unwrap();
    let rep = r2.run_script(&[ScriptStep::Present { present_id: 3 }, ScriptStep::Tdr]);
    assert_eq!(
        rep.rollback_terminal,
        Some(nv_win_core::gpu::display::gate5_rollback_model::Terminal::Clean)
    );
    assert!(rep.gate_deny_after);
    assert_eq!(rep.channels_live_end, 0);
}
