//! Host unit tests for the read-only PCIe ASPM decoder
//! (`[V]` synthetic config words only; no MMIO, no writes).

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
