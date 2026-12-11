//! Unit tests for `gmmu_ga10x` (`[A]` hand-computed header bitfield vectors + 5-level walk).
use super::*;

#[test]
fn pte_v2_hand_computed_bitfields_and_roundtrips() {
    // Hand-computed VRAM 4K PTE:
    // valid=1 (bit 0 = 1)
    // aperture=Video (bits 2:1 = 0)
    // vol=0 (bit 3 = 0)
    // encrypted=0 (bit 4 = 0)
    // priv=1 (bit 5 = 0x20)
    // read_only=1 (bit 6 = 0x40)
    // atomic_disable=1 (bit 7 = 0x80)
    // address=0x1_2345_0000 -> >>12 = 0x12_3450 -> <<8 = 0x1234_5000 (bits 32:8)
    // comptagline=0x1_abcd -> <<36 = 0x1_abcd_0000_00000 (0x0001_abcd << 36 = 0x001a_bcd0_0000_0000)
    // kind=0x06 (GENERIC_MEMORY) -> <<56 = 0x0600_0000_0000_0000
    let pte_vid = PteV2 {
        valid: true,
        aperture: PteAperture::Video,
        cache_volatile: false,
        encrypted: false,
        privileged: true,
        read_only: true,
        atomic_disable: true,
        address: 0x1_2345_0000,
        comptagline: 0x1_abcd,
        kind: PTE_KIND_GENERIC_MEMORY,
    };
    let encoded_vid = encode_pte_v2(pte_vid, PageSize::K4).unwrap();
    let expected_vid = 1u64
        | (1u64 << 5)
        | (1u64 << 6)
        | (1u64 << 7)
        | ((0x1_2345_0000u64 >> 12) << 8)
        | (0x1_abcdu64 << 36)
        | (0x06u64 << 56);
    assert_eq!(encoded_vid, expected_vid);
    assert_eq!(decode_pte_v2(encoded_vid), pte_vid);

    // Peer(5) + cache_volatile + encrypted + 64K
    let pte_peer = PteV2 {
        valid: true,
        aperture: PteAperture::Peer(5),
        cache_volatile: true,
        encrypted: true,
        privileged: false,
        read_only: false,
        atomic_disable: false,
        address: 0x0abc_0000,
        comptagline: 0x42,
        kind: PTE_KIND_PITCH,
    };
    let encoded_peer = encode_pte_v2(pte_peer, PageSize::K64).unwrap();
    let expected_peer = 1u64
        | (1u64 << 1)
        | (1u64 << 3)
        | (1u64 << 4)
        | ((0x0abc_0000u64 >> 12) << 8)
        | (5u64 << 33)
        | (0x42u64 << 36);
    assert_eq!(encoded_peer, expected_peer);
    assert_eq!(decode_pte_v2(encoded_peer), pte_peer);

    // SystemCoherent (bits 2:1 = 2) and SystemNonCoherent (bits 2:1 = 3), 48-bit PA.
    for ap in [PteAperture::SystemCoherent, PteAperture::SystemNonCoherent] {
        let pte_sys = PteV2 {
            valid: true,
            aperture: ap,
            cache_volatile: ap == PteAperture::SystemCoherent,
            encrypted: false,
            privileged: false,
            read_only: false,
            atomic_disable: true,
            address: 0x0000_8765_4321_0000,
            comptagline: 0,
            kind: PTE_KIND_GENERIC_MEMORY,
        };
        let raw = encode_pte_v2(pte_sys, PageSize::K4).unwrap();
        assert_eq!(decode_pte_v2(raw), pte_sys);
    }

    // Sentinels round-trip cleanly with valid=false.
    assert_eq!(
        decode_pte_v2(PteV2::unmapped_sentinel()),
        PteV2 {
            valid: false,
            aperture: PteAperture::Video,
            cache_volatile: false,
            encrypted: false,
            privileged: true,
            read_only: false,
            atomic_disable: false,
            address: 0,
            comptagline: 0,
            kind: 0,
        }
    );
    assert_eq!(
        decode_pte_v2(PteV2::sparse_sentinel()),
        PteV2 {
            valid: false,
            aperture: PteAperture::Video,
            cache_volatile: true,
            encrypted: false,
            privileged: false,
            read_only: false,
            atomic_disable: false,
            address: 0,
            comptagline: 0,
            kind: 0,
        }
    );
}

