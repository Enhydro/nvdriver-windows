//! Unit tests for `vidmm_model` (`[A]` allocator, LRU eviction, and paging-op translation).
use super::*;
use crate::gpu::gmmu_ga10x::{PAGE_SIZE_4K, PAGE_SIZE_64K, TABLE_4K_WORDS};

fn default_segments() -> [SegmentConfig; MAX_SEGMENTS] {
    [
        SegmentConfig {
            kind: SegmentKind::Vram,
            base_pa: 0x0010_0000,
            size_bytes: 16 * PAGE_SIZE_4K, // 64 KiB
            page_size_bytes: PAGE_SIZE_4K,
        },
        SegmentConfig {
            kind: SegmentKind::CpuVisibleAperture,
            base_pa: 0x1000_0000,
            size_bytes: 16 * PAGE_SIZE_4K,
            page_size_bytes: PAGE_SIZE_4K,
        },
        SegmentConfig {
            kind: SegmentKind::SystemMemory,
            base_pa: 0x2000_0000,
            size_bytes: 64 * PAGE_SIZE_4K,
            page_size_bytes: PAGE_SIZE_4K,
        },
    ]
}

fn make_model() -> VidMmModel {
    let mut m = VidMmModel::empty();
    m.init(default_segments()).unwrap();
    m
}

