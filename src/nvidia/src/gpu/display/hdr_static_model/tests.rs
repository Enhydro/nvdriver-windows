//! Tests for `hdr_static_model` (`[A]` hand-built CTA-861 vectors and
//! seeded/truncated hostile inputs; `[V]` offline only, no VM/HW).

extern crate std;

use super::*;
use crate::gpu::display::edid::EDID_HEADER_MAGIC;
use std::vec::Vec;

fn fix_checksum(block: &mut [u8]) {
    let mut sum: u32 = 0;
    let mut i = 0;
    while i < 127 {
        sum = sum.wrapping_add(block[i] as u32);
        i += 1;
    }
    block[127] = (256 - (sum & 0xff)) as u8;
}

fn base_edid(ext_count: u8) -> [u8; EDID_BLOCK_LEN] {
    let mut b = [0u8; EDID_BLOCK_LEN];
    b[0..8].copy_from_slice(&EDID_HEADER_MAGIC);
    b[8] = 0x04;
    b[9] = 0x43;
    b[18] = 1;
    b[19] = 4;
    b[20] = 0xa5;
    b[126] = ext_count;
    fix_checksum(&mut b);
    b
}

fn cta_block(blocks: &[&[u8]]) -> [u8; EDID_BLOCK_LEN] {
    let mut b = [0u8; EDID_BLOCK_LEN];
    b[0] = CTA_TAG;
    b[1] = 3;
    let mut off = 4usize;
    for body in blocks {
        let len = body.len();
        assert!(len <= 31);
        b[off] = (CTA_DATA_BLOCK_TAG_EXTENDED << 5) | (len as u8);
        b[off + 1..off + 1 + len].copy_from_slice(body);
        off += 1 + len;
    }
    b[2] = off as u8;
    fix_checksum(&mut b);
    b
}

fn concatenate(block0: &[u8; 128], exts: &[[u8; 128]]) -> Vec<u8> {
    let mut out = Vec::with_capacity(128 * (1 + exts.len()));
    out.extend_from_slice(block0);
    for ext in exts {
        out.extend_from_slice(ext);
    }
    out
}

const HDR_FULL: [u8; 6] = [0x06, 0x0d, 0x01, 0x65, 0x50, 0x20];
const COLORIMETRY_BT2020: [u8; 3] = [0x05, 0x80, 0x00];

#[test]
fn wi3_hdr10_output_allowed_and_store_anti_stale_mapping() {
    use crate::gpu::display::advanced_color_model::BitsPerColor;
    let hdr10_edid = concatenate(
        &base_edid(1),
        &[cta_block(&[&HDR_FULL, &COLORIMETRY_BT2020])],
    );
    let info = decode_edid_hdr_info_or_none(&hdr10_edid);
    assert!(info.supports_hdr10_static() && info.supports_bt2020());
    assert!(decode_edid_hdr_info(&hdr10_edid).is_ok());
    assert!(hdr10_output_allowed(&info, BitsPerColor::Bpc10));
    assert!(hdr10_output_allowed(&info, BitsPerColor::Bpc12));
    assert!(!hdr10_output_allowed(&info, BitsPerColor::Bpc8));
    assert!(hdr10_output_allowed(&info, BitsPerColor::Bpc10));
    // Dropping BT.2020 conjunct refuses (colorimetry-only CTA).
    let pq_only = concatenate(&base_edid(1), &[cta_block(&[&HDR_FULL])]);
    let pq_info = decode_edid_hdr_info_or_none(&pq_only);
    assert!(pq_info.supports_hdr10_static());
    assert!(!pq_info.supports_bt2020());
    assert!(!hdr10_output_allowed(&pq_info, BitsPerColor::Bpc10));
    // HLG-only sink (no PQ/SM1) refuses and claims no HDR10.
    let hlg = concatenate(
        &base_edid(1),
        &[cta_block(&[&[0x06, 0x09, 0x01], &COLORIMETRY_BT2020])],
    );
    let hlg_info = decode_edid_hdr_info_or_none(&hlg);
    assert!(!hlg_info.supports_hdr10_static());
    assert!(!hdr10_output_allowed(&hlg_info, BitsPerColor::Bpc10));
    // Reserved bits / duplicate HDR block map to NONE, never a partial info.
    let reserved = concatenate(
        &base_edid(1),
        &[cta_block(&[&[0x06, 0x10, 0x01], &COLORIMETRY_BT2020])],
    );
    assert!(decode_edid_hdr_info(&reserved).is_err());
    assert_eq!(decode_edid_hdr_info_or_none(&reserved), SinkHdrInfo::NONE);
    let duplicate = concatenate(
        &base_edid(1),
        &[cta_block(&[&HDR_FULL, &COLORIMETRY_BT2020, &HDR_FULL])],
    );
    assert!(decode_edid_hdr_info(&duplicate).is_err());
    assert_eq!(decode_edid_hdr_info_or_none(&duplicate), SinkHdrInfo::NONE);
    // Anti-stale across EDID generations: NONE -> info -> NONE.
    let mut stored = SinkHdrInfo::NONE;
    assert!(!hdr10_output_allowed(&stored, BitsPerColor::Bpc10));
    stored = decode_edid_hdr_info_or_none(&hdr10_edid);
    assert!(hdr10_output_allowed(&stored, BitsPerColor::Bpc10));
    let mut swapped = hdr10_edid.clone();
    swapped[200] ^= 0x01; // corrupt extension checksum of the new sink
    assert!(decode_edid_hdr_info(&swapped).is_err());
    stored = decode_edid_hdr_info_or_none(&swapped);
    assert_eq!(stored, SinkHdrInfo::NONE);
    assert!(!hdr10_output_allowed(&stored, BitsPerColor::Bpc10));
}

