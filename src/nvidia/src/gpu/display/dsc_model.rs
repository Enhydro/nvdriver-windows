//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` Display Stream Compression
//! (DSC) feasibility planner. No PPS/register programming and no I/O.
//!
//! Public-spec derivations:
//! - VESA DSC 1.2a: `bits_per_pixel` is a 10-bit fixed-point value with
//!   four fractional bits (1/16 bpp steps), only values >= 6.0 bpp are
//!   allowed, and the PPS maximum is 63.9375 bpp. Slices per line split
//!   the picture width with ceiling rounding (the rightmost column is
//!   padded for transmission), and each constant-bit-rate slice chunk is
//!   `ceil(bits_per_pixel * slice_width / 8)` bytes (DSC 1.2a §3.9,
//!   §4.1, §4.2.2).
//! - VESA DP 1.4a: when DSC is enabled, FEC shall also be enabled
//!   (§2.7); RS(254, 250) FEC inserts 6 parity symbols per 250 link
//!   symbols and one FEC parity marker every 256 blocks, i.e. 1537
//!   overhead symbols per 64000 data symbols for both 1-lane and
//!   2/4-lane configurations (§2.2.1.4.2). DP1.x payload capacity comes
//!   from [`super::dp_link_model::available_mbps`].
//!
//! `DscCaps` comes from `nv_win_abi::rm_display_ctrl` (clean-room codec).
//! Its field semantics beyond the codec bytes are UNVERIFIED. The planner
//! keeps `format_mask` opaque: it refuses a zero or multi-bit mask, and
//! accepts only the caller-supplied single required-format bit so no
//! chroma-subsampling format is picked implicitly. All other cap fields
//! must be nonzero (fail-closed); buffer sizing, `bpp_precision` units,
//! panel-mandated slice counts/max slice width, and DP MST bandwidth
//! sharing are OPEN questions, not guessed here.
//!
//! Evidence: every row `[A]` static analysis only. No VM/HW execution.

use nv_win_abi::rm_display_ctrl::DscCaps;

use super::dp_link_model::{available_mbps, required_mbps, LinkRate};

/// Zero/unsupported sink `DscCaps` (all fields zero, `supported = false`).
/// Used as the matrix default so the DSC column is advisory and changes no
/// mode's existing feasibility (regression rule, WI-5).
pub const UNSUPPORTED_DSC_CAPS: DscCaps = DscCaps {
    supported: false,
    format_mask: 0,
    line_buf_kb: 0,
    rate_buf_kb: 0,
    bpp_precision: 0,
    max_slices: 0,
    line_buf_depth: 0,
};

/// Fractional bits in DSC's `bits_per_pixel` fixed-point value (DSC 1.2a
/// PPS `bits_per_pixel` has four fractional bits).
pub const DSC_BPP_FRACTION_BITS: u32 = 4;
/// Fixed-point scale for a whole bit per pixel: 16 units of 1/16 bpp.
pub const DSC_BPP_SCALE: u32 = 1 << DSC_BPP_FRACTION_BITS;
/// Minimum legal DSC bits per pixel, in 1/16 bpp units (6.0 bpp).
pub const DSC_MIN_BPP_X16: u32 = 6 * DSC_BPP_SCALE;
/// Maximum 10-bit PPS bits-per-pixel value: 1023 / 16 = 63.9375 bpp.
pub const DSC_MAX_PPS_BPP_X16: u32 = 1023;
/// Model cap on slices per line considered by the planner. DPCD slice
/// capabilities include 1/2/4/8/16 slices; larger values stay OPEN.
pub const DSC_MAX_MODEL_SLICES: u32 = 16;
/// FEC data symbols per 256-block (2/4-lane) or 128-block (1-lane) span.
pub const DSC_FEC_DATA_SYMBOLS: u64 = 64_000;
/// FEC data plus overhead symbols for the same span (256*250 data,
/// 256*6 parity + one marker = 1537 overhead; same ratio at 1 lane).
pub const DSC_FEC_TOTAL_SYMBOLS: u64 = 65_537;
/// Bytes per line chunk scale: 16 (1/16 bpp) * 8 (bits/byte) = 128.
const DSC_CHUNK_DEN: u64 = 128;

/// One progressive stream reduced to the fields the DSC planner needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DscMode {
    /// Active pixels per line (DSC PPS picture width, <= 16-bit).
    pub width: u32,
    /// Pixel clock in kHz (includes blanking, matching `dp_link_model`).
    pub pixel_clock_khz: u32,
    /// Uncompressed bits per pixel (e.g. 24 for RGB888).
    pub uncompressed_bpp: u32,
}

/// Link configuration under consideration for DSC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DscLink {
    pub rate: LinkRate,
    pub lanes: u8,
    /// Sink/source FEC capability. DSC over DP 1.4+ requires FEC.
    pub fec_supported: bool,
}

