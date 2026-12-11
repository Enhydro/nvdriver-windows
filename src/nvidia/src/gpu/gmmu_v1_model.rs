//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` Maxwell (`GM10x`/`GM200`)
//! GMMU v1 page-table codecs and bounded table builder.
//!
//! Zero MMIO/I/O, zero heap, zero unchecked indexing. Encodes/decodes the
//! dual page-table directory (`PDE`: big/small halves) and 8-byte `PTE`
//! format, and maps/unmaps/verifies virtual ranges over a caller-provided
//! `u64` arena, recording every ordered 8-byte entry write
//! ([`gmmu_ga10x::EntryWrite`]) for the KMD/GSP to perform.
//!
//! Clean-room open-source provenance (read-only):
//! - `open-gpu-kernel-modules/.../maxwell/gm107/dev_mmu.h` (exact v1
//!   bitfields: `NV_MMU_PDE_APERTURE_{BIG,SMALL}` lines 26-30/38-42,
//!   `NV_MMU_PDE_SIZE` lines 31-35, `NV_MMU_PDE_ADDRESS_{BIG,SMALL}_{SYS,VID}`
//!   lines 36-37/49-50, `NV_MMU_PDE_VOL_{SMALL,BIG}` lines 43-47,
//!   `NV_MMU_PDE_ADDRESS_SHIFT` line 51, `NV_MMU_PDE__SIZE` line 52,
//!   `NV_MMU_PTE_{VALID,PRIVILEGE,READ_ONLY,ENCRYPTED}` lines 53-64,
//!   `NV_MMU_PTE_ADDRESS_{SYS,VID,VID_PEER}` lines 65-76,
//!   `NV_MMU_PTE_{VOL,APERTURE,LOCK}` lines 76-85,
//!   `NV_MMU_PTE_COMPTAGLINE` line 86, `NV_MMU_PTE_{READ,WRITE}_DISABLE`
//!   lines 88-93, `NV_MMU_PTE_ADDRESS_SHIFT` line 94, `NV_MMU_PTE__SIZE`
//!   line 95, `NV_MMU_PTE_KIND` line 96)
//! - `linux-nouveau/.../nvkm/subdev/mmu/vmmgf100.c` (v1 PTE word layout
//!   `base = (addr >> 8) | type`, lines 32-57; dual-PDE halves with per-half
//!   aperture + `VOL` bits, lines 106-139; families: `Desc17` = `PGD 13` +
//!   `SPT 15` + `12` at lines 153-165, `Desc16` = `PGD 14` + `SPT 14` + `12`
//!   at lines 167-175; family selected by `fb->page`, lines 408-413;
//!   sparse `SIZE` field left `FULL`)
//! - `linux-nouveau/.../nvkm/subdev/mmu/vmmgm200.c:111-136` (Maxwell
//!   `Desc17`: root shift 27 `PGD 13`, shift 17 `LPT 10`, shift 12 `SPT 15`;
//!   `Desc16`: root shift 27 `PGD 14`, shift 16 `LPT 10`, shift 12 `SPT 14`)
//! - `linux-nouveau/.../nvkm/subdev/fb/base.c:278` + `fb/gm107.c:36`
//!   (family source: `fb->page`, Maxwell-GeForce default 17)
//!
//! Anything beyond the lines cited above — exact per-SKU VA limits past
//! 40 bits, fault-replay/compression behavior, live invalidate sequencing —
//! is explicitly UNVERIFIED.

#[cfg(test)]
mod tests;

use super::gmmu_ga10x::EntryWrite;

// ---------------------------------------------------------------------------
// Verified layout constants
// ---------------------------------------------------------------------------

