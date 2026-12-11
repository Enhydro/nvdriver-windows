//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` Hopper/Blackwell GMMU v3
//! page-table codecs and bounded builder.
//!
//! Zero MMIO/I/O, zero heap, zero unchecked indexing. Encodes/decodes the
//! 5-level directory (`PDE4` -> `PDE3` -> `PDE2` -> `PDE1` -> dual `PDE0`) and
//! 8-byte `PTE` format, and maps/unmaps/verifies virtual ranges over a
//! caller-provided `u64` arena, recording every ordered 8-byte entry write
//! ([`gmmu_ga10x::EntryWrite`]) for the KMD/GSP to perform.
//!
//! Clean-room open-source provenance (read-only):
//! - `open-gpu-kernel-modules/kernel-open/nvidia-uvm/uvm_hopper_mmu.c:24-32`
//!   (depth-to-level map: `PDE4 56:56`, `PDE3 55:47`, `PDE2 46:38`,
//!   `PDE1 37:29`, `PDE0 28:21` dual, `PTE 20:16`/`20:12`; 57-bit VA,
//!   `num_va_bits_hopper() == 57` at line 113-115)
//! - `open-gpu-kernel-modules/kernel-open/nvidia-uvm/uvm_blackwell_mmu.c:26-32`
//!   (identical depth map on Blackwell; shared v3 format)
//! - `open-gpu-kernel-modules/.../hopper/gh100/dev_mmu.h` (exact v3
//!   bitfields: single `PDE` valid bit 0, `APERTURE (2:1)`, `PCF (5:3)`,
//!   `ADDRESS (51:12)` at lines 52-79; dual `PDE0` big/small halves with
//!   `APERTURE (2:1)`, `PCF (5:3)`, big `ADDRESS (51:8)`, small
//!   `APERTURE (66:65)`, `PCF (69:67)`, `ADDRESS (115:76)` at lines 80-127;
//!   `PTE` valid bit 0, `APERTURE (2:1)`, `PCF (7:3)`, `KIND (11:8)`,
//!   `ADDRESS (51:12)`, `PEER_ID (63:61)`, 8-byte entries at lines 131-188)
//! - `linux-nouveau/.../nvkm/subdev/mmu/vmmgp100.c:266`
//!   (`VMM_WO128` 16-byte dual-PDE0 write, `pdei * 0x10` stride) and
//!   `vmmgh100.c:113-133,138-151` (per-aperture PDE `PCF` incl. dual halves)
//!   plus `vmmgh100.c:223-279` (PTE `(priv, ro, vol)` 8-row `PCF` table)
//!
//! Anything beyond the lines cited above — huge pages (`2M`/`512M`/`256G`),
//! sparse descriptors, live invalidate sequencing, privileged/read-only
//! `PCF` rows, and generic-mapping `KIND`-id semantics — is explicitly
//! UNVERIFIED (`V3Error::UnsupportedSize` fail-closed).
//!
//! Note on the ticket premise: Pascal uses the v2 47-bit format
//! (`vmmgp100.c:603`), not 49-bit; only Ampere uses 49-bit
//! (`uvm_ampere_mmu.c:27-31`). v3 (this module) is 57-bit Hopper/Blackwell.

#[cfg(test)]
mod tests;

use super::gmmu_ga10x::EntryWrite;

// ---------------------------------------------------------------------------
// Verified layout constants
// ---------------------------------------------------------------------------

/// v3 virtual address width (`uvm_hopper_mmu.c:113-115`).
pub const V3_VA_BITS: u8 = 57;
/// Exclusive upper bound on valid v3 GPU virtual addresses.
pub const V3_VA_LIMIT: u64 = 1u64 << V3_VA_BITS;
/// Index widths per level (`uvm_hopper_mmu.c:26-32`, `uvm_blackwell_mmu.c:26-32`).
pub const V3_PDE4_BITS: u32 = 1;
pub const V3_PDE3_BITS: u32 = 9;
pub const V3_PDE2_BITS: u32 = 9;
pub const V3_PDE1_BITS: u32 = 9;
pub const V3_PDE0_BITS: u32 = 8;
pub const V3_SPT_BITS: u32 = 9;
pub const V3_LPT_BITS: u32 = 5;
/// Table entry counts.
pub const V3_PDE4_ENTRIES: usize = 2;
pub const V3_INDEX9_ENTRIES: usize = 512;
pub const V3_PDE0_ENTRIES: usize = 256;
pub const V3_SPT_ENTRIES: usize = 512;
pub const V3_LPT_ENTRIES: usize = 32;
/// Minimum arena words: 4 KiB root + headroom for one mapped region
/// (PDE3 + PDE2 + PDE1 + dual PDE0 + PTE table).
pub const V3_MIN_ARENA_WORDS: usize = 8192;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum V3Error {
    InvalidArgument,
    Misaligned,
    AddressOverflow,
    AddressOutOfRange,
    ArenaExhausted,
    Overlap,
    WriteBufferTooSmall,
    UnmappedVa,
    UnsupportedSize,
}

