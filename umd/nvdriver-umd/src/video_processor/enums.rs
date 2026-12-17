//! Public `D3D11_VIDEO_*` enum mirrors for the video-processor model.
//!
//! Every numeric value below was transcribed from the corresponding public
//! Microsoft Learn enum page on 2026-12-16 (`d3d11.h` names and values):
//! `D3D11_VIDEO_FRAME_FORMAT`, `D3D11_VIDEO_USAGE`,
//! `D3D11_VIDEO_PROCESSOR_{DEVICE,FEATURE,FORMAT,FILTER,AUTO_STREAM,STEREO}_CAPS`,
//! `D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT`, `D3D11_VIDEO_PROCESSOR_FILTER`.

// D3D11_VIDEO_FRAME_FORMAT
/// Frames are progressive (`D3D11_VIDEO_FRAME_FORMAT_PROGRESSIVE`).
pub const VIDEO_FRAME_FORMAT_PROGRESSIVE: u32 = 0;
/// Frames are interlaced, top field first.
pub const VIDEO_FRAME_FORMAT_INTERLACED_TOP_FIELD_FIRST: u32 = 1;
/// Frames are interlaced, bottom field first.
pub const VIDEO_FRAME_FORMAT_INTERLACED_BOTTOM_FIELD_FIRST: u32 = 2;

// D3D11_VIDEO_USAGE
/// Normal real-time video playback.
pub const VIDEO_USAGE_PLAYBACK_NORMAL: u32 = 0;
/// Speed-optimized usage hint.
pub const VIDEO_USAGE_OPTIMAL_SPEED: u32 = 1;
/// Quality-optimized usage hint.
pub const VIDEO_USAGE_OPTIMAL_QUALITY: u32 = 2;

// D3D11_VIDEO_PROCESSOR_DEVICE_CAPS
/// Blends video in linear color space.
pub const DEVICE_CAPS_LINEAR_SPACE: u32 = 0x1;
/// Supports xvYCC color space.
pub const DEVICE_CAPS_XVYCC: u32 = 0x2;
/// Converts range between full and studio RGB.
pub const DEVICE_CAPS_RGB_RANGE_CONVERSION: u32 = 0x4;
/// Applies a YCbCr matrix conversion (for example BT.601 to BT.709).
pub const DEVICE_CAPS_YCBCR_MATRIX_CONVERSION: u32 = 0x8;
/// Supports YUV nominal range (Windows 8.1+).
pub const DEVICE_CAPS_NOMINAL_RANGE: u32 = 0x10;

// D3D11_VIDEO_PROCESSOR_FEATURE_CAPS
/// Sets alpha values on output pixels.
pub const FEATURE_CAPS_ALPHA_FILL: u32 = 0x1;
/// Downsamples video output.
pub const FEATURE_CAPS_CONSTRICTION: u32 = 0x2;
/// Performs luma keying.
pub const FEATURE_CAPS_LUMA_KEY: u32 = 0x4;
/// Applies alpha from palette entries.
pub const FEATURE_CAPS_ALPHA_PALETTE: u32 = 0x8;
/// Legacy limited-capability video processor marker.
pub const FEATURE_CAPS_LEGACY: u32 = 0x10;
/// Supports 3D stereo video.
pub const FEATURE_CAPS_STEREO: u32 = 0x20;
/// Rotates input by 90/180/270 degrees.
pub const FEATURE_CAPS_ROTATION: u32 = 0x40;
/// Supports per-stream alpha.
pub const FEATURE_CAPS_ALPHA_STREAM: u32 = 0x80;
/// Supports stream pixel aspect ratio control.
pub const FEATURE_CAPS_PIXEL_ASPECT_RATIO: u32 = 0x100;
/// Supports mirroring.
pub const FEATURE_CAPS_MIRROR: u32 = 0x200;
/// Supports shader usage.
pub const FEATURE_CAPS_SHADER_USAGE: u32 = 0x400;
/// Carries HDR10 metadata (for example `VideoProcessorSetStreamHDR10Metadata`).
pub const FEATURE_CAPS_METADATA_HDR10: u32 = 0x800;

