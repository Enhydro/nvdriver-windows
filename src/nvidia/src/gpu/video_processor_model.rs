//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` video-processor stream
//! validator: format pairs, chroma alignment, proportional source crop,
//! scale-ratio bounds, and CSC selection.
//!
//! Placement (`impl-spec-video.md` §5, W6): HRESULT-facing VP capability
//! decisions stay in the UMD crate (`umd/nvdriver-umd/src/video_processor.rs`,
//! impl24); pure rect/CSC/format-pair validation lives in core so the KMD
//! seat and MPO can share one implementation. Core never returns HRESULT or
//! NTSTATUS; callers translate [`VpStreamError`].
//!
//! Public contract sources:
//! - Microsoft Learn `D3D11_VIDEO_PROCESSOR_STREAM` / `ID3D11VideoProcessor`
//!   and `docs/VIDEO_ENGINE_WDDM_WIRING_SPEC.md` (honest caps §9 rule 4).
//! - `docs/MPO_MODEL.md:41-45` deferred chroma-alignment and proportional
//!   source-crop gaps; this module closes them with one implementation.
//! - CSC presets and validation are reused read-only from
//!   [`super::display::color_cursor_model`]; no second matrix table exists.
//! - Scale bounds are caller inputs (measured EVO bounds, OPEN plan-Q5),
//!   never read from `mpo_model` policy constants.
//!
//! Evidence: `[A]` static/public-spec model; `[V]` offline host tests only.

use super::display::color_cursor_model::{select_csc, validate_csc, CscError, CscInput, CscMatrix};

/// Supported video-processor input pixel formats (logical names only; the
/// UMD/KMD translates `DXGI_FORMAT` at its boundary).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VpInputFormat {
    Nv12,
    P010,
    RgbB8G8R8A8,
    RgbR10G10B10A2,
}

impl VpInputFormat {
    /// True for 4:2:0 planar YUV inputs whose rectangles must be even.
    const fn is_yuv420(self) -> bool {
        matches!(self, Self::Nv12 | Self::P010)
    }
}

/// Supported video-processor output pixel formats (logical names only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VpOutputFormat {
    RgbB8G8R8A8,
    RgbR10G10B10A2,
}

/// Unsigned logical rectangle in pixels.
///
/// Coordinates are unsigned per the W6 API contract; a negative-origin
/// destination is represented by the caller after mode clipping (the
/// clipped rectangle plus the original destination rects retain the exact
/// proportional mapping; see [`validate_vp_stream`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VpRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Measured EVO window scale bounds (`impl-spec-video.md` W6/W7).
///
/// These are inputs only; unmeasured hardware limits stay behind
/// `scale_bounds_valid = false` (OPEN plan-Q5). Ratio form is
/// `max_*_num / max_*_den` (destination pixels per source pixel).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EvoScaleBounds {
    pub max_upscale_num: u32,
    pub max_upscale_den: u32,
    pub max_downscale_num: u32,
    pub max_downscale_den: u32,
}

/// Complete logical description of one VP stream request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VpStreamRequest {
    pub input_format: VpInputFormat,
    pub output_format: VpOutputFormat,
    /// Source surface crop rectangle.
    pub source_rect: VpRect,
    /// Requested destination rectangle in output pixels.
    pub dest_rect: VpRect,
    /// Destination rectangle after clipping to the output mode.
    pub clipped_dest_rect: VpRect,
    /// Input colorimetry selector (reuses `color_cursor_model::select_csc`).
    pub csc: CscInput,
    /// Interlaced/deinterlace inputs are excluded from v1.
    pub interlaced: bool,
    /// Measured EVO scale bounds; meaningful only when
    /// `scale_bounds_valid` is true.
    pub scale_bounds: EvoScaleBounds,
    pub scale_bounds_valid: bool,
}

/// Stream validation failures (typed; callers map to their own status).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VpStreamError {
    InterlacedUnsupported,
    BadFormatPair,
    EmptyRect,
    ChromaMisaligned,
    ScaleOutOfBounds,
    ScaleBoundsUnmeasured,
    Csc(CscError),
}

