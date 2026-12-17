//! Pure, read-only PCIe Resizable BAR (extended capability `0x15`) decoder.
//!
//! Step 1 of `docs/RESIZABLE_BAR_SPEC.md`: decode caller-supplied PCI
//! configuration-space bytes into the BAR1 resizable-BAR geometry
//! (`present`, `nbars`, `bar_idx`, `sizes_bitmap`, current size code and
//! current/max byte sizes). This module performs zero writes and has no
//! caller: programming a new BAR size is classified MUTATING by the spec
//! and stays out of the KMD entirely.
//!
//! Field layout is the public PCIe/Linux encoding cited in the spec:
//! the extended-capability chain starts at config offset `0x100`, each
//! 4-byte header carries the capability ID in bits 15:0 and the next
//! offset in bits 31:20 (`0` terminates); at a Resizable BAR capability
//! base `pos` each 8-byte entry has a capability dword at `pos + 4`
//! (supported-sizes bitmap in bits 31:4: bit `code + 4` set means size
//! `1 MiB << code` is supported) and a control dword at `pos + 8`
//! (`BAR_IDX` bits 2:0, `NBARs` bits 7:5 on entry 0 only, `BAR_SIZE`
//! code bits 12:8).
//!
//! **OPEN Q1 (field width, unresolved):** `docs/RESIZABLE_BAR_SPEC.md`
//! sections "The capability, read-only" and "OPEN questions" record
//! that `BAR_SIZE` is bits 12:8 in Linux `pci_regs.h` and the GA100
//! published header but bits 13:8 in the published GH100/GB100 headers.
//! This decoder does not guess a 6-bit decode: any control dword with
//! bit 13 set fails closed to [`RebarError::BarSizeBit13Set`] (and
//! therefore [`RebarDecode::Unknown`]) until the field width is verified
//! per architecture from open sources. For a bit-13-clear control word
//! the 5-bit decode is identical under both widths for every in-scope
//! code (<= 15 = 32 GiB), and no write path exists.
//!
//! Fail-closed contract (spec detector contract 4): malformed input —
//! truncation, unaligned / below-base / cyclic or over-long chain,
//! invalid `NBARs`, `BAR_SIZE` bit 13 set (OPEN Q1), duplicate BAR1
//! entry, zero bitmap, current code not advertised — decodes to
//! [`RebarDecode::Unknown`]; a clean chain with
//! no BAR1 resizable entry (including an all-zero/absent capability)
//! decodes to [`RebarDecode::Absent`]. Both carry no usable geometry and
//! [`RebarDecode::bar1_size_or_translated`] returns the caller-supplied
//! OS-translated BAR1 size unchanged. Evidence: `[A]` static analysis
//! (`docs/RESIZABLE_BAR_SPEC.md`); host tests `[V]`.

/// Config offset where the PCIe extended-capability chain starts.
pub const EXT_CAP_START: usize = 0x100;
/// PCIe extended capability ID for Resizable BAR (VF variant `0x24` is
/// out of scope, spec OPEN Q5).
pub const REBAR_CAP_ID: u16 = 0x15;
/// Hard bound on headers examined while walking the chain.
pub const MAX_EXT_CAPS: usize = 64;
/// Maximum `NBARs` value (BAR0..=BAR5).
pub const MAX_REBAR_BARS: u8 = 6;
/// The BAR index selected here (the GPU framebuffer BAR1).
pub const BAR1_INDEX: u8 = 1;
/// Smallest encodable BAR size: code 0 means 1 MiB.
pub const MIN_SIZE_BYTES: u64 = 1 << 20;
/// Largest accepted size code (`1 MiB << 40` fits `u64`); larger codes
/// are rejected as overflow-class, never wrapped.
pub const MAX_SIZE_CODE: u32 = 40;

