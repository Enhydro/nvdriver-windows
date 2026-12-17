//! Tests for `gamma_csc_model` (`[A]` hand-built vectors, no VM/HW).
use super::super::color_cursor_model::{
    apply_csc, build_identity_lut, select_csc, validate_csc, validate_lut, Colorimetry, CscBpc,
    CscInput, CscRange, SinkHdrSupport, CSC_2020_FULL_10, CSC_2020_FULL_12, CSC_2020_FULL_8,
    CSC_2020_LTD, CSC_601_FULL_10, CSC_601_FULL_12, CSC_601_FULL_8, CSC_601_LTD, CSC_709_FULL_10,
    CSC_709_FULL_12, CSC_709_FULL_8, CSC_709_LTD, CSC_IDENTITY,
};
use super::*;

fn hdr() -> SinkHdrSupport {
    SinkHdrSupport { hdr_static: true }
}

fn no_hdr() -> SinkHdrSupport {
    SinkHdrSupport { hdr_static: false }
}

#[test]
fn gamma_identity_lut_exact_and_shape_errors() {
    let mut out = [0xAAAAu16; 3 * 4];
    let mut legacy = [0u16; 3 * 4];
    assert_eq!(generate_identity_lut(&mut out, 4, 3), Ok(4));
    assert_eq!(build_identity_lut(&mut legacy, 4, 3), Ok(4));
    assert_eq!(out, legacy);
    assert_eq!(out[0], 0);
    assert_eq!(out[9], 0xFFFF);
    assert_eq!(validate_lut(&out, 3), Ok(4));
    // Max size identity is exact at both endpoints.
    let mut big = [0u16; 3 * MAX_LUT_ENTRIES];
    assert_eq!(
        generate_identity_lut(&mut big, MAX_LUT_ENTRIES, 3),
        Ok(MAX_LUT_ENTRIES)
    );
    assert_eq!(validate_lut(&big, 3), Ok(MAX_LUT_ENTRIES));
    assert_eq!((big[0], big[3 * (MAX_LUT_ENTRIES - 1)]), (0, 0xFFFF));
    // Same error classes and ordering as the existing LUT validator.
    assert_eq!(
        generate_identity_lut(&mut out, 4, 0),
        Err(GammaError::Lut(LutError::BadChannels))
    );
    assert_eq!(
        generate_identity_lut(&mut out, 4, MAX_LUT_CHANNELS + 1),
        Err(GammaError::Lut(LutError::BadChannels))
    );
    assert_eq!(
        generate_identity_lut(&mut out, 1, 1),
        Err(GammaError::Lut(LutError::TooLong))
    );
    assert_eq!(
        generate_identity_lut(&mut out[..3], 2, 3),
        Err(GammaError::Lut(LutError::TooLong))
    );
    assert_eq!(
        generate_identity_lut(&mut out, MAX_LUT_ENTRIES + 1, 1),
        Err(GammaError::Lut(LutError::TooLong))
    );
}

#[test]
fn gamma_pq_gate_checked_first_and_white_bounds() {
    // Sink gate is checked before white policy and LUT shape, and no
    // buffer/white corruption can bypass it.
    assert_eq!(
        generate_srgb_to_pq_lut(&mut [], 0, 0, 0, no_hdr()),
        Err(GammaError::UnsupportedBySink)
    );
    let mut out = [0u16; 8];
    assert_eq!(
        generate_srgb_to_pq_lut(&mut out, 4, 1, 101, no_hdr()),
        Err(GammaError::UnsupportedBySink)
    );
    // HDR-capable sink: policy range 1..=10000 nits.
    assert_eq!(
        generate_srgb_to_pq_lut(&mut out, 4, 1, 0, hdr()),
        Err(GammaError::InvalidWhiteNits)
    );
    assert_eq!(
        generate_srgb_to_pq_lut(&mut out, 4, 1, PQ_MAX_NITS + 1, hdr()),
        Err(GammaError::InvalidWhiteNits)
    );
    // HDR sink + valid white: normal shape errors apply after policy.
    assert_eq!(
        generate_srgb_to_pq_lut(&mut out, 4, 0, 100, hdr()),
        Err(GammaError::Lut(LutError::BadChannels))
    );
    assert_eq!(
        generate_srgb_to_pq_lut(&mut out, 1, 1, 100, hdr()),
        Err(GammaError::Lut(LutError::TooLong))
    );
    assert_eq!(
        generate_srgb_to_pq_lut(&mut out[..3], 4, 1, 100, hdr()),
        Err(GammaError::Lut(LutError::TooLong))
    );
}