/// Validated stream facts consumed by a future blit planner.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ValidatedVpStream {
    /// Selected, validated CSC matrix (preset table owned by
    /// `color_cursor_model`).
    pub csc: &'static CscMatrix,
    /// Source crop corresponding to `clipped_dest_rect`, required to be
    /// chroma-aligned for NV12/P010.
    pub chroma_aligned_src: VpRect,
}

/// Validate a progressive VP stream request.
///
/// Check order is deterministic: interlaced, format pair, rect emptiness,
/// source chroma alignment, proportional crop of the clipped destination,
/// derived-crop chroma alignment, scale bounds, CSC. Mode clipping itself
/// is supplied by the caller as `clipped_dest_rect`; this validator checks
/// that it lies inside `dest_rect` and derives the proportional source
/// crop (integer floor mapping, exact for all dyadic golden cases).
pub fn validate_vp_stream(req: &VpStreamRequest) -> Result<ValidatedVpStream, VpStreamError> {
    if req.interlaced {
        return Err(VpStreamError::InterlacedUnsupported);
    }
    if !format_pair_supported(req.input_format, req.output_format) {
        return Err(VpStreamError::BadFormatPair);
    }
    if rect_is_empty(req.source_rect)
        || rect_is_empty(req.dest_rect)
        || rect_is_empty(req.clipped_dest_rect)
    {
        return Err(VpStreamError::EmptyRect);
    }
    if req.input_format.is_yuv420() && !rect_is_chroma_aligned(req.source_rect) {
        return Err(VpStreamError::ChromaMisaligned);
    }

    let chroma_aligned_src =
        proportional_source_crop(req.source_rect, req.dest_rect, req.clipped_dest_rect)?;
    if req.input_format.is_yuv420() && !rect_is_chroma_aligned(chroma_aligned_src) {
        return Err(VpStreamError::ChromaMisaligned);
    }

    validate_scale(req)?;

    let csc = select_csc(req.csc);
    validate_csc(csc).map_err(VpStreamError::Csc)?;
    Ok(ValidatedVpStream {
        csc,
        chroma_aligned_src,
    })
}

/// Only YUV 4:2:0 input to RGB output pairs are defined in v1.
/// P010 -> B8G8R8A8 is allowed (tone-mapping-agnostic CSC; HDR metadata is
/// out of scope here).
const fn format_pair_supported(input: VpInputFormat, output: VpOutputFormat) -> bool {
    let input_ok = matches!(input, VpInputFormat::Nv12 | VpInputFormat::P010);
    let output_ok = matches!(
        output,
        VpOutputFormat::RgbB8G8R8A8 | VpOutputFormat::RgbR10G10B10A2
    );
    input_ok && output_ok
}

const fn rect_is_empty(rect: VpRect) -> bool {
    rect.width == 0 || rect.height == 0
}

/// 4:2:0 rectangles require even origin and extent on both axes.
const fn rect_is_chroma_aligned(rect: VpRect) -> bool {
    rect.x.is_multiple_of(2)
        && rect.y.is_multiple_of(2)
        && rect.width.is_multiple_of(2)
        && rect.height.is_multiple_of(2)
}

/// Map the visible destination (`clipped`) back through the
/// `source -> dest` scaling to the proportional source crop.
fn proportional_source_crop(
    source: VpRect,
    dest: VpRect,
    clipped: VpRect,
) -> Result<VpRect, VpStreamError> {
    let rel_x = clipped_relative_offset(clipped.x, dest.x, dest.width, clipped.width)?;
    let rel_y = clipped_relative_offset(clipped.y, dest.y, dest.height, clipped.height)?;
    let crop_x = source_offset(source.x, rel_x, source.width, dest.width)?;
    let crop_y = source_offset(source.y, rel_y, source.height, dest.height)?;
    let crop_width = scale_floor(clipped.width, source.width, dest.width)?;
    let crop_height = scale_floor(clipped.height, source.height, dest.height)?;
    if crop_width == 0 || crop_height == 0 {
        return Err(VpStreamError::EmptyRect);
    }
    Ok(VpRect {
        x: crop_x,
        y: crop_y,
        width: crop_width,
        height: crop_height,
    })
}

