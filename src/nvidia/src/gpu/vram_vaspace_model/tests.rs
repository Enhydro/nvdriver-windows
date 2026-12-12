use super::*;
use crate::gpu::gmmu_ga10x::{EntryWrite, PageTableBuilder, PdeAperture};
use crate::gpu::vidmm_model::SegmentKind as VidMmKind;

fn assert_tiles_cover(segment: &SegmentAllocator) {
    // [V] Tiles are sorted, contiguous, and cover the whole segment.
    let mut snapshot = [RegionInfo {
        base: 0,
        size: 0,
        allocated: false,
        reserved: false,
        id: None,
        pinned: false,
        evictable: false,
    }; MAX_SEGMENT_REGIONS];
    let count = segment.snapshot_regions(&mut snapshot);
    assert_eq!(count, segment.region_count());
    let mut cursor = segment.base();
    for tile in snapshot.iter().take(count) {
        assert_eq!(tile.base, cursor);
        assert!(tile.size > 0);
        cursor += tile.size;
    }
    assert_eq!(cursor, segment.base() + segment.size());
}

#[test]
fn rebar_visible_segment_spans_full_vram() {
    // [V] bar1_size == vram_size (ReBAR): visible spans all of VRAM and
    // allocations past 256 MiB succeed (no artificial BAR cap).
    let vram = 32u64 << 30;
    let mut memory = PhysicalMemory::new(1u64 << 32, vram, vram, 1u64 << 40, 1u64 << 30).unwrap();
    assert_eq!(memory.segment_size(PhysicalSegmentKind::VramVisible), vram);
    assert_eq!(memory.segment_size(PhysicalSegmentKind::VramInvisible), 0);
    let low = memory
        .alloc(
            PhysicalSegmentKind::VramVisible,
            (256u64) << 20,
            AllocAlign::Page4k,
            false,
            true,
        )
        .unwrap();
    assert_eq!(low.base, 1u64 << 32);
    let high = memory
        .alloc(
            PhysicalSegmentKind::VramVisible,
            (512u64) << 20,
            AllocAlign::Big64k,
            false,
            true,
        )
        .unwrap();
    assert!(high.base >= (1u64 << 32) + (256u64 << 20));
    assert_tiles_cover(memory.segment(PhysicalSegmentKind::VramVisible).unwrap());
}

#[test]
fn small_bar_splits_visible_and_invisible() {
    // [V] 256 MiB BAR: visible window is exactly the BAR, the rest is
    // invisible, and an oversized visible allocation fails closed.
    let vram = 8u64 << 30;
    let mut memory = PhysicalMemory::new(
        0x1_0000_0000,
        vram,
        256u64 << 20,
        0x2_0000_0000,
        64u64 << 20,
    )
    .unwrap();
    assert_eq!(
        memory.segment_size(PhysicalSegmentKind::VramVisible),
        256u64 << 20
    );
    assert_eq!(
        memory.segment_size(PhysicalSegmentKind::VramInvisible),
        vram - (256u64 << 20)
    );
    assert_eq!(
        memory.alloc(
            PhysicalSegmentKind::VramVisible,
            (512u64) << 20,
            AllocAlign::Page4k,
            false,
            true,
        ),
        Err(AllocError::NoSpace)
    );
    let invisible = memory
        .alloc(
            PhysicalSegmentKind::VramInvisible,
            1u64 << 30,
            AllocAlign::Huge2m,
            true,
            false,
        )
        .unwrap();
    assert_eq!(invisible.base % (2u64 << 20), 0);
    assert_tiles_cover(memory.segment(PhysicalSegmentKind::VramInvisible).unwrap());
    assert_tiles_cover(memory.segment(PhysicalSegmentKind::SysmemGart).unwrap());
}

#[test]
fn alignment_splitting_and_coalescing() {
    // [V] Alignment padding splits tiles; frees coalesce both neighbors.
    let mut segment =
        SegmentAllocator::new(PhysicalSegmentKind::VramVisible, 0x10_0000, 1u64 << 20).unwrap();
    let first = segment
        .alloc(0x1000, AllocAlign::Page4k, false, true)
        .unwrap();
    let second = segment
        .alloc(0x1000, AllocAlign::Page4k, false, true)
        .unwrap();
    let third = segment
        .alloc(0x1000, AllocAlign::Page4k, false, true)
        .unwrap();
    assert_tiles_cover(&segment);
    segment.free(second).unwrap();
    assert_eq!(segment.region_count(), 4);
    segment.free(first).unwrap();
    assert_eq!(
        segment.region_count(),
        3,
        "first hole coalesces with second"
    );
    let mut snapshot = [RegionInfo {
        base: 0,
        size: 0,
        allocated: false,
        reserved: false,
        id: None,
        pinned: false,
        evictable: false,
    }; MAX_SEGMENT_REGIONS];
    segment.snapshot_regions(&mut snapshot);
    assert_eq!(snapshot[0].size, 0x2000);
    assert!(!snapshot[0].allocated);
    segment.free(third).unwrap();
    assert_eq!(segment.region_count(), 1, "all frees coalesce to one tile");
    assert_eq!(segment.free_bytes(), segment.size());
    assert_eq!(segment.fragmentation_permille(), 0);
    assert_tiles_cover(&segment);

    // A 64 KiB-aligned request in a 4 KiB-offset hole lands aligned.
    let a = segment
        .alloc(0x1000, AllocAlign::Page4k, false, true)
        .unwrap();
    let b = segment
        .alloc(0x1000, AllocAlign::Big64k, false, true)
        .unwrap();
    assert_eq!(b.base % 65536, 0);
    assert!(b.base > a.base);
    segment.free(a).unwrap();
    segment.free(b).unwrap();
    assert_eq!(segment.region_count(), 1);
}

#[test]
fn double_free_unknown_and_pinned_eviction() {
    // [V] Double-free, unknown IDs, pinned eviction refusal, flags.
    let mut segment =
        SegmentAllocator::new(PhysicalSegmentKind::SysmemGart, 0x20_0000, 1u64 << 20).unwrap();
    let pinned = segment
        .alloc(0x4000, AllocAlign::Page4k, true, false)
        .unwrap();
    assert_eq!(segment.try_evict(pinned), Err(AllocError::Pinned));
    assert_eq!(segment.free_bytes(), segment.size() - 0x4000);
    segment.free(pinned).unwrap();
    assert_eq!(segment.free(pinned), Err(AllocError::DoubleFree));
    assert_eq!(
        segment.free(AllocationHandle {
            id: 9999,
            kind: PhysicalSegmentKind::SysmemGart,
            base: 0,
            size: 0,
            pinned: false,
            evictable: false,
        }),
        Err(AllocError::UnknownAllocation)
    );
    assert_eq!(
        segment.alloc(0x1000, AllocAlign::Page4k, true, true),
        Err(AllocError::InvalidFlags)
    );
    assert_eq!(
        segment.alloc(0, AllocAlign::Page4k, false, true),
        Err(AllocError::InvalidSize)
    );
    assert_eq!(
        segment.alloc(0x1000, AllocAlign::Huge2m, false, true),
        Err(AllocError::InvalidAlignment),
        "2 MiB alignment exceeds a 1 MiB segment"
    );
    let evictable = segment
        .alloc(0x1000, AllocAlign::Page4k, false, true)
        .unwrap();
    assert_eq!(segment.try_evict(evictable), Ok(()));
    assert_tiles_cover(&segment);
}

#[test]
fn table_full_before_space_exhaustion() {
    // [V] Tile-table capacity fails closed with TableFull while free
    // bytes remain (splitting needs one extra tile per allocation).
    let mut segment =
        SegmentAllocator::new(PhysicalSegmentKind::VramInvisible, 0, 4096 * 128).unwrap();
    let mut handles = [None; 40];
    let mut last_err = None;
    for slot in handles.iter_mut() {
        match segment.alloc(4096, AllocAlign::Page4k, false, true) {
            Ok(handle) => *slot = Some(handle),
            Err(err) => {
                last_err = Some(err);
                break;
            }
        }
    }
    assert_eq!(last_err, Some(AllocError::TableFull));
    assert!(segment.free_bytes() > 0);
    assert_tiles_cover(&segment);
}

#[test]
fn fragmentation_accounting() {
    // [V] Fragmentation permille reflects free-minus-largest over free.
    let mut segment = SegmentAllocator::new(PhysicalSegmentKind::VramVisible, 0, 0x10_000).unwrap();
    let a = segment
        .alloc(0x1000, AllocAlign::Page4k, false, true)
        .unwrap();
    let b = segment
        .alloc(0x1000, AllocAlign::Page4k, false, true)
        .unwrap();
    let _c = segment
        .alloc(0x1000, AllocAlign::Page4k, false, true)
        .unwrap();
    segment.free(b).unwrap();
    // Free: [a hole 4 KiB][tail from 12 KiB = 52 KiB] -> largest 52 KiB of 56 KiB.
    assert_eq!(segment.free_bytes(), 0xE000);
    assert_eq!(segment.largest_free_bytes(), 0xC000 + 0x1000);
    let expected = ((0xE000u64 - 0xD000) * 1000) / 0xE000;
    assert_eq!(u64::from(segment.fragmentation_permille()), expected);
    segment.free(a).unwrap();
    assert_tiles_cover(&segment);
}

