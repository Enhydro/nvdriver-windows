//! Shared byte/checksum helpers and candidate-range merge logic for `vrr_range_model`.

use super::super::mpo_model::VrrRange;
use super::types::{
    DeclaredVrrRange, VrrRangeError, VrrRangeSource, EDID_BLOCK_LEN, MAX_POLICY_REFRESH_HZ,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Candidate {
    pub(super) min_hz: u16,
    pub(super) max_hz: u16,
    pub(super) source: VrrRangeSource,
}

pub(super) fn byte_at(buf: &[u8], off: usize) -> Option<u8> {
    buf.get(off).copied()
}

pub(super) fn block_byte(
    block: &[u8],
    off: usize,
    block_index: usize,
) -> Result<u8, VrrRangeError> {
    byte_at(block, off).ok_or(VrrRangeError::BadDisplayIdBlock {
        block: block_index,
        offset: off,
    })
}

pub(super) fn checksum_ok(block: &[u8]) -> bool {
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

pub(super) fn merge_candidate(
    acc: &mut Option<Candidate>,
    candidate: Candidate,
) -> Result<(), VrrRangeError> {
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

pub(super) fn finish_candidate(candidate: Candidate) -> Result<DeclaredVrrRange, VrrRangeError> {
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