#[test]
fn gamma_srgb_to_pq_endpoints_monotone_and_sink_gated() {
    let mut out = [0u16; MAX_LUT_ENTRIES];
    assert_eq!(
        generate_srgb_to_pq_lut(&mut out, MAX_LUT_ENTRIES, 1, PQ_MAX_NITS, hdr()),
        Ok(MAX_LUT_ENTRIES)
    );
    assert_eq!(out[0], 0);
    assert_eq!(out[MAX_LUT_ENTRIES - 1], LUT_MAX_VALUE);
    assert_eq!(validate_lut(&out, 1), Ok(MAX_LUT_ENTRIES));
    // 100-nit SDR white mapped into PQ: public ST2084 signal at
    // 100/10000 nits is ~0.508078 -> ~33297/65535. Pin known point
    // within tight quantization tolerance and ensure not full scale.
    let mut low = [0u16; 256];
    assert_eq!(
        generate_srgb_to_pq_lut(&mut low, 256, 1, 100, hdr()),
        Ok(256)
    );
    assert_eq!(validate_lut(&low, 1), Ok(256));
    assert_eq!(low[0], 0);
    let last = low[255];
    assert!(
        (33_290..=33_305).contains(&last),
        "100-nit PQ top 16-bit code {last} out of public range"
    );
    assert!(last < LUT_MAX_VALUE);
    // Same byte output on repeat (deterministic).
    let mut again = [0u16; 256];
    assert_eq!(
        generate_srgb_to_pq_lut(&mut again, 256, 1, 100, hdr()),
        Ok(256)
    );
    assert_eq!(low, again);

    // 3-channel interleaved output repeats the same ramp and validates.
    let mut rgb = [0u16; 3 * 64];
    assert_eq!(generate_srgb_to_pq_lut(&mut rgb, 64, 3, 100, hdr()), Ok(64));
    assert_eq!(validate_lut(&rgb, 3), Ok(64));
    let mut i = 0;
    while i < 64 {
        assert_eq!(rgb[i * 3], rgb[i * 3 + 1]);
        assert_eq!(rgb[i * 3 + 1], rgb[i * 3 + 2]);
        i += 1;
    }
    // Degenerate 2-entry 10000-nit ramp is exactly the endpoints.
    let mut two = [9u16; 2];
    assert_eq!(
        generate_srgb_to_pq_lut(&mut two, 2, 1, PQ_MAX_NITS, hdr()),
        Ok(2)
    );
    assert_eq!(two, [0, LUT_MAX_VALUE]);
}

#[test]
fn gamma_pq_white_policy_monotonic() {
    // Higher white_nits raises the top code; each build stays monotone.
    let mut prev_top = 0u16;
    for nits in [1u32, 80, 100, 203, 500, PQ_MAX_NITS] {
        let mut lut = [0u16; 128];
        assert_eq!(
            generate_srgb_to_pq_lut(&mut lut, 128, 1, nits, hdr()),
            Ok(128)
        );
        assert_eq!(validate_lut(&lut, 1), Ok(128));
        assert_eq!(lut[0], 0);
        assert!(lut[127] >= prev_top, "white {nits} top regressed");
        prev_top = lut[127];
    }
    assert_eq!(prev_top, LUT_MAX_VALUE);
}

