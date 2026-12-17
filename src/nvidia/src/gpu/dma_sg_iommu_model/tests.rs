use super::*;
use crate::gpu::gmmu_ga10x::PdeAperture;

const TEST_ARENA_WORDS: usize = 64 * 512;

fn test_builder(arena: &mut [u64]) -> PageTableBuilder<'_> {
    PageTableBuilder::new(arena, 0x1_0000_0000, PdeAperture::SystemCoherent).unwrap()
}

#[test]
fn sg_push_validates_alignment_length_overflow() {
    let mut sg = ScatterGatherList::empty();
    assert!(sg.is_empty());
    let mask = DmaMask::default_pci();
    // Misaligned base.
    assert_eq!(
        sg.push(0x1003, PAGE_4K, ArchFamily::Ampere, true, mask),
        Err(DmaError::Misaligned)
    );
    // Non-page-multiple length.
    assert_eq!(
        sg.push(0x1_0000_0000, 100, ArchFamily::Ampere, true, mask),
        Err(DmaError::Misaligned)
    );
    // Zero length.
    assert_eq!(
        sg.push(0x1_0000_0000, 0, ArchFamily::Ampere, true, mask),
        Err(DmaError::ZeroLength)
    );
    // Address overflow.
    assert_eq!(
        sg.push(
            u64::MAX - PAGE_4K + 1,
            2 * PAGE_4K,
            ArchFamily::Ampere,
            true,
            mask
        ),
        Err(DmaError::AddressOverflow)
    );
    // Segment larger than the OS max segment size.
    assert_eq!(
        sg.push(
            0x1_0000_0000,
            MAX_SEG_BYTES + PAGE_4K,
            ArchFamily::Ampere,
            true,
            mask
        ),
        Err(DmaError::InvalidArgument)
    );
    // Above the GPU-physical limit (vidmem 37-bit window on Ampere).
    assert_eq!(
        sg.push(1u64 << 37, PAGE_4K, ArchFamily::Ampere, false, mask),
        Err(DmaError::ExceedsDmaMask)
    );
    // Above the 32-bit OS mask but inside the GPU window: bounce needed.
    assert_eq!(
        sg.push(
            0x1_0000_0000,
            PAGE_4K,
            ArchFamily::Ampere,
            true,
            DmaMask::default_pci()
        ),
        Err(DmaError::NeedsBounceBuffer)
    );
    // Inside a wide mask: accepted.
    let wide = DmaMask::from_bits(48).unwrap();
    sg.push(0x1_0000_0000, 2 * PAGE_4K, ArchFamily::Ampere, true, wide)
        .unwrap();
    assert_eq!(sg.len(), 1);
    assert_eq!(sg.total_bytes().unwrap(), 2 * PAGE_4K);
    // Bad mask widths rejected.
    assert_eq!(DmaMask::from_bits(0), Err(DmaError::InvalidArgument));
    assert_eq!(DmaMask::from_bits(65), Err(DmaError::InvalidArgument));
}

#[test]
fn sg_table_capacity_is_bounded() {
    let mut sg = ScatterGatherList::empty();
    let wide = DmaMask::from_bits(48).unwrap();
    for i in 0..MAX_SG_EXTENTS {
        let base = 0x1_0000_0000 + (i as u64) * SPAN_2M;
        sg.push(base, PAGE_4K, ArchFamily::Ampere, true, wide)
            .unwrap();
    }
    assert_eq!(
        sg.push(0x2_0000_0000, PAGE_4K, ArchFamily::Ampere, true, wide),
        Err(DmaError::TableFull)
    );
}

#[test]
fn mask_covers_edges() {
    let m32 = DmaMask::default_pci();
    assert_eq!(m32.bits(), 32);
    assert_eq!(m32.max_addr(), 0xffff_ffff);
    assert!(m32.covers(0xffff_f000, PAGE_4K));
    assert!(!m32.covers(0x1_0000_0000, PAGE_4K));
    let m64 = DmaMask::from_bits(64).unwrap();
    assert_eq!(m64.max_addr(), u64::MAX);
    // u64::MAX base always overflows a nonzero length.
    assert!(!m64.covers(u64::MAX, 1));
}

