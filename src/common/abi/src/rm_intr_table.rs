//! NV2080 internal interrupt-table wire codec (clean-room, open headers only).
//!
//! Byte-exact LE encoder/decoder for the read-only gate-1 probe of
//! `NV2080_CTRL_CMD_INTERNAL_INTR_GET_KERNEL_TABLE (0x20800a5c)`,
//! which returns the firmware-allocated `{engineIdx, pmcIntrMask,
//! vectorStall, vectorNonStall}` table the host uses to find the
//! display stall vector (OQ-2, `docs/VBLANK_HW_PATH.md`).
//!
//! Layout (`ctrl2080internal.h:1480-1498`, `ctrl2080mc.h:336-356`),
//! verified by compiling the open headers with gcc and printing
//! `sizeof`/`offsetof` (probe `/tmp/g54d_sizeof.c`, values asserted
//! in the tests below):
//! - `NV2080_CTRL_INTERNAL_INTR_GET_KERNEL_TABLE_ENTRY`: size 16,
//!   `engineIdx` u16@0, pad@2, `pmcIntrMask`@4, `vectorStall`@8,
//!   `vectorNonStall`@12.
//! - `NV2080_CTRL_INTERNAL_INTR_GET_KERNEL_TABLE_PARAMS`: size 2128,
//!   `tableLen`@0, `table[128]`@4, `subtreeMap[8]`@2056 (8-byte
//!   aligned u64 masks), `disabledGinMessage`@2120.
//!
//! The request carries no inputs: the caller sends a zeroed 2128-byte
//! buffer (`encode_probe_request`) and RM fills it. Decoders are
//! total: any short/truncated/over-long input yields
//! `Err(WireError::Length)` — never a panic, never an out-of-bounds
//! read. A `tableLen > 128` reply is corrupt and rejected the same
//! way (the count, not the buffer, is out of range).

use super::le::{u16_at, u32_at, u64_at};
use super::{check, checked_read, Wire, WireError};

/// `NV2080_CTRL_CMD_INTERNAL_INTR_GET_KERNEL_TABLE (0x20800a5c)`
/// (`ctrl2080internal.h:1480`).
pub const NV2080_CTRL_CMD_INTERNAL_INTR_GET_KERNEL_TABLE: u32 = 0x2080_0a5c;
/// `NV2080_CTRL_INTERNAL_INTR_MAX_TABLE_SIZE` (`ctrl2080internal.h:1482`).
pub const MAX_TABLE_ENTRIES: usize = 128;
/// `NV2080_INTR_CATEGORY_ENUM_COUNT` (`ctrl2080mc.h:349`).
pub const INTR_CATEGORY_COUNT: usize = 8;
/// Entry wire size (`sizeof` 16, gcc probe).
pub const ENTRY_SIZE: usize = 16;
/// Full params wire size (`sizeof` 2128, gcc probe).
pub const PARAMS_SIZE: usize = 2128;

fn put_u16(out: &mut [u8], off: usize, v: u16, size: usize) -> Result<(), WireError> {
    let end = off.saturating_add(2);
    match out.get_mut(off..end) {
        Some(s) => {
            let b = v.to_le_bytes();
            s[0] = b[0];
            s[1] = b[1];
            Ok(())
        }
        None => Err(WireError::Length {
            expected: size,
            actual: out.len(),
        }),
    }
}

fn put_u32(out: &mut [u8], off: usize, v: u32, size: usize) -> Result<(), WireError> {
    let end = off.saturating_add(4);
    match out.get_mut(off..end) {
        Some(s) => {
            let b = v.to_le_bytes();
            s[0] = b[0];
            s[1] = b[1];
            s[2] = b[2];
            s[3] = b[3];
            Ok(())
        }
        None => Err(WireError::Length {
            expected: size,
            actual: out.len(),
        }),
    }
}

fn put_u64(out: &mut [u8], off: usize, v: u64, size: usize) -> Result<(), WireError> {
    let end = off.saturating_add(8);
    match out.get_mut(off..end) {
        Some(s) => {
            let b = v.to_le_bytes();
            let mut i = 0;
            while i < 8 {
                match (s.get_mut(i), b.get(i)) {
                    (Some(dst), Some(&src)) => *dst = src,
                    _ => {
                        return Err(WireError::Length {
                            expected: size,
                            actual: out.len(),
                        });
                    }
                }
                i += 1;
            }
            Ok(())
        }
        None => Err(WireError::Length {
            expected: size,
            actual: out.len(),
        }),
    }
}