#[test]
fn gamma_range_codes_and_8bit_limited_full_exact() {
    assert_eq!(limited_range_codes(CscBpc::Bpc8), (16, 235, 255));
    assert_eq!(limited_range_codes(CscBpc::Bpc10), (64, 940, 1023));
    assert_eq!(limited_range_codes(CscBpc::Bpc12), (256, 3760, 4095));

    let mut l2f = [0u16; 256];
    assert_eq!(
        generate_range_lut(&mut l2f, 256, 1, RangeMapping::LimitedToFull, CscBpc::Bpc8),
        Ok(256)
    );
    assert_eq!(validate_lut(&l2f, 1), Ok(256));
    // Superblack [0..=16) clamps to 0; nominal 16 maps to 0.
    let mut i = 0;
    while i <= 16 {
        assert_eq!(l2f[i], 0, "limited->full entry {i} not clamped black");
        i += 1;
    }
    assert!(l2f[17] > 0);
    // Nominal 235 maps to full white; reserved headroom clamps to 65535.
    while i < 256 {
        if i >= 235 {
            assert_eq!(l2f[i], LUT_MAX_VALUE, "entry {i} not clamped white");
        } else {
            assert!(l2f[i] < LUT_MAX_VALUE);
        }
        i += 1;
    }

    let mut f2l = [0u16; 256];
    assert_eq!(
        generate_range_lut(&mut f2l, 256, 1, RangeMapping::FullToLimited, CscBpc::Bpc8),
        Ok(256)
    );
    assert_eq!(validate_lut(&f2l, 1), Ok(256));
    assert_eq!(f2l[0], 4112); // round(16/255 * 65535)
    assert_eq!(f2l[255], 60395); // round(235/255 * 65535)
                                 // Every output stays within nominal limited range (headroom unused).
    let mut j = 0;
    while j < 256 {
        assert!(f2l[j] >= 4112 && f2l[j] <= 60395);
        if j > 0 {
            assert!(f2l[j] >= f2l[j - 1]);
        }
        j += 1;
    }
    // 2-entry degenerate ramp still respects endpoints.
    let mut two = [0u16; 2];
    assert_eq!(
        generate_range_lut(&mut two, 2, 1, RangeMapping::FullToLimited, CscBpc::Bpc8),
        Ok(2)
    );
    assert_eq!(two, [4112, 60395]);
    assert_eq!(
        generate_range_lut(&mut two, 2, 1, RangeMapping::LimitedToFull, CscBpc::Bpc8),
        Ok(2)
    );
    assert_eq!(two, [0, LUT_MAX_VALUE]);
}

#[test]
fn gamma_range_10_and_12_bpc_monotone_and_headroom() {
    let mut l10 = [0u16; 1024];
    assert_eq!(
        generate_range_lut(
            &mut l10,
            1024,
            1,
            RangeMapping::LimitedToFull,
            CscBpc::Bpc10
        ),
        Ok(1024)
    );
    assert_eq!(validate_lut(&l10, 1), Ok(1024));
    assert_eq!(l10[0], 0);
    assert_eq!(l10[64], 0);
    assert!(l10[65] > 0);
    assert_eq!(l10[940], LUT_MAX_VALUE);
    assert_eq!(l10[1023], LUT_MAX_VALUE);

    let mut f10 = [0u16; 1024];
    assert_eq!(
        generate_range_lut(
            &mut f10,
            1024,
            1,
            RangeMapping::FullToLimited,
            CscBpc::Bpc10
        ),
        Ok(1024)
    );
    assert_eq!(validate_lut(&f10, 1), Ok(1024));
    assert!((4098..=4102).contains(&f10[0]), "10bpc black {}", f10[0]);
    assert!(
        (60_200..=60_240).contains(&f10[1023]),
        "10bpc white {}",
        f10[1023]
    );
    assert!(f10[0] < f10[1023]);

    let mut l12 = [0u16; 1024];
    assert_eq!(
        generate_range_lut(
            &mut l12,
            1024,
            1,
            RangeMapping::LimitedToFull,
            CscBpc::Bpc12
        ),
        Ok(1024)
    );
    assert_eq!(validate_lut(&l12, 1), Ok(1024));
    assert_eq!(l12[0], 0);
    assert_eq!(l12[1023], LUT_MAX_VALUE);

    let mut f12 = [0u16; 1024];
    assert_eq!(
        generate_range_lut(
            &mut f12,
            1024,
            1,
            RangeMapping::FullToLimited,
            CscBpc::Bpc12
        ),
        Ok(1024)
    );
    assert_eq!(validate_lut(&f12, 1), Ok(1024));
    assert!((4090..=4105).contains(&f12[0]), "12bpc black {}", f12[0]);
    assert!(
        (60_150..=60_190).contains(&f12[1023]),
        "12bpc white {}",
        f12[1023]
    );
}

