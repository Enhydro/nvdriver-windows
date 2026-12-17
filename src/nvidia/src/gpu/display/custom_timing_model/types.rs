//! Public constants, types, and error classes for `custom_timing_model`.
//!
//! **[A]** Static types only; this file carries no hardware or DDI behavior.

use super::super::dp_link_model::LinkRate;
use super::super::dp_stream_params::{DpStreamError, DpStreamParams};
use super::super::evo_core::RasterTiming;
use super::super::mode_list::Mode;

/// Upper refresh-rate policy ceiling (mirrors `mpo_model::VrrRange` / `vrr_gsync`).
pub const MAX_REFRESH_HZ: u32 = 540;
/// EVO raster coordinate upper bound (`u16`).
pub const MAX_RASTER_COORD: u32 = u16::MAX as u32;
/// Supported RGB pixel depths in bits per pixel (6/8/10/12/16 bpc).
pub const SUPPORTED_BPP: [u32; 5] = [18, 24, 30, 36, 48];

/// Explicit DTD-style custom timing. Sync offsets are front porches from active edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CustomTiming {
    /// Pixel clock in kHz (DTD pixel-clock unit).
    pub pixel_clock_khz: u32,
    /// Horizontal active pixels.
    pub hactive: u32,
    /// Horizontal blanking pixels (front porch + sync + back porch).
    pub hblank: u32,
    /// Horizontal sync offset / front porch in pixels.
    pub hsync_offset: u32,
    /// Horizontal sync width in pixels.
    pub hsync_width: u32,
    /// Horizontal sync polarity (true = positive).
    pub hsync_positive: bool,
    /// Vertical active lines.
    pub vactive: u32,
    /// Vertical blanking lines (front porch + sync + back porch).
    pub vblank: u32,
    /// Vertical sync offset / front porch in lines.
    pub vsync_offset: u32,
    /// Vertical sync width in lines.
    pub vsync_width: u32,
    /// Vertical sync polarity (true = positive).
    pub vsync_positive: bool,
    /// Interlaced flag from the DTD-style input; rejected by this model.
    pub interlaced: bool,
}

/// Link configuration assumed for a custom timing feasibility check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CustomLink {
    /// DP link rate (RBR/HBR/HBR2/HBR3 only; UHBR is out of scope).
    pub rate: LinkRate,
    /// Active DP lanes; must be 1, 2, or 4.
    pub lanes: u8,
    /// Bits per pixel; must be one of `SUPPORTED_BPP`.
    pub bpp: u32,
}

/// Validated geometry derived from a `CustomTiming`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimingGeometry {
    /// Total horizontal pixels (active + blank).
    pub htotal: u32,
    /// Total vertical lines (active + blank).
    pub vtotal: u32,
    /// Computed integer refresh rate in whole Hz.
    pub refresh_hz: u32,
    /// Computed refresh rate in millihertz (used for policy checks).
    pub refresh_millihz: u32,
}

/// A custom timing that passed geometry, link-capacity, stream and raster checks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ValidatedCustomTiming {
    /// Mode-list entry ready for `ModeList::push` (source = `Custom`).
    pub mode: Mode,
    /// Derived totals and refresh rate.
    pub geometry: TimingGeometry,
    /// DP payload requirement in Mbps (`required_mbps` oracle).
    pub required_mbps: u64,
    /// DP 8b/10b capacity in Mbps (`available_mbps` oracle).
    pub available_mbps: u64,
    /// DP SST stream parameters from the mode-change matrix calculation.
    pub stream: DpStreamParams,
    /// EVO raster timing from the mode-change matrix calculation.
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