/// v1 virtual address width (both families: `14 + 14 + 12 = 40` and
/// `13 + 15 + 12 = 40`, `vmmgf100.c:153-157`, `vmmgm200.c:111-136`).
pub const V1_VA_BITS: u8 = 40;
/// Exclusive upper bound on valid v1 GPU virtual addresses.
pub const V1_VA_LIMIT: u64 = 1u64 << V1_VA_BITS;
/// Desc17 PGD index width (`vmmgf100.c:156` / `vmmgm200.c:119`: `PGD, 13`).
pub const V1_PGD_BITS: u32 = 13;
/// Desc17 PGD entry count (8 KiB root).
pub const V1_PGD_ENTRIES: usize = 8192;
/// Desc17 small-page table index width (`vmmgf100.c:153`: `SPT, 15`).
pub const V1_SPT_BITS: u32 = 15;
/// Desc17 small-page table entry count (256 KiB per table).
pub const V1_SPT_ENTRIES: usize = 32768;
/// Desc16 PGD index width (`vmmgf100.c:173` / `vmmgm200.c:134`: `PGD, 14`).
pub const V1_PGD_BITS_DESC16: u32 = 14;
/// Desc16 PGD entry count (16 KiB root).
pub const V1_PGD_ENTRIES_DESC16: usize = 16384;
/// Desc16 small-page table index width (`vmmgf100.c:168`: `SPT, 14`).
pub const V1_SPT_BITS_DESC16: u32 = 14;
/// Desc16 small-page table entry count (128 KiB per table).
pub const V1_SPT_ENTRIES_DESC16: usize = 16384;
/// Large-page table index width, both families (`vmmgm200.c:75-77,118,133`:
/// `LPT, 10`).
pub const V1_LPT_BITS: u32 = 10;
/// Large-page table entry count (8 KiB per table).
pub const V1_LPT_ENTRIES: usize = 1024;
/// Desc16 LPT page shift: 64 KiB big pages (`vmmgm200.c:133-136`).
pub const V1_LPT_SHIFT_DESC16: u32 = 16;
/// Desc17 LPT page shift: 128 KiB big pages (`vmmgm200.c:117-120`).
pub const V1_LPT_SHIFT_DESC17: u32 = 17;
/// Minimum arena words for Desc17: PGD root (8192 dual-PDE entries x 2
/// words) + one SPT (32768 PTEs x 2 words) + slack.
pub const V1_MIN_ARENA_WORDS: usize = 2 * V1_PGD_ENTRIES + 2 * V1_SPT_ENTRIES + 512;
/// Minimum arena words for Desc16: PGD root (16384 dual-PDE entries x 2
/// words) + one SPT (16384 PTEs x 2 words) + slack.
pub const V1_MIN_ARENA_WORDS_DESC16: usize =
    2 * V1_PGD_ENTRIES_DESC16 + 2 * V1_SPT_ENTRIES_DESC16 + 512;
/// PTE/PDE shift (`gm107/dev_mmu.h:51,94`).
pub const V1_ADDRESS_SHIFT: u32 = 12;

/// v1 page-table family: which `fb->page` geometry the GPU uses
/// (`linux-nouveau/.../nvkm/subdev/fb/base.c:278` selects `func_16` vs
/// `func_17` via `mmu->subdev.device->fb->page`, `vmmgf100.c:408-413`).
/// Fermi/Kepler/Maxwell-1 default to 17 (`fb/gm107.c:36`,
/// `fb/gm200.c:64` is per-instance); no v1-GeForce open data point uses 16,
/// so 16 stays available-but-UNVERIFIED on stock v1 silicon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum V1Family {
    /// `PGD 14 + SPT 14 + 12`: 4 KiB pages, 64 KiB big pages
    /// (`vmmgf100.c:167-175`).
    Desc16,
    /// `PGD 13 + SPT 15 + 12`: 4 KiB pages, 128 KiB big pages
    /// (`vmmgf100.c:153-165`, `vmmgm200.c:117-120`).
    Desc17,
}

impl V1Family {
    /// PGD index width: 14 (`Desc16`) or 13 (`Desc17`).
    pub const fn pgd_bits(self) -> u32 {
        match self {
            Self::Desc16 => V1_PGD_BITS_DESC16,
            Self::Desc17 => V1_PGD_BITS,
        }
    }

    /// PGD entry count: 16384 (`Desc16`) or 8192 (`Desc17`).
    pub const fn pgd_entries(self) -> usize {
        match self {
            Self::Desc16 => V1_PGD_ENTRIES_DESC16,
            Self::Desc17 => V1_PGD_ENTRIES,
        }
    }

    /// SPT index width: 14 (`Desc16`) or 15 (`Desc17`).
    pub const fn spt_bits(self) -> u32 {
        match self {
            Self::Desc16 => V1_SPT_BITS_DESC16,
            Self::Desc17 => V1_SPT_BITS,
        }
    }

    /// SPT entry count: 16384 (`Desc16`) or 32768 (`Desc17`).
    pub const fn spt_entries(self) -> usize {
        match self {
            Self::Desc16 => V1_SPT_ENTRIES_DESC16,
            Self::Desc17 => V1_SPT_ENTRIES,
        }
    }

    /// LPT page shift: 16 (64 KiB, `Desc16`) or 17 (128 KiB, `Desc17`).
    pub const fn lpt_shift(self) -> u32 {
        match self {
            Self::Desc16 => V1_LPT_SHIFT_DESC16,
            Self::Desc17 => V1_LPT_SHIFT_DESC17,
        }
    }

    /// Big-page size for this family: 64 KiB (`Desc16`) or 128 KiB (`Desc17`).
    pub const fn big_page_size(self) -> V1PageSize {
        match self {
            Self::Desc16 => V1PageSize::K64,
            Self::Desc17 => V1PageSize::K128,
        }
    }

