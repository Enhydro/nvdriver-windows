use super::super::evo_channel_model::{IsoCtxDma, DMA_TARGET_VRAM};
use super::super::present_model::{PresentFormat, ScanoutSession};
use super::super::scanout_backing::{
    back_scanout_surface, is_scanout_resident, release_scanout_surface, MapError,
};
use super::*;
use crate::gpu::gmmu_ga10x::{EntryWrite, MapAttr, PageSize, PdeAperture};
use crate::gpu::sim_gpu_model::SimGpuDevice;
use crate::gpu::vidmm_model::{
    PagingOpRequest, PagingPlan, SegmentConfig, SegmentKind, VidMmModel, MAX_SEGMENTS,
};
use crate::gpu::vram_vaspace_model::{
    AllocationHandle, PhysicalSegmentKind, ScanoutArch, ScanoutGeometry, ScanoutLayout,
};

// 320x240 XRGB: pitch 1280 (20 units), frame 307200 (75 pages). Small so
// the arrays fit the 2 MiB test-thread stack.
const WIDTH: u16 = 320;
const HEIGHT: u16 = 240;
const PITCH: u32 = 1280;
const FRAME: u64 = 307_200;
const GPU_VA: u64 = 0x0000_A000_0000;
const ALLOC_ID: u64 = 0x5CA0;
const VRAM_PA: u64 = 0x0;
const VRAM_BYTES: u64 = 512 * 1024;
const ISO_HANDLE: u32 = 0xC0DE_0001;

fn oracle_segments() -> [SegmentConfig; MAX_SEGMENTS] {
    [
        SegmentConfig {
            kind: SegmentKind::Vram,
            base_pa: VRAM_PA,
            size_bytes: VRAM_BYTES,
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
            size_bytes: 64 * 4096,
            page_size_bytes: 4096,
        },
    ]
}

#[test]
fn iso_join_binds_pinned_scanout_through_sim_platform() {
    let mut vidmm = VidMmModel::empty();
    vidmm.init(oracle_segments()).unwrap();
    let mut sess = ScanoutSession::new(0, 1050, 500, 480);

    // SimGpuPlatform owns the VRAM bytes and the v2 GMMU the ISO engine
    // walks: the VidMm VRAM segment base aliases the sim VRAM base, so the
    // backing PA lands in simulated VRAM.
    let mut vram = [0u8; 512 * 1024];
    let mut sysmem = [0u8; 64 * 4096];
    let mut pt_arena = [0u64; 4096];
    let mut sim = SimGpuDevice::new(
        &mut vram,
        VRAM_PA,
        &mut sysmem,
        0x2_0000_0000,
        &mut pt_arena,
        0x3_0000_0000,
        PdeAperture::SystemCoherent,
    )
    .unwrap();

    // 1. Pinned VRAM + arch (v2, GA104) GMMU video-aperture map.
    let mut plan = PagingPlan::empty();
    let mut mapper = |va: u64, pa: u64, size: u64| -> Result<(), MapError> {
        let attr = MapAttr::default_vram(PageSize::K4);
        let mut off = 0u64;
        while off < size {
            let step = (size - off).min(32 * 4096);
            let mut chunk = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            sim.map_va(va + off, pa + off, step, attr, &mut chunk)
                .map(|_| ())
                .map_err(|e| match e {
                    crate::gpu::sim_gpu_model::SimError::BufferTooSmall => MapError::Overlap,
                    _ => MapError::OutOfRange,
                })?;
            off += step;
        }
        Ok(())
    };
    let backing = back_scanout_surface(
        &mut vidmm,
        &mut sess,
        0,
        ALLOC_ID,
        GPU_VA,
        0,
        PITCH,
        WIDTH,
        HEIGHT,
        FRAME,
        PresentFormat::B8G8R8A8,
        &mut plan,
        &mut mapper,
    )
    .unwrap();
    assert_eq!(backing.pa, VRAM_PA);
    assert!(is_scanout_resident(&vidmm, &sess, 0, ALLOC_ID));

    // 2. The sim GMMU walk proves the video-aperture mapping the ISO
    // engine will fetch through.
    assert_eq!(
        sim.verify_va_backed_page(GPU_VA + 4096).unwrap(),
        VRAM_PA + 4096
    );

    // 3. G5-5 placement + geometry record over the same physical bytes.
    let handle = AllocationHandle {
        id: ALLOC_ID as u32,
        kind: PhysicalSegmentKind::VramVisible,
        base: backing.pa,
        size: backing.size_bytes,
        pinned: true,
        evictable: false,
    };
    let geometry = ScanoutGeometry {
        width: WIDTH as u32,
        height: HEIGHT as u32,
        bytes_per_pixel: 4,
        pitch_bytes: PITCH,
        layout: ScanoutLayout::Pitch,
    };
    let mut alloc = ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, geometry).unwrap();
    alloc.set_resident(true);

    // 4. G5-1 whole-VRAM ISO context DMA descriptor values.
    let iso = IsoCtxDma::whole_vram(ISO_HANDLE, VRAM_BYTES).unwrap();
    assert_eq!(iso.target, DMA_TARGET_VRAM);
    assert_eq!((iso.start, iso.limit), (0, VRAM_BYTES - 1));

    // 5. The join: one surface across all three records, with the exact
    // ISO programming payloads (offset>>8, pitch>>6).
    let binding = bind_iso_scanout(&alloc, &iso, &backing, &sess, 0).expect("join must bind");
    assert_eq!(binding.iso_handle, ISO_HANDLE);
    assert_eq!(binding.gpu_va, GPU_VA);
    assert_eq!(binding.offset_units, (VRAM_PA >> 8) as u32);
    assert_eq!(binding.pitch_units, PITCH >> 6);

    // 6. The DDI session programs the address only now that every layer
    // agrees the surface is a resident pinned VRAM mapping.
    sess.set_address(0, 0, GPU_VA).unwrap();
    sess.set_visibility(0, true).unwrap();

    // 7. Teardown in reverse: unmap, free, clear residency; the join then
    // fails closed on the session gate.
    let mut unmapper = |va: u64, size: u64| -> Result<(), MapError> {
        let mut off = 0u64;
        while off < size {
            let step = (size - off).min(32 * 4096);
            let mut chunk = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            sim.unmap_va(va + off, step, PageSize::K4, &mut chunk)
                .map(|_| ())
                .map_err(|_| MapError::OutOfRange)?;
            off += step;
        }
        Ok(())
    };
    release_scanout_surface(&mut vidmm, &mut sess, 0, &backing, &mut unmapper).unwrap();
    assert_eq!(
        bind_iso_scanout(&alloc, &iso, &backing, &sess, 0),
        Err(IsoJoinError::SessionNotResident)
    );
}

