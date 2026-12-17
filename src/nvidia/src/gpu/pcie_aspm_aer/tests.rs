//! Host unit tests for the pure read-only PCIe ASPM/AER decoders
//! (`[V]` synthetic config words/bytes only; no MMIO, no writes).

use super::*;

fn cap_with_aspm_bits(bits: u32) -> u32 {
    (bits << LINK_CAP_ASPM_SUPPORT_SHIFT) & LINK_CAP_ASPM_SUPPORT_MASK
}

#[test]
fn aspm_support_decodes_all_field_values() {
    assert_eq!(
        decode_aspm_support(cap_with_aspm_bits(0)),
        AspmSupport::NotSupported
    );
    assert_eq!(
        decode_aspm_support(cap_with_aspm_bits(1)),
        AspmSupport::L0sOnly
    );
    assert_eq!(
        decode_aspm_support(cap_with_aspm_bits(2)),
        AspmSupport::Reserved
    );
    assert_eq!(
        decode_aspm_support(cap_with_aspm_bits(3)),
        AspmSupport::L0sAndL1
    );
    // Unrelated high/low bits do not leak into the 2-bit field.
    let noise = cap_with_aspm_bits(3) | 0xfff8_03ff;
    assert_eq!(decode_aspm_support(noise), AspmSupport::L0sAndL1);
    assert_eq!(decode_aspm_support(u32::MAX), AspmSupport::L0sAndL1);
}

#[test]
fn aspm_control_decodes_all_levels() {
    assert_eq!(decode_aspm_control(0), AspmLevel::Disabled);
    assert_eq!(decode_aspm_control(1), AspmLevel::L0s);
    assert_eq!(decode_aspm_control(2), AspmLevel::L1);
    assert_eq!(decode_aspm_control(3), AspmLevel::L0sAndL1);
    // Other Link Control bits (RCB/LinkDisable/Retrain/...) are ignored.
    assert_eq!(decode_aspm_control(0xfffc), AspmLevel::Disabled);
    assert_eq!(decode_aspm_control(0xfffd), AspmLevel::L0s);
    assert_eq!(decode_aspm_control(0xfffe), AspmLevel::L1);
    assert_eq!(decode_aspm_control(0xffff), AspmLevel::L0sAndL1);
}

#[test]
fn aspm_negotiated_is_support_intersect_control() {
    // [support field code, control code] -> (support, enabled, negotiated)
    let cases = [
        (
            0u32,
            0u16,
            AspmSupport::NotSupported,
            AspmLevel::Disabled,
            AspmLevel::Disabled,
        ),
        (
            0,
            1,
            AspmSupport::NotSupported,
            AspmLevel::L0s,
            AspmLevel::Disabled,
        ),
        (
            0,
            2,
            AspmSupport::NotSupported,
            AspmLevel::L1,
            AspmLevel::Disabled,
        ),
        (
            0,
            3,
            AspmSupport::NotSupported,
            AspmLevel::L0sAndL1,
            AspmLevel::Disabled,
        ),
        (
            1,
            0,
            AspmSupport::L0sOnly,
            AspmLevel::Disabled,
            AspmLevel::Disabled,
        ),
        (1, 1, AspmSupport::L0sOnly, AspmLevel::L0s, AspmLevel::L0s),
        (
            1,
            2,
            AspmSupport::L0sOnly,
            AspmLevel::L1,
            AspmLevel::Disabled,
        ),
        (
            1,
            3,
            AspmSupport::L0sOnly,
            AspmLevel::L0sAndL1,
            AspmLevel::L0s,
        ),
        (
            2,
            0,
            AspmSupport::Reserved,
            AspmLevel::Disabled,
            AspmLevel::Disabled,
        ),
        (
            2,
            1,
            AspmSupport::Reserved,
            AspmLevel::L0s,
            AspmLevel::Disabled,
        ),
        (
            2,
            2,
            AspmSupport::Reserved,
            AspmLevel::L1,
            AspmLevel::Disabled,
        ),
        (
            2,
            3,
            AspmSupport::Reserved,
            AspmLevel::L0sAndL1,
            AspmLevel::Disabled,
        ),
        (
            3,
            0,
            AspmSupport::L0sAndL1,
            AspmLevel::Disabled,
            AspmLevel::Disabled,
        ),
        (3, 1, AspmSupport::L0sAndL1, AspmLevel::L0s, AspmLevel::L0s),
        (3, 2, AspmSupport::L0sAndL1, AspmLevel::L1, AspmLevel::L1),
        (
            3,
            3,
            AspmSupport::L0sAndL1,
            AspmLevel::L0sAndL1,
            AspmLevel::L0sAndL1,
        ),
    ];
    for (support_code, control_code, support, enabled, negotiated) in cases {
        let decoded = decode_aspm(cap_with_aspm_bits(support_code), control_code);
        assert_eq!(decoded.support, support, "support_code={support_code}");
        assert_eq!(decoded.enabled, enabled, "control_code={control_code}");
        assert_eq!(
            decoded.negotiated, negotiated,
            "support_code={support_code} control_code={control_code}"
        );
    }
}