#[test]
fn coalesce_merges_and_splits_exactly() {
    // Three adjacent 4K pages starting 64K-aligned -> one 64K span would need
    // 16 pages; 3 pages stay K4. Then a 2M-aligned 2M run -> one M2 span.
    let mut sg = ScatterGatherList::empty();
    let wide = DmaMask::from_bits(48).unwrap();
    sg.push(0x2_0000_0000, 3 * PAGE_4K, ArchFamily::Ampere, true, wide)
        .unwrap();
    sg.push(0x2_0200_0000, SPAN_2M, ArchFamily::Ampere, true, wide)
        .unwrap();
    let mut spans = [CoalescedSpan::new(0, PAGE_4K, PageSize::K4); MAX_COALESCED_SPANS];
    let n = coalesce_sg_runs(&sg, &mut spans).unwrap();
    assert_eq!(n, 4);
    assert_eq!(spans[0].page_size, PageSize::K4);
    assert_eq!(
        spans[3],
        CoalescedSpan::new(0x2_0200_0000, SPAN_2M, PageSize::M2)
    );
    // Exact coverage, no over-allocation.
    let covered: u64 = spans[..n].iter().map(|s| s.len).sum();
    assert_eq!(covered, 3 * PAGE_4K + SPAN_2M);

    // 16 adjacent pages at a 64K-aligned base collapse to a single K64 span.
    let mut sg2 = ScatterGatherList::empty();
    sg2.push(0x2_1000_0000, 16 * PAGE_4K, ArchFamily::Ampere, true, wide)
        .unwrap();
    let mut spans2 = [CoalescedSpan::new(0, PAGE_4K, PageSize::K4); MAX_COALESCED_SPANS];
    let n2 = coalesce_sg_runs(&sg2, &mut spans2).unwrap();
    assert_eq!(n2, 1);
    assert_eq!(
        spans2[0],
        CoalescedSpan::new(0x2_1000_0000, SPAN_64K, PageSize::K64)
    );
}

#[test]
fn coalesce_head_split_and_gap() {
    // 4K-misaligned-to-64K start: K4 head pages, then K64 body.
    let mut sg = ScatterGatherList::empty();
    let wide = DmaMask::from_bits(48).unwrap();
    sg.push(0x2_3000_4000, 64 * PAGE_4K, ArchFamily::Ampere, true, wide)
        .unwrap();
    let mut spans = [CoalescedSpan::new(0, PAGE_4K, PageSize::K4); MAX_COALESCED_SPANS];
    let n = coalesce_sg_runs(&sg, &mut spans).unwrap();
    // 0x4000 into a 64K region: 12 K4 head pages, then 3 K64 spans + 4 K4 tail.
    assert_eq!(n, 12 + 3 + 4);
    assert!(spans[..12].iter().all(|s| s.page_size == PageSize::K4));
    assert!(spans[12..15].iter().all(|s| s.page_size == PageSize::K64));
    let covered: u64 = spans[..n].iter().map(|s| s.len).sum();
    assert_eq!(covered, 64 * PAGE_4K);

    // A gap breaks the run: two separate K4 spans.
    let mut sg2 = ScatterGatherList::empty();
    sg2.push(0x2_4000_0000, PAGE_4K, ArchFamily::Ampere, true, wide)
        .unwrap();
    sg2.push(0x2_4000_2000, PAGE_4K, ArchFamily::Ampere, true, wide)
        .unwrap();
    let mut spans2 = [CoalescedSpan::new(0, PAGE_4K, PageSize::K4); MAX_COALESCED_SPANS];
    let n2 = coalesce_sg_runs(&sg2, &mut spans2).unwrap();
    assert_eq!(n2, 2);
    assert_eq!(spans2[1].phys_base, 0x2_4000_2000);
}