const CAP_SIZES_MASK: u32 = 0xFFFF_FFF0;
const CAP_SIZES_SHIFT: u32 = 4;
const CTRL_BAR_IDX_MASK: u32 = 0x7;
const CTRL_NBARS_SHIFT: u32 = 5;
const CTRL_NBARS_MASK: u32 = 0x7;
const CTRL_BAR_SIZE_SHIFT: u32 = 8;
const CTRL_BAR_SIZE_MASK: u32 = 0x1F;
/// `BAR_SIZE` bit 13 is the unresolved 6th bit of the GH100/GB100 `13:8`
/// field variant (spec OPEN Q1); fail closed when set rather than truncate.
const CTRL_BAR_SIZE_BIT13_MASK: u32 = 1 << 13;
const HEADER_ID_MASK: u32 = 0xFFFF;
const HEADER_NEXT_SHIFT: u32 = 20;

/// Byte size for a `BAR_SIZE` code: `1 MiB << code`, checked.
/// Returns `None` above [`MAX_SIZE_CODE`] instead of wrapping/panicking.
pub const fn size_bytes_for_code(code: u32) -> Option<u64> {
    if code > MAX_SIZE_CODE {
        None
    } else {
        Some(MIN_SIZE_BYTES << code)
    }
}

/// Decoded Resizable BAR geometry for BAR1.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RebarInfo {
    /// Always `true` in a `Present` decode (spec shape field).
    pub present: bool,
    /// Config offset of the `0x15` capability header.
    pub cap_offset: usize,
    /// Zero-based entry index (stride 8) selecting BAR1.
    pub entry_index: u8,
    /// `NBARs` from entry 0's control dword (1..=6).
    pub nbars: u8,
    /// `BAR_IDX` of the selected entry (always [`BAR1_INDEX`]).
    pub bar_idx: u8,
    /// Capability sizes bitmap (`0xFFFFFFF0` masked): bit `code + 4`
    /// set means `1 MiB << code` is supported.
    pub sizes_bitmap: u32,
    /// Current `BAR_SIZE` code from the selected entry's control dword.
    pub current_code: u32,
    /// Current BAR size bytes (`1 MiB << current_code`).
    pub current_bytes: u64,
    /// Largest advertised size bytes (highest set bitmap bit).
    pub max_bytes: u64,
}

impl RebarInfo {
    /// Whether `code` is advertised in the sizes bitmap.
    pub const fn supports_size_code(self, code: u32) -> bool {
        if code > 27 {
            return false;
        }
        (self.sizes_bitmap >> (code + CAP_SIZES_SHIFT)) & 1 != 0
    }

    /// Whether exactly one size is advertised (VFIO/QEMU static
    /// single-size exposure, where `max_bytes == current_bytes`).
    pub const fn is_singleton(self) -> bool {
        self.sizes_bitmap.count_ones() == 1
    }
}

/// Why a decode failed closed (maps to [`RebarDecode::Unknown`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebarError {
    /// A dword read at `offset` falls outside the supplied slice.
    Truncated { offset: usize },
    /// A next-capability offset not 4-byte aligned.
    UnalignedNextOffset { offset: u32 },
    /// A nonzero next offset below the extended config base `0x100`.
    NextOffsetBelowBase { offset: u32 },
    /// A next offset that does not strictly increase (self-loop,
    /// backward jump, or cycle back-edge).
    CyclicChain { current: usize, next: u32 },
    /// More than [`MAX_EXT_CAPS`] headers without terminator or ReBAR.
    ChainTooLong,
    /// `NBARs` (entry 0, bits 7:5) outside 1..=6.
    InvalidNbars { nbars: u8 },
    /// More than one entry claims `BAR_IDX == 1`.
    DuplicateBar1Entry,
    /// A capability entry's control dword has `BAR_SIZE` bit 13 set.
    /// `docs/RESIZABLE_BAR_SPEC.md` OPEN Q1 leaves the field width
    /// unresolved (bits 12:8 vs GH100/GB100 bits 13:8); a 5-bit decode
    /// would truncate the code, so this fails closed to `Unknown`.
    BarSizeBit13Set,
    /// The selected entry's sizes bitmap is zero.
    ZeroSizesBitmap,
    /// The current `BAR_SIZE` code is not advertised in the bitmap.
    CurrentSizeNotInBitmap { current_code: u32 },
    /// A size code above [`MAX_SIZE_CODE`] (overflow-class).
    SizeCodeOverflow { code: u32 },
}

