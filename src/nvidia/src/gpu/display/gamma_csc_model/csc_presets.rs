//! Typed selection over the open FMT CSC preset table.
//!
//! Coefficients are reused verbatim as data from `color_cursor_model.rs`
//! (open `nvkms-evo3.c` preset table) — no new coefficients invented.
//! Offline `[A]` model only; no VM/HW.

use super::super::color_cursor_model::{
    validate_csc, CscError, CscMatrix, CSC_2020_FULL_10, CSC_2020_FULL_12, CSC_2020_FULL_8,
    CSC_2020_LTD, CSC_601_FULL_10, CSC_601_FULL_12, CSC_601_FULL_8, CSC_601_LTD, CSC_709_FULL_10,
    CSC_709_FULL_12, CSC_709_FULL_8, CSC_709_LTD, CSC_IDENTITY,
};

/// Typed selection over the already-cited open FMT CSC preset table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CscPreset {
    Identity,
    Bt601Limited,
    Bt601Full8,
    Bt601Full10,
    Bt601Full12,
    Bt709Limited,
    Bt709Full8,
    Bt709Full10,
    Bt709Full12,
    Bt2020Limited,
    Bt2020Full8,
    Bt2020Full10,
    Bt2020Full12,
}

/// Select a preset matrix from the open FMT table as data.
pub const fn csc_preset_matrix(preset: CscPreset) -> &'static CscMatrix {
    match preset {
        CscPreset::Identity => &CSC_IDENTITY,
        CscPreset::Bt601Limited => &CSC_601_LTD,
        CscPreset::Bt601Full8 => &CSC_601_FULL_8,
        CscPreset::Bt601Full10 => &CSC_601_FULL_10,
        CscPreset::Bt601Full12 => &CSC_601_FULL_12,
        CscPreset::Bt709Limited => &CSC_709_LTD,
        CscPreset::Bt709Full8 => &CSC_709_FULL_8,
        CscPreset::Bt709Full10 => &CSC_709_FULL_10,
        CscPreset::Bt709Full12 => &CSC_709_FULL_12,
        CscPreset::Bt2020Limited => &CSC_2020_LTD,
        CscPreset::Bt2020Full8 => &CSC_2020_FULL_8,
        CscPreset::Bt2020Full10 => &CSC_2020_FULL_10,
        CscPreset::Bt2020Full12 => &CSC_2020_FULL_12,
    }
}

/// Materialize and validate one CSC preset (all 12 entries must fall in
/// the signed 21-bit S5.16 envelope).
pub fn generate_csc_preset(preset: CscPreset) -> Result<CscMatrix, CscError> {
    let matrix = *csc_preset_matrix(preset);
    validate_csc(&matrix)?;
    Ok(matrix)
}
