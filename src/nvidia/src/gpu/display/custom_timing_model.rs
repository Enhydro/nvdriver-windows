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

use super::dp_link_model::{available_mbps, required_mbps, LinkRate};
use super::dp_stream_params::DpStreamError;
use super::edid::DetailedTiming;
use super::evo_core::RasterTiming;
use super::mode_list::{Mode, ModeList, ModeSource};
use super::modeset_matrix_model::{evaluate_mode_link, InfeasibleReason, MatrixMode};

/// Upper refresh-rate policy ceiling (mirrors `mpo_model::VrrRange` / `vrr_gsync`).
pub const MAX_REFRESH_HZ: u32 = 540;
/// EVO raster coordinate upper bound (`u16`).
pub const MAX_RASTER_COORD: u32 = u16::MAX as u32;
/// Supported RGB pixel depths in bits per pixel (6/8/10/12/16 bpc).
pub const SUPPORTED_BPP: [u32; 5] = [18, 24, 30, 36, 48];

/// Explicit DTD-style custom timing. Sync offsets are front porches from active edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CustomTiming {
    pub pixel_clock_khz: u32,
    pub hactive: u32,
    pub hblank: u32,
    pub hsync_offset: u32,
    pub hsync_width: u32,
    pub hsync_positive: bool,
    pub vactive: u32,
    pub vblank: u32,
    pub vsync_offset: u32,
    pub vsync_width: u32,
    pub vsync_positive: bool,
    pub interlaced: bool,
}

/// Link configuration assumed for a custom timing feasibility check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CustomLink {
    pub rate: LinkRate,
    pub lanes: u8,
    pub bpp: u32,
}

/// Validated geometry derived from a `CustomTiming`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimingGeometry {
    pub htotal: u32,
    pub vtotal: u32,
    pub refresh_hz: u32,
    pub refresh_millihz: u32,
}

/// A custom timing that passed geometry, link-capacity, stream and raster checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ValidatedCustomTiming {
    pub mode: Mode,
    pub geometry: TimingGeometry,
    pub required_mbps: u64,
    pub available_mbps: u64,
    pub stream: super::dp_stream_params::DpStreamParams,
    pub raster: RasterTiming,
}

/// Merge result for a validated custom mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustomTimingMerge {
    /// A new unique mode was appended to the list.
    Added,
    /// An equal mode already existed (deduped; preferred may have been promoted).
    Deduplicated,
}

/// Fail-closed validation failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CustomTimingError {
    Interlaced,
    ZeroActiveArea,
    ZeroPixelClock,
    ZeroBlanking,
    ZeroSyncWidth,
    SyncExceedsBlanking,
    TotalOverflow,
    RasterTooLarge,
    RefreshTooLow,
    RefreshAboveCeiling,
    InvalidLaneCount,
    InvalidPixelFormat,
    LinkBandwidthExceeded {
        required_mbps: u64,
        available_mbps: u64,
    },
    InvalidTiming,
    StreamParamsRejected(DpStreamError),
    UnsupportedRaster,
    ModeListFull,
}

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

#[cfg(test)]
mod tests {
    use super::super::mode_list::MAX_MODES;
    use super::*;

    fn timing_1080p60() -> CustomTiming {
        CustomTiming {
            pixel_clock_khz: 148_500,
            hactive: 1920,
            hblank: 280,
            hsync_offset: 88,
            hsync_width: 44,
            hsync_positive: true,
            vactive: 1080,
            vblank: 45,
            vsync_offset: 4,
            vsync_width: 5,
            vsync_positive: true,
            interlaced: false,
        }
    }

    fn timing_4k60() -> CustomTiming {
        CustomTiming {
            pixel_clock_khz: 594_000,
            hactive: 3840,
            hblank: 560,
            hsync_offset: 176,
            hsync_width: 88,
            hsync_positive: true,
            vactive: 2160,
            vblank: 90,
            vsync_offset: 8,
            vsync_width: 10,
            vsync_positive: true,
            interlaced: false,
        }
    }

    fn link(rate: LinkRate, lanes: u8, bpp: u32) -> CustomLink {
        CustomLink { rate, lanes, bpp }
    }

    #[test]
    fn valid_1080p60_on_hbr2x1_matches_matrix_oracle() {
        let t = timing_1080p60();
        let g = validate_timing_geometry(&t).unwrap();
        assert_eq!((g.htotal, g.vtotal), (2200, 1125));
        assert_eq!(g.refresh_hz, 60);
        assert_eq!(g.refresh_millihz, 60_000);
        let v = validate_custom_timing(&t, &link(LinkRate::Hbr2, 1, 24)).unwrap();
        assert_eq!(v.required_mbps, 3564);
        assert_eq!(v.available_mbps, 4320);
        assert_eq!(v.mode.width, 1920);
        assert_eq!(v.mode.height, 1080);
        assert_eq!(v.mode.refresh_hz, 60);
        assert_eq!(v.mode.source, ModeSource::Custom);
        assert_eq!(
            (
                v.raster.h_sync_end,
                v.raster.h_blank_end,
                v.raster.h_blank_start
            ),
            (43, 191, 2111)
        );
        assert_eq!((v.raster.total_width, v.raster.total_height), (2200, 1125));
        assert_eq!(v.stream.watermark, 20);
    }