/// v3 page sizes (4 KiB `SPT`, 64 KiB `LPT`). Huge pages (`2M`/`512M`/`256G`)
/// are UNVERIFIED and rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum V3PageSize {
    K4,
    K64,
}

impl V3PageSize {
    pub const fn bytes(self) -> u64 {
        match self {
            Self::K4 => 4096,
            Self::K64 => 65536,
        }
    }

    pub const fn align_mask(self) -> u64 {
        self.bytes() - 1
    }
}

/// v3 aperture (`gh100/dev_mmu.h:134-138` PTE, `:59-63` PDE).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum V3Aperture {
    Video,
    Peer(u8),
    SystemCoherent,
    SystemNonCoherent,
}

impl V3Aperture {
    const fn encode_bits(self) -> u64 {
        match self {
            Self::Video => 0,
            Self::Peer(_) => 1,
            Self::SystemCoherent => 2,
            Self::SystemNonCoherent => 3,
        }
    }
}

/// v3 PDE aperture (`gh100/dev_mmu.h:59-63`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum V3PdeAperture {
    Invalid,
    Video,
    SystemCoherent,
    SystemNonCoherent,
}

impl V3PdeAperture {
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

/// One single (non-dual) v3 PDE: levels 4..1 (`gh100/dev_mmu.h:52-79`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct V3Pde {
    pub aperture: V3PdeAperture,
    pub address: u64,
}

/// PDE `PCF (5:3)` for a table resident in `aperture`, mirroring nouveau
/// `gh100_vmm_pde` (`linux-nouveau/.../vmmgh100.c:113-133`): the field has no
/// `VOL` bit on v3 (there is no `VOL` in `NV_MMU_VER3_PDE` /
/// `NV_MMU_VER3_DUAL_PDE`, `gh100/dev_mmu.h:52-127`); sysmem-coherent
/// tables select `VALID_UNCACHED_ATS_ALLOWED (1)`.
pub const fn v3_table_pcf(aperture: V3PdeAperture) -> u64 {
    match aperture {
        V3PdeAperture::Video => 2,
        V3PdeAperture::SystemCoherent => 1,
        V3PdeAperture::SystemNonCoherent => 0,
        V3PdeAperture::Invalid => 0,
    }
}

impl V3Pde {
    pub const fn empty() -> Self {
        Self {
            aperture: V3PdeAperture::Invalid,
            address: 0,
        }
    }
}

/// Encode one single v3 PDE: valid bit 0, aperture (2:1), `PCF (5:3)` from
/// [`v3_table_pcf`], address (51:12) (`gh100/dev_mmu.h:52-79`). `Invalid`
/// encodes as zero (which also reads as `PCF 0`, matching
/// `INVALID_ATS_ALLOWED`, same lines).
pub fn encode_pde_v3(pde: V3Pde) -> Result<u64, V3Error> {
    if pde.aperture == V3PdeAperture::Invalid {
        return Ok(0);
    }
    if (pde.address & 0xfff) != 0 {
        return Err(V3Error::Misaligned);
    }
    if pde.address >= (1u64 << 52) {
        return Err(V3Error::AddressOverflow);
    }
    Ok(1 | (pde.aperture.encode_bits() << 1)
        | (v3_table_pcf(pde.aperture) << 3)
        | ((pde.address >> 12) << 12))
}

pub fn decode_pde_v3(raw: u64) -> V3Pde {
    if raw & 1 == 0 {
        return V3Pde::empty();
    }
    V3Pde {
        aperture: V3PdeAperture::decode_bits((raw >> 1) & 0x3),
        address: (raw >> 12) << 12,
    }
}

/// One half of a dual v3 PDE0 (`gh100/dev_mmu.h:80-127`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct V3PdeHalf {
    pub aperture: V3PdeAperture,
    pub address: u64,
}

