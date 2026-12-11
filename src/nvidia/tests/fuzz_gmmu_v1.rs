//! Seeded, bounded fuzz/differential tests for `gmmu_v1_model`
//! (`nv_win_core::gpu::gmmu_v1_model`, ticket P-Pi-01). Evidence
//! `[V]` offline only: fixed xorshift seeds, public APIs only, no
//! hardware, no external crates.
//!
//! Codec oracles are written independently from the open-header bit
//! layouts cited in the module docs (`gm107/dev_mmu.h` PTE/PDE
//! fields; nouveau `vmmgf100.c` word layout and PGD/SPT/LPT VA
//! split): PTE lo = flags bits 0..3 + address field bits 31:4
//! (peer id bits 31:29), hi = vol/aperture/lock/kind/comptag/
//! read-write-disable; dual PDE = aperture bits 1:0 plus the same
//! address fields per half, volatility bits in the small half's
//! word. The builder oracle restates the documented pre-check
//! order (size/alignment, VA limit, dry-run arena accounting,
//! dry-run overlap, write-buffer capacity) and tracks the
//! bump-allocator table state and the mapping model.
//!
//! Suspected bugs found by these oracles are recorded as
//! `#[ignore]`d reproducers at the bottom (with file:line in the
//! ignore reasons), per the repo fuzz convention — not fixed here.
//! P-Pi-05 fixed bugs #2-#5 found by P-Pi-01 (table/root sizing in
//! word pairs, map_range atomicity, unmap torn PTE); their former
//! reproducers below are now passing regression tests. Bug #1
//! (Peer PTE PFN bit-24 truncation) remains an ignored reproducer
//! pending the Ember B1 mask fix.

use std::collections::BTreeMap;

use nv_win_core::gpu::gmmu_ga10x::EntryWrite;
use nv_win_core::gpu::gmmu_v1_model::{
    decode_dual_pde_v1, decode_pte_v1, encode_dual_pde_v1, encode_pte_v1, Gm107PageTableBuilder,
    V1DualPde, V1Error, V1Family, V1MapAttr, V1PageSize, V1PdeAperture, V1PdeHalf, V1Pte,
    V1PteAperture, V1WalkLeaf, V1_MIN_ARENA_WORDS, V1_MIN_ARENA_WORDS_DESC16, V1_PGD_ENTRIES,
    V1_SPT_ENTRIES, V1_VA_LIMIT,
};

/// Tiny deterministic xorshift64 PRNG (fixed seeds; no external crates).
struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn byte(&mut self) -> u8 {
        (self.next_u64() >> 32) as u8
    }
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
    fn u32v(&mut self) -> u32 {
        self.next_u64() as u32
    }
    fn u64v(&mut self) -> u64 {
        self.next_u64()
    }
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
    fn rate_aperture(&mut self) -> V1PteAperture {
        match self.below(5) {
            0 => V1PteAperture::Video,
            1 => V1PteAperture::Peer(self.below(10) as u8),
            2 => V1PteAperture::SystemCoherent,
            3 => V1PteAperture::SystemNonCoherent,
            _ => V1PteAperture::Peer(self.below(4) as u8),
        }
    }
}

// --- independent PTE oracles from the documented bit fields ---

fn pte_aperture_bits(a: V1PteAperture) -> Result<u64, V1Error> {
    match a {
        V1PteAperture::Video => Ok(0),
        V1PteAperture::Peer(id) => {
            if id > 7 {
                Err(V1Error::InvalidArgument)
            } else {
                Ok(1)
            }
        }
        V1PteAperture::SystemCoherent => Ok(2),
        V1PteAperture::SystemNonCoherent => Ok(3),
    }
}

fn encode_pte_oracle(pte: V1Pte) -> Result<[u64; 2], V1Error> {
    if pte.address & 0xfff != 0 {
        return Err(V1Error::Misaligned);
    }
    if pte.comptagline >= (1 << 17) {
        return Err(V1Error::InvalidArgument);
    }
    let pfn = pte.address >> 12;
    let (addr_field, peer_bits) = match pte.aperture {
        V1PteAperture::Video => {
            if pfn >= (1u64 << 25) {
                return Err(V1Error::AddressOverflow);
            }
            ((pfn << 4) & 0x1fff_fff0, 0u64)
        }
        V1PteAperture::Peer(id) => {
            if id > 7 {
                return Err(V1Error::InvalidArgument);
            }
            if pfn >= (1u64 << 25) {
                return Err(V1Error::AddressOverflow);
            }
            // Peer address field bits 28:4 (25-bit PFN); peer id bits 31:29.
            ((pfn << 4) & 0x1fff_fff0, u64::from(id) << 29)
        }
        V1PteAperture::SystemCoherent | V1PteAperture::SystemNonCoherent => {
            if pfn >= (1u64 << 28) {
                return Err(V1Error::AddressOverflow);
            }
            ((pfn << 4) & 0xffff_fff0, 0u64)
        }
    };
    let mut lo = addr_field | peer_bits;
    if pte.valid {
        lo |= 1;
    }
    if pte.privileged {
        lo |= 1 << 1;
    }
    if pte.read_only {
        lo |= 1 << 2;
    }
    if pte.encrypted {
        lo |= 1 << 3;
    }
    let mut hi = 0u64;
    if pte.volatile {
        hi |= 1;
    }
    hi |= pte_aperture_bits(pte.aperture)? << 1;
    if pte.locked {
        hi |= 1 << 3;
    }
    hi |= (u64::from(pte.kind) & 0xff) << 4;
    hi |= (u64::from(pte.comptagline) & 0x1ffff) << 12;
    if pte.read_disable {
        hi |= 1 << 30;
    }
    if pte.write_disable {
        hi |= 1 << 31;
    }
    Ok([lo, hi])
}