/// Why DSC planning produced no feasible stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DscInfeasibleReason {
    /// Zero/oversized width, clock, or uncompressed bpp.
    InvalidMode,
    /// Lane count is not 1, 2, or 4, or the link carries no payload.
    InvalidLink,
    /// Sink caps do not declare DSC support.
    UnsupportedBySink,
    /// A required DSC capability field is zero (fail-closed).
    IncompleteCaps,
    /// Sink declared more than one format bit; never pick one implicitly.
    AmbiguousFormatMask,
    /// Requested format bit is not a single bit matching the sink mask.
    UnsupportedFormat,
    /// DSC is required but the link/sink does not support mandatory FEC.
    FecUnavailable,
    /// Even the minimum DSC bpp at the maximum model slice count
    /// exceeds post-FEC link capacity.
    InsufficientBandwidth,
}

/// Feasible DSC selection (geometry/bpp only, never PPS bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DscSelection {
    pub slice_count: u32,
    /// Compressed bits per pixel in 1/16 bpp units (`bpp * 16`).
    pub bpp_x16: u32,
    /// Compressed stream payload at the selected slice/bpp (Mbps).
    pub required_mbps: u64,
    /// Link payload after mandatory FEC overhead (Mbps).
    pub dsc_capacity_mbps: u64,
    /// Raw 8b/10b link payload before FEC (Mbps).
    pub link_available_mbps: u64,
}

/// Planner verdict for one (mode, link, sink caps, format) input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DscVerdict {
    /// The uncompressed stream fits the link; DSC must stay off.
    UncompressedFits {
        required_mbps: u64,
        available_mbps: u64,
    },
    /// Uncompressed does not fit, and a DSC plan fits after FEC.
    DscRequiredFeasible(DscSelection),
    /// No feasible plan; fail closed.
    Infeasible(DscInfeasibleReason),
}

/// Post-FEC DSC payload capacity for a raw 8b/10b link payload.
/// Exact rational DP 1.4a FEC ratio `64000 / 65537`, truncated. Overflow
/// fails closed to zero capacity.
pub fn dsc_fec_capacity_mbps(link_payload_mbps: u64) -> u64 {
    match link_payload_mbps.checked_mul(DSC_FEC_DATA_SYMBOLS) {
        Some(v) => v / DSC_FEC_TOTAL_SYMBOLS,
        None => 0,
    }
}

/// Per-slice width for `slice_count` slices across `width` pixels:
/// `ceil(width / slice_count)` (DSC 1.2a §3.9 padding). Zero inputs or
/// overflow return `None`.
pub fn dsc_slice_width(width: u32, slice_count: u32) -> Option<u32> {
    if width == 0 || slice_count == 0 {
        return None;
    }
    Some(width.div_ceil(slice_count))
}

/// Constant-bit-rate chunk size for one slice of one line:
/// `ceil(bits_per_pixel * slice_width / 8)` bytes, with
/// `bpp_x16 = bits_per_pixel * 16` (DSC 1.2a §4.2.2).
pub fn dsc_slice_chunk_bytes(bpp_x16: u32, slice_width: u32) -> Option<u32> {
    if bpp_x16 == 0 || slice_width == 0 {
        return None;
    }
    let bits = u64::from(bpp_x16).checked_mul(u64::from(slice_width))?;
    let bytes = bits.div_ceil(DSC_CHUNK_DEN);
    u32::try_from(bytes).ok()
}

/// Compressed link payload in Mbps for a line-wide DSC stream. Uses the
/// same active-width-as-clock convention as `dp_link_model::required_mbps`
/// (ignoring horizontal blanking, so conservative), and includes slice
/// ceiling/padding overhead from [`dsc_slice_chunk_bytes`]. Rounds up.
pub fn dsc_required_mbps(
    pixel_clock_khz: u32,
    width: u32,
    slice_count: u32,
    bpp_x16: u32,
) -> Option<u64> {
    if pixel_clock_khz == 0 || width == 0 || slice_count == 0 || bpp_x16 == 0 {
        return None;
    }
    let slice_width = dsc_slice_width(width, slice_count)?;
    let chunk_bytes = dsc_slice_chunk_bytes(bpp_x16, slice_width)?;
    let line_bits = 8u64
        .checked_mul(u64::from(slice_count))?
        .checked_mul(u64::from(chunk_bytes))?;
    let numerator = line_bits.checked_mul(u64::from(pixel_clock_khz))?;
    let denominator = u64::from(width).checked_mul(1_000)?;
    if denominator == 0 {
        return None;
    }
    Some(numerator.div_ceil(denominator))
}

fn candidate_slice_counts() -> [u32; 5] {
    [1, 2, 4, 8, 16]
}

