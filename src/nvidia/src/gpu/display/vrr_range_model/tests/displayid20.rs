//! DisplayID 2.0 and 1.x VRR declaration parsing pins.

use super::super::*;
use super::fixtures::*;

#[test]
fn displayid20_adaptive_sync_parses_single_range() {
    let base = base_block(1);
    let blk = adaptive_sync_block(&[(48, 144)]);
    let full = blob(&[base, displayid20_with_blocks(&[&blk[..9]])]);
    let r = parse_vrr_range(&full[..256]).unwrap().unwrap();
    assert_eq!((r.min_refresh_hz, r.max_refresh_hz), (48, 144));
    assert_eq!(r.source, VrrRangeSource::DisplayId20AdaptiveSync);
}

#[test]
fn displayid20_adaptive_sync_rejects_ambiguous_or_duplicate() {
    let base = base_block(1);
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
}

#[test]
fn displayid20_adaptive_sync_enforces_policy_ceiling_and_range() {
    let base = base_block(1);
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
}

#[test]
fn displayid20_adaptive_sync_rejects_bad_block_fields() {
    let base = base_block(1);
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
}

#[test]
fn displayid20_cross_extension_sources_agree_or_conflict() {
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
fn displayid20_range_limits_seamless_and_revision_checks() {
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
}

#[test]
fn displayid1x_range_limits_parse_and_revision_check() {
    let base = base_block(1);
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
