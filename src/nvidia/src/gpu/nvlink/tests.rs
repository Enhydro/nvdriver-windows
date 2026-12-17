//! Focused behavioral tests for the NVLink caps model (`[A]`/`[V]` offline).
//!
//! Expected values are independent literals from the public
//! open-gpu-kernel-modules sources, not derived from `nvlink.rs`:
//! - Sparse wire versions 1.0=1, 2.0=2, 2.2=4, 3.0=5, 3.1=6, 4.0=7,
//!   5.0=8: `ctrl2080nvlink.h:145-151`.
//! - Caps table bytes/masks (byte 0 feature bits, byte 1 power states
//!   L0=0x01/L1=0x02/L2=0x04, VALID=0x10): `ctrl2080nvlink.h:123-136`.
//! - Global power-state selection per version: `common_nvlinkapi.c`
//!   global-caps switch (5.0 L0+L1+L2 :148-159, 4.0 L0+L1 :161-171,
//!   3.1/3.0/2.2 L0+L2 :173-207, 2.0/default L0 :209-228).
//!
//! OPEN (VALID bit): `ctrl2080nvlink.h:115-116` says VALID is
//! "per-link caps only and NOT for global caps", while the open
//! global-caps implementation sets VALID when `bNvlinkEnabled`
//! (`common_nvlinkapi.c:233-238`). The oracle tests below therefore
//! mask the VALID bit out; one characterization test pins the current
//! implementation-matching behavior pending resolution of the
//! contradiction. The header defines the GET_NVLINK_CAPS `capsTbl`
//! as global caps (`ctrl2080nvlink.h:46-47`).

use super::*;

/// VALID: byte 1 mask 0x10 (`ctrl2080nvlink.h:135`), u32 bit 12.
const VALID_BIT: u32 = 1 << 12;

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
fn caps_table_power_state_bytes_match_open_impl() {
    // Disabled literals: byte 1 holds only the power-state bits, so no
    // reading of the VALID contradiction can affect these values.
    // Byte 0: 0x0f for 1.0 (SUPPORTED|P2P|SYSMEM|P2P_ATOMICS,
    // ctrl2080nvlink.h:123-126), 0x1f afterwards (adds SYSMEM_ATOMICS
    // 0x10, :127; open impl sets it for every version != 1.0,
    // common_nvlinkapi.c:122-125 in the global-caps function).
    let cases = [
        (NvlinkVersion::None, 0x0000u32),
        (NvlinkVersion::V1_0, 0x010f),
        (NvlinkVersion::V2_0, 0x011f),
        (NvlinkVersion::V2_2, 0x051f),
        (NvlinkVersion::V3_0, 0x051f),
        (NvlinkVersion::V3_1, 0x051f),
        (NvlinkVersion::V4_0, 0x031f),
        (NvlinkVersion::V5_0, 0x071f),
    ];
    for (version, expected) in cases {
        assert_eq!(
            NvlinkProfile::caps_tbl_for_version(version, false),
            expected,
            "{version:?} disabled"
        );
    }
}

#[test]
fn caps_table_valid_bit_characterization_open() {
    // Characterization of current behavior, NOT a header-semantics
    // ratification: see the OPEN note at the top of this file. The
    // oracle tests mask VALID_BIT out instead of asserting it.
    for version in [
        NvlinkVersion::V1_0,
        NvlinkVersion::V2_0,
        NvlinkVersion::V2_2,
        NvlinkVersion::V3_0,
        NvlinkVersion::V3_1,
        NvlinkVersion::V4_0,
        NvlinkVersion::V5_0,
    ] {
        let disabled = NvlinkProfile::caps_tbl_for_version(version, false);
        let enabled = NvlinkProfile::caps_tbl_for_version(version, true);
        assert_eq!(enabled & !VALID_BIT, disabled, "{version:?} masked");
        assert_eq!(enabled & VALID_BIT, VALID_BIT, "{version:?} valid bit");
    }
    assert_eq!(
        NvlinkProfile::caps_tbl_for_version(NvlinkVersion::None, true),
        0
    );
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

    // Literal caps (VALID masked out, see OPEN note): byte 1 power
    // states per common_nvlinkapi.c global-caps switch.
    let rows = [
        (ArchFamily::Pascal, NvlinkVersion::V1_0, 4u8, 0x010fu32),
        (ArchFamily::Volta, NvlinkVersion::V2_0, 6, 0x011f),
        (ArchFamily::Turing, NvlinkVersion::V2_2, 2, 0x051f),
        (ArchFamily::Ampere, NvlinkVersion::V3_0, 12, 0x051f),
        (ArchFamily::Hopper, NvlinkVersion::V4_0, 18, 0x031f),
        (ArchFamily::Blackwell1, NvlinkVersion::V5_0, 18, 0x071f),
        (ArchFamily::Blackwell2, NvlinkVersion::V5_0, 18, 0x071f),
        (ArchFamily::Rubin, NvlinkVersion::V5_0, 18, 0x071f),
    ];
    for (family, version, max_links, caps_literal) in rows {
        let p = NvlinkProfile::for_family(family);
        assert_eq!(p.version, version, "{family:?}");
        assert_eq!(p.max_links, max_links, "{family:?}");
        assert_eq!(p.caps_tbl & !VALID_BIT, caps_literal, "{family:?}");
    }
}

#[test]
fn encode_caps_writes_sparse_wire_version_bytes() {
    // Literal sparse values from ctrl2080nvlink.h:145-151, repeated in
    // all four version bytes (lowest/highest NVLink + NCI share the
    // same numbering there, :145-161).
    let cases = [
        (NvlinkVersion::None, 0u32),
        (NvlinkVersion::V1_0, 1),
        (NvlinkVersion::V2_0, 2),
        (NvlinkVersion::V2_2, 4),
        (NvlinkVersion::V3_0, 5),
        (NvlinkVersion::V3_1, 6),
        (NvlinkVersion::V4_0, 7),
        (NvlinkVersion::V5_0, 8),
    ];
    for (version, sparse) in cases {
        let profile = NvlinkProfile {
            version,
            max_links: 0,
            caps_tbl: 0,
        };
        let mut out = [0xeeu8; CAPS_PARAMS_BYTES];
        assert_eq!(encode_caps(profile, 0, 0, &mut out), NvStatus::OK);
        assert_eq!(
            le_u32(&out, 0x04),
            sparse | (sparse << 8) | (sparse << 16) | (sparse << 24),
            "{version:?}"
        );
    }
}

#[test]
fn encode_caps_rejects_short_buffer_without_writing() {
    let profile = NvlinkProfile {
        version: NvlinkVersion::V4_0,
        max_links: 18,
        caps_tbl: 0x031f,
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
    // Input caps word 0x151f = byte0 0x1f, byte1 0x15 (L0+L2|VALID);
    // version word uses the literal sparse 3.1 value 6 (not an enum cast).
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
    assert_eq!(le_u32(&out, 0x04), 0x0606_0606);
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
    assert_eq!(le_u32(&empty, 0x04), 0x0606_0606);
    assert!(empty[0x08..].iter().all(|b| *b == 0));
}
