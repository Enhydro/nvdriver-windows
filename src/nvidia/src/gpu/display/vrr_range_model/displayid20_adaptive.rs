//! DisplayID 2.0 Adaptive-Sync data block (0x2B) range descriptors.
//!
//! **[A]** Descriptor layout pinned from open-source `open-gpu-kernel-modules`
//! `displayid20.h` and `nvt_displayid20.c::parseDisplayId20AdaptiveSync`.

use super::common::{block_byte, merge_candidate, Candidate};
use super::types::{VrrRangeError, VrrRangeSource};

pub(super) fn parse_displayid20_adaptive_sync(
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
