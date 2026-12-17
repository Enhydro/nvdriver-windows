//! Limited<->full range LUT tests for `gamma_csc_model` (`[A]`/`[V]`).
use super::super::color_cursor_model::{validate_lut, CscBpc, LutError};
use super::*;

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