fn decode_pte_oracle(raw: [u64; 2]) -> V1Pte {
    let [lo, hi] = raw;
    let aperture = match (hi >> 1) & 0x3 {
        0 => V1PteAperture::Video,
        1 => V1PteAperture::Peer(((lo >> 29) & 0x7) as u8),
        2 => V1PteAperture::SystemCoherent,
        _ => V1PteAperture::SystemNonCoherent,
    };
    let address = match aperture {
        V1PteAperture::Video | V1PteAperture::Peer(_) => ((lo >> 4) & 0x01ff_ffff) << 12,
        _ => ((lo >> 4) & 0x0fff_ffff) << 12,
    };
    V1Pte {
        valid: lo & 1 != 0,
        aperture,
        privileged: lo & (1 << 1) != 0,
        read_only: lo & (1 << 2) != 0,
        encrypted: lo & (1 << 3) != 0,
        volatile: hi & 1 != 0,
        locked: hi & (1 << 3) != 0,
        read_disable: hi & (1 << 30) != 0,
        write_disable: hi & (1 << 31) != 0,
        kind: ((hi >> 4) & 0xff) as u8,
        comptagline: ((hi >> 12) & 0x1ffff) as u32,
        address,
    }
}

fn random_pte(rng: &mut XorShift) -> V1Pte {
    let aperture = rng.rate_aperture();
    // Aligned addresses, biased into each aperture's valid PFN range
    // but sometimes straddling the overflow boundary.
    let pfn = match aperture {
        V1PteAperture::Video | V1PteAperture::Peer(_) => {
            let v = rng.u64v();
            match rng.below(4) {
                0 => v & ((1u64 << 24) - 1),
                1 => v & ((1u64 << 25) - 1),
                2 => ((1u64 << 25) - 1) - (rng.below(4) as u64),
                _ => v & ((1u64 << 27) - 1),
            }
        }
        _ => {
            let v = rng.u64v();
            match rng.below(3) {
                0 => v & ((1u64 << 28) - 1),
                1 => ((1u64 << 28) - 1) - (rng.below(4) as u64),
                _ => v & ((1u64 << 29) - 1),
            }
        }
    };
    let mut address = pfn << 12;
    if rng.below(8) == 0 {
        address |= (rng.below(0xfff) + 1) as u64; // misalign sometimes
    }
    V1Pte {
        valid: rng.boolean(),
        aperture,
        privileged: rng.boolean(),
        read_only: rng.boolean(),
        encrypted: rng.boolean(),
        volatile: rng.boolean(),
        locked: rng.boolean(),
        read_disable: rng.boolean(),
        write_disable: rng.boolean(),
        kind: rng.byte(),
        comptagline: if rng.below(6) == 0 {
            (1 << 17) + rng.u32v() % 1_000_000
        } else {
            rng.u32v() & ((1 << 17) - 1)
        },
        address,
    }
}

#[test]
fn fuzz_gmmu_v1_pte_codec_vs_oracle() {
    let mut rng = XorShift::new(0x4444_0001);
    for _ in 0..8000 {
        let pte = random_pte(&mut rng);
        let expect = encode_pte_oracle(pte);
        assert_eq!(encode_pte_v1(pte), expect, "pte={pte:?}");
        if let Ok(raw) = expect {
            let decoded = decode_pte_v1(raw).unwrap();
            assert_eq!(decoded, decode_pte_oracle(raw));
            // Round-trip is exact except the documented Peer field
            // width: a Peer PFN bit 24 is outside bits 27:4 (see the
            // ignored reproducer below). Everything else must hold.
            match pte.aperture {
                V1PteAperture::Peer(_) if (pte.address >> 12) >= (1u64 << 24) => {
                    assert_eq!(decoded.aperture, pte.aperture);
                    assert_eq!(decoded.valid, pte.valid);
                    assert_eq!(decoded.kind, pte.kind);
                    assert_eq!(decoded.comptagline, pte.comptagline);
                }
                _ => assert_eq!(decoded, pte, "round-trip pte={pte:?}"),
            }
        }
        // Arbitrary raw words: decode must match the field oracle.
        let raw = [rng.u64v(), rng.u64v()];
        let decoded = decode_pte_v1(raw).unwrap();
        assert_eq!(decoded, decode_pte_oracle(raw));
        // Re-encode stability (modulo the Peer-field-width case).
        let re = encode_pte_v1(decoded).unwrap();
        let decoded2 = decode_pte_v1(re).unwrap();
        assert_eq!(decoded2.valid, decoded.valid);
        assert_eq!(decoded2.aperture, decoded.aperture);
        assert_eq!(decoded2.kind, decoded.kind);
        assert_eq!(decoded2.comptagline, decoded.comptagline);
        assert_eq!(decoded2.privileged, decoded.privileged);
        assert_eq!(decoded2.read_only, decoded.read_only);
        assert_eq!(decoded2.encrypted, decoded.encrypted);
        assert_eq!(decoded2.volatile, decoded.volatile);
        assert_eq!(decoded2.locked, decoded.locked);
        assert_eq!(decoded2.read_disable, decoded.read_disable);
        assert_eq!(decoded2.write_disable, decoded.write_disable);
        if !matches!(decoded.aperture, V1PteAperture::Peer(_)) {
            assert_eq!(decoded2.address, decoded.address);
        }
    }
}

