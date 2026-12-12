use super::super::present_model::{PresentFormat, ScanoutError, ScanoutSession};
use super::*;
use crate::gpu::gmmu_ga10x::{
    EntryWrite, MapAttr, PageSize, PageTableBuilder, PdeAperture, PteAperture,
};
use crate::gpu::vidmm_model::{SegmentConfig, SegmentKind, VidMmModel, MAX_SEGMENTS};

const VRAM_BASE: u64 = 0x0010_0000;
const VRAM_BYTES: u64 = 16 * 1024 * 1024;

fn scanout_segments() -> [SegmentConfig; MAX_SEGMENTS] {
    [
        SegmentConfig {
            kind: SegmentKind::Vram,
            base_pa: VRAM_BASE,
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
            // Large enough to receive evicted VRAM fillers (eviction moves
            // victims here; see `allocate` -> `plan_victims_for_fit`).
            size_bytes: 16 * 1024 * 1024,
            page_size_bytes: 4096,
        },
    ]
}

fn scanout_model() -> VidMmModel {
    let mut m = VidMmModel::empty();
    m.init(scanout_segments()).unwrap();
    m
}

fn session() -> ScanoutSession {
    ScanoutSession::new(0, 2200, 1125, 1080)
}

/// 1920x1080 XRGB: pitch 7680 (64-byte aligned, 120 units), frame 8294400.
const PITCH: u32 = 7680;
const WIDTH: u16 = 1920;
const HEIGHT: u16 = 1080;
const FRAME: u64 = 8294400;
const GPU_VA: u64 = 0x0001_0000_0000;
const ALLOC_ID: u64 = 0x5343_4F55_5400_0001;

