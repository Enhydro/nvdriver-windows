//! Offline `[V]` unit tests for `vrr_range_model`.
//!
//! Hand-built EDID/CTA/DisplayID byte vectors and adversarial random/truncation
//! sweeps; no hardware, VM, or register access.

use super::*;
use crate::gpu::display::mpo_model::MpoError;

fn fix_block_checksum(block: &mut [u8; 128]) {
    let mut sum: u32 = 0;
    let mut i = 0;
    while i < 127 {
        sum = sum.wrapping_add(block[i] as u32);
        i += 1;
    }
    block[127] = 0u8.wrapping_sub((sum & 0xff) as u8);
}

fn base_block(ext_count: u8) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0..8].copy_from_slice(&EDID_HEADER_MAGIC);
    b[8] = 0x04;
    b[9] = 0x43;
    b[18] = 1;
    b[19] = 4;
    b[20] = 0xa5;
    b[23] = 120;
    b[126] = ext_count;
    fix_block_checksum(&mut b);
    b
}

fn cta_with_hf_vsdb(revision: u8, body: &[u8]) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0] = CTA_EXTENSION_TAG;
    b[1] = revision;
    assert!(body.len() <= 30);
    let data_len = 1 + body.len();
    b[2] = (4 + data_len) as u8;
    b[4] = (3 << 5) | (body.len() as u8 & 0x1f);
    let mut i = 0;
    while i < body.len() {
        b[5 + i] = body[i];
        i += 1;
    }
    fix_block_checksum(&mut b);
    b
}

fn hf_body(min_hz: u8, max_hz: u16, len: usize) -> [u8; 10] {
    let mut body = [0u8; 10];
    body[0] = 0xd8;
    body[1] = 0x5d;
    body[2] = 0xc4;
    body[3] = 1; // HF-VSDB version
    body[4] = 0x40; // max TMDS char rate (arbitrary valid)
    body[5] = 0x80; // SCDC present
    body[6] = 0;
    body[7] = 0; // FAPA/ALLM/FVA/CNMVRR/CinemaVRR/Mdelta/QMS
    body[8] = (min_hz & 0x3f) | (((max_hz >> 8) & 0x03) as u8) << 6;
    body[9] = (max_hz & 0xff) as u8;
    let _ = len;
    body
}

fn displayid20_with_blocks(blocks: &[&[u8]]) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0] = DISPLAYID_EXTENSION_TAG;
    b[1] = 0x20;
    b[2] = 121;
    b[3] = 4; // desktop productivity use case
    b[4] = 0;
    let mut off = 0usize;
    for blk in blocks {
        assert!(off + blk.len() <= 121);
        let mut i = 0;
        while i < blk.len() {
            b[5 + off + i] = blk[i];
            i += 1;
        }
        off += blk.len();
    }
    // Section checksum at 126 over bytes 1..=126.
    let mut sum: u32 = 0;
    let mut i = 1usize;
    while i < 126 {
        sum = sum.wrapping_add(b[i] as u32);
        i += 1;
    }
    b[126] = 0u8.wrapping_sub((sum & 0xff) as u8);
    fix_block_checksum(&mut b);
    b
}

fn adaptive_sync_block(descriptors: &[(u8, u16)]) -> [u8; 3 + 24] {
    let mut b = [0u8; 27];
    b[0] = DISPLAYID20_BLOCK_ADAPTIVE_SYNC;
    b[1] = 0;
    b[2] = (descriptors.len() * 6) as u8;
    let mut d = 0usize;
    while d < descriptors.len() && d < 4 {
        let (min_hz, max_hz) = descriptors[d];
        let off = 3 + d * 6;
        b[off] = 0; // operation_range_info
        b[off + 1] = 0; // max_single_frame_inc
        b[off + 2] = min_hz;
        let max_raw = max_hz.saturating_sub(1);
        b[off + 3] = (max_raw & 0xff) as u8;
        b[off + 4] = ((max_raw >> 8) & 0x03) as u8;
        b[off + 5] = 0; // max_single_frame_dec
        d += 1;
    }
    b
}

fn range_limits20_block(rev: u8, min_hz: u8, max_hz: u16, seamless: bool) -> [u8; 3 + 9] {
    let mut b = [0u8; 12];
    b[0] = DISPLAYID20_BLOCK_RANGE_LIMITS;
    b[1] = rev & 0x07;
    b[2] = 9;
    b[3] = 0x00; // pclk_min raw low
    b[4] = 0x00;
    b[5] = 0x00;
    b[6] = 0x00; // pclk_max raw low
    b[7] = 0x40;
    b[8] = 0x01;
    b[9] = min_hz;
    b[10] = (max_hz & 0xff) as u8;
    b[11] = ((max_hz >> 8) & 0x03) as u8 | if seamless { 0x80 } else { 0 };
    b
}

fn displayid1x_with_range_limits(min_hz: u8, max_hz: u8) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0] = DISPLAYID_EXTENSION_TAG;
    b[1] = 0x13;
    // Block = type(1)+rev(1)+len(1)+15 payload = 18 bytes.
    b[2] = 18;
    b[3] = 1;
    b[4] = 0;
    b[5] = DISPLAYID1X_BLOCK_RANGE_LIMITS;
    b[6] = 0;
    b[7] = 15;
    // payload at 8..23
    b[8 + 10] = min_hz;
    b[8 + 11] = max_hz;
    fix_block_checksum(&mut b);
    b
}