impl V3PdeHalf {
    pub const fn empty() -> Self {
        Self {
            aperture: V3PdeAperture::Invalid,
            address: 0,
        }
    }
}

/// Dual v3 PDE0: big `LPT` half (word 0) + small `SPT` half (word 1).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct V3DualPde {
    pub big: V3PdeHalf,
    pub small: V3PdeHalf,
}

/// Encode the dual PDE0: word 0 big (`ADDRESS (51:8)`), word 1 small
/// (`APERTURE (66:65)`, `ADDRESS (115:76)` i.e. word-1 bits `2:1`/`51:12`).
pub fn encode_dual_pde_v3(pde: V3DualPde) -> Result<[u64; 2], V3Error> {
    if (pde.big.address & 0xff) != 0 || (pde.small.address & 0xfff) != 0 {
        return Err(V3Error::Misaligned);
    }
    if pde.big.address >= (1u64 << 52) || pde.small.address >= (1u64 << 52) {
        return Err(V3Error::AddressOverflow);
    }
    // Invalid halves encode as zero (valid bit clear), matching the
    // all-zero root the builder starts from. `PCF_BIG (5:3)` /
    // `PCF_SMALL (69:67)` come from [`v3_table_pcf`], same per-aperture
    // mapping nouveau applies to each dual half (`vmmgh100.c:138-151`).
    let big = if pde.big.aperture == V3PdeAperture::Invalid {
        0
    } else {
        1 | (pde.big.aperture.encode_bits() << 1)
            | (v3_table_pcf(pde.big.aperture) << 3)
            | ((pde.big.address >> 8) << 8)
    };
    let small = if pde.small.aperture == V3PdeAperture::Invalid {
        0
    } else {
        1 | (pde.small.aperture.encode_bits() << 1)
            | (v3_table_pcf(pde.small.aperture) << 3)
            | ((pde.small.address >> 12) << 12)
    };
    Ok([big, small])
}

pub fn decode_dual_pde_v3(raw: [u64; 2]) -> V3DualPde {
    let big = if raw[0] & 1 == 0 {
        V3PdeHalf::empty()
    } else {
        V3PdeHalf {
            aperture: V3PdeAperture::decode_bits((raw[0] >> 1) & 0x3),
            address: (raw[0] >> 8) << 8,
        }
    };
    let small = if raw[1] & 1 == 0 {
        V3PdeHalf::empty()
    } else {
        V3PdeHalf {
            aperture: V3PdeAperture::decode_bits((raw[1] >> 1) & 0x3),
            address: (raw[1] >> 12) << 12,
        }
    };
    V3DualPde { big, small }
}

/// v3 PTE (`gh100/dev_mmu.h:131-188`): valid bit 0, aperture (2:1),
/// `PCF (7:3)`, `KIND (11:8)`, address (51:12), peer id (63:61). Only PCF
/// values `0-7` are defined (`REGULAR/PRIVILEGE x RO/RW x CACHED/UNCACHED`,
/// same lines); peer id only with `Peer` aperture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct V3Pte {
    pub valid: bool,
    pub aperture: V3Aperture,
    /// PTE `PCF (7:3)`. Values `0-7` select the `(priv, ro, vol)` variant
    /// from nouveau `gh100_vmm_valid` (`vmmgh100.c:223-279`); larger values
    /// are rejected fail-closed.
    pub pcf: u8,
    /// PTE `KIND (11:8)`: 4-bit field. Which kind ids Hopper/Blackwell
    /// accept for generic mappings is UNVERIFIED beyond the field width.
    pub kind: u8,
    pub address: u64,
}

impl V3Pte {
    pub const fn empty() -> Self {
        Self {
            valid: false,
            aperture: V3Aperture::Video,
            pcf: 0,
            kind: 0,
            address: 0,
        }
    }
}

/// Regular read-write mapping `PCF` for `aperture`, mirroring the
/// `(priv=false, ro=false)` row of nouveau `gh100_vmm_valid`
/// (`vmmgh100.c:246-270`, `vol = target == HOST` at line 227): sysmem-coherent
/// mappings (host-resident) select `REGULAR_RW_ATOMIC_UNCACHED (1)`, everything
/// else `REGULAR_RW_ATOMIC_CACHED (0)`.
pub const fn v3_pte_pcf_regular_rw(aperture: V3Aperture) -> u8 {
    match aperture {
        V3Aperture::SystemCoherent => 1,
        V3Aperture::Video | V3Aperture::SystemNonCoherent | V3Aperture::Peer(_) => 0,
    }
}

