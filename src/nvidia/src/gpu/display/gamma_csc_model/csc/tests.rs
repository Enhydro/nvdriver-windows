//! CSC preset tests for `gamma_csc_model::csc_presets` (`[A]`/`[V]`, offline).
use super::{csc_preset_matrix, generate_csc_preset, CscPreset};
use crate::gpu::display::color_cursor_model::{
    apply_csc, select_csc, validate_csc, Colorimetry, CscBpc, CscInput, CscRange, CSC_2020_FULL_10,
    CSC_2020_FULL_12, CSC_2020_FULL_8, CSC_2020_LTD, CSC_601_FULL_10, CSC_601_FULL_12,
    CSC_601_FULL_8, CSC_601_LTD, CSC_709_FULL_10, CSC_709_FULL_12, CSC_709_FULL_8, CSC_709_LTD,
    CSC_IDENTITY,
};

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
