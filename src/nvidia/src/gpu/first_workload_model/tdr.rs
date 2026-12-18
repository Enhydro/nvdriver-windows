use super::constants::{
    PT_ARENA_BASE_PA, RING_VA_BASE, SYSMEM_BASE_PA, UPLOAD_BYTES, UPLOAD_SYS_OFF, VRAM_BASE_PA,
};
use super::run_state::{make_channel_req, make_facts, sysmem_coherent_k4};
use super::types::{pre_gsp_config_for, TdrReport, WorkloadBuffers, WorkloadError, WorkloadStage};
use crate::gpu::channel_alloc_model::{ChannelBringupPlan, MemRole, TeardownPlan};
use crate::gpu::chip_arch::{ArchFamily, MmuFormat};
use crate::gpu::engine_push_model::{
    emit_compute_nop_sync, emit_compute_nop_sync_arch, engine_classes_for_arch, FenceReleaseParams,
    MethodStreamWriter,
};
use crate::gpu::gmmu_ga10x::{EntryWrite, PdeAperture, PAGE_SIZE_4K};
use crate::gpu::power_lifecycle_model::{
    transition, LifecycleEvent, LifecycleState, LifecycleStep,
};
use crate::gpu::pre_gsp_exec_model::{PreGspBringupPlan, PreGspProfile};
use crate::gpu::sim_gpu_model::{FakeGspRm, SimError, SimGpuDevice};
use crate::gpu::submit_model::{
    ContextRingModel, FenceWidth, NotificationList, RingConfig, SchedulerModel, SubmitPlan,
};

/// TDR path: run the pipeline through submit, stall the engine, detect the
/// hang on injected ticks, recover via the `submit_model` TDR plan applied to
/// the fake GPU, and round-trip the `power_lifecycle_model` reset transition.
/// A post-recovery submit must complete to prove the channel is alive again.
pub fn run_tdr_path(buf: &mut WorkloadBuffers) -> Result<TdrReport, WorkloadError> {
    for (i, b) in buf.sysmem.iter_mut().enumerate() {
        let _ = i;
        *b = 0;
    }
    for i in 0..UPLOAD_BYTES as usize {
        if let Some(slot) = buf.sysmem.get_mut(UPLOAD_SYS_OFF as usize + i) {
            *slot = ((i * 7) & 0xff) as u8;
        }
    }
    let mut sim = SimGpuDevice::new(
        &mut buf.vram,
        VRAM_BASE_PA,
        &mut buf.sysmem,
        SYSMEM_BASE_PA,
        &mut buf.pt_arena,
        PT_ARENA_BASE_PA,
        PdeAperture::SystemCoherent,
    )?;
    let mut gsp = FakeGspRm::new();
    let mut ring = ContextRingModel::empty();
    let mut sched = SchedulerModel::new();

    let facts = make_facts();
    let req = make_channel_req();
    let mut bringup = ChannelBringupPlan::empty();
    bringup.build(&facts, &req)?;
    let replies = gsp.execute_bringup(&bringup)?;
    let cfg = bringup.to_ring_config(&replies)?;
    sim.register_channel(&cfg)?;
    ring.init(cfg)?;
    sched.set_node_fence_width(cfg.node_ordinal, cfg.fence_width)?;

    let mut w = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let attr = sysmem_coherent_k4();
    let gpfifo = bringup
        .find_mem(MemRole::GpFifoRing)
        .ok_or(WorkloadError::Sim(SimError::InvalidArgument))?;
    let pb = bringup
        .find_mem(MemRole::PushbufferArena)
        .ok_or(WorkloadError::Sim(SimError::InvalidArgument))?;
    let sem = bringup
        .find_mem(MemRole::SemaphorePage)
        .ok_or(WorkloadError::Sim(SimError::InvalidArgument))?;
    sim.map_va(
        gpfifo.gpu_va,
        SYSMEM_BASE_PA + 0x4000,
        PAGE_SIZE_4K,
        attr,
        &mut w,
    )?;
    sim.map_va(
        pb.gpu_va,
        SYSMEM_BASE_PA + 0x5000,
        PAGE_SIZE_4K,
        attr,
        &mut w,
    )?;
    sim.map_va(
        sem.gpu_va,
        SYSMEM_BASE_PA + 0x6000,
        PAGE_SIZE_4K,
        attr,
        &mut w,
    )?;

    // Minimal submit so the ring has in-flight work when the engine stalls.
    let mut pb_words = [0u32; 32];
    let emitted = {
        let mut pw = MethodStreamWriter::new(&mut pb_words);
        emit_compute_nop_sync(&mut pw, 1, 0, true, None)?
    };
    if emitted == 0 {
        return Err(WorkloadError::ByteMismatch);
    }
    // Stage the payload clear of the ring allocator's own semaphore area
    // (the ring restarts at offset 0 after init/reinit; P-GEM-5 pattern).
    let dma_va = pb.gpu_va + 2048;
    let burst = pb_words.get(..emitted).ok_or(WorkloadError::ByteMismatch)?;
    sim.write_pushbuffer_words(dma_va, burst)?;
    let mut submit_plan = SubmitPlan::empty();
    let fence = 0x2001u64;
    ring.submit_dma(dma_va, (emitted as u32) * 4, fence, &mut submit_plan)?;
    sched.note_submitted(cfg.node_ordinal, fence)?;
    sim.apply_submit_plan(cfg.chid, &cfg, &submit_plan)?;

    // Stall the engine: steps make no progress, hang detector fires.
    sim.set_channel_stalled(cfg.chid, true)?;
    let _ = sim.step(4)?;
    let first = sim.check_hang_at_tick(cfg.chid, fence, 1000, 64, &mut sched)?;
    if first != crate::gpu::submit_model::HangVerdict::Healthy {
        return Err(WorkloadError::ByteMismatch);
    }
    let verdict = sim.check_hang_at_tick(cfg.chid, fence, 1000 + 64, 64, &mut sched)?;
    let hung_detected = verdict != crate::gpu::submit_model::HangVerdict::Healthy;
    if !hung_detected {
        return Err(WorkloadError::ByteMismatch);
    }

    // Recover via the submit_model TDR plan + fake-GPU application.
    let snap = sim.engine_snapshot(cfg.chid, fence)?;
    let mut tdr_plan = crate::gpu::submit_model::TdrResetPlan::empty();
    sched.plan_tdr_reset(snap, &[fence], &mut tdr_plan)?;
    let tdr_steps = tdr_plan.as_slice().len();
    sim.apply_tdr_recovery(cfg.chid, &cfg, &tdr_plan, &mut ring, &mut sched)?;

    // Power lifecycle reset round-trip around the recovery.
    let (tdr_state, tdr_lifecycle_plan) =
        transition(LifecycleState::RunningD0, LifecycleEvent::TdrReset)?;
    if tdr_state != LifecycleState::TdrResetting {
        return Err(WorkloadError::ByteMismatch);
    }
    if !tdr_lifecycle_plan
        .steps
        .contains(&Some(LifecycleStep::ResetGspRm))
    {
        return Err(WorkloadError::ByteMismatch);
    }
    let (back, _) = transition(LifecycleState::TdrResetting, LifecycleEvent::TdrRestart)?;
    let lifecycle_roundtrip = back == LifecycleState::RunningD0;

    // Post-recovery submit must complete: the channel is alive again.
    sim.set_channel_stalled(cfg.chid, false)?;
    let fence2 = fence + 1;
    let mut submit_plan2 = SubmitPlan::empty();
    ring.submit_dma(dma_va, (emitted as u32) * 4, fence2, &mut submit_plan2)?;
    sched.note_submitted(cfg.node_ordinal, fence2)?;
    sim.apply_submit_plan(cfg.chid, &cfg, &submit_plan2)?;
    let _ = sim.step(8)?;
    let mut notifies = NotificationList::empty();
    let (observed, _) =
        sim.poll_and_retire_channel(cfg.chid, &mut sched, &mut ring, &mut notifies)?;
    if observed != fence2 {
        return Err(WorkloadError::ByteMismatch);
    }

    // Teardown mirrors the happy path.
    let mut td = TeardownPlan::empty();
    bringup.build_teardown(&mut td)?;
    gsp.execute_teardown(&td)?;
    sim.unregister_channel(cfg.chid)?;

    Ok(TdrReport {
        hung_detected,
        tdr_steps,
        recovered_fence: fence2,
        lifecycle_roundtrip,
    })
}