#[test]
fn pte_v2_rejects_bad_arguments() {
    let base = PteV2 {
        valid: true,
        aperture: PteAperture::Video,
        cache_volatile: false,
        encrypted: false,
        privileged: false,
        read_only: false,
        atomic_disable: false,
        address: 0x1000,
        comptagline: 0,
        kind: PTE_KIND_GENERIC_MEMORY,
    };
    // 4K-aligned address rejected for 64K page.
    assert_eq!(
        encode_pte_v2(base, PageSize::K64),
        Err(GmmuError::Alignment)
    );
    // Peer > 7 rejected.
    assert_eq!(
        encode_pte_v2(
            PteV2 {
                aperture: PteAperture::Peer(8),
                ..base
            },
            PageSize::K4
        ),
        Err(GmmuError::InvalidPeerId)
    );
    // Comptagline > 20 bits rejected.
    assert_eq!(
        encode_pte_v2(
            PteV2 {
                comptagline: 1 << 20,
                ..base
            },
            PageSize::K4
        ),
        Err(GmmuError::InvalidComptagline)
    );
    // Comptagline on sysmem rejected.
    assert_eq!(
        encode_pte_v2(
            PteV2 {
                aperture: PteAperture::SystemCoherent,
                comptagline: 1,
                ..base
            },
            PageSize::K4
        ),
        Err(GmmuError::InvalidFlags)
    );
    // VRAM PA >= 128 GiB rejected.
    assert_eq!(
        encode_pte_v2(
            PteV2 {
                address: VID_PA_37_LIMIT,
                ..base
            },
            PageSize::K4
        ),
        Err(GmmuError::AddressOutOfRange)
    );
}

#[test]
fn pde_single_and_dual_hand_computed_roundtrips() {
    let single = SinglePdeV2 {
        aperture: PdeAperture::SystemCoherent,
        volatile_bit: true,
        priv_bit: true,
        address: 0x0000_0040_1234_5000,
    };
    let raw_single = encode_single_pde_v2(single).unwrap();
    let expected_single =
        (2u64 << 1) | (1u64 << 3) | (1u64 << 5) | ((0x0000_0040_1234_5000u64 >> 12) << 8);
    assert_eq!(raw_single, expected_single);
    assert_eq!(decode_single_pde_v2(raw_single).unwrap(), single);
    // Setting IS_PTE=1 must fail single PDE decode.
    assert_eq!(
        decode_single_pde_v2(raw_single | 1),
        Err(GmmuError::InvalidEntry)
    );

    // Dual PDE0: 256B-aligned 64K big PT + 4K-aligned small PT.
    let dual = DualPdeV2 {
        big: DualPdeHalf {
            aperture: PdeAperture::Video,
            volatile_bit: false,
            address: 0x0020_0100, // 256-byte aligned!
        },
        small: DualPdeHalf {
            aperture: PdeAperture::SystemNonCoherent,
            volatile_bit: true,
            address: 0x0001_2345_6000,
        },
        priv_bit: false,
    };
    let words = encode_dual_pde_v2(dual).unwrap();
    assert_eq!(words[0], (1u64 << 1) | ((0x0020_0100u64 >> 8) << 4));
    assert_eq!(
        words[1],
        (3u64 << 1) | (1u64 << 3) | ((0x0001_2345_6000u64 >> 12) << 8)
    );
    assert_eq!(decode_dual_pde_v2(words).unwrap(), dual);

    // Bit conflict: big PA with bit 9 (0x200) set + priv_bit=true.
    let conflict = DualPdeV2 {
        big: DualPdeHalf {
            aperture: PdeAperture::Video,
            volatile_bit: false,
            address: 0x0020_0200,
        },
        small: DualPdeHalf::invalid(),
        priv_bit: true,
    };
    assert_eq!(encode_dual_pde_v2(conflict), Err(GmmuError::BitConflict));
}