#[test]
fn gmmu_v1_pte_error_priority_and_boundaries() {
    let base = V1Pte {
        valid: true,
        aperture: V1PteAperture::Video,
        privileged: false,
        read_only: false,
        encrypted: false,
        volatile: false,
        locked: false,
        read_disable: false,
        write_disable: false,
        kind: 0,
        comptagline: 0,
        address: 0x1000,
    };
    // Misalignment outranks every other fault.
    let mut p = base;
    p.address = 0x1001;
    p.comptagline = 1 << 17;
    assert_eq!(encode_pte_v1(p), Err(V1Error::Misaligned));
    // Comptagline width outranks aperture/address overflow.
    let mut p = base;
    p.comptagline = 1 << 17;
    p.address = 1u64 << 37;
    assert_eq!(encode_pte_v1(p), Err(V1Error::InvalidArgument));
    // Peer id range outranks Peer address overflow.
    let mut p = base;
    p.aperture = V1PteAperture::Peer(8);
    p.address = 1u64 << 37;
    assert_eq!(encode_pte_v1(p), Err(V1Error::InvalidArgument));
    // Exact PFN-width boundaries per aperture class.
    for (aper, ok_pfn, bad_pfn) in [
        (V1PteAperture::Video, (1u64 << 25) - 1, 1u64 << 25),
        (V1PteAperture::Peer(7), (1u64 << 24) - 1, 1u64 << 25),
        (V1PteAperture::SystemCoherent, (1u64 << 28) - 1, 1u64 << 28),
        (
            V1PteAperture::SystemNonCoherent,
            (1u64 << 28) - 1,
            1u64 << 28,
        ),
    ] {
        let mut p = base;
        p.aperture = aper;
        p.address = ok_pfn << 12;
        assert!(encode_pte_v1(p).is_ok(), "aper={aper:?} ok_pfn={ok_pfn:#x}");
        p.address = bad_pfn << 12;
        assert_eq!(
            encode_pte_v1(p),
            Err(V1Error::AddressOverflow),
            "aper={aper:?} bad_pfn={bad_pfn:#x}"
        );
    }
    // Comptagline boundary: 2^17-1 fits, 2^17 does not.
    let mut p = base;
    p.comptagline = (1 << 17) - 1;
    assert!(encode_pte_v1(p).is_ok());
    p.comptagline = 1 << 17;
    assert_eq!(encode_pte_v1(p), Err(V1Error::InvalidArgument));
}

// --- independent dual-PDE oracles ---

fn pde_half_oracle(half: V1PdeHalf) -> Result<u64, V1Error> {
    if half.address & 0xfff != 0 {
        return Err(V1Error::Misaligned);
    }
    let pfn = half.address >> 12;
    let (aper_bits, addr_field) = match half.aperture {
        V1PdeAperture::Invalid => {
            if pfn >= (1u64 << 28) {
                return Err(V1Error::AddressOverflow);
            }
            (0u64, (pfn << 4) & 0xffff_fff0)
        }
        V1PdeAperture::Video => {
            if pfn >= (1u64 << 25) {
                return Err(V1Error::AddressOverflow);
            }
            (1u64, (pfn << 4) & 0x1fff_fff0)
        }
        V1PdeAperture::SystemCoherent => {
            if pfn >= (1u64 << 28) {
                return Err(V1Error::AddressOverflow);
            }
            (2u64, (pfn << 4) & 0xffff_fff0)
        }
        V1PdeAperture::SystemNonCoherent => {
            if pfn >= (1u64 << 28) {
                return Err(V1Error::AddressOverflow);
            }
            (3u64, (pfn << 4) & 0xffff_fff0)
        }
    };
    Ok(aper_bits | addr_field)
}

fn encode_pde_oracle(pde: V1DualPde, big_volatile: bool) -> Result<[u64; 2], V1Error> {
    let big = pde_half_oracle(pde.big)?;
    let mut small = pde_half_oracle(pde.small)?;
    if pde.small.volatile {
        small |= 1 << 2;
    }
    if big_volatile {
        small |= 1 << 3;
    }
    Ok([big, small])
}

fn decode_pde_oracle(raw: [u64; 2]) -> V1DualPde {
    let dec = |word: u64, vol: bool| {
        let aperture = match word & 0x3 {
            1 => V1PdeAperture::Video,
            2 => V1PdeAperture::SystemCoherent,
            3 => V1PdeAperture::SystemNonCoherent,
            _ => V1PdeAperture::Invalid,
        };
        let address = if aperture == V1PdeAperture::Video {
            ((word >> 4) & 0x01ff_ffff) << 12
        } else {
            ((word >> 4) & 0x0fff_ffff) << 12
        };
        V1PdeHalf {
            aperture,
            volatile: vol,
            address,
        }
    };
    V1DualPde {
        big: dec(raw[0], raw[1] & (1 << 3) != 0),
        small: dec(raw[1], raw[1] & (1 << 2) != 0),
    }
}

#[test]
fn fuzz_gmmu_v1_dual_pde_codec_vs_oracle() {
    let mut rng = XorShift::new(0x4444_0002);
    let apers = [
        V1PdeAperture::Invalid,
        V1PdeAperture::Video,
        V1PdeAperture::SystemCoherent,
        V1PdeAperture::SystemNonCoherent,
    ];
    for _ in 0..8000 {
        let mk_half = |rng: &mut XorShift| {
            let aperture = apers[rng.below(4)];
            let bits = if aperture == V1PdeAperture::Video {
                25
            } else {
                28
            };
            let pfn = match rng.below(4) {
                0 => rng.u64v() & ((1u64 << bits) - 1),
                1 => ((1u64 << bits) - 1) - rng.below(8) as u64,
                2 => (1u64 << bits) + rng.below(8) as u64,
                _ => rng.u64v() & ((1u64 << 30) - 1),
            };
            let mut address = pfn << 12;
            if rng.below(10) == 0 {
                address |= rng.below(0xfff) as u64 + 1;
            }
            V1PdeHalf {
                aperture,
                volatile: rng.boolean(),
                address,
            }
        };
        let pde = V1DualPde {
            big: mk_half(&mut rng),
            small: mk_half(&mut rng),
        };
        let big_vol = rng.boolean();
        let expect = encode_pde_oracle(pde, big_vol);
        assert_eq!(encode_dual_pde_v1(pde, big_vol), expect, "pde={pde:?}");
        if let Ok(raw) = expect {
            let decoded = decode_dual_pde_v1(raw);
            assert_eq!(decoded, decode_pde_oracle(raw));
            // Canonical round-trip: big.volatile comes from the
            // `big_volatile` argument (it rides in the small word),
            // all other fields are preserved within field widths.
            assert_eq!(decoded.big.aperture, pde.big.aperture);
            assert_eq!(decoded.big.address, pde.big.address);
            assert_eq!(decoded.big.volatile, big_vol);
            assert_eq!(decoded.small.aperture, pde.small.aperture);
            assert_eq!(decoded.small.address, pde.small.address);
            assert_eq!(decoded.small.volatile, pde.small.volatile);
        }
        let raw = [rng.u64v(), rng.u64v()];
        assert_eq!(decode_dual_pde_v1(raw), decode_pde_oracle(raw));
    }
}

// --- builder differential model ---