#[test]
fn coalesce_capacity_fails_closed() {
    let mut sg = ScatterGatherList::empty();
    let wide = DmaMask::from_bits(48).unwrap();
    // 64 extents with gaps: 64 K4 spans minimum.
    for i in 0..MAX_SG_EXTENTS {
        let base = 0x2_8000_0000 + (i as u64) * 2 * PAGE_4K;
        sg.push(base, PAGE_4K, ArchFamily::Ampere, true, wide)
            .unwrap();
    }
    let mut tiny = [CoalescedSpan::new(0, PAGE_4K, PageSize::K4); 3];
    assert_eq!(
        coalesce_sg_runs(&sg, &mut tiny),
        Err(DmaError::CapacityExceeded)
    );
}

#[test]
fn full_gmmu_round_trip() {
    let mut arena = [0u64; TEST_ARENA_WORDS];
    let mut builder = test_builder(&mut arena);
    let wide = DmaMask::from_bits(48).unwrap();
    let mut sg = ScatterGatherList::empty();
    // 64K-aligned 128K run -> two K64 spans; sysmem coherent.
    sg.push(0x1_2000_0000, 0x2_0000, ArchFamily::Ampere, true, wide)
        .unwrap();
    let mut spans = [CoalescedSpan::new(0, PAGE_4K, PageSize::K4); MAX_COALESCED_SPANS];
    let n = coalesce_sg_runs(&sg, &mut spans).unwrap();
    assert_eq!(n, 2);
    assert!(spans[..n].iter().all(|s| s.page_size == PageSize::K64));

    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 256];
    let mapped =
        map_sg_into_gmmu(&mut builder, 0x8000_0000, &spans[..n], true, &mut writes).unwrap();
    assert_eq!(mapped.va_base, 0x8000_0000);
    assert_eq!(mapped.total_bytes, 0x2_0000);
    assert_eq!(mapped.span_count, 2);
    assert!(mapped.write_count > 0);

    // Reverse lookup on both spans.
    let (pa0, rem0) = lookup_sg_va(&builder, 0x8000_1000).unwrap();
    assert_eq!(pa0, 0x1_2000_1000);
    assert_eq!(rem0, SPAN_64K - 0x1000);
    let (pa1, rem1) = lookup_sg_va(&builder, 0x8001_0000).unwrap();
    assert_eq!(pa1, 0x1_2001_0000);
    assert_eq!(rem1, SPAN_64K);

    // Walk agrees the leaf is a 64K page.
    let walk = builder.walk(0x8000_1000).unwrap();
    assert!(matches!(
        walk.leaf,
        gmmu_ga10x::WalkLeaf::Mapped(m) if m.page_size == PageSize::K64
    ));

    // Unmap and confirm the VA is free again.
    let mut uwrites = [EntryWrite {
        offset: 0,
        value: 0,
    }; 256];
    unmap_sg_spans(&mut builder, 0x8000_0000, &spans[..n], &mut uwrites).unwrap();
    assert!(builder.lookup(0x8000_1000).unwrap().is_none());
}

#[test]
fn map_rejects_bad_va_and_overlap() {
    let mut arena = [0u64; TEST_ARENA_WORDS];
    let mut builder = test_builder(&mut arena);
    let spans = [CoalescedSpan::new(0x1_2000_0000, SPAN_64K, PageSize::K64)];
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 256];
    // VA not 64K-aligned for a K64 span.
    assert_eq!(
        map_sg_into_gmmu(&mut builder, 0x8000_1000, &spans, true, &mut writes),
        Err(DmaError::Misaligned)
    );
    // VA window overflow: K4 span starting exactly at the window limit.
    let k4span = [CoalescedSpan::new(0x1_2000_0000, PAGE_4K, PageSize::K4)];
    assert_eq!(
        map_sg_into_gmmu(&mut builder, GPU_VA_WINDOW, &k4span, true, &mut writes),
        Err(DmaError::ExceedsDmaMask)
    );
    // Empty span list.
    assert_eq!(
        map_sg_into_gmmu(&mut builder, 0x8000_0000, &[], true, &mut writes),
        Err(DmaError::InvalidArgument)
    );
    // Double-map overlaps.
    map_sg_into_gmmu(&mut builder, 0x8000_0000, &spans, true, &mut writes).unwrap();
    assert_eq!(
        map_sg_into_gmmu(&mut builder, 0x8000_0000, &spans, true, &mut writes),
        Err(DmaError::Overlap)
    );
    // Unmap with a wrong page size fails closed.
    let wrong = [CoalescedSpan::new(0x1_2000_0000, SPAN_64K, PageSize::M2)];
    let mut uwrites = [EntryWrite {
        offset: 0,
        value: 0,
    }; 256];
    assert!(unmap_sg_spans(&mut builder, 0x8000_0000, &wrong, &mut uwrites).is_err());
}

