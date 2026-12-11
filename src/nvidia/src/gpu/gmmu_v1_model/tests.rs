use super::*;

fn test_builder(arena: &mut [u64]) -> Gm107PageTableBuilder<'_> {
    Gm107PageTableBuilder::new(arena, 0x1_0000_0000).unwrap()
}

#[test]
fn pte_bit_round_trips_match_header_fields() {
    // Hand-computed from gm107/dev_mmu.h: valid=1, priv=1, ro=0, enc=0,
    // sys aperture (word0 31:4 = PA>>12), word1: vol=1, aper=syscoh(2),
    // kind=0x06, comptag=0x42.
    let pte = V1Pte {
        valid: true,
        aperture: V1PteAperture::SystemCoherent,
        privileged: true,
        read_only: false,
        encrypted: false,
        volatile: true,
        locked: false,
        read_disable: false,
        write_disable: false,
        kind: 0x06,
        comptagline: 0x42,
        address: 0x1_2345_6000,
    };
    let raw = encode_pte_v1(pte).unwrap();
    assert_eq!(raw[0] & 0x3, 0x3); // valid + priv
    assert_eq!((raw[0] >> 4) & 0x0fff_ffff, 0x0012_3456);
    assert_eq!(raw[1] & 0x1, 0x1); // vol
    assert_eq!((raw[1] >> 1) & 0x3, 0x2); // syscoh
    assert_eq!((raw[1] >> 4) & 0xff, 0x06); // kind
    assert_eq!((raw[1] >> 12) & 0x1ffff, 0x42); // comptagline
    assert_eq!(decode_pte_v1(raw).unwrap(), pte);

    // Vidmem variant: 25-bit PFN + no vol.
    let vid = V1Pte {
        valid: true,
        aperture: V1PteAperture::Video,
        privileged: false,
        read_only: true,
        encrypted: false,
        volatile: false,
        locked: false,
        read_disable: false,
        write_disable: false,
        kind: 0,
        comptagline: 0,
        address: 0x1F_1234_5000,
    };
    let raw = encode_pte_v1(vid).unwrap();
    assert_eq!((raw[0] >> 4) & 0x01ff_ffff, 0x01F1_2345);
    assert_eq!((raw[1] >> 1) & 0x3, 0x0);
    assert_eq!(decode_pte_v1(raw).unwrap(), vid);

    // Peer aperture carries the 3-bit id in word0 31:29.
    let peer = V1Pte {
        aperture: V1PteAperture::Peer(5),
        address: 0x1000,
        ..V1Pte::empty()
    };
    let raw = encode_pte_v1(peer).unwrap();
    assert_eq!((raw[0] >> 29) & 0x7, 5);
    assert_eq!(decode_pte_v1(raw).unwrap().aperture, V1PteAperture::Peer(5));

    // Misaligned address and oversized comptag fail closed.
    assert_eq!(
        encode_pte_v1(V1Pte {
            address: 0x1001,
            ..V1Pte::empty()
        }),
        Err(V1Error::Misaligned)
    );
    assert_eq!(
        encode_pte_v1(V1Pte {
            comptagline: 1 << 17,
            ..V1Pte::empty()
        }),
        Err(V1Error::InvalidArgument)
    );
    // Sysmem PA beyond 40 bits fails closed.
    assert_eq!(
        encode_pte_v1(V1Pte {
            valid: true,
            aperture: V1PteAperture::SystemCoherent,
            address: 1u64 << 40,
            ..V1Pte::empty()
        }),
        Err(V1Error::AddressOverflow)
    );
}

#[test]
fn pde_dual_halves_round_trip() {
    let pde = V1DualPde {
        big: V1PdeHalf {
            aperture: V1PdeAperture::SystemCoherent,
            volatile: false,
            address: 0x1_0000_0000,
        },
        small: V1PdeHalf {
            aperture: V1PdeAperture::SystemCoherent,
            volatile: true,
            address: 0x1_0000_8000,
        },
    };
    // VOL_BIG rides in the small half's word (dev_mmu.h:46-47).
    let raw = encode_dual_pde_v1(pde, true).unwrap();
    assert_eq!(raw[0] & 0x3, 0x2);
    assert_eq!(raw[1] & 0x3, 0x2);
    assert_eq!(raw[1] & (1 << 2), 1 << 2); // VOL_SMALL
    assert_eq!(raw[1] & (1 << 3), 1 << 3); // VOL_BIG
    let back = decode_dual_pde_v1(raw);
    assert_eq!(back.big.aperture, V1PdeAperture::SystemCoherent);
    assert_eq!(back.big.address, 0x1_0000_0000);
    assert!(back.big.volatile);
    assert_eq!(back.small.address, 0x1_0000_8000);
    assert!(back.small.volatile);

    // Invalid halves stay invalid through the round trip.
    let empty = V1DualPde {
        big: V1PdeHalf::empty(),
        small: V1PdeHalf::empty(),
    };
    let raw = encode_dual_pde_v1(empty, false).unwrap();
    assert_eq!(raw, [0, 0]);
    let back = decode_dual_pde_v1(raw);
    assert_eq!(back.big.aperture, V1PdeAperture::Invalid);
    assert_eq!(back.small.aperture, V1PdeAperture::Invalid);
}