#[test]
fn allocator_first_fit_split_coalesce_and_fragmentation() {
    let mut m = make_model();
    let mut plan = PagingPlan::empty();

    // Allocate 4K, 8K, 4K, 4K at offsets 0, 4K, 12K, 16K.
    let a1 = m
        .allocate(
            AllocRequest {
                alloc_id: 1,
                size_bytes: PAGE_SIZE_4K,
                alignment: PAGE_SIZE_4K,
                preferred_segment: SegmentKind::Vram,
                pinned: false,
                evictable: true,
                gpu_va: 0,
            },
            false,
            &mut plan,
        )
        .unwrap();
    let a2 = m
        .allocate(
            AllocRequest {
                alloc_id: 2,
                size_bytes: 2 * PAGE_SIZE_4K,
                alignment: PAGE_SIZE_4K,
                preferred_segment: SegmentKind::Vram,
                pinned: false,
                evictable: true,
                gpu_va: 0,
            },
            false,
            &mut plan,
        )
        .unwrap();
    let a3 = m
        .allocate(
            AllocRequest {
                alloc_id: 3,
                size_bytes: PAGE_SIZE_4K,
                alignment: PAGE_SIZE_4K,
                preferred_segment: SegmentKind::Vram,
                pinned: false,
                evictable: true,
                gpu_va: 0,
            },
            false,
            &mut plan,
        )
        .unwrap();
    assert_eq!(a1.offset, 0);
    assert_eq!(a2.offset, PAGE_SIZE_4K);
    assert_eq!(a3.offset, 3 * PAGE_SIZE_4K);

    // Free a1 (0..4K) and a3 (12K..16K) -> a3 merges with tail (16K..64K) => 2 free blocks:
    // [0..4K] (4K) and [12K..64K] (52K). Total free = 56K, largest = 52K.
    m.free(1).unwrap();
    m.free(3).unwrap();
    let frag = m.fragmentation(SegmentKind::Vram).unwrap();
    assert_eq!(frag.free_block_count, 2);
    assert_eq!(frag.total_free_bytes, 14 * PAGE_SIZE_4K);
    assert_eq!(frag.largest_free_block_bytes, 13 * PAGE_SIZE_4K);
    assert_eq!(frag.external_fragmentation_permille, 71); // (1 * 1000) / 14 = 71

    // First-fit 4K lands back in [0..4K], leaving 1 contiguous free block [12K..64K].
    let a4 = m
        .allocate(
            AllocRequest {
                alloc_id: 4,
                size_bytes: PAGE_SIZE_4K,
                alignment: PAGE_SIZE_4K,
                preferred_segment: SegmentKind::Vram,
                pinned: false,
                evictable: true,
                gpu_va: 0,
            },
            false,
            &mut plan,
        )
        .unwrap();
    assert_eq!(a4.offset, 0);
    let frag_after = m.fragmentation(SegmentKind::Vram).unwrap();
    assert_eq!(frag_after.free_block_count, 1);
    assert_eq!(frag_after.external_fragmentation_permille, 0);

    // Freeing middle block a2 (4K..12K) then freeing a4 (0..4K) coalesces all the way to 64K.
    m.free(2).unwrap();
    assert_eq!(
        m.fragmentation(SegmentKind::Vram).unwrap().free_block_count,
        1
    );
    m.free(4).unwrap();
    let frag_full = m.fragmentation(SegmentKind::Vram).unwrap();
    assert_eq!(frag_full.free_block_count, 1);
    assert_eq!(frag_full.total_free_bytes, 16 * PAGE_SIZE_4K);
    assert_eq!(frag_full.largest_free_block_bytes, 16 * PAGE_SIZE_4K);
    assert_eq!(frag_full.external_fragmentation_permille, 0);

    // Test three-way coalesce (left + middle + right) and >4K alignment prefix split.
    // Alloc 10 (4K @ 0), 11 (8K @ 4K -> aligned 16K = 4K..16K prefix + 16K..24K alloc + 24K..64K suffix).
    let a10 = m
        .allocate(
            AllocRequest {
                alloc_id: 10,
                size_bytes: PAGE_SIZE_4K,
                alignment: PAGE_SIZE_4K,
                preferred_segment: SegmentKind::Vram,
                pinned: false,
                evictable: true,
                gpu_va: 0,
            },
            false,
            &mut plan,
        )
        .unwrap();
    let a11 = m
        .allocate(
            AllocRequest {
                alloc_id: 11,
                size_bytes: 2 * PAGE_SIZE_4K,
                alignment: 4 * PAGE_SIZE_4K, // 16 KiB aligned -> offset 16K
                preferred_segment: SegmentKind::Vram,
                pinned: false,
                evictable: true,
                gpu_va: 0,
            },
            false,
            &mut plan,
        )
        .unwrap();
    assert_eq!(a10.offset, 0);
    assert_eq!(a11.offset, 4 * PAGE_SIZE_4K);
    assert_eq!(
        m.fragmentation(SegmentKind::Vram).unwrap().free_block_count,
        2
    );
    // Freeing a11 merges left [4K..16K] + [16K..24K] + right [24K..64K] into [4K..64K].
    m.free(11).unwrap();
    let frag_merged = m.fragmentation(SegmentKind::Vram).unwrap();
    assert_eq!(frag_merged.free_block_count, 1);
    assert_eq!(frag_merged.largest_free_block_bytes, 15 * PAGE_SIZE_4K);
    m.free(10).unwrap();
}