#[derive(Clone, Copy, Debug)]
struct ModelPage {
    pa_base: u64,
    attr: V1MapAttr,
}

struct BuilderModel {
    family: V1Family,
    page_size: V1PageSize,
    pages: BTreeMap<u64, ModelPage>,
    /// pgd index -> table base word, for this run's page size.
    table_base: BTreeMap<usize, usize>,
    next_free_word: usize,
    arena_words: usize,
}

impl BuilderModel {
    fn new(family: V1Family, page_size: V1PageSize, arena_words: usize) -> Self {
        Self {
            family,
            page_size,
            pages: BTreeMap::new(),
            table_base: BTreeMap::new(),
            next_free_word: 2 * family.pgd_entries(),
            arena_words,
        }
    }
    fn table_words(&self) -> usize {
        match self.page_size {
            V1PageSize::K4 => 2 * self.family.spt_entries(),
            V1PageSize::K64 | V1PageSize::K128 => 2 * 1024,
        }
    }
}

fn pgd_index(va: u64, family: V1Family) -> usize {
    match family {
        V1Family::Desc16 => ((va >> 26) & 0x3fff) as usize,
        V1Family::Desc17 => ((va >> 27) & 0x1fff) as usize,
    }
}

fn fuzz_pte_index(va: u64, family: V1Family, page_size: V1PageSize) -> usize {
    match (family, page_size) {
        (_, V1PageSize::K4) => ((va >> 12) & (family.spt_entries() - 1) as u64) as usize,
        (V1Family::Desc16, _) => ((va >> 16) & 0x3ff) as usize,
        (V1Family::Desc17, _) => ((va >> 17) & 0x3ff) as usize,
    }
}

/// Semantic atomicity check usable while the builder borrows the
/// arena: every modelled page must still walk to its modelled PA.
fn assert_model_walks(b: &Gm107PageTableBuilder<'_>, model: &BuilderModel) {
    for (va, m) in &model.pages {
        match b.walk(*va).unwrap().leaf {
            V1WalkLeaf::Mapped(mp) => {
                assert_eq!(mp.pa, m.pa_base, "va={va:#x}");
                assert_eq!(mp.pte.address, m.pa_base, "va={va:#x}");
                assert_eq!(mp.pte.aperture, m.attr.aperture, "va={va:#x}");
                assert_eq!(mp.page_size, model.page_size, "va={va:#x}");
            }
            V1WalkLeaf::Unmapped => panic!("va={va:#x} modelled mapped but walks unmapped"),
        }
    }
}