#[test]
fn aspm_exit_latency_clockpm_and_clean_capability_decode() {
    let cap = cap_with_aspm_bits(1)
        | (0x2u32 << LINK_CAP_L0S_EXIT_LATENCY_SHIFT)
        | (0x6u32 << LINK_CAP_L1_EXIT_LATENCY_SHIFT)
        | LINK_CAP_CLOCK_POWER_MANAGEMENT;
    let d = decode_aspm(cap, 3);
    assert_eq!(d.support, AspmSupport::L0sOnly);
    assert_eq!(d.enabled, AspmLevel::L0sAndL1);
    assert_eq!(d.negotiated, AspmLevel::L0s);
    assert_eq!(d.l0s_exit_latency, 2);
    assert_eq!(d.l1_exit_latency, 6);
    assert!(d.clock_power_management);
    let bare = decode_aspm(0, 0);
    assert_eq!(bare.l0s_exit_latency, 0);
    assert_eq!(bare.l1_exit_latency, 0);
    assert!(!bare.clock_power_management);
}

#[test]
fn aer_status_classifies_correctable_nonfatal_fatal_and_none() {
    let none = decode_aer_status(0, 0, 0);
    assert_eq!(none.class, AerErrorClass::None);
    assert_eq!(
        (none.fatal_bits, none.nonfatal_bits, none.correctable_bits),
        (0, 0, 0)
    );

    let corr = decode_aer_status(0, 0, 0x0000_0001);
    assert_eq!(corr.class, AerErrorClass::Correctable);
    assert_eq!(corr.correctable_bits, 1);
    assert_eq!((corr.fatal_bits, corr.nonfatal_bits), (0, 0));

    // Status bit 4 (DataLinkProtocolError) with severity clear = nonfatal.
    let nonfatal = decode_aer_status(1 << 4, 0, 0);
    assert_eq!(nonfatal.class, AerErrorClass::NonFatal);
    assert_eq!(nonfatal.nonfatal_bits, 1 << 4);
    assert_eq!(nonfatal.fatal_bits, 0);

    // Same status bit with severity set = fatal.
    let fatal = decode_aer_status(1 << 4, 1 << 4, 0);
    assert_eq!(fatal.class, AerErrorClass::Fatal);
    assert_eq!(fatal.fatal_bits, 1 << 4);
    assert_eq!(fatal.nonfatal_bits, 0);

    // Severity bit without matching status bit does not invent an error.
    let severity_only = decode_aer_status(0, 0xffff_ffff, 0x40);
    assert_eq!(severity_only.class, AerErrorClass::Correctable);
    assert_eq!(severity_only.fatal_bits, 0);
}

#[test]
fn aer_status_precedence_fatal_over_nonfatal_over_correctable() {
    let both_unc = decode_aer_status((1 << 4) | (1 << 5), 1 << 4, 0x40);
    assert_eq!(both_unc.class, AerErrorClass::Fatal);
    assert_eq!(both_unc.fatal_bits, 1 << 4);
    assert_eq!(both_unc.nonfatal_bits, 1 << 5);
    assert_eq!(both_unc.correctable_bits, 0x40);

    let nonfatal_plus_corr = decode_aer_status(1 << 4, 0, 0x40);
    assert_eq!(nonfatal_plus_corr.class, AerErrorClass::NonFatal);
    assert_eq!(nonfatal_plus_corr.correctable_bits, 0x40);

    let fatal_plus_corr = decode_aer_status(1 << 4, 1 << 4, 0x40);
    assert_eq!(fatal_plus_corr.class, AerErrorClass::Fatal);
}

