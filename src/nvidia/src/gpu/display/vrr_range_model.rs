//! Pure sink-declared VRR range parser over raw EDID bytes.
//!
//! Clean-room `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free parser. It validates
//! the base EDID block + every declared extension block and extracts a sink-declared
//! variable-refresh range from:
//!
//! * CTA-861 HDMI Forum VSDB VRR_Min / VRR_Max (`D8 5D C4` OUI, version 1) — public
//!   CTA-861 / HDMI Forum block layout as used by the open nouveau `drm_edid.c`
//!   `drm_parse_hdmi_gaming_info` path (`db[9]` low 6 bits = VRR_Min, `db[9]` high 2
//!   bits + `db[10]` = VRR_Max);
//! * DisplayID 2.0 Adaptive-Sync data block (`0x2B`) refresh-range descriptors
//!   (`min_refresh_rate`, 10-bit `max_refresh_rate + 1`), layout pinned against the
//!   open-source `open-gpu-kernel-modules` `displayid20.h` / `nvt_displayid20.c`
//!   descriptors;
//! * DisplayID 2.0 Dynamic Video Timing Range Limits data block (`0x25`) only when
//!   its `seamless_dynamic_video_timing_change` bit is set, matching the open
//!   `nvt_util.c` DP Adaptive-Sync range-limits path;
//! * DisplayID 1.x Video Timing Range Limits data block (`block type 9`) vertical
//!   refresh min/max, matching the open `nvt_edidext_displayid.c` / `nvt_util.c` DP
//!   Adaptive-Sync range-limits convention.
//!
//! It does NOT claim G-SYNC/FreeSync/Adaptive-Sync *enablement* or any proprietary
//! surface: it only reports what the sink's EDID bytes declare. DPCD Adaptive-Sync
//! capability bits are not parsed here (raw EDID bytes only). The returned range is
//! converted to the existing `mpo_model::VrrRange` millihertz representation and
//! validated against its 540 Hz model-policy ceiling without clamping.
//!
//! Fail-closed rules: malformed/short EDID, bad checksums, malformed CTA/DisplayID
//! block bounds, unknown DisplayID versions/revisions, reserved-bit violations,
//! zero/inverted ranges, ranges above the policy ceiling, and conflicting range
//! declarations all return `Err`/no claim. Multi-source EDID declarations that agree
//! byte-for-byte are reported as `VrrRangeSource::MultipleAgreeing`; AMD/NVIDIA
//! vendor-specific VSDBs and the base monitor range-limits descriptor are
//! intentionally ignored (not VRR-specific declarations here; OPEN question for a
//! future clean-room spec-pinned slice).
//!
//! Evidence **[A]** static spec/open-header analysis; **[V]** offline synthetic-byte
//! tests only. No VM/hardware execution and no KMD wiring in this module.

use super::mpo_model::{MpoError, VrrRange};

pub const EDID_BLOCK_LEN: usize = 128;
pub const EDID_HEADER_MAGIC: [u8; 8] = [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00];
pub const CTA_EXTENSION_TAG: u8 = 0x02;
pub const DISPLAYID_EXTENSION_TAG: u8 = 0x70;
pub const HDMI_FORUM_VSDB_OUI: [u8; 3] = [0xd8, 0x5d, 0xc4];
pub const DISPLAYID20_BLOCK_RANGE_LIMITS: u8 = 0x25;
pub const DISPLAYID20_BLOCK_ADAPTIVE_SYNC: u8 = 0x2b;
pub const DISPLAYID1X_BLOCK_RANGE_LIMITS: u8 = 9;
pub const MAX_POLICY_REFRESH_HZ: u32 = 540;

/// Which sink declaration produced the range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VrrRangeSource {
    DisplayId20AdaptiveSync,
    DisplayId20RangeLimits,
    DisplayId1xRangeLimits,
    CtaHdmiForumVsdb,
    /// More than one declaration was present and all agreed on the same range.
    MultipleAgreeing,
}

/// Validated sink-declared VRR range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeclaredVrrRange {
    pub min_refresh_hz: u16,
    pub max_refresh_hz: u16,
    /// Existing millihertz model form; already policy-validated.
    pub range: VrrRange,
    pub source: VrrRangeSource,
}

impl DeclaredVrrRange {
    /// Validate an explicit flip duration against this sink-declared range via
    /// `mpo_model::VrrRange::validate_flip_duration_100ns`. Never enables VRR.
    pub fn validate_flip_duration_100ns(&self, duration_100ns: u64) -> Result<u32, MpoError> {
        self.range.validate_flip_duration_100ns(duration_100ns)
    }
}

/// Fail-closed parser error. Callers must treat any `Err` as "no range claimed".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VrrRangeError {
    ShortBuffer,
    BadBaseHeader,
    BadBaseVersion,
    BadChecksum { block: usize },
    ExtensionCountExceedsBuffer,
    BadCta { block: usize },
    BadCtaBlock { block: usize, offset: usize },
    UnsupportedCtaRevision { block: usize, revision: u8 },
    UnsupportedVendorBlockVersion { block: usize, version: u8 },
    BadDisplayId { block: usize },
    UnsupportedDisplayIdVersion { block: usize, version: u8 },
    UnsupportedDisplayIdRevision { block: usize },
    BadDisplayIdBlock { block: usize, offset: usize },
    InvalidRange,
    RangeExceedsPolicyCeiling,
    ConflictingVrrDeclarations,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Candidate {
    min_hz: u16,
    max_hz: u16,
    source: VrrRangeSource,
}

fn byte_at(buf: &[u8], off: usize) -> Option<u8> {
    buf.get(off).copied()
}

fn block_byte(block: &[u8], off: usize, block_index: usize) -> Result<u8, VrrRangeError> {
    byte_at(block, off).ok_or(VrrRangeError::BadDisplayIdBlock {
        block: block_index,
        offset: off,
    })
}

fn cta_byte(block: &[u8], off: usize, block_index: usize) -> Result<u8, VrrRangeError> {
    byte_at(block, off).ok_or(VrrRangeError::BadCtaBlock {
        block: block_index,
        offset: off,
    })
}

