//! DisplayID 1.x data-block walker and Video Timing Range Limits block (type 9).
//!
//! **[A]** Layout pinned from open-source `open-gpu-kernel-modules`
//! `displayid.h` and `nvt_edidext_displayid.c::parseDisplayIdRangeLimits`.

use super::common::{block_byte, merge_candidate, Candidate};
use super::types::{VrrRangeError, VrrRangeSource, DISPLAYID1X_BLOCK_RANGE_LIMITS};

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

pub(super) fn parse_displayid1x_data_blocks(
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