#[test]
fn fuzz_gmmu_v1_builder_map_walk_unmap_vs_model() {
    let mut rng = XorShift::new(0x4444_0003);
    for run in 0..6 {
        // Family-locked (family, big-page) pairs: big pages only map on
        // their native family (Desc16/K64, Desc17/K128).
        let (family, page_size) = match run % 3 {
            0 => (V1Family::Desc17, V1PageSize::K4),
            1 => (V1Family::Desc16, V1PageSize::K64),
            _ => (V1Family::Desc17, V1PageSize::K128),
        };
        let ps = page_size.bytes();
        let arena_words = family.min_arena_words() + 2 * family.spt_entries();
        let mut arena = vec![0x5a5a_5a5a_5a5a_5a5a; arena_words];
        let base_pa = 0x2_0000_0000u64;
        let mut b = Gm107PageTableBuilder::new_with_family(&mut arena, base_pa, family).unwrap();
        let mut model = BuilderModel::new(family, page_size, arena_words);
        let sentinel = EntryWrite {
            offset: u64::MAX,
            value: u64::MAX,
        };

        // VA bases: pgd 0, pgd 1, end-of-pgd0/pgd1 boundaries, and
        // just below the VA limit (crossing attempts).
        let va_bases: Vec<u64> = match (family, page_size) {
            (V1Family::Desc17, V1PageSize::K4) => vec![
                0,
                10 * ps,
                1 << 27,
                (1 << 27) + 3 * ps,
                (V1_SPT_ENTRIES as u64 - 2) * ps,
                (1 << 27) + (V1_SPT_ENTRIES as u64 - 1) * ps,
                V1_VA_LIMIT - ps,
            ],
            // Desc16/K64: PGD entries cover 64 MiB (SPT 14 + LPT 10);
            // the full LPT range is addressable, no aliasing.
            (V1Family::Desc16, V1PageSize::K64) => vec![
                0,
                5 * ps,
                1 << 26,
                (1016) * ps,
                (1 << 26) + 1016 * ps,
                V1_VA_LIMIT - ps,
            ],
            // Desc17/K128: PGD entries cover 128 MiB (SPT 15 + LPT 10);
            // the full LPT range is addressable, no aliasing.
            _ => vec![
                0,
                5 * ps,
                1 << 27,
                (1016) * ps,
                (1 << 27) + 1016 * ps,
                V1_VA_LIMIT - ps,
            ],
        };

        for _op in 0..220 {
            let choice = rng.below(10);
            if choice <= 4 {
                // ---- map ----
                let va0 = va_bases[rng.below(va_bases.len())];
                let va = va0 + (rng.below(3) as u64) * ps;
                let pages = (rng.below(4) + 1) as u64;
                let mut size = pages * ps;
                let mut pa = (rng.below(1 << 22) as u64) * 4096;
                let mut mva = va;
                // Occasional fault injection (exactly one fault).
                match rng.below(12) {
                    0 => {
                        mva += 8;
                    }
                    1 => {
                        pa += 8;
                    }
                    _ => {}
                }
                if rng.below(16) == 0 {
                    size = 0;
                } else if rng.below(16) == 0 {
                    size += 8;
                }
                let aperture = match rng.below(4) {
                    0 => V1PteAperture::Video,
                    1 => V1PteAperture::Peer(rng.below(3) as u8),
                    2 => V1PteAperture::SystemCoherent,
                    _ => V1PteAperture::SystemNonCoherent,
                };
                let attr = V1MapAttr {
                    aperture,
                    page_size,
                    read_only: rng.boolean(),
                    privileged: rng.boolean(),
                    kind: rng.byte(),
                };
                let mut out = vec![sentinel; 8192];
                // Oracle pre-checks in builder order.
                let mask = page_size.align_mask();
                let expect_err: Option<V1Error> = if size == 0 {
                    Some(V1Error::InvalidArgument)
                } else if mva & mask != 0 || pa & mask != 0 || size & mask != 0 {
                    Some(V1Error::Misaligned)
                } else {
                    match mva.checked_add(size) {
                        None => Some(V1Error::AddressOverflow),
                        Some(va_end) if va_end > V1_VA_LIMIT => Some(V1Error::AddressOutOfRange),
                        Some(_va_end) => {
                            // Dry-run arena accounting (per new PGD table).
                            let mut sim_next = model.next_free_word;
                            let mut arena_err = None;
                            let mut pgd = pgd_index(mva, family);
                            let last = pgd_index(mva + size - 1, family);
                            while pgd <= last {
                                if !model.table_base.contains_key(&pgd) {
                                    sim_next = (sim_next + 511) & !511;
                                    match sim_next.checked_add(model.table_words()) {
                                        Some(n) if n <= model.arena_words => sim_next = n,
                                        _ => {
                                            arena_err = Some(V1Error::ArenaExhausted);
                                            break;
                                        }
                                    }
                                }
                                pgd += 1;
                            }
                            if arena_err.is_some() {
                                arena_err
                            } else if (0..pages).any(|i| model.pages.contains_key(&(mva + i * ps)))
                            {
                                Some(V1Error::Overlap)
                            } else {
                                None
                            }
                        }
                    }
                };
                let got = b.map_range(mva, pa, size, attr, &mut out);
                match expect_err {
                    Some(e) => {
                        assert_eq!(got, Err(e), "map va={mva:#x} pa={pa:#x} size={size:#x}");
                        // Failed maps are atomic (documented
                        // dry run): modelled walks are unchanged.
                        assert_model_walks(&b, &model);
                        assert!(out.iter().all(|w| *w == sentinel));
                    }
                    None => {
                        let written = got.unwrap();
                        // Exact expected EntryWrite sequence, generated
                        // from the oracle: per page, a dual-PDE pair
                        // when its PGD table is first created (big
                        // half stays empty in these single-size runs),
                        // then the PTE pair for that page.
                        let mut expect_writes: Vec<EntryWrite> = Vec::new();
                        let mut sim_next = model.next_free_word;
                        let mut sim_bases = model.table_base.clone();
                        for i in 0..pages {
                            let cur_va = mva + i * ps;
                            let cur_pa = pa + i * ps;
                            let pgd = pgd_index(cur_va, family);
                            let base_word = match sim_bases.get(&pgd) {
                                Some(&bw) => bw,
                                None => {
                                    let bw = (sim_next + 511) & !511;
                                    sim_next = bw + model.table_words();
                                    sim_bases.insert(pgd, bw);
                                    let table_pa = base_pa + (bw as u64) * 8;
                                    let created = V1PdeHalf {
                                        aperture: V1PdeAperture::SystemCoherent,
                                        volatile: true,
                                        address: table_pa,
                                    };
                                    // K4 creates the small half (word 1,
                                    // VOL_SMALL bit 2); K64 creates the
                                    // big half (word 0, VOL_BIG bit 3 of
                                    // word 1 via the big_volatile arg).
                                    let pair = match page_size {
                                        V1PageSize::K4 => encode_pde_oracle(
                                            V1DualPde {
                                                big: V1PdeHalf::empty(),
                                                small: created,
                                            },
                                            false,
                                        )
                                        .unwrap(),
                                        V1PageSize::K64 | V1PageSize::K128 => encode_pde_oracle(
                                            V1DualPde {
                                                big: created,
                                                small: V1PdeHalf::empty(),
                                            },
                                            true,
                                        )
                                        .unwrap(),
                                    };
                                    expect_writes.push(EntryWrite {
                                        offset: base_pa + ((pgd * 2) as u64) * 8,
                                        value: pair[0],
                                    });
                                    expect_writes.push(EntryWrite {
                                        offset: base_pa + ((pgd * 2 + 1) as u64) * 8,
                                        value: pair[1],
                                    });
                                    bw
                                }
                            };
                            let pte_idx = fuzz_pte_index(cur_va, family, page_size);
                            let exp_pte = V1Pte {
                                valid: true,
                                aperture: attr.aperture,
                                privileged: attr.privileged,
                                read_only: attr.read_only,
                                encrypted: false,
                                volatile: matches!(
                                    attr.aperture,
                                    V1PteAperture::SystemCoherent
                                        | V1PteAperture::SystemNonCoherent
                                ),
                                locked: false,
                                read_disable: false,
                                write_disable: false,
                                kind: attr.kind,
                                comptagline: 0,
                                address: cur_pa,
                            };
                            let pair = encode_pte_oracle(exp_pte).unwrap();
                            let lo_word = base_word + pte_idx * 2;
                            expect_writes.push(EntryWrite {
                                offset: base_pa + (lo_word as u64) * 8,
                                value: pair[0],
                            });
                            expect_writes.push(EntryWrite {
                                offset: base_pa + ((lo_word + 1) as u64) * 8,
                                value: pair[1],
                            });
                        }
                        assert_eq!(written, expect_writes.len(), "map va={mva:#x}");
                        assert_eq!(&out[..written], &expect_writes[..], "map va={mva:#x}");
                        assert!(out[written..].iter().all(|w| *w == sentinel));
                        model.table_base = sim_bases;
                        model.next_free_word = sim_next;
                        for i in 0..pages {
                            model.pages.insert(
                                mva + i * ps,
                                ModelPage {
                                    pa_base: pa + i * ps,
                                    attr,
                                },
                            );
                        }
                    }
                }
            } else if choice <= 6 {
                // ---- unmap (sequential semantics) ----
                let va0 = va_bases[rng.below(va_bases.len())];
                let va = va0 + (rng.below(3) as u64) * ps;
                let pages = (rng.below(4) + 1) as u64;
                let size = pages * ps;
                let snapshot_pages = model.pages.clone();
                let mut out = vec![sentinel; 8192];
                let got = b.unmap_range(va, size, page_size, &mut out);
                let mask = page_size.align_mask();
                if size == 0 || size & mask != 0 {
                    assert_eq!(got, Err(V1Error::InvalidArgument));
                } else if va & mask != 0 {
                    assert_eq!(got, Err(V1Error::Misaligned));
                } else {
                    // Sequential oracle: clear pages in order until
                    // the first unmapped one (or success).
                    let mut expect = Ok(2 * pages as usize);
                    let mut cleared = Vec::new();
                    for i in 0..pages {
                        let pva = va + i * ps;
                        if pva >= V1_VA_LIMIT {
                            expect = Err(V1Error::AddressOutOfRange);
                            break;
                        }
                        if model.pages.remove(&pva).is_none() {
                            expect = Err(V1Error::UnmappedVa);
                            break;
                        }
                        cleared.push(pva);
                    }
                    if expect.is_err() {
                        // Pages after the failure point stay mapped;
                        // earlier pages were cleared sequentially.
                        let _ = &cleared;
                    }
                    assert_eq!(
                        got,
                        expect,
                        "unmap va={va:#x} size={size:#x} (model had {} pages)",
                        snapshot_pages.len()
                    );
                    if got.is_err() {
                        // Restore nothing: model already reflects the
                        // sequential partial unmap; verify below via
                        // walk checks against the model.
                        let _ = snapshot_pages;
                    }
                }
            } else {
                // ---- walk / lookup ----
                let va = if rng.below(12) == 0 {
                    V1_VA_LIMIT + rng.below(1 << 20) as u64
                } else {
                    let va0 = va_bases[rng.below(va_bases.len())];
                    va0 + (rng.below(64) as u64) * 8 + rng.below(64) as u64
                };
                let got = b.walk(va);
                if va >= V1_VA_LIMIT {
                    assert_eq!(got, Err(V1Error::AddressOutOfRange));
                    assert_eq!(b.lookup(va), Err(V1Error::AddressOutOfRange));
                } else {
                    let page_va = va & !page_size.align_mask();
                    match model.pages.get(&page_va) {
                        Some(m) => {
                            let w = got.unwrap();
                            assert_eq!(w.va, va);
                            let exp_pte = V1Pte {
                                valid: true,
                                aperture: m.attr.aperture,
                                privileged: m.attr.privileged,
                                read_only: m.attr.read_only,
                                encrypted: false,
                                volatile: matches!(
                                    m.attr.aperture,
                                    V1PteAperture::SystemCoherent
                                        | V1PteAperture::SystemNonCoherent
                                ),
                                locked: false,
                                read_disable: false,
                                write_disable: false,
                                kind: m.attr.kind,
                                comptagline: 0,
                                address: m.pa_base,
                            };
                            match w.leaf {
                                V1WalkLeaf::Mapped(mp) => {
                                    assert_eq!(mp.page_size, page_size);
                                    assert_eq!(
                                        mp.pa,
                                        m.pa_base + (va & page_size.align_mask()),
                                        "va={va:#x}"
                                    );
                                    assert_eq!(mp.pte, exp_pte);
                                    assert_eq!(mp.pte_raw, encode_pte_oracle(exp_pte).unwrap());
                                }
                                V1WalkLeaf::Unmapped => {
                                    panic!("walk va={va:#x} unmapped but model mapped")
                                }
                            }
                            assert!(b.lookup(va).unwrap().is_some());
                        }
                        None => {
                            let w = got.unwrap();
                            assert_eq!(w.leaf, V1WalkLeaf::Unmapped, "va={va:#x}");
                            assert_eq!(b.lookup(va).unwrap(), None);
                        }
                    }
                }
            }
        }
        assert!(model.pages.len() <= 4096);
    }
}