    /// Minimum arena words for this family.
    pub const fn min_arena_words(self) -> usize {
        match self {
            Self::Desc16 => V1_MIN_ARENA_WORDS_DESC16,
            Self::Desc17 => V1_MIN_ARENA_WORDS,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum V1Error {
    InvalidArgument,
    Misaligned,
    AddressOverflow,
    AddressOutOfRange,
    ArenaExhausted,
    Overlap,
    WriteBufferTooSmall,
    UnmappedVa,
}

/// v1 page sizes: 4 KiB `SPT` pages plus the family big page — 64 KiB `LPT`
/// on `Desc16`, 128 KiB `LPT` on `Desc17` (`V1Family::big_page_size`).
/// Cross-family big pages fail closed in `map_range`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum V1PageSize {
    K4,
    K64,
    K128,
}

impl V1PageSize {
    pub const fn bytes(self) -> u64 {
        match self {
            Self::K4 => 4096,
            Self::K64 => 65536,
            Self::K128 => 131072,
        }
    }

    pub const fn align_mask(self) -> u64 {
        self.bytes() - 1
    }
}

/// v1 PTE aperture (`gm107/dev_mmu.h:79-83`: word 1 bits 2:1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum V1PteAperture {
    Video,
    Peer(u8),
    SystemCoherent,
    SystemNonCoherent,
}

impl V1PteAperture {
    const fn encode_bits(self) -> Result<u64, V1Error> {
        match self {
            Self::Video => Ok(0),
            Self::Peer(id) => {
                if id > 7 {
                    return Err(V1Error::InvalidArgument);
                }
                Ok(1)
            }
            Self::SystemCoherent => Ok(2),
            Self::SystemNonCoherent => Ok(3),
        }
    }
}

/// v1 PDE-half aperture (`gm107/dev_mmu.h:26-30,38-42`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum V1PdeAperture {
    Invalid,
    Video,
    SystemCoherent,
    SystemNonCoherent,
}

impl V1PdeAperture {
    const fn encode_bits(self) -> u64 {
        match self {
            Self::Invalid => 0,
            Self::Video => 1,
            Self::SystemCoherent => 2,
            Self::SystemNonCoherent => 3,
        }
    }

    const fn decode_bits(v: u64) -> Self {
        match v {
            1 => Self::Video,
            2 => Self::SystemCoherent,
            3 => Self::SystemNonCoherent,
            _ => Self::Invalid,
        }
    }
}

/// One half of a dual v1 PDE (big = word 0, small = word 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct V1PdeHalf {
    pub aperture: V1PdeAperture,
    pub volatile: bool,
    pub address: u64,
}

impl V1PdeHalf {
    pub const fn empty() -> Self {
        Self {
            aperture: V1PdeAperture::Invalid,
            volatile: false,
            address: 0,
        }
    }
}

/// Dual v1 PDE: big-page table pointer (word 0) + small-page table pointer
/// (word 1), each with its own aperture; `SIZE` stays `FULL` (non-sparse).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct V1DualPde {
    pub big: V1PdeHalf,
    pub small: V1PdeHalf,
}

/// Encode one PDE word's aperture + address fields
/// (`gm107/dev_mmu.h:26-37` big, `:38-50` small).
fn encode_pde_half(half: V1PdeHalf) -> Result<u64, V1Error> {
    if (half.address & 0xfff) != 0 {
        return Err(V1Error::Misaligned);
    }
    // 28-bit sys field (`(31:4)`) or 25-bit vid field (`(28:4)`).
    let addr_field = if matches!(half.aperture, V1PdeAperture::Video) {
        let pfn = half.address >> 12;
        if pfn >= (1u64 << 25) {
            return Err(V1Error::AddressOverflow);
        }
        (pfn << 4) & 0x1fff_fff0
    } else {
        let pfn = half.address >> 12;
        if pfn >= (1u64 << 28) {
            return Err(V1Error::AddressOverflow);
        }
        (pfn << 4) & 0xffff_fff0
    };
    // VOLATILITY bits ride in the small half's word and are applied by
    // `encode_dual_pde_v1`, not here.
    Ok(half.aperture.encode_bits() | addr_field)
}

/// Full dual-PDE encode (2 words, `SIZE=FULL`).
///
/// `big_volatile` sets `VOL_BIG`, which rides in the small half's word
/// (`dev_mmu.h:46-47`); the small half's own `volatile` field sets
/// `VOL_SMALL` (word-1 bit 2).
pub fn encode_dual_pde_v1(pde: V1DualPde, big_volatile: bool) -> Result<[u64; 2], V1Error> {
    let big = encode_pde_half(pde.big)?;
    let mut small = encode_pde_half(pde.small)?;
    if pde.small.volatile {
        small |= 1 << 2;
    }
    if big_volatile {
        small |= 1 << 3;
    }
    Ok([big, small])
}