#[test]
fn encoding_is_deterministic() {
    let wide = DmaMask::from_bits(48).unwrap();
    let build = |sg: &mut ScatterGatherList| {
        sg.push(0x1_2000_0000, 0x2_0000, ArchFamily::Ampere, true, wide)
            .unwrap();
        sg.push(0x1_3000_0000, PAGE_4K, ArchFamily::Ampere, true, wide)
            .unwrap();
    };
    let mut sg_a = ScatterGatherList::empty();
    let mut sg_b = ScatterGatherList::empty();
    build(&mut sg_a);
    build(&mut sg_b);
    let mut out_a = [CoalescedSpan::new(0, PAGE_4K, PageSize::K4); MAX_COALESCED_SPANS];
    let mut out_b = [CoalescedSpan::new(0, PAGE_4K, PageSize::K4); MAX_COALESCED_SPANS];
    let na = coalesce_sg_runs(&sg_a, &mut out_a).unwrap();
    let nb = coalesce_sg_runs(&sg_b, &mut out_b).unwrap();
    assert_eq!(na, nb);
    assert_eq!(out_a, out_b);

    // Same spans map identically into two fresh builders.
    let mut arena_a = [0u64; TEST_ARENA_WORDS];
    let mut arena_b = [0u64; TEST_ARENA_WORDS];
    let mut wa = [EntryWrite {
        offset: 0,
        value: 0,
    }; 256];
    let mut wb = [EntryWrite {
        offset: 0,
        value: 0,
    }; 256];
    let ma = map_sg_into_gmmu(
        &mut test_builder(&mut arena_a),
        0x8000_0000,
        &out_a[..na],
        true,
        &mut wa,
    )
    .unwrap();
    let mb = map_sg_into_gmmu(
        &mut test_builder(&mut arena_b),
        0x8000_0000,
        &out_b[..nb],
        true,
        &mut wb,
    )
    .unwrap();
    assert_eq!(ma, mb);
    assert_eq!(wa, wb);
}