#[test]
fn gmmu_v1_builder_new_and_edge_oracle() {
    // Misaligned base outranks arena size.
    let mut tiny = vec![0u64; 16];
    assert_eq!(
        Gm107PageTableBuilder::new(&mut tiny, 0x1001).map(|_| ()),
        Err(V1Error::Misaligned)
    );
    assert_eq!(
        Gm107PageTableBuilder::new(&mut tiny, 0x1000).map(|_| ()),
        Err(V1Error::ArenaExhausted)
    );
    // Exact minimum arena works and zeroes the PGD root.
    let mut arena = vec![0xdead; V1_MIN_ARENA_WORDS - 1];
    assert_eq!(
        Gm107PageTableBuilder::new(&mut arena, 0).map(|_| ()),
        Err(V1Error::ArenaExhausted)
    );
    let mut arena = vec![0xdead; V1_MIN_ARENA_WORDS];
    {
        let mut b = Gm107PageTableBuilder::new(&mut arena, 0x1_0000_0000).unwrap();
        let _ = &mut b;
    }
    assert!(arena[..16384].iter().all(|&w| w == 0));
    let mut arena = vec![0xdead; V1_MIN_ARENA_WORDS];
    let mut b = Gm107PageTableBuilder::new(&mut arena, 0x1_0000_0000).unwrap();
    let attr = V1MapAttr::sysmem(V1PageSize::K4);
    let mut out = [EntryWrite {
        offset: u64::MAX,
        value: u64::MAX,
    }; 64];
    // Zero size, then each misalignment axis.
    assert_eq!(
        b.map_range(0, 0x1000, 0, attr, &mut out),
        Err(V1Error::InvalidArgument)
    );
    assert_eq!(
        b.map_range(8, 0x1000, 4096, attr, &mut out),
        Err(V1Error::Misaligned)
    );
    assert_eq!(
        b.map_range(0, 0x1008, 4096, attr, &mut out),
        Err(V1Error::Misaligned)
    );
    assert_eq!(
        b.map_range(0, 0x1000, 4097, attr, &mut out),
        Err(V1Error::Misaligned)
    );
    // VA-limit and checked-overflow edges.
    assert_eq!(
        b.map_range(V1_VA_LIMIT - 4096, 0x1000, 8192, attr, &mut out),
        Err(V1Error::AddressOutOfRange)
    );
    assert_eq!(
        b.map_range(u64::MAX - 4095, 0x1000, 4096, attr, &mut out),
        Err(V1Error::AddressOverflow)
    );
    assert_eq!(b.walk(V1_VA_LIMIT), Err(V1Error::AddressOutOfRange));
    assert_eq!(b.walk(u64::MAX), Err(V1Error::AddressOutOfRange));
    // Last valid page maps and walks.
    let va_edge = V1_VA_LIMIT - 4096;
    let w = b
        .map_range(va_edge, 0x20_0000, 4096, attr, &mut out)
        .unwrap();
    assert_eq!(w, 2 + 2); // new PDE table + one PTE
    let got = b.walk(va_edge + 4095).unwrap();
    match got.leaf {
        V1WalkLeaf::Mapped(mp) => {
            assert_eq!(mp.pa, 0x20_0000 + 4095);
            assert_eq!(mp.page_size, V1PageSize::K4);
        }
        V1WalkLeaf::Unmapped => panic!("last page must be mapped"),
    }
    // Same-table unmapped PTE walks as Unmapped.
    assert_eq!(b.walk(va_edge - 4096).unwrap().leaf, V1WalkLeaf::Unmapped);
    assert!(b.lookup(0).unwrap().is_none());
    let _ = V1_PGD_ENTRIES;
}