pub fn decode_dual_pde_v1(raw: [u64; 2]) -> V1DualPde {
    let decode_addr = |word: u64, aperture: V1PdeAperture| {
        if aperture == V1PdeAperture::Video {
            ((word >> 4) & 0x01ff_ffff) << 12
        } else {
            ((word >> 4) & 0x0fff_ffff) << 12
        }
    };
    let big = V1PdeHalf {
        aperture: V1PdeAperture::decode_bits(raw[0] & 0x3),
        volatile: (raw[1] & (1 << 3)) != 0,
        address: 0,
    };
    let small = V1PdeHalf {
        aperture: V1PdeAperture::decode_bits(raw[1] & 0x3),
        volatile: (raw[1] & (1 << 2)) != 0,
        address: 0,
    };
    let big = V1PdeHalf {
        address: decode_addr(raw[0], big.aperture),
        ..big
    };
    let small = V1PdeHalf {
        address: decode_addr(raw[1], small.aperture),
        ..small
    };
    V1DualPde { big, small }
}

/// v1 PTE: valid/priv/ro/enc + address + aperture/vol/kind/comptag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct V1Pte {
    pub valid: bool,
    pub aperture: V1PteAperture,
    pub privileged: bool,
    pub read_only: bool,
    pub encrypted: bool,
    pub volatile: bool,
    pub locked: bool,
    pub read_disable: bool,
    pub write_disable: bool,
    pub kind: u8,
    pub comptagline: u32,
    pub address: u64,
}

impl V1Pte {
    pub const fn empty() -> Self {
        Self {
            valid: false,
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
            address: 0,
        }
    }
}

