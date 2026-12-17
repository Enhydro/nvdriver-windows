//! DisplayID extension version dispatch (2.0 data blocks vs 1.x range limits).

use super::common::{block_byte, Candidate};
use super::displayid1x::parse_displayid1x_data_blocks;
use super::displayid20::parse_displayid20_data_blocks;
use super::types::VrrRangeError;

pub(super) fn parse_displayid_extension(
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
