use super::*;
use crate::gpu::gmmu_ga10x::{EntryWrite, PageTableBuilder, PdeAperture};
use crate::gpu::vidmm_model::SegmentKind as VidMmKind;

fn assert_tiles_cover(segment: &SegmentAllocator) {
    // [V] Tiles are sorted, contiguous, and cover the whole segment.
    let mut snapshot = [RegionInfo {
        base: 0,
        size: 0,
        allocated: false,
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
