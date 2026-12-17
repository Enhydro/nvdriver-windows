//! Host tests for the honest-empty video processor capability model (`[V]`).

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
    use nv_win_core::gpu::display::color_cursor_model::{Colorimetry, CscBpc, CscInput, CscRange};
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