#[test]
fn mdl_adl_adapter_rejects_bad_shapes_fail_closed() {
    let mut arena = [0u64; TEST_ARENA_WORDS];
    let mut builder = test_builder(&mut arena);
    let v = 0x8000_0000u64;
    let mask = DmaMask::from_bits(48).unwrap();
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let good = [0x10000u64];

    // MDL shape errors.
    assert_eq!(
        map_mdl_pfns_into_gmmu(
            MdlPfnArray {
                pfns: &good,
                byte_offset: 0,
                byte_count: 0,
            },
            ArchFamily::Ampere,
            true,
            mask,
            &mut builder,
            v,
            true,
            &mut writes,
        ),
        Err(DmaError::ZeroLength)
    );
    assert_eq!(
        map_mdl_pfns_into_gmmu(
            MdlPfnArray {
                pfns: &good,
                byte_offset: PAGE_4K,
                byte_count: PAGE_4K,
            },
            ArchFamily::Ampere,
            true,
            mask,
            &mut builder,
            v,
            true,
            &mut writes,
        ),
        Err(DmaError::Misaligned)
    );
    assert_eq!(
        map_mdl_pfns_into_gmmu(
            MdlPfnArray {
                pfns: &good,
                byte_offset: 0,
                byte_count: PAGE_4K + 1,
            },
            ArchFamily::Ampere,
            true,
            mask,
            &mut builder,
            v,
            true,
            &mut writes,
        ),
        Err(DmaError::Misaligned)
    );
    assert_eq!(
        map_mdl_pfns_into_gmmu(
            MdlPfnArray {
                pfns: &good,
                byte_offset: 0,
                byte_count: 2 * PAGE_4K,
            },
            ArchFamily::Ampere,
            true,
            mask,
            &mut builder,
            v,
            true,
            &mut writes,
        ),
        Err(DmaError::BufferTooSmall)
    );
    let overflow = [u64::MAX];
    assert_eq!(
        map_mdl_pfns_into_gmmu(
            MdlPfnArray {
                pfns: &overflow,
                byte_offset: 0,
                byte_count: PAGE_4K,
            },
            ArchFamily::Ampere,
            true,
            mask,
            &mut builder,
            v,
            true,
            &mut writes,
        ),
        Err(DmaError::AddressOverflow)
    );

    // VA / mask / GPU-physical-limit errors (before builder mutation).
    let one = [0x10000u64];
    let good_mdl = MdlPfnArray {
        pfns: &one,
        byte_offset: 0,
        byte_count: PAGE_4K,
    };
    assert_eq!(
        map_mdl_pfns_into_gmmu(
            good_mdl,
            ArchFamily::Ampere,
            true,
            mask,
            &mut builder,
            v + 8,
            true,
            &mut writes,
        ),
        Err(DmaError::Misaligned)
    );
    assert_eq!(
        map_mdl_pfns_into_gmmu(
            good_mdl,
            ArchFamily::Ampere,
            true,
            mask,
            &mut builder,
            GPU_VA_WINDOW,
            true,
            &mut writes,
        ),
        Err(DmaError::ExceedsDmaMask)
    );
    let above_32 = [0x10_0000u64];
    assert_eq!(
        map_mdl_pfns_into_gmmu(
            MdlPfnArray {
                pfns: &above_32,
                byte_offset: 0,
                byte_count: PAGE_4K,
            },
            ArchFamily::Ampere,
            true,
            DmaMask::default_pci(),
            &mut builder,
            v,
            true,
            &mut writes,
        ),
        Err(DmaError::NeedsBounceBuffer)
    );
    let above_gpu = [1u64 << 34];
    assert_eq!(
        map_mdl_pfns_into_gmmu(
            MdlPfnArray {
                pfns: &above_gpu,
                byte_offset: 0,
                byte_count: PAGE_4K,
            },
            ArchFamily::Ampere,
            true,
            DmaMask::from_bits(64).unwrap(),
            &mut builder,
            v,
            true,
            &mut writes,
        ),
        Err(DmaError::ExceedsDmaMask)
    );

    // ADL shape errors.
    assert_eq!(
        map_adl_into_gmmu(
            AdlDescriptor {
                page_count: 0,
                pages: AdlPages::Contiguous {
                    base_page_number: 0x10000,
                },
            },
            ArchFamily::Ampere,
            true,
            mask,
            &mut builder,
            v,
            true,
            &mut writes,
        ),
        Err(DmaError::ZeroLength)
    );
    assert_eq!(
        map_adl_into_gmmu(
            AdlDescriptor {
                page_count: 2,
                pages: AdlPages::NonContiguous { pages: &good },
            },
            ArchFamily::Ampere,
            true,
            mask,
            &mut builder,
            v,
            true,
            &mut writes,
        ),
        Err(DmaError::BufferTooSmall)
    );
    assert_eq!(
        map_adl_into_gmmu(
            AdlDescriptor {
                page_count: 1,
                pages: AdlPages::NonContiguous {
                    pages: &[0x10000, 0x10001],
                },
            },
            ArchFamily::Ampere,
            true,
            mask,
            &mut builder,
            v,
            true,
            &mut writes,
        ),
        Err(DmaError::InvalidArgument)
    );
    assert_eq!(
        map_adl_into_gmmu(
            AdlDescriptor {
                page_count: 2,
                pages: AdlPages::Contiguous {
                    base_page_number: u64::MAX,
                },
            },
            ArchFamily::Ampere,
            true,
            mask,
            &mut builder,
            v,
            true,
            &mut writes,
        ),
        Err(DmaError::AddressOverflow)
    );
}

