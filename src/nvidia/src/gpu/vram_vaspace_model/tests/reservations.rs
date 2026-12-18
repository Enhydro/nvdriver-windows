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
