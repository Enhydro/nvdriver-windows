//! CTA-861 extension parser for the HDMI Forum VSDB VRR min/max fields.
//!
//! **[A]** Layout pinned from the open-source nouveau `drm_edid.c`
//! `drm_parse_hdmi_gaming_info` path and CTA-861 HDMI Forum VSDB OUI layout.

use super::common::{block_byte, byte_at, merge_candidate, Candidate};
use super::types::{VrrRangeError, VrrRangeSource, HDMI_FORUM_VSDB_OUI};

fn cta_byte(block: &[u8], off: usize, block_index: usize) -> Result<u8, VrrRangeError> {
    byte_at(block, off).ok_or(VrrRangeError::BadCtaBlock {
        block: block_index,
        offset: off,
    })
}

pub(super) fn parse_cta_hf_vsdb(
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

pub(super) fn parse_cta_extension(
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