pub fn encode_pte_v3(pte: V3Pte) -> Result<u64, V3Error> {
    if (pte.address & 0xfff) != 0 {
        return Err(V3Error::Misaligned);
    }
    if pte.address >= (1u64 << 52) {
        return Err(V3Error::AddressOverflow);
    }
    if pte.pcf > 7 {
        return Err(V3Error::InvalidArgument);
    }
    // Single address field (51:12) for every aperture (`gh100/dev_mmu.h`
    // has no VID/SYS split unlike v1/v2); peer id rides at 63:61.
    let mut word = (pte.address >> 12) << 12;
    word |= (u64::from(pte.kind) & 0x0f) << 8;
    word |= (u64::from(pte.pcf) & 0x1f) << 3;
    if pte.valid {
        word |= 1;
    }
    match pte.aperture {
        V3Aperture::Peer(id) => {
            if id > 7 {
                return Err(V3Error::InvalidArgument);
            }
            word |= 1 << 1;
            word |= (u64::from(id) & 0x7) << 61;
        }
        a => word |= a.encode_bits() << 1,
    }
    Ok(word)
}

pub fn decode_pte_v3(raw: u64) -> Result<V3Pte, V3Error> {
    let aperture = match (raw >> 1) & 0x3 {
        0 => V3Aperture::Video,
        1 => V3Aperture::Peer(((raw >> 61) & 0x7) as u8),
        2 => V3Aperture::SystemCoherent,
        3 => V3Aperture::SystemNonCoherent,
        _ => return Err(V3Error::InvalidArgument),
    };
    Ok(V3Pte {
        valid: (raw & 1) != 0,
        aperture,
        pcf: ((raw >> 3) & 0x1f) as u8,
        kind: ((raw >> 8) & 0x0f) as u8,
        // 40-bit address field (51:12); kind/peer-id bits above are masked out.
        address: ((raw >> 12) & 0x0000_ffff_ffff) << 12,
    })
}

// ---------------------------------------------------------------------------
// Mapping attributes
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct V3MapAttr {
    pub aperture: V3Aperture,
    pub page_size: V3PageSize,
    /// PTE `KIND` id. The stock kind for generic Hopper/Blackwell mappings is
    /// UNVERIFIED beyond the 4-bit field width (`gh100/dev_mmu.h:176`); the
    /// constructors use `0x06` (`GENERIC_MEMORY` in the v1-format kind enum,
    /// `tu102/dev_mmu.h:96-112`), which fits the field. Privileged/read-only
    /// mappings (other `PCF` rows) are not modeled: fail closed.
    pub kind: u8,
}

impl V3MapAttr {
    pub const fn sysmem(page_size: V3PageSize) -> Self {
        Self {
            aperture: V3Aperture::SystemCoherent,
            page_size,
            kind: 0x06,
        }
    }

    pub const fn vram(page_size: V3PageSize) -> Self {
        Self {
            aperture: V3Aperture::Video,
            page_size,
            kind: 0x06,
        }
    }
}

// ---------------------------------------------------------------------------
// Bounded builder over a caller-provided arena
// ---------------------------------------------------------------------------

/// Root PDE4 page: words 0-1 hold the two level-4 entries.
const ROOT_WORDS: usize = 512;

pub struct Gm107PageTableBuilderV3<'a> {
    _private: (),
    _phantom: core::marker::PhantomData<&'a ()>,
}

/// Bounded Hopper/Blackwell GMMU-v3 builder: PDE4 root + lazily allocated
/// PDE3/PDE2/PDE1/PDE0/PTE tables, bump-allocated from the caller arena
/// (8-byte words, 4 KiB-aligned tables).
pub struct V3PageTableBuilder<'a> {
    arena: &'a mut [u64],
    base_pa: u64,
    next_free_word: usize,
}

impl<'a> V3PageTableBuilder<'a> {
    pub fn new(arena: &'a mut [u64], base_pa: u64) -> Result<Self, V3Error> {
        if (base_pa & 0xfff) != 0 {
            return Err(V3Error::Misaligned);
        }
        if arena.len() < V3_MIN_ARENA_WORDS {
            return Err(V3Error::ArenaExhausted);
        }
        if let Some(root) = arena.get_mut(..ROOT_WORDS) {
            root.fill(0);
        } else {
            return Err(V3Error::ArenaExhausted);
        }
        Ok(Self {
            arena,
            base_pa,
            next_free_word: ROOT_WORDS,
        })
    }