#[test]
fn builder_single_pde_writes_carry_vol_not_priv_for_host_tables() {
    // Host-resident tables: aperture=syscoh(2), VOL=1, PRIV=0 on every
    // emitted single directory PDE (gp100_vmm_pde, vmmgp100.c:237-252).
    // (Dual-PDE0 halves carry bit0=valid=1 like PTEs, so they are excluded
    // from this scan; their VOL/PRIV round-trip is covered above.)
    let mut arena = [0u64; 16 * TABLE_4K_WORDS];
    let mut builder =
        PageTableBuilder::new(&mut arena, 0x0010_0000, PdeAperture::SystemCoherent).unwrap();
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 32];
    let n = builder
        .map_range(
            0x0001_0000_0000,
            0x0040_0000,
            PAGE_SIZE_4K,
            MapAttr::default_vram(PageSize::K4),
            &mut writes,
        )
        .unwrap();
    assert!(n > 0);
    let mut saw_pde = false;
    let mut i = 0;
    while i < n {
        let w = writes[i].value;
        // Directory PDEs have IS_PTE (bit 0) clear and are nonzero.
        if w != 0 && (w & 0x1) == 0 {
            saw_pde = true;
            assert_eq!((w >> 1) & 0x3, 0x2, "PDE aperture must be syscoh");
            assert_eq!((w >> 3) & 0x1, 0x1, "host PDE must set VOL");
            assert_eq!((w >> 5) & 0x1, 0x0, "directory PDE must not set PRIV");
        }
        i += 1;
    }
    assert!(saw_pde, "expected at least one directory PDE write");
}

#[test]
fn five_level_map_walk_4k_64k_2m_and_unmap() {
    let mut arena = [0u64; 16 * TABLE_4K_WORDS];
    let mut builder =
        PageTableBuilder::new(&mut arena, 0x0010_0000, PdeAperture::SystemCoherent).unwrap();
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 32];

    // Map 2 x 4K pages at VA 0x0001_0000_0000 (hits PDE3[0] -> PDE2[0] -> PDE1[8] -> PDE0[0] -> PTE_4K[0..2]).
    let va_4k = 0x0001_0000_0000u64;
    let pa_4k = 0x0040_0000u64;
    let n4k = builder
        .map_range(
            va_4k,
            pa_4k,
            2 * PAGE_SIZE_4K,
            MapAttr::default_vram(PageSize::K4),
            &mut writes,
        )
        .unwrap();
    // Expect 1 PDE3 + 1 PDE2 + 1 PDE1 + 2 dual PDE0 words + 2 PTE writes = 7 writes.
    assert_eq!(n4k, 7);

    // Map 2 x 64K pages under the SAME PDE0 entry (at VA + 128K -> pte_64k = 2..4, no overlap with 4K [0..16]).
    let va_64k = va_4k + 2 * PAGE_SIZE_64K;
    let pa_64k = 0x0080_0000u64;
    let n64k = builder
        .map_range(
            va_64k,
            pa_64k,
            2 * PAGE_SIZE_64K,
            MapAttr::default_vram(PageSize::K64),
            &mut writes,
        )
        .unwrap();
    // PDE3/PDE2/PDE1 already exist; dual PDE0 updates (2 words) + 2 PTE_64K writes = 4 writes.
    assert_eq!(n64k, 4);

    // Map 1 x 2M huge page at PDE0[1] (VA + 2 MiB).
    let va_2m = va_4k + PAGE_SIZE_2M;
    let pa_2m = 0x0200_0000u64;
    let n2m = builder
        .map_range(
            va_2m,
            pa_2m,
            PAGE_SIZE_2M,
            MapAttr::default_vram(PageSize::M2),
            &mut writes,
        )
        .unwrap();
    // 2 words for PDE0[1] huge PTE.
    assert_eq!(n2m, 2);

    // Walk all three mappings and verify levels + resolved PA.
    let w4 = builder.walk(va_4k + PAGE_SIZE_4K).unwrap();
    assert_eq!(w4.indices.pde1, 8);
    assert_eq!(w4.indices.pde0, 0);
    assert_eq!(w4.indices.pte_4k, 1);
    match w4.leaf {
        WalkLeaf::Mapped(m) => {
            assert_eq!(m.page_size, PageSize::K4);
            assert_eq!(m.pte.address, pa_4k + PAGE_SIZE_4K);
        }
        WalkLeaf::Unmapped { .. } => panic!("expected mapped 4K page"),
    }

    let w64 = builder.walk(va_64k + PAGE_SIZE_64K).unwrap();
    assert_eq!(w64.indices.pte_64k, 3);
    match w64.leaf {
        WalkLeaf::Mapped(m) => {
            assert_eq!(m.page_size, PageSize::K64);
            assert_eq!(m.pte.address, pa_64k + PAGE_SIZE_64K);
        }
        WalkLeaf::Unmapped { .. } => panic!("expected mapped 64K page"),
    }

    let w2m = builder.walk(va_2m).unwrap();
    assert_eq!(w2m.indices.pde0, 1);
    match w2m.leaf {
        WalkLeaf::Mapped(m) => {
            assert_eq!(m.page_size, PageSize::M2);
            assert_eq!(m.pte.address, pa_2m);
        }
        WalkLeaf::Unmapped { .. } => panic!("expected mapped 2M huge page"),
    }

    // Also test top PDE3[3] (bit 48:47 = 3) with 1 x 4K page:
    // 1 PDE3 + 1 PDE2 + 1 PDE1 + 2 dual PDE0 + 1 PTE_4K = 6 writes.
    let va_hi = (3u64 << 47) | 0x2000_0000;
    let nhi = builder
        .map_range(
            va_hi,
            0x0400_0000,
            PAGE_SIZE_4K,
            MapAttr::default_vram(PageSize::K4),
            &mut writes,
        )
        .unwrap();
    assert_eq!(nhi, 6);
    let whi = builder.walk(va_hi).unwrap();
    assert_eq!(whi.indices.pde3, 3);
    assert!(matches!(whi.leaf, WalkLeaf::Mapped(_)));

    // Unmap 4K range and verify lookup returns None.
    let unmap_n = builder
        .unmap_range(va_4k, 2 * PAGE_SIZE_4K, PageSize::K4, &mut writes)
        .unwrap();
    assert_eq!(unmap_n, 2);
    assert_eq!(builder.lookup(va_4k).unwrap(), None);
    assert_eq!(builder.lookup(va_4k + PAGE_SIZE_4K).unwrap(), None);
    // 64K mapping in the same dual PDE0 remains intact.
    assert!(builder.lookup(va_64k).unwrap().is_some());

    // Unmap 64K and 2M ranges as well.
    assert_eq!(
        builder
            .unmap_range(va_64k, 2 * PAGE_SIZE_64K, PageSize::K64, &mut writes)
            .unwrap(),
        2
    );
    assert_eq!(builder.lookup(va_64k).unwrap(), None);
    assert_eq!(
        builder
            .unmap_range(va_2m, PAGE_SIZE_2M, PageSize::M2, &mut writes)
            .unwrap(),
        2
    );
    assert_eq!(builder.lookup(va_2m).unwrap(), None);

    // Walk stopped-at levels and VA limit boundary.
    assert!(matches!(
        builder.walk(1u64 << 47).unwrap().leaf,
        WalkLeaf::Unmapped {
            stopped_at: MmuLevel::Pde3
        }
    ));
    assert!(matches!(
        builder.walk(va_2m).unwrap().leaf,
        WalkLeaf::Unmapped {
            stopped_at: MmuLevel::Pde0
        }
    ));
    assert!(va_indices_ga10x(GA10X_VA_LIMIT - PAGE_SIZE_4K).is_ok());
    assert_eq!(
        va_indices_ga10x(GA10X_VA_LIMIT),
        Err(GmmuError::AddressOutOfRange)
    );
}

