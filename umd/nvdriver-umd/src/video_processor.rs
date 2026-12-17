//! Honest-empty D3D11 video processor capability model (unwired).
//!
//! Evidence: `[A]` public Microsoft Learn contracts fetched 2026-12-16
//! (field order and enum values), `[V]` host tests in this crate.
//!
//! Public contract sources:
//! - `D3D11_VIDEO_PROCESSOR_CONTENT_DESC`, `D3D11_VIDEO_PROCESSOR_CAPS`,
//!   `D3D11_VIDEO_PROCESSOR_RATE_CONVERSION_CAPS` (d3d11.h).
//! - `D3D11_VIDEO_PROCESSOR_{DEVICE,FEATURE,FORMAT,FILTER,AUTO_STREAM,STEREO}_CAPS`
//!   and `D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT` enum pages.
//! - `D3D11_VIDEO_FRAME_FORMAT` (0/1/2) and `D3D11_VIDEO_USAGE` (0/1/2).
//! - `ID3D11VideoDevice::CreateVideoProcessorEnumerator`,
//!   `ID3D11VideoProcessorEnumerator::{GetVideoProcessorCaps,
//!   CheckVideoProcessorFormat, GetVideoProcessorFilterRange,
//!   GetVideoProcessorRateConversionCaps}`.
//!
//! Honesty contract (`docs/VIDEO_ENGINE_WDDM_WIRING_SPEC.md` §9 rule 4):
//! there is no video processor execution path in this UMD today, so this
//! model advertises an empty processor for every valid content descriptor:
//! every capability bit is clear, `RateConversionCapsCount == 0`,
//! `MaxInputStreams == MaxStreamStates == 0`, every format check reports
//! `flags == 0` (neither INPUT nor OUTPUT), no filter range exists, and
//! creating a processor fails with `DXGI_ERROR_UNSUPPORTED`. Malformed
//! descriptors fail closed with `E_INVALIDARG` rather than returning the
//! zeroed capability answer. No UMD DDI slot is wired; this module only
//! pins the decision logic and its tests.
//!
//! OPEN questions (never guessed here):
//! - The numeric enum values above are pinned from the public Learn pages,
//!   not from a measured target WDK `d3d11.h` (same discipline as MPO OQ-2).
//!   The honest-empty answer does not depend on any non-zero bit value.
//! - `GetVideoProcessorFilterRange` for a filter whose capability bit is
//!   clear has no explicit failure code on its Learn page; this model
//!   fails closed with `E_INVALIDARG` (never a fabricated range).
//! - Whether `dxgkrnl`/runtime expects a valid content descriptor with a
//!   zero frame-rate rational to be accepted is not stated publicly; this
//!   model treats denominator 0 or numerator 0 as malformed (fail closed).

use crate::abi::{DXGI_ERROR_UNSUPPORTED, E_INVALIDARG};
use nv_win_core::gpu::video_processor_model::{validate_vp_stream, VpStreamRequest};

// ---------------------------------------------------------------------------
// D3D11_VIDEO_FRAME_FORMAT / D3D11_VIDEO_USAGE (Learn enum pages)
// ---------------------------------------------------------------------------

pub const VIDEO_FRAME_FORMAT_PROGRESSIVE: u32 = 0;
pub const VIDEO_FRAME_FORMAT_INTERLACED_TOP_FIELD_FIRST: u32 = 1;
pub const VIDEO_FRAME_FORMAT_INTERLACED_BOTTOM_FIELD_FIRST: u32 = 2;

pub const VIDEO_USAGE_PLAYBACK_NORMAL: u32 = 0;
pub const VIDEO_USAGE_OPTIMAL_SPEED: u32 = 1;
pub const VIDEO_USAGE_OPTIMAL_QUALITY: u32 = 2;

// ---------------------------------------------------------------------------
// D3D11_VIDEO_PROCESSOR_DEVICE_CAPS (Learn enum page)
// ---------------------------------------------------------------------------