#[test]
fn gamma_range_lut_channels_and_shape_errors() {
    let mut rgb = [0xAAAAu16; 3 * 32];
    assert_eq!(
        generate_range_lut(&mut rgb, 32, 3, RangeMapping::LimitedToFull, CscBpc::Bpc8),
        Ok(32)
    );
    assert_eq!(validate_lut(&rgb, 3), Ok(32));
    let mut i = 0;
    while i < 32 {
        assert_eq!(rgb[i * 3], rgb[i * 3 + 1]);
        assert_eq!(rgb[i * 3 + 1], rgb[i * 3 + 2]);
        i += 1;
    }
    let mut out = [0u16; 8];
    assert_eq!(
        generate_range_lut(&mut out, 4, 0, RangeMapping::LimitedToFull, CscBpc::Bpc8),
        Err(GammaError::Lut(LutError::BadChannels))
    );
    assert_eq!(
        generate_range_lut(&mut out, 1, 1, RangeMapping::FullToLimited, CscBpc::Bpc8),
        Err(GammaError::Lut(LutError::TooLong))
    );
    assert_eq!(
        generate_range_lut(
            &mut out[..2],
            4,
            1,
            RangeMapping::FullToLimited,
            CscBpc::Bpc8
        ),
        Err(GammaError::Lut(LutError::TooLong))
    );
    assert_eq!(
        generate_range_lut(
            &mut out,
            MAX_LUT_ENTRIES + 1,
            1,
            RangeMapping::LimitedToFull,
            CscBpc::Bpc8
        ),
        Err(GammaError::Lut(LutError::TooLong))
    );
}

#[test]
fn wi8_validated_lut_plan_pipeline_and_validation_gate() {
    // Identity plan passes validate_lut, exact endpoints + monotonic.
    let mut out = [0u16; 32 * 3];
    assert_eq!(generate_identity_lut_plan(&mut out, 32, 3), Ok(32));
    let slice = &out[..32 * 3];
    assert_eq!(validate_gamma_lut(slice, 3), Ok(32));
    assert_eq!((slice[0], slice[3 * 31]), (0, LUT_MAX_VALUE));
    for c in 0..3 {
        let mut prev = 0u16;
        for i in 0..32 {
            let v = slice[i * 3 + c];
            assert!(v >= prev);
            prev = v;
        }
    }
    // sRGB->PQ plan: SDR sink refused; white_nits bounds; HDR sink succeeds.
    assert_eq!(
        generate_srgb_to_pq_lut_plan(&mut out, 32, 3, 100, no_hdr()),
        Err(GammaError::UnsupportedBySink)
    );
    assert_eq!(
        generate_srgb_to_pq_lut_plan(&mut out, 32, 3, 0, hdr()),
        Err(GammaError::InvalidWhiteNits)
    );
    assert_eq!(
        generate_srgb_to_pq_lut_plan(&mut out, 32, 3, 10_001, hdr()),
        Err(GammaError::InvalidWhiteNits)
    );
    assert_eq!(
        generate_srgb_to_pq_lut_plan(&mut out, 32, 3, 100, hdr()),
        Ok(32)
    );
    let pq = &out[..32 * 3];
    assert_eq!(validate_gamma_lut(pq, 3), Ok(32));
    assert_eq!(pq[0], 0);
    let mut prev = 0u16;
    for i in 0..32 {
        assert!(pq[i * 3 + 1] >= prev);
        prev = pq[i * 3 + 1];
    }
    // Range plan clamped + validated both directions.
    assert_eq!(
        generate_range_lut_plan(&mut out, 32, 3, RangeMapping::LimitedToFull, CscBpc::Bpc10),
        Ok(32)
    );
    assert_eq!(validate_gamma_lut(&out[..32 * 3], 3), Ok(32));
    assert_eq!(out[0], 0);
    assert_eq!(out[3 * 31], LUT_MAX_VALUE);
    assert_eq!(
        generate_range_lut_plan(&mut out, 32, 3, RangeMapping::FullToLimited, CscBpc::Bpc12),
        Ok(32)
    );
    assert_eq!(validate_gamma_lut(&out[..32 * 3], 3), Ok(32));
    // Shape errors propagate fail-closed.
    assert_eq!(
        generate_identity_lut_plan(&mut out, 1, 3),
        Err(GammaError::Lut(LutError::TooLong))
    );
    assert_eq!(
        generate_identity_lut_plan(&mut out, 32, 0),
        Err(GammaError::Lut(LutError::BadChannels))
    );
    assert_eq!(
        generate_identity_lut_plan(&mut out, 32, 5),
        Err(GammaError::Lut(LutError::BadChannels))
    );
    // Mutant gate: validate_gamma_lut must reject a non-monotonic ramp
    // (dropping the validate_lut gate in the store pipeline fails this).
    let bad = [0u16, 10, 20, 5, 30, 40];
    assert_eq!(
        validate_gamma_lut(&bad, 2),
        Err(GammaError::Lut(LutError::NotMonotonic))
    );
    assert_eq!(
        validate_gamma_lut(&[], 3),
        Err(GammaError::Lut(LutError::Empty))
    );
    // CSC presets only: generate_csc_preset validates the 21-bit envelope.
    assert!(generate_csc_preset(CscPreset::Bt2020Full12).is_ok());
}