/// Total decode outcome for the BAR1 Resizable BAR capability.
/// `Absent` and `Unknown(_)` both fail closed to the translated BAR1 size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RebarDecode {
    /// Fully validated BAR1 Resizable BAR geometry.
    Present(RebarInfo),
    /// Clean chain with no `0x15` capability governing BAR1.
    Absent,
    /// Malformed or unsupported input; fail closed.
    Unknown(RebarError),
}

impl RebarDecode {
    /// The decoded geometry, when present.
    pub const fn info(self) -> Option<RebarInfo> {
        match self {
            RebarDecode::Present(info) => Some(info),
            RebarDecode::Absent | RebarDecode::Unknown(_) => None,
        }
    }

    /// Whether a valid BAR1 Resizable BAR capability was decoded.
    pub const fn is_present(self) -> bool {
        matches!(self, RebarDecode::Present(_))
    }

    /// BAR1 size to plan with: the decoded current size when `Present`,
    /// otherwise the caller-supplied translated size unchanged (both
    /// `Absent` and `Unknown` keep the Windows-assigned size).
    pub const fn bar1_size_or_translated(self, translated_size: u64) -> u64 {
        match self {
            RebarDecode::Present(info) => info.current_bytes,
            RebarDecode::Absent | RebarDecode::Unknown(_) => translated_size,
        }
    }
}