pub const DEVICE_CAPS_LINEAR_SPACE: u32 = 0x1;
pub const DEVICE_CAPS_XVYCC: u32 = 0x2;
pub const DEVICE_CAPS_RGB_RANGE_CONVERSION: u32 = 0x4;
pub const DEVICE_CAPS_YCBCR_MATRIX_CONVERSION: u32 = 0x8;
pub const DEVICE_CAPS_NOMINAL_RANGE: u32 = 0x10;

// ---------------------------------------------------------------------------
// D3D11_VIDEO_PROCESSOR_FEATURE_CAPS (Learn enum page)
// ---------------------------------------------------------------------------

pub const FEATURE_CAPS_ALPHA_FILL: u32 = 0x1;
pub const FEATURE_CAPS_CONSTRICTION: u32 = 0x2;
pub const FEATURE_CAPS_LUMA_KEY: u32 = 0x4;
pub const FEATURE_CAPS_ALPHA_PALETTE: u32 = 0x8;
pub const FEATURE_CAPS_LEGACY: u32 = 0x10;
pub const FEATURE_CAPS_STEREO: u32 = 0x20;
pub const FEATURE_CAPS_ROTATION: u32 = 0x40;
pub const FEATURE_CAPS_ALPHA_STREAM: u32 = 0x80;
pub const FEATURE_CAPS_PIXEL_ASPECT_RATIO: u32 = 0x100;
pub const FEATURE_CAPS_MIRROR: u32 = 0x200;
pub const FEATURE_CAPS_SHADER_USAGE: u32 = 0x400;
pub const FEATURE_CAPS_METADATA_HDR10: u32 = 0x800;

// ---------------------------------------------------------------------------
// D3D11_VIDEO_PROCESSOR_FORMAT_CAPS (Learn enum page)
// ---------------------------------------------------------------------------

pub const FORMAT_CAPS_RGB_INTERLACED: u32 = 0x1;
pub const FORMAT_CAPS_RGB_PROCAMP: u32 = 0x2;
pub const FORMAT_CAPS_RGB_LUMA_KEY: u32 = 0x4;
pub const FORMAT_CAPS_PALETTE_INTERLACED: u32 = 0x8;

// ---------------------------------------------------------------------------
// D3D11_VIDEO_PROCESSOR_FILTER_CAPS (Learn enum page)
// ---------------------------------------------------------------------------

pub const FILTER_CAPS_BRIGHTNESS: u32 = 0x1;
pub const FILTER_CAPS_CONTRAST: u32 = 0x2;
pub const FILTER_CAPS_HUE: u32 = 0x4;
pub const FILTER_CAPS_SATURATION: u32 = 0x8;
pub const FILTER_CAPS_NOISE_REDUCTION: u32 = 0x10;
pub const FILTER_CAPS_EDGE_ENHANCEMENT: u32 = 0x20;
pub const FILTER_CAPS_ANAMORPHIC_SCALING: u32 = 0x40;
pub const FILTER_CAPS_STEREO_ADJUSTMENT: u32 = 0x80;

/// `D3D11_VIDEO_PROCESSOR_FILTER` values 0..=7 map one-to-one onto the
/// `FILTER_CAPS_*` bits above (Learn enum pages).
pub const VIDEO_PROCESSOR_FILTER_COUNT: u32 = 8;

// ---------------------------------------------------------------------------
// D3D11_VIDEO_PROCESSOR_AUTO_STREAM_CAPS (Learn enum page)
// ---------------------------------------------------------------------------

pub const AUTO_STREAM_CAPS_DENOISE: u32 = 0x1;
pub const AUTO_STREAM_CAPS_DERINGING: u32 = 0x2;
pub const AUTO_STREAM_CAPS_EDGE_ENHANCEMENT: u32 = 0x4;
pub const AUTO_STREAM_CAPS_COLOR_CORRECTION: u32 = 0x8;
pub const AUTO_STREAM_CAPS_FLESH_TONE_MAPPING: u32 = 0x10;
pub const AUTO_STREAM_CAPS_IMAGE_STABILIZATION: u32 = 0x20;
pub const AUTO_STREAM_CAPS_SUPER_RESOLUTION: u32 = 0x40;
pub const AUTO_STREAM_CAPS_ANAMORPHIC_SCALING: u32 = 0x80;