fn checksum_ok(block: &[u8]) -> bool {
    if block.len() < EDID_BLOCK_LEN {
        return false;
    }
    let mut sum: u32 = 0;
    let mut i = 0;
    while i < EDID_BLOCK_LEN {
        match byte_at(block, i) {
            Some(b) => sum = sum.wrapping_add(b as u32),
            None => return false,
        }
        i += 1;
    }
    (sum & 0xff) == 0
}

fn merge_candidate(acc: &mut Option<Candidate>, candidate: Candidate) -> Result<(), VrrRangeError> {
    match acc {
        None => {
            *acc = Some(candidate);
            Ok(())
        }
        Some(existing) => {
            if existing.min_hz != candidate.min_hz || existing.max_hz != candidate.max_hz {
                return Err(VrrRangeError::ConflictingVrrDeclarations);
            }
            if existing.source != candidate.source {
                existing.source = VrrRangeSource::MultipleAgreeing;
            }
            Ok(())
        }
    }
}

fn parse_cta_hf_vsdb(
    block: &[u8],
    block_index: usize,
    body_off: usize,
    body_len: usize,
    revision: u8,
    acc: &mut Option<Candidate>,
) -> Result<(), VrrRangeError> {
    if body_len < 7 {
        return Err(VrrRangeError::BadCtaBlock {
            block: block_index,
            offset: body_off,
        });
    }
    if revision < 3 {
        return Err(VrrRangeError::UnsupportedCtaRevision {
            block: block_index,
            revision,
        });
    }
    let version = cta_byte(block, body_off + 3, block_index)?;
    if version != 1 {
        return Err(VrrRangeError::UnsupportedVendorBlockVersion {
            block: block_index,
            version,
        });
    }
    if body_len < 9 {
        return Ok(());
    }
    // body[8] low 6 bits = VRR_Min, high 2 bits = VRR_Max[9:8].
    let vrr_min_byte = cta_byte(block, body_off + 8, block_index)?;
    let min_hz = u16::from(vrr_min_byte & 0x3f);
    if body_len < 10 {
        // Partial VRR fields: a nonzero declaration is malformed; all-zero is
        // simply a shorter HF-VSDB without a VRR range.
        if vrr_min_byte != 0 {
            return Err(VrrRangeError::BadCtaBlock {
                block: block_index,
                offset: body_off + 8,
            });
        }
        return Ok(());
    }
    let vrr_max_low = cta_byte(block, body_off + 9, block_index)?;
    let max_hz = (((vrr_min_byte & 0xc0) as u16) << 2) | u16::from(vrr_max_low);
    merge_candidate(
        acc,
        Candidate {
            min_hz,
            max_hz,
            source: VrrRangeSource::CtaHdmiForumVsdb,
        },
    )
}

fn parse_cta_extension(
    block: &[u8],
    block_index: usize,
    acc: &mut Option<Candidate>,
) -> Result<(), VrrRangeError> {
    let revision = block_byte(block, 1, block_index)?;
    let dtd_off = block_byte(block, 2, block_index)? as usize;
    if !(4..=127).contains(&dtd_off) {
        return Err(VrrRangeError::BadCta { block: block_index });
    }
    let mut off = 4usize;
    while off < dtd_off {
        let header = block_byte(block, off, block_index)?;
        let tag = (header >> 5) & 0x07;
        let len = (header & 0x1f) as usize;
        let body_off = match off.checked_add(1) {
            Some(v) => v,
            None => {
                return Err(VrrRangeError::BadCtaBlock {
                    block: block_index,
                    offset: off,
                })
            }
        };
        let body_end = match body_off.checked_add(len) {
            Some(v) => v,
            None => {
                return Err(VrrRangeError::BadCtaBlock {
                    block: block_index,
                    offset: off,
                })
            }
        };
        if body_end > dtd_off {
            return Err(VrrRangeError::BadCtaBlock {
                block: block_index,
                offset: off,
            });
        }
        if tag == 3 {
            if len < 3 {
                return Err(VrrRangeError::BadCtaBlock {
                    block: block_index,
                    offset: off,
                });
            }
            let o0 = cta_byte(block, body_off, block_index)?;
            let o1 = cta_byte(block, body_off + 1, block_index)?;
            let o2 = cta_byte(block, body_off + 2, block_index)?;
            if [o0, o1, o2] == HDMI_FORUM_VSDB_OUI {
                parse_cta_hf_vsdb(block, block_index, body_off, len, revision, acc)?;
            }
        }
        off = body_end;
    }
    Ok(())
}

fn parse_displayid20_range_limits(
    block: &[u8],
    block_index: usize,
    header_off: usize,
    payload_off: usize,
    data_bytes: usize,
    header_rev_byte: u8,
    acc: &mut Option<Candidate>,
) -> Result<(), VrrRangeError> {
    if data_bytes != 9 {
        return Err(VrrRangeError::BadDisplayIdBlock {
            block: block_index,
            offset: header_off,
        });
    }
    if header_rev_byte & 0xf8 != 0 {
        return Err(VrrRangeError::BadDisplayIdBlock {
            block: block_index,
            offset: header_off + 1,
        });
    }
    let revision = header_rev_byte & 0x07;
    if revision > 1 {
        return Err(VrrRangeError::UnsupportedDisplayIdRevision { block: block_index });
    }
    let p0 = block_byte(block, payload_off, block_index)?;
    let p1 = block_byte(block, payload_off + 1, block_index)?;
    let p2 = block_byte(block, payload_off + 2, block_index)?;
    let p3 = block_byte(block, payload_off + 3, block_index)?;
    let p4 = block_byte(block, payload_off + 4, block_index)?;
    let p5 = block_byte(block, payload_off + 5, block_index)?;
    let p6 = block_byte(block, payload_off + 6, block_index)?;
    let p7 = block_byte(block, payload_off + 7, block_index)?;
    let p8 = block_byte(block, payload_off + 8, block_index)?;
    let pclk_min_raw = u32::from(p0) | (u32::from(p1) << 8) | (u32::from(p2) << 16);
    let pclk_max_raw = u32::from(p3) | (u32::from(p4) << 8) | (u32::from(p5) << 16);
    // Open parser adds 1 to the encoded min/max pixel clocks before comparing.
    if pclk_min_raw.saturating_add(1) > pclk_max_raw.saturating_add(1) {
        return Err(VrrRangeError::BadDisplayIdBlock {
            block: block_index,
            offset: payload_off,
        });
    }
    if p8 & 0x7c != 0 {
        return Err(VrrRangeError::BadDisplayIdBlock {
            block: block_index,
            offset: payload_off + 8,
        });
    }
    let max_hz = if revision == 1 {
        (u16::from(p8 & 0x03) << 8) | u16::from(p7)
    } else {
        if p8 & 0x03 != 0 {
            return Err(VrrRangeError::BadDisplayIdBlock {
                block: block_index,
                offset: payload_off + 8,
            });
        }
        u16::from(p7)
    };
    let min_hz = u16::from(p6);
    if min_hz == 0 || max_hz == 0 || max_hz < min_hz {
        return Err(VrrRangeError::InvalidRange);
    }
    let seamless = (p8 & 0x80) != 0;
    if seamless {
        merge_candidate(
            acc,
            Candidate {
                min_hz,
                max_hz,
                source: VrrRangeSource::DisplayId20RangeLimits,
            },
        )?;
    }
    Ok(())
}