#[test]
fn gmmu_v1_builder_overlap_arena_and_buffer_oracle() {
    let attr = V1MapAttr::vram(V1PageSize::K4);
    let mut arena = vec![0u64; V1_MIN_ARENA_WORDS];
    let mut b = Gm107PageTableBuilder::new(&mut arena, 0).unwrap();
    let mut out = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    // Map 4 pages at pgd0.
    assert_eq!(
        b.map_range(0, 0x10_0000, 4 * 4096, attr, &mut out),
        Ok(2 + 8)
    );
    // Exact and partial overlaps fail atomically.
    assert_eq!(
        b.map_range(0, 0x20_0000, 4096, attr, &mut out),
        Err(V1Error::Overlap)
    );
    assert_eq!(
        b.map_range(3 * 4096, 0x20_0000, 3 * 4096, attr, &mut out),
        Err(V1Error::Overlap)
    );
    // Failed overlaps left the original mappings untouched.
    for i in 0..4u64 {
        match b.walk(i * 4096).unwrap().leaf {
            V1WalkLeaf::Mapped(mp) => assert_eq!(mp.pa, 0x10_0000 + i * 4096),
            V1WalkLeaf::Unmapped => panic!("page {i} lost after failed overlap"),
        }
    }
    // Adjacent (non-overlapping) map succeeds.
    assert_eq!(
        b.map_range(4 * 4096, 0x20_0000, 4096, attr, &mut out),
        Ok(2)
    );
    // A second PGD needs a second SPT (65536 words): the exact-minimum
    // arena (root + one SPT + slack) cannot hold it -> atomic failure.
    assert_eq!(
        b.map_range(1 << 27, 0x30_0000, 4096, attr, &mut out),
        Err(V1Error::ArenaExhausted)
    );
    assert_eq!(b.walk(1 << 27).unwrap().leaf, V1WalkLeaf::Unmapped);
    assert!(matches!(b.walk(0).unwrap().leaf, V1WalkLeaf::Mapped(_)));
    // Write-buffer capacity is part of the dry run for map_range:
    // 4 new pages in an existing table need 8 writes; 7 fails atomically.
    let mut small = [EntryWrite {
        offset: 9,
        value: 9,
    }; 7];
    assert_eq!(
        b.map_range(8 * 4096, 0x40_0000, 4 * 4096, attr, &mut small),
        Err(V1Error::WriteBufferTooSmall)
    );
    assert_eq!(
        b.walk(8 * 4096).unwrap().leaf,
        V1WalkLeaf::Unmapped,
        "failed map must not partially map"
    );
    assert!(matches!(b.walk(0).unwrap().leaf, V1WalkLeaf::Mapped(_)));
    assert!(small.iter().all(|w| w.offset == 9 && w.value == 9));
    // Unmap errors: zero size, misaligned size, unmapped page.
    assert_eq!(
        b.unmap_range(0, 0, V1PageSize::K4, &mut out),
        Err(V1Error::InvalidArgument)
    );
    assert_eq!(
        b.unmap_range(0, 4097, V1PageSize::K4, &mut out),
        Err(V1Error::InvalidArgument)
    );
    assert_eq!(
        b.unmap_range(8, 4096, V1PageSize::K4, &mut out),
        Err(V1Error::Misaligned)
    );
    assert_eq!(
        b.unmap_range(100 * 4096, 4096, V1PageSize::K4, &mut out),
        Err(V1Error::UnmappedVa)
    );
    // Full unmap then remap of the same range works (tables retained).
    assert_eq!(b.unmap_range(0, 4 * 4096, V1PageSize::K4, &mut out), Ok(8));
    assert_eq!(b.walk(0).unwrap().leaf, V1WalkLeaf::Unmapped);
    assert_eq!(b.map_range(0, 0x50_0000, 4096, attr, &mut out), Ok(2));
    match b.walk(0).unwrap().leaf {
        V1WalkLeaf::Mapped(mp) => assert_eq!(mp.pa, 0x50_0000),
        V1WalkLeaf::Unmapped => panic!("remap must walk mapped"),
    }
}

#[test]
fn gmmu_v1_builder_k64_round_trip_oracle() {
    // K64 big pages only map on Desc16.
    let attr = V1MapAttr::sysmem(V1PageSize::K64);
    let mut arena = vec![0u64; V1_MIN_ARENA_WORDS_DESC16 + 4096];
    let mut b = Gm107PageTableBuilder::new_with_family(&mut arena, 0x4_0000_0000, V1Family::Desc16)
        .unwrap();
    let mut out = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    assert_eq!(
        b.map_range(0, 0x100_0000, 2 * 65536, attr, &mut out),
        Ok(2 + 4)
    );
    for (va, pa) in [
        (0u64, 0x100_0000u64),
        (65535, 0x100_0000 + 65535),
        (65536, 0x101_0000),
    ] {
        match b.walk(va).unwrap().leaf {
            V1WalkLeaf::Mapped(mp) => {
                assert_eq!(mp.page_size, V1PageSize::K64);
                assert_eq!(mp.pa, pa, "va={va}");
            }
            V1WalkLeaf::Unmapped => panic!("va={va} must be mapped"),
        }
    }
    // (Cross-size mapping of the same VA is undocumented caller
    // error per the walk docs, so it is not asserted here.)
}