/// One decoded table entry
/// (`NV2080_CTRL_INTERNAL_INTR_GET_KERNEL_TABLE_ENTRY`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KernelTableEntry {
    pub engine_idx: u16,
    pub pmc_mask: u32,
    pub vector_stall: u32,
    pub vector_nonstall: u32,
}

impl Wire for KernelTableEntry {
    const SIZE: usize = ENTRY_SIZE;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            engine_idx: checked_read(u16_at(bytes, 0), bytes, Self::SIZE)?,
            pmc_mask: checked_read(u32_at(bytes, 4), bytes, Self::SIZE)?,
            vector_stall: checked_read(u32_at(bytes, 8), bytes, Self::SIZE)?,
            vector_nonstall: checked_read(u32_at(bytes, 12), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_u16(bytes, 0, self.engine_idx, Self::SIZE)?;
        put_u16(bytes, 2, 0, Self::SIZE)?;
        put_u32(bytes, 4, self.pmc_mask, Self::SIZE)?;
        put_u32(bytes, 8, self.vector_stall, Self::SIZE)?;
        put_u32(bytes, 12, self.vector_nonstall, Self::SIZE)?;
        Ok(())
    }
}

/// Decoded get-kernel-table reply
/// (`NV2080_CTRL_INTERNAL_INTR_GET_KERNEL_TABLE_PARAMS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KernelTableParams {
    pub table_len: u32,
    pub entries: [KernelTableEntry; MAX_TABLE_ENTRIES],
    pub subtree_masks: [u64; INTR_CATEGORY_COUNT],
    pub disabled_gin_message: u32,
}

impl KernelTableParams {
    const TABLE_OFF: usize = 4;
    const SUBTREES_OFF: usize = 2056;
    const GIN_OFF: usize = 2120;

    /// Entries the firmware claims valid (`table[..table_len]`).
    /// Empty unless `table_len <= 128` (decode enforces this).
    pub fn valid_entries(&self) -> &[KernelTableEntry] {
        let len = (self.table_len as usize).min(MAX_TABLE_ENTRIES);
        match self.entries.get(..len) {
            Some(slice) => slice,
            None => &[],
        }
    }
}

