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

pub mod csc_presets;
pub mod transfer;

pub use csc_presets::{csc_preset_matrix, generate_csc_preset, CscPreset};
use transfer::{pq_oetf, srgb_eotf};

use super::color_cursor_model::{
    validate_lut, CscBpc, LutError, SinkHdrSupport, LUT_MAX_VALUE, MAX_LUT_CHANNELS,
    MAX_LUT_ENTRIES,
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

/// Limited-range `(min_code, max_code, code_max)` tuple for a bit depth
/// (ITU-R BT.601/709/2020 nominal video range). Values are public specs.
pub const fn limited_range_codes(bpc: CscBpc) -> (u32, u32, u32) {
    match bpc {
        CscBpc::Bpc8 => (16, 235, 255),
        CscBpc::Bpc10 => (64, 940, 1023),
        CscBpc::Bpc12 => (256, 3760, 4095),
    }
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
/// The output is monotone by construction with exact endpoints.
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
    let written = out
        .get(..count)
        .ok_or(GammaError::Lut(LutError::TooLong))?;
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

#[cfg(test)]
#[path = "gamma_csc_model/csc/tests.rs"]
mod csc_tests;

#[cfg(test)]
#[path = "gamma_csc_model/range/tests.rs"]
mod range_tests;