#[test]
fn decodes_hdr_static_block_lengths_and_fields() {
    // [A] len 3 = ext tag + EOTF + SM, no luminance bytes.
    let h = decode_hdr_static_metadata_block(&HDR_FULL[..3]).unwrap();
    assert_eq!(
        h,
        HdrStaticInfo {
            eotf_traditional_sdr: true,
            eotf_traditional_hdr: false,
            eotf_pq: true,
            eotf_hlg: true,
            static_metadata_type1: true,
            desired_content_max_luminance: None,
            desired_content_max_frame_average_luminance: None,
            desired_content_min_luminance: None,
        }
    );
    assert!(h.supports_pq());
    assert!(h.supports_hdr10_static());

    // len 4 adds max luminance only.
    let h4 = decode_hdr_static_metadata_block(&HDR_FULL[..4]).unwrap();
    assert_eq!(h4.desired_content_max_luminance, Some(0x65));
    assert_eq!(h4.desired_content_max_frame_average_luminance, None);
    assert_eq!(h4.desired_content_min_luminance, None);

    // len 5 adds max frame-average.
    let h5 = decode_hdr_static_metadata_block(&HDR_FULL[..5]).unwrap();
    assert_eq!(h5.desired_content_max_luminance, Some(0x65));
    assert_eq!(h5.desired_content_max_frame_average_luminance, Some(0x50));
    assert_eq!(h5.desired_content_min_luminance, None);

    // len 6 adds min luminance code.
    let h6 = decode_hdr_static_metadata_block(&HDR_FULL).unwrap();
    assert_eq!(h6.desired_content_min_luminance, Some(0x20));

    // Zero codes mean "not indicated", never partial luminance.
    let zeros = decode_hdr_static_metadata_block(&[0x06, 0x04, 0x01, 0, 0, 0]).unwrap();
    assert_eq!(zeros.desired_content_max_luminance, None);
    assert_eq!(zeros.desired_content_max_frame_average_luminance, None);
    assert_eq!(zeros.desired_content_min_luminance, None);

    // HLG flag decodes, but HDR10-static requires PQ + SM1.
    let hlg = decode_hdr_static_metadata_block(&[0x06, 0x09, 0x01]).unwrap();
    assert!(hlg.eotf_hlg);
    assert!(!hlg.eotf_pq);
    assert!(!hlg.supports_hdr10_static());
    assert!(!HdrStaticInfo::NONE.supports_pq());
    assert!(!HdrStaticInfo::NONE.supports_hdr10_static());
}

