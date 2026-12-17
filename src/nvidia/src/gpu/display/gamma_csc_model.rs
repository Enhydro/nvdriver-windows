//! Pure gamma LUT + CSC preset generator (unwired, heap-free, no unsafe).
//!
//! [A] Offline model only: no register/MMIO emission and no KMD wiring.
//! `kernel-wddm/src/dxgk.rs` gamma handlers are deliberately untouched
//! (IMPL-16 owns their honest refusal seat).
//!
//! Public transfer references:
//! - sRGB / ITU-R BT.709 OETF/EOTF (public formula).
//! - SMPTE ST 2084 / ITU-R BT.2100 PQ OETF (public formula).
//! - ITU-R BT.601/709/2020 limited-range code tuples for 8/10/12 bpc.
//! - FMT CSC preset coefficients reused verbatim from
//!   `color_cursor_model.rs` (open `nvkms-evo3.c` table, values as data;
//!   no new coefficients invented).
//!
//! The transfer curves use deterministic f32 arithmetic with a local
//! log2/exp2 polynomial implementation because `core` has no `powf`. As
//! with `color_cursor_model.rs`, any future kernel use must build at
//! PASSIVE_LEVEL with extended processor state saved or precompute offline
//! (`docs/KERNEL_COMPAT.md`). UNVERIFIED on hardware; no VM/HW execution.

use super::color_cursor_model::{
    validate_csc, validate_lut, CscBpc, CscError, CscMatrix, LutError, SinkHdrSupport,
    CSC_2020_FULL_10, CSC_2020_FULL_12, CSC_2020_FULL_8, CSC_2020_LTD, CSC_601_FULL_10,
    CSC_601_FULL_12, CSC_601_FULL_8, CSC_601_LTD, CSC_709_FULL_10, CSC_709_FULL_12, CSC_709_FULL_8,
    CSC_709_LTD, CSC_IDENTITY, LUT_MAX_VALUE, MAX_LUT_CHANNELS, MAX_LUT_ENTRIES,
};

/// PQ normalized peak luminance at 16-bit full scale (SMPTE ST 2084).
pub const PQ_MAX_NITS: u32 = 10_000;

/// Generator failures (NOT numeric status; the KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GammaError {
    /// Sink did not declare HDR static support; PQ target is refused.
    UnsupportedBySink,
    /// SDR white luminance mapping is outside `1..=PQ_MAX_NITS`.
    InvalidWhiteNits,
    /// LUT shape/buffer violation, reusing the existing error classes.
    Lut(LutError),
}

/// Range conversion direction for [`generate_range_lut`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RangeMapping {
    /// Expand limited-range input codes to full range, clamping reserved
    /// superblack/headroom inputs to the nominal endpoints.
    LimitedToFull,
    /// Compress full range into limited-range output, leaving reserved
    /// headroom codes unused.
    FullToLimited,
}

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

