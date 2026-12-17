//! Focused behavioral tests for the NVLink caps model (`[A]`/`[V]` offline).

use super::*;

fn le_u32(bytes: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([bytes[off], bytes[off + 1], bytes[off + 2], bytes[off + 3]])
}

fn le_u64(bytes: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        bytes[off],
        bytes[off + 1],
        bytes[off + 2],
        bytes[off + 3],
        bytes[off + 4],
        bytes[off + 5],
        bytes[off + 6],
        bytes[off + 7],
    ])
}

#[test]
fn caps_table_encodes_version_and_enabled_bit() {
    let cases = [
        (NvlinkVersion::None, false, 0u32),
        (NvlinkVersion::None, true, 0u32),
        (NvlinkVersion::V1_0, false, 0x010f),
        (NvlinkVersion::V1_0, true, 0x110f),
        (NvlinkVersion::V2_0, false, 0x011f),
        (NvlinkVersion::V2_2, true, 0x111f),
        (NvlinkVersion::V3_0, false, 0x051f),
        (NvlinkVersion::V3_1, true, 0x151f),
        (NvlinkVersion::V4_0, false, 0x051f),
        (NvlinkVersion::V5_0, false, 0x031f),
        (NvlinkVersion::V5_0, true, 0x131f),
    ];
    for (version, enabled, expected) in cases {
        assert_eq!(
            NvlinkProfile::caps_tbl_for_version(version, enabled),
            expected,
            "{version:?} enabled={enabled}"
        );
    }
}

#[test]
fn family_profiles_match_architecture_table() {
    let none = NvlinkProfile::for_family(ArchFamily::Maxwell2);
    assert_eq!(none.version, NvlinkVersion::None);
    assert_eq!(none.max_links, 0);
    assert_eq!(none.caps_tbl, 0);
    assert_eq!(
        NvlinkProfile::for_family(ArchFamily::Ada).version,
        NvlinkVersion::None
    );

    let rows = [
        (ArchFamily::Pascal, NvlinkVersion::V1_0, 4u8),
        (ArchFamily::Volta, NvlinkVersion::V2_0, 6),
        (ArchFamily::Turing, NvlinkVersion::V2_2, 2),
        (ArchFamily::Ampere, NvlinkVersion::V3_0, 12),
        (ArchFamily::Hopper, NvlinkVersion::V4_0, 18),
        (ArchFamily::Blackwell1, NvlinkVersion::V5_0, 18),
        (ArchFamily::Blackwell2, NvlinkVersion::V5_0, 18),
        (ArchFamily::Rubin, NvlinkVersion::V5_0, 18),
    ];
    for (family, version, max_links) in rows {
        let p = NvlinkProfile::for_family(family);
        assert_eq!(p.version, version, "{family:?}");
        assert_eq!(p.max_links, max_links, "{family:?}");
        assert_eq!(
            p.caps_tbl,
            NvlinkProfile::caps_tbl_for_version(version, true),
            "{family:?}"
        );
        assert_ne!(p.caps_tbl & (1 << 12), 0, "{family:?} enabled bit");
    }
}

#[test]
fn encode_caps_rejects_short_buffer_without_writing() {
    let profile = NvlinkProfile {
        version: NvlinkVersion::V4_0,
        max_links: 18,
        caps_tbl: 0x051f,
    };
    let mut short = [0xeeu8; CAPS_PARAMS_BYTES - 1];
    assert_eq!(
        encode_caps(profile, 0x1234, 0x5678, &mut short),
        NvStatus::INVALID_ARGUMENT
    );
    assert!(short.iter().all(|b| *b == 0xee));
}

#[test]
fn encode_caps_writes_all_fields_and_zeroes_padding() {
    let profile = NvlinkProfile {
        version: NvlinkVersion::V3_1,
        max_links: 12,
        caps_tbl: 0x151f,
    };
    let discovered = 0x1234_5678_9abc_def0u64;
    let enabled = 0xfedc_ba98_7654_3210u64;
    let mut out = [0xeeu8; CAPS_PARAMS_BYTES + 8];
    assert_eq!(
        encode_caps(profile, discovered, enabled, &mut out),
        NvStatus::OK
    );
    assert_eq!(le_u32(&out, 0x00), 0x151f);
    let v = NvlinkVersion::V3_1 as u32;
    assert_eq!(le_u32(&out, 0x04), v | (v << 8) | (v << 16) | (v << 24));
    assert_eq!(le_u32(&out, 0x08), discovered as u32);
    assert_eq!(le_u32(&out, 0x0c), enabled as u32);
    assert_eq!(le_u32(&out, 0x10), 1);
    assert_eq!(le_u32(&out, 0x14), 0);
    assert_eq!(le_u64(&out, 0x18), discovered);
    assert_eq!(le_u32(&out, 0x20), 1);
    assert_eq!(le_u32(&out, 0x24), 0);
    assert_eq!(le_u64(&out, 0x28), enabled);
    assert!(out[CAPS_PARAMS_BYTES..].iter().all(|b| *b == 0));

    let mut empty = [0xeeu8; CAPS_PARAMS_BYTES];
    assert_eq!(encode_caps(profile, 0, 0, &mut empty), NvStatus::OK);
    assert_eq!(le_u32(&empty, 0x00), 0x151f);
    assert_eq!(le_u32(&empty, 0x04), v | (v << 8) | (v << 16) | (v << 24));
    assert!(empty[0x08..].iter().all(|b| *b == 0));
}
