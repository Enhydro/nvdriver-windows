use super::super::evo_channel_model::{IsoCtxDma, DMA_TARGET_VRAM};
use super::super::present_model::ScanoutSession;
use super::super::scanout_backing::{
    back_scanout_surface, is_scanout_resident, release_scanout_surface, MapError,
};
use super::*;
use crate::gpu::gmmu_ga10x::{EntryWrite, MapAttr, PageSize, PdeAperture};
use crate::gpu::sim_gpu_model::SimGpuDevice;
use crate::gpu::vidmm_model::{PagingPlan, SegmentConfig, SegmentKind, VidMmModel, MAX_SEGMENTS};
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
