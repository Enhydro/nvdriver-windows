//! Fail-closed validation of the clean-room `DscCaps` codec fields.
//!
//! `DscCaps` field meanings beyond the wire layout are UNVERIFIED; this
//! module only enforces nonzero well-formedness and an unambiguous single
//! caller-pinned format bit, never guessing chroma format or buffer sizes.

use nv_win_abi::rm_display_ctrl::DscCaps;

use super::DscInfeasibleReason;

/// Reject unsupported, incomplete, or ambiguous sink capabilities.
pub(super) fn validate_caps(
    caps: &DscCaps,
    required_format_bit: u32,
) -> Result<(), DscInfeasibleReason> {
    if !caps.supported {
        return Err(DscInfeasibleReason::UnsupportedBySink);
    }
    if has_zero_cap_field(caps) {
        return Err(DscInfeasibleReason::IncompleteCaps);
    }
    if caps.format_mask.count_ones() != 1 {
        return Err(DscInfeasibleReason::AmbiguousFormatMask);
    }
    if !is_single_bit(required_format_bit) || caps.format_mask != required_format_bit {
        return Err(DscInfeasibleReason::UnsupportedFormat);
    }
    Ok(())
}

fn has_zero_cap_field(caps: &DscCaps) -> bool {
    caps.format_mask == 0
        || caps.line_buf_kb == 0
        || caps.rate_buf_kb == 0
        || caps.bpp_precision == 0
        || caps.max_slices == 0
        || caps.line_buf_depth == 0
}

fn is_single_bit(value: u32) -> bool {
    value != 0 && value.count_ones() == 1
}