/// Return `clipped_origin - dest_origin`, rejecting a clipped rect that is
/// not contained within the destination (fully outside or malformed).
fn clipped_relative_offset(
    clipped_origin: u32,
    dest_origin: u32,
    dest_extent: u32,
    clipped_extent: u32,
) -> Result<u32, VpStreamError> {
    if clipped_origin < dest_origin {
        return Err(VpStreamError::EmptyRect);
    }
    let rel = clipped_origin - dest_origin;
    let dest_end = u64::from(dest_origin) + u64::from(dest_extent);
    let clipped_end = u64::from(clipped_origin) + u64::from(clipped_extent);
    if clipped_end > dest_end || u64::from(rel) + u64::from(clipped_extent) > u64::from(dest_extent)
    {
        return Err(VpStreamError::EmptyRect);
    }
    Ok(rel)
}

/// `src_origin + rel * src_extent / dst_extent`, exact integer floor in
/// `u128` to avoid overflow; fails closed if the result does not fit u32.
fn source_offset(
    src_origin: u32,
    rel: u32,
    src_extent: u32,
    dst_extent: u32,
) -> Result<u32, VpStreamError> {
    if dst_extent == 0 {
        return Err(VpStreamError::EmptyRect);
    }
    let delta = (u128::from(rel) * u128::from(src_extent)) / u128::from(dst_extent);
    let value = u128::from(src_origin) + delta;
    u32::try_from(value).map_err(|_| VpStreamError::EmptyRect)
}

/// `clipped_extent * src_extent / dst_extent`, integer floor, panic-free.
fn scale_floor(
    clipped_extent: u32,
    src_extent: u32,
    dst_extent: u32,
) -> Result<u32, VpStreamError> {
    if dst_extent == 0 {
        return Err(VpStreamError::EmptyRect);
    }
    let value = (u128::from(clipped_extent) * u128::from(src_extent)) / u128::from(dst_extent);
    u32::try_from(value).map_err(|_| VpStreamError::EmptyRect)
}

fn validate_scale(req: &VpStreamRequest) -> Result<(), VpStreamError> {
    let src_w = req.source_rect.width;
    let src_h = req.source_rect.height;
    let dst_w = req.dest_rect.width;
    let dst_h = req.dest_rect.height;
    if src_w == dst_w && src_h == dst_h {
        // Unity needs no measured bounds.
        return Ok(());
    }
    if !req.scale_bounds_valid {
        return Err(VpStreamError::ScaleBoundsUnmeasured);
    }
    check_scale_axis(src_w, dst_w, &req.scale_bounds)?;
    check_scale_axis(src_h, dst_h, &req.scale_bounds)
}

/// Cross-multiplied integer ratio check (no floating point).
fn check_scale_axis(src: u32, dst: u32, bounds: &EvoScaleBounds) -> Result<(), VpStreamError> {
    if src == dst {
        return Ok(());
    }
    let (num, den) = if dst > src {
        (bounds.max_upscale_num, bounds.max_upscale_den)
    } else {
        (bounds.max_downscale_num, bounds.max_downscale_den)
    };
    if num == 0 || den == 0 {
        return Err(VpStreamError::ScaleOutOfBounds);
    }
    let (left, right) = if dst > src {
        // dst / src <= max_upscale_num / max_upscale_den
        (
            u64::from(dst)
                .checked_mul(u64::from(den))
                .ok_or(VpStreamError::ScaleOutOfBounds)?,
            u64::from(src)
                .checked_mul(u64::from(num))
                .ok_or(VpStreamError::ScaleOutOfBounds)?,
        )
    } else {
        // src / dst <= max_downscale_num / max_downscale_den
        (
            u64::from(src)
                .checked_mul(u64::from(den))
                .ok_or(VpStreamError::ScaleOutOfBounds)?,
            u64::from(dst)
                .checked_mul(u64::from(num))
                .ok_or(VpStreamError::ScaleOutOfBounds)?,
        )
    };
    if left > right {
        return Err(VpStreamError::ScaleOutOfBounds);
    }
    Ok(())
}

#[cfg(test)]
#[path = "video_processor_model/tests.rs"]
mod tests;
