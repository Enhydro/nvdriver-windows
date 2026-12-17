//! Deterministic adversarial fuzz for the honest-empty D3D11 video
//! processor capability model (`[V]`, host only, unwired).
//!
//! Property under test: no accepted content descriptor ever advertises
//! any capability, stream, rate-conversion group, filter, input/output
//! format flag, or creatable processor; every rejected descriptor reports
//! `E_INVALIDARG` from every query rather than an empty success.

use nvdriver_umd64::abi::{DXGI_ERROR_UNSUPPORTED, E_INVALIDARG};
use nvdriver_umd64::video_processor::{
    check_video_processor_format, validate_content_desc, video_processor_caps,
    video_processor_filter_range, video_processor_rate_conversion_caps, Rational,
    VideoProcessorCaps, VideoProcessorContentDesc, VideoProcessorEnumerator, FORMAT_SUPPORT_INPUT,
    FORMAT_SUPPORT_OUTPUT, VIDEO_PROCESSOR_FILTER_COUNT,
};

struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, bound: u32) -> u32 {
        (self.next_u64() % u64::from(bound)) as u32
    }
    fn u32v(&mut self) -> u32 {
        self.next_u64() as u32
    }
    fn sometimes(&mut self, percent: u32) -> bool {
        self.below(100) < percent
    }
}

fn random_rational(rng: &mut XorShift) -> Rational {
    match rng.below(6) {
        0 => Rational {
            numerator: 30_000,
            denominator: 1_001,
        },
        1 => Rational {
            numerator: 60,
            denominator: 1,
        },
        2 => Rational {
            numerator: 0,
            denominator: 1,
        },
        3 => Rational {
            numerator: 1,
            denominator: 0,
        },
        4 => Rational {
            numerator: 0,
            denominator: 0,
        },
        _ => Rational {
            numerator: rng.u32v(),
            denominator: rng.u32v(),
        },
    }
}

fn random_desc(rng: &mut XorShift) -> VideoProcessorContentDesc {
    VideoProcessorContentDesc {
        input_frame_format: match rng.below(5) {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            _ => rng.u32v(),
        },
        input_frame_rate: random_rational(rng),
        input_width: if rng.sometimes(10) { 0 } else { rng.u32v() },
        input_height: if rng.sometimes(10) { 0 } else { rng.u32v() },
        output_frame_rate: random_rational(rng),
        output_width: if rng.sometimes(10) { 0 } else { rng.u32v() },
        output_height: if rng.sometimes(10) { 0 } else { rng.u32v() },
        usage: match rng.below(5) {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            _ => rng.u32v(),
        },
    }
}

fn expected_valid(desc: &VideoProcessorContentDesc) -> bool {
    desc.input_frame_format <= 2
        && desc.usage <= 2
        && desc.input_width != 0
        && desc.input_height != 0
        && desc.output_width != 0
        && desc.output_height != 0
        && desc.input_frame_rate.numerator != 0
        && desc.input_frame_rate.denominator != 0
        && desc.output_frame_rate.numerator != 0
        && desc.output_frame_rate.denominator != 0
}

#[test]
fn fuzz_invariant_no_advertised_capability_for_any_input() {
    let mut rng = XorShift::new(0x5650_4655_5a5a_0001);
    for _ in 0..20_000 {
        let desc = random_desc(&mut rng);
        let valid = expected_valid(&desc);
        assert_eq!(
            validate_content_desc(&desc),
            if valid { Ok(()) } else { Err(E_INVALIDARG) }
        );

        if valid {
            let caps = video_processor_caps(&desc).unwrap();
            assert_eq!(caps, VideoProcessorCaps::EMPTY);
            assert!(caps.is_empty());
            // Check every known bitmask family is clear.
            assert_eq!(caps.device_caps, 0);
            assert_eq!(caps.feature_caps, 0);
            assert_eq!(caps.filter_caps, 0);
            assert_eq!(caps.input_format_caps, 0);
            assert_eq!(caps.auto_stream_caps, 0);
            assert_eq!(caps.stereo_caps, 0);
            assert_eq!(caps.rate_conversion_caps_count, 0);
            assert_eq!(caps.max_input_streams, 0);
            assert_eq!(caps.max_stream_states, 0);

            let enumr = VideoProcessorEnumerator::new(desc).unwrap();
            // Format checks stay S_OK with flags 0, never INPUT or OUTPUT.
            let format = rng.u32v();
            let flags = enumr.check_format(format).unwrap();
            assert_eq!(flags, 0);
            assert_eq!(flags & (FORMAT_SUPPORT_INPUT | FORMAT_SUPPORT_OUTPUT), 0);
            assert_eq!(check_video_processor_format(&desc, format), Ok(0));

            // No rate conversion caps at any index (count is 0).
            let index = rng.u32v();
            assert_eq!(enumr.rate_conversion_caps(index), Err(E_INVALIDARG));
            assert_eq!(
                video_processor_rate_conversion_caps(&desc, index),
                Err(E_INVALIDARG)
            );

            // No filter ranges at any filter index.
            let filter = rng.below(VIDEO_PROCESSOR_FILTER_COUNT + 4);
            assert_eq!(enumr.filter_range(filter), Err(E_INVALIDARG));
            assert_eq!(
                video_processor_filter_range(&desc, filter),
                Err(E_INVALIDARG)
            );

            // Processor creation cannot complete today.
            assert_eq!(enumr.create_processor(), Err(DXGI_ERROR_UNSUPPORTED));
            assert_eq!(enumr.caps().unwrap(), VideoProcessorCaps::EMPTY);
        } else {
            // Malformed desc: every query rejects, no zeroed success.
            assert_eq!(video_processor_caps(&desc), Err(E_INVALIDARG));
            assert_eq!(check_video_processor_format(&desc, 87), Err(E_INVALIDARG));
            assert_eq!(
                video_processor_rate_conversion_caps(&desc, 0),
                Err(E_INVALIDARG)
            );
            assert_eq!(video_processor_filter_range(&desc, 0), Err(E_INVALIDARG));
            assert_eq!(VideoProcessorEnumerator::new(desc), Err(E_INVALIDARG));
        }
    }
}