#[test]
fn mdl_adapter_fragmented_pages_exact_coverage() {
    let mut arena = [0u64; TEST_ARENA_WORDS];
    let mut builder = test_builder(&mut arena);
    let mask = DmaMask::from_bits(48).unwrap();
    let mut pfns = [0u64; 19];
    for (i, slot) in pfns[..16].iter_mut().enumerate() {
        *slot = 0x10000 + i as u64;
    }
    for (i, slot) in pfns[16..].iter_mut().enumerate() {
        *slot = 0x10100 + i as u64;
    }
    let va = 0x8000_0000u64;
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 256];
    let mapped = map_mdl_pfns_into_gmmu(
        MdlPfnArray {
            pfns: &pfns,
            byte_offset: 0,
            byte_count: (pfns.len() as u64) * PAGE_4K,
        },
        ArchFamily::Ampere,
        true,
        mask,
        &mut builder,
        va,
        true,
        &mut writes,
    )
    .unwrap();
    assert_eq!(mapped.va_base, va);
    assert_eq!(mapped.total_bytes, (pfns.len() as u64) * PAGE_4K);
    // 16 adjacent pages -> one 64 KiB span; 3 adjacent tail pages -> 3 K4 spans.
    assert_eq!(mapped.span_count, 4);
    for (i, pfn) in pfns.iter().enumerate() {
        let (pa, _) = lookup_sg_va(&builder, va + (i as u64) * PAGE_4K).unwrap();
        assert_eq!(pa, pfn * PAGE_4K);
    }
    let (last_pa, _) = lookup_sg_va(&builder, va + mapped.total_bytes - 1).unwrap();
    assert_eq!(last_pa, pfns[pfns.len() - 1] * PAGE_4K + PAGE_4K - 1);
}

#[test]
fn mdl_adapter_handles_more_than_64_fragmented_extents() {
    let mut arena = [0u64; TEST_ARENA_WORDS];
    let mut builder = test_builder(&mut arena);
    let mask = DmaMask::from_bits(48).unwrap();
    let mut pfns = [0u64; 70];
    for (i, pfn) in pfns.iter_mut().enumerate() {
        *pfn = 0x20000 + (i as u64) * 2;
    }
    let va = 0x8000_0000u64;
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 256];
    let mapped = map_mdl_pfns_into_gmmu(
        MdlPfnArray {
            pfns: &pfns,
            byte_offset: 0,
            byte_count: (pfns.len() as u64) * PAGE_4K,
        },
        ArchFamily::Ampere,
        true,
        mask,
        &mut builder,
        va,
        true,
        &mut writes,
    )
    .unwrap();
    assert_eq!(mapped.total_bytes, 70 * PAGE_4K);
    assert_eq!(mapped.span_count, 70);
    for (i, pfn) in pfns.iter().enumerate() {
        let (pa, _) = lookup_sg_va(&builder, va + (i as u64) * PAGE_4K).unwrap();
        assert_eq!(pa, pfn * PAGE_4K);
    }
}

#[test]
fn mdl_adapter_coalesces_2m_and_64k_across_page_boundaries() {
    let mut arena = [0u64; TEST_ARENA_WORDS];
    let mut builder = test_builder(&mut arena);
    let mask = DmaMask::from_bits(48).unwrap();
    // 512 pages (2 MiB) + 16 pages (64 KiB) contiguous from a 2 MiB-aligned PFN.
    let mut pfns = [0u64; 528];
    for (i, pfn) in pfns.iter_mut().enumerate() {
        *pfn = 0x10000 + i as u64;
    }
    let va = 0x8000_0000u64;
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 256];
    let mapped = map_mdl_pfns_into_gmmu(
        MdlPfnArray {
            pfns: &pfns,
            byte_offset: 0,
            byte_count: (pfns.len() as u64) * PAGE_4K,
        },
        ArchFamily::Ampere,
        true,
        mask,
        &mut builder,
        va,
        true,
        &mut writes,
    )
    .unwrap();
    assert_eq!(mapped.total_bytes, SPAN_2M + SPAN_64K);
    assert_eq!(mapped.span_count, 2);
    let (pa0, rem0) = lookup_sg_va(&builder, va).unwrap();
    assert_eq!(pa0, 0x10000 * PAGE_4K);
    assert_eq!(rem0, SPAN_2M);
    let (pa1, rem1) = lookup_sg_va(&builder, va + SPAN_2M).unwrap();
    assert_eq!(pa1, 0x10000 * PAGE_4K + SPAN_2M);
    assert_eq!(rem1, SPAN_64K);
}