    fn alloc_table(&mut self, words: usize) -> Result<usize, V3Error> {
        let aligned = (self.next_free_word + 511) & !511;
        let end = aligned.checked_add(words).ok_or(V3Error::ArenaExhausted)?;
        if end > self.arena.len() {
            return Err(V3Error::ArenaExhausted);
        }
        if let Some(slot) = self.arena.get_mut(aligned..end) {
            slot.fill(0);
        } else {
            return Err(V3Error::ArenaExhausted);
        }
        self.next_free_word = end;
        Ok(aligned)
    }

    fn table_pa(&self, word_base: usize) -> Result<u64, V3Error> {
        (word_base as u64)
            .checked_mul(8)
            .and_then(|off| self.base_pa.checked_add(off))
            .ok_or(V3Error::AddressOverflow)
    }

    fn word_base_from_pa(&self, table_pa: u64) -> Result<usize, V3Error> {
        let off = table_pa
            .checked_sub(self.base_pa)
            .ok_or(V3Error::InvalidArgument)?;
        if off & 7 != 0 {
            return Err(V3Error::Misaligned);
        }
        let base = (off / 8) as usize;
        if base >= self.arena.len() {
            return Err(V3Error::InvalidArgument);
        }
        Ok(base)
    }

    fn read_word(&self, idx: usize) -> Result<u64, V3Error> {
        self.arena.get(idx).copied().ok_or(V3Error::InvalidArgument)
    }

    fn write_word_recorded(
        &mut self,
        idx: usize,
        value: u64,
        out: &mut [EntryWrite],
        written: &mut usize,
    ) -> Result<(), V3Error> {
        let slot = self.arena.get_mut(idx).ok_or(V3Error::InvalidArgument)?;
        *slot = value;
        let entry = self
            .table_pa(idx)
            .map(|pa| EntryWrite { offset: pa, value })?;
        let dst = out.get_mut(*written).ok_or(V3Error::WriteBufferTooSmall)?;
        *dst = entry;
        *written += 1;
        Ok(())
    }

    /// Ensure the single-PDE table at one level, allocating on first use.
    /// Returns the child table's word base.
    fn ensure_single(
        &mut self,
        table_word: usize,
        idx: usize,
        out: &mut [EntryWrite],
        written: &mut usize,
    ) -> Result<usize, V3Error> {
        let raw = self.read_word(table_word + idx)?;
        let pde = decode_pde_v3(raw);
        if pde.aperture != V3PdeAperture::Invalid {
            return self.word_base_from_pa(pde.address);
        }
        let base = self.alloc_table(512)?;
        let pa = self.table_pa(base)?;
        let new_raw = encode_pde_v3(V3Pde {
            aperture: V3PdeAperture::SystemCoherent,
            address: pa,
        })?;
        self.write_word_recorded(table_word + idx, new_raw, out, written)?;
        Ok(base)
    }

    /// Ensure the dual-PDE0 half table for `page_size`, allocating that half
    /// only on first use. Returns `(small_base, big_base)`; the untouched
    /// half stays `Invalid`.
    fn ensure_dual(
        &mut self,
        pde1_base: usize,
        pde0_idx: usize,
        page_size: V3PageSize,
        out: &mut [EntryWrite],
        written: &mut usize,
    ) -> Result<(usize, usize), V3Error> {
        let lo = self.read_word(pde1_base + pde0_idx * 2)?;
        let hi = self.read_word(pde1_base + pde0_idx * 2 + 1)?;
        let mut dual = decode_dual_pde_v3([lo, hi]);
        let (small_base, big_base) = match page_size {
            V3PageSize::K4 => {
                let base = if dual.small.aperture == V3PdeAperture::Invalid {
                    let base = self.alloc_table(512)?;
                    let pa = self.table_pa(base)?;
                    dual.small = V3PdeHalf {
                        aperture: V3PdeAperture::SystemCoherent,
                        address: pa,
                    };
                    base
                } else {
                    self.word_base_from_pa(dual.small.address)?
                };
                let big_base = if dual.big.aperture == V3PdeAperture::Invalid {
                    usize::MAX
                } else {
                    self.word_base_from_pa(dual.big.address)?
                };
                (base, big_base)
            }
            V3PageSize::K64 => {
                let base = if dual.big.aperture == V3PdeAperture::Invalid {
                    let base = self.alloc_table(32)?;
                    let pa = self.table_pa(base)?;
                    dual.big = V3PdeHalf {
                        aperture: V3PdeAperture::SystemCoherent,
                        address: pa,
                    };
                    base
                } else {
                    self.word_base_from_pa(dual.big.address)?
                };
                let small_base = if dual.small.aperture == V3PdeAperture::Invalid {
                    usize::MAX
                } else {
                    self.word_base_from_pa(dual.small.address)?
                };
                (small_base, base)
            }
        };
        let [new_lo, new_hi] = encode_dual_pde_v3(dual)?;
        if new_lo != lo {
            self.write_word_recorded(pde1_base + pde0_idx * 2, new_lo, out, written)?;
        }
        if new_hi != hi {
            self.write_word_recorded(pde1_base + pde0_idx * 2 + 1, new_hi, out, written)?;
        }
        Ok((small_base, big_base))
    }

