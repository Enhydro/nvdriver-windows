//! Base/extension fail-closed and adversarial fuzz pins for `vrr_range_model`.

use super::super::*;
use super::fixtures::*;

#[test]
fn base_and_extension_reject_short_and_bad_base() {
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
}

#[test]
fn extension_fail_closed_bad_count_checksum_and_unknown() {
    let cta = cta_with_hf_vsdb(3, &hf_body(48, 144, 10)[..10]);
    let base = base_block(1);
    let full = blob(&[base, cta]);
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
}

#[test]
fn extension_fail_closed_bad_cta_and_displayid2_checksum() {
    let cta = cta_with_hf_vsdb(3, &hf_body(48, 144, 10)[..10]);
    let base = base_block(1);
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
}

#[test]
fn adversarial_fuzz_never_panics() {
    let cta = cta_with_hf_vsdb(3, &hf_body(48, 144, 10)[..10]);
    let base = base_block(1);
    let full = blob(&[base, cta]);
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