fn parse_displayid20_adaptive_sync(
    block: &[u8],
    block_index: usize,
    header_off: usize,
    payload_off: usize,
    data_bytes: usize,
    header_rev_byte: u8,
    acc: &mut Option<Candidate>,
) -> Result<(), VrrRangeError> {
    // Header byte 1 redefines bits 4..6 as payload_bytes_adaptive_sync_len and
    // reserves bits 3/7; only revision 0 + zero extension length + zero reserved
    // bits is a layout we can decode fail-closed.
    if header_rev_byte & 0x07 != 0 {
        return Err(VrrRangeError::UnsupportedDisplayIdRevision { block: block_index });
    }
    if header_rev_byte != 0 {
        return Err(VrrRangeError::BadDisplayIdBlock {
            block: block_index,
            offset: header_off + 1,
        });
    }
    if data_bytes < 6 || !data_bytes.is_multiple_of(6) {
        return Err(VrrRangeError::BadDisplayIdBlock {
            block: block_index,
            offset: header_off,
        });
    }
    let descriptor_count = data_bytes / 6;
    if descriptor_count == 0 || descriptor_count > 4 {
        return Err(VrrRangeError::BadDisplayIdBlock {
            block: block_index,
            offset: header_off,
        });
    }
    let mut d = 0usize;
    while d < descriptor_count {
        let off = match payload_off.checked_add(d * 6) {
            Some(v) => v,
            None => {
                return Err(VrrRangeError::BadDisplayIdBlock {
                    block: block_index,
                    offset: header_off,
                })
            }
        };
        let op_info = block_byte(block, off, block_index)?;
        let _max_single_frame_inc = block_byte(block, off + 1, block_index)?;
        let min_rr = block_byte(block, off + 2, block_index)?;
        let max_rr_low = block_byte(block, off + 3, block_index)?;
        let max_rr_high = block_byte(block, off + 4, block_index)?;
        let _max_single_frame_dec = block_byte(block, off + 5, block_index)?;
        if op_info & 0xc0 != 0 || max_rr_high & 0xfc != 0 {
            return Err(VrrRangeError::BadDisplayIdBlock {
                block: block_index,
                offset: off,
            });
        }
        let max_raw = (u16::from(max_rr_high & 0x03) << 8) | u16::from(max_rr_low);
        // Open parser encodes max refresh rate as stored raw value + 1.
        let max_hz = max_raw.saturating_add(1);
        let min_hz = u16::from(min_rr);
        if min_hz == 0 || max_hz == 0 || max_hz < min_hz {
            return Err(VrrRangeError::InvalidRange);
        }
        merge_candidate(
            acc,
            Candidate {
                min_hz,
                max_hz,
                source: VrrRangeSource::DisplayId20AdaptiveSync,
            },
        )?;
        d += 1;
    }
    Ok(())
}

fn parse_displayid20_data_blocks(
    block: &[u8],
    block_index: usize,
    acc: &mut Option<Candidate>,
) -> Result<(), VrrRangeError> {
    let section_bytes = block_byte(block, 2, block_index)? as usize;
    if section_bytes != 121 {
        return Err(VrrRangeError::BadDisplayId { block: block_index });
    }
    // DisplayID 2.0 section checksum byte is block[126] (bytes 1..=126 sum to 0);
    // the enclosing EDID block checksum at block[127] was already validated.
    let mut section_sum: u32 = 0;
    let mut i = 1usize;
    while i <= 126 {
        section_sum = section_sum.wrapping_add(u32::from(block_byte(block, i, block_index)?));
        i += 1;
    }
    if (section_sum & 0xff) != 0 {
        return Err(VrrRangeError::BadChecksum { block: block_index });
    }
    const DATA_START: usize = 5;
    let data_len = 121usize;
    let mut off = 0usize;
    while off < data_len {
        let abs = DATA_START + off;
        let block_type = block_byte(block, abs, block_index)?;
        if block_type == 0 {
            // Padding must be all zero to the end of the section.
            let mut k = off;
            while k < data_len {
                if block_byte(block, DATA_START + k, block_index)? != 0 {
                    return Err(VrrRangeError::BadDisplayIdBlock {
                        block: block_index,
                        offset: abs,
                    });
                }
                k += 1;
            }
            break;
        }
        let header_rev = block_byte(block, abs + 1, block_index)?;
        let data_bytes = block_byte(block, abs + 2, block_index)? as usize;
        let payload_off = match abs.checked_add(3) {
            Some(v) => v,
            None => {
                return Err(VrrRangeError::BadDisplayIdBlock {
                    block: block_index,
                    offset: abs,
                })
            }
        };
        let next_off = match off.checked_add(3).and_then(|v| v.checked_add(data_bytes)) {
            Some(v) => v,
            None => {
                return Err(VrrRangeError::BadDisplayIdBlock {
                    block: block_index,
                    offset: abs,
                })
            }
        };
        if next_off > data_len {
            return Err(VrrRangeError::BadDisplayIdBlock {
                block: block_index,
                offset: abs,
            });
        }
        match block_type {
            DISPLAYID20_BLOCK_RANGE_LIMITS => parse_displayid20_range_limits(
                block,
                block_index,
                abs,
                payload_off,
                data_bytes,
                header_rev,
                acc,
            )?,
            DISPLAYID20_BLOCK_ADAPTIVE_SYNC => parse_displayid20_adaptive_sync(
                block,
                block_index,
                abs,
                payload_off,
                data_bytes,
                header_rev,
                acc,
            )?,
            _ => {
                // Unknown / non-VRR blocks are skipped after bounds validation.
                // Reserved bits in generic headers are not interpreted.
            }
        }
        off = next_off;
    }
    Ok(())
}