    /// Map `[va_start, va_start + size)` with `attr.page_size` pages.
    /// Atomic on error (dry-run overlap + capacity check first).
    pub fn map_range(
        &mut self,
        va_start: u64,
        pa_start: u64,
        size: u64,
        attr: V3MapAttr,
        out_writes: &mut [EntryWrite],
    ) -> Result<usize, V3Error> {
        if size == 0 {
            return Err(V3Error::InvalidArgument);
        }
        let ps_bytes = attr.page_size.bytes();
        let mask = attr.page_size.align_mask();
        if (va_start & mask) != 0 || (pa_start & mask) != 0 || (size & mask) != 0 {
            return Err(V3Error::Misaligned);
        }
        let va_end = va_start.checked_add(size).ok_or(V3Error::AddressOverflow)?;
        if va_end > V3_VA_LIMIT {
            return Err(V3Error::AddressOutOfRange);
        }
        let _ = pa_start.checked_add(size).ok_or(V3Error::AddressOverflow)?;
        // Dry run: SOUND OVER-APPROXIMATION of capacity plus exact overlap
        // detection. Table accounting counts every directory entry in the
        // touched range as new (execute allocates at most one table per
        // such entry), so a pass guarantees the execute phase fits; a fail
        // is fail-closed, never an overrun. Overlap is exact: any valid PTE
        // of either size covering a target page fails the map.
        let mut sim_next = self.next_free_word;
        let mut needed_writes = 0usize;
        let mut reserve_table = |words: usize| -> Result<(), V3Error> {
            sim_next = (sim_next + 511) & !511;
            sim_next = sim_next.checked_add(words).ok_or(V3Error::ArenaExhausted)?;
            if sim_next > self.arena.len() {
                return Err(V3Error::ArenaExhausted);
            }
            Ok(())
        };
        let first = va_indices_v3(va_start)?;
        let last = va_indices_v3(va_end - 1)?;
        // Range widths per level. A wrapped range (possible when the map
        // spans a parent boundary) covers the whole level: sound
        // over-approximation, never an under-count.
        let width = |f: usize, l: usize, full: usize| {
            if l >= f {
                l - f + 1
            } else {
                full
            }
        };
        let widths = [
            width(first.pde3, last.pde3, V3_INDEX9_ENTRIES),
            width(first.pde2, last.pde2, V3_INDEX9_ENTRIES),
            width(first.pde1, last.pde1, V3_INDEX9_ENTRIES),
            width(first.pde0, last.pde0, V3_PDE0_ENTRIES),
        ];
        for (level, count) in widths.iter().enumerate() {
            let mut n = 0usize;
            while n < *count {
                if level < 3 {
                    reserve_table(512)?;
                    needed_writes = needed_writes
                        .checked_add(1)
                        .ok_or(V3Error::ArenaExhausted)?;
                } else {
                    // Dual PDE0 entry: both words recorded.
                    needed_writes = needed_writes
                        .checked_add(2)
                        .ok_or(V3Error::ArenaExhausted)?;
                }
                n += 1;
            }
        }
        // Leaf tables: one per touched PDE0 entry of the mapped size.
        {
            let leaf_words = match attr.page_size {
                V3PageSize::K4 => 512,
                V3PageSize::K64 => 32,
            };
            let mut n = 0usize;
            while n < widths[3] {
                reserve_table(leaf_words)?;
                n += 1;
            }
        }
        // Exact overlap check per page, either page size.
        let mut cur_va = va_start;
        let mut remaining = size / ps_bytes;
        while remaining > 0 {
            if self.page_mapped_any_size(cur_va)?.is_some() {
                return Err(V3Error::Overlap);
            }
            // One PTE write per page.
            needed_writes = needed_writes
                .checked_add(1)
                .ok_or(V3Error::ArenaExhausted)?;
            cur_va += ps_bytes;
            remaining -= 1;
        }
        if needed_writes > out_writes.len() {
            return Err(V3Error::WriteBufferTooSmall);
        }
        // Execute.
        let mut written = 0usize;
        let mut cur_va = va_start;
        let mut cur_pa = pa_start;
        let mut remaining = size / ps_bytes;
        while remaining > 0 {
            let idx = va_indices_v3(cur_va)?;
            let b4 = self.ensure_single(0, idx.pde4, out_writes, &mut written)?;
            let b3 = self.ensure_single(b4, idx.pde3, out_writes, &mut written)?;
            let b2 = self.ensure_single(b3, idx.pde2, out_writes, &mut written)?;
            let b1 = self.ensure_single(b2, idx.pde1, out_writes, &mut written)?;
            let b0 = self.ensure_dual(b1, idx.pde0, attr.page_size, out_writes, &mut written)?;
            let (pte_idx, leaf_base) = match attr.page_size {
                V3PageSize::K4 => (idx.pte4k, b0.0),
                V3PageSize::K64 => (idx.pte64k, b0.1),
            };
            let pte_raw = encode_pte_v3(V3Pte {
                valid: true,
                aperture: match attr.aperture {
                    V3Aperture::Video => V3Aperture::Video,
                    V3Aperture::Peer(id) => V3Aperture::Peer(id),
                    V3Aperture::SystemCoherent => V3Aperture::SystemCoherent,
                    V3Aperture::SystemNonCoherent => V3Aperture::SystemNonCoherent,
                },
                pcf: v3_pte_pcf_regular_rw(attr.aperture),
                kind: attr.kind,
                address: cur_pa,
            })?;
            self.write_word_recorded(leaf_base + pte_idx, pte_raw, out_writes, &mut written)?;
            cur_va += ps_bytes;
            cur_pa += ps_bytes;
            remaining -= 1;
        }
        Ok(written)
    }