#[test]
fn va_guard_alignment_overlap_and_free() {
    // [V] Guard range, big-page alignment, overlap rejection, bounds.
    let va_size = GA10X_VA_LIMIT;
    let mut va = VaAllocator::new(va_size, DEFAULT_VA_GUARD_END, VaPageMode::Big64k).unwrap();
    assert_eq!(
        va.alloc_at(
            DEFAULT_VA_GUARD_END - 0x1_0000,
            0x1_0000,
            AllocAlign::Page4k
        ),
        Err(AllocError::GuardViolation)
    );
    let first = va.alloc(0x1000, AllocAlign::Page4k).unwrap();
    assert!(first.va >= DEFAULT_VA_GUARD_END);
    assert_eq!(
        first.va % 65536,
        0,
        "big-page mode aligns allocations to 64 KiB"
    );
    assert_eq!(
        first.size, 65536,
        "size rounds up to the big-page granularity"
    );
    assert_eq!(first.page_size, PageSize::K64);
    assert_eq!(
        va.alloc_at(first.va, 0x1000, AllocAlign::Page4k),
        Err(AllocError::Overlap)
    );
    assert_eq!(
        va.alloc_at(0, 0x1000, AllocAlign::Page4k),
        Err(AllocError::GuardViolation)
    );
    let second = va
        .alloc_at(first.va + 0x10_0000, 0x2_0000, AllocAlign::Big64k)
        .unwrap();
    assert_eq!(va.lookup(second.id).map(|alloc| alloc.va), Some(second.va));
    assert_eq!(
        va.alloc_at(va_size - 0x1_0000, 0x2_0000, AllocAlign::Page4k),
        Err(AllocError::OutOfRange)
    );
    assert_eq!(
        va.alloc_at(first.va + 0x30_0000, 0x1000, AllocAlign::Huge2m),
        Err(AllocError::InvalidAlignment),
        "address not 2 MiB aligned for a huge request in big-page mode"
    );
    va.free(second.id).unwrap();
    assert_eq!(va.free(second.id), Err(AllocError::DoubleFree));
    assert_eq!(va.free(9999), Err(AllocError::UnknownAllocation));
    assert_eq!(va.active_count(), 1);
}

#[test]
fn va_small_mode_and_first_fit_reuse() {
    // [V] 4 KiB mode: first-fit reuses a freed hole at its exact start.
    let mut va = VaAllocator::new(1u64 << 40, 0x10_0000, VaPageMode::Small4k).unwrap();
    let a = va.alloc(0x4000, AllocAlign::Page4k).unwrap();
    let b = va.alloc(0x4000, AllocAlign::Page4k).unwrap();
    assert_eq!(b.va, a.va + 0x4000);
    va.free(a.id).unwrap();
    let c = va.alloc(0x2000, AllocAlign::Page4k).unwrap();
    assert_eq!(c.va, a.va);
    assert_eq!(c.page_size, PageSize::K4);
}

#[test]
fn vidmm_config_and_gmmu_map_seam() {
    // [V] Segment configs map to vidmm kinds; plan_map_into_gmmu drives
    // the existing gmmu builder and reports overlap on remap.
    let mut memory = PhysicalMemory::new(
        0x1_0000_0000,
        1u64 << 30,
        256u64 << 20,
        0x2_0000_0000,
        64u64 << 20,
    )
    .unwrap();
    let visible_cfg = memory
        .vidmm_config(PhysicalSegmentKind::VramVisible, 4096)
        .unwrap();
    assert_eq!(visible_cfg.kind, VidMmKind::CpuVisibleAperture);
    assert_eq!(visible_cfg.size_bytes, 256u64 << 20);
    let invisible_cfg = memory
        .vidmm_config(PhysicalSegmentKind::VramInvisible, 4096)
        .unwrap();
    assert_eq!(invisible_cfg.kind, VidMmKind::Vram);
    assert_eq!(
        memory
            .vidmm_config(PhysicalSegmentKind::SysmemGart, 4096)
            .unwrap()
            .kind,
        VidMmKind::SystemMemory
    );

    extern crate alloc;
    use alloc::vec;
    let mut va = VaAllocator::new(GA10X_VA_LIMIT, 0x10_0000, VaPageMode::Small4k).unwrap();
    let allocation = va.alloc(0x2000, AllocAlign::Page4k).unwrap();
    let phys = memory
        .alloc(
            PhysicalSegmentKind::VramVisible,
            0x2000,
            AllocAlign::Page4k,
            true,
            false,
        )
        .unwrap();
    let mut arena = vec![0u64; 512 * 16];
    let mut builder =
        PageTableBuilder::new(&mut arena, 0x10_0000, PdeAperture::SystemCoherent).unwrap();
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let written = va
        .plan_map_into_gmmu(&mut builder, &allocation, phys.base, &mut writes)
        .unwrap();
    assert!(written > 0);
    assert_eq!(
        va.plan_map_into_gmmu(&mut builder, &allocation, phys.base, &mut writes),
        Err(AllocError::Gmmu(GmmuError::Overlap))
    );
}

#[test]
fn visible_invisible_split_geometry() {
    // [V] ReBAR: bar1 == vram -> all visible. Small BAR: remainder invisible.
    assert_eq!(
        visible_invisible_sizes(32u64 << 30, 32u64 << 30),
        (32u64 << 30, 0)
    );
    assert_eq!(
        visible_invisible_sizes(8u64 << 30, 256u64 << 20),
        (256u64 << 20, (8u64 << 30) - (256u64 << 20))
    );
    assert_eq!(visible_invisible_sizes(1024, 4096), (1024, 0));
    assert_eq!(visible_invisible_sizes(1024, 0), (0, 1024));
}

#[test]
fn alignment_for_size_classes() {
    // [V] Largest dividing alignment class wins; zero/odd sizes -> 4 KiB.
    assert_eq!(alignment_for_size(0), AllocAlign::Page4k);
    assert_eq!(alignment_for_size(0x1000), AllocAlign::Page4k);
    assert_eq!(alignment_for_size(0x1_0001), AllocAlign::Page4k);
    assert_eq!(alignment_for_size(0x2_0000), AllocAlign::Big64k);
    assert_eq!(alignment_for_size(0x20_0000), AllocAlign::Huge2m);
    assert_eq!(alignment_for_size(0x40_0000), AllocAlign::Huge2m);
}

#[test]
fn deterministic_allocation_sequence() {
    // [V] Identical operation sequences produce identical handles.
    fn run() -> (AllocationHandle, AllocationHandle) {
        let mut segment =
            SegmentAllocator::new(PhysicalSegmentKind::VramVisible, 0x10_0000, 1u64 << 21).unwrap();
        let a = segment
            .alloc(0x3000, AllocAlign::Big64k, false, true)
            .unwrap();
        let b = segment
            .alloc(0x1000, AllocAlign::Page4k, true, false)
            .unwrap();
        segment.free(a).unwrap();
        let c = segment
            .alloc(0x2000, AllocAlign::Page4k, false, true)
            .unwrap();
        (b, c)
    }
    let (b_a, c_a) = run();
    let (b_b, c_b) = run();
    assert_eq!(b_a, b_b);
    assert_eq!(c_a, c_b);
    assert_eq!(c_a.base % 4096, 0);
}

// ---------------------------------------------------------------------------
// Scanout surface placement + geometry (G5-5) tests [V]
// ---------------------------------------------------------------------------

fn geometry_1080p_pitch() -> ScanoutGeometry {
    ScanoutGeometry {
        width: 1920,
        height: 1080,
        bytes_per_pixel: 4,
        pitch_bytes: 7680,
        layout: ScanoutLayout::Pitch,
    }
}

fn memory_1g() -> PhysicalMemory {
    PhysicalMemory::new(
        0x1_0000_0000,
        1u64 << 30,
        256u64 << 20,
        0x2_0000_0000,
        1u64 << 30,
    )
    .unwrap()
}