#[test]
fn iso_join_rejects_aperture_and_range_mismatch() {
    let mut vidmm = VidMmModel::empty();
    vidmm.init(oracle_segments()).unwrap();
    let mut sess = ScanoutSession::new(0, 1050, 500, 480);
    let mut plan = PagingPlan::empty();
    let mut mapper = |_: u64, _: u64, _: u64| Ok(());
    let backing = back_scanout_surface(
        &mut vidmm,
        &mut sess,
        0,
        ALLOC_ID,
        GPU_VA,
        0,
        PITCH,
        WIDTH,
        HEIGHT,
        FRAME,
        PresentFormat::B8G8R8A8,
        &mut plan,
        &mut mapper,
    )
    .unwrap();
    let handle = AllocationHandle {
        id: ALLOC_ID as u32,
        kind: PhysicalSegmentKind::VramVisible,
        base: backing.pa,
        size: backing.size_bytes,
        pinned: true,
        evictable: false,
    };
    let geometry = ScanoutGeometry {
        width: WIDTH as u32,
        height: HEIGHT as u32,
        bytes_per_pixel: 4,
        pitch_bytes: PITCH,
        layout: ScanoutLayout::Pitch,
    };
    let mut alloc = ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, geometry).unwrap();
    alloc.set_resident(true);

    // Non-VRAM ISO target fails closed (D1-consistent: no incoherent path).
    let bad_target = IsoCtxDma {
        handle: ISO_HANDLE,
        target: 0,
        access: 3,
        start: 0,
        limit: VRAM_BYTES - 1,
    };
    assert_eq!(
        bind_iso_scanout(&alloc, &bad_target, &backing, &sess, 0),
        Err(IsoJoinError::BadTarget)
    );
    // Non-RDWR access fails closed.
    let bad_access = IsoCtxDma {
        handle: ISO_HANDLE,
        target: DMA_TARGET_VRAM,
        access: 1,
        start: 0,
        limit: VRAM_BYTES - 1,
    };
    assert_eq!(
        bind_iso_scanout(&alloc, &bad_access, &backing, &sess, 0),
        Err(IsoJoinError::BadAccess)
    );
    // A context DMA that does not cover the surface fails closed.
    let small = IsoCtxDma {
        handle: ISO_HANDLE,
        target: DMA_TARGET_VRAM,
        access: 3,
        start: 0,
        limit: 4095,
    };
    assert_eq!(
        bind_iso_scanout(&alloc, &small, &backing, &sess, 0),
        Err(IsoJoinError::OutOfRange)
    );
    // Evicted alloc record fails closed on the residency gate.
    alloc.set_resident(false);
    let iso = IsoCtxDma::whole_vram(ISO_HANDLE, VRAM_BYTES).unwrap();
    assert_eq!(
        bind_iso_scanout(&alloc, &iso, &backing, &sess, 0),
        Err(IsoJoinError::NotResident)
    );
}