/// Pre-GSP TDR path for `arch`: same stall -> detect -> recover -> resubmit
/// shape as [`run_tdr_path`], but the channel comes from a `pre_gsp_exec_model`
/// plan and the in-flight submit is the engine-neutral NOP/WFI/fence stream.
/// MMU-v1 arches fail closed ([`WorkloadError::UnsupportedPath`]).
pub fn run_pre_gsp_tdr_path(
    buf: &mut WorkloadBuffers,
    arch: ArchFamily,
) -> Result<TdrReport, WorkloadError> {
    let profile = PreGspProfile::from_arch_family(arch)
        .map_err(|_| WorkloadError::UnsupportedPath(WorkloadStage::ChannelBringup))?;
    if profile.mmu_format() != MmuFormat::Ver2 {
        return Err(WorkloadError::UnsupportedPath(WorkloadStage::GmmuMap));
    }
    let _ = profile;
    let mut sim = SimGpuDevice::new(
        &mut buf.vram,
        VRAM_BASE_PA,
        &mut buf.sysmem,
        SYSMEM_BASE_PA,
        &mut buf.pt_arena,
        PT_ARENA_BASE_PA,
        PdeAperture::SystemCoherent,
    )?;
    let mut plan = PreGspBringupPlan::empty();
    plan.build(&pre_gsp_config_for(arch))?;
    let classes = engine_classes_for_arch(arch)?;
    let cfg = RingConfig {
        chid: 1,
        runlist_id: 0,
        node_ordinal: 0,
        engine_ordinal: 0,
        ring_entries: 16,
        gpfifo_gpu_va: RING_VA_BASE,
        pb_arena_gpu_va: RING_VA_BASE + 0x1000,
        pb_arena_dwords: 1024,
        sem_gpu_va: RING_VA_BASE + 0x2000,
        fence_width: FenceWidth::Bits64,
        host_subchannel: 0,
    };
    sim.register_channel(&cfg)?;
    let mut ring = ContextRingModel::empty();
    ring.init(cfg)?;
    let mut sched = SchedulerModel::new();
    sched.set_node_fence_width(cfg.node_ordinal, cfg.fence_width)?;

    let mut w = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let attr = sysmem_coherent_k4();
    sim.map_va(
        RING_VA_BASE,
        SYSMEM_BASE_PA + 0x4000,
        PAGE_SIZE_4K,
        attr,
        &mut w,
    )?;
    sim.map_va(
        RING_VA_BASE + 0x1000,
        SYSMEM_BASE_PA + 0x5000,
        PAGE_SIZE_4K,
        attr,
        &mut w,
    )?;
    sim.map_va(
        RING_VA_BASE + 0x2000,
        SYSMEM_BASE_PA + 0x6000,
        PAGE_SIZE_4K,
        attr,
        &mut w,
    )?;

    let mut pb_words = [0u32; 32];
    let emitted = {
        let mut pw = MethodStreamWriter::new(&mut pb_words);
        emit_compute_nop_sync_arch(
            &mut pw,
            1,
            0,
            true,
            classes.compute,
            Some(&FenceReleaseParams {
                sem_gpu_va: RING_VA_BASE + 0x2000,
                payload: 0x3001,
                width: FenceWidth::Bits64,
                wfi: true,
                timestamp: false,
            }),
        )?;
        pw.words_written()
    };
    if emitted == 0 {
        return Err(WorkloadError::ByteMismatch);
    }
    // Stage the payload clear of the ring allocator's semaphore area.
    let dma_va = RING_VA_BASE + 0x1000 + 2048;
    let burst = pb_words.get(..emitted).ok_or(WorkloadError::ByteMismatch)?;
    sim.write_pushbuffer_words(dma_va, burst)?;
    let mut submit_plan = SubmitPlan::empty();
    let fence = 0x3001u64;
    ring.submit_dma(dma_va, (emitted as u32) * 4, fence, &mut submit_plan)?;
    sched.note_submitted(cfg.node_ordinal, fence)?;
    sim.apply_submit_plan(cfg.chid, &cfg, &submit_plan)?;

    sim.set_channel_stalled(cfg.chid, true)?;
    let _ = sim.step(4)?;
    let first = sim.check_hang_at_tick(cfg.chid, fence, 1000, 64, &mut sched)?;
    if first != crate::gpu::submit_model::HangVerdict::Healthy {
        return Err(WorkloadError::ByteMismatch);
    }
    let verdict = sim.check_hang_at_tick(cfg.chid, fence, 1000 + 64, 64, &mut sched)?;
    let hung_detected = verdict != crate::gpu::submit_model::HangVerdict::Healthy;
    if !hung_detected {
        return Err(WorkloadError::ByteMismatch);
    }

    let snap = sim.engine_snapshot(cfg.chid, fence)?;
    let mut tdr_plan = crate::gpu::submit_model::TdrResetPlan::empty();
    sched.plan_tdr_reset(snap, &[fence], &mut tdr_plan)?;
    let tdr_steps = tdr_plan.as_slice().len();
    sim.apply_tdr_recovery(cfg.chid, &cfg, &tdr_plan, &mut ring, &mut sched)?;

    let (tdr_state, tdr_lifecycle_plan) =
        transition(LifecycleState::RunningD0, LifecycleEvent::TdrReset)?;
    if tdr_state != LifecycleState::TdrResetting {
        return Err(WorkloadError::ByteMismatch);
    }
    if !tdr_lifecycle_plan
        .steps
        .contains(&Some(LifecycleStep::ResetGspRm))
    {
        return Err(WorkloadError::ByteMismatch);
    }
    let (back, _) = transition(LifecycleState::TdrResetting, LifecycleEvent::TdrRestart)?;
    let lifecycle_roundtrip = back == LifecycleState::RunningD0;

    sim.set_channel_stalled(cfg.chid, false)?;
    let fence2 = fence + 1;
    let mut submit_plan2 = SubmitPlan::empty();
    ring.submit_dma(dma_va, (emitted as u32) * 4, fence2, &mut submit_plan2)?;
    sched.note_submitted(cfg.node_ordinal, fence2)?;
    sim.apply_submit_plan(cfg.chid, &cfg, &submit_plan2)?;
    let _ = sim.step(8)?;
    let mut notifies = NotificationList::empty();
    let (observed, _) =
        sim.poll_and_retire_channel(cfg.chid, &mut sched, &mut ring, &mut notifies)?;
    if observed != fence2 {
        return Err(WorkloadError::ByteMismatch);
    }

    sim.unregister_channel(cfg.chid)?;

    Ok(TdrReport {
        hung_detected,
        tdr_steps,
        recovered_fence: fence2,
        lifecycle_roundtrip,
    })
}
