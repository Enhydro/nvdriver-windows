//! Tests for `video_processor_model` (`[A]` hand-built vectors, no VM/H).
use super::super::display::color_cursor_model::{
    select_csc, Colorimetry, CscBpc, CscInput, CscRange, CSC_2020_FULL_12, CSC_601_FULL_10,
    CSC_601_LTD, CSC_709_LTD,
};
use super::*;

fn rect(x: u32, y: u32, width: u32, height: u32) -> VpRect {
    VpRect {
        x,
        y,
        width,
        height,
    }
}

fn bounds_2to1() -> EvoScaleBounds {
    EvoScaleBounds {
        max_upscale_num: 2,
        max_upscale_den: 1,
        max_downscale_num: 2,
        max_downscale_den: 1,
    }
}

fn valid_request() -> VpStreamRequest {
    VpStreamRequest {
        input_format: VpInputFormat::Nv12,
        output_format: VpOutputFormat::RgbB8G8R8A8,
        source_rect: rect(0, 0, 640, 360),
        dest_rect: rect(0, 0, 1280, 720),
        clipped_dest_rect: rect(0, 0, 1280, 720),
        csc: CscInput::Yuv {
            std: Colorimetry::Bt709,
            range: CscRange::Limited,
            bpc: CscBpc::Bpc8,
        },
        interlaced: false,
        scale_bounds: bounds_2to1(),
        scale_bounds_valid: true,
    }
}

#[test]
fn progressive_valid_stream_and_uniform_crop() {
    let req = valid_request();
    let out = validate_vp_stream(&req).expect("valid progressive stream");
    assert_eq!(out.chroma_aligned_src, rect(0, 0, 640, 360));
    // Validator must reuse the color_cursor_model preset table.
    assert!(core::ptr::eq(out.csc, select_csc(req.csc)));
}

#[test]
fn rejects_interlaced() {
    let mut req = valid_request();
    req.interlaced = true;
    assert_eq!(
        validate_vp_stream(&req),
        Err(VpStreamError::InterlacedUnsupported)
    );
}

#[test]
fn format_pair_matrix() {
    let inputs = [
        VpInputFormat::Nv12,
        VpInputFormat::P010,
        VpInputFormat::RgbB8G8R8A8,
        VpInputFormat::RgbR10G10B10A2,
    ];
    let outputs = [VpOutputFormat::RgbB8G8R8A8, VpOutputFormat::RgbR10G10B10A2];
    for input in inputs {
        for output in outputs {
            let mut req = valid_request();
            req.input_format = input;
            req.output_format = output;
            let allowed = matches!(input, VpInputFormat::Nv12 | VpInputFormat::P010);
            if allowed {
                assert!(validate_vp_stream(&req).is_ok(), "{input:?}->{output:?}");
            } else {
                assert_eq!(
                    validate_vp_stream(&req),
                    Err(VpStreamError::BadFormatPair),
                    "{input:?}->{output:?}"
                );
            }
        }
    }
}

#[test]
fn empty_rect_fields_reject() {
    let mut req = valid_request();
    req.source_rect.width = 0;
    assert_eq!(validate_vp_stream(&req), Err(VpStreamError::EmptyRect));
    let mut req = valid_request();
    req.source_rect.height = 0;
    assert_eq!(validate_vp_stream(&req), Err(VpStreamError::EmptyRect));
    let mut req = valid_request();
    req.dest_rect.width = 0;
    assert_eq!(validate_vp_stream(&req), Err(VpStreamError::EmptyRect));
    let mut req = valid_request();
    req.clipped_dest_rect.height = 0;
    assert_eq!(validate_vp_stream(&req), Err(VpStreamError::EmptyRect));
}

#[test]
fn chroma_odd_x_y_width_height_reject_for_yuv420() {
    let fields: [fn(&mut VpRect); 4] = [
        |r| r.x += 1,
        |r| r.y += 1,
        |r| r.width += 1,
        |r| r.height += 1,
    ];
    for input in [VpInputFormat::Nv12, VpInputFormat::P010] {
        for mutate in fields {
            let mut req = valid_request();
            req.input_format = input;
            mutate(&mut req.source_rect);
            assert_eq!(
                validate_vp_stream(&req),
                Err(VpStreamError::ChromaMisaligned),
                "{input:?}"
            );
        }
    }
}