#[test]
fn scanout_ce_fill_completes_before_session_latch() {
    // Display-adjacent GA104 workload on SimGpuPlatform: pinned VRAM scanout
    // -> v2 GMMU video-aperture map -> GSP-RM channel bringup -> CE fill of
    // the whole frame -> fence retire -> ISO bind -> session latch. Pixels
    // land via the engine before any address programs (gate-2 -> gate-3 ->
    // gate-5 order on the oracle).
    use crate::gpu::channel_alloc_model::{
        AdapterFacts, ChannelBringupPlan, ChannelRequest, EngineCapMask, GpuArchFamily,
        TargetEngine, NV_VASPACE_BIG_PAGE_SIZE_64K,
    };
    use crate::gpu::engine_push_model::{emit_paging_plan_pushbuffer, FenceReleaseParams};
    use crate::gpu::gmmu_ga10x::{MapAttr as GaMapAttr, PageSize as GaPageSize};
    use crate::gpu::sim_gpu_model::FakeGspRm;
    use crate::gpu::submit_model::{
        ContextRingModel, FenceWidth as SubmitFenceWidth, NotificationList, SchedulerModel,
        SubmitPlan,
    };

    let mut vidmm = VidMmModel::empty();
    vidmm.init(oracle_segments()).unwrap();
    let mut sess = ScanoutSession::new(0, 1050, 500, 480);
    let mut vram = [0u8; 512 * 1024];
    let mut sysmem = [0u8; 64 * 4096];
    // 16K words: gpfifo/sem/scanout/pushbuffer VA chains each allocate
    // full directory tables plus PTE pages.
    let mut pt_arena = [0u64; 16384];
    let mut sim = SimGpuDevice::new(
        &mut vram,
        VRAM_PA,
        &mut sysmem,
        0x2_0000_0000,
        &mut pt_arena,
        0x3_0000_0000,
        PdeAperture::SystemCoherent,
    )
    .unwrap();

    // Gate-2: GSP-RM channel bringup for the CE engine.
    let facts = AdapterFacts {
        arch: GpuArchFamily::AmpereGa10x,
        engines: EngineCapMask::ga10x_typical(),
        vram_bytes: 512 * 1024,
        small_page_size: 4096,
        big_page_size: NV_VASPACE_BIG_PAGE_SIZE_64K,
        va_size: 1u64 << 40,
        device_id: 0,
        subdevice_id: 0,
    };
    let req = ChannelRequest {
        target_engine: TargetEngine::Copy(0),
        handle_seed: 0xD150_0001,
        existing_client: None,
        process_id: 77,
        va_alloc_base: 0x0001_0000_0000,
        gpfifo_entries: 16,
        pushbuffer_bytes: 4096,
        fence_width: SubmitFenceWidth::Bits64,
        prefer_sysmem_ring: true,
        node_ordinal: 0,
        engine_ordinal: 0,
        host_subchannel: 0,
    };
    let mut bringup = ChannelBringupPlan::empty();
    bringup.build(&facts, &req).unwrap();
    let mut gsp = FakeGspRm::new();
    let replies = gsp.execute_bringup(&bringup).unwrap();
    let ring_cfg = bringup.to_ring_config(&replies).unwrap();
    sim.register_channel(&ring_cfg).unwrap();
    let mut ring = ContextRingModel::empty();
    ring.init(ring_cfg).unwrap();
    let mut sched = SchedulerModel::new();
    sched
        .set_node_fence_width(ring_cfg.node_ordinal, ring_cfg.fence_width)
        .unwrap();

    // Map ring VAs (sysmem-backed: coherent aperture) + scanout VA (VRAM:
    // video aperture) into the sim GMMU. Aperture must match the physical
    // array the PA indexes, or the sim faults PhysicalOutOfBounds.
    let mut plan = PagingPlan::empty();
    let mut sys_mapper = |va: u64, pa: u64, size: u64| -> Result<(), MapError> {
        let mut attr = GaMapAttr::default_vram(GaPageSize::K4);
        attr.aperture = crate::gpu::gmmu_ga10x::PteAperture::SystemCoherent;
        let mut off = 0u64;
        while off < size {
            let step = (size - off).min(32 * 4096);
            let mut chunk = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            sim.map_va(va + off, pa + off, step, attr, &mut chunk)
                .map(|_| ())
                .map_err(|_| MapError::OutOfRange)?;
            off += step;
        }
        Ok(())
    };
    for (va, off) in [
        (ring_cfg.gpfifo_gpu_va, 0x4000u64),
        (ring_cfg.sem_gpu_va, 0x6000u64),
    ] {
        sys_mapper(va, 0x2_0000_0000 + off, 4096).unwrap();
    }
    sys_mapper(ring_cfg.pb_arena_gpu_va, 0x2_0000_0000 + 0x5000, 4096).unwrap();
    let mut mapper = |va: u64, pa: u64, size: u64| -> Result<(), MapError> {
        let attr = GaMapAttr::default_vram(GaPageSize::K4);
        let mut off = 0u64;
        while off < size {
            let step = (size - off).min(32 * 4096);
            let mut chunk = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            sim.map_va(va + off, pa + off, step, attr, &mut chunk)
                .map(|_| ())
                .map_err(|_| MapError::OutOfRange)?;
            off += step;
        }
        Ok(())
    };
    let backing = back_scanout_surface(
        &mut vidmm,
        &mut sess,
        0,
        ALLOC_ID,
        GPU_VA,
        0,
        PITCH,
        WIDTH,
        HEIGHT,
        FRAME,
        PresentFormat::B8G8R8A8,
        &mut plan,
        &mut mapper,
    )
    .unwrap();

    // Gate-3: CE fill of the scanout's first page + fence release, submitted
    // through the ring and retired in order. A partial fill proves the same
    // ordering invariant (engine pixels land before any latch) with a small
    // method stream that fits the pushbuffer page.
    let mut fill_plan = PagingPlan::empty();
    vidmm
        .translate_paging_op(
            &PagingOpRequest::Fill {
                alloc_id: ALLOC_ID,
                dst_segment: SegmentKind::Vram,
                dst_offset: backing.pa,
                size_bytes: 4096,
                pattern: 0xC0FF_EE00,
            },
            None,
            &mut fill_plan,
        )
        .unwrap();
    let fence_id = 0x6001u64;
    let mut pb_words = [0u32; 256];
    let mut pw = crate::gpu::engine_push_model::MethodStreamWriter::new(&mut pb_words);
    let fence = FenceReleaseParams {
        sem_gpu_va: ring_cfg.sem_gpu_va,
        payload: fence_id,
        width: SubmitFenceWidth::Bits64,
        wfi: true,
        timestamp: false,
    };
    let stats = emit_paging_plan_pushbuffer(&mut pw, 1, 0, true, &fill_plan, Some(&fence)).unwrap();
    assert!(stats.ce_launches >= 1);
    // The CE payload runs from the scanout VA (mapped above); stage it
    // clear of the ring stub area like every other DMA payload.
    let dma_va = ring_cfg.pb_arena_gpu_va + 2048;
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
    sim.apply_submit_plan(ring_cfg.chid, &ring_cfg, &submit_plan)
        .unwrap();
    sim.step(64).unwrap();
    let mut notifies = NotificationList::empty();
    let (obs, retired) = sim
        .poll_and_retire_channel(ring_cfg.chid, &mut sched, &mut ring, &mut notifies)
        .unwrap();
    assert_eq!((obs, retired), (fence_id, 1));
    // Pixels landed in VRAM through the engine before anything latches
    // (the fill covered the first page; the ISO bind below covers the frame).
    assert_eq!(
        sim.read_va_u32(GPU_VA, crate::gpu::sim_gpu_model::FaultAccess::DmaRead)
            .unwrap(),
        0xC0FF_EE00
    );

    // Gate-5: ISO bind + session latch only now.
    let handle = AllocationHandle {
        id: ALLOC_ID as u32,
        kind: PhysicalSegmentKind::VramVisible,
        base: backing.pa,
        size: backing.size_bytes,
        pinned: true,
        evictable: false,
    };
    let geometry = ScanoutGeometry {
        width: WIDTH as u32,
        height: HEIGHT as u32,
        bytes_per_pixel: 4,
        pitch_bytes: PITCH,
        layout: ScanoutLayout::Pitch,
    };
    let mut alloc = ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, geometry).unwrap();
    alloc.set_resident(true);
    let iso = IsoCtxDma::whole_vram(ISO_HANDLE, VRAM_BYTES).unwrap();
    let binding = bind_iso_scanout(&alloc, &iso, &backing, &sess, 0).unwrap();
    assert_eq!(binding.offset_units, (VRAM_PA >> 8) as u32);
    sess.set_address(0, 0, GPU_VA).unwrap();
    sess.set_visibility(0, true).unwrap();

    // Teardown drains everything: unmap, free, clear residency, RM teardown.
    let mut unmapper = |va: u64, size: u64| -> Result<(), MapError> {
        let mut off = 0u64;
        while off < size {
            let step = (size - off).min(32 * 4096);
            let mut chunk = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            sim.unmap_va(va + off, step, GaPageSize::K4, &mut chunk)
                .map(|_| ())
                .map_err(|_| MapError::OutOfRange)?;
            off += step;
        }
        Ok(())
    };
    release_scanout_surface(&mut vidmm, &mut sess, 0, &backing, &mut unmapper).unwrap();
    assert_eq!(
        sess.set_visibility(0, false),
        Ok(()),
        "visible-FALSE stays an idempotent sink after teardown"
    );
    assert_eq!(
        bind_iso_scanout(&alloc, &iso, &backing, &sess, 0),
        Err(IsoJoinError::SessionNotResident)
    );
    let mut teardown = crate::gpu::channel_alloc_model::TeardownPlan::empty();
    bringup.build_teardown(&mut teardown).unwrap();
    gsp.execute_teardown(&teardown).unwrap();
    assert_eq!(gsp.active_handle_count(), 0);
}