/// Little-endian dword read via checked `get`, never panicking.
fn read_dword(config: &[u8], offset: usize) -> Option<u32> {
    let end = offset.checked_add(4)?;
    let bytes: [u8; 4] = config.get(offset..end)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

/// Decode entries at `cap_offset` (header already matched `0x15`) and
/// select the BAR1 entry. Entry `i` (stride 8) is at
/// `cap_offset + 4 + 8*i` (capability) and `+ 8 + 8*i` (control).
fn decode_entries(config: &[u8], cap_offset: usize) -> RebarDecode {
    let entry0_ctrl_offset = match cap_offset.checked_add(8) {
        Some(off) => off,
        None => return RebarDecode::Unknown(RebarError::Truncated { offset: cap_offset }),
    };
    let entry0_ctrl = match read_dword(config, entry0_ctrl_offset) {
        Some(ctrl) => ctrl,
        None => {
            return RebarDecode::Unknown(RebarError::Truncated {
                offset: entry0_ctrl_offset,
            })
        }
    };
    let nbars = ((entry0_ctrl >> CTRL_NBARS_SHIFT) & CTRL_NBARS_MASK) as u8;
    if nbars == 0 || nbars > MAX_REBAR_BARS {
        return RebarDecode::Unknown(RebarError::InvalidNbars { nbars });
    }

    let mut selected: Option<(u8, u32, u32)> = None;
    for entry in 0..nbars {
        let base = match cap_offset.checked_add(8 * usize::from(entry)) {
            Some(base) => base,
            None => return RebarDecode::Unknown(RebarError::Truncated { offset: cap_offset }),
        };
        let (cap_off, ctrl_off) = match (base.checked_add(4), base.checked_add(8)) {
            (Some(cap), Some(ctrl)) => (cap, ctrl),
            _ => {
                return RebarDecode::Unknown(RebarError::Truncated { offset: base });
            }
        };
        let cap = match read_dword(config, cap_off) {
            Some(cap) => cap,
            None => {
                return RebarDecode::Unknown(RebarError::Truncated { offset: cap_off });
            }
        };
        let ctrl = match read_dword(config, ctrl_off) {
            Some(ctrl) => ctrl,
            None => {
                return RebarDecode::Unknown(RebarError::Truncated { offset: ctrl_off });
            }
        };
        // OPEN Q1: bit 13 would be the high bit of a 6-bit 13:8 BAR_SIZE
        // field; never truncate it to the low 5 bits and guess a size.
        if ctrl & CTRL_BAR_SIZE_BIT13_MASK != 0 {
            return RebarDecode::Unknown(RebarError::BarSizeBit13Set);
        }
        if (ctrl & CTRL_BAR_IDX_MASK) as u8 != BAR1_INDEX {
            continue;
        }
        if selected.is_some() {
            return RebarDecode::Unknown(RebarError::DuplicateBar1Entry);
        }
        let code = (ctrl >> CTRL_BAR_SIZE_SHIFT) & CTRL_BAR_SIZE_MASK;
        selected = Some((entry, cap, code));
    }

    let (entry_index, cap_raw, current_code) = match selected {
        Some(selected) => selected,
        None => return RebarDecode::Absent,
    };
    let sizes_bitmap = cap_raw & CAP_SIZES_MASK;
    if sizes_bitmap == 0 {
        return RebarDecode::Unknown(RebarError::ZeroSizesBitmap);
    }
    let current_bytes = match size_bytes_for_code(current_code) {
        Some(bytes) => bytes,
        None => {
            return RebarDecode::Unknown(RebarError::SizeCodeOverflow { code: current_code });
        }
    };
    if current_code > 27 || (sizes_bitmap >> (current_code + CAP_SIZES_SHIFT)) & 1 == 0 {
        return RebarDecode::Unknown(RebarError::CurrentSizeNotInBitmap { current_code });
    }
    // Highest set bitmap bit; non-zero was checked above and the mask
    // leaves bit 4 as the lowest possible set bit, so no underflow.
    let max_code = 31 - sizes_bitmap.leading_zeros() - CAP_SIZES_SHIFT;
    let max_bytes = match size_bytes_for_code(max_code) {
        Some(bytes) => bytes,
        None => return RebarDecode::Unknown(RebarError::SizeCodeOverflow { code: max_code }),
    };

    RebarDecode::Present(RebarInfo {
        present: true,
        cap_offset,
        entry_index,
        nbars,
        bar_idx: BAR1_INDEX,
        sizes_bitmap,
        current_code,
        current_bytes,
        max_bytes,
    })
}

/// Walk the extended-capability chain in `config` from `0x100` and decode
/// the BAR1 Resizable BAR entry, if any. The walk examines at most
/// [`MAX_EXT_CAPS`] headers, requires next offsets to be 4-byte aligned,
/// at or above `0x100`, and strictly increasing, and stops at the first
/// `0x15` capability. `config` is only read; short or hostile slices
/// fail closed to [`RebarDecode::Unknown`].
pub fn decode_bar1_rebar(config: &[u8]) -> RebarDecode {
    let mut offset = EXT_CAP_START;
    let mut examined = 0usize;
    while examined < MAX_EXT_CAPS {
        let header = match read_dword(config, offset) {
            Some(header) => header,
            None => return RebarDecode::Unknown(RebarError::Truncated { offset }),
        };
        examined += 1;
        if (header & HEADER_ID_MASK) as u16 == REBAR_CAP_ID {
            return decode_entries(config, offset);
        }
        let next = ((header >> HEADER_NEXT_SHIFT) & 0xFFF) as usize;
        if next == 0 {
            return RebarDecode::Absent;
        }
        if !next.is_multiple_of(4) {
            return RebarDecode::Unknown(RebarError::UnalignedNextOffset {
                offset: next as u32,
            });
        }
        if next < EXT_CAP_START {
            return RebarDecode::Unknown(RebarError::NextOffsetBelowBase {
                offset: next as u32,
            });
        }
        if next <= offset {
            return RebarDecode::Unknown(RebarError::CyclicChain {
                current: offset,
                next: next as u32,
            });
        }
        offset = next;
    }
    RebarDecode::Unknown(RebarError::ChainTooLong)
}

#[cfg(test)]
mod tests;