#[test]
fn rejects_malformed_overlong_and_reserved_hdr_blocks() {
    assert_eq!(
        decode_hdr_static_metadata_block(&[]),
        Err(HdrStaticError::ShortBuffer { offset: 0 })
    );
    assert_eq!(
        decode_hdr_static_metadata_block(&[0x05, 0x01, 0x01]),
        Err(HdrStaticError::BadExtendedTag { offset: 0 })
    );
    assert_eq!(
        decode_hdr_static_metadata_block(&HDR_FULL[..1]),
        Err(HdrStaticError::BadLength { offset: 0, len: 1 })
    );
    assert_eq!(
        decode_hdr_static_metadata_block(&HDR_FULL[..2]),
        Err(HdrStaticError::BadLength { offset: 0, len: 2 })
    );
    // Overlong tag (7 body bytes) must fail closed, not parse a prefix.
    let mut overlong = [0u8; 7];
    overlong[..6].copy_from_slice(&HDR_FULL);
    overlong[6] = 0;
    assert_eq!(
        decode_hdr_static_metadata_block(&overlong),
        Err(HdrStaticError::BadLength { offset: 0, len: 7 })
    );
    // Reserved EOTF bits (ET_4/ET_5 and F36/F37).
    assert_eq!(
        decode_hdr_static_metadata_block(&[0x06, 0x10, 0x01]),
        Err(HdrStaticError::ReservedBitsSet { offset: 1 })
    );
    assert_eq!(
        decode_hdr_static_metadata_block(&[0x06, 0x80, 0x01]),
        Err(HdrStaticError::ReservedBitsSet { offset: 1 })
    );
    // Reserved SM bits.
    assert_eq!(
        decode_hdr_static_metadata_block(&[0x06, 0x04, 0x02]),
        Err(HdrStaticError::ReservedBitsSet { offset: 2 })
    );
    // Nonzero min code without a max luminance code is inconsistent.
    assert_eq!(
        decode_hdr_static_metadata_block(&[0x06, 0x04, 0x01, 0x00, 0x00, 0x10]),
        Err(HdrStaticError::InconsistentLuminance)
    );
    // Frame-average luminance above peak luminance is inconsistent.
    assert_eq!(
        decode_hdr_static_metadata_block(&[0x06, 0x04, 0x01, 0x10, 0x20, 0x00]),
        Err(HdrStaticError::InconsistentLuminance)
    );
}

#[test]
fn decodes_colorimetry_block_flags_and_fails_closed() {
    let c = decode_colorimetry_block(&[0x05, 0xff, 0x4f]).unwrap();
    assert!(c.xvycc601);
    assert!(c.xvycc709);
    assert!(c.sycc601);
    assert!(c.opycc601);
    assert!(c.oprgb);
    assert!(c.bt2020_cycc);
    assert!(c.bt2020_ycc);
    assert!(c.bt2020_rgb);
    assert_eq!(c.metadata_profile_flags, 0x0f);
    assert_eq!(c.revision_specific_flags, 0x01);
    assert_eq!(c.raw_byte4, 0x4f);
    assert!(c.supports_bt2020());
    assert!(!ColorimetryInfo::NONE.supports_bt2020());

    let rgb_only = decode_colorimetry_block(&[0x05, 0x80, 0x00]).unwrap();
    assert!(rgb_only.bt2020_rgb);
    assert!(!rgb_only.bt2020_ycc);
    assert!(!rgb_only.bt2020_cycc);

    assert_eq!(
        decode_colorimetry_block(&[]),
        Err(HdrStaticError::ShortBuffer { offset: 0 })
    );
    assert_eq!(
        decode_colorimetry_block(&[0x06, 0x80, 0x00]),
        Err(HdrStaticError::BadExtendedTag { offset: 0 })
    );
    assert_eq!(
        decode_colorimetry_block(&[0x05, 0x80]),
        Err(HdrStaticError::BadLength { offset: 0, len: 2 })
    );
    assert_eq!(
        decode_colorimetry_block(&[0x05, 0x80, 0x00, 0x00]),
        Err(HdrStaticError::BadLength { offset: 0, len: 4 })
    );
    // Reserved byte-4 bits 4 and 5 must be zero.
    assert_eq!(
        decode_colorimetry_block(&[0x05, 0x80, 0x10]),
        Err(HdrStaticError::ReservedBitsSet { offset: 2 })
    );
    assert_eq!(
        decode_colorimetry_block(&[0x05, 0x80, 0x20]),
        Err(HdrStaticError::ReservedBitsSet { offset: 2 })
    );
}