#[test]
fn lru_eviction_order_and_all_pinned_oom() {
    let mut m = make_model();
    let mut plan = PagingPlan::empty();

    // Fill 64 KiB VRAM with 4 x 16 KiB allocations: id 1 (pinned), id 2, id 3, id 4.
    for id in 1..=4u64 {
        m.allocate(
            AllocRequest {
                alloc_id: id,
                size_bytes: 4 * PAGE_SIZE_4K,
                alignment: PAGE_SIZE_4K,
                preferred_segment: SegmentKind::Vram,
                pinned: id == 1,
                evictable: id != 1,
                gpu_va: 0,
            },
            false,
            &mut plan,
        )
        .unwrap();
    }
    assert_eq!(
        m.fragmentation(SegmentKind::Vram).unwrap().total_free_bytes,
        0
    );

    // Touch id 2 so id 3 becomes the LRU unpinned victim!
    m.touch(2).unwrap();
    assert_eq!(m.pick_eviction_victim(SegmentKind::Vram), Some(3));

    // Request 16 KiB in VRAM: id 3 must be evicted via CopyEngineDma + EvictAllocation.
    let a5 = m
        .allocate(
            AllocRequest {
                alloc_id: 5,
                size_bytes: 4 * PAGE_SIZE_4K,
                alignment: PAGE_SIZE_4K,
                preferred_segment: SegmentKind::Vram,
                pinned: true,
                evictable: false,
                gpu_va: 0,
            },
            false,
            &mut plan,
        )
        .unwrap();
    assert_eq!(a5.current_segment, SegmentKind::Vram);
    assert_eq!(a5.offset, 8 * PAGE_SIZE_4K); // Slot previously held by id 3.
    assert!(matches!(
        plan.as_slice(),
        [
            PagingStep::CopyEngineDma(_),
            PagingStep::EvictAllocation { alloc_id: 3, .. },
            PagingStep::PlaceAllocation { alloc_id: 5, .. },
        ]
    ));
    let evicted = m.allocation(3).unwrap();
    assert_eq!(evicted.current_segment, SegmentKind::SystemMemory);
    assert!(!evicted.resident);

    // Pin remaining unpinned VRAM allocations (2 and 4); now all VRAM is pinned.
    m.set_pinned(2, true).unwrap();
    m.set_pinned(4, true).unwrap();
    assert_eq!(m.pick_eviction_victim(SegmentKind::Vram), None);

    // Allocation with fallback=false returns OutOfMemoryPinned without mutating state.
    let err = m.allocate(
        AllocRequest {
            alloc_id: 6,
            size_bytes: PAGE_SIZE_4K,
            alignment: PAGE_SIZE_4K,
            preferred_segment: SegmentKind::Vram,
            pinned: false,
            evictable: true,
            gpu_va: 0,
        },
        false,
        &mut plan,
    );
    assert_eq!(err, Err(VidMmError::OutOfMemoryPinned));
    assert!(m.allocation(6).is_none());

    // With fallback=true, places into SystemMemory cleanly.
    let a6 = m
        .allocate(
            AllocRequest {
                alloc_id: 6,
                size_bytes: PAGE_SIZE_4K,
                alignment: PAGE_SIZE_4K,
                preferred_segment: SegmentKind::Vram,
                pinned: false,
                evictable: true,
                gpu_va: 0,
            },
            true,
            &mut plan,
        )
        .unwrap();
    assert_eq!(a6.current_segment, SegmentKind::SystemMemory);
}

