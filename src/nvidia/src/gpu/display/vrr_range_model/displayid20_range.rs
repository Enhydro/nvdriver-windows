//! DisplayID 2.0 Dynamic Video Timing Range Limits data block (0x25).
//!
//! **[A]** Field layout pinned from open-source `open-gpu-kernel-modules`
//! `displayid20.h` (`parseDisplayId20RangeLimit` in `nvt_displayid20.c`).

use super::common::{block_byte, merge_candidate, Candidate};
use super::types::{VrrRangeError, VrrRangeSource};

pub(super) fn parse_displayid20_range_limits(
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