/// Limited-range `(min_code, max_code, code_max)` tuple for a bit depth
/// (ITU-R BT.601/709/2020 nominal video range). Values are public specs.
pub const fn limited_range_codes(bpc: CscBpc) -> (u32, u32, u32) {
    match bpc {
        CscBpc::Bpc8 => (16, 235, 255),
        CscBpc::Bpc10 => (64, 940, 1023),
        CscBpc::Bpc12 => (256, 3760, 4095),
    }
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

fn check_shape(out: &[u16], entries: usize, channels: usize) -> Result<(), LutError> {
    if channels == 0 || channels > MAX_LUT_CHANNELS {
        return Err(LutError::BadChannels);
    }
    if !(2..=MAX_LUT_ENTRIES).contains(&entries) {
        return Err(LutError::TooLong);
    }
    match entries.checked_mul(channels) {
        Some(n) if n <= out.len() => Ok(()),
        _ => Err(LutError::TooLong),
    }
}

fn fill_lut<F>(
    out: &mut [u16],
    entries: usize,
    channels: usize,
    mut value_at: F,
) -> Result<usize, LutError>
where
    F: FnMut(usize) -> u16,
{
    check_shape(out, entries, channels)?;
    let mut i = 0;
    while i < entries {
        let value = value_at(i);
        let base = i * channels;
        let mut c = 0;
        while c < channels {
            match out.get_mut(base + c) {
                Some(slot) => *slot = value,
                None => return Err(LutError::TooLong),
            }
            c += 1;
        }
        i += 1;
    }
    Ok(entries)
}

// --- Transfer-curve math (deterministic f32, no std powf) ----------------

fn ln_mantissa(m: f32) -> f32 {
    // m in [0.707..1.414]: z = (m-1)/(m+1) has |z| <= 0.172, so the
    // atanh series converges quickly.
    let z = (m - 1.0) / (m + 1.0);
    let z2 = z * z;
    let mut term = z;
    let mut sum = z;
    let mut denom = 3.0f32;
    let mut i = 0;
    while i < 8 {
        term *= z2;
        sum += term / denom;
        denom += 2.0;
        i += 1;
    }
    2.0 * sum
}

fn log2_f32(x: f32) -> f32 {
    if x <= 0.0 {
        return f32::NEG_INFINITY;
    }
    let bits = x.to_bits();
    let mut exp = ((bits >> 23) & 0xff) as i32 - 127;
    let mantissa = f32::from_bits((bits & 0x007f_ffff) | 0x3f80_0000);
    let mut m = mantissa;
    if m > core::f32::consts::SQRT_2 {
        m *= 0.5;
        exp += 1;
    }
    (exp as f32) + ln_mantissa(m) * core::f32::consts::LOG2_E
}

fn exp2_f32(y: f32) -> f32 {
    if y <= -126.0 {
        return 0.0;
    }
    if y >= 127.0 {
        return f32::MAX;
    }
    let mut k = y as i32;
    if (k as f32) > y {
        k -= 1;
    }
    let frac = y - (k as f32);
    let u = frac * core::f32::consts::LN_2;
    let mut sum = 1.0f32;
    let mut term = 1.0f32;
    let mut n = 1u32;
    while n <= 8 {
        term = term * u / (n as f32);
        sum += term;
        n += 1;
    }
    let scale = f32::from_bits(((k + 127) as u32) << 23);
    sum * scale
}

fn pow_f32(x: f32, p: f32) -> f32 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    exp2_f32(log2_f32(x) * p)
}

fn srgb_eotf(e: f32) -> f32 {
    if e <= 0.0 {
        0.0
    } else if e >= 1.0 {
        1.0
    } else if e <= 0.04045 {
        e / 12.92
    } else {
        pow_f32((e + 0.055) / 1.055, 2.4)
    }
}

fn pq_oetf(y: f32) -> f32 {
    // SMPTE ST 2084 / ITU-R BT.2100 inverse EOTF (OETF), normalized so
    // Y = 1.0 corresponds to PQ_MAX_NITS.
    const M1: f32 = 2610.0 / 16384.0;
    const M2: f32 = 2523.0 / 32.0;
    const C1: f32 = 3424.0 / 4096.0;
    const C2: f32 = 2413.0 / 128.0;
    const C3: f32 = 2392.0 / 128.0;
    if y <= 0.0 {
        return 0.0;
    }
    if y >= 1.0 {
        return 1.0;
    }
    let ym1 = pow_f32(y, M1);
    let num = C1 + C2 * ym1;
    let den = 1.0 + C3 * ym1;
    pow_f32(num / den, M2).clamp(0.0, 1.0)
}

// --- Gamma LUT generators -------------------------------------------------

/// Generate an identity 16-bit LUT (exact linear ramp with exact endpoints).
pub fn generate_identity_lut(
    out: &mut [u16],
    entries: usize,
    channels: usize,
) -> Result<usize, GammaError> {
    fill_lut(out, entries, channels, |i| {
        if i + 1 >= entries {
            LUT_MAX_VALUE
        } else {
            ((i as u32 * LUT_MAX_VALUE as u32) / (entries as u32 - 1)) as u16
        }
    })
    .map_err(GammaError::Lut)
}

/// Generate an sRGB-code -> PQ-code ramp (normalized input sRGB code in,
/// 16-bit PQ signal out), quantized to 16 bits. The SDR white mapping is
/// a caller policy in nits (`1..=PQ_MAX_NITS`) so no platform default is
/// invented. Sink-gated: refused first when the sink declares no HDR.
/// Floor of the output is monotone by construction and endpoints are exact.
pub fn generate_srgb_to_pq_lut(
    out: &mut [u16],
    entries: usize,
    channels: usize,
    white_nits: u32,
    sink: SinkHdrSupport,
) -> Result<usize, GammaError> {
    if !sink.hdr_static {
        return Err(GammaError::UnsupportedBySink);
    }
    if white_nits == 0 || white_nits > PQ_MAX_NITS {
        return Err(GammaError::InvalidWhiteNits);
    }
    check_shape(out, entries, channels).map_err(GammaError::Lut)?;
    let denom = (entries - 1) as f32;
    let white_scale = white_nits as f32 / PQ_MAX_NITS as f32;
    let mut prev: u16 = 0;
    fill_lut(out, entries, channels, |i| {
        let value = if i == 0 {
            0
        } else if i + 1 >= entries && white_nits == PQ_MAX_NITS {
            LUT_MAX_VALUE
        } else {
            let code = i as f32 / denom;
            let linear = srgb_eotf(code) * white_scale;
            let pq = pq_oetf(linear);
            let quantized = (pq * LUT_MAX_VALUE as f32 + 0.5) as u16;
            if quantized < prev {
                prev
            } else {
                quantized
            }
        };
        prev = value;
        value
    })
    .map_err(GammaError::Lut)
}