#[test]
fn aer_status_high_status_bits_follow_severity_without_hiding() {
    // Vendor/reserved high status bits are still surfaced and classified
    // by the severity register instead of being masked away silently.
    let high_nonfatal = decode_aer_status(0x8000_0000, 0, 0);
    assert_eq!(high_nonfatal.class, AerErrorClass::NonFatal);
    assert_eq!(high_nonfatal.nonfatal_bits, 0x8000_0000);
    let high_fatal = decode_aer_status(0x4000_0000, 0x4000_0000, 0);
    assert_eq!(high_fatal.class, AerErrorClass::Fatal);
    assert_eq!(high_fatal.fatal_bits, 0x4000_0000);
}

#[test]
fn aer_capability_words_decode_fields_and_ignore_trailing_words() {
    let words = [
        0x1234_0001, // header
        0x0000_0010, // uncorrectable status (bit 4)
        0x0000_00ff, // uncorrectable mask
        0x0000_0010, // uncorrectable severity (bit 4 fatal)
        0x0000_0040, // correctable status (BadTLP)
        0x0000_00ff, // correctable mask
        0x0000_0005, // capabilities and control
        0xdead_beef, // trailing HeaderLog[0]
    ];
    let decoded = decode_aer_capability(&words).expect(">= AER_MIN_WORDS");
    assert_eq!(decoded.header, 0x1234_0001);
    assert_eq!(decoded.uncorrectable_status, 0x10);
    assert_eq!(decoded.uncorrectable_mask, 0xff);
    assert_eq!(decoded.uncorrectable_severity, 0x10);
    assert_eq!(decoded.correctable_status, 0x40);
    assert_eq!(decoded.correctable_mask, 0xff);
    assert_eq!(decoded.capabilities_and_control, 5);
    assert_eq!(decoded.status.class, AerErrorClass::Fatal);
    assert_eq!(decoded.status.fatal_bits, 0x10);
    assert_eq!(decoded.status.correctable_bits, 0x40);

    // Exactly the minimum length is valid.
    assert!(
        decode_aer_capability(&words[..AER_MIN_WORDS]).is_ok(),
        "exact minimum word count must decode"
    );
}

#[test]
fn aer_capability_rejects_malformed_word_lengths() {
    let words = [0u32; AER_MIN_WORDS];
    for got in 0..AER_MIN_WORDS {
        assert_eq!(
            decode_aer_capability(&words[..got]),
            Err(DecodeError::TruncatedWords {
                need_words: AER_MIN_WORDS,
                got_words: got,
            }),
            "got={got}"
        );
    }
}

#[test]
fn aer_config_bytes_decode_little_endian_and_reject_malformed_lengths() {
    let words = [
        0x1111_0001u32,
        0x0000_0020, // SurpriseDownError status
        0,
        0x0000_0020, // fatal severity
        0x0000_0001, // ReceiverError correctable
        0,
        0x0000_0007,
    ];
    let mut bytes = [0u8; AER_MIN_BYTES + 4];
    for (i, word) in words.iter().enumerate() {
        let le = word.to_le_bytes();
        for (j, b) in le.iter().enumerate() {
            bytes[i * 4 + j] = *b;
        }
    }
    let decoded = decode_aer_config_bytes(&bytes).expect("28+ bytes");
    assert_eq!(decoded.uncorrectable_status, 0x20);
    assert_eq!(decoded.uncorrectable_severity, 0x20);
    assert_eq!(decoded.correctable_status, 1);
    assert_eq!(decoded.status.class, AerErrorClass::Fatal);
    assert_eq!(decoded.capabilities_and_control, 7);

    // Exact 28-byte buffer is valid.
    assert!(decode_aer_config_bytes(&bytes[..AER_MIN_BYTES]).is_ok());

    // Truncated whole-dword lengths fail closed.
    for len in (0..AER_MIN_BYTES).step_by(4) {
        assert_eq!(
            decode_aer_config_bytes(&bytes[..len]),
            Err(DecodeError::TruncatedWords {
                need_words: AER_MIN_WORDS,
                got_words: len / 4,
            }),
            "len={len}"
        );
    }
    // Non-dword-multiple lengths are malformed regardless of total size.
    for len in [1usize, 2, 3, 27] {
        assert_eq!(
            decode_aer_config_bytes(&bytes[..len]),
            Err(DecodeError::MisalignedBytes { len_bytes: len }),
            "len={len}"
        );
    }
    assert_eq!(
        decode_aer_config_bytes(&[0u8; 29]),
        Err(DecodeError::MisalignedBytes { len_bytes: 29 })
    );
    assert_eq!(
        decode_aer_config_bytes(&[0u8; 33]),
        Err(DecodeError::MisalignedBytes { len_bytes: 33 })
    );
}
