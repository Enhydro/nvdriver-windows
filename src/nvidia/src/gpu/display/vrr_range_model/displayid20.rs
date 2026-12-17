//! DisplayID 2.0 extension section checksum and data-block walker.
//!
//! **[A]** Section header/checksum layout pinned from open-source
//! `open-gpu-kernel-modules` `displayid20.h` and `nvt_edidext_displayid20.c`.

use super::common::{block_byte, Candidate};
use super::displayid20_adaptive::parse_displayid20_adaptive_sync;
use super::displayid20_range::parse_displayid20_range_limits;
use super::types::{
    VrrRangeError, DISPLAYID20_BLOCK_ADAPTIVE_SYNC, DISPLAYID20_BLOCK_RANGE_LIMITS,
};

pub(super) fn parse_displayid20_data_blocks(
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
