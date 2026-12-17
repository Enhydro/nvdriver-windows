//! Pure custom display timing validator and bounded `ModeList` merger.
//!
//! Clean-room `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free model. It validates an
//! explicit DTD-style timing (active/blank/sync geometry, progressive-only) against the
//! existing DP link-capacity and mode-change matrix contracts, then deduplicates the
//! validated mode into the existing `<=64` `mode_list::ModeList`.
//!
//! Evidence **[A]**: VESA E-EDID detailed-timing field semantics (active/blank/front/sync,
//! progressive-only rule shared with `modeset_matrix_model`), DP payload oracle
//! `required_mbps = pixel_clock_khz * bpp / 1000` and 8b/10b capacity
//! `available_mbps = raw_rate * lanes * 4/5` from `dp_link_model`, and the EVO u16 raster
//! bounds from `modeset_matrix_model::raster_from_dtd`. The 540 Hz upper refresh ceiling is
//! the model policy ceiling already used by `mpo_model::VrrRange` / `vrr_gsync`; it is not a
//! hardware-limit claim. **[V]** offline host tests only; this module is unwired and performs
//! no register/DDI/RM action.
//!
//! Scope is validator-only: no CVT-RB generator is provided because a guessed formula would
//! not be acceptable (OPEN: pin a public VESA CVT reference before adding generation).
//! Unknown future timing contracts fail closed via a typed error rather than clamping.

use super::dp_link_model::{available_mbps, required_mbps};
use super::dp_stream_params::DpStreamError;
use super::edid::DetailedTiming;
use super::mode_list::{Mode, ModeList, ModeSource};
use super::modeset_matrix_model::{evaluate_mode_link, InfeasibleReason, MatrixMode};

mod types;
pub use types::*;

#[cfg(test)]
#[path = "custom_timing_model/tests.rs"]
mod tests;

/// Validate timing geometry and compute total raster + refresh rate.
pub fn validate_timing_geometry(
    timing: &CustomTiming,
) -> Result<TimingGeometry, CustomTimingError> {
    if timing.interlaced {
        return Err(CustomTimingError::Interlaced);
    }
    if timing.hactive == 0 || timing.vactive == 0 {
        return Err(CustomTimingError::ZeroActiveArea);
    }
    if timing.pixel_clock_khz == 0 {
        return Err(CustomTimingError::ZeroPixelClock);
    }
    if timing.hblank == 0 || timing.vblank == 0 {
        return Err(CustomTimingError::ZeroBlanking);
    }
    if timing.hsync_width == 0 || timing.vsync_width == 0 {
        return Err(CustomTimingError::ZeroSyncWidth);
    }
    let hsync_end = timing
        .hsync_offset
        .checked_add(timing.hsync_width)
        .ok_or(CustomTimingError::TotalOverflow)?;
    if hsync_end > timing.hblank {
        return Err(CustomTimingError::SyncExceedsBlanking);
    }
    let vsync_end = timing
        .vsync_offset
        .checked_add(timing.vsync_width)
        .ok_or(CustomTimingError::TotalOverflow)?;
    if vsync_end > timing.vblank {
        return Err(CustomTimingError::SyncExceedsBlanking);
    }
    let htotal = timing
        .hactive
        .checked_add(timing.hblank)
        .ok_or(CustomTimingError::TotalOverflow)?;
    let vtotal = timing
        .vactive
        .checked_add(timing.vblank)
        .ok_or(CustomTimingError::TotalOverflow)?;
    if timing.hactive > MAX_RASTER_COORD
        || timing.vactive > MAX_RASTER_COORD
        || htotal > MAX_RASTER_COORD
        || vtotal > MAX_RASTER_COORD
    {
        return Err(CustomTimingError::RasterTooLarge);
    }
    // htotal/vtotal are nonzero and bounded by u16::MAX.
    let pixels_per_frame = (htotal as u64) * (vtotal as u64);
    // pixel_clock_khz is kHz; millihz = kHz * 1_000_000 / pixels.
    let numerator = (timing.pixel_clock_khz as u64) * 1_000_000;
    let refresh_millihz_u64 = numerator / pixels_per_frame;
    if refresh_millihz_u64 == 0 {
        return Err(CustomTimingError::RefreshTooLow);
    }
    if refresh_millihz_u64 > u64::from(MAX_REFRESH_HZ) * 1_000 {
        return Err(CustomTimingError::RefreshAboveCeiling);
    }
    let refresh_hz_u64 = refresh_millihz_u64 / 1_000;
    if refresh_hz_u64 == 0 {
        return Err(CustomTimingError::RefreshTooLow);
    }
    // Bounded above by MAX_REFRESH_HZ, so these casts cannot truncate.
    Ok(TimingGeometry {
        htotal,
        vtotal,
        refresh_hz: refresh_hz_u64 as u32,
        refresh_millihz: refresh_millihz_u64 as u32,
    })
}