#[test]
fn scanout_pitch_and_frame_size_1080p() {
    // [V] Canonical first-modeset surface: 1920x1080x32 -> 7680-byte
    // pitch (120 x 64 B), 8,294,400-byte frame; zero/overflow fail closed.
    assert_eq!(scanout_pitch_for_width(1920, SCANOUT_BPP_XRGB32), Ok(7680));
    assert_eq!(scanout_pitch_for_width(1920, 4), Ok(7680));
    assert_eq!(scanout_pitch_for_width(1366, 4), Ok(5504));
    assert_eq!(
        scanout_frame_bytes(geometry_1080p_pitch()),
        Ok(7680u64 * 1080)
    );
    assert_eq!(scanout_pitch_for_width(0, 4), Err(AllocError::InvalidSize));
    assert_eq!(
        scanout_pitch_for_width(1920, 0),
        Err(AllocError::InvalidSize)
    );
    assert_eq!(
        scanout_pitch_for_width(u32::MAX, 1u64 << 40),
        Err(AllocError::Overflow)
    );
    // (2^32-1)^2 still fits u64, so the maximal geometry reports its
    // exact size; the checked multiply stays as defense in depth.
    assert_eq!(
        scanout_frame_bytes(ScanoutGeometry {
            pitch_bytes: u32::MAX,
            height: u32::MAX,
            ..geometry_1080p_pitch()
        }),
        Ok(18446744065119617025)
    );
}

#[test]
fn scanout_layout_support_matrix() {
    // [V] Ampere scanout is pitch-only (block-linear fails closed);
    // Blackwell accepts both layouts.
    assert!(scanout_layout_supported(
        ScanoutArch::Ampere,
        ScanoutLayout::Pitch
    ));
    assert!(!scanout_layout_supported(
        ScanoutArch::Ampere,
        ScanoutLayout::BlockLinear
    ));
    assert!(scanout_layout_supported(
        ScanoutArch::Blackwell,
        ScanoutLayout::Pitch
    ));
    assert!(scanout_layout_supported(
        ScanoutArch::Blackwell,
        ScanoutLayout::BlockLinear
    ));
}

#[test]
fn scanout_placement_rules() {
    // [V] Scanout lives in pinned, non-evictable VRAM (visible or
    // invisible); GART, evictable/unpinned, and misaligned placements
    // are rejected.
    let mut memory = memory_1g();
    for kind in [
        PhysicalSegmentKind::VramVisible,
        PhysicalSegmentKind::VramInvisible,
    ] {
        let handle = memory
            .alloc(kind, 9u64 << 20, AllocAlign::Page4k, true, false)
            .unwrap();
        assert_eq!(validate_scanout_placement(&handle), Ok(()));
        assert_tiles_cover(memory.segment(kind).unwrap());
    }
    let gart = memory
        .alloc(
            PhysicalSegmentKind::SysmemGart,
            9u64 << 20,
            AllocAlign::Page4k,
            true,
            false,
        )
        .unwrap();
    assert_eq!(
        validate_scanout_placement(&gart),
        Err(AllocError::UnsupportedSegment)
    );
    let evictable = memory
        .alloc(
            PhysicalSegmentKind::VramVisible,
            1u64 << 20,
            AllocAlign::Page4k,
            false,
            true,
        )
        .unwrap();
    assert_eq!(
        validate_scanout_placement(&evictable),
        Err(AllocError::InvalidFlags)
    );
    // Manually-constructed handles probe the flag/alignment edges the
    // page-aligned allocator cannot produce.
    let unpinned = AllocationHandle {
        id: 90,
        kind: PhysicalSegmentKind::VramVisible,
        base: 0x1_0000_0000,
        size: 9u64 << 20,
        pinned: false,
        evictable: false,
    };
    assert_eq!(
        validate_scanout_placement(&unpinned),
        Err(AllocError::InvalidFlags)
    );
    let misaligned = AllocationHandle {
        base: 0x1_0000_0100,
        pinned: true,
        ..unpinned
    };
    assert_eq!(
        validate_scanout_placement(&misaligned),
        Err(AllocError::InvalidAlignment)
    );
}

#[test]
fn scanout_bind_validates_geometry() {
    // [V] Bind checks layout, placement, pitch alignment/coverage, and
    // frame fit; the record starts non-resident and flips explicitly.
    let mut memory = memory_1g();
    let handle = memory
        .alloc(
            PhysicalSegmentKind::VramInvisible,
            9u64 << 20,
            AllocAlign::Page4k,
            true,
            false,
        )
        .unwrap();
    let mut alloc =
        ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, geometry_1080p_pitch()).unwrap();
    assert_eq!(alloc.base, handle.base);
    assert!(!alloc.is_resident());
    alloc.set_resident(true);
    assert!(alloc.is_resident());
    assert!(alloc.is_programmable());

    let block = ScanoutGeometry {
        layout: ScanoutLayout::BlockLinear,
        ..geometry_1080p_pitch()
    };
    assert_eq!(
        ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, block),
        Err(AllocError::UnsupportedLayout)
    );
    assert!(ScanoutAlloc::bind(ScanoutArch::Blackwell, &handle, block).is_ok());

    let unaligned_pitch = ScanoutGeometry {
        pitch_bytes: 7681,
        ..geometry_1080p_pitch()
    };
    assert_eq!(
        ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, unaligned_pitch),
        Err(AllocError::InvalidAlignment)
    );
    let short_pitch = ScanoutGeometry {
        pitch_bytes: 7616,
        ..geometry_1080p_pitch()
    };
    assert_eq!(
        ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, short_pitch),
        Err(AllocError::InvalidSize)
    );
    let small = memory
        .alloc(
            PhysicalSegmentKind::VramInvisible,
            1u64 << 20,
            AllocAlign::Page4k,
            true,
            false,
        )
        .unwrap();
    assert_eq!(
        ScanoutAlloc::bind(ScanoutArch::Ampere, &small, geometry_1080p_pitch()),
        Err(AllocError::InvalidSize)
    );
    let zero_height = ScanoutGeometry {
        height: 0,
        ..geometry_1080p_pitch()
    };
    assert_eq!(
        ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, zero_height),
        Err(AllocError::InvalidSize)
    );
}

#[test]
fn scanout_geometry_validate_is_shared_with_bind_and_planner() {
    // [V] The u32/bpp geometry contract rejects the same shapes in
    // `validate()`, `bind()`, and the S2 registration planner; the
    // planner re-validates a bypassed literal record.
    let good = geometry_1080p_pitch();
    assert_eq!(good.validate(), Ok(()));
    assert_eq!(
        ScanoutGeometry { width: 0, ..good }.validate(),
        Err(AllocError::InvalidSize)
    );
    assert_eq!(
        ScanoutGeometry { height: 0, ..good }.validate(),
        Err(AllocError::InvalidSize)
    );
    assert_eq!(
        ScanoutGeometry {
            bytes_per_pixel: 0,
            ..good
        }
        .validate(),
        Err(AllocError::InvalidSize)
    );
    assert_eq!(
        ScanoutGeometry {
            pitch_bytes: 0,
            ..good
        }
        .validate(),
        Err(AllocError::InvalidSize)
    );
    assert_eq!(
        ScanoutGeometry {
            pitch_bytes: 7681,
            ..good
        }
        .validate(),
        Err(AllocError::InvalidAlignment)
    );
    assert_eq!(
        ScanoutGeometry {
            pitch_bytes: 64,
            ..good
        }
        .validate(),
        Err(AllocError::InvalidSize)
    );

    let mut memory = memory_1g();
    let handle = memory
        .alloc(
            PhysicalSegmentKind::VramVisible,
            9u64 << 20,
            AllocAlign::Page4k,
            true,
            false,
        )
        .unwrap();
    assert!(ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, good).is_ok());
    assert_eq!(
        ScanoutAlloc::bind(
            ScanoutArch::Ampere,
            &handle,
            ScanoutGeometry {
                pitch_bytes: 64,
                ..good
            }
        ),
        Err(AllocError::InvalidSize)
    );
    assert_eq!(
        ScanoutAlloc::bind(
            ScanoutArch::Ampere,
            &handle,
            ScanoutGeometry {
                pitch_bytes: 7681,
                ..good
            }
        ),
        Err(AllocError::InvalidAlignment)
    );

    // A literal record can bypass `bind`; the planner must re-validate.
    let bypass = ScanoutAlloc {
        id: 1,
        kind: handle.kind,
        base: handle.base,
        size: handle.size,
        geometry: ScanoutGeometry {
            pitch_bytes: 64,
            ..good
        },
        resident: false,
    };
    let err = crate::gpu::display::scanout_presenter::ScanoutPresenter::plan_registration_backing(
        &bypass,
        handle.base,
        0x2000_0000,
        crate::gpu::display::present_model::PresentFormat::B8G8R8A8,
    )
    .unwrap_err();
    assert_eq!(
        err,
        crate::gpu::display::scanout_presenter::PresenterError::Alloc(AllocError::InvalidSize)
    );
}