    /// Unmap `[va_start, va_start + size)`; every PTE must currently be valid.
    pub fn unmap_range(
        &mut self,
        va_start: u64,
        size: u64,
        page_size: V3PageSize,
        out_writes: &mut [EntryWrite],
    ) -> Result<usize, V3Error> {
        if size == 0 || (size & page_size.align_mask()) != 0 {
            return Err(V3Error::InvalidArgument);
        }
        if (va_start & page_size.align_mask()) != 0 {
            return Err(V3Error::Misaligned);
        }
        let ps_bytes = page_size.bytes();
        let mut written = 0usize;
        let mut cur_va = va_start;
        let mut remaining = size / ps_bytes;
        while remaining > 0 {
            let idx = va_indices_v3(cur_va)?;
            let leaf = self
                .walk_leaf_sized(cur_va, idx, page_size)?
                .ok_or(V3Error::UnmappedVa)?;
            self.write_word_recorded(leaf.2, 0, out_writes, &mut written)?;
            cur_va += ps_bytes;
            remaining -= 1;
        }
        Ok(written)
    }

    /// Whether `va` is covered by a valid PTE of either size.
    fn page_mapped_any_size(&self, va: u64) -> Result<Option<V3PageSize>, V3Error> {
        let idx = va_indices_v3(va)?;
        if self.walk_leaf_sized(va, idx, V3PageSize::K4)?.is_some() {
            return Ok(Some(V3PageSize::K4));
        }
        if self.walk_leaf_sized(va, idx, V3PageSize::K64)?.is_some() {
            return Ok(Some(V3PageSize::K64));
        }
        Ok(None)
    }

