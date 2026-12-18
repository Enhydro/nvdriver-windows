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