#[test]
fn scanout_iso_offset_contract() {
    // [V] The ISO byte offset is surface base minus the RM-owned
    // context-DMA base, still honoring the 1024-byte alignment and the
    // sub-2^40 range of the SET_OFFSET method word.
    let mut memory = memory_1g();
    let handle = memory
        .alloc(
            PhysicalSegmentKind::VramVisible,
            9u64 << 20,
            AllocAlign::Page4k,
            true,
            false,
        )
        .unwrap();
    let alloc = ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, geometry_1080p_pitch()).unwrap();
    assert_eq!(alloc.iso_offset_from(0x1_0000_0000), Ok(0));
    assert_eq!(alloc.iso_offset_from(handle.base), Ok(0));
    assert_eq!(
        alloc.iso_offset_from(handle.base + 0x1000),
        Err(AllocError::OutOfRange)
    );
    assert_eq!(
        alloc.iso_offset_from(handle.base - 0x100),
        Err(AllocError::InvalidAlignment)
    );
    let high = AllocationHandle {
        base: SCANOUT_MAX_OFFSET,
        ..handle
    };
    let high_alloc =
        ScanoutAlloc::bind(ScanoutArch::Ampere, &high, geometry_1080p_pitch()).unwrap();
    assert_eq!(high_alloc.iso_offset_from(0), Err(AllocError::OutOfRange));
}

#[test]
fn scanout_teardown_coalesces_tiles() {
    // [V] Freeing the scanout allocation and its neighbor restores one
    // free tile and the full segment byte count (teardown restores).
    let mut memory = memory_1g();
    let scanout = memory
        .alloc(
            PhysicalSegmentKind::VramInvisible,
            9u64 << 20,
            AllocAlign::Page4k,
            true,
            false,
        )
        .unwrap();
    let neighbor = memory
        .alloc(
            PhysicalSegmentKind::VramInvisible,
            1u64 << 20,
            AllocAlign::Page4k,
            false,
            true,
        )
        .unwrap();
    let segment = memory
        .segment_mut(PhysicalSegmentKind::VramInvisible)
        .unwrap();
    let size = segment.size();
    segment.free(scanout).unwrap();
    segment.free(neighbor).unwrap();
    assert_eq!(segment.region_count(), 1);
    assert_eq!(segment.free_bytes(), size);
    assert_eq!(segment.largest_free_bytes(), size);
    assert_tiles_cover(segment);
}

// ---------------------------------------------------------------------------
// Fixed physical reservations (S2 step-1 seam) tests [V]
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct TestRng(u64);

impl TestRng {
    fn next(&mut self) -> u64 {
        // Numerical Recipes 64-bit LCG; deterministic, no external crates.
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        if n == 0 {
            return 0;
        }
        (self.next() >> 33) as usize % n
    }
}

fn tiles_of(segment: &SegmentAllocator) -> ([RegionInfo; MAX_SEGMENT_REGIONS], usize) {
    let mut tiles = [RegionInfo {
        base: 0,
        size: 0,
        allocated: false,
        reserved: false,
        id: None,
        pinned: false,
        evictable: false,
    }; MAX_SEGMENT_REGIONS];
    let count = segment.snapshot_regions(&mut tiles);
    (tiles, count)
}

fn allocator_state(
    segment: &SegmentAllocator,
) -> (
    [RegionInfo; MAX_SEGMENT_REGIONS],
    usize,
    u64,
    u64,
    usize,
    u64,
) {
    let (tiles, count) = tiles_of(segment);
    (
        tiles,
        count,
        segment.free_bytes(),
        segment.largest_free_bytes(),
        segment.reservation_count(),
        segment.reserved_bytes(),
    )
}

fn ranges_overlap(a_base: u64, a_size: u64, b_base: u64, b_size: u64) -> bool {
    a_base < b_base.saturating_add(b_size) && b_base < a_base.saturating_add(a_size)
}

fn assert_reservation_accounting(segment: &SegmentAllocator) {
    // [V] Tile chain exact cover, reservations and allocations disjoint,
    // and free/reserved/allocated bytes sum to the segment size.
    assert_tiles_cover(segment);
    let (tiles, count) = tiles_of(segment);
    let mut reserved_tiles = 0usize;
    let mut reserved_bytes = 0u64;
    let mut allocated_bytes = 0u64;
    let mut previous_free = false;
    for tile in tiles.iter().take(count) {
        if tile.reserved {
            assert!(!tile.allocated);
            assert!(tile.id.is_some());
            assert!(!tile.pinned && !tile.evictable);
            reserved_tiles += 1;
            reserved_bytes = reserved_bytes.saturating_add(tile.size);
            previous_free = false;
        } else if tile.allocated {
            assert!(tile.id.is_some());
            allocated_bytes = allocated_bytes.saturating_add(tile.size);
            previous_free = false;
        } else {
            assert!(tile.id.is_none());
            assert!(!previous_free, "adjacent free tiles must coalesce");
            previous_free = true;
        }
    }
    assert_eq!(reserved_tiles, segment.reservation_count());
    assert_eq!(reserved_bytes, segment.reserved_bytes());
    assert_eq!(
        segment.free_bytes() + reserved_bytes + allocated_bytes,
        segment.size()
    );
}

fn pick_slot<T: Copy>(slots: &[Option<T>], rng: &mut TestRng) -> Option<usize> {
    let count = slots.iter().flatten().count();
    if count == 0 {
        return None;
    }
    let target = rng.below(count);
    let mut seen = 0usize;
    for (idx, slot) in slots.iter().enumerate() {
        if slot.is_some() {
            if seen == target {
                return Some(idx);
            }
            seen += 1;
        }
    }
    None
}

#[test]
fn reservation_is_skipped_and_release_restores_segment() {
    // [V] A reserved span is never allocated; free/release restores one
    // tile and the full byte count.
    let base = 0x1_0000_0000;
    let mut segment =
        SegmentAllocator::new(PhysicalSegmentKind::VramVisible, base, 64u64 << 20).unwrap();
    let reservation = segment.reserve(base + (16 << 20), 8 << 20).unwrap();
    assert_eq!(reservation.id, 1);
    assert_eq!(segment.reservation_count(), 1);
    assert_eq!(segment.reserved_bytes(), 8 << 20);
    assert_eq!(segment.free_bytes(), 56 << 20);
    assert_reservation_accounting(&segment);

    let first = segment
        .alloc(16 << 20, AllocAlign::Page4k, true, false)
        .unwrap();
    assert_eq!(first.base, base);
    let second = segment
        .alloc(8 << 20, AllocAlign::Page4k, true, false)
        .unwrap();
    assert_eq!(second.base, base + (24 << 20));
    assert!(!ranges_overlap(
        second.base,
        second.size,
        reservation.base,
        reservation.size
    ));
    assert_reservation_accounting(&segment);

    segment.free(first).unwrap();
    segment.free(second).unwrap();
    segment.release_reservation(reservation).unwrap();
    assert_eq!(segment.region_count(), 1);
    assert_eq!(segment.free_bytes(), 64 << 20);
    assert_eq!(segment.reservation_count(), 0);
    assert_reservation_accounting(&segment);
}

#[test]
fn physical_memory_reserve_selects_segments_and_free_wrapper() {
    // [V] reserve() finds the containing segment, the reason is carried
    // in the handle, a cross-boundary range fails closed, and free() is
    // the undo wrapper for allocations.
    let vram_base = 0x1_0000_0000;
    let vram_size = 1u64 << 30;
    let bar1 = 256u64 << 20;
    let gart_base = 0x2_0000_0000;
    let gart_size = 64u64 << 20;
    let mut memory = PhysicalMemory::new(vram_base, vram_size, bar1, gart_base, gart_size).unwrap();

    let visible = memory
        .reserve(ReserveKind::InstVram, vram_base + (16 << 20), 8 << 20)
        .unwrap();
    assert_eq!(visible.kind, PhysicalSegmentKind::VramVisible);
    assert_eq!(visible.reason, ReserveKind::InstVram);
    let invisible = memory
        .reserve(ReserveKind::DisplayCarve, vram_base + bar1 + 0x1000, 0x2000)
        .unwrap();
    assert_eq!(invisible.kind, PhysicalSegmentKind::VramInvisible);
    let gart = memory
        .reserve(ReserveKind::Wpr, gart_base + 0x1000, 0x1000)
        .unwrap();
    assert_eq!(gart.kind, PhysicalSegmentKind::SysmemGart);

    let before = allocator_state(memory.segment(PhysicalSegmentKind::VramVisible).unwrap());
    assert_eq!(
        memory.reserve(ReserveKind::Other, vram_base + bar1 - 0x1000, 0x2000),
        Err(AllocError::OutOfRange)
    );
    assert_eq!(
        allocator_state(memory.segment(PhysicalSegmentKind::VramVisible).unwrap()),
        before
    );

    let handle = memory
        .alloc(
            PhysicalSegmentKind::VramVisible,
            1 << 20,
            AllocAlign::Page4k,
            true,
            false,
        )
        .unwrap();
    let wrong_kind = AllocationHandle {
        kind: PhysicalSegmentKind::SysmemGart,
        ..handle
    };
    assert_eq!(memory.free(wrong_kind), Err(AllocError::UnknownAllocation));
    let free_before = memory
        .segment(PhysicalSegmentKind::VramVisible)
        .unwrap()
        .free_bytes();
    memory.free(handle).unwrap();
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::VramVisible)
            .unwrap()
            .free_bytes(),
        free_before + (1 << 20)
    );

    memory.release_reservation(visible).unwrap();
    memory.release_reservation(invisible).unwrap();
    memory.release_reservation(gart).unwrap();
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::VramVisible)
            .unwrap()
            .region_count(),
        1
    );
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::VramInvisible)
            .unwrap()
            .region_count(),
        1
    );
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::SysmemGart)
            .unwrap()
            .region_count(),
        1
    );
}