fn parse_displayid1x_range_limits(
    block: &[u8],
    block_index: usize,
    header_off: usize,
    payload_off: usize,
    data_bytes: usize,
    acc: &mut Option<Candidate>,
) -> Result<(), VrrRangeError> {
    if data_bytes != 15 {
        return Err(VrrRangeError::BadDisplayIdBlock {
            block: block_index,
            offset: header_off,
        });
    }
    let p = |rel: usize| -> Result<u8, VrrRangeError> {
        block_byte(block, payload_off + rel, block_index)
    };
    let pclk_min = u32::from(p(0)?) | (u32::from(p(1)?) << 8) | (u32::from(p(2)?) << 16);
    let pclk_max = u32::from(p(3)?) | (u32::from(p(4)?) << 8) | (u32::from(p(5)?) << 16);
    let hfreq_min = p(6)?;
    let hfreq_max = p(7)?;
    let vfreq_min = p(10)?;
    let vfreq_max = p(11)?;
    let optns = p(14)?;
    if pclk_min > pclk_max || hfreq_min > hfreq_max {
        return Err(VrrRangeError::BadDisplayIdBlock {
            block: block_index,
            offset: payload_off,
        });
    }
    if optns & 0x0f != 0 {
        return Err(VrrRangeError::BadDisplayIdBlock {
            block: block_index,
            offset: payload_off + 14,
        });
    }
    if vfreq_min == 0 || vfreq_max == 0 || vfreq_max < vfreq_min {
        return Err(VrrRangeError::InvalidRange);
    }
    merge_candidate(
        acc,
        Candidate {
            min_hz: u16::from(vfreq_min),
            max_hz: u16::from(vfreq_max),
            source: VrrRangeSource::DisplayId1xRangeLimits,
        },
    )
}

fn parse_displayid1x_data_blocks(
    block: &[u8],
    block_index: usize,
    acc: &mut Option<Candidate>,
) -> Result<(), VrrRangeError> {
    let section_bytes = block_byte(block, 2, block_index)? as usize;
    if section_bytes > 122 {
        return Err(VrrRangeError::BadDisplayId { block: block_index });
    }
    const DATA_START: usize = 5;
    let mut off = 0usize;
    while off < section_bytes {
        let abs = DATA_START + off;
        let block_type = block_byte(block, abs, block_index)?;
        if block_type == 0 && !(off == 0 && block_byte(block, abs + 2, block_index)? > 0) {
            let mut k = off;
            while k < section_bytes {
                if block_byte(block, DATA_START + k, block_index)? != 0 {
                    return Err(VrrRangeError::BadDisplayIdBlock {
                        block: block_index,
                        offset: abs,
                    });
                }
                k += 1;
            }
            break;
        }
        let data_bytes = block_byte(block, abs + 2, block_index)? as usize;
        let payload_off = match abs.checked_add(3) {
            Some(v) => v,
            None => {
                return Err(VrrRangeError::BadDisplayIdBlock {
                    block: block_index,
                    offset: abs,
                })
            }
        };
        let next_off = match off.checked_add(3).and_then(|v| v.checked_add(data_bytes)) {
            Some(v) => v,
            None => {
                return Err(VrrRangeError::BadDisplayIdBlock {
                    block: block_index,
                    offset: abs,
                })
            }
        };
        if next_off > section_bytes {
            return Err(VrrRangeError::BadDisplayIdBlock {
                block: block_index,
                offset: abs,
            });
        }
        if block_type == DISPLAYID1X_BLOCK_RANGE_LIMITS {
            if block_byte(block, abs + 1, block_index)? != 0 {
                return Err(VrrRangeError::UnsupportedDisplayIdRevision { block: block_index });
            }
            parse_displayid1x_range_limits(block, block_index, abs, payload_off, data_bytes, acc)?;
        }
        off = next_off;
    }
    // Bytes after the declared section up to the block checksum are padding.
    let mut tail = DATA_START + section_bytes;
    while tail < 127 {
        if block_byte(block, tail, block_index)? != 0 {
            return Err(VrrRangeError::BadDisplayIdBlock {
                block: block_index,
                offset: tail,
            });
        }
        tail += 1;
    }
    Ok(())
}

fn parse_displayid_extension(
    block: &[u8],
    block_index: usize,
    acc: &mut Option<Candidate>,
) -> Result<(), VrrRangeError> {
    let version_byte = block_byte(block, 1, block_index)?;
    if version_byte == 0x20 {
        parse_displayid20_data_blocks(block, block_index, acc)
    } else if matches!(version_byte, 0x11..=0x13) {
        parse_displayid1x_data_blocks(block, block_index, acc)
    } else {
        Err(VrrRangeError::UnsupportedDisplayIdVersion {
            block: block_index,
            version: version_byte,
        })
    }
}

fn finish_candidate(candidate: Candidate) -> Result<DeclaredVrrRange, VrrRangeError> {
    if candidate.min_hz == 0 || candidate.max_hz == 0 || candidate.max_hz < candidate.min_hz {
        return Err(VrrRangeError::InvalidRange);
    }
    if u32::from(candidate.max_hz) > MAX_POLICY_REFRESH_HZ {
        return Err(VrrRangeError::RangeExceedsPolicyCeiling);
    }
    let range = VrrRange {
        min_refresh_millihz: u32::from(candidate.min_hz) * 1_000,
        max_refresh_millihz: u32::from(candidate.max_hz) * 1_000,
    };
    let range = range.validate().map_err(|_| VrrRangeError::InvalidRange)?;
    Ok(DeclaredVrrRange {
        min_refresh_hz: candidate.min_hz,
        max_refresh_hz: candidate.max_hz,
        range,
        source: candidate.source,
    })
}

