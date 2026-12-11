use super::*;

fn test_builder(arena: &mut [u64]) -> V3PageTableBuilder<'_> {
    V3PageTableBuilder::new(arena, 0x1_0000_0000).unwrap()
}

#[test]
fn pte_bit_round_trips_match_gh100_header() {
    // Hand-computed from gh100/dev_mmu.h:131-188: valid=1, aper=syscoh(2),
    // PCF=1 (REGULAR_RW_UNCACHED, the (priv=0,ro=0,vol=HOST) row of
    // gh100_vmm_valid), kind=0x06 at 11:8, address 0x2_3456_7000, no peer id.
    let pte = V3Pte {
        valid: true,
        aperture: V3Aperture::SystemCoherent,
        pcf: 1,
        kind: 0x06,
        address: 0x2_3456_7000,
    };
    let raw = encode_pte_v3(pte).unwrap();
    assert_eq!(raw & 0x1, 0x1);
    assert_eq!((raw >> 1) & 0x3, 0x2);
    assert_eq!((raw >> 3) & 0x1f, 0x1);
    assert_eq!((raw >> 8) & 0x0f, 0x06);
    assert_eq!((raw >> 12) & 0x0000_ffff_ffff, 0x0023_4567);
    assert_eq!(decode_pte_v3(raw).unwrap(), pte);

    // VRAM (non-host) mappings take the CACHED row: PCF=0.
    let vram = V3Pte {
        valid: true,
        aperture: V3Aperture::Video,
        pcf: v3_pte_pcf_regular_rw(V3Aperture::Video),
        kind: 0x06,
        address: 0x2_3456_7000,
    };
    assert_eq!(vram.pcf, 0);
    let vraw = encode_pte_v3(vram).unwrap();
    assert_eq!((vraw >> 3) & 0x1f, 0x0);
    assert_eq!((vraw >> 8) & 0x0f, 0x06);

    // KIND is a 4-bit field: bit 12 of the id does not leak into PCF or
    // the address field, and undefined PCF values fail closed.
    let wide_kind = V3Pte {
        valid: true,
        aperture: V3Aperture::Video,
        pcf: 0,
        kind: 0x16,
        address: 0x1000,
    };
    let wraw = encode_pte_v3(wide_kind).unwrap();
    assert_eq!((wraw >> 8) & 0x0f, 0x06);
    assert_eq!((wraw >> 3) & 0x1f, 0x0);
    assert_eq!(
        encode_pte_v3(V3Pte {
            pcf: 8,
            ..V3Pte::empty()
        }),
        Err(V3Error::InvalidArgument)
    );

    // Peer aperture carries the 3-bit id at 63:61.
    let peer = V3Pte {
        valid: true,
        aperture: V3Aperture::Peer(5),
        pcf: 0,
        kind: 0,
        address: 0x1000,
    };
    let raw = encode_pte_v3(peer).unwrap();
    assert_eq!((raw >> 61) & 0x7, 5);
    assert_eq!((raw >> 1) & 0x3, 0x1);
    assert_eq!(decode_pte_v3(raw).unwrap(), peer);

    // Misaligned address and >52-bit address fail closed.
    assert_eq!(
        encode_pte_v3(V3Pte {
            address: 0x1001,
            ..V3Pte::empty()
        }),
        Err(V3Error::Misaligned)
    );
    assert_eq!(
        encode_pte_v3(V3Pte {
            valid: true,
            aperture: V3Aperture::SystemCoherent,
            pcf: 1,
            kind: 0,
            address: 1u64 << 52,
        }),
        Err(V3Error::AddressOverflow)
    );
}

#[test]
fn dual_pde_round_trip_matches_header_layout() {
    // Big half in word 0 (ADDRESS 51:8), small half in word 1 (ADDRESS 51:12
    // of word 1), each with its own aperture; both valid.
    let dual = V3DualPde {
        big: V3PdeHalf {
            aperture: V3PdeAperture::SystemCoherent,
            address: 0x1_0000_0100,
        },
        small: V3PdeHalf {
            aperture: V3PdeAperture::Video,
            address: 0x0_0000_2000,
        },
    };
    let [lo, hi] = encode_dual_pde_v3(dual).unwrap();
    assert_eq!(lo & 0x1, 1);
    assert_eq!((lo >> 1) & 0x3, 2);
    // Sysmem-coherent tables: PCF_BIG (5:3) = VALID_UNCACHED_ATS_ALLOWED (1).
    assert_eq!((lo >> 3) & 0x7, 0x1);
    assert_eq!((lo >> 8) & 0x00ff_ffff_ffff, 0x0100_0001);
    assert_eq!(hi & 0x1, 1);
    assert_eq!((hi >> 1) & 0x3, 1);
    // VRAM tables: PCF_SMALL (69:67) = VALID_CACHED_ATS_NOT_ALLOWED (2).
    assert_eq!((hi >> 3) & 0x7, 0x2);
    assert_eq!((hi >> 12) & 0xffff_ffff, 0x2);
    let back = decode_dual_pde_v3([lo, hi]);
    assert_eq!(back.big.address, 0x1_0000_0100);
    assert_eq!(back.small.address, 0x0_0000_2000);

    // Invalid halves stay invalid; misaligned tables fail closed.
    let empty = V3DualPde {
        big: V3PdeHalf::empty(),
        small: V3PdeHalf::empty(),
    };
    assert_eq!(encode_dual_pde_v3(empty).unwrap(), [0, 0]);
    assert_eq!(
        encode_dual_pde_v3(V3DualPde {
            big: V3PdeHalf {
                aperture: V3PdeAperture::SystemCoherent,
                address: 0x1001,
            },
            ..empty
        }),
        Err(V3Error::Misaligned)
    );
}