#[test]
fn chroma_odd_derived_crop_rejects() {
    // Source width 1920 scaled to dest width 1000, clipped width 1:
    // proportional crop width = floor(1 * 1920 / 1000) = 1 (odd).
    let mut req = valid_request();
    req.source_rect = rect(0, 0, 1920, 100);
    req.dest_rect = rect(0, 0, 1000, 100);
    req.clipped_dest_rect = rect(0, 0, 1, 100);
    assert_eq!(
        validate_vp_stream(&req),
        Err(VpStreamError::ChromaMisaligned)
    );
}

#[test]
fn crop_goldens_follow_proportional_source_mapping() {
    // Right/bottom half of a 2x upscale maps to right/bottom half source.
    let mut req = valid_request();
    req.source_rect = rect(0, 0, 1920, 1080);
    req.dest_rect = rect(0, 0, 3840, 2160);
    req.clipped_dest_rect = rect(1920, 1080, 1920, 1080);
    let out = validate_vp_stream(&req).unwrap();
    assert_eq!(out.chroma_aligned_src, rect(960, 540, 960, 540));

    // Left/top clip keeps source origin at zero.
    req.clipped_dest_rect = rect(0, 0, 1920, 1080);
    let out = validate_vp_stream(&req).unwrap();
    assert_eq!(out.chroma_aligned_src, rect(0, 0, 960, 540));

    // Offset destination and clipped subset inside it.
    req.source_rect = rect(100, 50, 640, 360);
    req.dest_rect = rect(200, 100, 1280, 720);
    req.clipped_dest_rect = rect(840, 460, 640, 360);
    let out = validate_vp_stream(&req).unwrap();
    assert_eq!(out.chroma_aligned_src, rect(420, 230, 320, 180));
}

#[test]
fn crop_fully_outside_or_malformed_is_empty_rect() {
    let mut req = valid_request();
    req.source_rect = rect(0, 0, 1920, 1080);
    req.dest_rect = rect(0, 0, 3840, 2160);
    // Clipped rect entirely beyond the destination's right/bottom edge.
    req.clipped_dest_rect = rect(3840, 0, 320, 1080);
    assert_eq!(validate_vp_stream(&req), Err(VpStreamError::EmptyRect));
    // Clipped origin before destination origin.
    req.dest_rect = rect(100, 0, 3840, 2160);
    req.clipped_dest_rect = rect(0, 0, 320, 1080);
    assert_eq!(validate_vp_stream(&req), Err(VpStreamError::EmptyRect));
    // Clipped rect extends past destination even though origin is inside.
    req.dest_rect = rect(0, 0, 3840, 2160);
    req.clipped_dest_rect = rect(3800, 0, 320, 1080);
    assert_eq!(validate_vp_stream(&req), Err(VpStreamError::EmptyRect));
}

