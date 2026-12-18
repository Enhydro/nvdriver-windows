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