/// Generate a limited<->full range mapping LUT for `bpc` nominal codes.
/// `LimitedToFull` clamps reserved superblack/headroom inputs to the
/// nominal endpoints; `FullToLimited` leaves reserved headroom unused.
pub fn generate_range_lut(
    out: &mut [u16],
    entries: usize,
    channels: usize,
    mapping: RangeMapping,
    bpc: CscBpc,
) -> Result<usize, GammaError> {
    check_shape(out, entries, channels).map_err(GammaError::Lut)?;
    let (min_code, max_code, code_max) = limited_range_codes(bpc);
    let den = (entries - 1) as i64;
    match mapping {
        RangeMapping::LimitedToFull => {
            let span = (max_code as i64 - min_code as i64) * den;
            fill_lut(out, entries, channels, |i| {
                let num = i as i64 * code_max as i64 - min_code as i64 * den;
                let clamped = if num <= 0 {
                    0
                } else if num >= span {
                    span
                } else {
                    num
                };
                ((clamped * LUT_MAX_VALUE as i64 + span / 2) / span) as u16
            })
            .map_err(GammaError::Lut)
        }
        RangeMapping::FullToLimited => {
            let denom = den * code_max as i64;
            let span = max_code as i64 - min_code as i64;
            fill_lut(out, entries, channels, |i| {
                let num = min_code as i64 * den + i as i64 * span;
                ((num * LUT_MAX_VALUE as i64 + denom / 2) / denom) as u16
            })
            .map_err(GammaError::Lut)
        }
    }
}

/// Validates a generated interleaved LUT through the shared monotonicity
/// gate (`color_cursor_model::validate_lut`) and returns its entry count.
/// Every WI-8 store plan must pass this before publication; a non-monotonic
/// or malformed buffer maps to [`GammaError::Lut`].
pub fn validate_gamma_lut(samples: &[u16], channels: usize) -> Result<usize, GammaError> {
    validate_lut(samples, channels).map_err(GammaError::Lut)
}

fn finish_lut_plan(
    out: &mut [u16],
    entries: usize,
    channels: usize,
    generated: Result<usize, GammaError>,
) -> Result<usize, GammaError> {
    let n = generated?;
    if n != entries {
        return Err(GammaError::Lut(LutError::TooLong));
    }
    let count = entries
        .checked_mul(channels)
        .ok_or(GammaError::Lut(LutError::TooLong))?;
    let written = out.get(..count).ok_or(GammaError::Lut(LutError::TooLong))?;
    validate_gamma_lut(written, channels)?;
    Ok(entries)
}

/// Identity LUT generator + mandatory `validate_lut` gate (store pipeline).
pub fn generate_identity_lut_plan(
    out: &mut [u16],
    entries: usize,
    channels: usize,
) -> Result<usize, GammaError> {
    let generated = generate_identity_lut(out, entries, channels);
    finish_lut_plan(out, entries, channels, generated)
}

/// sRGB→PQ LUT generator + mandatory `validate_lut` gate (host/core use;
/// kernel PQ generation stays refused pre-OPEN-Q7).
pub fn generate_srgb_to_pq_lut_plan(
    out: &mut [u16],
    entries: usize,
    channels: usize,
    white_nits: u32,
    sink: SinkHdrSupport,
) -> Result<usize, GammaError> {
    let generated = generate_srgb_to_pq_lut(out, entries, channels, white_nits, sink);
    finish_lut_plan(out, entries, channels, generated)
}

/// Limited↔full range LUT generator + mandatory `validate_lut` gate.
pub fn generate_range_lut_plan(
    out: &mut [u16],
    entries: usize,
    channels: usize,
    mapping: RangeMapping,
    bpc: CscBpc,
) -> Result<usize, GammaError> {
    let generated = generate_range_lut(out, entries, channels, mapping, bpc);
    finish_lut_plan(out, entries, channels, generated)
}

#[cfg(test)]
#[path = "gamma_csc_model/tests.rs"]
mod tests;