fn validate_caps(caps: &DscCaps, required_format_bit: u32) -> Result<(), DscInfeasibleReason> {
    if !caps.supported {
        return Err(DscInfeasibleReason::UnsupportedBySink);
    }
    if caps.format_mask == 0
        || caps.line_buf_kb == 0
        || caps.rate_buf_kb == 0
        || caps.bpp_precision == 0
        || caps.max_slices == 0
        || caps.line_buf_depth == 0
    {
        return Err(DscInfeasibleReason::IncompleteCaps);
    }
    if caps.format_mask.count_ones() != 1 {
        return Err(DscInfeasibleReason::AmbiguousFormatMask);
    }
    if required_format_bit == 0
        || required_format_bit.count_ones() != 1
        || caps.format_mask != required_format_bit
    {
        return Err(DscInfeasibleReason::UnsupportedFormat);
    }
    Ok(())
}

/// Plan whether a mode needs DSC and, if so, the best geometric DSC
/// selection that fits the link after mandatory FEC.
///
/// Uncompressed feasibility is checked first and ignores caps (so an
/// unsupported/zero `DscCaps` never changes an existing fit). Only when
/// uncompressed fails are caps, format, FEC, and DSC bandwidth checked.
/// `required_format_bit` is the caller-pinned single bit for the required
/// progressive format (normally RGB 4:4:4); its numeric meaning is
/// UNVERIFIED here and never guessed.
pub fn plan_dsc(
    mode: &DscMode,
    link: &DscLink,
    caps: &DscCaps,
    required_format_bit: u32,
) -> DscVerdict {
    if mode.width == 0
        || mode.width > u16::MAX as u32
        || mode.pixel_clock_khz == 0
        || mode.uncompressed_bpp == 0
        || mode.uncompressed_bpp > 48
    {
        return DscVerdict::Infeasible(DscInfeasibleReason::InvalidMode);
    }
    if link.lanes != 1 && link.lanes != 2 && link.lanes != 4 {
        return DscVerdict::Infeasible(DscInfeasibleReason::InvalidLink);
    }
    let link_available = available_mbps(link.rate, link.lanes);
    if link_available == 0 {
        return DscVerdict::Infeasible(DscInfeasibleReason::InvalidLink);
    }
    let uncompressed_required = required_mbps(mode.pixel_clock_khz, mode.uncompressed_bpp);
    if uncompressed_required <= link_available {
        return DscVerdict::UncompressedFits {
            required_mbps: uncompressed_required,
            available_mbps: link_available,
        };
    }
    if let Err(reason) = validate_caps(caps, required_format_bit) {
        return DscVerdict::Infeasible(reason);
    }
    if !link.fec_supported {
        return DscVerdict::Infeasible(DscInfeasibleReason::FecUnavailable);
    }
    let dsc_capacity = dsc_fec_capacity_mbps(link_available);
    if dsc_capacity == 0 {
        return DscVerdict::Infeasible(DscInfeasibleReason::InsufficientBandwidth);
    }
    let uncompressed_bpp_x16 = match mode.uncompressed_bpp.checked_mul(DSC_BPP_SCALE) {
        Some(v) => v,
        None => return DscVerdict::Infeasible(DscInfeasibleReason::InvalidMode),
    };
    let upper_bpp_x16 = uncompressed_bpp_x16.min(DSC_MAX_PPS_BPP_X16);
    if upper_bpp_x16 < DSC_MIN_BPP_X16 {
        return DscVerdict::Infeasible(DscInfeasibleReason::InsufficientBandwidth);
    }

    let slice_limit = caps.max_slices.min(DSC_MAX_MODEL_SLICES).min(mode.width);
    let mut best: Option<DscSelection> = None;
    for slice_count in candidate_slice_counts() {
        if slice_count > slice_limit {
            continue;
        }
        let mut bpp_x16 = upper_bpp_x16;
        loop {
            if let Some(required) =
                dsc_required_mbps(mode.pixel_clock_khz, mode.width, slice_count, bpp_x16)
            {
                if required <= dsc_capacity {
                    let candidate = DscSelection {
                        slice_count,
                        bpp_x16,
                        required_mbps: required,
                        dsc_capacity_mbps: dsc_capacity,
                        link_available_mbps: link_available,
                    };
                    best = Some(match best {
                        None => candidate,
                        Some(prev) => {
                            if candidate.bpp_x16 > prev.bpp_x16
                                || (candidate.bpp_x16 == prev.bpp_x16
                                    && candidate.slice_count < prev.slice_count)
                            {
                                candidate
                            } else {
                                prev
                            }
                        }
                    });
                    break;
                }
            }
            if bpp_x16 == DSC_MIN_BPP_X16 {
                break;
            }
            bpp_x16 -= 1;
        }
    }
    match best {
        Some(selection) => DscVerdict::DscRequiredFeasible(selection),
        None => DscVerdict::Infeasible(DscInfeasibleReason::InsufficientBandwidth),
    }
}

#[cfg(test)]
#[path = "dsc_model/tests.rs"]
mod tests;