#[test]
fn overlapping_map_and_arena_exhaustion_are_atomic() {
    let mut arena = [0u64; 8 * TABLE_4K_WORDS];
    let mut builder =
        PageTableBuilder::new(&mut arena, 0x0010_0000, PdeAperture::SystemCoherent).unwrap();
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 16];

    let va = 0x0001_0000_0000u64;
    builder
        .map_range(
            va,
            0x0020_0000,
            PAGE_SIZE_4K,
            MapAttr::default_vram(PageSize::K4),
            &mut writes,
        )
        .unwrap();
    let pages_before = builder.allocated_4k_pages();

    // Direct 4K overlap fails.
    assert_eq!(
        builder.map_range(
            va,
            0x0030_0000,
            PAGE_SIZE_4K,
            MapAttr::default_vram(PageSize::K4),
            &mut writes,
        ),
        Err(GmmuError::Overlap)
    );
    // 64K covering the 4K page fails.
    assert_eq!(
        builder.map_range(
            va,
            0x0030_0000,
            PAGE_SIZE_64K,
            MapAttr::default_vram(PageSize::K64),
            &mut writes,
        ),
        Err(GmmuError::Overlap)
    );
    // 2M covering the same PDE0 fails.
    assert_eq!(
        builder.map_range(
            va,
            0x0040_0000,
            PAGE_SIZE_2M,
            MapAttr::default_vram(PageSize::M2),
            &mut writes,
        ),
        Err(GmmuError::Overlap)
    );
    assert_eq!(builder.allocated_4k_pages(), pages_before);

    // Arena exhaustion: 3 * 4K pages cannot hold 5-level hierarchy (needs 5 pages).
    let mut tiny_arena = [0u64; 3 * TABLE_4K_WORDS];
    let mut tiny = PageTableBuilder::new(&mut tiny_arena, 0x0010_0000, PdeAperture::Video).unwrap();
    assert_eq!(
        tiny.map_range(
            va,
            0x0020_0000,
            PAGE_SIZE_4K,
            MapAttr::default_vram(PageSize::K4),
            &mut writes,
        ),
        Err(GmmuError::ArenaExhausted)
    );
    assert_eq!(tiny.allocated_4k_pages(), 1);
    assert_eq!(tiny.lookup(va).unwrap(), None);

    // WriteBufferTooSmall leaves arena untouched.
    let mut small_writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 2];
    assert_eq!(
        builder.map_range(
            va + PAGE_SIZE_2M,
            0x0060_0000,
            4 * PAGE_SIZE_4K,
            MapAttr::default_vram(PageSize::K4),
            &mut small_writes,
        ),
        Err(GmmuError::WriteBufferTooSmall)
    );
    assert_eq!(builder.lookup(va + PAGE_SIZE_2M).unwrap(), None);
}

