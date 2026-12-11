use super::*;
use crate::gpu::channel_alloc_model::{
    AdapterFacts, ChannelBringupPlan, ChannelRequest, EngineCapMask, GpuArchFamily, MemRole,
    TargetEngine, NV_VASPACE_BIG_PAGE_SIZE_64K,
};
use crate::gpu::engine_push_model::{
    emit_paging_plan_pushbuffer, FenceReleaseParams, MethodStreamWriter,
};
use crate::gpu::gmmu_ga10x::{
    EntryWrite, MapAttr, PageSize, PdeAperture, PteAperture, PAGE_SIZE_4K,
};
use crate::gpu::submit_model::DmaInterruptNotify;
use crate::gpu::vidmm_model::{
    PagingOpRequest, PagingPlan, SegmentConfig, SegmentKind, VidMmModel,
};

const PT_ARENA_BASE_PA: u64 = 0x1_0000_0000;
const SYSMEM_BASE_PA: u64 = 0x1_0000_0000;
const VRAM_BASE_PA: u64 = 0x0;

fn make_facts() -> AdapterFacts {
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

fn make_req(va_base: u64) -> ChannelRequest {
    ChannelRequest {
        target_engine: TargetEngine::Copy(0),
        handle_seed: 0xD100_0001,
        existing_client: None,
        process_id: 77,
        va_alloc_base: va_base,
        gpfifo_entries: 16,
        pushbuffer_bytes: 4096,
        fence_width: FenceWidth::Bits64,
        prefer_sysmem_ring: true,
        node_ordinal: 0,
        engine_ordinal: 0,
        host_subchannel: 0,
    }
}

#[test]
fn test_end_to_end_oracle_bringup_vidmm_mmu_ce_transfer_fill_retire_teardown() {
    let mut vram = [0u8; 64 * 1024];
    let mut sysmem = [0u8; 64 * 1024];
    let mut pt_arena = [0u64; 4096];

    // Seed source payload in simulated Sysmem at offset 0x2000
    let src_sys_off = 0x2000usize;
    for i in 0..4096usize {
        sysmem[src_sys_off + i] = ((i * 7) & 0xff) as u8;
    }

    let mut sim = SimGpuDevice::new(
        &mut vram,
        VRAM_BASE_PA,
        &mut sysmem,
        SYSMEM_BASE_PA,
        &mut pt_arena,
        PT_ARENA_BASE_PA,
        PdeAperture::SystemCoherent,
    )
    .unwrap();

    // 1. Channel bringup plan -> Fake GSP-RM -> RingConfig
    let facts = make_facts();
    let req = make_req(0x0001_0000_0000);
    let mut bringup = ChannelBringupPlan::empty();
    bringup.build(&facts, &req).unwrap();

    let mut gsp = FakeGspRm::new();
    let replies = gsp.execute_bringup(&bringup).unwrap();
    assert_eq!(gsp.active_handle_count(), 12); // client+dev+subdev+vas+5mem+tsg+ch+eng

    let ring_cfg = bringup.to_ring_config(&replies).unwrap();
    sim.register_channel(&ring_cfg).unwrap();

    let mut ring = ContextRingModel::empty();
    ring.init(ring_cfg).unwrap();
    let mut sched = SchedulerModel::new();
    sched
        .set_node_fence_width(ring_cfg.node_ordinal, ring_cfg.fence_width)
        .unwrap();

    // 2. Map bringup VAs (GPFIFO, USERD, PB, SEM, ERR) into simulated GMMU
    let mut pte_writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let mut sys_rw = MapAttr::default_vram(PageSize::K4);
    sys_rw.aperture = PteAperture::SystemCoherent;
    let gpfifo_spec = bringup.find_mem(MemRole::GpFifoRing).unwrap();
    let pb_spec = bringup.find_mem(MemRole::PushbufferArena).unwrap();
    let sem_spec = bringup.find_mem(MemRole::SemaphorePage).unwrap();

    sim.map_va(
        gpfifo_spec.gpu_va,
        SYSMEM_BASE_PA + 0x4000,
        PAGE_SIZE_4K,
        sys_rw,
        &mut pte_writes,
    )
    .unwrap();
    sim.map_va(
        pb_spec.gpu_va,
        SYSMEM_BASE_PA + 0x5000,
        PAGE_SIZE_4K,
        sys_rw,
        &mut pte_writes,
    )
    .unwrap();
    sim.map_va(
        sem_spec.gpu_va,
        SYSMEM_BASE_PA + 0x6000,
        PAGE_SIZE_4K,
        sys_rw,
        &mut pte_writes,
    )
    .unwrap();

    // 3. VidMmModel alloc + translate Transfer (Sysmem -> Vram) & Fill (Vram)
    let mut vidmm = VidMmModel::empty();
    vidmm
        .init([
            SegmentConfig {
                kind: SegmentKind::Vram,
                base_pa: VRAM_BASE_PA,
                size_bytes: 64 * 1024,
                page_size_bytes: 4096,
            },
            SegmentConfig {
                kind: SegmentKind::CpuVisibleAperture,
                base_pa: 0x8000_0000,
                size_bytes: 16 * 1024,
                page_size_bytes: 4096,
            },
            SegmentConfig {
                kind: SegmentKind::SystemMemory,
                base_pa: SYSMEM_BASE_PA,
                size_bytes: 64 * 1024,
                page_size_bytes: 4096,
            },
        ])
        .unwrap();

    let mut xfer_plan = PagingPlan::empty();
    vidmm
        .translate_paging_op(
            &PagingOpRequest::Transfer {
                alloc_id: 1,
                src_segment: SegmentKind::SystemMemory,
                src_offset: 0x2000,
                dst_segment: SegmentKind::Vram,
                dst_offset: 0x1000,
                size_bytes: 4096,
            },
            None,
            &mut xfer_plan,
        )
        .unwrap();

    let mut fill_plan = PagingPlan::empty();
    vidmm
        .translate_paging_op(
            &PagingOpRequest::Fill {
                alloc_id: 2,
                dst_segment: SegmentKind::Vram,
                dst_offset: 0x3000,
                size_bytes: 4096,
                pattern: 0xA55A_1234,
            },
            None,
            &mut fill_plan,
        )
        .unwrap();

    let mut combined = PagingPlan::empty();
    for s in xfer_plan.as_slice() {
        combined.push(*s).unwrap();
    }
    for s in fill_plan.as_slice() {
        combined.push(*s).unwrap();
    }

    // 4. Emit CE pushbuffer + write into simulated PB via MMU + submit to ContextRingModel
    let mut pb_words = [0u32; 96];
    let mut pw = MethodStreamWriter::new(&mut pb_words);
    let fence_id = 0x1001_u64;
    let fence = FenceReleaseParams {
        sem_gpu_va: sem_spec.gpu_va,
        payload: fence_id,
        width: FenceWidth::Bits64,
        wfi: true,
        timestamp: false,
    };
    let stats = emit_paging_plan_pushbuffer(&mut pw, 1, 0, true, &combined, Some(&fence)).unwrap();
    assert_eq!(stats.ce_launches, 2);

    let dma_va = pb_spec.gpu_va + 2048;
    sim.write_pushbuffer_words(dma_va, pw.as_written()).unwrap();

    let mut submit_plan = SubmitPlan::empty();
    ring.submit_dma(
        dma_va,
        (pw.words_written() as u32) * 4,
        fence_id,
        &mut submit_plan,
    )
    .unwrap();
    sched
        .note_submitted(ring_cfg.node_ordinal, fence_id)
        .unwrap();

    // 5. Apply submit writes + step fake GPU + poll/retire interrupts
    sim.apply_submit_plan(ring_cfg.chid, &ring_cfg, &submit_plan)
        .unwrap();
    let step_report = sim.step(8).unwrap();
    assert_eq!(step_report.gp_entries_executed, 2); // DMA buf + sem release entry
    assert_eq!(step_report.ce_transfers, 1);
    assert_eq!(step_report.ce_fills, 1);

    let (gp_get, gp_put) = sim.channel_gp_pointers(ring_cfg.chid).unwrap();
    assert_eq!(gp_get, gp_put);

    let mut notifies = NotificationList::empty();
    let (obs_fence, retired) = sim
        .poll_and_retire_channel(ring_cfg.chid, &mut sched, &mut ring, &mut notifies)
        .unwrap();
    assert_eq!(obs_fence, fence_id);
    assert_eq!(retired, 1);
    assert_eq!(
        notifies.as_slice(),
        &[DmaInterruptNotify::DmaCompleted {
            node_ordinal: ring_cfg.node_ordinal,
            engine_ordinal: ring_cfg.engine_ordinal,
            fence_id,
        }]
    );

    // 6. Verify actual bytes landed in simulated VRAM
    for i in 0..4096usize {
        assert_eq!(vram[0x1000 + i], sysmem[src_sys_off + i]);
    }
    for chunk in vram[0x3000..0x4000].as_chunks::<4>().0 {
        assert_eq!(u32::from_le_bytes(*chunk), 0xA55A_1234);
    }

    // 7. Full reverse teardown verifies zero leaked RM handles
    let mut teardown = TeardownPlan::empty();
    bringup.build_teardown(&mut teardown).unwrap();
    gsp.execute_teardown(&teardown).unwrap();
    assert_eq!(gsp.active_handle_count(), 0);
}

#[test]
fn test_fault_injection_unmapped_va_and_write_protect() {
    let mut vram = [0u8; 32 * 1024];
    let mut sysmem = [0u8; 32 * 1024];
    let mut pt_arena = [0u64; 4096];

    let mut sim = SimGpuDevice::new(
        &mut vram,
        VRAM_BASE_PA,
        &mut sysmem,
        SYSMEM_BASE_PA,
        &mut pt_arena,
        PT_ARENA_BASE_PA,
        PdeAperture::SystemCoherent,
    )
    .unwrap();

    let mut pte_writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let mut sys_rw = MapAttr::default_vram(PageSize::K4);
    sys_rw.aperture = PteAperture::SystemCoherent;
    let mut ro_flags = MapAttr::default_vram(PageSize::K4);
    ro_flags.read_only = true;

    let gp_va = 0x0001_0000_0000_u64;
    let pb_va = 0x0001_0000_2000_u64;
    let sem_va = 0x0001_0000_3000_u64;
    let ro_dst_va = 0x0001_0000_4000_u64;
    let unmapped_va = 0x0001_0000_9000_u64;

    sim.map_va(
        gp_va,
        SYSMEM_BASE_PA + 0x1000,
        PAGE_SIZE_4K,
        sys_rw,
        &mut pte_writes,
    )
    .unwrap();
    sim.map_va(
        pb_va,
        SYSMEM_BASE_PA + 0x2000,
        PAGE_SIZE_4K,
        sys_rw,
        &mut pte_writes,
    )
    .unwrap();
    sim.map_va(
        sem_va,
        SYSMEM_BASE_PA + 0x3000,
        PAGE_SIZE_4K,
        sys_rw,
        &mut pte_writes,
    )
    .unwrap();
    sim.map_va(
        ro_dst_va,
        VRAM_BASE_PA,
        PAGE_SIZE_4K,
        ro_flags,
        &mut pte_writes,
    )
    .unwrap();

    let cfg = RingConfig {
        chid: 1,
        runlist_id: 2,
        node_ordinal: 0,
        engine_ordinal: 0,
        ring_entries: 16,
        gpfifo_gpu_va: gp_va,
        pb_arena_gpu_va: pb_va,
        pb_arena_dwords: 1024,
        sem_gpu_va: sem_va,
        fence_width: FenceWidth::Bits32,
        host_subchannel: 0,
    };
    sim.register_channel(&cfg).unwrap();
    let mut ring = ContextRingModel::empty();
    ring.init(cfg).unwrap();

    // Inject write to read-only page via host semaphore release pointing to `ro_dst_va`
    let mut pb_words = [0u32; 16];
    let mut w = MethodStreamWriter::new(&mut pb_words);
    w.emit_host_semaphore_release(
        0,
        &FenceReleaseParams {
            sem_gpu_va: ro_dst_va,
            payload: 0x77,
            width: FenceWidth::Bits32,
            wfi: false,
            timestamp: false,
        },
    )
    .unwrap();
    let dma_va = pb_va + 2048;
    sim.write_pushbuffer_words(dma_va, w.as_written()).unwrap();

    let mut sp = SubmitPlan::empty();
    ring.submit_dma(dma_va, (w.words_written() as u32) * 4, 1, &mut sp)
        .unwrap();
    sim.apply_submit_plan(1, &cfg, &sp).unwrap();

    let err = sim.step(4).unwrap_err();
    assert_eq!(
        err,
        SimError::MmuFault(SimFault::WriteProtectedVa {
            va: ro_dst_va,
            access: FaultAccess::SemaphoreWrite,
        })
    );
    assert!(sim.channel_fault(1).unwrap().is_some());

    // Unmapped VA translation returns clean MmuFault::UnmappedVa
    let uerr = sim
        .translate_va(unmapped_va, false, FaultAccess::DmaRead)
        .unwrap_err();
    assert!(matches!(
        uerr,
        SimError::MmuFault(SimFault::UnmappedVa { va, .. }) if va == unmapped_va
    ));
}

#[test]
fn test_stalled_engine_triggers_tdr_and_recovers() {
    let mut vram = [0u8; 32 * 1024];
    let mut sysmem = [0u8; 32 * 1024];
    let mut pt_arena = [0u64; 4096];

    let mut sim = SimGpuDevice::new(
        &mut vram,
        VRAM_BASE_PA,
        &mut sysmem,
        SYSMEM_BASE_PA,
        &mut pt_arena,
        PT_ARENA_BASE_PA,
        PdeAperture::SystemCoherent,
    )
    .unwrap();

    let mut pte_writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let mut sys_rw = MapAttr::default_vram(PageSize::K4);
    sys_rw.aperture = PteAperture::SystemCoherent;
    let gp_va = 0x0001_0000_0000_u64;
    let pb_va = 0x0001_0000_2000_u64;
    let sem_va = 0x0001_0000_3000_u64;

    sim.map_va(
        gp_va,
        SYSMEM_BASE_PA + 0x1000,
        PAGE_SIZE_4K,
        sys_rw,
        &mut pte_writes,
    )
    .unwrap();
    sim.map_va(
        pb_va,
        SYSMEM_BASE_PA + 0x2000,
        PAGE_SIZE_4K,
        sys_rw,
        &mut pte_writes,
    )
    .unwrap();
    sim.map_va(
        sem_va,
        SYSMEM_BASE_PA + 0x3000,
        PAGE_SIZE_4K,
        sys_rw,
        &mut pte_writes,
    )
    .unwrap();

    let cfg = RingConfig {
        chid: 3,
        runlist_id: 1,
        node_ordinal: 0,
        engine_ordinal: 0,
        ring_entries: 16,
        gpfifo_gpu_va: gp_va,
        pb_arena_gpu_va: pb_va,
        pb_arena_dwords: 1024,
        sem_gpu_va: sem_va,
        fence_width: FenceWidth::Bits64,
        host_subchannel: 0,
    };
    sim.register_channel(&cfg).unwrap();
    let mut ring = ContextRingModel::empty();
    ring.init(cfg).unwrap();
    let mut sched = SchedulerModel::new();
    sched.set_node_fence_width(0, FenceWidth::Bits64).unwrap();

    // Stall the simulated channel before stepping
    sim.set_channel_stalled(3, true).unwrap();

    let mut pb_words = [0u32; 8];
    let mut w = MethodStreamWriter::new(&mut pb_words);
    w.emit_nop().unwrap();
    let dma_va = pb_va + 2048;
    sim.write_pushbuffer_words(dma_va, w.as_written()).unwrap();

    let mut sp = SubmitPlan::empty();
    ring.submit_dma(dma_va, 4, 10, &mut sp).unwrap();
    sched.note_submitted(0, 10).unwrap();
    sim.apply_submit_plan(3, &cfg, &sp).unwrap();

    let step1 = sim.step(8).unwrap();
    assert_eq!(step1.gp_entries_executed, 0);
    assert_eq!(step1.stalled_channels, 1);

    // Watchdog sees healthy at t=100, Hung at t=300 (timeout=150)
    assert_eq!(
        sim.check_hang_at_tick(3, 10, 100, 150, &mut sched).unwrap(),
        HangVerdict::Healthy
    );
    let verdict = sim.check_hang_at_tick(3, 10, 300, 150, &mut sched).unwrap();
    assert!(matches!(verdict, HangVerdict::Hung { chid: 3, .. }));

    // Build and execute TDR reset + recovery
    let snap = sim.engine_snapshot(3, 10).unwrap();
    let mut tdr_plan = TdrResetPlan::empty();
    sched.plan_tdr_reset(snap, &[10], &mut tdr_plan).unwrap();
    assert!(sched.is_tdr_in_progress());

    sim.apply_tdr_recovery(3, &cfg, &tdr_plan, &mut ring, &mut sched)
        .unwrap();
    assert!(!sched.is_tdr_in_progress());

    // Subsequent clean submission executes normally
    let mut sp2 = SubmitPlan::empty();
    ring.submit_dma(dma_va, 4, 11, &mut sp2).unwrap();
    sched.note_submitted(0, 11).unwrap();
    sim.apply_submit_plan(3, &cfg, &sp2).unwrap();
    let step2 = sim.step(8).unwrap();
    assert_eq!(step2.gp_entries_executed, 2);

    let mut notifies = NotificationList::empty();
    let (done_fence, retired) = sim
        .poll_and_retire_channel(3, &mut sched, &mut ring, &mut notifies)
        .unwrap();
    assert_eq!(done_fence, 11);
    assert_eq!(retired, 1);
}

#[test]
fn test_capacity_exhaustion_returns_err_without_panic() {
    let mut gsp = FakeGspRm::new();
    for i in 1..=MAX_SIM_HANDLES {
        gsp.alloc_obj(0x1000, NV01_NULL_OBJECT, i as u32, NV01_ROOT_CLIENT)
            .unwrap();
    }
    assert_eq!(
        gsp.alloc_obj(0x1000, NV01_NULL_OBJECT, 999, NV01_ROOT_CLIENT),
        Err(SimError::HandleTableFull)
    );

    let mut vram = [0u8; 4096];
    let mut sysmem = [0u8; 4096];
    let mut pt_arena = [0u64; 512]; // 1 page = PDE3 only
    let mut sim = SimGpuDevice::new(
        &mut vram,
        VRAM_BASE_PA,
        &mut sysmem,
        SYSMEM_BASE_PA,
        &mut pt_arena,
        PT_ARENA_BASE_PA,
        PdeAperture::SystemCoherent,
    )
    .unwrap();

    for c in 0..MAX_SIM_CHANNELS {
        let cfg = RingConfig {
            chid: (c as u16) + 1,
            runlist_id: 0,
            node_ordinal: 0,
            engine_ordinal: 0,
            ring_entries: 4,
            gpfifo_gpu_va: 0x1000_0000,
            pb_arena_gpu_va: 0x1001_0000,
            pb_arena_dwords: 64,
            sem_gpu_va: 0x1002_0000,
            fence_width: FenceWidth::Bits32,
            host_subchannel: 0,
        };
        sim.register_channel(&cfg).unwrap();
    }
    let extra = RingConfig {
        chid: 99,
        runlist_id: 0,
        node_ordinal: 0,
        engine_ordinal: 0,
        ring_entries: 4,
        gpfifo_gpu_va: 0x1000_0000,
        pb_arena_gpu_va: 0x1001_0000,
        pb_arena_dwords: 64,
        sem_gpu_va: 0x1002_0000,
        fence_width: FenceWidth::Bits32,
        host_subchannel: 0,
    };
    assert_eq!(
        sim.register_channel(&extra),
        Err(SimError::ChannelTableFull)
    );
}

#[test]
fn test_deterministic_step_traces() {
    let run_once = || -> (u32, u32, u64, [u8; 64]) {
        let mut vram = [0u8; 32 * 1024];
        let mut sysmem = [0u8; 32 * 1024];
        let mut pt = [0u64; 4096];
        for i in 0..64 {
            sysmem[0x1000 + i] = (i as u8) ^ 0x5A;
        }
        let mut sim = SimGpuDevice::new(
            &mut vram,
            VRAM_BASE_PA,
            &mut sysmem,
            SYSMEM_BASE_PA,
            &mut pt,
            PT_ARENA_BASE_PA,
            PdeAperture::SystemCoherent,
        )
        .unwrap();
        let mut wbuf = [EntryWrite {
            offset: 0,
            value: 0,
        }; 64];
        let mut rw = MapAttr::default_vram(PageSize::K4);
        rw.aperture = PteAperture::SystemCoherent;
        let vrw = MapAttr::default_vram(PageSize::K4);
        sim.map_va(0x1_0000_0000, SYSMEM_BASE_PA + 0x2000, 4096, rw, &mut wbuf)
            .unwrap();
        sim.map_va(0x1_0000_1000, SYSMEM_BASE_PA + 0x3000, 4096, rw, &mut wbuf)
            .unwrap();
        sim.map_va(0x1_0000_2000, SYSMEM_BASE_PA + 0x4000, 4096, rw, &mut wbuf)
            .unwrap();
        sim.map_va(0x1_0000_3000, SYSMEM_BASE_PA + 0x1000, 4096, rw, &mut wbuf)
            .unwrap();
        sim.map_va(0x1_0000_4000, VRAM_BASE_PA + 0x1000, 4096, vrw, &mut wbuf)
            .unwrap();

        let cfg = RingConfig {
            chid: 1,
            runlist_id: 0,
            node_ordinal: 0,
            engine_ordinal: 0,
            ring_entries: 8,
            gpfifo_gpu_va: 0x1_0000_0000,
            pb_arena_gpu_va: 0x1_0000_1000,
            pb_arena_dwords: 512,
            sem_gpu_va: 0x1_0000_2000,
            fence_width: FenceWidth::Bits64,
            host_subchannel: 0,
        };
        sim.register_channel(&cfg).unwrap();
        let mut ring = ContextRingModel::empty();
        ring.init(cfg).unwrap();

        let mut vidmm = VidMmModel::empty();
        vidmm
            .init([
                SegmentConfig {
                    kind: SegmentKind::Vram,
                    base_pa: VRAM_BASE_PA,
                    size_bytes: 32 * 1024,
                    page_size_bytes: 4096,
                },
                SegmentConfig {
                    kind: SegmentKind::CpuVisibleAperture,
                    base_pa: 0x8000_0000,
                    size_bytes: 8192,
                    page_size_bytes: 4096,
                },
                SegmentConfig {
                    kind: SegmentKind::SystemMemory,
                    base_pa: SYSMEM_BASE_PA,
                    size_bytes: 32 * 1024,
                    page_size_bytes: 4096,
                },
            ])
            .unwrap();
        let mut pplan = PagingPlan::empty();
        vidmm
            .translate_paging_op(
                &PagingOpRequest::TransferVirtual {
                    alloc_id: 1,
                    src_va: 0x1_0000_3000,
                    dst_va: 0x1_0000_4000,
                    size_bytes: 64,
                    flush_sysmem: true,
                },
                None,
                &mut pplan,
            )
            .unwrap();

        let mut pb_words = [0u32; 64];
        let mut pw = MethodStreamWriter::new(&mut pb_words);
        emit_paging_plan_pushbuffer(&mut pw, 1, 0, true, &pplan, None).unwrap();
        let dma_va = 0x1_0000_1800_u64;
        sim.write_pushbuffer_words(dma_va, pw.as_written()).unwrap();

        let mut sp = SubmitPlan::empty();
        ring.submit_dma(dma_va, (pw.words_written() as u32) * 4, 777, &mut sp)
            .unwrap();
        sim.apply_submit_plan(1, &cfg, &sp).unwrap();
        sim.step(8).unwrap();
        let (get, put) = sim.channel_gp_pointers(1).unwrap();
        let f = sim
            .read_va_u64(0x1_0000_2000, FaultAccess::SemaphoreWrite)
            .unwrap();
        let mut out_sample = [0u8; 64];
        out_sample.copy_from_slice(&vram[0x1000..0x1040]);
        (get, put, f, out_sample)
    };

    assert_eq!(run_once(), run_once());
}