#[test]
fn map_range_walk_lookup_unmap_round_trip() {
    let mut arena = [0u64; V1_MIN_ARENA_WORDS + 1024];
    let mut b = test_builder(&mut arena);
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let attr = V1MapAttr::sysmem(V1PageSize::K4);
    // Two pages in one SPT: 1 PDE dual write (2) + 2 PTE writes (2x2).
    let n = b
        .map_range(0x1000_0000, 0x2_0000_0000, 8192, attr, &mut writes)
        .unwrap();
    assert_eq!(n, 2 + 4);

    // Walk resolves the physical address plus the page offset.
    let walk = b.walk(0x1000_0123).unwrap();
    match walk.leaf {
        V1WalkLeaf::Mapped(m) => {
            assert_eq!(m.page_size, V1PageSize::K4);
            assert_eq!(m.pa, 0x2_0000_0123);
            assert_eq!(m.pte.aperture, V1PteAperture::SystemCoherent);
        }
        V1WalkLeaf::Unmapped => panic!("expected mapping"),
    }
    assert_eq!(b.lookup(0x1000_1000).unwrap().unwrap().pa, 0x2_0000_1000);
    assert!(b.lookup(0x2000_0000).unwrap().is_none());

    // Overlapping map fails closed without recording writes.
    let mut w2 = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    assert_eq!(
        b.map_range(0x1000_0000, 0x3_0000_0000, 4096, attr, &mut w2),
        Err(V1Error::Overlap)
    );

    // Unmap and confirm the VA is free; second unmap fails closed.
    let mut uw = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let un = b
        .unmap_range(0x1000_0000, 8192, V1PageSize::K4, &mut uw)
        .unwrap();
    assert_eq!(un, 4);
    assert!(b.lookup(0x1000_0000).unwrap().is_none());
    assert_eq!(
        b.unmap_range(0x1000_0000, 4096, V1PageSize::K4, &mut uw),
        Err(V1Error::UnmappedVa)
    );
}

#[test]
fn map_64k_big_page_round_trip_desc16() {
    // 64 KiB big pages only exist on Desc16 (PGD 14 + SPT 14, 64 KiB LPT
    // stride, vmmgf100.c:167-175, vmmgm200.c:133-136).
    let mut arena = [0u64; V1_MIN_ARENA_WORDS_DESC16 + 2048];
    let mut b = Gm107PageTableBuilder::new_with_family(&mut arena, 0x1_0000_0000, V1Family::Desc16)
        .unwrap();
    assert_eq!(b.family(), V1Family::Desc16);
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let attr = V1MapAttr::vram(V1PageSize::K64);
    // 128 MiB-aligned VA, one LPT: 1 PDE dual write + 1 PTE write pair.
    let n = b
        .map_range(0x0800_0000, 0x10_0000_0000, 65536, attr, &mut writes)
        .unwrap();
    assert_eq!(n, 2 + 2);
    let walk = b.walk(0x0800_4321).unwrap();
    match walk.leaf {
        V1WalkLeaf::Mapped(m) => {
            assert_eq!(m.page_size, V1PageSize::K64);
            assert_eq!(m.pa, 0x10_0000_0000 + 0x4321);
            assert_eq!(m.pte.aperture, V1PteAperture::Video);
        }
        V1WalkLeaf::Unmapped => panic!("expected mapping"),
    }
    // A neighboring PGD entry gets its own LPT (1 PDE dual write + 1 PTE
    // write pair); no aliasing across entries.
    let n2 = b
        .map_range(0x0C00_0000, 0x10_0020_0000, 65536, attr, &mut writes)
        .unwrap();
    assert_eq!(n2, 2 + 2);
    let w2 = b.walk(0x0C00_0010).unwrap();
    match w2.leaf {
        V1WalkLeaf::Mapped(m) => assert_eq!(m.pa, 0x10_0020_0010),
        V1WalkLeaf::Unmapped => panic!("expected mapping"),
    }
}

