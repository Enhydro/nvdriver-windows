//! Multi-architecture NVLink 1.0–5.0 capabilities and `NV2080_CTRL_CMD_NVLINK_GET_NVLINK_CAPS`
//! (`0x20803001`, 48 bytes) encoder.
//!
//! Ported from `nvdriver/src/nvidia/src/gpu/nvlink.rs` (`#![no_std]`, `#![forbid(unsafe_code)]`).

use crate::gpu::chip_arch::ArchFamily;
use nv_win_abi::NvStatus;

pub const CAPS_PARAMS_BYTES: usize = 48;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
/// Wire version values are the sparse constants from
/// `ctrl2080nvlink.h:145-151` (1.0=1, 2.0=2, 2.2=4, 3.0=5, 3.1=6,
/// 4.0=7, 5.0=8); `encode_caps` writes these discriminants directly.
pub enum NvlinkVersion {
    None = 0,
    V1_0 = 1,
    V2_0 = 2,
    V2_2 = 4,
    V3_0 = 5,
    V3_1 = 6,
    V4_0 = 7,
    V5_0 = 8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvlinkProfile {
    pub version: NvlinkVersion,
    pub max_links: u8,
    pub caps_tbl: u32,
}

impl NvlinkProfile {
    /// Global caps word for `version` (byte 0 feature bits, byte 1
    /// power-state bits; `ctrl2080nvlink.h:123-136`).
    ///
    /// OPEN: whether VALID (byte 1, 0x10) belongs in this global
    /// word is contradicted by the open sources — header prose says
    /// per-link only (`ctrl2080nvlink.h:115-116`), while the open
    /// global-caps implementation sets VALID from `bNvlinkEnabled`
    /// (`common_nvlinkapi.c:233-238`). This keeps the implementation
    /// behavior pending resolution; tests mask VALID out of oracle
    /// expectations.
    pub const fn caps_tbl_for_version(version: NvlinkVersion, enabled: bool) -> u32 {
        let mut lo: u32 = match version {
            NvlinkVersion::None => return 0,
            NvlinkVersion::V1_0 => 0x0f,
            _ => 0x1f,
        };
        // Power-state byte from the open global-caps switch
        // (common_nvlinkapi.c: 5.0 L0+L1+L2 :156-158, 4.0 L0+L1
        // :169-170, 3.1 :181-182 / 3.0 :193-194 / 2.2 :205-206
        // L0+L2, 2.0 :217 / default :228 L0).
        let mut hi: u32 = match version {
            NvlinkVersion::None => 0,
            NvlinkVersion::V1_0 | NvlinkVersion::V2_0 => 0x01,
            NvlinkVersion::V2_2 | NvlinkVersion::V3_0 | NvlinkVersion::V3_1 => 0x05,
            NvlinkVersion::V4_0 => 0x03,
            NvlinkVersion::V5_0 => 0x07,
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
#[path = "nvlink/tests.rs"]
mod tests;