fn blob(blocks: &[[u8; 128]]) -> [u8; 384] {
    assert!(blocks.len() <= 3);
    let mut out = [0u8; 384];
    let mut i = 0;
    while i < blocks.len() {
        out[i * 128..(i + 1) * 128].copy_from_slice(&blocks[i]);
        i += 1;
    }
    out
}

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
fn cta_hf_vsdb_rejects_invalid_and_truncated_declarations() {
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

#[test]
fn displayid20_adaptive_sync_parses_and_rejects_ambiguity() {
    let base = base_block(1);
    let blk = adaptive_sync_block(&[(48, 144)]);
    let full = blob(&[base, displayid20_with_blocks(&[&blk[..9]])]);
    let r = parse_vrr_range(&full[..256]).unwrap().unwrap();
    assert_eq!((r.min_refresh_hz, r.max_refresh_hz), (48, 144));
    assert_eq!(r.source, VrrRangeSource::DisplayId20AdaptiveSync);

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
fn displayid20_range_limits_and_1x_paths() {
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

#[test]
fn base_and_extension_fail_closed_and_adversarial_fuzz() {
    let cta = cta_with_hf_vsdb(3, &hf_body(48, 144, 10)[..10]);
    let base = base_block(1);
    let full = blob(&[base, cta]);
    // Short buffers at every length fail closed without panic.
    let mut len = 0usize;
    while len < 256 {
        assert!(parse_vrr_range(&full[..len]).is_err(), "len {len}");
        len += 1;
    }
    // Bad base magic / version / checksum / extension count.
    let mut bad = full;
    bad[1] = 0;
    assert_eq!(
        parse_vrr_range(&bad[..256]),
        Err(VrrRangeError::BadBaseHeader)
    );
    let mut bad_base = base_block(1);
    bad_base[18] = 2;
    fix_block_checksum(&mut bad_base);
    let full_bad_base = blob(&[bad_base, cta]);
    assert_eq!(
        parse_vrr_range(&full_bad_base[..256]),
        Err(VrrRangeError::BadBaseVersion)
    );
    let mut bad = full;
    bad[127] = bad[127].wrapping_add(1);
    assert_eq!(
        parse_vrr_range(&bad[0..256]),
        Err(VrrRangeError::BadChecksum { block: 0 })
    );
    // Declared 2 extensions, only 1 supplied.
    assert_eq!(
        parse_vrr_range(&blob(&[base_block(2), cta])[..256]),
        Err(VrrRangeError::ExtensionCountExceedsBuffer)
    );
    // Bad extension checksum.
    let mut bad = full;
    bad[128 + 10] = bad[128 + 10].wrapping_add(1);
    assert_eq!(
        parse_vrr_range(&bad[..256]),
        Err(VrrRangeError::BadChecksum { block: 1 })
    );
    // Unknown extension with valid checksum is skipped.
    let mut unknown = [0u8; 128];
    unknown[0] = 0x6d;
    unknown[1] = 1;
    fix_block_checksum(&mut unknown);
    let full_unknown = blob(&[base, unknown]);
    assert_eq!(parse_vrr_range(&full_unknown[..256]), Ok(None));
    // Unknown/unsupported DisplayID version refuses.
    let mut did = [0u8; 128];
    did[0] = DISPLAYID_EXTENSION_TAG;
    did[1] = 0x21;
    fix_block_checksum(&mut did);
    let full_did = blob(&[base, did]);
    assert_eq!(
        parse_vrr_range(&full_did[..256]),
        Err(VrrRangeError::UnsupportedDisplayIdVersion {
            block: 1,
            version: 0x21
        })
    );
    // Bad CTA dtd offset.
    let mut cta_bad = cta;
    cta_bad[2] = 3;
    fix_block_checksum(&mut cta_bad);
    let full_bad_cta = blob(&[base, cta_bad]);
    assert_eq!(
        parse_vrr_range(&full_bad_cta[..256]),
        Err(VrrRangeError::BadCta { block: 1 })
    );
    // DisplayID2 section checksum failure.
    let did20 = displayid20_with_blocks(&[&adaptive_sync_block(&[(48, 144)])[..9]]);
    let mut bad_did20 = did20;
    bad_did20[126] = bad_did20[126].wrapping_add(1);
    fix_block_checksum(&mut bad_did20);
    let full_bad20 = blob(&[base, bad_did20]);
    assert_eq!(
        parse_vrr_range(&full_bad20[..256]),
        Err(VrrRangeError::BadChecksum { block: 1 })
    );
    // Random-byte and single-byte-corruption sweeps never panic.
    let mut state: u64 = 0xED1D_0002;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut i = 0;
    while i < 500 {
        let mut buf = [0u8; 384];
        for b in buf.iter_mut() {
            *b = next() as u8;
        }
        let _ = parse_vrr_range(&buf);
        i += 1;
    }
    let mut idx = 0usize;
    while idx < 256 {
        let mut buf = full;
        buf[idx] ^= 1;
        let _ = parse_vrr_range(&buf[..256]);
        idx += 1;
    }
}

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
