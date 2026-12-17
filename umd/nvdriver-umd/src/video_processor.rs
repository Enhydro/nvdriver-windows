//! Honest-empty D3D11 video processor capability model (unwired).
//!
//! Evidence: `[A]` public Microsoft Learn contracts fetched 2026-12-16
//! (field order and enum values), `[V]` host tests in this crate.
//!
//! Public contract sources:
//! - `D3D11_VIDEO_PROCESSOR_CONTENT_DESC`, `D3D11_VIDEO_PROCESSOR_CAPS`,
//!   `D3D11_VIDEO_PROCESSOR_RATE_CONVERSION_CAPS`,
//!   `D3D11_VIDEO_PROCESSOR_FILTER_RANGE`,
//!   `D3D11_VIDEO_PROCESSOR_{DEVICE,FEATURE,FORMAT,FILTER,AUTO_STREAM,STEREO}_CAPS`,
//!   `D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT`, `D3D11_VIDEO_FRAME_FORMAT`,
//!   `D3D11_VIDEO_USAGE`, and `D3D11_VIDEO_PROCESSOR_FILTER` (d3d11.h).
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

mod enums;
mod types;

pub use enums::*;
pub use types::*;

use crate::abi::{DXGI_ERROR_UNSUPPORTED, E_INVALIDARG};
use nv_win_core::gpu::video_processor_model::{validate_vp_stream, VpStreamRequest};

#[cfg(test)]
mod tests;

/// No video processor execution path exists in this UMD, so nothing can be
/// advertised. Flipping this requires a real backend plus the §9 gate.
pub const VIDEO_PROCESSOR_IMPLEMENTED: bool = false;

fn valid_frame_format(value: u32) -> bool {
    matches!(
        value,
        VIDEO_FRAME_FORMAT_PROGRESSIVE
            | VIDEO_FRAME_FORMAT_INTERLACED_TOP_FIELD_FIRST
            | VIDEO_FRAME_FORMAT_INTERLACED_BOTTOM_FIELD_FIRST
    )
}

fn valid_usage(value: u32) -> bool {
    matches!(
        value,
        VIDEO_USAGE_PLAYBACK_NORMAL | VIDEO_USAGE_OPTIMAL_SPEED | VIDEO_USAGE_OPTIMAL_QUALITY
    )
}

fn valid_rational(rate: &Rational) -> bool {
    rate.numerator != 0 && rate.denominator != 0
}

/// Validate a content descriptor before answering any enumerator query.
///
/// Malformed fields (out-of-range `InputFrameFormat`/`Usage`, zero
/// width/height, or a frame-rate rational with zero denominator or zero
/// numerator) return `E_INVALIDARG`, never a zeroed capability answer.
pub fn validate_content_desc(desc: &VideoProcessorContentDesc) -> Result<(), i32> {
    if !valid_frame_format(desc.input_frame_format) || !valid_usage(desc.usage) {
        return Err(E_INVALIDARG);
    }
    let nonzero_dims = desc.input_width != 0
        && desc.input_height != 0
        && desc.output_width != 0
        && desc.output_height != 0;
    if !nonzero_dims
        || !valid_rational(&desc.input_frame_rate)
        || !valid_rational(&desc.output_frame_rate)
    {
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

    /// Content descriptor supplied at enumerator creation.
    pub const fn content_desc(&self) -> &VideoProcessorContentDesc {
        &self.desc
    }

    /// `GetVideoProcessorCaps`: empty caps for a valid enumerator.
    pub fn caps(&self) -> Result<VideoProcessorCaps, i32> {
        video_processor_caps(&self.desc)
    }

    /// `CheckVideoProcessorFormat`: `S_OK` with zero flags for every format.
    pub fn check_format(&self, format: u32) -> Result<u32, i32> {
        check_video_processor_format(&self.desc, format)
    }

    /// `GetVideoProcessorRateConversionCaps`: fails closed (count is zero).
    pub fn rate_conversion_caps(
        &self,
        type_index: u32,
    ) -> Result<VideoProcessorRateConversionCaps, i32> {
        video_processor_rate_conversion_caps(&self.desc, type_index)
    }

    /// `GetVideoProcessorFilterRange`: fails closed (no filter bit is set).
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
