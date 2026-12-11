use super::*;
use crate::gpu::channel_alloc_model::{
    AdapterFacts, ChannelBringupPlan, ChannelRequest, EngineCapMask, GpuArchFamily, TargetEngine,
    TeardownPlan, NV_VASPACE_BIG_PAGE_SIZE_64K,
};
use crate::gpu::engine_push_model::{FenceReleaseParams, MethodStreamWriter};
use crate::gpu::gmmu_ga10x::{EntryWrite, MapAttr, PageSize, PdeAperture, PteAperture};
use crate::gpu::sim_gpu_model::{FakeGspRm, SimGpuDevice};
use crate::gpu::submit_model::{
    ContextRingModel, FenceWidth, NotificationList, RingConfig, SchedulerModel, SubmitPlan,
};

fn kick_facts() -> AdapterFacts {
    AdapterFacts {
        arch: GpuArchFamily::AmpereGa10x,
        engines: EngineCapMask::ga10x_typical(),
        vram_bytes: 64 * 1024,
        small_page_size: 4096,
        big_page_size: NV_VASPACE_BIG_PAGE_SIZE_64K,
        va_size: 1u64 << 40,
        device_id: 0,
        subdevice_id: 0,
    }
}

fn kick_req() -> ChannelRequest {
    ChannelRequest {
        target_engine: TargetEngine::Copy(0),
        handle_seed: 0xD100_0001,
        existing_client: None,
        process_id: 77,
        va_alloc_base: 0x0001_0000_0000,
        gpfifo_entries: 16,
        pushbuffer_bytes: 4096,
        fence_width: FenceWidth::Bits64,
        prefer_sysmem_ring: true,
        node_ordinal: 0,
        engine_ordinal: 0,
        host_subchannel: 0,
    }
}

fn kick_bringup() -> ChannelBringupPlan {
    let mut plan = ChannelBringupPlan::empty();
    plan.build(&kick_facts(), &kick_req()).unwrap();
    plan
}

#[test]
fn gate2_exit_accepts_complete_plan() {
    let plan = kick_bringup();
    let artifacts = check_gate2_exit(&plan).unwrap();
    assert_eq!(artifacts.gpfifo_entries, 16);
    for (got, role) in [
        (artifacts.gpfifo_va, MemRole::GpFifoRing),
        (artifacts.userd_va, MemRole::Userd),
        (artifacts.pb_va, MemRole::PushbufferArena),
        (artifacts.sem_va, MemRole::SemaphorePage),
        (artifacts.notifier_va, MemRole::ErrorNotifier),
    ] {
        let spec = plan.find_mem(role).unwrap();
        assert_eq!(got, spec.gpu_va);
        assert_eq!(got & 0xfff, 0);
    }
    assert!(artifacts.pb_dwords >= MIN_NOP_KICK_PB_DWORDS);
}

#[test]
fn gate2_exit_rejects_missing_roles() {
    let mut plan = kick_bringup();
    // Drop the notifier role: gate 2 must not pass without it.
    assert!(plan.mem_count > 0);
    plan.mem_count -= 1;
    assert_eq!(
        check_gate2_exit(&plan),
        Err(ChannelAllocError::MissingReplyData)
    );
}