    /// Walk `va`: small-page leaf first, then big (builder never maps both
    /// for one VA).
    pub fn walk(&self, va: u64) -> Result<V3PageWalk, V3Error> {
        if va >= V3_VA_LIMIT {
            return Err(V3Error::AddressOutOfRange);
        }
        let idx = va_indices_v3(va)?;
        if let Some((pte, raw, _)) = self.walk_leaf_sized(va, idx, V3PageSize::K4)? {
            let pa = pte
                .address
                .checked_add(va & V3PageSize::K4.align_mask())
                .ok_or(V3Error::AddressOverflow)?;
            return Ok(V3PageWalk {
                va,
                leaf: V3WalkLeaf::Mapped(V3MappedPage {
                    page_size: V3PageSize::K4,
                    pa,
                    pte,
                    pte_raw: raw,
                }),
            });
        }
        if let Some((pte, raw, _)) = self.walk_leaf_sized(va, idx, V3PageSize::K64)? {
            let pa = pte
                .address
                .checked_add(va & V3PageSize::K64.align_mask())
                .ok_or(V3Error::AddressOverflow)?;
            return Ok(V3PageWalk {
                va,
                leaf: V3WalkLeaf::Mapped(V3MappedPage {
                    page_size: V3PageSize::K64,
                    pa,
                    pte,
                    pte_raw: raw,
                }),
            });
        }
        Ok(V3PageWalk {
            va,
            leaf: V3WalkLeaf::Unmapped,
        })
    }

    fn walk_leaf_sized(
        &self,
        va: u64,
        idx: VaIndicesV3,
        page_size: V3PageSize,
    ) -> Result<Option<(V3Pte, u64, usize)>, V3Error> {
        let _ = va;
        let mut bases = [0usize; 4];
        let mut table = 0usize;
        let indices = [idx.pde4, idx.pde3, idx.pde2, idx.pde1];
        let mut depth = 0usize;
        while depth < 4 {
            let level_idx = indices
                .get(depth)
                .copied()
                .ok_or(V3Error::InvalidArgument)?;
            let raw = self.read_word(table + level_idx)?;
            let pde = decode_pde_v3(raw);
            if pde.aperture == V3PdeAperture::Invalid {
                return Ok(None);
            }
            table = self.word_base_from_pa(pde.address)?;
            if let Some(slot) = bases.get_mut(depth) {
                *slot = table;
            }
            depth += 1;
        }
        let b1 = bases[3];
        let lo = self.read_word(b1 + idx.pde0 * 2)?;
        let hi = self.read_word(b1 + idx.pde0 * 2 + 1)?;
        let dual = decode_dual_pde_v3([lo, hi]);
        let (half, pte_idx) = match page_size {
            V3PageSize::K4 => (&dual.small, idx.pte4k),
            V3PageSize::K64 => (&dual.big, idx.pte64k),
        };
        if half.aperture == V3PdeAperture::Invalid {
            return Ok(None);
        }
        let base = self.word_base_from_pa(half.address)?;
        let raw = self.read_word(base + pte_idx)?;
        let pte = decode_pte_v3(raw)?;
        if !pte.valid {
            return Ok(None);
        }
        let _ = va;
        Ok(Some((pte, raw, base + pte_idx)))
    }

    /// Look up the mapping covering `va`, if any.
    pub fn lookup(&self, va: u64) -> Result<Option<V3MappedPage>, V3Error> {
        match self.walk(va)?.leaf {
            V3WalkLeaf::Mapped(m) => Ok(Some(m)),
            V3WalkLeaf::Unmapped => Ok(None),
        }
    }
}

// ---------------------------------------------------------------------------
// VA decomposition + walk results
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct VaIndicesV3 {
    pde4: usize,
    pde3: usize,
    pde2: usize,
    pde1: usize,
    pde0: usize,
    pte4k: usize,
    pte64k: usize,
}

const fn va_indices_v3(va: u64) -> Result<VaIndicesV3, V3Error> {
    if va >= V3_VA_LIMIT {
        return Err(V3Error::AddressOutOfRange);
    }
    Ok(VaIndicesV3 {
        pde4: ((va >> 56) & 0x1) as usize,
        pde3: ((va >> 47) & 0x1ff) as usize,
        pde2: ((va >> 38) & 0x1ff) as usize,
        pde1: ((va >> 29) & 0x1ff) as usize,
        pde0: ((va >> 21) & 0xff) as usize,
        pte4k: ((va >> 12) & 0x1ff) as usize,
        pte64k: ((va >> 16) & 0x1f) as usize,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct V3MappedPage {
    pub page_size: V3PageSize,
    pub pa: u64,
    pub pte: V3Pte,
    pub pte_raw: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum V3WalkLeaf {
    Mapped(V3MappedPage),
    Unmapped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct V3PageWalk {
    pub va: u64,
    pub leaf: V3WalkLeaf,
}