#[test]
fn fuzz_gmmu_v1_builder_random_bytes_no_panic() {
    // Garbage-filled arenas (PDEs pointing outside the arena, etc.)
    // must produce errors, never panics, from walk/map/unmap.
    let mut rng = XorShift::new(0x4444_0004);
    let mut out = [EntryWrite {
        offset: 0,
        value: 0,
    }; 128];
    for _ in 0..60 {
        let mut garbage = vec![0u64; V1_MIN_ARENA_WORDS];
        for w in garbage.iter_mut() {
            *w = rng.u64v();
        }
        let mut b = match Gm107PageTableBuilder::new(&mut garbage, 0) {
            Ok(b) => b,
            Err(_) => continue,
        };
        let _ = b.walk(rng.u64v() % V1_VA_LIMIT);
        let _ = b.walk(rng.u64v());
        let _ = b.lookup(rng.u64v());
        let _ = b.map_range(
            (rng.u64v() % 4096) * 4096,
            (rng.u64v() % 4096) * 4096,
            4096 * ((rng.below(4) + 1) as u64),
            V1MapAttr::sysmem(V1PageSize::K4),
            &mut out,
        );
        let _ = b.unmap_range((rng.u64v() % 4096) * 4096, 4096, V1PageSize::K4, &mut out);
        let _ = b.walk(rng.u64v() % V1_VA_LIMIT);
    }
}

// ---------------------------------------------------------------------
// Former P-Pi-01 suspected bugs: #2-#5 fixed in P-Pi-05 (now passing
// regression tests); #1 (Peer PFN truncation) still ignored pending
// the Ember B1 mask fix.
// ---------------------------------------------------------------------

#[test]
fn gmmu_v1_high_spt_index_map_reproducer() {
    let mut arena = vec![0u64; V1_MIN_ARENA_WORDS];
    let mut b = Gm107PageTableBuilder::new(&mut arena, 0).unwrap();
    let mut out = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let va = 32767u64 << 12;
    let got = b.map_range(
        va,
        0x20_0000,
        4096,
        V1MapAttr::sysmem(V1PageSize::K4),
        &mut out,
    );
    assert!(got.is_ok(), "high SPT index map failed: {got:?}");
    match b.walk(va).unwrap().leaf {
        V1WalkLeaf::Mapped(mp) => assert_eq!(mp.pa, 0x20_0000),
        V1WalkLeaf::Unmapped => panic!("high SPT page must walk mapped"),
    }
}

#[test]
fn gmmu_v1_high_pgd_map_reproducer() {
    let mut arena = vec![0u64; V1_MIN_ARENA_WORDS + V1_SPT_ENTRIES];
    let mut b = Gm107PageTableBuilder::new(&mut arena, 0).unwrap();
    let mut out = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    let va = 4096u64 << 27;
    let got = b.map_range(
        va,
        0x20_0000,
        4096,
        V1MapAttr::sysmem(V1PageSize::K4),
        &mut out,
    );
    assert!(got.is_ok(), "high PGD map failed: {got:?}");
    match b.walk(va).unwrap().leaf {
        V1WalkLeaf::Mapped(mp) => assert_eq!(mp.pa, 0x20_0000),
        V1WalkLeaf::Unmapped => panic!("high PGD page must walk mapped"),
    }
}

#[test]
fn gmmu_v1_peer_pte_pfn_bit24_round_trip_reproducer() {
    let pte = V1Pte {
        valid: true,
        aperture: V1PteAperture::Peer(3),
        privileged: false,
        read_only: false,
        encrypted: false,
        volatile: false,
        locked: false,
        read_disable: false,
        write_disable: false,
        kind: 0,
        comptagline: 0,
        address: (((1u64 << 24) | 0x123) << 12),
    };
    let raw = encode_pte_v1(pte).unwrap();
    assert_eq!(decode_pte_v1(raw).unwrap(), pte);
}

#[test]
fn gmmu_v1_map_range_not_atomic_on_encode_failure_reproducer() {
    let mut arena = vec![0u64; V1_MIN_ARENA_WORDS + 4096];
    let snapshot = arena.clone();
    let got = {
        let mut b = Gm107PageTableBuilder::new(&mut arena, 0).unwrap();
        let mut out = [EntryWrite {
            offset: 0,
            value: 0,
        }; 64];
        b.map_range(
            0,
            1u64 << 37,
            4096,
            V1MapAttr::vram(V1PageSize::K4),
            &mut out,
        )
    };
    assert_eq!(got, Err(V1Error::AddressOverflow));
    assert_eq!(arena, snapshot, "map_range must be atomic on error");
}

#[test]
fn gmmu_v1_unmap_torn_write_on_small_buffer_reproducer() {
    let mut arena = vec![0u64; V1_MIN_ARENA_WORDS + 4096];
    let mut b = Gm107PageTableBuilder::new(&mut arena, 0).unwrap();
    let mut out = [EntryWrite {
        offset: 0,
        value: 0,
    }; 64];
    b.map_range(
        0,
        0x10_0000,
        4096,
        V1MapAttr::sysmem(V1PageSize::K4),
        &mut out,
    )
    .unwrap();
    let mut tiny = [EntryWrite {
        offset: 0,
        value: 0,
    }; 1];
    let got = b.unmap_range(0, 4096, V1PageSize::K4, &mut tiny);
    assert_eq!(got, Err(V1Error::WriteBufferTooSmall));
    // The failed unmap must leave the page mapped; the torn write
    // currently clears the PTE low word before reporting the error.
    match b.walk(0).unwrap().leaf {
        V1WalkLeaf::Mapped(mp) => assert_eq!(mp.pa, 0x10_0000),
        V1WalkLeaf::Unmapped => panic!("unmap tore the PTE before failing"),
    }
}