/// Parse a raw EDID byte buffer (base block + declared extensions) and return the
/// sink-declared VRR range, or `Ok(None)` when the sink declares no supported
/// range. Any malformed EDID/block or conflicting declaration is `Err`.
pub fn parse_vrr_range(edid: &[u8]) -> Result<Option<DeclaredVrrRange>, VrrRangeError> {
    if edid.len() < EDID_BLOCK_LEN {
        return Err(VrrRangeError::ShortBuffer);
    }
    let base = match edid.get(..EDID_BLOCK_LEN) {
        Some(b) => b,
        None => return Err(VrrRangeError::ShortBuffer),
    };
    for (i, &want) in EDID_HEADER_MAGIC.iter().enumerate() {
        match byte_at(base, i) {
            Some(b) if b == want => {}
            _ => return Err(VrrRangeError::BadBaseHeader),
        }
    }
    if byte_at(base, 18) != Some(1) {
        return Err(VrrRangeError::BadBaseVersion);
    }
    if !checksum_ok(base) {
        return Err(VrrRangeError::BadChecksum { block: 0 });
    }
    let ext_count = byte_at(base, 126).ok_or(VrrRangeError::ShortBuffer)? as usize;
    let needed = match ext_count
        .checked_add(1)
        .and_then(|n| n.checked_mul(EDID_BLOCK_LEN))
    {
        Some(v) => v,
        None => return Err(VrrRangeError::ExtensionCountExceedsBuffer),
    };
    if edid.len() < needed {
        return Err(VrrRangeError::ExtensionCountExceedsBuffer);
    }
    let mut acc: Option<Candidate> = None;
    let mut i = 0usize;
    while i < ext_count {
        let off = match EDID_BLOCK_LEN.checked_mul(i + 1) {
            Some(v) => v,
            None => return Err(VrrRangeError::ExtensionCountExceedsBuffer),
        };
        let end = match off.checked_add(EDID_BLOCK_LEN) {
            Some(v) => v,
            None => return Err(VrrRangeError::ExtensionCountExceedsBuffer),
        };
        let block = match edid.get(off..end) {
            Some(b) => b,
            None => return Err(VrrRangeError::ExtensionCountExceedsBuffer),
        };
        let block_index = i + 1;
        if !checksum_ok(block) {
            return Err(VrrRangeError::BadChecksum { block: block_index });
        }
        let tag = byte_at(block, 0).ok_or(VrrRangeError::ShortBuffer)?;
        match tag {
            CTA_EXTENSION_TAG => parse_cta_extension(block, block_index, &mut acc)?,
            DISPLAYID_EXTENSION_TAG => parse_displayid_extension(block, block_index, &mut acc)?,
            _ => {}
        }
        i += 1;
    }
    match acc {
        Some(candidate) => Ok(Some(finish_candidate(candidate)?)),
        None => Ok(None),
    }
}