fn geometry_to_dtd(timing: &CustomTiming) -> DetailedTiming {
    DetailedTiming {
        pixel_clock_khz: timing.pixel_clock_khz,
        hactive: timing.hactive,
        hblank: timing.hblank,
        hsync_offset: timing.hsync_offset,
        hsync_width: timing.hsync_width,
        hsync_positive: timing.hsync_positive,
        vactive: timing.vactive,
        vblank: timing.vblank,
        vsync_offset: timing.vsync_offset,
        vsync_width: timing.vsync_width,
        vsync_positive: timing.vsync_positive,
        interlaced: false,
        hsize_mm: 0,
        vsize_mm: 0,
    }
}

/// Validate a custom timing against a concrete DP link + bpp using the
/// mode-change matrix feasibility rules (`modeset_matrix_model`).
pub fn validate_custom_timing(
    timing: &CustomTiming,
    link: &CustomLink,
) -> Result<ValidatedCustomTiming, CustomTimingError> {
    let geometry = validate_timing_geometry(timing)?;
    if !matches!(link.lanes, 1 | 2 | 4) {
        return Err(CustomTimingError::InvalidLaneCount);
    }
    if !SUPPORTED_BPP.contains(&link.bpp) {
        return Err(CustomTimingError::InvalidPixelFormat);
    }
    let required = required_mbps(timing.pixel_clock_khz, link.bpp);
    let available = available_mbps(link.rate, link.lanes);
    if required > available {
        return Err(CustomTimingError::LinkBandwidthExceeded {
            required_mbps: required,
            available_mbps: available,
        });
    }
    let dtd = geometry_to_dtd(timing);
    let matrix_mode = MatrixMode {
        width: timing.hactive,
        height: timing.vactive,
        h_total: geometry.htotal,
        v_total: geometry.vtotal,
        pixel_clock_khz: timing.pixel_clock_khz,
        interlaced: false,
        preferred: false,
    };
    let feasibility =
        evaluate_mode_link(0, &matrix_mode, Some(&dtd), link.rate, link.lanes, link.bpp);
    if let Some(reason) = feasibility.reason {
        return Err(match reason {
            InfeasibleReason::Interlaced => CustomTimingError::Interlaced,
            InfeasibleReason::InvalidTiming => CustomTimingError::InvalidTiming,
            InfeasibleReason::InsufficientBandwidth => CustomTimingError::LinkBandwidthExceeded {
                required_mbps: feasibility.required_mbps,
                available_mbps: feasibility.available_mbps,
            },
            InfeasibleReason::StreamCalcFailed => CustomTimingError::StreamParamsRejected(
                feasibility
                    .stream_error
                    .unwrap_or(DpStreamError::InvalidInput),
            ),
            InfeasibleReason::UnsupportedRaster => CustomTimingError::UnsupportedRaster,
        });
    }
    let stream = feasibility
        .stream
        .ok_or(CustomTimingError::StreamParamsRejected(
            DpStreamError::InvalidInput,
        ))?;
    let raster = feasibility
        .raster
        .ok_or(CustomTimingError::UnsupportedRaster)?;
    let mode = Mode {
        width: timing.hactive,
        height: timing.vactive,
        refresh_hz: geometry.refresh_hz,
        pixel_clock_khz: timing.pixel_clock_khz,
        hsync_positive: timing.hsync_positive,
        vsync_positive: timing.vsync_positive,
        interlaced: false,
        preferred: false,
        source: ModeSource::Custom,
    };
    Ok(ValidatedCustomTiming {
        mode,
        geometry,
        required_mbps: feasibility.required_mbps,
        available_mbps: feasibility.available_mbps,
        stream,
        raster,
    })
}

/// Validate and merge a custom timing into an existing bounded `ModeList`.
/// Dedup semantics come from `ModeList::push` (same w/h/hz/interlaced;
/// preferred is promoted on duplicate). A full list is a fail-closed error.
pub fn add_custom_timing(
    list: &mut ModeList,
    timing: &CustomTiming,
    link: &CustomLink,
    preferred: bool,
) -> Result<CustomTimingMerge, CustomTimingError> {
    let mut validated = validate_custom_timing(timing, link)?;
    validated.mode.preferred = preferred;
    let before = list.len;
    if !list.push(validated.mode) {
        return Err(CustomTimingError::ModeListFull);
    }
    if list.len == before {
        Ok(CustomTimingMerge::Deduplicated)
    } else {
        Ok(CustomTimingMerge::Added)
    }
}