#[test]
fn scanout_backing_happy_path_vram_pinned_mapped() {
    let mut vidmm = scanout_model();
    let mut sess = session();
    let mut plan = PagingPlan::empty();
    let mut arena = [0u64; 8192];
    let mut gmmu =
        PageTableBuilder::new(&mut arena, 0x3_0000_0000, PdeAperture::SystemCoherent).unwrap();
    let mut mapper = |va: u64, pa: u64, size: u64| {
        let mut attr = MapAttr::default_vram(PageSize::K4);
        attr.aperture = PteAperture::Video;
        // Map in small chunks: each `map_range` call records every PTE
        // write, and the caller buffer only holds 64 entries.
        let mut off = 0u64;
        while off < size {
            let step = (size - off).min(32 * 4096);
            let mut chunk = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            gmmu.map_range(va + off, pa + off, step, attr, &mut chunk)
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
    assert_eq!(backing.pa, VRAM_BASE);
    assert_eq!(backing.gpu_va, GPU_VA);
    // Pinned, non-evictable, resident in VidMm.
    let rec = vidmm.allocation(ALLOC_ID).unwrap();
    assert!(rec.pinned && !rec.evictable && rec.resident);
    assert!(is_scanout_resident(&vidmm, &sess, 0, ALLOC_ID));
    // GMMU walk proves the video-aperture mapping.
    let page = gmmu.lookup(GPU_VA + 4096).unwrap().unwrap();
    assert_eq!(page.pte.aperture, PteAperture::Video);
    assert!(page.pte.valid);
    // Session gates open once resident with a latched address.
    sess.set_address(0, 0, GPU_VA).unwrap();
    sess.set_visibility(0, true).unwrap();
    assert!(sess.is_resident(0));
}

#[test]
fn scanout_backing_layout_rejections_fail_closed() {
    let mut vidmm = scanout_model();
    let mut sess = session();
    let mut plan = PagingPlan::empty();
    let mut mapper = |_: u64, _: u64, _: u64| Ok(());
    // Pitch not 64-byte aligned.
    assert_eq!(
        back_scanout_surface(
            &mut vidmm,
            &mut sess,
            0,
            ALLOC_ID,
            GPU_VA,
            0,
            100,
            WIDTH,
            HEIGHT,
            FRAME,
            PresentFormat::B8G8R8A8,
            &mut plan,
            &mut mapper
        ),
        Err(ScanoutBackingError::InvalidPitch)
    );
    // Pitch narrower than the row.
    assert_eq!(
        back_scanout_surface(
            &mut vidmm,
            &mut sess,
            0,
            ALLOC_ID,
            GPU_VA,
            0,
            64,
            WIDTH,
            HEIGHT,
            FRAME,
            PresentFormat::B8G8R8A8,
            &mut plan,
            &mut mapper
        ),
        Err(ScanoutBackingError::InvalidPitch)
    );
    // Frame larger than the allocation.
    assert_eq!(
        back_scanout_surface(
            &mut vidmm,
            &mut sess,
            0,
            ALLOC_ID,
            GPU_VA,
            0,
            PITCH,
            WIDTH,
            HEIGHT,
            4096,
            PresentFormat::B8G8R8A8,
            &mut plan,
            &mut mapper
        ),
        Err(ScanoutBackingError::InvalidSize)
    );
    // Unaligned / zero size and VA.
    assert_eq!(
        back_scanout_surface(
            &mut vidmm,
            &mut sess,
            0,
            ALLOC_ID,
            GPU_VA,
            0,
            PITCH,
            WIDTH,
            HEIGHT,
            100,
            PresentFormat::B8G8R8A8,
            &mut plan,
            &mut mapper
        ),
        Err(ScanoutBackingError::InvalidSize)
    );
    assert_eq!(
        back_scanout_surface(
            &mut vidmm,
            &mut sess,
            0,
            ALLOC_ID,
            0,
            0,
            PITCH,
            WIDTH,
            HEIGHT,
            FRAME,
            PresentFormat::B8G8R8A8,
            &mut plan,
            &mut mapper
        ),
        Err(ScanoutBackingError::MisalignedVa)
    );
    assert_eq!(
        back_scanout_surface(
            &mut vidmm,
            &mut sess,
            0,
            ALLOC_ID,
            GPU_VA + 1,
            0,
            PITCH,
            WIDTH,
            HEIGHT,
            FRAME,
            PresentFormat::B8G8R8A8,
            &mut plan,
            &mut mapper
        ),
        Err(ScanoutBackingError::MisalignedVa)
    );
    // Zero dimensions are rejected even though the pitch rule alone
    // would admit a zero-area surface.
    assert_eq!(
        back_scanout_surface(
            &mut vidmm,
            &mut sess,
            0,
            ALLOC_ID,
            GPU_VA,
            0,
            PITCH,
            0,
            HEIGHT,
            FRAME,
            PresentFormat::B8G8R8A8,
            &mut plan,
            &mut mapper
        ),
        Err(ScanoutBackingError::InvalidSize)
    );
    // ISO offset (va - base) must be 1024-byte aligned.
    assert_eq!(
        back_scanout_surface(
            &mut vidmm,
            &mut sess,
            0,
            ALLOC_ID,
            GPU_VA + 512,
            0,
            PITCH,
            WIDTH,
            HEIGHT,
            FRAME,
            PresentFormat::B8G8R8A8,
            &mut plan,
            &mut mapper
        ),
        Err(ScanoutBackingError::MisalignedVa)
    );
    // Nothing was allocated by the rejected attempts.
    assert!(vidmm.allocation(ALLOC_ID).is_none());
    assert!(!sess.is_resident(0));
}

#[test]
fn scanout_backing_survives_eviction_pressure() {
    let mut vidmm = scanout_model();
    let mut sess = session();
    let mut plan = PagingPlan::empty();
    // Fill most of VRAM with a few large evictable allocations first
    // (few records, so the allocation table itself never fills). Ten
    // megabytes of fill plus the ~8 MiB scanout exceeds the 16 MiB segment,
    // so backing the surface must evict fillers — never the pinned scanout.
    for i in 0..10u64 {
        let mut p = PagingPlan::empty();
        let req = AllocRequest {
            alloc_id: 100 + i,
            size_bytes: 1024 * 1024,
            alignment: 4096,
            preferred_segment: SegmentKind::Vram,
            pinned: false,
            evictable: true,
            gpu_va: 0x3000_0000 + i * 0x10_0000,
        };
        vidmm.allocate(req, false, &mut p).unwrap();
    }
    // Back the scanout surface under pressure.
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
    assert_eq!(backing.alloc_id, ALLOC_ID);
    // The pinned scanout allocation is never an eviction victim, no matter
    // how often the picker runs.
    for _ in 0..32 {
        let victim = vidmm.pick_eviction_victim(SegmentKind::Vram);
        assert_ne!(victim, Some(ALLOC_ID));
    }
    assert!(is_scanout_resident(&vidmm, &sess, 0, ALLOC_ID));
    // And the session gate stays open through pressure.
    sess.set_address(0, 0, GPU_VA).unwrap();
}

#[test]
fn scanout_backing_mapper_failure_frees_allocation() {
    let mut vidmm = scanout_model();
    let mut sess = session();
    let mut plan = PagingPlan::empty();
    let mut mapper = |_: u64, _: u64, _: u64| Err(MapError::Overlap);
    assert_eq!(
        back_scanout_surface(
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
            &mut mapper
        ),
        Err(ScanoutBackingError::Map(MapError::Overlap))
    );
    // No pinned-but-unmapped VRAM leaks; session stays non-resident.
    assert!(vidmm.allocation(ALLOC_ID).is_none());
    assert!(!sess.is_resident(0));
}

#[test]
fn scanout_backing_release_unmaps_and_clears_residency() {
    let mut vidmm = scanout_model();
    let mut sess = session();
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
    sess.set_address(0, 0, GPU_VA).unwrap();
    let mut unmapped = [(0u64, 0u64); 4];
    let mut n = 0usize;
    let mut unmapper = |va: u64, size: u64| {
        if n < unmapped.len() {
            unmapped[n] = (va, size);
            n += 1;
            Ok(())
        } else {
            Err(MapError::OutOfRange)
        }
    };
    release_scanout_surface(&mut vidmm, &mut sess, 0, &backing, &mut unmapper).unwrap();
    assert_eq!((unmapped[0].0, unmapped[0].1), (GPU_VA, FRAME));
    assert!(vidmm.allocation(ALLOC_ID).is_none());
    assert!(!is_scanout_resident(&vidmm, &sess, 0, ALLOC_ID));
    // The session gate closes again after release.
    assert_eq!(
        sess.set_address(0, 0, GPU_VA),
        Err(ScanoutError::NotResident)
    );
}

#[test]
fn scanout_backing_evict_and_reresident_retry_path() {
    let mut vidmm = scanout_model();
    let mut sess = session();
    let mut plan = PagingPlan::empty();
    let mut mapper = |_: u64, _: u64, _: u64| Ok(());
    back_scanout_surface(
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
    // VidMm reports the eviction; the session gate closes (retryable,
    // never a wedged flip).
    sess.note_resident(0, false).unwrap();
    assert!(!is_scanout_resident(&vidmm, &sess, 0, ALLOC_ID));
    assert_eq!(
        sess.queue_flip(
            0,
            super::super::present_model::FlipRequest {
                present_id: 7,
                address: GPU_VA,
                segment: 0,
                pitch_bytes: PITCH,
                format: super::super::present_model::PresentFormat::X8R8G8B8,
            },
            1
        ),
        Err(ScanoutError::NotResident)
    );
    // Pages back in: the gate reopens without rebuilding anything.
    sess.note_resident(0, true).unwrap();
    sess.set_address(0, 0, GPU_VA).unwrap();
    assert!(is_scanout_resident(&vidmm, &sess, 0, ALLOC_ID));
}

/// Pre-refactor 4-Bpp contract, kept verbatim for the differential pin.
fn legacy_validate_scanout_layout(
    pitch_bytes: u32,
    width_px: u16,
    height_px: u16,
    size_bytes: u64,
) -> Result<(), ScanoutBackingError> {
    if width_px == 0 || height_px == 0 {
        return Err(ScanoutBackingError::InvalidSize);
    }
    if pitch_bytes & (SCANOUT_PITCH_ALIGN - 1) != 0 {
        return Err(ScanoutBackingError::InvalidPitch);
    }
    let units = pitch_bytes >> 6;
    if units == 0 || units > SCANOUT_PITCH_UNITS_MAX {
        return Err(ScanoutBackingError::InvalidPitch);
    }
    let row = (width_px as u32)
        .checked_mul(4)
        .ok_or(ScanoutBackingError::InvalidPitch)?;
    if pitch_bytes < row {
        return Err(ScanoutBackingError::InvalidPitch);
    }
    if size_bytes == 0 || size_bytes & (SCANOUT_VA_ALIGN - 1) != 0 {
        return Err(ScanoutBackingError::InvalidSize);
    }
    let frame = (pitch_bytes as u64)
        .checked_mul(height_px as u64)
        .ok_or(ScanoutBackingError::InvalidSize)?;
    if size_bytes < frame {
        return Err(ScanoutBackingError::InvalidSize);
    }
    Ok(())
}

#[test]
fn validate_scanout_layout_matches_legacy_differential_grid() {
    // [V] The ScanoutGeometry::validate wrapper preserves the exact old
    // 4-Bpp contract (same Ok/Err variant) over a bounded grid.
    let widths = [0u16, 1, 2, 63, 64, 1920, u16::MAX];
    let heights = [0u16, 1, 2, 1080, u16::MAX];
    let pitches = [0u32, 64, 128, 7680, 0x1fff * 64, 0x2000 * 64, u32::MAX];
    let sizes = [0u64, 4096, 8192, 8_294_400, u64::MAX];
    for &width in &widths {
        for &height in &heights {
            for &pitch in &pitches {
                for &size in &sizes {
                    assert_eq!(
                        validate_scanout_layout(pitch, width, height, size),
                        legacy_validate_scanout_layout(pitch, width, height, size),
                        "pitch={pitch} width={width} height={height} size={size}"
                    );
                }
            }
        }
    }
}
