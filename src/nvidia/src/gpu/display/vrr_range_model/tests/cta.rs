//! CTA HDMI Forum VSDB VRR declaration parsing pins.

use super::super::*;
use super::fixtures::*;

use crate::gpu::display::mpo_model::MpoError;
#[test]
fn cta_hf_vsdb_parses_48_144_and_feeds_flip_validator() {
    let body = hf_body(48, 144, 10);
    let base = base_block(1);
    let cta = cta_with_hf_vsdb(3, &body[..10]);
    let full = blob(&[base, cta]);
    let r = parse_vrr_range(&full[..256]).unwrap().unwrap();
    assert_eq!(r.min_refresh_hz, 48);
    assert_eq!(r.max_refresh_hz, 144);
    assert_eq!(r.source, VrrRangeSource::CtaHdmiForumVsdb);
    assert_eq!(r.range.min_refresh_millihz, 48_000);
    assert_eq!(r.range.max_refresh_millihz, 144_000);
    // Existing model's legal 48..144 interval is 69444..=208334 (100-ns units).
    assert_eq!(r.validate_flip_duration_100ns(100_000), Ok(10_000));
    // Faster than 144 Hz -> refused.
    assert_eq!(
        r.validate_flip_duration_100ns(33_333),
        Err(MpoError::FlipDurationOutOfRange)
    );
}

#[test]
fn cta_hf_vsdb_rejects_invalid_ranges() {
    // min > max.
    // min > max.
    let body = hf_body(60, 48, 10);
    let base = base_block(1);
    let full = blob(&[base, cta_with_hf_vsdb(3, &body[..10])]);
    assert_eq!(
        parse_vrr_range(&full[..256]),
        Err(VrrRangeError::InvalidRange)
    );
    // max == 0.
    let body = hf_body(48, 0, 10);
    let full = blob(&[base, cta_with_hf_vsdb(3, &body[..10])]);
    assert_eq!(
        parse_vrr_range(&full[..256]),
        Err(VrrRangeError::InvalidRange)
    );
    // min == 0.
    let body = hf_body(0, 144, 10);
    let full = blob(&[base, cta_with_hf_vsdb(3, &body[..10])]);
    assert_eq!(
        parse_vrr_range(&full[..256]),
        Err(VrrRangeError::InvalidRange)
    );
    // 10-bit max above the 540 Hz policy ceiling.
    let body = hf_body(48, 1000, 10);
    let full = blob(&[base, cta_with_hf_vsdb(3, &body[..10])]);
    assert_eq!(
        parse_vrr_range(&full[..256]),
        Err(VrrRangeError::RangeExceedsPolicyCeiling)
    );
}

#[test]
fn cta_hf_vsdb_rejects_malformed_blocks() {
    let base = base_block(1);
    // Partial VRR fields with nonzero min refuse.
    let mut body = hf_body(48, 144, 10);
    body[9] = 0;
    body[8] = 48;
    let full = blob(&[base, cta_with_hf_vsdb(3, &body[..9])]);
    assert_eq!(
        parse_vrr_range(&full[..256]),
        Err(VrrRangeError::BadCtaBlock {
            block: 1,
            offset: 13
        })
    );
    // Short HF-VSDB / old CTA revision / unknown version refuse.
    let full = blob(&[base, cta_with_hf_vsdb(3, &[0xd8, 0x5d, 0xc4, 1, 0, 0])]);
    assert_eq!(
        parse_vrr_range(&full[..256]),
        Err(VrrRangeError::BadCtaBlock {
            block: 1,
            offset: 5
        })
    );
    let body = hf_body(48, 144, 10);
    let full = blob(&[base, cta_with_hf_vsdb(2, &body[..10])]);
    assert_eq!(
        parse_vrr_range(&full[..256]),
        Err(VrrRangeError::UnsupportedCtaRevision {
            block: 1,
            revision: 2
        })
    );
    let mut body = hf_body(48, 144, 10);
    body[3] = 2;
    let full = blob(&[base, cta_with_hf_vsdb(3, &body[..10])]);
    assert_eq!(
        parse_vrr_range(&full[..256]),
        Err(VrrRangeError::UnsupportedVendorBlockVersion {
            block: 1,
            version: 2
        })
    );
}

#[test]
fn cta_hf_vsdb_without_vrr_fields_is_valid_non_vrr() {
    let base = base_block(1);
    // HF-VSDB without VRR fields (body len 8/7/9) is a valid non-VRR block.
    let body = hf_body(48, 144, 10);
    for len in [7usize, 8, 9] {
        let mut short = body;
        if len == 9 {
            short[8] = 0;
        }
        let full = blob(&[base, cta_with_hf_vsdb(3, &short[..len])]);
        assert_eq!(parse_vrr_range(&full[..256]), Ok(None), "len {len}");
    }
}