#[test]
fn map_128k_big_page_round_trip_desc17() {
    // 128 KiB big pages only exist on Desc17 (PGD 13 + SPT 15, 128 KiB LPT
    // stride, vmmgf100.c:153-165, vmmgm200.c:117-120).
    let mut arena = [0u64; V1_MIN_ARENA_WORDS + 2048];
    let mut b = test_builder(&mut arena);
    assert_eq!(b.family(), V1Family::Desc17);
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let attr = V1MapAttr::vram(V1PageSize::K128);
    let n = b
        .map_range(0x0800_0000, 0x10_0000_0000, 131072, attr, &mut writes)
        .unwrap();
    assert_eq!(n, 2 + 2);
    let walk = b.walk(0x0801_4321).unwrap();
    match walk.leaf {
        V1WalkLeaf::Mapped(m) => {
            assert_eq!(m.page_size, V1PageSize::K128);
            assert_eq!(m.pa, 0x10_0000_0000 + 0x14321);
            assert_eq!(m.pte.aperture, V1PteAperture::Video);
        }
        V1WalkLeaf::Unmapped => panic!("expected mapping"),
    }
}

#[test]
fn cross_family_big_pages_fail_closed() {
    let mut arena17 = [0u64; V1_MIN_ARENA_WORDS + 64];
    let mut b17 = test_builder(&mut arena17);
    let mut arena16 = [0u64; V1_MIN_ARENA_WORDS_DESC16 + 64];
    let mut b16 =
        Gm107PageTableBuilder::new_with_family(&mut arena16, 0x1_0000_0000, V1Family::Desc16)
            .unwrap();
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    // K64 on Desc17 and K128 on Desc16 are rejected before any write.
    assert_eq!(
        b17.map_range(
            0x0800_0000,
            0x10_0000_0000,
            65536,
            V1MapAttr::vram(V1PageSize::K64),
            &mut writes
        ),
        Err(V1Error::InvalidArgument)
    );
    assert_eq!(
        b16.map_range(
            0x0800_0000,
            0x10_0000_0000,
            131072,
            V1MapAttr::vram(V1PageSize::K128),
            &mut writes
        ),
        Err(V1Error::InvalidArgument)
    );
    // Walk/unmap with the wrong family size is rejected too.
    assert_eq!(
        b17.unmap_range(0x0800_0000, 65536, V1PageSize::K64, &mut writes),
        Err(V1Error::InvalidArgument)
    );
    // Desc16 builder rejects an undersized arena at construction (its PGD
    // root alone needs twice the Desc17 words).
    let mut small = [0u64; 1024];
    assert!(small.len() < V1_MIN_ARENA_WORDS_DESC16);
    assert_eq!(
        Gm107PageTableBuilder::new_with_family(&mut small, 0x1_0000_0000, V1Family::Desc16).err(),
        Some(V1Error::ArenaExhausted)
    );
}

#[test]
fn bad_arguments_fail_closed() {
    let mut arena = [0u64; V1_MIN_ARENA_WORDS];
    let mut b = test_builder(&mut arena);
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let attr = V1MapAttr::sysmem(V1PageSize::K4);
    assert_eq!(
        b.map_range(0x1000_0001, 0x2_0000_0000, 4096, attr, &mut writes),
        Err(V1Error::Misaligned)
    );
    assert_eq!(
        b.map_range(0x1000_0000, 0x2_0000_0000, 0, attr, &mut writes),
        Err(V1Error::InvalidArgument)
    );
    assert_eq!(
        b.map_range(V1_VA_LIMIT - 4096, 0x2_0000_0000, 8192, attr, &mut writes),
        Err(V1Error::AddressOutOfRange)
    );
    // Short write buffer fails before touching the tables.
    let mut tiny = [EntryWrite {
        offset: 0,
        value: 0,
    }; 1];
    assert_eq!(
        b.map_range(0x2000_0000, 0x2_0000_0000, 4096, attr, &mut tiny),
        Err(V1Error::WriteBufferTooSmall)
    );
    assert!(b.lookup(0x2000_0000).unwrap().is_none());
    // Undersized arena rejected at construction.
    let mut small = [0u64; 64];
    assert!(Gm107PageTableBuilder::new(&mut small, 0x1_0000_0000).is_err());
}