#[test]
fn nop_kick_plan_orders_fences_densely() {
    let plan = kick_bringup();
    let artifacts = check_gate2_exit(&plan).unwrap();
    let mut gsp = FakeGspRm::new();
    let replies = gsp.execute_bringup(&plan).unwrap();
    let ring = plan.to_ring_config(&replies).unwrap();

    let mut kick = NopKickPlan::empty();
    build_nop_kick_plan(&artifacts, &ring, 0x1001, 3, &mut kick).unwrap();
    // One runlist submit + 3 submit/retire pairs.
    assert_eq!(kick.steps_slice().len(), 1 + 2 * 3);
    assert!(matches!(
        kick.steps_slice()[0],
        KickStep::RunlistSubmit { .. }
    ));
    assert_eq!(kick.fence_for_kick(0).unwrap(), 0x1001);
    assert_eq!(kick.fence_for_kick(2).unwrap(), 0x1003);
    assert_eq!(
        kick.fence_for_kick(3),
        Err(ChannelAllocError::StepOutOfRange)
    );

    // VA substitution between the gates is rejected.
    let mut bad_ring = ring;
    bad_ring.gpfifo_gpu_va += 0x1000;
    let mut bad = NopKickPlan::empty();
    assert_eq!(
        build_nop_kick_plan(&artifacts, &bad_ring, 0x1001, 1, &mut bad),
        Err(ChannelAllocError::MissingReplyData)
    );
    // Empty and oversized kick counts fail closed.
    let mut out = NopKickPlan::empty();
    assert_eq!(
        build_nop_kick_plan(&artifacts, &ring, 0x1001, 0, &mut out),
        Err(ChannelAllocError::InvalidInput)
    );
    assert_eq!(
        build_nop_kick_plan(&artifacts, &ring, 0x1001, MAX_KICKS_PER_PLAN + 1, &mut out),
        Err(ChannelAllocError::InvalidInput)
    );
    assert_eq!(
        build_nop_kick_plan(&artifacts, &ring, u64::MAX, 1, &mut out),
        Err(ChannelAllocError::VaRangeOverflow)
    );
}

/// Map the kick VAs (ring, pushbuffer, semaphore) into the sim GMMU.
fn map_kick_vas(
    sim: &mut SimGpuDevice<'_>,
    artifacts: &Gate2Artifacts,
    sys_base: u64,
    writes: &mut [EntryWrite],
) {
    let mut attr = MapAttr::default_vram(PageSize::K4);
    attr.aperture = PteAperture::SystemCoherent;
    for (va, off) in [
        (artifacts.gpfifo_va, 0x4000u64),
        (artifacts.pb_va, 0x5000u64),
        (artifacts.sem_va, 0x6000u64),
    ] {
        sim.map_va(va, sys_base + off, 4096, attr, writes).unwrap();
    }
}

/// Execute one NOP kick (emit NOP + fence release, submit, step, retire).
fn exec_nop_kick(
    sim: &mut SimGpuDevice<'_>,
    ring_cfg: &RingConfig,
    ring: &mut ContextRingModel,
    sched: &mut SchedulerModel,
    artifacts: &Gate2Artifacts,
    fence_id: u64,
) -> (u64, usize) {
    let mut pb_words = [0u32; 32];
    let mut w = MethodStreamWriter::new(&mut pb_words);
    w.emit_nop().unwrap();
    w.emit_host_semaphore_release(
        0,
        &FenceReleaseParams {
            sem_gpu_va: artifacts.sem_va,
            payload: fence_id,
            width: FenceWidth::Bits64,
            wfi: true,
            timestamp: false,
        },
    )
    .unwrap();
    // Payload lives mid-arena: `submit_dma` allocates its own semaphore stub
    // from the arena base upward, so DMA at offset 0 would be overwritten by
    // the stub (same layout the sim oracle test uses).
    let dma_va = artifacts.pb_va + 2048;
    sim.write_pushbuffer_words(dma_va, w.as_written()).unwrap();
    let mut submit_plan = SubmitPlan::empty();
    ring.submit_dma(
        dma_va,
        (w.words_written() as u32) * 4,
        fence_id,
        &mut submit_plan,
    )
    .unwrap();
    sched
        .note_submitted(ring_cfg.node_ordinal, fence_id)
        .unwrap();
    sim.apply_submit_plan(ring_cfg.chid, ring_cfg, &submit_plan)
        .unwrap();
    sim.step(8).unwrap();
    let mut notifies = NotificationList::empty();
    sim.poll_and_retire_channel(ring_cfg.chid, sched, ring, &mut notifies)
        .unwrap()
}