#[test]
fn reservation_failure_paths_leave_state_unchanged() {
    // [V] Size/alignment/bounds/overflow/overlap/unknown-release all fail
    // closed with byte-identical allocator state.
    let base = 0x1_0000_0000;
    let mut segment =
        SegmentAllocator::new(PhysicalSegmentKind::VramVisible, base, 1u64 << 20).unwrap();
    let reservation = segment.reserve(base + 0x10000, 0x10000).unwrap();
    let allocation = segment
        .alloc(0x10000, AllocAlign::Page4k, true, false)
        .unwrap();

    macro_rules! reject {
        ($op:expr, $expected:pat) => {{
            let before = allocator_state(&segment);
            let result = $op;
            assert!(matches!(result, Err($expected)), "unexpected {:?}", result);
            assert_eq!(allocator_state(&segment), before);
        }};
    }

    reject!(segment.reserve(base, 0), AllocError::InvalidSize);
    reject!(
        segment.reserve(base + 1, 0x1000),
        AllocError::InvalidAlignment
    );
    reject!(
        segment.reserve(base + 0x2000, 0x1001),
        AllocError::InvalidAlignment
    );
    reject!(
        segment.reserve(base - 0x1000, 0x1000),
        AllocError::OutOfRange
    );
    reject!(
        segment.reserve(base + (1 << 20), 0x1000),
        AllocError::OutOfRange
    );
    reject!(
        segment.reserve(u64::MAX - 0xfff, 0x2000),
        AllocError::Overflow
    );
    reject!(
        segment.reserve(allocation.base, 0x1000),
        AllocError::Overlap
    );
    reject!(
        segment.reserve(reservation.base, 0x1000),
        AllocError::Overlap
    );
    reject!(
        segment.release_reservation(SegmentReservation {
            id: 999,
            base: reservation.base,
            size: reservation.size,
        }),
        AllocError::UnknownReservation
    );
    reject!(
        segment.release_reservation(SegmentReservation {
            id: reservation.id,
            base: reservation.base + 0x1000,
            size: reservation.size,
        }),
        AllocError::UnknownReservation
    );

    // Tile capacity: 30 allocations leave 31 tiles; a middle reservation
    // needs two more and must fail without changing anything.
    let mut tight =
        SegmentAllocator::new(PhysicalSegmentKind::VramVisible, base, 4u64 << 20).unwrap();
    for _ in 0..30 {
        tight
            .alloc(0x1000, AllocAlign::Page4k, false, true)
            .unwrap();
    }
    assert_eq!(tight.region_count(), 31);
    let before = allocator_state(&tight);
    assert_eq!(
        tight.reserve(base + 0x1f000, 0x1000),
        Err(AllocError::TableFull)
    );
    assert_eq!(allocator_state(&tight), before);

    // Reservation-table capacity is independent of tile capacity.
    let mut full =
        SegmentAllocator::new(PhysicalSegmentKind::VramVisible, base, 1u64 << 20).unwrap();
    for i in 0..MAX_SEGMENT_RESERVATIONS {
        full.reserve(base + (i as u64) * 0x20000 + 0x10000, 0x10000)
            .unwrap();
    }
    assert_eq!(full.reservation_count(), MAX_SEGMENT_RESERVATIONS);
    let before = allocator_state(&full);
    assert_eq!(full.reserve(base, 0x10000), Err(AllocError::TableFull));
    assert_eq!(allocator_state(&full), before);

    // A released reservation is stale, never reused.
    segment.release_reservation(reservation).unwrap();
    let before = allocator_state(&segment);
    assert_eq!(
        segment.release_reservation(reservation),
        Err(AllocError::UnknownReservation)
    );
    assert_eq!(allocator_state(&segment), before);
    segment.free(allocation).unwrap();
    assert_eq!(segment.region_count(), 1);
    assert_eq!(segment.free_bytes(), 1u64 << 20);
}

#[test]
fn reserve_alloc_free_release_property() {
    // [V] Deterministic randomized reserve/alloc/free/release sequence:
    // no allocation ever covers a reserved byte, accounting stays exact,
    // and every operation preserves the tile-chain invariants.
    let base = 0x1_0000_0000;
    let size = 64u64 << 20;
    let mut rng = TestRng(0x9e37_79b9_7f4a_7c15);
    let mut memory = PhysicalMemory::new(base, size, size, 0, 0).unwrap();
    let mut reservations = [None::<ReservationHandle>; MAX_SEGMENT_RESERVATIONS];
    let mut live = [None::<AllocationHandle>; 16];

    for step in 0..2000 {
        match rng.below(6) {
            0 | 1 => {
                let offset = (rng.below((size / 4096) as usize) as u64) * 4096;
                let len = (1 + rng.below(16) as u64) * 4096;
                if offset + len > size {
                    continue;
                }
                let before =
                    allocator_state(memory.segment(PhysicalSegmentKind::VramVisible).unwrap());
                match memory.reserve(ReserveKind::Other, base + offset, len) {
                    Ok(handle) => {
                        assert_eq!(handle.kind, PhysicalSegmentKind::VramVisible);
                        assert_eq!(handle.base, base + offset);
                        assert_eq!(handle.size, len);
                        for other in reservations.iter().flatten() {
                            assert!(!ranges_overlap(
                                handle.base,
                                handle.size,
                                other.base,
                                other.size
                            ));
                        }
                        for other in live.iter().flatten() {
                            assert!(!ranges_overlap(
                                handle.base,
                                handle.size,
                                other.base,
                                other.size
                            ));
                        }
                        let slot = reservations.iter().position(Option::is_none).unwrap();
                        reservations[slot] = Some(handle);
                    }
                    Err(err) => {
                        assert!(
                            matches!(
                                err,
                                AllocError::Overlap
                                    | AllocError::TableFull
                                    | AllocError::OutOfRange
                                    | AllocError::InvalidSize
                                    | AllocError::InvalidAlignment
                                    | AllocError::Overflow
                            ),
                            "unexpected {err:?} at step {step}"
                        );
                        assert_eq!(
                            allocator_state(
                                memory.segment(PhysicalSegmentKind::VramVisible).unwrap()
                            ),
                            before
                        );
                    }
                }
            }
            2 | 3 => {
                if live.iter().all(Option::is_some) {
                    continue;
                }
                let sizes = [0x1000u64, 0x2000, 0x10000, 1 << 20, 3 << 20];
                let aligns = [AllocAlign::Page4k, AllocAlign::Big64k, AllocAlign::Huge2m];
                let requested = sizes[rng.below(sizes.len())];
                let align = aligns[rng.below(aligns.len())];
                let before =
                    allocator_state(memory.segment(PhysicalSegmentKind::VramVisible).unwrap());
                match memory.alloc(
                    PhysicalSegmentKind::VramVisible,
                    requested,
                    align,
                    true,
                    false,
                ) {
                    Ok(handle) => {
                        for other in reservations.iter().flatten() {
                            assert!(!ranges_overlap(
                                handle.base,
                                handle.size,
                                other.base,
                                other.size
                            ));
                        }
                        for other in live.iter().flatten() {
                            assert!(!ranges_overlap(
                                handle.base,
                                handle.size,
                                other.base,
                                other.size
                            ));
                        }
                        assert_eq!(handle.base % align.bytes(), 0);
                        let slot = live.iter().position(Option::is_none).unwrap();
                        live[slot] = Some(handle);
                    }
                    Err(err) => {
                        assert!(
                            matches!(
                                err,
                                AllocError::NoSpace
                                    | AllocError::TableFull
                                    | AllocError::InvalidAlignment
                            ),
                            "unexpected {err:?} at step {step}"
                        );
                        assert_eq!(
                            allocator_state(
                                memory.segment(PhysicalSegmentKind::VramVisible).unwrap()
                            ),
                            before
                        );
                    }
                }
            }
            4 => {
                if let Some(slot) = pick_slot(&live, &mut rng) {
                    let handle = live[slot].unwrap();
                    let before =
                        allocator_state(memory.segment(PhysicalSegmentKind::VramVisible).unwrap());
                    match memory.free(handle) {
                        Ok(()) => live[slot] = None,
                        Err(err) => {
                            assert_eq!(
                                allocator_state(
                                    memory.segment(PhysicalSegmentKind::VramVisible).unwrap()
                                ),
                                before
                            );
                            panic!("free failed: {err:?}");
                        }
                    }
                }
            }
            _ => {
                if let Some(slot) = pick_slot(&reservations, &mut rng) {
                    let handle = reservations[slot].unwrap();
                    let before =
                        allocator_state(memory.segment(PhysicalSegmentKind::VramVisible).unwrap());
                    match memory.release_reservation(handle) {
                        Ok(()) => reservations[slot] = None,
                        Err(err) => {
                            assert_eq!(
                                allocator_state(
                                    memory.segment(PhysicalSegmentKind::VramVisible).unwrap()
                                ),
                                before
                            );
                            panic!("release failed: {err:?}");
                        }
                    }
                }
            }
        }
        assert_reservation_accounting(memory.segment(PhysicalSegmentKind::VramVisible).unwrap());
    }

    for slot in reservations.iter_mut() {
        if let Some(handle) = slot.take() {
            memory.release_reservation(handle).unwrap();
        }
    }
    for slot in live.iter_mut() {
        if let Some(handle) = slot.take() {
            memory.free(handle).unwrap();
        }
    }
    let segment = memory.segment(PhysicalSegmentKind::VramVisible).unwrap();
    assert_eq!(segment.region_count(), 1);
    assert_eq!(segment.free_bytes(), size);
    assert_eq!(segment.reservation_count(), 0);
    assert_reservation_accounting(segment);
}