    #[test]
    fn bandwidth_gate_fails_closed_and_names_numbers() {
        let t = timing_4k60();
        assert_eq!(
            validate_custom_timing(&t, &link(LinkRate::Hbr3, 2, 24)),
            Err(CustomTimingError::LinkBandwidthExceeded {
                required_mbps: 14_256,
                available_mbps: 12_960,
            })
        );
        assert!(validate_custom_timing(&t, &link(LinkRate::Hbr2, 4, 24)).is_ok());
        assert!(validate_custom_timing(&t, &link(LinkRate::Hbr3, 4, 24)).is_ok());
        // 10 bpc raises payload; HBR2x4 (17280) still cannot carry 4K60 RGB101010 (17820).
        assert_eq!(
            validate_custom_timing(&t, &link(LinkRate::Hbr2, 4, 30)),
            Err(CustomTimingError::LinkBandwidthExceeded {
                required_mbps: 17_820,
                available_mbps: 17_280,
            })
        );
        assert!(validate_custom_timing(&t, &link(LinkRate::Hbr3, 4, 30)).is_ok());
    }

    #[test]
    fn rejects_interlaced_and_malformed_geometry() {
        let mut t = timing_1080p60();
        t.interlaced = true;
        assert_eq!(
            validate_timing_geometry(&t),
            Err(CustomTimingError::Interlaced)
        );
        assert_eq!(
            validate_custom_timing(&t, &link(LinkRate::Hbr3, 4, 24)),
            Err(CustomTimingError::Interlaced)
        );

        t = timing_1080p60();
        t.hactive = 0;
        assert_eq!(
            validate_timing_geometry(&t),
            Err(CustomTimingError::ZeroActiveArea)
        );
        t = timing_1080p60();
        t.vactive = 0;
        assert_eq!(
            validate_timing_geometry(&t),
            Err(CustomTimingError::ZeroActiveArea)
        );
        t = timing_1080p60();
        t.pixel_clock_khz = 0;
        assert_eq!(
            validate_timing_geometry(&t),
            Err(CustomTimingError::ZeroPixelClock)
        );
        t = timing_1080p60();
        t.hblank = 0;
        assert_eq!(
            validate_timing_geometry(&t),
            Err(CustomTimingError::ZeroBlanking)
        );
        t = timing_1080p60();
        t.vblank = 0;
        assert_eq!(
            validate_timing_geometry(&t),
            Err(CustomTimingError::ZeroBlanking)
        );
        t = timing_1080p60();
        t.hsync_width = 0;
        assert_eq!(
            validate_timing_geometry(&t),
            Err(CustomTimingError::ZeroSyncWidth)
        );
        t = timing_1080p60();
        t.vsync_width = 0;
        assert_eq!(
            validate_timing_geometry(&t),
            Err(CustomTimingError::ZeroSyncWidth)
        );
        t = timing_1080p60();
        t.hsync_offset = 237;
        t.hsync_width = 44;
        assert_eq!(
            validate_timing_geometry(&t),
            Err(CustomTimingError::SyncExceedsBlanking)
        );
        t = timing_1080p60();
        t.vsync_offset = 41;
        t.vsync_width = 5;
        assert_eq!(
            validate_timing_geometry(&t),
            Err(CustomTimingError::SyncExceedsBlanking)
        );
        t = timing_1080p60();
        t.hactive = u32::MAX;
        t.hblank = 1;
        t.hsync_offset = 0;
        t.hsync_width = 1;
        assert_eq!(
            validate_timing_geometry(&t),
            Err(CustomTimingError::TotalOverflow)
        );
        t = timing_1080p60();
        t.hactive = 65_535;
        t.hblank = 1;
        t.hsync_offset = 0;
        t.hsync_width = 1;
        assert_eq!(
            validate_timing_geometry(&t),
            Err(CustomTimingError::RasterTooLarge)
        );
        t = timing_1080p60();
        t.pixel_clock_khz = 1;
        assert_eq!(
            validate_timing_geometry(&t),
            Err(CustomTimingError::RefreshTooLow)
        );
        t = timing_1080p60();
        t.pixel_clock_khz = 4_000_000;
        assert_eq!(
            validate_timing_geometry(&t),
            Err(CustomTimingError::RefreshAboveCeiling)
        );
    }