#[test]
fn nop_kicks_retire_in_fence_order_on_sim() {
    let mut vram = [0u8; 64 * 1024];
    let mut sysmem = [0u8; 64 * 1024];
    let mut pt_arena = [0u64; 4096];
    let mut sim = SimGpuDevice::new(
        &mut vram,
        0x0,
        &mut sysmem,
        0x1_0000_0000,
        &mut pt_arena,
        0x1_0000_0000,
        PdeAperture::SystemCoherent,
    )
    .unwrap();

    let plan = kick_bringup();
    let artifacts = check_gate2_exit(&plan).unwrap();
    let mut gsp = FakeGspRm::new();
    let replies = gsp.execute_bringup(&plan).unwrap();
    let ring_cfg = plan.to_ring_config(&replies).unwrap();
    sim.register_channel(&ring_cfg).unwrap();

    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    map_kick_vas(&mut sim, &artifacts, 0x1_0000_0000, &mut writes);

    let mut ring = ContextRingModel::empty();
    ring.init(ring_cfg).unwrap();
    let mut sched = SchedulerModel::new();
    sched
        .set_node_fence_width(ring_cfg.node_ordinal, ring_cfg.fence_width)
        .unwrap();

    let mut kick = NopKickPlan::empty();
    build_nop_kick_plan(&artifacts, &ring_cfg, 0x1001, 2, &mut kick).unwrap();
    // Execute the kick steps in order; fences must complete in order.
    let mut observed = [0u64; MAX_KICKS_PER_PLAN];
    let mut n = 0usize;
    for step in kick.steps_slice() {
        match *step {
            KickStep::RunlistSubmit { .. } => {}
            KickStep::SubmitNop { .. } => {}
            KickStep::GpuStepAndRetire { fence_id } => {
                let (obs, retired) = exec_nop_kick(
                    &mut sim, &ring_cfg, &mut ring, &mut sched, &artifacts, fence_id,
                );
                assert_eq!(obs, fence_id);
                assert_eq!(retired, 1);
                observed[n] = obs;
                n += 1;
            }
        }
    }
    assert_eq!(n, 2);
    assert_eq!(observed[0], 0x1001);
    assert_eq!(observed[1], 0x1002);

    // Full RM rollback after the kicks drains every handle.
    let mut teardown = TeardownPlan::empty();
    let unmaps = kick_rollback(
        &plan,
        HandoffFaultPoint::KickStep { step_index: 0 },
        &mut teardown,
    )
    .unwrap();
    assert_eq!(unmaps, KICK_UNMAP_COUNT);
    gsp.execute_teardown(&teardown).unwrap();
    assert_eq!(gsp.active_handle_count(), 0);
}

#[test]
fn handoff_rollback_covers_alloc_and_kick_faults() {
    let plan = kick_bringup();
    // Fault before any op: nothing to undo.
    let mut td = TeardownPlan::empty();
    let unmaps = kick_rollback(
        &plan,
        HandoffFaultPoint::BringupOp { step_index: 0 },
        &mut td,
    )
    .unwrap();
    assert_eq!(unmaps, 0);
    assert_eq!(td.len, 0);
    // Fault after all RM ops: every alloc op undone in reverse.
    let mut td = TeardownPlan::empty();
    let unmaps = kick_rollback(
        &plan,
        HandoffFaultPoint::BringupOp {
            step_index: plan.op_count,
        },
        &mut td,
    )
    .unwrap();
    assert_eq!(unmaps, 0);
    assert!(td.len > 0);
    // Live check: bringup then full rollback drains all handles.
    let mut gsp = FakeGspRm::new();
    let _ = gsp.execute_bringup(&plan).unwrap();
    gsp.execute_teardown(&td).unwrap();
    assert_eq!(gsp.active_handle_count(), 0);
    // Out-of-range fault points fail closed.
    let mut td = TeardownPlan::empty();
    assert_eq!(
        kick_rollback(
            &plan,
            HandoffFaultPoint::BringupOp {
                step_index: plan.op_count + 1,
            },
            &mut td
        ),
        Err(ChannelAllocError::StepOutOfRange)
    );
}
