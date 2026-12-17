//! Multi-architecture NVLink 1.0–5.0 capabilities and `NV2080_CTRL_CMD_NVLINK_GET_NVLINK_CAPS`
//! (`0x20803001`, 48 bytes) encoder.
//!
//! Ported from `nvdriver/src/nvidia/src/gpu/nvlink.rs` (`#![no_std]`, `#![forbid(unsafe_code)]`).

use crate::gpu::chip_arch::ArchFamily;
use nv_win_abi::NvStatus;

pub const CAPS_PARAMS_BYTES: usize = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum NvlinkVersion {
    None = 0,
    V1_0 = 1,
    V2_0 = 2,
    V2_2 = 3,
    V3_0 = 4,
    V3_1 = 5,
    V4_0 = 6,
    V5_0 = 7,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvlinkProfile {
    pub version: NvlinkVersion,
    pub max_links: u8,
    pub caps_tbl: u32,
}

impl NvlinkProfile {
    pub const fn caps_tbl_for_version(version: NvlinkVersion, enabled: bool) -> u32 {
        let mut lo: u32 = match version {
            NvlinkVersion::None => return 0,
            NvlinkVersion::V1_0 => 0x0f,
            _ => 0x1f,
        };
        let mut hi: u32 = match version {
            NvlinkVersion::None => 0,
            NvlinkVersion::V1_0 | NvlinkVersion::V2_0 | NvlinkVersion::V2_2 => 0x01,
            NvlinkVersion::V3_0 | NvlinkVersion::V3_1 | NvlinkVersion::V4_0 => 0x05,
            NvlinkVersion::V5_0 => 0x03,
        };
        if enabled {
            hi |= 0x10;
        }
        lo |= hi << 8;
        lo
    }

    pub const fn for_family(family: ArchFamily) -> Self {
        match family {
            ArchFamily::Maxwell1 | ArchFamily::Maxwell2 | ArchFamily::Ada => Self {
                version: NvlinkVersion::None,
                max_links: 0,
                caps_tbl: 0,
            },
            ArchFamily::Pascal => Self {
                version: NvlinkVersion::V1_0,
                max_links: 4,
                caps_tbl: Self::caps_tbl_for_version(NvlinkVersion::V1_0, true),
            },
            ArchFamily::Volta => Self {
                version: NvlinkVersion::V2_0,
                max_links: 6,
                caps_tbl: Self::caps_tbl_for_version(NvlinkVersion::V2_0, true),
            },
            ArchFamily::Turing => Self {
                version: NvlinkVersion::V2_2,
                max_links: 2,
                caps_tbl: Self::caps_tbl_for_version(NvlinkVersion::V2_2, true),
            },
            ArchFamily::Ampere => Self {
                version: NvlinkVersion::V3_0,
                max_links: 12,
                caps_tbl: Self::caps_tbl_for_version(NvlinkVersion::V3_0, true),
            },
            ArchFamily::Hopper => Self {
                version: NvlinkVersion::V4_0,
                max_links: 18,
                caps_tbl: Self::caps_tbl_for_version(NvlinkVersion::V4_0, true),
            },
            ArchFamily::Blackwell1 | ArchFamily::Blackwell2 | ArchFamily::Rubin => Self {
                version: NvlinkVersion::V5_0,
                max_links: 18,
                caps_tbl: Self::caps_tbl_for_version(NvlinkVersion::V5_0, true),
            },
        }
    }
}

/// Encodes `NV2080_CTRL_CMD_NVLINK_GET_NVLINK_CAPS` (`0x20803001`, 48 bytes).
pub fn encode_caps(
    profile: NvlinkProfile,
    discovered_mask: u64,
    enabled_mask: u64,
    out: &mut [u8],
) -> NvStatus {
    if out.len() < CAPS_PARAMS_BYTES {
        return NvStatus::INVALID_ARGUMENT;
    }
    for b in out.iter_mut() {
        *b = core::hint::black_box(0);
    }
    let ver = profile.version as u8;
    let ver_word = u32::from_le_bytes([ver, ver, ver, ver]);
    out[0x00..0x04].copy_from_slice(&profile.caps_tbl.to_le_bytes());
    out[0x04..0x08].copy_from_slice(&ver_word.to_le_bytes());
    out[0x08..0x0c].copy_from_slice(&(discovered_mask as u32).to_le_bytes());
    out[0x0c..0x10].copy_from_slice(&(enabled_mask as u32).to_le_bytes());
    if discovered_mask != 0 {
        out[0x10..0x14].copy_from_slice(&1u32.to_le_bytes());
        out[0x18..0x20].copy_from_slice(&discovered_mask.to_le_bytes());
    }
    if enabled_mask != 0 {
        out[0x20..0x24].copy_from_slice(&1u32.to_le_bytes());
        out[0x28..0x30].copy_from_slice(&enabled_mask.to_le_bytes());
    }
    NvStatus::OK
}

#[cfg(test)]
mod tests {
    use super::*;

    fn le_u32(bytes: &[u8], off: usize) -> u32 {
        u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
    }

    fn le_u64(bytes: &[u8], off: usize) -> u64 {
        u64::from_le_bytes([
            bytes[off],
            bytes[off + 1],
            bytes[off + 2],
            bytes[off + 3],
            bytes[off + 4],
            bytes[off + 5],
            bytes[off + 6],
            bytes[off + 7],
        ])
    }

    #[test]
    fn caps_table_encodes_version_and_enabled_bit() {
        let cases = [
            (NvlinkVersion::None, false, 0u32),
            (NvlinkVersion::None, true, 0u32),
            (NvlinkVersion::V1_0, false, 0x010f),
            (NvlinkVersion::V1_0, true, 0x110f),
            (NvlinkVersion::V2_0, false, 0x011f),
            (NvlinkVersion::V2_2, true, 0x111f),
            (NvlinkVersion::V3_0, false, 0x051f),
            (NvlinkVersion::V3_1, true, 0x151f),
            (NvlinkVersion::V4_0, false, 0x051f),
            (NvlinkVersion::V5_0, false, 0x031f),
            (NvlinkVersion::V5_0, true, 0x131f),
        ];
        for (version, enabled, expected) in cases {
            assert_eq!(
                NvlinkProfile::caps_tbl_for_version(version, enabled),
                expected,
                "{version:?} enabled={enabled}"
            );
        }
    }

    #[test]
    fn family_profiles_match_architecture_table() {
        let none = NvlinkProfile::for_family(ArchFamily::Maxwell2);
        assert_eq!(none.version, NvlinkVersion::None);
        assert_eq!(none.max_links, 0);
        assert_eq!(none.caps_tbl, 0);
        assert_eq!(
            NvlinkProfile::for_family(ArchFamily::Ada).version,
            NvlinkVersion::None
        );

        let rows = [
            (ArchFamily::Pascal, NvlinkVersion::V1_0, 4u8),
            (ArchFamily::Volta, NvlinkVersion::V2_0, 6),
            (ArchFamily::Turing, NvlinkVersion::V2_2, 2),
            (ArchFamily::Ampere, NvlinkVersion::V3_0, 12),
            (ArchFamily::Hopper, NvlinkVersion::V4_0, 18),
            (ArchFamily::Blackwell1, NvlinkVersion::V5_0, 18),
            (ArchFamily::Blackwell2, NvlinkVersion::V5_0, 18),
            (ArchFamily::Rubin, NvlinkVersion::V5_0, 18),
        ];
        for (family, version, max_links) in rows {
            let p = NvlinkProfile::for_family(family);
            assert_eq!(p.version, version, "{family:?}");
            assert_eq!(p.max_links, max_links, "{family:?}");
            assert_eq!(
                p.caps_tbl,
                NvlinkProfile::caps_tbl_for_version(version, true),
                "{family:?}"
            );
            assert_ne!(p.caps_tbl & (1 << 20), 0, "{family:?} enabled bit");
        }
    }

    #[test]
    fn encode_caps_rejects_short_buffer_without_writing() {
        let profile = NvlinkProfile {
            version: NvlinkVersion::V4_0,
            max_links: 18,
            caps_tbl: 0x051f,
        };
        let mut short = [0xeeu8; CAPS_PARAMS_BYTES - 1];
        assert_eq!(
            encode_caps(profile, 0x1234, 0x5678, &mut short),
            NvStatus::INVALID_ARGUMENT
        );
        assert!(short.iter().all(|b| *b == 0xee));
    }

    #[test]
    fn encode_caps_writes_all_fields_and_zeroes_padding() {
        let profile = NvlinkProfile {
            version: NvlinkVersion::V3_1,
            max_links: 12,
            caps_tbl: 0x151f,
        };
        let discovered = 0x1234_5678_9abc_def0u64;
        let enabled = 0xfedc_ba98_7654_3210u64;
        let mut out = [0xeeu8; CAPS_PARAMS_BYTES + 8];
        assert_eq!(
            encode_caps(profile, discovered, enabled, &mut out),
            NvStatus::OK
        );
        assert_eq!(le_u32(&out, 0x00), 0x151f);
        let v = NvlinkVersion::V3_1 as u32;
        assert_eq!(le_u32(&out, 0x04), v | (v << 8) | (v << 16) | (v << 24));
        assert_eq!(le_u32(&out, 0x08), discovered as u32);
        assert_eq!(le_u32(&out, 0x0c), enabled as u32);
        assert_eq!(le_u32(&out, 0x10), 1);
        assert_eq!(le_u32(&out, 0x14), 0);
        assert_eq!(le_u64(&out, 0x18), discovered);
        assert_eq!(le_u32(&out, 0x20), 1);
        assert_eq!(le_u32(&out, 0x24), 0);
        assert_eq!(le_u64(&out, 0x28), enabled);
        assert!(out[CAPS_PARAMS_BYTES..].iter().all(|b| *b == 0));

        let mut empty = [0xeeu8; CAPS_PARAMS_BYTES];
        assert_eq!(encode_caps(profile, 0, 0, &mut empty), NvStatus::OK);
        assert!(empty.iter().all(|b| *b == 0));
    }
}