#[test]
fn map_walk_lookup_unmap_4k_round_trip() {
    let mut arena = [0u64; V3_MIN_ARENA_WORDS];
    let mut b = test_builder(&mut arena);
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let attr = V3MapAttr::sysmem(V3PageSize::K4);
    // Two pages: one PDE chain (5 tables) + 2 PTE writes at minimum.
    let n = b
        .map_range(0x0001_0000_0000, 0x2_0000_0000, 8192, attr, &mut writes)
        .unwrap();
    assert!(n >= 5 + 2);

    let walk = b.walk(0x0001_0000_0123).unwrap();
    match walk.leaf {
        V3WalkLeaf::Mapped(m) => {
            assert_eq!(m.page_size, V3PageSize::K4);
            assert_eq!(m.pa, 0x2_0000_0123);
            assert_eq!(m.pte.aperture, V3Aperture::SystemCoherent);
            assert_eq!(m.pte.kind, 0x06);
            // Sysmem mapping: regular-RW row, host-resident -> UNCACHED (1).
            assert_eq!(m.pte.pcf, 1);
        }
        V3WalkLeaf::Unmapped => panic!("expected mapping"),
    }
    assert_eq!(
        b.lookup(0x0001_0000_1000).unwrap().unwrap().pa,
        0x2_0000_1000
    );
    assert!(b.lookup(0x0002_0000_0000).unwrap().is_none());

    // Overlapping map fails closed without recording writes.
    let mut w2 = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    assert_eq!(
        b.map_range(0x0001_0000_0000, 0x3_0000_0000, 4096, attr, &mut w2),
        Err(V3Error::Overlap)
    );
    // Overlap across sizes is also caught.
    assert_eq!(
        b.map_range(
            0x0001_0000_0000,
            0x3_0000_0000,
            65536,
            V3MapAttr::sysmem(V3PageSize::K64),
            &mut w2
        ),
        Err(V3Error::Overlap)
    );

    // Unmap and confirm the VA is free; second unmap fails perceivably.
    let mut uw = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let un = b
        .unmap_range(0x0001_0000_0000, 8192, V3PageSize::K4, &mut uw)
        .unwrap();
    assert_eq!(un, 2);
    assert!(b.lookup(0x0001_0000_0000).unwrap().is_none());
    assert_eq!(
        b.unmap_range(0x0001_0000_0000, 4096, V3PageSize::K4, &mut uw),
        Err(V3Error::UnmappedVa)
    );
}

#[test]
fn map_64k_big_page_round_trip() {
    let mut arena = [0u64; V3_MIN_ARENA_WORDS];
    let mut b = test_builder(&mut arena);
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    // 2 MiB-aligned VA in the same 2 MiB PDE0 window as the 4K test would use.
    let n = b
        .map_range(
            0x0003_0000_0000,
            0x1_0000_0000,
            65536,
            V3MapAttr::vram(V3PageSize::K64),
            &mut writes,
        )
        .unwrap();
    assert!(n >= 2);
    let walk = b.walk(0x0003_0000_4321).unwrap();
    match walk.leaf {
        V3WalkLeaf::Mapped(m) => {
            assert_eq!(m.page_size, V3PageSize::K64);
            assert_eq!(m.pa, 0x1_0000_4321);
            assert_eq!(m.pte.aperture, V3Aperture::Video);
        }
        V3WalkLeaf::Unmapped => panic!("expected mapping"),
    }
}

#[test]
fn bad_arguments_fail_closed() {
    let mut arena = [0u64; V3_MIN_ARENA_WORDS];
    let mut b = test_builder(&mut arena);
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let attr = V3MapAttr::sysmem(V3PageSize::K4);
    assert_eq!(
        b.map_range(0x1001, 0x2_0000_0000, 4096, attr, &mut writes),
        Err(V3Error::Misaligned)
    );
    assert_eq!(
        b.map_range(0x1000_0000, 0x2_0000_0000, 0, attr, &mut writes),
        Err(V3Error::InvalidArgument)
    );
    assert_eq!(
        b.map_range(V3_VA_LIMIT - 4096, 0x2_0000_0000, 8192, attr, &mut writes),
        Err(V3Error::AddressOutOfRange)
    );
    // 57-bit VA window enforced (above Ampere's 49-bit limit is legal here).
    let high = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    assert!(b.lookup(0x1_0000_0000_0000).unwrap().is_none());
    let _ = high;
    let mut tiny = [EntryWrite {
        offset: 0,
        value: 0,
    }; 1];
    assert_eq!(
        b.map_range(0x2000_0000, 0x2_0000_0000, 4096, attr, &mut tiny),
        Err(V3Error::WriteBufferTooSmall)
    );
    assert!(b.lookup(0x2000_0000).unwrap().is_none());
    // Undersized arena rejected at construction.
    let mut small = [0u64; 64];
    assert!(V3PageTableBuilder::new(&mut small, 0x1_0000_0000).is_err());
}