impl Wire for KernelTableParams {
    const SIZE: usize = PARAMS_SIZE;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        let table_len = checked_read(u32_at(bytes, 0), bytes, Self::SIZE)?;
        if table_len as usize > MAX_TABLE_ENTRIES {
            return Err(WireError::Length {
                expected: MAX_TABLE_ENTRIES,
                actual: table_len as usize,
            });
        }
        let mut entries = [KernelTableEntry {
            engine_idx: 0,
            pmc_mask: 0,
            vector_stall: 0,
            vector_nonstall: 0,
        }; MAX_TABLE_ENTRIES];
        let mut i = 0;
        while i < MAX_TABLE_ENTRIES {
            let off = Self::TABLE_OFF + i * ENTRY_SIZE;
            let slot = match bytes.get(off..off + ENTRY_SIZE) {
                Some(s) => s,
                None => {
                    return Err(WireError::Length {
                        expected: Self::SIZE,
                        actual: bytes.len(),
                    });
                }
            };
            let entry = KernelTableEntry::decode(slot).map_err(|_| WireError::Length {
                expected: Self::SIZE,
                actual: bytes.len(),
            })?;
            if let Some(dst) = entries.get_mut(i) {
                *dst = entry;
            }
            i += 1;
        }
        let mut subtree_masks = [0u64; INTR_CATEGORY_COUNT];
        let mut c = 0;
        while c < INTR_CATEGORY_COUNT {
            let mask = checked_read(u64_at(bytes, Self::SUBTREES_OFF + c * 8), bytes, Self::SIZE)?;
            if let Some(dst) = subtree_masks.get_mut(c) {
                *dst = mask;
            }
            c += 1;
        }
        let disabled_gin_message = checked_read(u32_at(bytes, Self::GIN_OFF), bytes, Self::SIZE)?;
        Ok(Self {
            table_len,
            entries,
            subtree_masks,
            disabled_gin_message,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_u32(bytes, 0, self.table_len, Self::SIZE)?;
        let mut i = 0;
        while i < MAX_TABLE_ENTRIES {
            let off = Self::TABLE_OFF + i * ENTRY_SIZE;
            let entry = match self.entries.get(i) {
                Some(e) => *e,
                None => {
                    return Err(WireError::Length {
                        expected: Self::SIZE,
                        actual: bytes.len(),
                    });
                }
            };
            let slot = match bytes.get_mut(off..off + ENTRY_SIZE) {
                Some(s) => s,
                None => {
                    return Err(WireError::Length {
                        expected: Self::SIZE,
                        actual: bytes.len(),
                    });
                }
            };
            entry.encode(slot).map_err(|_| WireError::Length {
                expected: Self::SIZE,
                actual: bytes.len(),
            })?;
            i += 1;
        }
        // Alignment pad between the table end (2052) and the
        // 8-aligned subtree map (2056) must encode as zero.
        let mut p = Self::TABLE_OFF + MAX_TABLE_ENTRIES * ENTRY_SIZE;
        while p < Self::SUBTREES_OFF {
            match bytes.get_mut(p) {
                Some(s) => *s = 0,
                None => {
                    return Err(WireError::Length {
                        expected: Self::SIZE,
                        actual: bytes.len(),
                    });
                }
            }
            p += 1;
        }
        let mut c = 0;
        while c < INTR_CATEGORY_COUNT {
            let mask = match self.subtree_masks.get(c) {
                Some(m) => *m,
                None => {
                    return Err(WireError::Length {
                        expected: Self::SIZE,
                        actual: bytes.len(),
                    });
                }
            };
            put_u64(bytes, Self::SUBTREES_OFF + c * 8, mask, Self::SIZE)?;
            c += 1;
        }
        put_u32(bytes, Self::GIN_OFF, self.disabled_gin_message, Self::SIZE)?;
        // Tail pad (2124..2128) encodes as zero.
        let mut t = Self::GIN_OFF + 4;
        while t < Self::SIZE {
            match bytes.get_mut(t) {
                Some(s) => *s = 0,
                None => {
                    return Err(WireError::Length {
                        expected: Self::SIZE,
                        actual: bytes.len(),
                    });
                }
            }
            t += 1;
        }
        Ok(())
    }
}

/// Encode the probe request: the control takes no inputs, so the
/// request is a zeroed params buffer RM fills in place.
pub fn encode_probe_request() -> [u8; PARAMS_SIZE] {
    [0u8; PARAMS_SIZE]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gcc_ground_truth_sizes_and_cmd() {
        // Values printed by the gcc probe over the open headers
        // (/tmp/g54d_sizeof.c, [A]).
        assert_eq!(KernelTableEntry::SIZE, 16);
        assert_eq!(KernelTableParams::SIZE, 2128);
        assert_eq!(MAX_TABLE_ENTRIES, 128);
        assert_eq!(INTR_CATEGORY_COUNT, 8);
        assert_eq!(NV2080_CTRL_CMD_INTERNAL_INTR_GET_KERNEL_TABLE, 0x2080_0a5c);
    }

    fn sample_entry() -> KernelTableEntry {
        KernelTableEntry {
            engine_idx: 2,
            pmc_mask: 0x0102_0304,
            vector_stall: 193,
            vector_nonstall: 10,
        }
    }

    #[test]
    fn entry_round_trip_with_spot_offsets() {
        let mut buf = [0u8; ENTRY_SIZE];
        sample_entry().encode(&mut buf).unwrap();
        // engineIdx u16@0, pad@2 zero, pmc@4, stall@8, nonstall@12.
        assert_eq!(&buf[0..2], &[2, 0]);
        assert_eq!(&buf[2..4], &[0, 0]);
        assert_eq!(&buf[4..8], &[4, 3, 2, 1]);
        assert_eq!(&buf[8..12], &[193, 0, 0, 0]);
        assert_eq!(&buf[12..16], &[10, 0, 0, 0]);
        assert_eq!(KernelTableEntry::decode(&buf).unwrap(), sample_entry());
        assert!(KernelTableEntry::decode(&buf[..15]).is_err());
        assert!(KernelTableEntry::decode(&[0u8; 17]).is_err());
    }

    fn sample_params() -> KernelTableParams {
        let mut entries = [KernelTableEntry {
            engine_idx: 0,
            pmc_mask: 0,
            vector_stall: 0,
            vector_nonstall: 0,
        }; MAX_TABLE_ENTRIES];
        entries[0] = sample_entry();
        entries[127] = KernelTableEntry {
            engine_idx: 9,
            pmc_mask: 0x11,
            vector_stall: 40,
            vector_nonstall: 8,
        };
        let mut masks = [0u64; INTR_CATEGORY_COUNT];
        masks[0] = 0x40;
        masks[7] = 0xFFFF_FFFF_FFFF_FFFF;
        KernelTableParams {
            table_len: 2,
            entries,
            subtree_masks: masks,
            disabled_gin_message: 255,
        }
    }

    #[test]
    fn params_round_trip_with_spot_offsets() {
        let mut buf = [0u8; PARAMS_SIZE];
        sample_params().encode(&mut buf).unwrap();
        assert_eq!(&buf[0..4], &[2, 0, 0, 0]);
        // First entry inline at 4; last entry at 4 + 127*16 = 2036.
        assert_eq!(&buf[4..6], &[2, 0]);
        assert_eq!(&buf[12..16], &[193, 0, 0, 0]);
        assert_eq!(&buf[2036..2038], &[9, 0]);
        assert_eq!(&buf[2044..2048], &[40, 0, 0, 0]);
        // Pad 2052..2056 zero; masks at 2056; gin at 2120; tail zero.
        assert_eq!(&buf[2052..2056], &[0, 0, 0, 0]);
        assert_eq!(&buf[2056..2064], &[0x40, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            &buf[2056 + 7 * 8..2056 + 8 * 8],
            &[0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF]
        );
        assert_eq!(&buf[2120..2124], &[255, 0, 0, 0]);
        assert_eq!(&buf[2124..2128], &[0, 0, 0, 0]);
        let back = KernelTableParams::decode(&buf).unwrap();
        assert_eq!(back, sample_params());
        assert_eq!(back.valid_entries().len(), 2);
        assert_eq!(back.valid_entries()[0], sample_entry());
    }

    #[test]
    fn probe_request_is_zeroed_params() {
        let req = encode_probe_request();
        assert_eq!(req.len(), PARAMS_SIZE);
        assert!(req.iter().all(|b| *b == 0));
        // A zeroed reply decodes (empty table): the probe never
        // mistakes a zero fill for a grant.
        let decoded = KernelTableParams::decode(&req).unwrap();
        assert_eq!(decoded.table_len, 0);
        assert!(decoded.valid_entries().is_empty());
    }

    #[test]
    fn bad_lengths_and_counts_reject() {
        let mut buf = [0u8; PARAMS_SIZE];
        sample_params().encode(&mut buf).unwrap();
        assert!(KernelTableParams::decode(&buf[..PARAMS_SIZE - 1]).is_err());
        let mut long = [0u8; PARAMS_SIZE + 1];
        long[..PARAMS_SIZE].copy_from_slice(&buf);
        assert!(KernelTableParams::decode(&long).is_err());
        assert!(KernelTableParams::decode(&[]).is_err());
        // Corrupt count past the static array is rejected even in a
        // full-size buffer.
        let mut evil = buf;
        evil[0..4].copy_from_slice(&129u32.to_le_bytes());
        assert_eq!(
            KernelTableParams::decode(&evil),
            Err(WireError::Length {
                expected: MAX_TABLE_ENTRIES,
                actual: 129
            })
        );
        evil[0..4].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(KernelTableParams::decode(&evil).is_err());
    }

    #[test]
    fn hostile_bytes_never_panic() {
        // LCG over hostile lengths/truncations/corruptions, mirroring
        // the rm_display_ctrl fuzz shape (deterministic, no crates).
        let mut state = 0x9E37_79B9u64;
        let mut next = || {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (state >> 33) as u8
        };
        let mut lens = [0usize; 8];
        lens[0] = 0;
        lens[1] = 1;
        lens[2] = 15;
        lens[3] = 16;
        lens[4] = PARAMS_SIZE - 1;
        lens[5] = PARAMS_SIZE;
        lens[6] = PARAMS_SIZE + 1;
        lens[7] = 4096;
        for len in lens {
            let mut buf = [0u8; 4096];
            let mut i = 0;
            while i < len {
                buf[i] = next();
                i += 1;
            }
            let _ = KernelTableParams::decode(&buf[..len]);
            let _ = KernelTableEntry::decode(&buf[..len.min(ENTRY_SIZE)]);
        }
        // Re-encode stability: anything that decodes re-encodes
        // byte-identically through a second decode.
        let mut buf = [0u8; PARAMS_SIZE];
        sample_params().encode(&mut buf).unwrap();
        let once = KernelTableParams::decode(&buf).unwrap();
        let mut buf2 = [0u8; PARAMS_SIZE];
        once.encode(&mut buf2).unwrap();
        assert_eq!(buf, buf2);
        assert_eq!(KernelTableParams::decode(&buf2).unwrap(), once);
    }
}
