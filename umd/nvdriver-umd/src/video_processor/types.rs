//! Public `D3D11_VIDEO_PROCESSOR_*` structure mirrors and empty-caps
//! helpers for the video-processor capability model.
//!
//! Field order follows the public Microsoft Learn pages for
//! `D3D11_VIDEO_PROCESSOR_CONTENT_DESC`, `D3D11_VIDEO_PROCESSOR_CAPS`,
//! `D3D11_VIDEO_PROCESSOR_RATE_CONVERSION_CAPS`, and
//! `D3D11_VIDEO_PROCESSOR_FILTER_RANGE` (fetched 2026-12-16). These are
//! host-tested model mirrors, not measured target-WDK ABI structs.

/// Public `DXGI_RATIONAL` mirror (`dxgicommon.h` field order).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rational {
    /// Numerator of the rational value.
    pub numerator: u32,
    /// Denominator of the rational value.
    pub denominator: u32,
}

/// Public `D3D11_VIDEO_PROCESSOR_CONTENT_DESC` mirror.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoProcessorContentDesc {
    /// `D3D11_VIDEO_FRAME_FORMAT` value describing input interlacing.
    pub input_frame_format: u32,
    /// Input frame rate.
    pub input_frame_rate: Rational,
    /// Input width in pixels.
    pub input_width: u32,
    /// Input height in pixels.
    pub input_height: u32,
    /// Output frame rate.
    pub output_frame_rate: Rational,
    /// Output width in pixels.
    pub output_width: u32,
    /// Output height in pixels.
    pub output_height: u32,
    /// `D3D11_VIDEO_USAGE` hint.
    pub usage: u32,
}

/// Public `D3D11_VIDEO_PROCESSOR_CAPS` mirror.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoProcessorCaps {
    /// `D3D11_VIDEO_PROCESSOR_DEVICE_CAPS` bitmask.
    pub device_caps: u32,
    /// `D3D11_VIDEO_PROCESSOR_FEATURE_CAPS` bitmask.
    pub feature_caps: u32,
    /// `D3D11_VIDEO_PROCESSOR_FILTER_CAPS` bitmask.
    pub filter_caps: u32,
    /// `D3D11_VIDEO_PROCESSOR_FORMAT_CAPS` bitmask.
    pub input_format_caps: u32,
    /// `D3D11_VIDEO_PROCESSOR_AUTO_STREAM_CAPS` bitmask.
    pub auto_stream_caps: u32,
    /// `D3D11_VIDEO_PROCESSOR_STEREO_CAPS` bitmask.
    pub stereo_caps: u32,
    /// Number of rate-conversion capability groups.
    pub rate_conversion_caps_count: u32,
    /// Maximum simultaneous input streams.
    pub max_input_streams: u32,
    /// Maximum saved input stream states.
    pub max_stream_states: u32,
}

impl VideoProcessorCaps {
    /// The honest-empty answer: every field zero, nothing advertised.
    pub const EMPTY: Self = Self {
        device_caps: 0,
        feature_caps: 0,
        filter_caps: 0,
        input_format_caps: 0,
        auto_stream_caps: 0,
        stereo_caps: 0,
        rate_conversion_caps_count: 0,
        max_input_streams: 0,
        max_stream_states: 0,
    };

    /// True iff this caps block advertises no capability, stream, or rate
    /// conversion entry that the driver cannot actually complete.
    pub const fn is_empty(&self) -> bool {
        self.device_caps == 0
            && self.feature_caps == 0
            && self.filter_caps == 0
            && self.input_format_caps == 0
            && self.auto_stream_caps == 0
            && self.stereo_caps == 0
            && self.rate_conversion_caps_count == 0
            && self.max_input_streams == 0
            && self.max_stream_states == 0
    }
}

/// Public `D3D11_VIDEO_PROCESSOR_RATE_CONVERSION_CAPS` mirror.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoProcessorRateConversionCaps {
    /// Past reference frames required.
    pub past_frames: u32,
    /// Future reference frames required.
    pub future_frames: u32,
    /// `D3D11_VIDEO_PROCESSOR_PROCESSOR_CAPS` bitmask.
    pub processor_caps: u32,
    /// `D3D11_VIDEO_PROCESSOR_ITELECINE_CAPS` bitmask.
    pub itelecine_caps: u32,
    /// Number of custom frame rates.
    pub custom_rate_count: u32,
}

impl VideoProcessorRateConversionCaps {
    /// All-zero rate-conversion caps (no group is ever advertised today).
    pub const EMPTY: Self = Self {
        past_frames: 0,
        future_frames: 0,
        processor_caps: 0,
        itelecine_caps: 0,
        custom_rate_count: 0,
    };
}

/// Public `D3D11_VIDEO_PROCESSOR_FILTER_RANGE` mirror.
///
/// The public struct's `float Multiplier` is stored as raw IEEE-754 bits
/// so this model stays integer-only; no range is returned while every
/// filter capability bit is clear.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoProcessorFilterRange {
    /// Minimum filter value.
    pub minimum: i32,
    /// Maximum filter value.
    pub maximum: i32,
    /// Default filter value.
    pub default_value: i32,
    /// IEEE-754 bits of the public `float Multiplier`.
    pub multiplier_bits: u32,
}