// ---------------------------------------------------------------------------
// D3D11_VIDEO_PROCESSOR_STEREO_CAPS (Learn enum page)
// ---------------------------------------------------------------------------

pub const STEREO_CAPS_MONO_OFFSET: u32 = 0x1;
pub const STEREO_CAPS_ROW_INTERLEAVED: u32 = 0x2;
pub const STEREO_CAPS_COLUMN_INTERLEAVED: u32 = 0x4;
pub const STEREO_CAPS_CHECKERBOARD: u32 = 0x8;
pub const STEREO_CAPS_FLIP_MODE: u32 = 0x10;

// ---------------------------------------------------------------------------
// D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT (Learn enum page)
// ---------------------------------------------------------------------------

pub const FORMAT_SUPPORT_INPUT: u32 = 0x1;
pub const FORMAT_SUPPORT_OUTPUT: u32 = 0x2;

/// No video processor execution path exists in this UMD, so nothing can be
/// advertised. Flipping this requires a real backend plus the §9 gate.
pub const VIDEO_PROCESSOR_IMPLEMENTED: bool = false;

/// Public `DXGI_RATIONAL` mirror (`dxgicommon.h` field order).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rational {
    pub numerator: u32,
    pub denominator: u32,
}

/// Public `D3D11_VIDEO_PROCESSOR_CONTENT_DESC` mirror (field order from
/// the Learn page; all members are 32-bit aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoProcessorContentDesc {
    pub input_frame_format: u32,
    pub input_frame_rate: Rational,
    pub input_width: u32,
    pub input_height: u32,
    pub output_frame_rate: Rational,
    pub output_width: u32,
    pub output_height: u32,
    pub usage: u32,
}

/// Public `D3D11_VIDEO_PROCESSOR_CAPS` mirror (9 `UINT` members).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoProcessorCaps {
    pub device_caps: u32,
    pub feature_caps: u32,
    pub filter_caps: u32,
    pub input_format_caps: u32,
    pub auto_stream_caps: u32,
    pub stereo_caps: u32,
    pub rate_conversion_caps_count: u32,
    pub max_input_streams: u32,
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

/// Public `D3D11_VIDEO_PROCESSOR_RATE_CONVERSION_CAPS` mirror (5 `UINT`s).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoProcessorRateConversionCaps {
    pub past_frames: u32,
    pub future_frames: u32,
    pub processor_caps: u32,
    pub itelecine_caps: u32,
    pub custom_rate_count: u32,
}

impl VideoProcessorRateConversionCaps {
    pub const EMPTY: Self = Self {
        past_frames: 0,
        future_frames: 0,
        processor_caps: 0,
        itelecine_caps: 0,
        custom_rate_count: 0,
    };
}

/// Public `D3D11_VIDEO_PROCESSOR_FILTER_RANGE` mirror (`int` members plus
/// the `float` multiplier kept as raw IEEE-754 bits in this integer-only
/// model; never returned while every filter capability bit is clear).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoProcessorFilterRange {
    pub minimum: i32,
    pub maximum: i32,
    pub default_value: i32,
    pub multiplier_bits: u32,
}

