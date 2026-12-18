#[test]
fn fuzz_dma_sg_iommu_hostile_sequences() {
    use nv_win_core::gpu::chip_arch::ArchFamily;
    use nv_win_core::gpu::dma_sg_iommu_model::{
        coalesce_sg_runs, lookup_sg_va, map_sg_into_gmmu, max_phys_addr_for_arch_aperture,
        max_phys_bits_for_arch_aperture, unmap_sg_spans, CoalescedSpan, DmaError, DmaMask,
        ScatterGatherList, SgExtent, GPU_VA_WINDOW, MAX_SG_EXTENTS, PAGE_4K,
    };
    use nv_win_core::gpu::gmmu_ga10x::{EntryWrite, PageSize, PageTableBuilder, PdeAperture};

    let mut rng = XorShift::new(0xD0_0017);
    let families = [
        ArchFamily::Maxwell1,
        ArchFamily::Pascal,
        ArchFamily::Turing,
        ArchFamily::Ampere,
        ArchFamily::Hopper,
        ArchFamily::Ada,
        ArchFamily::Blackwell2,
        ArchFamily::Rubin,
    ];

    // DMA mask domain + covers oracle (overflow-safe edges included).
    for bits in 0..70u32 {
        match DmaMask::from_bits(bits) {
            Ok(mask) => {
                assert!((1..=64).contains(&bits));
                assert_eq!(mask.bits(), bits);
                let want_max = if bits >= 64 {
                    u64::MAX
                } else {
                    (1u64 << bits) - 1
                };
                assert_eq!(mask.max_addr(), want_max);
            }
            Err(e) => {
                assert_eq!(e, DmaError::InvalidArgument);
                assert!(bits == 0 || bits > 64);
            }
        }
    }
    for _ in 0..256 {
        let bits = 1 + rng.below(64) as u32;
        let mask = DmaMask::from_bits(bits).expect("mask");
        let base = match rng.below(4) {
            0 => 0,
            1 => rng.next_u64() & mask.max_addr(),
            2 => u64::MAX - rng.below(0x2000) as u64,
            _ => rng.next_u64(),
        };
        let len = match rng.below(4) {
            0 => rng.below(0x2000) as u64,
            1 => 1,
            2 => u64::MAX,
            _ => rng.next_u64(),
        };
        if base == 0 && len == 0 {
            continue; // probed separately (see ignored reproducer below if it panics)
        }
        let got = mask.covers(base, len);
        let want = match base.checked_add(len) {
            Some(end) if end > 0 => end - 1 <= mask.max_addr(),
            _ => false,
        };
        assert_eq!(got, want, "bits={bits} base={base:#x} len={len:#x}");
    }

    // Aperture-limit oracle over every family.
    for fam in families {
        for sysmem in [false, true] {
            let want_bits = match (fam, sysmem) {
                (ArchFamily::Ampere | ArchFamily::Ada, true) => 46,
                (ArchFamily::Ampere | ArchFamily::Ada, false) => 37,
                _ => 40,
            };
            assert_eq!(max_phys_bits_for_arch_aperture(fam, sysmem), want_bits);
            assert_eq!(
                max_phys_addr_for_arch_aperture(fam, sysmem),
                (1u64 << want_bits) - 1
            );
        }
    }

    // SgExtent::new oracle.
    for _ in 0..256 {
        let base = (rng.next_u64() & !(PAGE_4K - 1)) | [0, 1, 0x800][rng.below(3)];
        let len = [0u64, 0x1000, 0x2000, u64::MAX - 0x1000, 0x1001][rng.below(5)];
        match SgExtent::new(base, len) {
            Ok(ext) => {
                assert_eq!(ext.end_excl(), base + len);
            }
            Err(e) => {
                if len == 0 {
                    assert_eq!(e, DmaError::ZeroLength);
                } else if base & (PAGE_4K - 1) != 0 || len & (PAGE_4K - 1) != 0 {
                    assert_eq!(e, DmaError::Misaligned);
                } else {
                    assert_eq!(e, DmaError::AddressOverflow);
                }
            }
        }
    }

    // SG list hostile pushes: capacity, mask, GPU-limit, overflow paths.
    let mask32 = DmaMask::default_pci();
    let mut sg = ScatterGatherList::empty();
    let mut accepted = 0usize;
    for _ in 0..160 {
        let fam = families[rng.below(families.len())];
        let sysmem = rng.boolean();
        let mask = [
            mask32,
            DmaMask::from_bits(64).expect("64-bit"),
            DmaMask::from_bits(37).expect("37-bit"),
        ][rng.below(3)];
        let base = (rng.next_u64() & 0xFFFF_FFFF_F000) | [0, 0, 0x800][rng.below(3)];
        let len = [0u64, 0x1000, 0x3000, 1 << 20, u32::MAX as u64 + 0x1000][rng.below(5)]
            & !(PAGE_4K - 1);
        let before = sg.len();
        match sg.push(base, len, fam, sysmem, mask) {
            Ok(()) => {
                accepted += 1;
                assert_eq!(sg.len(), before + 1);
            }
            Err(DmaError::TableFull) => assert_eq!(before, MAX_SG_EXTENTS),
            Err(_) => assert_eq!(sg.len(), before, "failed push must not grow the list"),
        }
        assert!(sg.len() <= MAX_SG_EXTENTS);
    }
    assert_eq!(sg.len(), accepted);
    if let Ok(total) = sg.total_bytes() {
        assert_eq!(total, sg.as_slice().iter().map(|e| e.len).sum::<u64>());
    }

    // Coalescing: exact coverage, aligned sorted non-overlapping spans,
    // fail-closed on small outputs, deterministic replay.
    let mut contig = ScatterGatherList::empty();
    let mut phys = 0x20_0000u64;
    for _ in 0..24 {
        let len = [PAGE_4K, 0x1_0000, 0x20_0000][rng.below(3)];
        contig
            .push(
                phys,
                len,
                ArchFamily::Ampere,
                true,
                DmaMask::from_bits(64).expect("64"),
            )
            .expect("contiguous push");
        phys += len;
    }
    let total = contig.total_bytes().expect("total");
    for out_len in [0usize, 1, 2, 3, 5, 64] {
        let mut spans = [CoalescedSpan::new(0, PAGE_4K, PageSize::K4); 64];
        let out = &mut spans[..out_len.min(64)];
        match coalesce_sg_runs(&contig, out) {
            Ok(n) => {
                assert!(n <= out_len);
                assert_eq!(out[..n].iter().map(|s| s.len).sum::<u64>(), total);
                let mut prev_end = 0u64;
                for span in &out[..n] {
                    assert_eq!(span.phys_base & (span.page_size.bytes() - 1), 0);
                    assert_eq!(span.len & (span.page_size.bytes() - 1), 0);
                    assert!(span.phys_base >= prev_end, "spans must be sorted/disjoint");
                    prev_end = span.phys_base + span.len;
                }
            }
            Err(e) => assert_eq!(e, DmaError::CapacityExceeded, "out_len={out_len}"),
        }
    }
    {
        let mut a = [CoalescedSpan::new(0, PAGE_4K, PageSize::K4); 64];
        let mut b = [CoalescedSpan::new(0, PAGE_4K, PageSize::K4); 64];
        let na = coalesce_sg_runs(&contig, &mut a).expect("coalesce a");
        let nb = coalesce_sg_runs(&contig, &mut b).expect("coalesce b");
        assert_eq!(na, nb);
        assert_eq!(a[..na], b[..nb], "coalesce replay must be identical");
    }

    // GMMU mapping: round-trip lookups after success, clean unmap, and
    // hostile span/VA/output-buffer failures that never panic.
    let mut arena = vec![0u64; 8192];
    let mut builder = PageTableBuilder::new(&mut arena, 0x8000_0000, PdeAperture::SystemCoherent)
        .expect("builder");
    // Manual spans (bounded span count) covering the same shapes coalesce
    // emits, largest first so each sequential VA stays page-aligned: a
    // 2MiB span, a 64K span, and a 4K span.
    let manual_spans = [
        CoalescedSpan::new(0x40_0000, 0x20_0000, PageSize::M2),
        CoalescedSpan::new(0x20_0000, 0x1_0000, PageSize::K64),
        CoalescedSpan::new(0x10_0000, PAGE_4K, PageSize::K4),
    ];
    let total: u64 = manual_spans.iter().map(|s| s.len).sum();
    let spans = &manual_spans[..];
    let n = spans.len();
    let mut writes = vec![
        EntryWrite {
            offset: 0,
            value: 0
        };
        4096
    ];
    let va_base = 0x0000_4000_0000u64;
    let mapped = map_sg_into_gmmu(&mut builder, va_base, spans, true, &mut writes).expect("sg map");
    assert_eq!(mapped.va_base, va_base);
    assert_eq!(mapped.total_bytes, total);
    assert_eq!(mapped.span_count, n);
    let mut va = va_base;
    for span in spans {
        let (pa, remaining) = lookup_sg_va(&builder, va).expect("lookup span start");
        assert_eq!(pa, span.phys_base);
        assert_eq!(remaining, span.page_size.bytes());
        va += span.len;
    }
    let written = unmap_sg_spans(&mut builder, va_base, spans, &mut writes).expect("sg unmap");
    assert!(written > 0);
    assert_eq!(
        lookup_sg_va(&builder, va_base),
        Err(DmaError::UnmapMismatch)
    );

    let hostile_spans: [&[CoalescedSpan]; 3] = [
        &[CoalescedSpan::new(0x10_0000, 0, PageSize::K4)],
        &[CoalescedSpan::new(0x10_0000, 0x1001, PageSize::K4)],
        &[],
    ];
    for bad in hostile_spans {
        assert!(map_sg_into_gmmu(&mut builder, va_base, bad, true, &mut writes).is_err());
        assert!(unmap_sg_spans(&mut builder, va_base, bad, &mut writes).is_err());
    }
    // Misaligned VA, VA-window overflow, and tiny write buffers.
    assert_eq!(
        map_sg_into_gmmu(&mut builder, va_base + 1, spans, true, &mut writes),
        Err(DmaError::Misaligned)
    );
    assert!(matches!(
        map_sg_into_gmmu(
            &mut builder,
            GPU_VA_WINDOW - 0x20_0000,
            spans,
            true,
            &mut writes
        ),
        Err(DmaError::ExceedsDmaMask | DmaError::AddressOverflow)
    ));
    assert!(matches!(
        map_sg_into_gmmu(&mut builder, va_base, spans, true, &mut writes[..1]),
        Err(DmaError::BufferTooSmall | DmaError::GmmuMapFailed)
    ));
    assert_eq!(
        lookup_sg_va(&builder, va_base + total),
        Err(DmaError::UnmapMismatch)
    );
}

#[test]
fn dma_mask_covers_zero_zero_probe() {
    use nv_win_core::gpu::dma_sg_iommu_model::DmaMask;
    let mask = DmaMask::default_pci();
    assert!(!mask.covers(0, 0));
}