#[test]
fn scale_table_unmeasured_unity_bounded_and_out_of_bounds() {
    // Unity with unmeasured bounds is allowed: 1:1 needs no bounds.
    let mut req = valid_request();
    req.source_rect = rect(0, 0, 640, 360);
    req.dest_rect = rect(0, 0, 640, 360);
    req.clipped_dest_rect = rect(0, 0, 640, 360);
    req.scale_bounds = EvoScaleBounds {
        max_upscale_num: 0,
        max_upscale_den: 0,
        max_downscale_num: 0,
        max_downscale_den: 0,
    };
    req.scale_bounds_valid = false;
    assert!(validate_vp_stream(&req).is_ok());

    // 2:1 with unmeasured bounds rejects.
    req.dest_rect = rect(0, 0, 1280, 720);
    req.clipped_dest_rect = rect(0, 0, 1280, 720);
    assert_eq!(
        validate_vp_stream(&req),
        Err(VpStreamError::ScaleBoundsUnmeasured)
    );

    // 2:1 with bounded 2:1 passes.
    req.scale_bounds = bounds_2to1();
    req.scale_bounds_valid = true;
    assert!(validate_vp_stream(&req).is_ok());

    // 8:1 request with 4:1 bounds rejects.
    req.source_rect = rect(0, 0, 320, 180);
    req.dest_rect = rect(0, 0, 2560, 1440);
    req.clipped_dest_rect = rect(0, 0, 2560, 1440);
    req.scale_bounds = EvoScaleBounds {
        max_upscale_num: 4,
        max_upscale_den: 1,
        max_downscale_num: 4,
        max_downscale_den: 1,
    };
    assert_eq!(
        validate_vp_stream(&req),
        Err(VpStreamError::ScaleOutOfBounds)
    );

    // Zero denominator is defensive fail-closed, never divide-by-zero.
    req.source_rect = rect(0, 0, 640, 360);
    req.dest_rect = rect(0, 0, 1280, 720);
    req.clipped_dest_rect = rect(0, 0, 1280, 720);
    req.scale_bounds = EvoScaleBounds {
        max_upscale_num: 4,
        max_upscale_den: 0,
        max_downscale_num: 4,
        max_downscale_den: 1,
    };
    assert_eq!(
        validate_vp_stream(&req),
        Err(VpStreamError::ScaleOutOfBounds)
    );
}

#[test]
fn scale_downscale_bounds() {
    let mut req = valid_request();
    req.source_rect = rect(0, 0, 1280, 720);
    req.dest_rect = rect(0, 0, 640, 360);
    req.clipped_dest_rect = rect(0, 0, 640, 360);
    assert!(validate_vp_stream(&req).is_ok());

    req.scale_bounds = EvoScaleBounds {
        max_upscale_num: 4,
        max_upscale_den: 1,
        max_downscale_num: 2,
        max_downscale_den: 1,
    };
    req.source_rect = rect(0, 0, 5120, 2880);
    req.dest_rect = rect(0, 0, 640, 360);
    req.clipped_dest_rect = rect(0, 0, 640, 360);
    assert_eq!(
        validate_vp_stream(&req),
        Err(VpStreamError::ScaleOutOfBounds)
    );
}

#[test]
fn csc_goldens_all_selector_combinations() {
    let stds = [Colorimetry::Bt601, Colorimetry::Bt709, Colorimetry::Bt2020];
    let ranges = [CscRange::Limited, CscRange::Full];
    let bpcs = [CscBpc::Bpc8, CscBpc::Bpc10, CscBpc::Bpc12];
    let mut combos = 0usize;
    for std in stds {
        for range in ranges {
            for bpc in bpcs {
                let input = CscInput::Yuv { std, range, bpc };
                let mut req = valid_request();
                req.input_format = VpInputFormat::Nv12;
                req.csc = input;
                let out = validate_vp_stream(&req).unwrap();
                let expected = select_csc(input);
                assert!(core::ptr::eq(out.csc, expected), "ptr {input:?}");
                assert_eq!(*out.csc, *expected);
                combos += 1;
            }
        }
    }
    assert_eq!(combos, 18);

    // Spot-check reused preset identities without duplicating constants.
    let goldens = [
        (
            CscInput::Yuv {
                std: Colorimetry::Bt601,
                range: CscRange::Limited,
                bpc: CscBpc::Bpc8,
            },
            &CSC_601_LTD,
        ),
        (
            CscInput::Yuv {
                std: Colorimetry::Bt601,
                range: CscRange::Full,
                bpc: CscBpc::Bpc10,
            },
            &CSC_601_FULL_10,
        ),
        (
            CscInput::Yuv {
                std: Colorimetry::Bt709,
                range: CscRange::Limited,
                bpc: CscBpc::Bpc12,
            },
            &CSC_709_LTD,
        ),
        (
            CscInput::Yuv {
                std: Colorimetry::Bt2020,
                range: CscRange::Full,
                bpc: CscBpc::Bpc12,
            },
            &CSC_2020_FULL_12,
        ),
    ];
    for (input, expected) in goldens {
        let mut req = valid_request();
        req.csc = input;
        let out = validate_vp_stream(&req).unwrap();
        assert_eq!(out.csc, expected);
    }
}