#[test]
fn paging_op_translation_and_determinism_all_kinds() {
    let m = make_model();
    let mut arena = [0u64; 16 * TABLE_4K_WORDS];
    let mut builder =
        PageTableBuilder::new(&mut arena, 0x0010_0000, PdeAperture::SystemCoherent).unwrap();
    let mut plan_a = PagingPlan::empty();
    let mut plan_b = PagingPlan::empty();
    let mut ce_methods = [CeMethodWrite { method: 0, data: 0 }; 16];

    let ops = [
        PagingOpRequest::Transfer {
            alloc_id: 1,
            src_segment: SegmentKind::SystemMemory,
            src_offset: 0,
            dst_segment: SegmentKind::Vram,
            dst_offset: PAGE_SIZE_4K,
            size_bytes: PAGE_SIZE_4K,
        },
        PagingOpRequest::Fill {
            alloc_id: 2,
            dst_segment: SegmentKind::Vram,
            dst_offset: 0,
            size_bytes: PAGE_SIZE_4K,
            pattern: 0xdead_beef,
        },
        PagingOpRequest::DiscardContent {
            alloc_id: 2,
            segment: SegmentKind::Vram,
            offset: 0,
            size_bytes: PAGE_SIZE_4K,
        },
        PagingOpRequest::ReadPhysical {
            phys_addr: 0x0040_0000,
            size_bytes: PAGE_SIZE_4K,
            aperture_dst_offset: 0,
        },
        PagingOpRequest::WritePhysical {
            phys_addr: 0x0040_1000,
            size_bytes: PAGE_SIZE_4K,
            aperture_src_offset: PAGE_SIZE_4K,
        },
        PagingOpRequest::SpecifyTarget {
            target_id: 0x100,
            alloc_id: 1,
            segment: SegmentKind::Vram,
            offset: PAGE_SIZE_4K,
            size_bytes: PAGE_SIZE_4K,
        },
        PagingOpRequest::FlushTlb {
            pdb_pa: 0x0010_0000,
            pdb_aperture: PdeAperture::SystemCoherent,
            va_start: 0x0001_0000_0000,
            size_bytes: PAGE_SIZE_64K,
            page_size: PageSize::K64,
        },
        PagingOpRequest::TransferVirtual {
            alloc_id: 7,
            src_va: 0x0001_0000_0000,
            dst_va: 0x0001_0010_0000,
            size_bytes: PAGE_SIZE_4K,
            flush_sysmem: true,
        },
        PagingOpRequest::FillVirtual {
            alloc_id: 7,
            dst_va: 0x0001_0020_0000,
            size_bytes: PAGE_SIZE_4K,
            pattern: 0x1234_5678,
        },
    ];

    for op in &ops {
        m.translate_paging_op(op, None, &mut plan_a).unwrap();
        m.translate_paging_op(op, None, &mut plan_b).unwrap();
        assert!(plan_a.len >= 1);
        let mut buf_a = [0u8; 512];
        let mut buf_b = [0u8; 512];
        let len_a = encode_plan(&plan_a, &mut buf_a).unwrap();
        let len_b = encode_plan(&plan_b, &mut buf_b).unwrap();
        assert_eq!(len_a, len_b);
        assert_eq!(&buf_a[..len_a], &buf_b[..len_b]);

        // Every CopyEngineDma step must produce valid NVC6B5 methods.
        for step in plan_a.as_slice() {
            if let PagingStep::CopyEngineDma(ce) = step {
                let n = ce.to_clc6b5_methods(&mut ce_methods).unwrap();
                assert!(n >= 7);
                assert_eq!(ce_methods[n - 1].method, NVC6B5_LAUNCH_DMA);
            }
        }
    }

    // Live PageTableBuilder translation for UpdatePageTable + MapApertureSegment + UnmapApertureSegment.
    let va_ap = 0x0001_0000_0000u64;
    m.translate_paging_op(
        &PagingOpRequest::MapApertureSegment {
            alloc_id: 10,
            aperture_offset: 0,
            phys_addr: 0x0050_0000,
            size_bytes: PAGE_SIZE_4K,
            cache_coherent: true,
            gpu_va: va_ap,
        },
        Some(&mut builder),
        &mut plan_a,
    )
    .unwrap();
    assert!(builder.lookup(va_ap).unwrap().is_some());
    assert!(plan_a
        .as_slice()
        .iter()
        .any(|s| matches!(s, PagingStep::GmmuEntryWrite(_))));
    assert!(plan_a
        .as_slice()
        .iter()
        .any(|s| matches!(s, PagingStep::TlbInvalidate(_))));

    m.translate_paging_op(
        &PagingOpRequest::UnmapApertureSegment {
            alloc_id: 10,
            aperture_offset: 0,
            size_bytes: PAGE_SIZE_4K,
            gpu_va: va_ap,
        },
        Some(&mut builder),
        &mut plan_a,
    )
    .unwrap();
    assert!(builder.lookup(va_ap).unwrap().is_none());

    let va_upd = 0x0001_0020_0000u64;
    m.translate_paging_op(
        &PagingOpRequest::UpdatePageTable {
            va_start: va_upd,
            pa_start: 0x0060_0000,
            size_bytes: PAGE_SIZE_64K,
            page_size: PageSize::K64,
            aperture: PteAperture::Video,
            read_only: false,
            cache_volatile: false,
            map: true,
        },
        Some(&mut builder),
        &mut plan_a,
    )
    .unwrap();
    assert_eq!(
        builder.lookup(va_upd).unwrap().unwrap().page_size,
        PageSize::K64
    );
}