#[test]
fn adl_adapter_matches_mdl_and_handles_misaligned_va_fallback() {
    let mask = DmaMask::from_bits(48).unwrap();
    let va = 0x8000_0000u64;
    let pfns = [0x30000u64, 0x30001, 0x30002, 0x30003];
    let mut writes_a = [EntryWrite {
        offset: 0,
        value: 0,
    }; 256];
    let mut writes_b = [EntryWrite {
        offset: 0,
        value: 0,
    }; 256];
    let mut writes_c = [EntryWrite {
        offset: 0,
        value: 0,
    }; 256];
    let mut arena_a = [0u64; TEST_ARENA_WORDS];
    let mut arena_b = [0u64; TEST_ARENA_WORDS];
    let mut arena_c = [0u64; TEST_ARENA_WORDS];
    let ma = map_mdl_pfns_into_gmmu(
        MdlPfnArray {
            pfns: &pfns,
            byte_offset: 0,
            byte_count: (pfns.len() as u64) * PAGE_4K,
        },
        ArchFamily::Ampere,
        true,
        mask,
        &mut test_builder(&mut arena_a),
        va,
        true,
        &mut writes_a,
    )
    .unwrap();
    let mb = map_adl_into_gmmu(
        AdlDescriptor {
            page_count: pfns.len() as u32,
            pages: AdlPages::Contiguous {
                base_page_number: pfns[0],
            },
        },
        ArchFamily::Ampere,
        true,
        mask,
        &mut test_builder(&mut arena_b),
        va,
        true,
        &mut writes_b,
    )
    .unwrap();
    let mc = map_adl_into_gmmu(
        AdlDescriptor {
            page_count: pfns.len() as u32,
            pages: AdlPages::NonContiguous { pages: &pfns },
        },
        ArchFamily::Ampere,
        true,
        mask,
        &mut test_builder(&mut arena_c),
        va,
        true,
        &mut writes_c,
    )
    .unwrap();
    assert_eq!(ma, mb);
    assert_eq!(ma, mc);
    assert_eq!(writes_a, writes_b);
    assert_eq!(writes_a, writes_c);

    // A physical run starting 4 KiB before a 64 KiB boundary yields a K4
    // head + K64 body; the VA after the K4 head is only 4 KiB aligned, so
    // the adapter downgrades the K64 span to K4 entries at the current VA.
    let mut arena_d = [0u64; TEST_ARENA_WORDS];
    let mut builder_d = test_builder(&mut arena_d);
    let mut straddling = [0u64; 17];
    for (i, pfn) in straddling.iter_mut().enumerate() {
        *pfn = 0x1000f + i as u64;
    }
    let mut writes_d = [EntryWrite {
        offset: 0,
        value: 0,
    }; 256];
    let mapped = map_mdl_pfns_into_gmmu(
        MdlPfnArray {
            pfns: &straddling,
            byte_offset: 0,
            byte_count: (straddling.len() as u64) * PAGE_4K,
        },
        ArchFamily::Ampere,
        true,
        mask,
        &mut builder_d,
        va,
        true,
        &mut writes_d,
    )
    .unwrap();
    assert_eq!(mapped.total_bytes, 17 * PAGE_4K);
    for (i, pfn) in straddling.iter().enumerate() {
        let (pa, _) = lookup_sg_va(&builder_d, va + (i as u64) * PAGE_4K).unwrap();
        assert_eq!(pa, pfn * PAGE_4K);
    }
}