#[test]
fn reservation_exact_segment_edges_emit_no_zero_size_tiles() {
    // [V] A reservation ending exactly at the segment end (or starting
    // exactly at the segment base) must not create a zero-size
    // prefix/suffix tile. Mutating has_suffix to `<=` or has_prefix to
    // `>=` must fail this test.
    let base = 0x1_0000_0000;
    let size = 1u64 << 20;

    let mut segment = SegmentAllocator::new(PhysicalSegmentKind::VramVisible, base, size).unwrap();
    let tail = segment.reserve(base + size - 0x4000, 0x4000).unwrap();
    assert_eq!(tail.base, base + size - 0x4000);
    assert_eq!(tail.size, 0x4000);
    assert_eq!(segment.reservation_count(), 1);
    assert_eq!(segment.reserved_bytes(), 0x4000);
    assert_eq!(
        segment.region_count(),
        2,
        "free prefix + reserved; no zero-size suffix"
    );
    let (tiles, count) = tiles_of(&segment);
    assert_eq!(count, 2);
    assert_eq!(tiles[0].base, base);
    assert_eq!(tiles[0].size, size - 0x4000);
    assert!(!tiles[0].reserved && !tiles[0].allocated);
    assert_eq!(tiles[1].base, base + size - 0x4000);
    assert_eq!(tiles[1].size, 0x4000);
    assert!(tiles[1].reserved);
    assert_reservation_accounting(&segment);
    segment.release_reservation(tail).unwrap();
    assert_eq!(segment.region_count(), 1);
    assert_eq!(segment.free_bytes(), size);

    let head = segment.reserve(base, 0x4000).unwrap();
    assert_eq!(head.base, base);
    assert_eq!(head.size, 0x4000);
    assert_eq!(
        segment.region_count(),
        2,
        "reserved + free suffix; no zero-size prefix"
    );
    let (tiles, count) = tiles_of(&segment);
    assert_eq!(count, 2);
    assert!(tiles[0].reserved);
    assert_eq!(tiles[0].base, base);
    assert_eq!(tiles[0].size, 0x4000);
    assert_eq!(tiles[1].base, base + 0x4000);
    assert_eq!(tiles[1].size, size - 0x4000);
    assert!(!tiles[1].reserved && !tiles[1].allocated);
    assert_reservation_accounting(&segment);
    segment.release_reservation(head).unwrap();
    assert_eq!(segment.region_count(), 1);
    assert_eq!(segment.free_bytes(), size);

    let full = segment.reserve(base, size).unwrap();
    assert_eq!(segment.region_count(), 1);
    assert_eq!(segment.reservation_count(), 1);
    let (tiles, count) = tiles_of(&segment);
    assert_eq!(count, 1);
    assert!(tiles[0].reserved);
    assert_eq!((tiles[0].base, tiles[0].size), (base, size));
    assert_reservation_accounting(&segment);
    segment.release_reservation(full).unwrap();
    assert_eq!(segment.region_count(), 1);
    assert_eq!(segment.free_bytes(), size);
}

// ---------------------------------------------------------------------------
// Atomic caller reserve sets (S2 step-1 core seam) tests [V]
// ---------------------------------------------------------------------------

fn reserve_set_memory() -> PhysicalMemory {
    PhysicalMemory::new(0x1_0000_0000, 64u64 << 20, 16u64 << 20, 0, 0).unwrap()
}

fn assert_set_rejected(entries: &[ReserveSpec], expected: ReserveSetError) {
    let mut memory = reserve_set_memory();
    let pristine = reserve_set_memory();
    let err = apply_reserve_set(&mut memory, entries).unwrap_err();
    assert_eq!(err, expected);
    assert_eq!(&memory, &pristine, "failed set must be byte-identical");
}

#[test]
fn reserve_set_success_splits_straddle_and_releases() {
    // [V] Two entries: one straddles visible/invisible (splits into two
    // handles), one lands wholly invisible; release restores both
    // segments to their entry state.
    let base = 0x1_0000_0000;
    let mut memory = reserve_set_memory();
    let entries = [
        (ReserveKind::InstVram, base + (8 << 20), 12 << 20),
        (ReserveKind::Vga, base + (40 << 20), 4 << 20),
    ];
    let set = apply_reserve_set(&mut memory, &entries).unwrap();
    assert_eq!(set.count(), 3);
    assert_eq!(set.get(0).unwrap().kind, PhysicalSegmentKind::VramVisible);
    assert_eq!(set.get(0).unwrap().base, base + (8 << 20));
    assert_eq!(set.get(0).unwrap().size, 8 << 20);
    assert_eq!(set.get(1).unwrap().kind, PhysicalSegmentKind::VramInvisible);
    assert_eq!(set.get(1).unwrap().base, base + (16 << 20));
    assert_eq!(set.get(1).unwrap().size, 4 << 20);
    assert_eq!(set.get(2).unwrap().kind, PhysicalSegmentKind::VramInvisible);
    assert_eq!(set.get(2).unwrap().base, base + (40 << 20));
    assert_eq!(set.get(2).unwrap().size, 4 << 20);
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::VramVisible)
            .unwrap()
            .reserved_bytes(),
        8 << 20
    );
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::VramInvisible)
            .unwrap()
            .reserved_bytes(),
        8 << 20
    );
    assert_reservation_accounting(memory.segment(PhysicalSegmentKind::VramVisible).unwrap());
    assert_reservation_accounting(memory.segment(PhysicalSegmentKind::VramInvisible).unwrap());

    release_reserve_set(&mut memory, &set).unwrap();
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::VramVisible)
            .unwrap()
            .free_bytes(),
        16 << 20
    );
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::VramInvisible)
            .unwrap()
            .free_bytes(),
        48 << 20
    );
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::VramVisible)
            .unwrap()
            .reservation_count(),
        0
    );
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::VramInvisible)
            .unwrap()
            .reservation_count(),
        0
    );
    // A second release is stale and reported, without panic.
    assert!(release_reserve_set(&mut memory, &set).is_err());
}

#[test]
fn reserve_set_rejects_invalid_entries_before_mutation() {
    // [V] Zero, misalignment, overflow, out-of-range, duplicate and
    // overlap all fail closed; the planner equals its pristine twin.
    let base = 0x1_0000_0000;
    assert_set_rejected(
        &[(ReserveKind::Other, base + 0x1000, 0)],
        ReserveSetError::Alloc(AllocError::InvalidSize),
    );
    assert_set_rejected(
        &[(ReserveKind::Other, base + 1, 0x1000)],
        ReserveSetError::Alloc(AllocError::InvalidAlignment),
    );
    assert_set_rejected(
        &[(ReserveKind::Other, base + 0x1000, 0x1001)],
        ReserveSetError::Alloc(AllocError::InvalidAlignment),
    );
    assert_set_rejected(
        &[(ReserveKind::Other, base + (64 << 20), 0x1000)],
        ReserveSetError::Alloc(AllocError::OutOfRange),
    );
    assert_set_rejected(
        &[(ReserveKind::Other, u64::MAX - 0xfff, 0x2000)],
        ReserveSetError::Alloc(AllocError::Overflow),
    );
    assert_set_rejected(
        &[
            (ReserveKind::InstVram, base + 0x10000, 0x10000),
            (ReserveKind::Vga, base + 0x10000, 0x10000),
        ],
        ReserveSetError::Duplicate,
    );
    assert_set_rejected(
        &[
            (ReserveKind::InstVram, base + 0x10000, 0x20000),
            (ReserveKind::Vga, base + 0x20000, 0x10000),
        ],
        ReserveSetError::Overlap,
    );
    let mut too_many = [(ReserveKind::Other, 0u64, 0u64); MAX_RESERVE_SET_ENTRIES + 1];
    let mut i = 0usize;
    while i < too_many.len() {
        too_many[i] = (ReserveKind::Other, base + (i as u64) * 0x10_0000, 0x1000);
        i += 1;
    }
    assert_set_rejected(&too_many, ReserveSetError::TooManyEntries);
}

