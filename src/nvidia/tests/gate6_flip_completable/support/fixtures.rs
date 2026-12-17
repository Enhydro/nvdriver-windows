//! Shared constants, geometry, channel config, proof chain, and batch/plan
//! extraction helpers for the completable-flip proof modules.

use nv_win_core::gpu::display::evo_notifier::NotifierClass;
use nv_win_core::gpu::display::evo_publish_ack::{PublishEvent, PublishTrace};
use nv_win_core::gpu::display::flip_chain_model::{
    FlipChainBatch, FlipChainCompletion, FlipChainOutcome, FlipTiming,
};
use nv_win_core::gpu::display::present_model::InterruptKind;
use nv_win_core::gpu::display::vblank_notify_model::{VblankNotifyChain, VIDPN_TARGET_ID_SOURCE0};
use nv_win_core::gpu::gmmu_ga10x::{EntryWrite, MapAttr, PageSize, PteAperture};
use nv_win_core::gpu::sim_gpu_model::SimGpuDevice;
use nv_win_core::gpu::submit_model::{FenceWidth, RingConfig};

pub(crate) const VRAM_BYTES: usize = 20 * 1024 * 1024;
pub(crate) const SYS_BYTES: usize = 64 * 1024;
pub(crate) const PT_WORDS: usize = 8192;
pub(crate) const VRAM_BASE_PA: u64 = 0x10_0000;
pub(crate) const VA_BASE: u64 = 0x1_0000_0000;
pub(crate) const PITCH: u32 = 7680;
pub(crate) const FRAME: u64 = (PITCH as u64) * 1080;
pub(crate) const NBUF: usize = 2;
pub(crate) const CHID: u16 = 0x1001;
pub(crate) const CHANNEL_GPU_VA: u64 = 0x3000_0000;
pub(crate) const CLASS: NotifierClass = NotifierClass::C67dCore;

pub(crate) fn timing_1080p60() -> FlipTiming {
    FlipTiming {
        active_width: 1920,
        active_height: 1080,
        htotal: 2200,
        vtotal: 1125,
        vactive: 1080,
        pixel_clock_khz: 148_500,
    }
}

pub(crate) fn buf_va(i: usize) -> u64 {
    VA_BASE + FRAME * i as u64
}

pub(crate) fn buf_pa(i: usize) -> u64 {
    VRAM_BASE_PA + FRAME * i as u64
}

pub(crate) fn ring_cfg() -> RingConfig {
    RingConfig {
        chid: CHID,
        runlist_id: 0,
        node_ordinal: 0,
        engine_ordinal: 0,
        ring_entries: 16,
        gpfifo_gpu_va: CHANNEL_GPU_VA,
        pb_arena_gpu_va: 0x3100_0000,
        pb_arena_dwords: 1024,
        sem_gpu_va: 0x3200_0000,
        fence_width: FenceWidth::Bits64,
        host_subchannel: 0,
    }
}

pub(crate) fn new_proof_chain() -> VblankNotifyChain {
    let mut proof = VblankNotifyChain::new(VIDPN_TARGET_ID_SOURCE0, 2200, 1125, 1080);
    proof.arm_head(0).unwrap();
    proof.set_head_running(0, true).unwrap();
    proof.control_interrupt(InterruptKind::CrtcVsync, true);
    proof
}

pub(crate) fn map_sim_surface(sim: &mut SimGpuDevice<'_>, va: u64, pa: u64, size: u64) {
    let mut attr = MapAttr::default_vram(PageSize::K4);
    attr.aperture = PteAperture::Video;
    let mut off = 0u64;
    while off < size {
        let step = (size - off).min(32 * 4096);
        let mut chunk = [EntryWrite {
            offset: 0,
            value: 0,
        }; 64];
        sim.map_va(va + off, pa + off, step, attr, &mut chunk)
            .unwrap();
        off += step;
    }
}

pub(crate) fn batch_outcomes(batch: &FlipChainBatch) -> Vec<FlipChainOutcome> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < batch.len {
        if let Some(outcome) = batch.get(i) {
            out.push(outcome);
        }
        i += 1;
    }
    out
}

pub(crate) fn batch_completions(batch: &FlipChainBatch) -> Vec<FlipChainCompletion> {
    batch_outcomes(batch)
        .into_iter()
        .filter_map(|outcome| match outcome {
            FlipChainOutcome::Complete(completion) => Some(completion),
            _ => None,
        })
        .collect()
}

pub(crate) fn trace_events(trace: &PublishTrace) -> Vec<PublishEvent> {
    trace.events[..trace.len]
        .iter()
        .map(|event| event.expect("recorded publish event"))
        .collect()
}