/// Store-side VRR parse: `Ok(Some(range))` -> `Some(range)`; `Ok(None)`,
/// multiple-source disagreement, or any malformed-EDID error -> `None`
/// (no claim). The kernel never merges sources itself; the landed parser is
/// the sole source of truth (EDID paths only pre-Phase B; DPCD offsets stay
/// unverified/deferred). Anti-stale: callers re-run this on every new EDID
/// generation and publish the whole `Option` at once.
pub fn parse_vrr_range_or_none(edid: &[u8]) -> Option<DeclaredVrrRange> {
    match parse_vrr_range(edid) {
        Ok(Some(range)) => Some(range),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::display::mpo_model::MpoError;

    fn fix_block_checksum(block: &mut [u8; 128]) {
        let mut sum: u32 = 0;
        let mut i = 0;
        while i < 127 {
            sum = sum.wrapping_add(block[i] as u32);
            i += 1;
        }
        block[127] = 0u8.wrapping_sub((sum & 0xff) as u8);
    }

    fn base_block(ext_count: u8) -> [u8; 128] {
        let mut b = [0u8; 128];
        b[0..8].copy_from_slice(&EDID_HEADER_MAGIC);
        b[8] = 0x04;
        b[9] = 0x43;
        b[18] = 1;
        b[19] = 4;
        b[20] = 0xa5;
        b[23] = 120;
        b[126] = ext_count;
        fix_block_checksum(&mut b);
        b
    }

    fn cta_with_hf_vsdb(revision: u8, body: &[u8]) -> [u8; 128] {
        let mut b = [0u8; 128];
        b[0] = CTA_EXTENSION_TAG;
        b[1] = revision;
        assert!(body.len() <= 30);
        let data_len = 1 + body.len();
        b[2] = (4 + data_len) as u8;
        b[4] = (3 << 5) | (body.len() as u8 & 0x1f);
        let mut i = 0;
        while i < body.len() {
            b[5 + i] = body[i];
            i += 1;
        }
        fix_block_checksum(&mut b);
        b
    }

    fn hf_body(min_hz: u8, max_hz: u16, len: usize) -> [u8; 10] {
        let mut body = [0u8; 10];
        body[0] = 0xd8;
        body[1] = 0x5d;
        body[2] = 0xc4;
        body[3] = 1; // HF-VSDB version
        body[4] = 0x40; // max TMDS char rate (arbitrary valid)
        body[5] = 0x80; // SCDC present
        body[6] = 0;
        body[7] = 0; // FAPA/ALLM/FVA/CNMVRR/CinemaVRR/Mdelta/QMS
        body[8] = (min_hz & 0x3f) | (((max_hz >> 8) & 0x03) as u8) << 6;
        body[9] = (max_hz & 0xff) as u8;
        let _ = len;
        body
    }

    fn displayid20_with_blocks(blocks: &[&[u8]]) -> [u8; 128] {
        let mut b = [0u8; 128];
        b[0] = DISPLAYID_EXTENSION_TAG;
        b[1] = 0x20;
        b[2] = 121;
        b[3] = 4; // desktop productivity use case
        b[4] = 0;
        let mut off = 0usize;
        for blk in blocks {
            assert!(off + blk.len() <= 121);
            let mut i = 0;
            while i < blk.len() {
                b[5 + off + i] = blk[i];
                i += 1;
            }
            off += blk.len();
        }
        // Section checksum at 126 over bytes 1..=126.
        let mut sum: u32 = 0;
        let mut i = 1usize;
        while i < 126 {
            sum = sum.wrapping_add(b[i] as u32);
            i += 1;
        }
        b[126] = 0u8.wrapping_sub((sum & 0xff) as u8);
        fix_block_checksum(&mut b);
        b
    }

    fn adaptive_sync_block(descriptors: &[(u8, u16)]) -> [u8; 3 + 24] {
        let mut b = [0u8; 27];
        b[0] = DISPLAYID20_BLOCK_ADAPTIVE_SYNC;
        b[1] = 0;
        b[2] = (descriptors.len() * 6) as u8;
        let mut d = 0usize;
        while d < descriptors.len() && d < 4 {
            let (min_hz, max_hz) = descriptors[d];
            let off = 3 + d * 6;
            b[off] = 0; // operation_range_info
            b[off + 1] = 0; // max_single_frame_inc
            b[off + 2] = min_hz;
            let max_raw = max_hz.saturating_sub(1);
            b[off + 3] = (max_raw & 0xff) as u8;
            b[off + 4] = ((max_raw >> 8) & 0x03) as u8;
            b[off + 5] = 0; // max_single_frame_dec
            d += 1;
        }
        b
    }

    fn range_limits20_block(rev: u8, min_hz: u8, max_hz: u16, seamless: bool) -> [u8; 3 + 9] {
        let mut b = [0u8; 12];
        b[0] = DISPLAYID20_BLOCK_RANGE_LIMITS;
        b[1] = rev & 0x07;
        b[2] = 9;
        b[3] = 0x00; // pclk_min raw low
        b[4] = 0x00;
        b[5] = 0x00;
        b[6] = 0x00; // pclk_max raw low
        b[7] = 0x40;
        b[8] = 0x01;
        b[9] = min_hz;
        b[10] = (max_hz & 0xff) as u8;
        b[11] = ((max_hz >> 8) & 0x03) as u8 | if seamless { 0x80 } else { 0 };
        b
    }

    fn displayid1x_with_range_limits(min_hz: u8, max_hz: u8) -> [u8; 128] {
        let mut b = [0u8; 128];
        b[0] = DISPLAYID_EXTENSION_TAG;
        b[1] = 0x13;
        // Block = type(1)+rev(1)+len(1)+15 payload = 18 bytes.
        b[2] = 18;
        b[3] = 1;
        b[4] = 0;
        b[5] = DISPLAYID1X_BLOCK_RANGE_LIMITS;
        b[6] = 0;
        b[7] = 15;
        // payload at 8..23
        b[8 + 10] = min_hz;
        b[8 + 11] = max_hz;
        fix_block_checksum(&mut b);
        b
    }

    fn blob(blocks: &[[u8; 128]]) -> [u8; 384] {
        assert!(blocks.len() <= 3);
        let mut out = [0u8; 384];
        let mut i = 0;
        while i < blocks.len() {
            out[i * 128..(i + 1) * 128].copy_from_slice(&blocks[i]);
            i += 1;
        }
        out
    }

    #[test]
    fn cta_hf_vsdb_parses_48_144_and_feeds_flip_validator() {
        let body = hf_body(48, 144, 10);
        let base = base_block(1);
        let cta = cta_with_hf_vsdb(3, &body[..10]);
        let full = blob(&[base, cta]);
        let r = parse_vrr_range(&full[..256]).unwrap().unwrap();
        assert_eq!(r.min_refresh_hz, 48);
        assert_eq!(r.max_refresh_hz, 144);
        assert_eq!(r.source, VrrRangeSource::CtaHdmiForumVsdb);
        assert_eq!(r.range.min_refresh_millihz, 48_000);
        assert_eq!(r.range.max_refresh_millihz, 144_000);
        // Existing model's legal 48..144 interval is 69444..=208334 (100-ns units).
        assert_eq!(r.validate_flip_duration_100ns(100_000), Ok(10_000));
        // Faster than 144 Hz -> refused.
        assert_eq!(
            r.validate_flip_duration_100ns(33_333),
            Err(MpoError::FlipDurationOutOfRange)
        );
    }

    #[test]
    fn wi4_parse_vrr_range_or_none_store_mapping_and_anti_stale() {
        let full = blob(&[base_block(1), cta_with_hf_vsdb(3, &hf_body(48, 144, 10))]);
        // Generation A: valid 48..144 Hz range stored, boundary clamp works.
        let range = parse_vrr_range_or_none(&full[..256]).expect("valid VRR range");
        assert_eq!(range.min_refresh_hz, 48);
        assert_eq!(range.max_refresh_hz, 144);
        assert_eq!(range.validate_flip_duration_100ns(100_000), Ok(10_000));
        assert_eq!(
            range.validate_flip_duration_100ns(33_333),
            Err(MpoError::FlipDurationOutOfRange)
        );
        // Any Err / Ok(None) maps to None (no claim), never a guessed range.
        let mut swapped = full;
        swapped[140] ^= 0x01; // corrupt extension checksum (new sink)
        assert!(parse_vrr_range(&swapped[..256]).is_err());
        assert_eq!(parse_vrr_range_or_none(&swapped[..256]), None);
        // A sink with no VRR declaration also clears the claim.
        let no_vrr = blob(&[base_block(0)]);
        assert_eq!(parse_vrr_range(&no_vrr[..128]), Ok(None));
        assert_eq!(parse_vrr_range_or_none(&no_vrr[..128]), None);
        // Disagreeing duplicate sources are Err in the parser -> None.
        let disagree = blob(&[
            base_block(2),
            cta_with_hf_vsdb(3, &hf_body(48, 144, 10)),
            cta_with_hf_vsdb(3, &hf_body(60, 120, 10)),
        ]);
        assert!(parse_vrr_range(&disagree[..384]).is_err());
        assert_eq!(parse_vrr_range_or_none(&disagree[..384]), None);
        // Store transition simulation: Some(old) cannot survive a new gen.
        let mut stored = parse_vrr_range_or_none(&full[..256]);
        assert!(stored.is_some());
        stored = parse_vrr_range_or_none(&swapped[..256]);
        assert!(stored.is_none());
        stored = parse_vrr_range_or_none(&no_vrr[..128]);
        assert!(stored.is_none());
    }

    #[test]
    fn cta_hf_vsdb_rejects_invalid_and_truncated_declarations() {
        // min > max.
        let body = hf_body(60, 48, 10);
        let base = base_block(1);
        let full = blob(&[base, cta_with_hf_vsdb(3, &body[..10])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::InvalidRange)
        );
        // max == 0.
        let body = hf_body(48, 0, 10);
        let full = blob(&[base, cta_with_hf_vsdb(3, &body[..10])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::InvalidRange)
        );
        // min == 0.
        let body = hf_body(0, 144, 10);
        let full = blob(&[base, cta_with_hf_vsdb(3, &body[..10])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::InvalidRange)
        );
        // 10-bit max above the 540 Hz policy ceiling.
        let body = hf_body(48, 1000, 10);
        let full = blob(&[base, cta_with_hf_vsdb(3, &body[..10])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::RangeExceedsPolicyCeiling)
        );
        // Partial VRR fields with nonzero min refuse.
        let mut body = hf_body(48, 144, 10);
        body[9] = 0;
        body[8] = 48;
        let full = blob(&[base, cta_with_hf_vsdb(3, &body[..9])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::BadCtaBlock {
                block: 1,
                offset: 13
            })
        );
        // Short HF-VSDB / old CTA revision / unknown version refuse.
        let full = blob(&[base, cta_with_hf_vsdb(3, &[0xd8, 0x5d, 0xc4, 1, 0, 0])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::BadCtaBlock {
                block: 1,
                offset: 5
            })
        );
        let body = hf_body(48, 144, 10);
        let full = blob(&[base, cta_with_hf_vsdb(2, &body[..10])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::UnsupportedCtaRevision {
                block: 1,
                revision: 2
            })
        );
        let mut body = hf_body(48, 144, 10);
        body[3] = 2;
        let full = blob(&[base, cta_with_hf_vsdb(3, &body[..10])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::UnsupportedVendorBlockVersion {
                block: 1,
                version: 2
            })
        );
        // HF-VSDB without VRR fields (body len 8/7/9) is a valid non-VRR block.
        let body = hf_body(48, 144, 10);
        for len in [7usize, 8, 9] {
            let mut short = body;
            if len == 9 {
                short[8] = 0;
            }
            let full = blob(&[base, cta_with_hf_vsdb(3, &short[..len])]);
            assert_eq!(parse_vrr_range(&full[..256]), Ok(None), "len {len}");
        }
    }

    #[test]
    fn displayid20_adaptive_sync_parses_and_rejects_ambiguity() {
        let base = base_block(1);
        let blk = adaptive_sync_block(&[(48, 144)]);
        let full = blob(&[base, displayid20_with_blocks(&[&blk[..9]])]);
        let r = parse_vrr_range(&full[..256]).unwrap().unwrap();
        assert_eq!((r.min_refresh_hz, r.max_refresh_hz), (48, 144));
        assert_eq!(r.source, VrrRangeSource::DisplayId20AdaptiveSync);

        // Second descriptor with a different range is ambiguous -> fail closed.
        let blk = adaptive_sync_block(&[(48, 144), (48, 120)]);
        let full = blob(&[base, displayid20_with_blocks(&[&blk[..15]])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::ConflictingVrrDeclarations)
        );
        // Identical descriptors are accepted.
        let blk = adaptive_sync_block(&[(48, 144), (48, 144)]);
        let full = blob(&[base, displayid20_with_blocks(&[&blk[..15]])]);
        assert_eq!(
            parse_vrr_range(&full[..256])
                .unwrap()
                .unwrap()
                .max_refresh_hz,
            144
        );
        // >540 Hz and >540 via 10-bit high bits refuse.
        let blk = adaptive_sync_block(&[(48, 600)]);
        let full = blob(&[base, displayid20_with_blocks(&[&blk[..9]])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::RangeExceedsPolicyCeiling)
        );
        let blk = adaptive_sync_block(&[(48, 1024)]);
        let full = blob(&[base, displayid20_with_blocks(&[&blk[..9]])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::RangeExceedsPolicyCeiling)
        );
        // min 0, inverted range.
        let blk = adaptive_sync_block(&[(0, 144)]);
        let full = blob(&[base, displayid20_with_blocks(&[&blk[..9]])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::InvalidRange)
        );
        let blk = adaptive_sync_block(&[(200, 144)]);
        let full = blob(&[base, displayid20_with_blocks(&[&blk[..9]])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::InvalidRange)
        );
        // Bad length / reserved bits / header extension bits refuse.
        let mut blk = adaptive_sync_block(&[(48, 144)]);
        blk[2] = 5;
        let full = blob(&[base, displayid20_with_blocks(&[&blk[..8]])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::BadDisplayIdBlock {
                block: 1,
                offset: 5
            })
        );
        let mut blk = adaptive_sync_block(&[(48, 144)]);
        blk[3] = 0x40; // reserved bit in operation_range_info
        let full = blob(&[base, displayid20_with_blocks(&[&blk[..9]])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::BadDisplayIdBlock {
                block: 1,
                offset: 8
            })
        );
        let mut blk = adaptive_sync_block(&[(48, 144)]);
        blk[1] = 0x10; // payload_bytes_adaptive_sync_len != 0
        let full = blob(&[base, displayid20_with_blocks(&[&blk[..9]])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::BadDisplayIdBlock {
                block: 1,
                offset: 6
            })
        );
        // Two identical sources across DisplayID2 and CTA agree.
        let body = hf_body(48, 144, 10);
        let full = blob(&[
            base_block(2),
            displayid20_with_blocks(&[&adaptive_sync_block(&[(48, 144)])[..9]]),
            cta_with_hf_vsdb(3, &body[..10]),
        ]);
        let r = parse_vrr_range(&full[..384]).unwrap().unwrap();
        assert_eq!(r.source, VrrRangeSource::MultipleAgreeing);
        // Conflicting sources across extensions refuse.
        let body = hf_body(48, 120, 10);
        let full = blob(&[
            base_block(2),
            displayid20_with_blocks(&[&adaptive_sync_block(&[(48, 144)])[..9]]),
            cta_with_hf_vsdb(3, &body[..10]),
        ]);
        assert_eq!(
            parse_vrr_range(&full[..384]),
            Err(VrrRangeError::ConflictingVrrDeclarations)
        );
    }

    #[test]
    fn displayid20_range_limits_and_1x_paths() {
        let base = base_block(1);
        // Seamless bit set -> range source; rev 1 uses 10-bit max (300).
        let blk = range_limits20_block(1, 48, 300, true);
        let full = blob(&[base, displayid20_with_blocks(&[&blk[..12]])]);
        let r = parse_vrr_range(&full[..256]).unwrap().unwrap();
        assert_eq!((r.min_refresh_hz, r.max_refresh_hz), (48, 300));
        assert_eq!(r.source, VrrRangeSource::DisplayId20RangeLimits);
        // Seamless bit clear -> generic range only, not a VRR declaration.
        let blk = range_limits20_block(1, 48, 300, false);
        let full = blob(&[base, displayid20_with_blocks(&[&blk[..12]])]);
        assert_eq!(parse_vrr_range(&full[..256]), Ok(None));
        // Rev 0 with high max bits set refuses; rev > 1 refuses.
        let blk = range_limits20_block(0, 48, 300, true);
        let full = blob(&[base, displayid20_with_blocks(&[&blk[..12]])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::BadDisplayIdBlock {
                block: 1,
                offset: 16
            })
        );
        let blk = range_limits20_block(2, 48, 144, true);
        let full = blob(&[base, displayid20_with_blocks(&[&blk[..12]])]);
        assert_eq!(
            parse_vrr_range(&full[..256]),
            Err(VrrRangeError::UnsupportedDisplayIdRevision { block: 1 })
        );
        // DisplayID 1.3 range limits block.
        let did1 = displayid1x_with_range_limits(48, 144);
        let full = blob(&[base, did1]);
        let r = parse_vrr_range(&full[..256]).unwrap().unwrap();
        assert_eq!((r.min_refresh_hz, r.max_refresh_hz), (48, 144));
        assert_eq!(r.source, VrrRangeSource::DisplayId1xRangeLimits);
        assert_eq!(r.range.validate().unwrap(), r.range);
        let mut did1_bad = did1;
        did1_bad[6] = 1;
        fix_block_checksum(&mut did1_bad);
        let full_bad1 = blob(&[base, did1_bad]);
        assert_eq!(
            parse_vrr_range(&full_bad1[..256]),
            Err(VrrRangeError::UnsupportedDisplayIdRevision { block: 1 })
        );
    }

    #[test]
    fn base_and_extension_fail_closed_and_adversarial_fuzz() {
        let cta = cta_with_hf_vsdb(3, &hf_body(48, 144, 10)[..10]);
        let base = base_block(1);
        let full = blob(&[base, cta]);
        // Short buffers at every length fail closed without panic.
        let mut len = 0usize;
        while len < 256 {
            assert!(parse_vrr_range(&full[..len]).is_err(), "len {len}");
            len += 1;
        }
        // Bad base magic / version / checksum / extension count.
        let mut bad = full;
        bad[1] = 0;
        assert_eq!(
            parse_vrr_range(&bad[..256]),
            Err(VrrRangeError::BadBaseHeader)
        );
        let mut bad_base = base_block(1);
        bad_base[18] = 2;
        fix_block_checksum(&mut bad_base);
        let full_bad_base = blob(&[bad_base, cta]);
        assert_eq!(
            parse_vrr_range(&full_bad_base[..256]),
            Err(VrrRangeError::BadBaseVersion)
        );
        let mut bad = full;
        bad[127] = bad[127].wrapping_add(1);
        assert_eq!(
            parse_vrr_range(&bad[0..256]),
            Err(VrrRangeError::BadChecksum { block: 0 })
        );
        // Declared 2 extensions, only 1 supplied.
        assert_eq!(
            parse_vrr_range(&blob(&[base_block(2), cta])[..256]),
            Err(VrrRangeError::ExtensionCountExceedsBuffer)
        );
        // Bad extension checksum.
        let mut bad = full;
        bad[128 + 10] = bad[128 + 10].wrapping_add(1);
        assert_eq!(
            parse_vrr_range(&bad[..256]),
            Err(VrrRangeError::BadChecksum { block: 1 })
        );
        // Unknown extension with valid checksum is skipped.
        let mut unknown = [0u8; 128];
        unknown[0] = 0x6d;
        unknown[1] = 1;
        fix_block_checksum(&mut unknown);
        let full_unknown = blob(&[base, unknown]);
        assert_eq!(parse_vrr_range(&full_unknown[..256]), Ok(None));
        // Unknown/unsupported DisplayID version refuses.
        let mut did = [0u8; 128];
        did[0] = DISPLAYID_EXTENSION_TAG;
        did[1] = 0x21;
        fix_block_checksum(&mut did);
        let full_did = blob(&[base, did]);
        assert_eq!(
            parse_vrr_range(&full_did[..256]),
            Err(VrrRangeError::UnsupportedDisplayIdVersion {
                block: 1,
                version: 0x21
            })
        );
        // Bad CTA dtd offset.
        let mut cta_bad = cta;
        cta_bad[2] = 3;
        fix_block_checksum(&mut cta_bad);
        let full_bad_cta = blob(&[base, cta_bad]);
        assert_eq!(
            parse_vrr_range(&full_bad_cta[..256]),
            Err(VrrRangeError::BadCta { block: 1 })
        );
        // DisplayID2 section checksum failure.
        let did20 = displayid20_with_blocks(&[&adaptive_sync_block(&[(48, 144)])[..9]]);
        let mut bad_did20 = did20;
        bad_did20[126] = bad_did20[126].wrapping_add(1);
        fix_block_checksum(&mut bad_did20);
        let full_bad20 = blob(&[base, bad_did20]);
        assert_eq!(
            parse_vrr_range(&full_bad20[..256]),
            Err(VrrRangeError::BadChecksum { block: 1 })
        );
        // Random-byte and single-byte-corruption sweeps never panic.
        let mut state: u64 = 0xED1D_0002;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let mut i = 0;
        while i < 500 {
            let mut buf = [0u8; 384];
            for b in buf.iter_mut() {
                *b = next() as u8;
            }
            let _ = parse_vrr_range(&buf);
            i += 1;
        }
        let mut idx = 0usize;
        while idx < 256 {
            let mut buf = full;
            buf[idx] ^= 1;
            let _ = parse_vrr_range(&buf[..256]);
            idx += 1;
        }
    }
}