/// Encode one v1 PTE (`gm107/dev_mmu.h:53-96`; `vmmgf100.c:32-57`).
pub fn encode_pte_v1(pte: V1Pte) -> Result<[u64; 2], V1Error> {
    if (pte.address & 0xfff) != 0 {
        return Err(V1Error::Misaligned);
    }
    if pte.comptagline >= (1 << 17) {
        return Err(V1Error::InvalidArgument);
    }
    let (addr_field, peer_bits) = match pte.aperture {
        V1PteAperture::Video => {
            let pfn = pte.address >> 12;
            if pfn >= (1u64 << 25) {
                return Err(V1Error::AddressOverflow);
            }
            ((pfn << 4) & 0x1fff_fff0, 0u64)
        }
        V1PteAperture::Peer(id) => {
            if id > 7 {
                return Err(V1Error::InvalidArgument);
            }
            let pfn = pte.address >> 12;
            if pfn >= (1u64 << 25) {
                return Err(V1Error::AddressOverflow);
            }
            ((pfn << 4) & 0x1fff_fff0, u64::from(id) << 29)
        }
        V1PteAperture::SystemCoherent | V1PteAperture::SystemNonCoherent => {
            let pfn = pte.address >> 12;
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
    hi |= pte.aperture.encode_bits()? << 1;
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

pub fn decode_pte_v1(raw: [u64; 2]) -> Result<V1Pte, V1Error> {
    let [lo, hi] = raw;
    let aperture = match (hi >> 1) & 0x3 {
        0 => V1PteAperture::Video,
        1 => V1PteAperture::Peer(((lo >> 29) & 0x7) as u8),
        2 => V1PteAperture::SystemCoherent,
        3 => V1PteAperture::SystemNonCoherent,
        _ => return Err(V1Error::InvalidArgument),
    };
    let address = match aperture {
        V1PteAperture::Video | V1PteAperture::Peer(_) => ((lo >> 4) & 0x01ff_ffff) << 12,
        _ => ((lo >> 4) & 0x0fff_ffff) << 12,
    };
    Ok(V1Pte {
        valid: (lo & 1) != 0,
        aperture,
        privileged: (lo & (1 << 1)) != 0,
        read_only: (lo & (1 << 2)) != 0,
        encrypted: (lo & (1 << 3)) != 0,
        volatile: (hi & 1) != 0,
        locked: (hi & (1 << 3)) != 0,
        read_disable: (hi & (1 << 30)) != 0,
        write_disable: (hi & (1 << 31)) != 0,
        kind: ((hi >> 4) & 0xff) as u8,
        comptagline: ((hi >> 12) & 0x1ffff) as u32,
        address,
    })
}

// ---------------------------------------------------------------------------
// Mapping attributes
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct V1MapAttr {
    pub aperture: V1PteAperture,
    pub page_size: V1PageSize,
    pub read_only: bool,
    pub privileged: bool,
    pub kind: u8,
}

impl V1MapAttr {
    pub const fn sysmem(page_size: V1PageSize) -> Self {
        Self {
            aperture: V1PteAperture::SystemCoherent,
            page_size,
            read_only: false,
            privileged: false,
            kind: 0,
        }
    }

    pub const fn vram(page_size: V1PageSize) -> Self {
        Self {
            aperture: V1PteAperture::Video,
            page_size,
            read_only: false,
            privileged: false,
            kind: 0,
        }
    }
}

// ---------------------------------------------------------------------------
// Bounded builder over a caller-provided arena
// ---------------------------------------------------------------------------

/// PGD root words for `family` (dual-PDE entries, 2 words each).
const fn pgd_words(family: V1Family) -> usize {
    2 * family.pgd_entries()
}

/// Bounded Maxwell GMMU-v1 builder: PGD root + lazily allocated SPT/LPT
/// tables, bump-allocated from the caller arena (8-byte words).
pub struct Gm107PageTableBuilder<'a> {
    arena: &'a mut [u64],
    base_pa: u64,
    next_free_word: usize,
    family: V1Family,
}

impl<'a> Gm107PageTableBuilder<'a> {
    /// Desc17 builder (the Maxwell-GeForce default: `fb->page == 17`,
    /// `fb/gm107.c:36`). Prefer `new_with_family` when the board's
    /// family is known.
    pub fn new(arena: &'a mut [u64], base_pa: u64) -> Result<Self, V1Error> {
        Self::new_with_family(arena, base_pa, V1Family::Desc17)
    }

    /// Builder for an explicit `family`.
    pub fn new_with_family(
        arena: &'a mut [u64],
        base_pa: u64,
        family: V1Family,
    ) -> Result<Self, V1Error> {
        if (base_pa & 0xfff) != 0 {
            return Err(V1Error::Misaligned);
        }
        if arena.len() < family.min_arena_words() {
            return Err(V1Error::ArenaExhausted);
        }
        let root_words = pgd_words(family);
        if let Some(root) = arena.get_mut(..root_words) {
            root.fill(0);
        } else {
            return Err(V1Error::ArenaExhausted);
        }
        Ok(Self {
            arena,
            base_pa,
            next_free_word: root_words,
            family,
        })
    }

    /// This builder's page-table family.
    pub fn family(&self) -> V1Family {
        self.family
    }

    fn alloc_table(&mut self, words: usize) -> Result<usize, V1Error> {
        // Keep every table 4 KiB-aligned.
        let aligned = (self.next_free_word + 511) & !511;
        let end = aligned.checked_add(words).ok_or(V1Error::ArenaExhausted)?;
        if end > self.arena.len() {
            return Err(V1Error::ArenaExhausted);
        }
        if let Some(slot) = self.arena.get_mut(aligned..end) {
            slot.fill(0);
        } else {
            return Err(V1Error::ArenaExhausted);
        }
        self.next_free_word = end;
        Ok(aligned)
    }

    fn table_pa(&self, word_base: usize) -> Result<u64, V1Error> {
        (word_base as u64)
            .checked_mul(8)
            .and_then(|off| self.base_pa.checked_add(off))
            .ok_or(V1Error::AddressOverflow)
    }

    fn word_base_from_pa(&self, table_pa: u64) -> Result<usize, V1Error> {
        let off = table_pa
            .checked_sub(self.base_pa)
            .ok_or(V1Error::InvalidArgument)?;
        if off & 7 != 0 {
            return Err(V1Error::Misaligned);
        }
        let base = (off / 8) as usize;
        if base >= self.arena.len() {
            return Err(V1Error::InvalidArgument);
        }
        Ok(base)
    }

    fn read_word(&self, idx: usize) -> Result<u64, V1Error> {
        self.arena.get(idx).copied().ok_or(V1Error::InvalidArgument)
    }

    fn write_word_recorded(
        &mut self,
        idx: usize,
        value: u64,
        out: &mut [EntryWrite],
        written: &mut usize,
    ) -> Result<(), V1Error> {
        // Resolve every failure mode before mutating the arena, so a
        // rejected write never tears a table entry.
        let entry = self
            .table_pa(idx)
            .map(|pa| EntryWrite { offset: pa, value })?;
        let dst = out.get_mut(*written).ok_or(V1Error::WriteBufferTooSmall)?;
        let slot = self.arena.get_mut(idx).ok_or(V1Error::InvalidArgument)?;
        *slot = value;
        *dst = entry;
        *written += 1;
        Ok(())
    }

    /// Ensure the PGD entry's table for `page_size`, allocating it on first
    /// use. Returns the table's word base.
    fn ensure_table(
        &mut self,
        pgd_idx: usize,
        page_size: V1PageSize,
        out: &mut [EntryWrite],
        written: &mut usize,
    ) -> Result<usize, V1Error> {
        let lo = self.read_word(pgd_idx * 2)?;
        let hi = self.read_word(pgd_idx * 2 + 1)?;
        let mut pde = decode_dual_pde_v1([lo, hi]);
        let (half, table_words) = match page_size {
            // Tables hold word-pair entries: 2 words per PTE.
            V1PageSize::K4 => (&mut pde.small, 2 * self.family.spt_entries()),
            V1PageSize::K64 | V1PageSize::K128 => (&mut pde.big, 2 * V1_LPT_ENTRIES),
        };
        if half.aperture != V1PdeAperture::Invalid {
            return self.word_base_from_pa(half.address);
        }
        let base = self.alloc_table(table_words)?;
        let pa = self.table_pa(base)?;
        *half = V1PdeHalf {
            aperture: V1PdeAperture::SystemCoherent,
            volatile: true,
            address: pa,
        };
        let [new_lo, new_hi] = encode_dual_pde_v1(pde, pde.big.volatile)?;
        self.write_word_recorded(pgd_idx * 2, new_lo, out, written)?;
        self.write_word_recorded(pgd_idx * 2 + 1, new_hi, out, written)?;
        Ok(base)
    }

    /// The leaf PTE `map_range` programs for one page (shared by the
    /// dry run's encode pre-validation and the execute loop).
    fn map_pte(attr: V1MapAttr, address: u64) -> V1Pte {
        V1Pte {
            valid: true,
            aperture: attr.aperture,
            privileged: attr.privileged,
            read_only: attr.read_only,
            encrypted: false,
            volatile: matches!(
                attr.aperture,
                V1PteAperture::SystemCoherent | V1PteAperture::SystemNonCoherent
            ),
            locked: false,
            read_disable: false,
            write_disable: false,
            kind: attr.kind,
            comptagline: 0,
            address,
        }
    }

    /// Map `[va_start, va_start + size)` with `attr.page_size` pages.
    /// Atomic on error (dry-run overlap + capacity check first).
    pub fn map_range(
        &mut self,
        va_start: u64,
        pa_start: u64,
        size: u64,
        attr: V1MapAttr,
        out_writes: &mut [EntryWrite],
    ) -> Result<usize, V1Error> {
        if size == 0 {
            return Err(V1Error::InvalidArgument);
        }
        // Big pages are family-locked: 64 KiB only on Desc16, 128 KiB only
        // on Desc17 (`V1Family::big_page_size`). Anything else fails closed.
        if attr.page_size != V1PageSize::K4 && attr.page_size != self.family.big_page_size() {
            return Err(V1Error::InvalidArgument);
        }
        let ps_bytes = attr.page_size.bytes();
        let mask = attr.page_size.align_mask();
        if (va_start & mask) != 0 || (pa_start & mask) != 0 || (size & mask) != 0 {
            return Err(V1Error::Misaligned);
        }
        let va_end = va_start.checked_add(size).ok_or(V1Error::AddressOverflow)?;
        if va_end > V1_VA_LIMIT {
            return Err(V1Error::AddressOutOfRange);
        }
        let _ = pa_start.checked_add(size).ok_or(V1Error::AddressOverflow)?;
        // Dry run: exact per-PGD-entry table accounting (one table per entry
        // at most — pages are contiguous), every target PTE invalid.
        let table_words = match attr.page_size {
            V1PageSize::K4 => 2 * self.family.spt_entries(),
            V1PageSize::K64 | V1PageSize::K128 => 2 * V1_LPT_ENTRIES,
        };
        let mut sim_next = self.next_free_word;
        let first_pgd = pgd_index(va_start, self.family);
        let last_pgd = pgd_index(va_end - 1, self.family);
        let mut needed_writes = 0usize;
        let mut pgd = first_pgd;
        while pgd <= last_pgd {
            let (table_base, _) = self.table_for_va_pgd(pgd, attr.page_size)?;
            if table_base == usize::MAX {
                let aligned = (sim_next + 511) & !511;
                // Pre-validate the dual-PDE encode the execute loop's
                // ensure_table will perform, so it cannot fail after
                // allocation writes (atomicity).
                let pa = self.table_pa(aligned)?;
                let lo = self.read_word(pgd * 2)?;
                let hi = self.read_word(pgd * 2 + 1)?;
                let mut pde = decode_dual_pde_v1([lo, hi]);
                let created = V1PdeHalf {
                    aperture: V1PdeAperture::SystemCoherent,
                    volatile: true,
                    address: pa,
                };
                match attr.page_size {
                    V1PageSize::K4 => pde.small = created,
                    V1PageSize::K64 | V1PageSize::K128 => pde.big = created,
                }
                encode_dual_pde_v1(pde, pde.big.volatile)?;
                sim_next = aligned
                    .checked_add(table_words)
                    .ok_or(V1Error::ArenaExhausted)?;
                if sim_next > self.arena.len() {
                    return Err(V1Error::ArenaExhausted);
                }
                // One dual-PDE write = 2 entry writes.
                needed_writes = needed_writes
                    .checked_add(2)
                    .ok_or(V1Error::ArenaExhausted)?;
            }
            pgd += 1;
        }
        let mut pages = size / ps_bytes;
        let mut cur_va = va_start;
        while pages > 0 {
            let (table_base, pte_idx) = self.table_for_va(cur_va, attr.page_size)?;
            let (lo, hi) = if table_base == usize::MAX {
                (0, 0)
            } else {
                (
                    self.read_word(table_base + pte_idx * 2)?,
                    self.read_word(table_base + pte_idx * 2 + 1)?,
                )
            };
            if decode_pte_v1([lo, hi])?.valid {
                return Err(V1Error::Overlap);
            }
            // Pre-validate the leaf encode for this PA so no execute
            // failure can land after earlier writes (atomicity).
            encode_pte_v1(Self::map_pte(attr, pa_start + (cur_va - va_start)))?;
            needed_writes = needed_writes
                .checked_add(2)
                .ok_or(V1Error::ArenaExhausted)?;
            cur_va += ps_bytes;
            pages -= 1;
        }
        if needed_writes > out_writes.len() {
            return Err(V1Error::WriteBufferTooSmall);
        }
        // Execute.
        let mut written = 0usize;
        let mut cur_va = va_start;
        let mut cur_pa = pa_start;
        let mut remaining = size / ps_bytes;
        while remaining > 0 {
            let (table_base, pte_idx) = self.table_for_va(cur_va, attr.page_size)?;
            let base = if table_base == usize::MAX {
                self.ensure_table(
                    pgd_index(cur_va, self.family),
                    attr.page_size,
                    out_writes,
                    &mut written,
                )?
            } else {
                table_base
            };
            let [pte_lo, pte_hi] = encode_pte_v1(Self::map_pte(attr, cur_pa))?;
            self.write_word_recorded(base + pte_idx * 2, pte_lo, out_writes, &mut written)?;
            self.write_word_recorded(base + pte_idx * 2 + 1, pte_hi, out_writes, &mut written)?;
            cur_va += ps_bytes;
            cur_pa += ps_bytes;
            remaining -= 1;
        }
        Ok(written)
    }

    /// Locate the table + PTE index for `va` (returns `usize::MAX` as the
    /// base when the PGD entry has no table yet).
    fn table_for_va(&self, va: u64, page_size: V1PageSize) -> Result<(usize, usize), V1Error> {
        if va >= V1_VA_LIMIT {
            return Err(V1Error::AddressOutOfRange);
        }
        // Big pages are family-locked; reject cross-family sizes here too so
        // walk/unmap cannot interpret a table with the wrong stride.
        if page_size != V1PageSize::K4 && page_size != self.family.big_page_size() {
            return Err(V1Error::InvalidArgument);
        }
        self.table_for_va_pgd(pgd_index(va, self.family), page_size)
            .map(|(base, _)| {
                let pte_idx = match page_size {
                    V1PageSize::K4 => spt_index(va, self.family),
                    V1PageSize::K64 | V1PageSize::K128 => lpt_index(va, self.family),
                };
                (base, pte_idx)
            })
    }

    /// Locate the table for a PGD entry index (base or `usize::MAX`).
    fn table_for_va_pgd(
        &self,
        pgd_idx: usize,
        page_size: V1PageSize,
    ) -> Result<(usize, usize), V1Error> {
        if pgd_idx >= self.family.pgd_entries() {
            return Err(V1Error::AddressOutOfRange);
        }
        let lo = self.read_word(pgd_idx * 2)?;
        let hi = self.read_word(pgd_idx * 2 + 1)?;
        let pde = decode_dual_pde_v1([lo, hi]);
        let half = match page_size {
            V1PageSize::K4 => &pde.small,
            V1PageSize::K64 | V1PageSize::K128 => &pde.big,
        };
        if half.aperture == V1PdeAperture::Invalid {
            return Ok((usize::MAX, 0));
        }
        Ok((self.word_base_from_pa(half.address)?, 0))
    }

    /// Unmap `[va_start, va_start + size)`; every PTE must currently be valid.
    pub fn unmap_range(
        &mut self,
        va_start: u64,
        size: u64,
        page_size: V1PageSize,
        out_writes: &mut [EntryWrite],
    ) -> Result<usize, V1Error> {
        if size == 0 || (size & page_size.align_mask()) != 0 {
            return Err(V1Error::InvalidArgument);
        }
        if (va_start & page_size.align_mask()) != 0 {
            return Err(V1Error::Misaligned);
        }
        let ps_bytes = page_size.bytes();
        let mut written = 0usize;
        let mut cur_va = va_start;
        let mut remaining = size / ps_bytes;
        while remaining > 0 {
            let (table_base, pte_idx) = self.table_for_va(cur_va, page_size)?;
            if table_base == usize::MAX {
                return Err(V1Error::UnmappedVa);
            }
            let lo = self.read_word(table_base + pte_idx * 2)?;
            let hi = self.read_word(table_base + pte_idx * 2 + 1)?;
            if !decode_pte_v1([lo, hi])?.valid {
                return Err(V1Error::UnmappedVa);
            }
            // The word pair is written only with room for both halves,
            // so a short buffer cannot tear a PTE.
            if out_writes.len().saturating_sub(written) < 2 {
                return Err(V1Error::WriteBufferTooSmall);
            }
            self.write_word_recorded(table_base + pte_idx * 2, 0, out_writes, &mut written)?;
            self.write_word_recorded(table_base + pte_idx * 2 + 1, 0, out_writes, &mut written)?;
            cur_va += ps_bytes;
            remaining -= 1;
        }
        Ok(written)
    }

    /// Walk `va`: decode the PGD entry and leaf PTE without side effects.
    pub fn walk(&self, va: u64) -> Result<V1PageWalk, V1Error> {
        if va >= V1_VA_LIMIT {
            return Err(V1Error::AddressOutOfRange);
        }
        let pgd_idx = pgd_index(va, self.family);
        let pde_raw = [
            self.read_word(pgd_idx * 2)?,
            self.read_word(pgd_idx * 2 + 1)?,
        ];
        let pde = decode_dual_pde_v1(pde_raw);
        // Small page first, then big (builder never maps both for one VA).
        if pde.small.aperture != V1PdeAperture::Invalid {
            let base = self.word_base_from_pa(pde.small.address)?;
            let idx = spt_index(va, self.family);
            let raw = [
                self.read_word(base + idx * 2)?,
                self.read_word(base + idx * 2 + 1)?,
            ];
            let pte = decode_pte_v1(raw)?;
            if !pte.valid {
                return Ok(V1PageWalk {
                    va,
                    leaf: V1WalkLeaf::Unmapped,
                });
            }
            let pa = pte
                .address
                .checked_add(va & V1PageSize::K4.align_mask())
                .ok_or(V1Error::AddressOverflow)?;
            return Ok(V1PageWalk {
                va,
                leaf: V1WalkLeaf::Mapped(V1MappedPage {
                    page_size: V1PageSize::K4,
                    pa,
                    pte,
                    pte_raw: raw,
                }),
            });
        }
        if pde.big.aperture != V1PdeAperture::Invalid {
            let base = self.word_base_from_pa(pde.big.address)?;
            let idx = lpt_index(va, self.family);
            let raw = [
                self.read_word(base + idx * 2)?,
                self.read_word(base + idx * 2 + 1)?,
            ];
            let pte = decode_pte_v1(raw)?;
            if !pte.valid {
                return Ok(V1PageWalk {
                    va,
                    leaf: V1WalkLeaf::Unmapped,
                });
            }
            let big = self.family.big_page_size();
            let pa = pte
                .address
                .checked_add(va & big.align_mask())
                .ok_or(V1Error::AddressOverflow)?;
            return Ok(V1PageWalk {
                va,
                leaf: V1WalkLeaf::Mapped(V1MappedPage {
                    page_size: big,
                    pa,
                    pte,
                    pte_raw: raw,
                }),
            });
        }
        Ok(V1PageWalk {
            va,
            leaf: V1WalkLeaf::Unmapped,
        })
    }

    /// Look up the mapping covering `va`, if any.
    pub fn lookup(&self, va: u64) -> Result<Option<V1MappedPage>, V1Error> {
        match self.walk(va)?.leaf {
            V1WalkLeaf::Mapped(m) => Ok(Some(m)),
            V1WalkLeaf::Unmapped => Ok(None),
        }
    }
}

/// Desc17: `PGD [39:27]` (`vmmgm200.c:117-120`); Desc16: `PGD [39:26]`
/// (`vmmgm200.c:133-136`).
const fn pgd_index(va: u64, family: V1Family) -> usize {
    match family {
        V1Family::Desc16 => ((va >> 26) & 0x3fff) as usize,
        V1Family::Desc17 => ((va >> 27) & 0x1fff) as usize,
    }
}

/// Desc17: `SPT [26:12]`; Desc16: `SPT [25:12]` (`vmmgf100.c:153-175`).
const fn spt_index(va: u64, family: V1Family) -> usize {
    match family {
        V1Family::Desc16 => ((va >> 12) & 0x3fff) as usize,
        V1Family::Desc17 => ((va >> 12) & 0x7fff) as usize,
    }
}

/// Desc16: `LPT [25:16]` (64 KiB stride); Desc17: `LPT [26:17]` (128 KiB
/// stride) (`vmmgm200.c:117-136`). The old shift-16-for-all geometry was a
/// hybrid of the two and aliased the upper half of every Desc17 PGD entry.
const fn lpt_index(va: u64, family: V1Family) -> usize {
    match family {
        V1Family::Desc16 => ((va >> V1_LPT_SHIFT_DESC16) & 0x3ff) as usize,
        V1Family::Desc17 => ((va >> V1_LPT_SHIFT_DESC17) & 0x3ff) as usize,
    }
}

// ---------------------------------------------------------------------------
// Walk results
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct V1MappedPage {
    pub page_size: V1PageSize,
    pub pa: u64,
    pub pte: V1Pte,
    pub pte_raw: [u64; 2],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum V1WalkLeaf {
    Mapped(V1MappedPage),
    Unmapped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct V1PageWalk {
    pub va: u64,
    pub leaf: V1WalkLeaf,
}