// D3D11_VIDEO_PROCESSOR_FORMAT_CAPS
/// Deinterlaces interlaced RGB input.
pub const FORMAT_CAPS_RGB_INTERLACED: u32 = 0x1;
/// Applies color adjustment to RGB video.
pub const FORMAT_CAPS_RGB_PROCAMP: u32 = 0x2;
/// Performs luma keying on RGB video.
pub const FORMAT_CAPS_RGB_LUMA_KEY: u32 = 0x4;
/// Deinterlaces palettized input.
pub const FORMAT_CAPS_PALETTE_INTERLACED: u32 = 0x8;

// D3D11_VIDEO_PROCESSOR_FILTER_CAPS
/// Brightness adjustment.
pub const FILTER_CAPS_BRIGHTNESS: u32 = 0x1;
/// Contrast adjustment.
pub const FILTER_CAPS_CONTRAST: u32 = 0x2;
/// Hue adjustment.
pub const FILTER_CAPS_HUE: u32 = 0x4;
/// Saturation adjustment.
pub const FILTER_CAPS_SATURATION: u32 = 0x8;
/// Noise reduction.
pub const FILTER_CAPS_NOISE_REDUCTION: u32 = 0x10;
/// Edge enhancement.
pub const FILTER_CAPS_EDGE_ENHANCEMENT: u32 = 0x20;
/// Anamorphic scaling.
pub const FILTER_CAPS_ANAMORPHIC_SCALING: u32 = 0x40;
/// Stereo view offset adjustment.
pub const FILTER_CAPS_STEREO_ADJUSTMENT: u32 = 0x80;

/// Count of `D3D11_VIDEO_PROCESSOR_FILTER` values (0..=7), each mapping
/// one-to-one onto the matching `FILTER_CAPS_*` bit above.
pub const VIDEO_PROCESSOR_FILTER_COUNT: u32 = 8;

// D3D11_VIDEO_PROCESSOR_AUTO_STREAM_CAPS
/// Automatic denoise.
pub const AUTO_STREAM_CAPS_DENOISE: u32 = 0x1;
/// Automatic deringing.
pub const AUTO_STREAM_CAPS_DERINGING: u32 = 0x2;
/// Automatic edge enhancement.
pub const AUTO_STREAM_CAPS_EDGE_ENHANCEMENT: u32 = 0x4;
/// Automatic color correction.
pub const AUTO_STREAM_CAPS_COLOR_CORRECTION: u32 = 0x8;
/// Flesh-tone mapping.
pub const AUTO_STREAM_CAPS_FLESH_TONE_MAPPING: u32 = 0x10;
/// Image stabilization.
pub const AUTO_STREAM_CAPS_IMAGE_STABILIZATION: u32 = 0x20;
/// Enhanced image resolution (`SUPER_RESOLUTION`).
pub const AUTO_STREAM_CAPS_SUPER_RESOLUTION: u32 = 0x40;
/// Anamorphic scaling.
pub const AUTO_STREAM_CAPS_ANAMORPHIC_SCALING: u32 = 0x80;

// D3D11_VIDEO_PROCESSOR_STEREO_CAPS
/// Supports mono-offset stereo format.
pub const STEREO_CAPS_MONO_OFFSET: u32 = 0x1;
/// Supports row-interleaved stereo format.
pub const STEREO_CAPS_ROW_INTERLEAVED: u32 = 0x2;
/// Supports column-interleaved stereo format.
pub const STEREO_CAPS_COLUMN_INTERLEAVED: u32 = 0x4;
/// Supports checkerboard stereo format.
pub const STEREO_CAPS_CHECKERBOARD: u32 = 0x8;
/// Supports flipping one or both stereo views.
pub const STEREO_CAPS_FLIP_MODE: u32 = 0x10;

// D3D11_VIDEO_PROCESSOR_FORMAT_SUPPORT
/// Format can be used as processor input.
pub const FORMAT_SUPPORT_INPUT: u32 = 0x1;
/// Format can be used as processor output.
pub const FORMAT_SUPPORT_OUTPUT: u32 = 0x2;