#[test]
fn cta_block_scan_merges_hdr_and_colorimetry() {
    let cta = cta_block(&[&HDR_FULL, &COLORIMETRY_BT2020]);
    let info = decode_cta_hdr_info(&cta).unwrap();
    assert_eq!(
        info.hdr_static.unwrap().desired_content_max_luminance,
        Some(0x65)
    );
    assert!(info.colorimetry.unwrap().bt2020_rgb);
    assert!(info.supports_pq());
    assert!(info.supports_hdr10_static());
    assert!(info.supports_bt2020());
    assert!(info.supports_hdr10_output());

    // CTA block with no HDR/colorimetry is valid but has no facts.
    let empty_cta = cta_block(&[]);
    let none = decode_cta_hdr_info(&empty_cta).unwrap();
    assert_eq!(none, SinkHdrInfo::NONE);
    assert!(!SinkHdrInfo::NONE.supports_pq());
    assert!(!SinkHdrInfo::NONE.supports_hdr10_static());
    assert!(!SinkHdrInfo::NONE.supports_bt2020());
    assert!(!SinkHdrInfo::NONE.supports_hdr10_output());
    // HDR static without colorimetry is not HDR10-output-capable.
    let no_color = decode_cta_hdr_info(&cta_block(&[&HDR_FULL])).unwrap();
    assert!(no_color.supports_hdr10_static());
    assert!(!no_color.supports_hdr10_output());
}

#[test]
fn cta_block_rejects_bad_structure_checksum_and_duplicates() {
    assert_eq!(
        decode_cta_hdr_info(&[]),
        Err(HdrStaticError::ShortBuffer { offset: 0 })
    );
    let mut bad_tag = cta_block(&[&HDR_FULL]);
    bad_tag[0] = 0x70;
    fix_checksum(&mut bad_tag);
    assert_eq!(
        decode_cta_hdr_info(&bad_tag),
        Err(HdrStaticError::BadCta { offset: 0 })
    );

    let mut bad_checksum = cta_block(&[&HDR_FULL]);
    bad_checksum[20] ^= 0x01;
    assert_eq!(
        decode_cta_hdr_info(&bad_checksum),
        Err(HdrStaticError::BadChecksum)
    );

    let mut old_rev = cta_block(&[&HDR_FULL]);
    old_rev[1] = 2;
    fix_checksum(&mut old_rev);
    assert_eq!(
        decode_cta_hdr_info(&old_rev),
        Err(HdrStaticError::BadRevision { revision: 2 })
    );

    let mut bad_dtd = cta_block(&[&HDR_FULL]);
    bad_dtd[2] = 3;
    fix_checksum(&mut bad_dtd);
    assert_eq!(
        decode_cta_hdr_info(&bad_dtd),
        Err(HdrStaticError::BadCta { offset: 2 })
    );
    bad_dtd[2] = 128;
    fix_checksum(&mut bad_dtd);
    assert_eq!(
        decode_cta_hdr_info(&bad_dtd),
        Err(HdrStaticError::BadCta { offset: 2 })
    );

    // Data block crossing dtd_offset.
    let mut crossing = cta_block(&[&HDR_FULL]);
    crossing[2] = 6;
    fix_checksum(&mut crossing);
    assert_eq!(
        decode_cta_hdr_info(&crossing),
        Err(HdrStaticError::BadDataBlock { offset: 4 })
    );
    // Zero-length extended-tag data block.
    let mut zero_ext = cta_block(&[]);
    zero_ext[2] = 5;
    zero_ext[4] = CTA_DATA_BLOCK_TAG_EXTENDED << 5;
    fix_checksum(&mut zero_ext);
    assert_eq!(
        decode_cta_hdr_info(&zero_ext),
        Err(HdrStaticError::BadDataBlock { offset: 4 })
    );

    // Duplicate HDR static blocks fail closed.
    let dup = cta_block(&[&HDR_FULL, &HDR_FULL]);
    assert_eq!(
        decode_cta_hdr_info(&dup),
        Err(HdrStaticError::DuplicateBlock { offset: 11 })
    );
    let dup_color = cta_block(&[&COLORIMETRY_BT2020, &COLORIMETRY_BT2020]);
    assert_eq!(
        decode_cta_hdr_info(&dup_color),
        Err(HdrStaticError::DuplicateBlock { offset: 8 })
    );
}