#[test]
fn reserve_set_rollback_at_every_failure_point_is_byte_identical() {
    // [V] Valid entries before a poisoned entry at every position,
    // including a split first half followed by an overlapping second
    // half, all restore the exact entry state (including id counters).
    let base = 0x1_0000_0000;
    let valid = [
        (ReserveKind::InstVram, base + 0x10000, 0x10000),
        (ReserveKind::Vga, base + 0x20000, 0x10000),
    ];
    let fail_at = valid.len() + 1;
    let mut case = 0usize;
    while case < fail_at {
        let mut entries = [(ReserveKind::Other, 0u64, 0u64); MAX_RESERVE_SET_ENTRIES];
        let mut count = 0usize;
        let mut i = 0usize;
        while i < valid.len() {
            if i == case {
                entries[count] = (ReserveKind::Other, base + (64 << 20), 0x1000);
                count += 1;
            }
            entries[count] = valid[i];
            count += 1;
            i += 1;
        }
        if case == valid.len() {
            entries[count] = (ReserveKind::Other, base + (64 << 20), 0x1000);
            count += 1;
        }
        let mut memory = reserve_set_memory();
        let pristine = reserve_set_memory();
        assert_eq!(
            apply_reserve_set(&mut memory, &entries[..count]),
            Err(ReserveSetError::Alloc(AllocError::OutOfRange))
        );
        assert_eq!(&memory, &pristine, "case {case}");
        case += 1;
    }

    // Split first half succeeds, second half overlaps a pristine
    // reservation: rollback must undo the first handle and the id bump.
    let mut memory = reserve_set_memory();
    let mut pristine = reserve_set_memory();
    memory
        .reserve(ReserveKind::Other, base + (16 << 20), 4 << 20)
        .unwrap();
    pristine
        .reserve(ReserveKind::Other, base + (16 << 20), 4 << 20)
        .unwrap();
    assert_eq!(
        apply_reserve_set(
            &mut memory,
            &[(ReserveKind::InstVram, base + (12 << 20), 8 << 20)]
        ),
        Err(ReserveSetError::Alloc(AllocError::Overlap))
    );
    assert_eq!(&memory, &pristine);
}

#[test]
fn reserve_set_refuses_live_allocation_or_reservation() {
    // [V] A set entry overlapping a live allocation or an existing
    // INST/VGA reservation is refused with no state change.
    let base = 0x1_0000_0000;
    let mut memory = reserve_set_memory();
    let allocation = memory
        .alloc(
            PhysicalSegmentKind::VramVisible,
            0x10000,
            AllocAlign::Page4k,
            false,
            true,
        )
        .unwrap();
    let before = memory.clone();
    assert_eq!(
        apply_reserve_set(
            &mut memory,
            &[(ReserveKind::InstVram, allocation.base, 0x1000)]
        ),
        Err(ReserveSetError::Alloc(AllocError::Overlap))
    );
    assert_eq!(&memory, &before);
    memory.free(allocation).unwrap();

    let reservation = memory
        .reserve(ReserveKind::InstVram, base + 0x10000, 0x10000)
        .unwrap();
    let before = memory.clone();
    assert_eq!(
        apply_reserve_set(&mut memory, &[(ReserveKind::Vga, base + 0x10000, 0x1000)]),
        Err(ReserveSetError::Alloc(AllocError::Overlap))
    );
    assert_eq!(&memory, &before);
    memory.release_reservation(reservation).unwrap();
}

#[test]
fn reserve_set_property_rollback_and_release() {
    // [V] Deterministic random sets: success releases back to the entry
    // accounting; any failure leaves the planner byte-identical.
    let base = 0x1_0000_0000;
    let size = 64u64 << 20;
    let mut rng = TestRng(0x5eed_5e75_5e75_1234);
    let mut memory = reserve_set_memory();
    let mut step = 0usize;
    while step < 600 {
        let requested = rng.below(MAX_RESERVE_SET_ENTRIES + 2);
        let mut entries = [(ReserveKind::Other, 0u64, 0u64); MAX_RESERVE_SET_ENTRIES + 1];
        let mut i = 0usize;
        while i < requested {
            let reason = match rng.below(3) {
                0 => ReserveKind::InstVram,
                1 => ReserveKind::Vga,
                _ => ReserveKind::Other,
            };
            let offset = (rng.below((size / 0x1000) as usize) as u64) * 0x1000;
            let len = (1 + rng.below(64) as u64) * 0x1000;
            entries[i] = (reason, base + offset, len);
            i += 1;
        }
        let before = memory.clone();
        let before_visible_free = memory
            .segment(PhysicalSegmentKind::VramVisible)
            .unwrap()
            .free_bytes();
        let before_invisible_free = memory
            .segment(PhysicalSegmentKind::VramInvisible)
            .unwrap()
            .free_bytes();
        let before_visible_count = memory
            .segment(PhysicalSegmentKind::VramVisible)
            .unwrap()
            .reservation_count();
        let before_invisible_count = memory
            .segment(PhysicalSegmentKind::VramInvisible)
            .unwrap()
            .reservation_count();
        match apply_reserve_set(&mut memory, &entries[..requested]) {
            Ok(set) => {
                assert!(set.count() <= MAX_RESERVE_SET_HANDLES);
                assert_eq!(
                    release_reserve_set(&mut memory, &set),
                    Ok(()),
                    "step {step} release"
                );
                assert_eq!(
                    memory
                        .segment(PhysicalSegmentKind::VramVisible)
                        .unwrap()
                        .free_bytes(),
                    before_visible_free
                );
                assert_eq!(
                    memory
                        .segment(PhysicalSegmentKind::VramInvisible)
                        .unwrap()
                        .free_bytes(),
                    before_invisible_free
                );
                assert_eq!(
                    memory
                        .segment(PhysicalSegmentKind::VramVisible)
                        .unwrap()
                        .reservation_count(),
                    before_visible_count
                );
                assert_eq!(
                    memory
                        .segment(PhysicalSegmentKind::VramInvisible)
                        .unwrap()
                        .reservation_count(),
                    before_invisible_count
                );
            }
            Err(_) => assert_eq!(&memory, &before, "step {step} rollback"),
        }
        assert_reservation_accounting(memory.segment(PhysicalSegmentKind::VramVisible).unwrap());
        assert_reservation_accounting(memory.segment(PhysicalSegmentKind::VramInvisible).unwrap());
        step += 1;
    }
}

#[test]
fn rollback_release_failure_does_not_rewind_ids() {
    // [V] F1: a failed rollback release leaves the id counters advanced
    // (never reissuing a live id); RollbackFailed is honest.
    let base = 0x1_0000_0000;
    let mut memory = reserve_set_memory();
    let ids = reservation_id_snapshot(&memory);
    let live = memory
        .reserve(ReserveKind::Other, base + 0x10000, 0x1000)
        .unwrap();
    assert_eq!(live.id, 1);
    let stale = ReservationHandle {
        id: 999,
        kind: PhysicalSegmentKind::VramVisible,
        reason: ReserveKind::Other,
        base: base + 0x20000,
        size: 0x1000,
    };
    let mut set = ReserveSet::empty();
    set.handles[0] = Some(stale);
    set.count = 1;
    assert!(rollback_reserve_set(&mut memory, &set, ids, true).is_err());
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::VramVisible)
            .unwrap()
            .next_reservation_id,
        2,
        "failed rollback must not rewind ids"
    );
    memory.release_reservation(live).unwrap();
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::VramVisible)
            .unwrap()
            .reservation_count(),
        0
    );
}

#[test]
fn release_reserve_set_continues_after_stale_handle() {
    // [V] F2: reverse release hits a stale last handle first, but must
    // still release the remaining live handle and report the first error.
    let base = 0x1_0000_0000;
    let mut memory = reserve_set_memory();
    let entries = [
        (ReserveKind::InstVram, base + 0x10000, 0x10000),
        (ReserveKind::Vga, base + 0x20000, 0x10000),
    ];
    let set = apply_reserve_set(&mut memory, &entries).unwrap();
    let last = set.get(1).unwrap();
    memory.release_reservation(last).unwrap();
    assert_eq!(
        release_reserve_set(&mut memory, &set),
        Err(AllocError::UnknownReservation)
    );
    let segment = memory.segment(PhysicalSegmentKind::VramVisible).unwrap();
    assert_eq!(segment.reserved_bytes(), 0);
    assert_eq!(segment.reservation_count(), 0);
    assert_eq!(segment.free_bytes(), 16 << 20);
}