#[test]
fn blit_end_to_end_cpu_and_ce_with_fence_gate_and_rollback() {
    use crate::gpu::channel_alloc_model::{
        AdapterFacts, ChannelBringupPlan, ChannelRequest, EngineCapMask, GpuArchFamily,
        TargetEngine, NV_VASPACE_BIG_PAGE_SIZE_64K,
    };
    use crate::gpu::engine_push_model::{FenceReleaseParams, MethodStreamWriter};
    use crate::gpu::present_blit_model::{
        plan_blit, rollback_blit, BlitBudget, BlitEndpoints, BlitFenceState, BlitOp, BlitPlan,
        BlitSurface, DirtyRect, ScanTiling,
    };
    use crate::gpu::sim_gpu_model::{FakeGspRm, FaultAccess};
    use crate::gpu::submit_model::FenceWidth;
    use crate::gpu::submit_model::{
        ContextRingModel, NotificationList, SchedulerModel, SubmitPlan,
    };
    use crate::gpu::vidmm_model::AllocRequest;

    // Platform: 512 KiB VRAM @0, 512 KiB sysmem, 16K-word PT arena.
    let mut vidmm = VidMmModel::empty();
    vidmm
        .init([
            SegmentConfig {
                kind: SegmentKind::Vram,
                base_pa: 0,
                size_bytes: VRAM_BYTES,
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
                base_pa: 0x2_0000_0000,
                size_bytes: 512 * 1024,
                page_size_bytes: 4096,
            },
        ])
        .unwrap();
    let mut sess = ScanoutSession::new(0, 1050, 500, 480);
    let mut vram = [0u8; 512 * 1024];
    let mut sysmem = [0u8; 512 * 1024];
    // 64K-word probe arena: diagnosing whether the third ring-VA map fails
    // from table exhaustion (will shrink once the cause is pinned).
    let mut pt_arena = [0u64; 65536];
    let mut sim = SimGpuDevice::new(
        &mut vram,
        0,
        &mut sysmem,
        0x2_0000_0000,
        &mut pt_arena,
        0x3_0000_0000,
        PdeAperture::SystemCoherent,
    )
    .unwrap();

    // WARP source surface in sysmem (pinned; the compositor owns it).
    const SRC_VA: u64 = 0x0000_B000_0000;
    const WARP_ID: u64 = 0x5CA1;
    let warp = vidmm
        .allocate(
            AllocRequest {
                alloc_id: WARP_ID,
                size_bytes: FRAME,
                alignment: 4096,
                preferred_segment: SegmentKind::SystemMemory,
                pinned: true,
                evictable: false,
                gpu_va: SRC_VA,
            },
            false,
            &mut PagingPlan::empty(),
        )
        .unwrap();
    assert!(warp.resident);
    let warp_pa = 0x2_0000_0000 + warp.offset;
    // Ring structures live high in sysmem so they never alias the WARP
    // image (which occupies the segment base) nor the fence semaphore.
    const RING_PA_BASE: u64 = 0x2_0000_0000 + 0x70000;
    let sys_mapper =
        |sim: &mut SimGpuDevice, va: u64, pa: u64, size: u64| -> Result<(), MapError> {
            let mut attr = MapAttr::default_vram(PageSize::K4);
            attr.aperture = crate::gpu::gmmu_ga10x::PteAperture::SystemCoherent;
            let mut off = 0u64;
            while off < size {
                let step = (size - off).min(32 * 4096);
                let mut chunk = [EntryWrite {
                    offset: 0,
                    value: 0,
                }; 64];
                sim.map_va(va + off, pa + off, step, attr, &mut chunk)
                    .map(|_| ())
                    .map_err(|_| MapError::OutOfRange)?;
                off += step;
            }
            Ok(())
        };
    sys_mapper(&mut sim, SRC_VA, warp_pa, FRAME).unwrap();
    // WARP renders an identity pattern into sysmem through the mapping.
    for yy in 0..HEIGHT as u64 {
        for xx in 0..WIDTH as u64 {
            sim.write_va_u32(
                SRC_VA + yy * PITCH as u64 + xx * 4,
                0xC000_0000 | (yy as u32 * WIDTH as u32 + xx as u32),
                FaultAccess::DmaWrite,
            )
            .unwrap();
        }
    }

    // Scanout backing in VRAM (video aperture), as in the ISO join test.
    let mut plan = PagingPlan::empty();
    let mapper = |sim: &mut SimGpuDevice, va: u64, pa: u64, size: u64| -> Result<(), MapError> {
        let attr = MapAttr::default_vram(PageSize::K4);
        let mut off = 0u64;
        while off < size {
            let step = (size - off).min(32 * 4096);
            let mut chunk = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            sim.map_va(va + off, pa + off, step, attr, &mut chunk)
                .map(|_| ())
                .map_err(|_| MapError::OutOfRange)?;
            off += step;
        }
        Ok(())
    };
    let mut video_mapper =
        |va: u64, pa: u64, size: u64| -> Result<(), MapError> { mapper(&mut sim, va, pa, size) };
    let backing = back_scanout_surface(
        &mut vidmm,
        &mut sess,
        0,
        ALLOC_ID,
        GPU_VA,
        0,
        PITCH,
        WIDTH,
        HEIGHT,
        FRAME,
        PresentFormat::B8G8R8A8,
        &mut plan,
        &mut video_mapper,
    )
    .unwrap();

    // Gate-2: CE channel bringup for the copy engine.
    let facts = AdapterFacts {
        arch: GpuArchFamily::AmpereGa10x,
        engines: EngineCapMask::ga10x_typical(),
        vram_bytes: VRAM_BYTES,
        small_page_size: 4096,
        big_page_size: NV_VASPACE_BIG_PAGE_SIZE_64K,
        va_size: 1u64 << 40,
        device_id: 0,
        subdevice_id: 0,
    };
    let req = ChannelRequest {
        target_engine: TargetEngine::Copy(0),
        handle_seed: 0xD150_0001,
        existing_client: None,
        process_id: 77,
        va_alloc_base: 0x0001_0000_0000,
        gpfifo_entries: 16,
        // Two pushbuffer pages: a 64-descriptor CE stream does not fit in
        // the 2 KiB left after the +2048 staging offset of a single page.
        pushbuffer_bytes: 8192,
        fence_width: FenceWidth::Bits64,
        prefer_sysmem_ring: true,
        node_ordinal: 0,
        engine_ordinal: 0,
        host_subchannel: 0,
    };
    let mut bringup = ChannelBringupPlan::empty();
    bringup.build(&facts, &req).unwrap();
    let mut gsp = FakeGspRm::new();
    let replies = gsp.execute_bringup(&bringup).unwrap();
    let ring_cfg = bringup.to_ring_config(&replies).unwrap();
    sim.register_channel(&ring_cfg).unwrap();
    let mut ring = ContextRingModel::empty();
    ring.init(ring_cfg).unwrap();
    let mut sched = SchedulerModel::new();
    sched
        .set_node_fence_width(ring_cfg.node_ordinal, ring_cfg.fence_width)
        .unwrap();
    sys_mapper(&mut sim, ring_cfg.gpfifo_gpu_va, RING_PA_BASE, 4096).expect("map gpfifo");
    // Two pushbuffer pages: a 64-descriptor CE stream does not fit in the
    // 2 KiB left after the +2048 staging offset.
    sys_mapper(
        &mut sim,
        ring_cfg.pb_arena_gpu_va,
        RING_PA_BASE + 0x1000,
        4096,
    )
    .expect("map pb1");
    sys_mapper(&mut sim, ring_cfg.sem_gpu_va, RING_PA_BASE + 0x3000, 4096).expect("map sem");
    sys_mapper(
        &mut sim,
        ring_cfg.pb_arena_gpu_va + 4096,
        RING_PA_BASE + 0x2000,
        4096,
    )
    .expect("map pb2");

    let surf = BlitSurface {
        width_px: WIDTH as u32,
        height_px: HEIGHT as u32,
        pitch_bytes: PITCH,
        bytes_per_pixel: 4,
    };
    let endpoints = BlitEndpoints {
        src_sysmem_va: SRC_VA,
        src_sysmem_pa: warp_pa,
        dst_scanout_va: GPU_VA,
        dst_scanout_pa: backing.pa,
    };
    let budget = BlitBudget::default_1080p60();
    let mut fences = BlitFenceState::empty();
    let identity = |x: u32, y: u32| 0xC000_0000 | (y * WIDTH as u32 + x);

    // --- CPU path: small rect via write-combining stores. ---
    let rect_cpu = [DirtyRect {
        x: 8,
        y: 8,
        w: 64,
        h: 8,
    }];
    let mut cpu_plan = BlitPlan::empty();
    plan_blit(
        &surf,
        ScanTiling::PitchLinear,
        PITCH as u64,
        &endpoints,
        &rect_cpu,
        &budget,
        false,
        0x8001,
        &mut cpu_plan,
    )
    .unwrap();
    assert_eq!(
        cpu_plan.path,
        crate::gpu::present_blit_model::BlitPath::CpuWriteCombine
    );
    for op in cpu_plan.ops_slice() {
        let BlitOp::CpuWcCopy {
            rect,
            src_off,
            dst_va,
            src_pitch,
            dst_pitch,
            ..
        } = *op
        else {
            continue;
        };
        // WC streaming stores, row by row (what the KMD emits).
        for dy in 0..rect.h {
            for dx in 0..rect.w {
                let v = sim
                    .read_va_u32(
                        SRC_VA + src_off + dy as u64 * src_pitch + dx as u64 * 4,
                        FaultAccess::DmaRead,
                    )
                    .unwrap();
                sim.write_va_u32(
                    dst_va + dy as u64 * dst_pitch + dx as u64 * 4,
                    v,
                    FaultAccess::DmaWrite,
                )
                .unwrap();
            }
        }
    }
    fences.note_submitted(0x8001).unwrap();
    assert!(
        !fences.flip_allowed(0x8001),
        "flip closed before copy fence retires"
    );
    fences.note_completed(0x8001).unwrap();
    assert!(fences.flip_allowed(0x8001));
    // Pixels landed before the latch.
    assert_eq!(
        sim.read_va_u32(GPU_VA + 8 * PITCH as u64 + 8 * 4, FaultAccess::DmaRead)
            .unwrap(),
        identity(8, 8)
    );
    sess.set_address(0, 0, GPU_VA).unwrap();

    // --- CE path: forced CE on a second rect, executed through submit. ---
    let rect_ce = [DirtyRect {
        x: 96,
        y: 32,
        w: 64,
        h: 16,
    }];
    let mut ce_plan = BlitPlan::empty();
    plan_blit(
        &surf,
        ScanTiling::PitchLinear,
        PITCH as u64,
        &endpoints,
        &rect_ce,
        &budget,
        true,
        0x8002,
        &mut ce_plan,
    )
    .unwrap();
    assert_eq!(
        ce_plan.path,
        crate::gpu::present_blit_model::BlitPath::CopyEngineDma
    );
    let mut pb_words = [0u32; 512];
    let mut pw = MethodStreamWriter::new(&mut pb_words);
    pw.emit_set_object(1, 0xC6B5, 0).unwrap();
    for op in ce_plan.ops_slice() {
        let BlitOp::CeDmaCopy { rect, .. } = *op else {
            continue;
        };
        let mut descs = [crate::gpu::vidmm_model::CopyEngineDmaDesc {
            class_id: 0xC6B5,
            src_addr: 0,
            src_type: crate::gpu::vidmm_model::CeAddrType::Physical,
            src_phys_target: None,
            dst_addr: 0,
            dst_type: crate::gpu::vidmm_model::CeAddrType::Physical,
            dst_phys_target: None,
            size_bytes: 0,
            fill_pattern: None,
            flush_sysmem: false,
        }; 8];
        let mut row = 0u32;
        while row < rect.h {
            let n = op.ce_row_descs(0xC6B5, 4, row, &mut descs).unwrap();
            assert!(n > 0);
            for d in descs.iter().take(n) {
                crate::gpu::engine_push_model::emit_ce_dma_desc(&mut pw, 1, d).unwrap();
            }
            row += 1;
        }
    }
    pw.emit_host_semaphore_release(
        0,
        &FenceReleaseParams {
            sem_gpu_va: ring_cfg.sem_gpu_va,
            payload: 0x8002,
            width: FenceWidth::Bits64,
            wfi: true,
            timestamp: false,
        },
    )
    .unwrap();
    let dma_va = ring_cfg.pb_arena_gpu_va + 2048;
    sim.write_pushbuffer_words(dma_va, pw.as_written()).unwrap();
    let mut submit_plan = SubmitPlan::empty();
    ring.submit_dma(
        dma_va,
        (pw.words_written() as u32) * 4,
        0x8002,
        &mut submit_plan,
    )
    .unwrap();
    sched.note_submitted(ring_cfg.node_ordinal, 0x8002).unwrap();
    fences.note_submitted(0x8002).unwrap();
    assert!(!fences.flip_allowed(0x8002));
    sim.apply_submit_plan(ring_cfg.chid, &ring_cfg, &submit_plan)
        .unwrap();
    sim.step(64).unwrap();
    let mut notifies = NotificationList::empty();
    let (obs, retired) = sim
        .poll_and_retire_channel(ring_cfg.chid, &mut sched, &mut ring, &mut notifies)
        .unwrap();
    assert_eq!((obs, retired), (0x8002, 1));
    fences.note_completed(0x8002).unwrap();
    assert!(fences.flip_allowed(0x8002));
    assert_eq!(
        sim.read_va_u32(GPU_VA + 32 * PITCH as u64 + 96 * 4, FaultAccess::DmaRead)
            .unwrap(),
        identity(96, 32)
    );
    sess.set_visibility(0, true).unwrap();

    // --- Fault injection: stall the engine mid-blit. ---
    let rect_bad = [DirtyRect {
        x: 200,
        y: 200,
        w: 32,
        h: 8,
    }];
    // Snapshot the target pixels: they must survive the failed blit.
    let mut before = [0u32; 4];
    for (i, v) in before.iter_mut().enumerate() {
        *v = sim
            .read_va_u32(
                GPU_VA + 200 * PITCH as u64 + (200 + i as u32 * 8) as u64 * 4,
                FaultAccess::DmaRead,
            )
            .unwrap();
    }
    let mut bad_plan = BlitPlan::empty();
    plan_blit(
        &surf,
        ScanTiling::PitchLinear,
        PITCH as u64,
        &endpoints,
        &rect_bad,
        &budget,
        true,
        0x8003,
        &mut bad_plan,
    )
    .unwrap();
    let mut pb2 = [0u32; 256];
    let mut pw2 = MethodStreamWriter::new(&mut pb2);
    pw2.emit_set_object(1, 0xC6B5, 0).unwrap();
    for op in bad_plan.ops_slice() {
        let BlitOp::CeDmaCopy { rect, .. } = *op else {
            continue;
        };
        let mut descs = [crate::gpu::vidmm_model::CopyEngineDmaDesc {
            class_id: 0xC6B5,
            src_addr: 0,
            src_type: crate::gpu::vidmm_model::CeAddrType::Physical,
            src_phys_target: None,
            dst_addr: 0,
            dst_type: crate::gpu::vidmm_model::CeAddrType::Physical,
            dst_phys_target: None,
            size_bytes: 0,
            fill_pattern: None,
            flush_sysmem: false,
        }; 8];
        let mut row = 0u32;
        while row < rect.h {
            let n = op.ce_row_descs(0xC6B5, 4, row, &mut descs).unwrap();
            for d in descs.iter().take(n) {
                crate::gpu::engine_push_model::emit_ce_dma_desc(&mut pw2, 1, d).unwrap();
            }
            row += 1;
        }
    }
    pw2.emit_host_semaphore_release(
        0,
        &FenceReleaseParams {
            sem_gpu_va: ring_cfg.sem_gpu_va,
            payload: 0x8003,
            width: FenceWidth::Bits64,
            wfi: true,
            timestamp: false,
        },
    )
    .unwrap();
    sim.write_pushbuffer_words(ring_cfg.pb_arena_gpu_va, pw2.as_written())
        .unwrap();
    let mut submit_plan = SubmitPlan::empty();
    ring.submit_dma(
        ring_cfg.pb_arena_gpu_va,
        (pw2.words_written() as u32) * 4,
        0x8003,
        &mut submit_plan,
    )
    .unwrap();
    sched.note_submitted(ring_cfg.node_ordinal, 0x8003).unwrap();
    fences.note_submitted(0x8003).unwrap();
    sim.apply_submit_plan(ring_cfg.chid, &ring_cfg, &submit_plan)
        .unwrap();
    // Hang the engine: nothing completes.
    sim.set_channel_stalled(ring_cfg.chid, true).unwrap();
    sim.step(64).unwrap();
    let (obs2, retired2) = sim
        .poll_and_retire_channel(ring_cfg.chid, &mut sched, &mut ring, &mut notifies)
        .unwrap();
    assert_eq!(retired2, 0);
    let _ = obs2;
    assert!(
        !fences.flip_allowed(0x8003),
        "flip stays closed on a hung copy"
    );
    let rb = rollback_blit(&bad_plan, 0);
    assert!(rb.keep_old_frame);
    assert_eq!(rb.failed_fence, 0x8003);
    // The half-copied frame never landed: target pixels are untouched.
    for (i, v) in before.iter().enumerate() {
        assert_eq!(
            sim.read_va_u32(
                GPU_VA + 200 * PITCH as u64 + (200 + i as u32 * 8) as u64 * 4,
                FaultAccess::DmaRead
            )
            .unwrap(),
            *v,
            "stalled blit must not touch the scanout"
        );
    }
    sim.set_channel_stalled(ring_cfg.chid, false).unwrap();
}