#[test]
fn fuzz_extreme_dimensions_and_rates_are_total() {
    let mut rng = XorShift::new(0x5650_4655_5a5a_0002);
    let extremes = [0u32, 1, 2, 59, 60, 1_000, 16_384, u32::MAX - 1, u32::MAX];
    for &w in &extremes {
        for &h in &extremes {
            let desc = VideoProcessorContentDesc {
                input_frame_format: VIDEO_FRAME_FORMAT_PROGRESSIVE_FOR_TESTS,
                input_frame_rate: Rational {
                    numerator: 1,
                    denominator: 1,
                },
                input_width: w,
                input_height: h,
                output_frame_rate: Rational {
                    numerator: 1,
                    denominator: 1,
                },
                output_width: w,
                output_height: h,
                usage: 0,
            };
            let ok = w != 0 && h != 0;
            if ok {
                assert_eq!(video_processor_caps(&desc), Ok(VideoProcessorCaps::EMPTY));
            } else {
                assert_eq!(video_processor_caps(&desc), Err(E_INVALIDARG));
            }
        }
    }
    for &num in &extremes {
        for &den in &extremes {
            let desc = VideoProcessorContentDesc {
                input_frame_format: 0,
                input_frame_rate: Rational {
                    numerator: num,
                    denominator: den,
                },
                input_width: 16,
                input_height: 16,
                output_frame_rate: Rational {
                    numerator: num,
                    denominator: den,
                },
                output_width: 16,
                output_height: 16,
                usage: rng.below(3),
            };
            let ok = num != 0 && den != 0;
            assert_eq!(validate_content_desc(&desc).is_ok(), ok, "rate {num}/{den}");
            if ok {
                assert_eq!(video_processor_caps(&desc), Ok(VideoProcessorCaps::EMPTY));
            }
        }
    }
}

#[test]
fn fuzz_core_vp_stream_validator_total_and_overflow_free() {
    use nv_win_core::gpu::display::color_cursor_model::{Colorimetry, CscBpc, CscInput, CscRange};
    use nv_win_core::gpu::video_processor_model::{
        validate_vp_stream, EvoScaleBounds, VpInputFormat, VpOutputFormat, VpRect, VpStreamRequest,
    };

    let mut rng = XorShift::new(0x5650_5f52_4543_5401);
    let inputs = [
        VpInputFormat::Nv12,
        VpInputFormat::P010,
        VpInputFormat::RgbB8G8R8A8,
        VpInputFormat::RgbR10G10B10A2,
    ];
    let outputs = [VpOutputFormat::RgbB8G8R8A8, VpOutputFormat::RgbR10G10B10A2];
    let stds = [Colorimetry::Bt601, Colorimetry::Bt709, Colorimetry::Bt2020];
    let ranges = [CscRange::Limited, CscRange::Full];
    let bpcs = [CscBpc::Bpc8, CscBpc::Bpc10, CscBpc::Bpc12];
    let rect_field = |rng: &mut XorShift| match rng.below(8) {
        0 => 0,
        1 => 1,
        2 => rng.u32v() & 0x0fff,
        3 => u32::MAX - rng.below(2),
        4 => 1920 + rng.below(4),
        _ => rng.u32v(),
    };
    for _ in 0..20_000 {
        let req = VpStreamRequest {
            input_format: inputs[rng.below(4) as usize],
            output_format: outputs[rng.below(2) as usize],
            source_rect: VpRect {
                x: rect_field(&mut rng),
                y: rect_field(&mut rng),
                width: rect_field(&mut rng),
                height: rect_field(&mut rng),
            },
            dest_rect: VpRect {
                x: rect_field(&mut rng),
                y: rect_field(&mut rng),
                width: rect_field(&mut rng),
                height: rect_field(&mut rng),
            },
            clipped_dest_rect: VpRect {
                x: rect_field(&mut rng),
                y: rect_field(&mut rng),
                width: rect_field(&mut rng),
                height: rect_field(&mut rng),
            },
            csc: CscInput::Yuv {
                std: stds[rng.below(3) as usize],
                range: ranges[rng.below(2) as usize],
                bpc: bpcs[rng.below(3) as usize],
            },
            interlaced: rng.sometimes(20),
            scale_bounds: EvoScaleBounds {
                max_upscale_num: rng.below(16),
                max_upscale_den: rng.below(16),
                max_downscale_num: rng.below(16),
                max_downscale_den: rng.below(16),
            },
            scale_bounds_valid: rng.sometimes(60),
        };
        // Total: Ok or a named Err, never panic/overflow (debug asserts on).
        let _ = validate_vp_stream(&req);
    }
}

const VIDEO_FRAME_FORMAT_PROGRESSIVE_FOR_TESTS: u32 = 0;