#[test]
fn edid_decode_validates_extensions_skips_displayid_and_merges() {
    let base = base_edid(1);
    let cta = cta_block(&[&HDR_FULL, &COLORIMETRY_BT2020]);
    let edid = concatenate(&base, &[cta]);
    let info = decode_edid_hdr_info(&edid).unwrap();
    assert!(info.supports_hdr10_output());

    // DisplayID extension is validated and skipped.
    let mut did = [0u8; EDID_BLOCK_LEN];
    did[0] = 0x70;
    did[1] = 0x12;
    fix_checksum(&mut did);
    assert_eq!(
        decode_edid_hdr_info(&concatenate(&base, &[did])).unwrap(),
        SinkHdrInfo::NONE
    );
    // Unknown extension tag is validated and skipped.
    let mut unknown = [0u8; EDID_BLOCK_LEN];
    unknown[0] = 0x42;
    fix_checksum(&mut unknown);
    assert_eq!(
        decode_edid_hdr_info(&concatenate(&base, &[unknown])).unwrap(),
        SinkHdrInfo::NONE
    );

    // Two CTA extensions can contribute HDR static + colorimetry.
    let base2 = base_edid(2);
    let hdr_only = cta_block(&[&HDR_FULL]);
    let color_only = cta_block(&[&COLORIMETRY_BT2020]);
    let merged = decode_edid_hdr_info(&concatenate(&base2, &[hdr_only, color_only])).unwrap();
    assert!(merged.supports_hdr10_output());

    // Duplicate across extensions fails closed.
    assert_eq!(
        decode_edid_hdr_info(&concatenate(&base2, &[hdr_only, hdr_only])),
        Err(HdrStaticError::DuplicateBlock { offset: 4 })
    );

    // Malformed HDR block inside a valid CTA extension fails the EDID.
    let mut overlong = [0u8; 7];
    overlong[..6].copy_from_slice(&HDR_FULL);
    let bad_cta = cta_block(&[&overlong]);
    assert_eq!(
        decode_edid_hdr_info(&concatenate(&base, &[bad_cta])),
        Err(HdrStaticError::BadLength { offset: 0, len: 7 })
    );

    // Base checksum / extension count errors come from validate_edid.
    let mut bad_base = base;
    bad_base[20] ^= 0x01;
    assert!(matches!(
        decode_edid_hdr_info(&concatenate(&bad_base, &[cta])),
        Err(HdrStaticError::Edid(_))
    ));
    let too_few = base_edid(2);
    assert!(matches!(
        decode_edid_hdr_info(&concatenate(&too_few, &[cta])),
        Err(HdrStaticError::Edid(_))
    ));
}

#[test]
fn truncated_inputs_at_every_length_fail_closed_without_panic() {
    let base = base_edid(1);
    let cta = cta_block(&[&HDR_FULL, &COLORIMETRY_BT2020]);
    let edid = concatenate(&base, &[cta]);
    let mut len = 0usize;
    while len <= 256 {
        match decode_edid_hdr_info(&edid[..len]) {
            Ok(_) => assert_eq!(len, 256, "only the full EDID may decode"),
            Err(_) => assert!(len < 256, "truncated EDID len {len} must fail"),
        }
        len += 1;
    }
    let mut len = 0usize;
    while len <= 128 {
        match decode_cta_hdr_info(&cta[..len]) {
            Ok(_) => assert_eq!(len, 128),
            Err(_) => assert!(len < 128),
        }
        len += 1;
    }
    // Overlong CTA slice is rejected, not peeled to the first 128 bytes.
    let mut over = [0u8; 129];
    over[..128].copy_from_slice(&cta);
    assert_eq!(
        decode_cta_hdr_info(&over),
        Err(HdrStaticError::BadLength {
            offset: 0,
            len: 129
        })
    );
}

#[test]
fn single_byte_corruptions_never_panic() {
    let base = base_edid(1);
    let cta = cta_block(&[&HDR_FULL, &COLORIMETRY_BT2020]);
    let edid = concatenate(&base, &[cta]);
    let mut idx = 0usize;
    while idx < 256 {
        let mut e = edid.clone();
        e[idx] ^= 0xff;
        let _ = decode_edid_hdr_info(&e);
        idx += 1;
    }
    let mut idx = 0usize;
    while idx < 128 {
        let mut c = cta;
        c[idx] ^= 0x01;
        let _ = decode_cta_hdr_info(&c);
        let _ = decode_edid_hdr_info(&concatenate(&base, &[c]));
        idx += 1;
    }
}
