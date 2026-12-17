//! WI-4 store-side VRR range mapping and anti-stale pins.

use super::super::*;
use super::fixtures::*;

use crate::gpu::display::mpo_model::MpoError;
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