/// Validate a content descriptor before answering any enumerator query.
///
/// Malformed fields (out-of-range `InputFrameFormat`/`Usage`, zero
/// width/height, or a frame-rate rational with zero denominator) return
/// `E_INVALIDARG`, never a zeroed capability answer (plan F3 rule).
pub fn validate_content_desc(desc: &VideoProcessorContentDesc) -> Result<(), i32> {
    if !matches!(
        desc.input_frame_format,
        VIDEO_FRAME_FORMAT_PROGRESSIVE
            | VIDEO_FRAME_FORMAT_INTERLACED_TOP_FIELD_FIRST
            | VIDEO_FRAME_FORMAT_INTERLACED_BOTTOM_FIELD_FIRST
    ) {
        return Err(E_INVALIDARG);
    }
    if !matches!(
        desc.usage,
        VIDEO_USAGE_PLAYBACK_NORMAL | VIDEO_USAGE_OPTIMAL_SPEED | VIDEO_USAGE_OPTIMAL_QUALITY
    ) {
        return Err(E_INVALIDARG);
    }
    if desc.input_width == 0
        || desc.input_height == 0
        || desc.output_width == 0
        || desc.output_height == 0
    {
        return Err(E_INVALIDARG);
    }
    if desc.input_frame_rate.denominator == 0 || desc.input_frame_rate.numerator == 0 {
        return Err(E_INVALIDARG);
    }
    if desc.output_frame_rate.denominator == 0 || desc.output_frame_rate.numerator == 0 {
        return Err(E_INVALIDARG);
    }
    Ok(())
}

/// `GetVideoProcessorCaps` decision. Every valid descriptor currently maps
/// to the honest-empty caps block.
pub fn video_processor_caps(desc: &VideoProcessorContentDesc) -> Result<VideoProcessorCaps, i32> {
    validate_content_desc(desc)?;
    Ok(VideoProcessorCaps::EMPTY)
}

/// `CheckVideoProcessorFormat` decision: `S_OK` with `flags == 0` for every
/// format while the processor is honest-empty. Unsolicited format claims
/// are impossible because the return value is always zero.
pub fn check_video_processor_format(
    desc: &VideoProcessorContentDesc,
    format: u32,
) -> Result<u32, i32> {
    let _ = format;
    validate_content_desc(desc)?;
    Ok(0)
}

/// `GetVideoProcessorRateConversionCaps` decision. Because
/// `RateConversionCapsCount == 0`, every `type_index` is out of range and
/// fails closed with `E_INVALIDARG` (never a fabricated caps group).
pub fn video_processor_rate_conversion_caps(
    desc: &VideoProcessorContentDesc,
    type_index: u32,
) -> Result<VideoProcessorRateConversionCaps, i32> {
    let caps = video_processor_caps(desc)?;
    if type_index >= caps.rate_conversion_caps_count {
        return Err(E_INVALIDARG);
    }
    Ok(VideoProcessorRateConversionCaps::EMPTY)
}

/// `GetVideoProcessorFilterRange` decision. A filter is available only when
/// its `FILTER_CAPS_*` bit is set in `FilterCaps`; with `FilterCaps == 0`
/// every filter (and any out-of-range filter number) fails closed with
/// `E_INVALIDARG`.
pub fn video_processor_filter_range(
    desc: &VideoProcessorContentDesc,
    filter: u32,
) -> Result<VideoProcessorFilterRange, i32> {
    let caps = video_processor_caps(desc)?;
    if filter >= VIDEO_PROCESSOR_FILTER_COUNT {
        return Err(E_INVALIDARG);
    }
    if caps.filter_caps & (1u32 << filter) == 0 {
        return Err(E_INVALIDARG);
    }
    Ok(VideoProcessorFilterRange {
        minimum: 0,
        maximum: 0,
        default_value: 0,
        multiplier_bits: 0,
    })
}

/// Host-only mirror of an `ID3D11VideoProcessorEnumerator` that carries a
/// validated content descriptor and the empty capability answer. Unwired:
/// no D3D11 DDI slot or COM interface is registered by this module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoProcessorEnumerator {
    desc: VideoProcessorContentDesc,
}

impl VideoProcessorEnumerator {
    /// `CreateVideoProcessorEnumerator`: malformed descriptor ->
    /// `E_INVALIDARG`; valid descriptor -> an honest-empty enumerator.
    pub fn new(desc: VideoProcessorContentDesc) -> Result<Self, i32> {
        validate_content_desc(&desc)?;
        Ok(Self { desc })
    }

    pub const fn content_desc(&self) -> &VideoProcessorContentDesc {
        &self.desc
    }