#[test]
fn paging_op_counter_slots_are_full_index_and_saturating() {
    assert_eq!(PAGING_OP_COUNTER_SLOTS, 26);
    let mut seen = [false; PAGING_OP_COUNTER_SLOTS];
    for op in 0..=nv_win_abi::wddm_args::BUILD_PAGING_OPERATION_DISCARD_CONTENT2 {
        let slot = paging_op_counter_slot(op).expect("documented operation has a slot");
        assert_eq!(slot, op as usize);
        assert!(!seen[slot], "duplicate counter slot for operation {op}");
        seen[slot] = true;
    }
    for op in [26u32, 31, 32, 47, 48, u32::MAX] {
        assert_eq!(
            paging_op_counter_slot(op),
            None,
            "undocumented operation {op} must not alias another slot"
        );
    }
    assert_eq!(saturating_op_count_inc(0), 1);
    assert_eq!(saturating_op_count_inc(41), 42);
    assert_eq!(saturating_op_count_inc(u32::MAX - 1), u32::MAX);
    assert_eq!(saturating_op_count_inc(u32::MAX), u32::MAX);
}

#[test]
fn bad_arguments_and_truncation_return_err() {
    let mut m = VidMmModel::empty();
    // Duplicate segment rejected.
    let dup = [
        SegmentConfig {
            kind: SegmentKind::Vram,
            base_pa: 0x10_0000,
            size_bytes: PAGE_SIZE_4K,
            page_size_bytes: PAGE_SIZE_4K,
        },
        SegmentConfig {
            kind: SegmentKind::Vram,
            base_pa: 0x20_0000,
            size_bytes: PAGE_SIZE_4K,
            page_size_bytes: PAGE_SIZE_4K,
        },
        SegmentConfig {
            kind: SegmentKind::SystemMemory,
            base_pa: 0x30_0000,
            size_bytes: PAGE_SIZE_4K,
            page_size_bytes: PAGE_SIZE_4K,
        },
    ];
    assert_eq!(m.init(dup), Err(VidMmError::DuplicateSegment));

    let m = make_model();
    let mut plan = PagingPlan::empty();

    // Unaligned fill size rejected.
    assert_eq!(
        m.translate_paging_op(
            &PagingOpRequest::Fill {
                alloc_id: 1,
                dst_segment: SegmentKind::Vram,
                dst_offset: 0,
                size_bytes: 3,
                pattern: 0,
            },
            None,
            &mut plan,
        ),
        Err(VidMmError::Alignment)
    );

    // Out-of-bounds segment offset rejected.
    assert_eq!(
        m.translate_paging_op(
            &PagingOpRequest::Transfer {
                alloc_id: 1,
                src_segment: SegmentKind::Vram,
                src_offset: 16 * PAGE_SIZE_4K,
                dst_segment: SegmentKind::SystemMemory,
                dst_offset: 0,
                size_bytes: PAGE_SIZE_4K,
            },
            None,
            &mut plan,
        ),
        Err(VidMmError::RangeOutOfBounds)
    );

    // Truncated encode_plan buffer returns Err(BufferTooSmall).
    m.translate_paging_op(
        &PagingOpRequest::DiscardContent {
            alloc_id: 1,
            segment: SegmentKind::Vram,
            offset: 0,
            size_bytes: PAGE_SIZE_4K,
        },
        None,
        &mut plan,
    )
    .unwrap();
    let mut tiny_buf = [0u8; 4];
    assert_eq!(
        encode_plan(&plan, &mut tiny_buf),
        Err(VidMmError::BufferTooSmall)
    );
}