#[test]
fn reserve_set_gart_rollback_rewinds_ids() {
    // [V] F3: a GART reservation taken before a later failure is
    // released and its id counter rewound (PartialEq covers the GART
    // segment's next_reservation_id).
    let base = 0x1_0000_0000;
    let gart = 0x2_0000_0000;
    let mut memory = PhysicalMemory::new(base, 64 << 20, 16 << 20, gart, 4 << 20).unwrap();
    let pristine = PhysicalMemory::new(base, 64 << 20, 16 << 20, gart, 4 << 20).unwrap();
    assert_eq!(
        apply_reserve_set(
            &mut memory,
            &[
                (ReserveKind::Other, gart + 0x1000, 0x1000),
                (ReserveKind::Other, base + (64 << 20), 0x1000),
            ]
        ),
        Err(ReserveSetError::Alloc(AllocError::OutOfRange))
    );
    assert_eq!(&memory, &pristine);
}

#[test]
fn reserve_set_table_full_mid_apply_rolls_back() {
    // [V] F3: a set whose second entry hits the per-segment reservation
    // table cap rolls back the first entry byte-identically.
    let base = 0x1_0000_0000;
    let mut memory = reserve_set_memory();
    let mut pristine = reserve_set_memory();
    let mut i = 0u64;
    while i < 7 {
        let base_i = base + i * 0x10_0000;
        memory.reserve(ReserveKind::Other, base_i, 0x1000).unwrap();
        pristine
            .reserve(ReserveKind::Other, base_i, 0x1000)
            .unwrap();
        i += 1;
    }
    assert_eq!(
        apply_reserve_set(
            &mut memory,
            &[
                (ReserveKind::InstVram, base + 0x80_0000, 0x1000),
                (ReserveKind::Vga, base + 0x90_0000, 0x1000),
            ]
        ),
        Err(ReserveSetError::Alloc(AllocError::TableFull))
    );
    assert_eq!(&memory, &pristine);
}

#[test]
fn reserve_set_rebar_straddle_at_fb_end_rolls_back() {
    // [V] F3: ReBAR full-visible segment, entry crossing FB end: first
    // half reserves, second is OutOfRange, rollback is byte-identical.
    let base = 0x1_0000_0000;
    let mut memory = PhysicalMemory::new(base, 64 << 20, 64 << 20, 0, 0).unwrap();
    let pristine = PhysicalMemory::new(base, 64 << 20, 64 << 20, 0, 0).unwrap();
    assert_eq!(
        apply_reserve_set(
            &mut memory,
            &[(ReserveKind::Other, base + (60 << 20), 8 << 20)]
        ),
        Err(ReserveSetError::Alloc(AllocError::OutOfRange))
    );
    assert_eq!(&memory, &pristine);
}

#[test]
fn reserve_set_no_visible_segment_applies_invisible() {
    // [V] F3: bar1=0 leaves only the invisible segment; a contained set
    // still applies and releases.
    let base = 0x1_0000_0000;
    let mut memory = PhysicalMemory::new(base, 64 << 20, 0, 0, 0).unwrap();
    let set = apply_reserve_set(
        &mut memory,
        &[(ReserveKind::InstVram, base + 0x10000, 0x1000)],
    )
    .unwrap();
    assert_eq!(set.count(), 1);
    assert_eq!(set.get(0).unwrap().kind, PhysicalSegmentKind::VramInvisible);
    release_reserve_set(&mut memory, &set).unwrap();
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::VramInvisible)
            .unwrap()
            .free_bytes(),
        64 << 20
    );
}

#[test]
fn release_reserve_set_pins_reverse_order_first_error() {
    // [V] X1: reverse release sees the stale visible handle (index 1)
    // before the unsupported GART handle (index 0), so the first error is
    // UnknownReservation. A forward-order mutant would return
    // UnsupportedSegment.
    let base = 0x1_0000_0000;
    let mut memory = reserve_set_memory();
    let gart = ReservationHandle {
        id: 1,
        kind: PhysicalSegmentKind::SysmemGart,
        reason: ReserveKind::Other,
        base: 0x2_0000_0000,
        size: 0x1000,
    };
    let stale = ReservationHandle {
        id: 999,
        kind: PhysicalSegmentKind::VramVisible,
        reason: ReserveKind::Other,
        base: base + 0x10000,
        size: 0x1000,
    };
    let mut set = ReserveSet::empty();
    set.handles[0] = Some(gart);
    set.handles[1] = Some(stale);
    set.count = 2;
    assert_eq!(
        release_reserve_set(&mut memory, &set),
        Err(AllocError::UnknownReservation)
    );
}

#[test]
fn reserve_set_accepts_four_entries() {
    // [V] X2: the entry cap is > 4, not >= 4; four disjoint entries must
    // apply and release.
    let base = 0x1_0000_0000;
    let mut memory = reserve_set_memory();
    let entries = [
        (ReserveKind::InstVram, base + 0x10000, 0x1000),
        (ReserveKind::Vga, base + 0x20000, 0x1000),
        (ReserveKind::Other, base + 0x30000, 0x1000),
        (ReserveKind::Other, base + 0x40000, 0x1000),
    ];
    let set = apply_reserve_set(&mut memory, &entries).unwrap();
    assert_eq!(set.count(), 4);
    release_reserve_set(&mut memory, &set).unwrap();
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::VramVisible)
            .unwrap()
            .reserved_bytes(),
        0
    );
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::VramVisible)
            .unwrap()
            .free_bytes(),
        16 << 20
    );
}

#[test]
fn push_handle_release_failure_poison_does_not_rewind_ids() {
    // [V] Hardening (3): a failed nested compensating release returns
    // RollbackFailed and the outer rollback must not rewind ids; the live
    // reservation is stranded with no handle, consuming capacity until
    // planner drop. RED against the old Alloc-error path.
    let base = 0x1_0000_0000;
    let mut memory = reserve_set_memory();
    let ids = reservation_id_snapshot(&memory);
    let live = memory
        .reserve(ReserveKind::Other, base + 0x10000, 0x1000)
        .unwrap();
    assert_eq!(live.id, 1);
    let stale = ReservationHandle {
        id: 999,
        kind: PhysicalSegmentKind::VramVisible,
        reason: ReserveKind::Other,
        base: base + 0x20000,
        size: 0x1000,
    };
    let mut set = ReserveSet::empty();
    set.count = MAX_RESERVE_SET_HANDLES;
    assert_eq!(
        push_handle(&mut memory, &mut set, stale),
        Err(ReserveSetError::RollbackFailed)
    );
    // The outer apply would call rollback with rewind disabled.
    assert_eq!(rollback_reserve_set(&mut memory, &set, ids, false), Ok(()));
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::VramVisible)
            .unwrap()
            .next_reservation_id,
        2,
        "poisoned rollback must not rewind ids"
    );
}

#[test]
fn should_rewind_ids_table() {
    // [V] The apply-level rewind decision is false only for
    // RollbackFailed; every other error keeps the normal rewind path.
    for err in [
        ReserveSetError::TooManyEntries,
        ReserveSetError::TooManyHandles,
        ReserveSetError::Duplicate,
        ReserveSetError::Overlap,
        ReserveSetError::Alloc(AllocError::InvalidSize),
        ReserveSetError::Alloc(AllocError::InvalidAlignment),
        ReserveSetError::Alloc(AllocError::Overflow),
        ReserveSetError::Alloc(AllocError::OutOfRange),
        ReserveSetError::Alloc(AllocError::Overlap),
        ReserveSetError::Alloc(AllocError::TableFull),
    ] {
        assert!(should_rewind_ids(err), "rewind expected for {err:?}");
    }
    assert!(!should_rewind_ids(ReserveSetError::RollbackFailed));
}

#[test]
fn apply_level_rollback_failure_does_not_rewind_ids() {
    // [V] Seam test for the real apply-level wiring: the injected
    // RollbackFailed path must reach should_rewind_ids(err)==false, so the
    // id counter stays advanced. Forcing rewind_ids=true must RED here.
    let base = 0x1_0000_0000;
    let mut memory = reserve_set_memory();
    let result = apply_reserve_set_with(
        &mut memory,
        &[(ReserveKind::Other, base + 0x10000, 0x1000)],
        |planner, _entry, _split_at, _set| {
            let _stranded = planner
                .reserve(ReserveKind::Other, base + 0x20000, 0x1000)
                .map_err(ReserveSetError::Alloc)?;
            Err(ReserveSetError::RollbackFailed)
        },
    );
    assert_eq!(result, Err(ReserveSetError::RollbackFailed));
    assert_eq!(
        memory
            .segment(PhysicalSegmentKind::VramVisible)
            .unwrap()
            .next_reservation_id,
        2,
        "apply-level RollbackFailed must not rewind ids"
    );
}