    pub fn caps(&self) -> Result<VideoProcessorCaps, i32> {
        video_processor_caps(&self.desc)
    }

    pub fn check_format(&self, format: u32) -> Result<u32, i32> {
        check_video_processor_format(&self.desc, format)
    }

    pub fn rate_conversion_caps(
        &self,
        type_index: u32,
    ) -> Result<VideoProcessorRateConversionCaps, i32> {
        video_processor_rate_conversion_caps(&self.desc, type_index)
    }

    pub fn filter_range(&self, filter: u32) -> Result<VideoProcessorFilterRange, i32> {
        video_processor_filter_range(&self.desc, filter)
    }

    /// `CreateVideoProcessor`: no execution path exists, so creation fails
    /// closed with `DXGI_ERROR_UNSUPPORTED` (wiring spec §9 rule 4).
    pub fn create_processor(&self) -> Result<(), i32> {
        Err(DXGI_ERROR_UNSUPPORTED)
    }
}

/// Validate a video-processor blit request through the shared core model
/// (`nv-win-core` `gpu::video_processor_model`, W6 of `impl-spec-video.md`).
///
/// Malformed content descriptors and stream errors map to `E_INVALIDARG`
/// (`impl-spec-video.md` §3.2). A well-formed request still cannot complete
/// a blit because no execution path exists, so it fails closed with
/// `DXGI_ERROR_UNSUPPORTED`; no caps bit changes (`VIDEO_PROCESSOR_IMPLEMENTED`
/// stays `false`).
pub fn validate_vp_blt_request(
    desc: &VideoProcessorContentDesc,
    req: &VpStreamRequest,
) -> Result<(), i32> {
    validate_content_desc(desc)?;
    validate_vp_stream(req).map_err(|_| E_INVALIDARG)?;
    Err(DXGI_ERROR_UNSUPPORTED)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn desc() -> VideoProcessorContentDesc {
        VideoProcessorContentDesc {
            input_frame_format: VIDEO_FRAME_FORMAT_PROGRESSIVE,
            input_frame_rate: Rational {
                numerator: 30_000,
                denominator: 1_001,
            },
            input_width: 1920,
            input_height: 1080,
            output_frame_rate: Rational {
                numerator: 60,
                denominator: 1,
            },
            output_width: 3840,
            output_height: 2160,
            usage: VIDEO_USAGE_PLAYBACK_NORMAL,
        }
    }

    #[test]
    fn public_enum_values_match_learn_pages() {
        assert_eq!(VIDEO_FRAME_FORMAT_PROGRESSIVE, 0);
        assert_eq!(VIDEO_FRAME_FORMAT_INTERLACED_TOP_FIELD_FIRST, 1);
        assert_eq!(VIDEO_FRAME_FORMAT_INTERLACED_BOTTOM_FIELD_FIRST, 2);
        assert_eq!(VIDEO_USAGE_PLAYBACK_NORMAL, 0);
        assert_eq!(VIDEO_USAGE_OPTIMAL_SPEED, 1);
        assert_eq!(VIDEO_USAGE_OPTIMAL_QUALITY, 2);
        assert_eq!(DEVICE_CAPS_LINEAR_SPACE, 0x1);
        assert_eq!(DEVICE_CAPS_XVYCC, 0x2);
        assert_eq!(DEVICE_CAPS_RGB_RANGE_CONVERSION, 0x4);
        assert_eq!(DEVICE_CAPS_YCBCR_MATRIX_CONVERSION, 0x8);
        assert_eq!(DEVICE_CAPS_NOMINAL_RANGE, 0x10);
        assert_eq!(FEATURE_CAPS_SHADER_USAGE, 0x400);
        assert_eq!(FEATURE_CAPS_METADATA_HDR10, 0x800);
        assert_eq!(FORMAT_CAPS_RGB_INTERLACED, 0x1);
        assert_eq!(FORMAT_SUPPORT_INPUT | FORMAT_SUPPORT_OUTPUT, 0x3);
    }

    #[test]
    fn valid_desc_gets_empty_caps_and_refusals() {
        let d = desc();
        assert_eq!(validate_content_desc(&d), Ok(()));
        let caps = video_processor_caps(&d).unwrap();
        assert_eq!(caps, VideoProcessorCaps::EMPTY);
        assert!(caps.is_empty());
        assert_eq!(caps.rate_conversion_caps_count, 0);
        assert_eq!(caps.max_input_streams, 0);
        assert_eq!(caps.max_stream_states, 0);

        let e = VideoProcessorEnumerator::new(d).unwrap();
        assert_eq!(e.content_desc(), &d);
        assert_eq!(e.caps(), Ok(VideoProcessorCaps::EMPTY));

        // Every format check is S_OK with no INPUT/OUTPUT flag.
        for format in [0u32, 28, 87, 91, 999, u32::MAX] {
            let flags = e.check_format(format).unwrap();
            assert_eq!(flags, 0, "format {format}");
            assert_eq!(flags & FORMAT_SUPPORT_INPUT, 0);
            assert_eq!(flags & FORMAT_SUPPORT_OUTPUT, 0);
        }

        // Count 0 means any rate-conversion index is out of range.
        assert_eq!(e.rate_conversion_caps(0), Err(E_INVALIDARG));
        assert_eq!(e.rate_conversion_caps(u32::MAX), Err(E_INVALIDARG));

        // No filter capability bit is set, so no filter range exists.
        for filter in 0..=VIDEO_PROCESSOR_FILTER_COUNT {
            assert_eq!(e.filter_range(filter), Err(E_INVALIDARG));
        }
        assert_eq!(e.filter_range(u32::MAX), Err(E_INVALIDARG));

        // Creating a processor cannot complete.
        assert_eq!(e.create_processor(), Err(DXGI_ERROR_UNSUPPORTED));
        const {
            assert!(!VIDEO_PROCESSOR_IMPLEMENTED);
        }
    }

    #[test]
    fn interlaced_and_alternate_usage_are_valid_but_still_empty() {
        for format in [
            VIDEO_FRAME_FORMAT_INTERLACED_TOP_FIELD_FIRST,
            VIDEO_FRAME_FORMAT_INTERLACED_BOTTOM_FIELD_FIRST,
        ] {
            for usage in [
                VIDEO_USAGE_PLAYBACK_NORMAL,
                VIDEO_USAGE_OPTIMAL_SPEED,
                VIDEO_USAGE_OPTIMAL_QUALITY,
            ] {
                let mut d = desc();
                d.input_frame_format = format;
                d.usage = usage;
                assert_eq!(validate_content_desc(&d), Ok(()));
                assert_eq!(video_processor_caps(&d), Ok(VideoProcessorCaps::EMPTY));
            }
        }
    }

    #[test]
    fn malformed_desc_fails_with_invalidarg_not_empty_caps() {
        let bad = [
            VideoProcessorContentDesc {
                input_frame_format: 3,
                ..desc()
            },
            VideoProcessorContentDesc {
                input_frame_format: u32::MAX,
                ..desc()
            },
            VideoProcessorContentDesc { usage: 3, ..desc() },
            VideoProcessorContentDesc {
                usage: u32::MAX,
                ..desc()
            },
            VideoProcessorContentDesc {
                input_width: 0,
                ..desc()
            },
            VideoProcessorContentDesc {
                input_height: 0,
                ..desc()
            },
            VideoProcessorContentDesc {
                output_width: 0,
                ..desc()
            },
            VideoProcessorContentDesc {
                output_height: 0,
                ..desc()
            },
            VideoProcessorContentDesc {
                input_frame_rate: Rational {
                    numerator: 30,
                    denominator: 0,
                },
                ..desc()
            },
            VideoProcessorContentDesc {
                output_frame_rate: Rational {
                    numerator: 60,
                    denominator: 0,
                },
                ..desc()
            },
            VideoProcessorContentDesc {
                input_frame_rate: Rational {
                    numerator: 0,
                    denominator: 1,
                },
                ..desc()
            },
            VideoProcessorContentDesc {
                output_frame_rate: Rational {
                    numerator: 0,
                    denominator: 1,
                },
                ..desc()
            },
        ];
        for d in bad {
            assert_eq!(validate_content_desc(&d), Err(E_INVALIDARG));
            assert_eq!(video_processor_caps(&d), Err(E_INVALIDARG));
            assert_eq!(check_video_processor_format(&d, 87), Err(E_INVALIDARG));
            assert_eq!(
                video_processor_rate_conversion_caps(&d, 0),
                Err(E_INVALIDARG)
            );
            assert_eq!(video_processor_filter_range(&d, 0), Err(E_INVALIDARG));
            assert_eq!(VideoProcessorEnumerator::new(d), Err(E_INVALIDARG));
        }
    }

    fn valid_stream_request() -> VpStreamRequest {
        use nv_win_core::gpu::display::color_cursor_model::{
            Colorimetry, CscBpc, CscInput, CscRange,
        };
        use nv_win_core::gpu::video_processor_model::{
            EvoScaleBounds, VpInputFormat, VpOutputFormat, VpRect,
        };
        VpStreamRequest {
            input_format: VpInputFormat::Nv12,
            output_format: VpOutputFormat::RgbB8G8R8A8,
            source_rect: VpRect {
                x: 0,
                y: 0,
                width: 640,
                height: 360,
            },
            dest_rect: VpRect {
                x: 0,
                y: 0,
                width: 640,
                height: 360,
            },
            clipped_dest_rect: VpRect {
                x: 0,
                y: 0,
                width: 640,
                height: 360,
            },
            csc: CscInput::Yuv {
                std: Colorimetry::Bt709,
                range: CscRange::Limited,
                bpc: CscBpc::Bpc8,
            },
            interlaced: false,
            scale_bounds: EvoScaleBounds {
                max_upscale_num: 1,
                max_upscale_den: 1,
                max_downscale_num: 1,
                max_downscale_den: 1,
            },
            scale_bounds_valid: false,
        }
    }

    #[test]
    fn validate_vp_blt_request_bridge_maps_errors_and_stays_refused() {
        let d = desc();
        let req = valid_stream_request();
        // Well-formed request still has no execution path.
        assert_eq!(
            validate_vp_blt_request(&d, &req),
            Err(DXGI_ERROR_UNSUPPORTED)
        );
        // Malformed descriptor maps to E_INVALIDARG before stream checks.
        let bad_desc = VideoProcessorContentDesc {
            input_width: 0,
            ..d
        };
        assert_eq!(validate_vp_blt_request(&bad_desc, &req), Err(E_INVALIDARG));
        // Every core validator error maps to E_INVALIDARG.
        let interlaced = VpStreamRequest {
            interlaced: true,
            ..req
        };
        assert_eq!(validate_vp_blt_request(&d, &interlaced), Err(E_INVALIDARG));
        let mut misaligned = req;
        misaligned.source_rect.width = 641;
        assert_eq!(validate_vp_blt_request(&d, &misaligned), Err(E_INVALIDARG));
        // Caps stay honest-empty; bridge never flips implementation state.
        const {
            assert!(!VIDEO_PROCESSOR_IMPLEMENTED);
        }
        assert_eq!(video_processor_caps(&d), Ok(VideoProcessorCaps::EMPTY));
    }

    #[test]
    fn filter_caps_bit_mapping_is_one_to_one() {
        let bits = [
            FILTER_CAPS_BRIGHTNESS,
            FILTER_CAPS_CONTRAST,
            FILTER_CAPS_HUE,
            FILTER_CAPS_SATURATION,
            FILTER_CAPS_NOISE_REDUCTION,
            FILTER_CAPS_EDGE_ENHANCEMENT,
            FILTER_CAPS_ANAMORPHIC_SCALING,
            FILTER_CAPS_STEREO_ADJUSTMENT,
        ];
        for (index, bit) in bits.iter().enumerate() {
            assert_eq!(*bit, 1u32 << index);
        }
    }
}