    #[test]
    fn rejects_invalid_link_parameters() {
        let t = timing_1080p60();
        for lanes in [0u8, 3, 5, 255] {
            assert_eq!(
                validate_custom_timing(&t, &link(LinkRate::Hbr3, lanes, 24)),
                Err(CustomTimingError::InvalidLaneCount)
            );
        }
        for bpp in [0u32, 8, 20, 25, 42, 64] {
            assert_eq!(
                validate_custom_timing(&t, &link(LinkRate::Hbr3, 4, bpp)),
                Err(CustomTimingError::InvalidPixelFormat)
            );
        }
        // Every supported bpp value is structurally accepted when bandwidth permits.
        for bpp in SUPPORTED_BPP {
            assert!(validate_custom_timing(&t, &link(LinkRate::Hbr3, 4, bpp)).is_ok());
        }
    }

    #[test]
    fn mode_list_dedup_preferred_and_cap_are_fail_closed() {
        let t = timing_1080p60();
        let lk = link(LinkRate::Hbr2, 1, 24);
        let mut list = ModeList::new();
        assert_eq!(
            add_custom_timing(&mut list, &t, &lk, false),
            Ok(CustomTimingMerge::Added)
        );
        assert_eq!(list.len(), 1);
        assert_eq!(
            add_custom_timing(&mut list, &t, &lk, true),
            Ok(CustomTimingMerge::Deduplicated)
        );
        assert_eq!(list.len(), 1);
        assert!(list.get(0).unwrap().preferred);

        // Fill to 64 unique modes with narrow-bandwidth progressive timings.
        let mut filled = ModeList::new();
        let tiny_link = link(LinkRate::Rbr, 1, 24);
        let mut w = 640u32;
        while w < 640 + 64 {
            let mut m = timing_1080p60();
            m.hactive = w;
            m.hblank = 160;
            m.hsync_offset = 16;
            m.hsync_width = 32;
            m.vactive = 480;
            m.vblank = 45;
            m.vsync_offset = 4;
            m.vsync_width = 5;
            m.pixel_clock_khz = 25_175;
            assert!(add_custom_timing(&mut filled, &m, &tiny_link, false).is_ok());
            w += 1;
        }
        assert_eq!(filled.len(), MAX_MODES);
        // Duplicate still dedupes at the cap; a new distinct mode is refused.
        let mut dup = timing_1080p60();
        dup.hactive = 640;
        dup.hblank = 160;
        dup.hsync_offset = 16;
        dup.hsync_width = 32;
        dup.vactive = 480;
        dup.vblank = 45;
        dup.vsync_offset = 4;
        dup.vsync_width = 5;
        dup.pixel_clock_khz = 25_175;
        assert_eq!(
            add_custom_timing(&mut filled, &dup, &tiny_link, true),
            Ok(CustomTimingMerge::Deduplicated)
        );
        let mut extra = dup;
        extra.hactive = 800;
        assert_eq!(
            add_custom_timing(&mut filled, &extra, &tiny_link, false),
            Err(CustomTimingError::ModeListFull)
        );
        assert_eq!(filled.len(), MAX_MODES);
        let _ = list;
    }

    #[test]
    fn adversarial_random_and_extreme_inputs_never_panic() {
        let mut state: u64 = 0xC057_0001;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let rates = [LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3];
        let mut i = 0;
        while i < 2_000 {
            let t = CustomTiming {
                pixel_clock_khz: next() as u32,
                hactive: (next() % 8000) as u32,
                hblank: (next() % 1500) as u32,
                hsync_offset: (next() % 500) as u32,
                hsync_width: (next() % 300) as u32,
                hsync_positive: (next() & 1) != 0,
                vactive: (next() % 4500) as u32,
                vblank: (next() % 600) as u32,
                vsync_offset: (next() % 100) as u32,
                vsync_width: (next() % 100) as u32,
                vsync_positive: (next() & 1) != 0,
                interlaced: (next() & 7) == 0,
            };
            let _ = validate_timing_geometry(&t);
            let lk = CustomLink {
                rate: rates[(next() % 4) as usize],
                lanes: (next() % 8) as u8,
                bpp: (next() % 64) as u32,
            };
            let _ = validate_custom_timing(&t, &lk);
            i += 1;
        }
        // Explicit u32::MAX field sweep: no arithmetic wrap/panic.
        for field in 0..12 {
            let mut t = timing_1080p60();
            match field {
                0 => t.pixel_clock_khz = u32::MAX,
                1 => t.hactive = u32::MAX,
                2 => t.hblank = u32::MAX,
                3 => t.hsync_offset = u32::MAX,
                4 => t.hsync_width = u32::MAX,
                5 => t.vactive = u32::MAX,
                6 => t.vblank = u32::MAX,
                7 => t.vsync_offset = u32::MAX,
                8 => t.vsync_width = u32::MAX,
                _ => t.interlaced = true,
            }
            let _ = validate_timing_geometry(&t);
        }
    }
}