#[test]
fn tlb_invalidate_descriptors_match_open_headers() {
    let req = TlbInvalidateRequest {
        pdb_pa: 0x0012_3000,
        pdb_aperture: PdeAperture::SystemCoherent,
        all_pdbs: false,
        scope: TlbInvalidateScope::TargetedVa {
            va_start: 0x0001_0000_0000,
            size: PAGE_SIZE_64K,
            page_size: PageSize::K64,
        },
        level: TlbInvalidateLevel::PteOnly,
        gpc_enable: true,
        sysmembar: true,
        ack_globally: true,
    };

    let host = req.to_host_methods().unwrap();
    // 64K = 1 << 16 -> log2_invalidation_size_4k = 16 - 12 = 4
    assert_eq!(host.log2_invalidation_size_4k, 4);
    assert_eq!(host.methods[0].offset, NVC46F_MEM_OP_A);
    assert_eq!(
        host.methods[0].value,
        4 | (1u32 << 11) | (((0x0001_0000_0000u64 >> 12) as u32 & 0xf_ffff) << 12)
    );
    assert_eq!(host.methods[1].offset, NVC46F_MEM_OP_B);
    assert_eq!(host.methods[1].value, (0x0001_0000_0000u64 >> 32) as u32);
    assert_eq!(host.methods[2].offset, NVC46F_MEM_OP_C);
    assert_eq!(
        host.methods[2].value,
        (1u32 << 5) | (1u32 << 7) | (2u32 << 10) | ((0x123u32) << 12)
    );
    assert_eq!(host.methods[3].offset, NVC46F_MEM_OP_D);
    assert_eq!(
        host.methods[3].value,
        NVC46F_MEM_OP_D_OP_MMU_TLB_INVALIDATE_TARGETED << 27
    );

    let pri = req.to_pri_writes().unwrap();
    assert_eq!(pri.len, 3);
    assert_eq!(pri.writes[0].offset, NV_PFB_PRI_MMU_INVALIDATE_PDB);
    assert_eq!(pri.writes[0].value, (0x123u32 << 4) | (1u32 << 1));
    assert_eq!(pri.writes[2].offset, NV_PFB_PRI_MMU_INVALIDATE);
    assert_eq!(pri.writes[2].value, (1u32 << 31) | 1);

    let vreg = req.to_vf_vreg_writes().unwrap();
    assert_eq!(vreg.len, 3);
    assert_eq!(vreg.writes[0].offset, NV_VF_MMU_INVALIDATE_PDB_LO);
    assert_eq!(vreg.writes[0].value, (0x0012_3000u64 >> 8) as u32);
    assert_eq!(vreg.writes[2].offset, NV_VF_MMU_INVALIDATE_TRIGGER);
    assert_eq!(
        vreg.writes[2].value,
        (1u32 << 31) | 1 | (1u32 << 6) | (1u32 << 7)
    );

    // Unaligned VA fails closed.
    let bad = TlbInvalidateRequest {
        scope: TlbInvalidateScope::TargetedVa {
            va_start: 0x1000,
            size: PAGE_SIZE_64K,
            page_size: PageSize::K64,
        },
        ..req
    };
    assert_eq!(bad.to_host_methods(), Err(GmmuError::Alignment));
}
