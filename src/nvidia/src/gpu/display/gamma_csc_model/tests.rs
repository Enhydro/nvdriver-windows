//! Tests for `gamma_csc_model` (`[A]` hand-built vectors, no VM/HW).
use super::super::color_cursor_model::{build_identity_lut, validate_lut, SinkHdrSupport};
use super::*;

fn hdr() -> SinkHdrSupport {
    SinkHdrSupport { hdr_static: true }
}

fn no_hdr() -> SinkHdrSupport {
    SinkHdrSupport { hdr_static: false }
}

#[test]
fn gamma_transfer_curves_endpoints_and_monotone() {
    use super::transfer::{pq_oetf, srgb_eotf};
    assert_eq!(srgb_eotf(0.0), 0.0);
    assert_eq!(srgb_eotf(1.0), 1.0);
    assert_eq!(pq_oetf(0.0), 0.0);
    assert_eq!(pq_oetf(1.0), 1.0);
    // Public sRGB midpoint: EOTF(0.5) ~= 0.21404.
    let mid = srgb_eotf(0.5);
    assert!((0.213..=0.215).contains(&mid), "sRGB EOTF(0.5) = {mid}");
    let mut prev = 0.0f32;
    let mut i = 0;
    while i <= 64 {
        let y = pq_oetf(i as f32 / 64.0);
        assert!(y >= prev, "PQ OETF decreased at {i}");
        assert!((0.0..=1.0).contains(&y));
        prev = y;
        i += 1;
    }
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