#[test]
fn gamma_csc_presets_are_open_table_values_and_validated() {
    let cases = [
        (CscPreset::Identity, &CSC_IDENTITY),
        (CscPreset::Bt601Limited, &CSC_601_LTD),
        (CscPreset::Bt601Full8, &CSC_601_FULL_8),
        (CscPreset::Bt601Full10, &CSC_601_FULL_10),
        (CscPreset::Bt601Full12, &CSC_601_FULL_12),
        (CscPreset::Bt709Limited, &CSC_709_LTD),
        (CscPreset::Bt709Full8, &CSC_709_FULL_8),
        (CscPreset::Bt709Full10, &CSC_709_FULL_10),
        (CscPreset::Bt709Full12, &CSC_709_FULL_12),
        (CscPreset::Bt2020Limited, &CSC_2020_LTD),
        (CscPreset::Bt2020Full8, &CSC_2020_FULL_8),
        (CscPreset::Bt2020Full10, &CSC_2020_FULL_10),
        (CscPreset::Bt2020Full12, &CSC_2020_FULL_12),
    ];
    for (preset, expected) in cases {
        assert_eq!(csc_preset_matrix(preset), expected);
        let generated = generate_csc_preset(preset).unwrap();
        assert_eq!(&generated, expected);
        assert_eq!(validate_csc(&generated), Ok(()));
    }
    // Selector equivalence with the existing open-table selector.
    let stds = [
        (Colorimetry::Bt601, CscPreset::Bt601Limited),
        (Colorimetry::Bt709, CscPreset::Bt709Limited),
        (Colorimetry::Bt2020, CscPreset::Bt2020Limited),
    ];
    for (std, limited) in stds {
        assert_eq!(
            csc_preset_matrix(limited),
            select_csc(CscInput::Yuv {
                std,
                range: CscRange::Limited,
                bpc: CscBpc::Bpc12,
            })
        );
    }
    // Identity passes RGB through and maps RGB white/black unchanged.
    let id = generate_csc_preset(CscPreset::Identity).unwrap();
    assert_eq!(
        apply_csc(&id, 0x10000, 0x20000, 0x30000),
        [0x10000, 0x20000, 0x30000]
    );
    let full = generate_csc_preset(CscPreset::Bt709Full10).unwrap();
    let white = apply_csc(&full, 0x8000, 0x10000, 0x8000);
    let black = apply_csc(&full, 0x8000, 0, 0x8000);
    for ch in white {
        assert!((0xF000..=0x11000).contains(&ch));
    }
    for ch in black {
        assert!((-0x1000..=0x1000).contains(&ch));
    }
}
