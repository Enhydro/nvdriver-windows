//! Tests for `color_cursor_model` (`[A]` hand-built vectors, no VM/H).
use super::super::edid::EdidError;
use super::super::hdr_static_model::{
    decode_edid_hdr_info, ColorimetryInfo, HdrStaticError, HdrStaticInfo, SinkHdrInfo,
};
use super::super::mpo_model::DisplayTiming;
use super::*;

fn mode_1080p() -> DisplayTiming {
    DisplayTiming {
        width: 1920,
        height: 1080,
        refresh_millihz: 60_000,
        pixel_clock_khz: 148_500,
    }
}

#[test]
fn lut_identity_exact() {
    let mut buf = [0u16; 3 * 4];
    assert_eq!(build_identity_lut(&mut buf, 4, 3), Ok(4));
    // Linear ramp 0, 21845, 43690, 65535 per channel, interleaved.
    assert_eq!(buf[0], 0);
    assert_eq!(buf[3], 21845);
    assert_eq!(buf[6], 43690);
    assert_eq!(buf[9], 65535);
    assert_eq!(buf[10], 65535);
    assert_eq!(validate_lut(&buf, 3), Ok(4));
    // Single channel also validates.
    let mut mono = [0u16; 8];
    assert_eq!(build_identity_lut(&mut mono, 8, 1), Ok(8));
    assert_eq!(validate_lut(&mono, 1), Ok(8));
}

#[test]
fn lut_rejects_bad_shapes() {
    let mut buf = [0u16; 8];
    assert_eq!(build_identity_lut(&mut buf, 1, 1), Err(LutError::TooLong));
    assert_eq!(
        build_identity_lut(&mut buf, 2, 0),
        Err(LutError::BadChannels)
    );
    assert_eq!(
        build_identity_lut(&mut buf, 2, 5),
        Err(LutError::BadChannels)
    );
    assert_eq!(
        build_identity_lut(&mut buf, 3000, 1),
        Err(LutError::TooLong)
    );
    assert_eq!(
        build_identity_lut(&mut buf[..3], 2, 2),
        Err(LutError::TooLong)
    );
    assert_eq!(validate_lut(&[], 3), Err(LutError::Empty));
    assert_eq!(validate_lut(&[1, 2, 3], 2), Err(LutError::BadChannels));
    assert_eq!(validate_lut(&[1, 2, 3], 0), Err(LutError::BadChannels));
}

#[test]
fn lut_rejects_non_monotonic() {
    // Decreasing red channel at entry 1 (100 -> 50).
    let bad = [100u16, 100, 100, 50, 200, 200, 65535, 65535, 65535];
    assert_eq!(validate_lut(&bad, 3), Err(LutError::NotMonotonic));
}

#[test]
fn srgb_endpoints_monotonic_midpoint() {
    let mut buf = [0u16; 256];
    assert_eq!(build_srgb_lut(&mut buf, 256, 1), Ok(256));
    assert_eq!(buf[0], 0);
    assert_eq!(buf[255], 65535);
    // Monotone non-decreasing.
    assert_eq!(validate_lut(&buf, 1), Ok(256));
    // Midpoint i=128 (L=128/255): sRGB ~= 0.73665 -> 48276 +/- 4 LSB.
    let mid = buf[128];
    assert!((48272..=48280).contains(&mid));
    // Quarter i=64 (L=64/255): sRGB ~= 0.53807 -> 35262 +/- 4 LSB.
    let q = buf[64];
    assert!((35258..=35266).contains(&q));
    assert!(q < mid);
}

#[test]
fn csc_identity_and_selection() {
    // RGB always passes through.
    assert_eq!(select_csc(CscInput::Rgb), &CSC_IDENTITY);
    // Limited shares one table across bit depths.
    assert_eq!(
        select_csc(CscInput::Yuv {
            std: Colorimetry::Bt709,
            range: CscRange::Limited,
            bpc: CscBpc::Bpc8,
        }),
        select_csc(CscInput::Yuv {
            std: Colorimetry::Bt709,
            range: CscRange::Limited,
            bpc: CscBpc::Bpc12,
        })
    );
    // Every (std, range, bpc) combo selects a valid table.
    let stds = [Colorimetry::Bt601, Colorimetry::Bt709, Colorimetry::Bt2020];
    let ranges = [CscRange::Limited, CscRange::Full];
    let bpcs = [CscBpc::Bpc8, CscBpc::Bpc10, CscBpc::Bpc12];
    let mut i = 0;
    while i < stds.len() {
        let mut j = 0;
        while j < ranges.len() {
            let mut k = 0;
            while k < bpcs.len() {
                let m = select_csc(CscInput::Yuv {
                    std: stds[i],
                    range: ranges[j],
                    bpc: bpcs[k],
                });
                // Identity element sanity: diagonal must be positive.
                assert!(m.m[0][0] > 0 && m.m[1][1] > 0 && m.m[2][2] > 0);
                k += 1;
            }
            j += 1;
        }
        i += 1;
    }
    // 709 limited matches the open table's first row ([A] spot check).
    let m709 = select_csc(CscInput::Yuv {
        std: Colorimetry::Bt709,
        range: CscRange::Limited,
        bpc: CscBpc::Bpc8,
    });
    assert_eq!(m709.m[0], [0x1CCB7, 0x12B3C, 0, 0x1F06F1u32 as i32]);
    // Identity application is exact in S3.16 (1.0 = 0x10000).
    assert_eq!(
        apply_csc(&CSC_IDENTITY, 0x10000, 0x20000, 0x30000),
        [0x10000, 0x20000, 0x30000]
    );
    // Saturation clamps instead of wrapping. Per-term saturating
    // multiply makes extreme-input outputs implementation-pinned:
    // R/B saturate to MAX, G lands on the deterministic partial sum.
    let hot = apply_csc(&CSC_709_LTD, i32::MAX, i32::MAX, i32::MAX);
    assert_eq!(hot[0], i32::MAX);
    assert_eq!(hot[2], i32::MAX);
    assert_eq!(hot[1], 538_955_053);
    let cold = apply_csc(&CSC_709_LTD, i32::MIN, i32::MIN, i32::MIN);
    assert_eq!(cold[0], i32::MIN);
    assert_eq!(cold[2], i32::MIN);
}

#[test]
fn cursor_sizes_and_hotspot() {
    assert_eq!(CursorSize::from_pixels(64), Some(CursorSize::S64));
    assert_eq!(CursorSize::from_pixels(128), Some(CursorSize::S128));
    assert_eq!(CursorSize::from_pixels(256), Some(CursorSize::S256));
    assert_eq!(CursorSize::from_pixels(63), None);
    assert_eq!(CursorSize::from_pixels(65), None);
    assert_eq!(CursorSize::from_pixels(0), None);
    // Hotspot strictly inside: size-1 ok, size rejected.
    assert!(validate_pointer(64, CursorFormat::Argb8888, 63, 63, 1).is_ok());
    assert_eq!(
        validate_pointer(64, CursorFormat::Argb8888, 64, 0, 1),
        Err(CursorError::BadHotspot)
    );
    assert_eq!(
        validate_pointer(64, CursorFormat::Argb8888, 0, 64, 1),
        Err(CursorError::BadHotspot)
    );
    assert_eq!(
        validate_pointer(65, CursorFormat::Argb8888, 0, 0, 1),
        Err(CursorError::BadSize)
    );
    assert_eq!(
        validate_pointer(128, CursorFormat::PremulArgb8888, 10, 10, 0),
        Err(CursorError::NoSurface)
    );
}

#[test]
fn cursor_visibility_clipping() {
    let mode = mode_1080p();
    // Fully inside.
    let (v, r) = clip_cursor(&mode, 64, 100, 100);
    assert_eq!(v, CursorVisibility::FullyVisible);
    assert_eq!((r.x0, r.y0, r.x1, r.y1), (100, 100, 164, 164));
    // Partially off the right/bottom.
    let (v, r) = clip_cursor(&mode, 64, 1900, 1060);
    assert_eq!(v, CursorVisibility::PartiallyVisible);
    assert_eq!((r.x0, r.y0, r.x1, r.y1), (1900, 1060, 1920, 1080));
    // Partially off the left/top (negative origin).
    let (v, r) = clip_cursor(&mode, 128, -64, -32);
    assert_eq!(v, CursorVisibility::PartiallyVisible);
    assert_eq!((r.x0, r.y0, r.x1, r.y1), (0, 0, 64, 96));
    // Fully off-screen in each direction.
    assert_eq!(
        clip_cursor(&mode, 64, 1920, 0).0,
        CursorVisibility::OffScreen
    );
    assert_eq!(
        clip_cursor(&mode, 64, 0, 1080).0,
        CursorVisibility::OffScreen
    );
    assert_eq!(
        clip_cursor(&mode, 64, -64, 500).0,
        CursorVisibility::OffScreen
    );
    assert_eq!(
        clip_cursor(&mode, 64, 500, -64).0,
        CursorVisibility::OffScreen
    );
    // Extreme positions never panic (saturating).
    assert_eq!(
        clip_cursor(&mode, 256, i32::MAX, i32::MAX).0,
        CursorVisibility::OffScreen
    );
    assert_eq!(
        clip_cursor(&mode, 256, i32::MIN, i32::MIN).0,
        CursorVisibility::OffScreen
    );
}

#[test]
fn cursor_show_needs_surface() {
    let mut st = CursorState::new();
    // Show with no pointer fails; never reports visible.
    assert_eq!(plan_show(&mut st), Err(CursorError::NotVisible));
    assert!(!st.visible);
    // Set pointer without show: programmed but hidden.
    let p = plan_set_pointer(&mut st, 64, CursorFormat::Argb8888, 0, 0, 0x1000, false).unwrap();
    assert_eq!(p.len, 1);
    assert!(!st.visible);
    // Show now succeeds.
    let p = plan_show(&mut st).unwrap();
    assert_eq!(p.len, 1);
    assert!(st.visible);
    // Set pointer with show in one plan.
    let mut st2 = CursorState::new();
    let p = plan_set_pointer(
        &mut st2,
        128,
        CursorFormat::PremulArgb8888,
        10,
        20,
        0x2000,
        true,
    )
    .unwrap();
    assert_eq!(p.len, 2);
    assert!(st2.visible);
    // Hide is idempotent; move records position.
    plan_hide(&mut st2).unwrap();
    assert!(!st2.visible);
    plan_hide(&mut st2).unwrap();
    plan_move(&mut st2, -8, 4000).unwrap();
    assert_eq!((st2.x, st2.y), (-8, 4000));
}

#[test]
fn cursor_plan_deterministic() {
    let mut a = CursorState::new();
    let mut b = CursorState::new();
    let pa = plan_set_pointer(&mut a, 256, CursorFormat::Argb8888, 5, 5, 0x3000, true).unwrap();
    let pb = plan_set_pointer(&mut b, 256, CursorFormat::Argb8888, 5, 5, 0x3000, true).unwrap();
    assert_eq!(pa, pb);
    let mut e1 = [0u8; 128];
    let mut e2 = [0u8; 128];
    let n1 = encode_plan(&pa, &mut e1);
    let n2 = encode_plan(&pb, &mut e2);
    assert_eq!(n1, n2);
    assert_eq!(&e1[..n1], &e2[..n2]);
    // XorMask is accepted but flagged UNVERIFIED for the KMD to decide.
    let mut st = CursorState::new();
    assert!(plan_set_pointer(&mut st, 64, CursorFormat::XorMask, 0, 0, 0x4000, false).is_ok());
}

#[test]
fn csc_validation_envelope_all_presets_and_boundaries() {
    // Every selectable preset is inside the coefficient envelope.
    assert_eq!(validate_csc(&CSC_IDENTITY), Ok(()));
    let stds = [Colorimetry::Bt601, Colorimetry::Bt709, Colorimetry::Bt2020];
    let ranges = [CscRange::Limited, CscRange::Full];
    let bpcs = [CscBpc::Bpc8, CscBpc::Bpc10, CscBpc::Bpc12];
    let mut i = 0;
    while i < stds.len() {
        let mut j = 0;
        while j < ranges.len() {
            let mut k = 0;
            while k < bpcs.len() {
                let m = select_csc(CscInput::Yuv {
                    std: stds[i],
                    range: ranges[j],
                    bpc: bpcs[k],
                });
                assert_eq!(validate_csc(m), Ok(()));
                k += 1;
            }
            j += 1;
        }
        i += 1;
    }
    // Boundary values pass; one step outside rejects, in coefficients
    // and in the offset column alike.
    let mut m = CSC_IDENTITY;
    m.m[0][0] = CSC_COEF_MAX;
    assert_eq!(validate_csc(&m), Ok(()));
    m.m[0][0] = CSC_COEF_MAX + 1;
    assert_eq!(validate_csc(&m), Err(CscError::CoefOutOfRange));
    m.m[0][0] = CSC_COEF_MIN;
    assert_eq!(validate_csc(&m), Ok(()));
    m.m[0][0] = CSC_COEF_MIN - 1;
    assert_eq!(validate_csc(&m), Err(CscError::CoefOutOfRange));
    let mut off = CSC_IDENTITY;
    off.m[2][3] = CSC_COEF_MAX + 1;
    assert_eq!(validate_csc(&off), Err(CscError::CoefOutOfRange));
}

#[test]
fn csc_identity_roundtrip_and_preset_white_black() {
    // Identity is an exact round-trip (apply twice == input) for
    // in-range samples, including negative components.
    let samples = [
        [0, 0, 0],
        [0x10000, 0x10000, 0x10000],
        [0x1234, -0x1000, 0x7FFF],
        [0x1_FFFF, 0x8000, -0x8000],
    ];
    for s in samples {
        let once = apply_csc(&CSC_IDENTITY, s[0], s[1], s[2]);
        let twice = apply_csc(&CSC_IDENTITY, once[0], once[1], once[2]);
        assert_eq!(twice, s);
    }
    // Resolved scaling (T-e follow-up, OGM 620 nvkms-evo3.c): presets are
    // signed 21-bit S5.16 with FMT column order [Cr, Y, Cb]; apply_csc
    // sign-extends accordingly. Full-range white (Cr=0.5, Y=1.0, Cb=0.5
    // in code units (0x8000, 0x10000, 0x8000)) maps to ~1.0 and
    // full-range black (0x8000, 0, 0x8000) to ~0, within table rounding.
    let stds = [Colorimetry::Bt601, Colorimetry::Bt709, Colorimetry::Bt2020];
    let bpcs = [CscBpc::Bpc8, CscBpc::Bpc10, CscBpc::Bpc12];
    let mut i = 0;
    while i < stds.len() {
        let mut k = 0;
        while k < bpcs.len() {
            for input in [
                CscInput::Yuv {
                    std: stds[i],
                    range: CscRange::Full,
                    bpc: bpcs[k],
                },
                CscInput::Yuv {
                    std: stds[i],
                    range: CscRange::Limited,
                    bpc: bpcs[k],
                },
            ] {
                let m = select_csc(input);
                let full = input
                    == CscInput::Yuv {
                        std: stds[i],
                        range: CscRange::Full,
                        bpc: bpcs[k],
                    };
                // FULL: white Y=1.0; LTD: white Y=235/255, black Y=16/255.
                let (wy, by) = if full {
                    (0x10000, 0)
                } else {
                    (60_416, 4_112) // round(235/255*65536), round(16/255*65536)
                };
                let white = apply_csc(m, 0x8000, wy, 0x8000);
                let black = apply_csc(m, 0x8000, by, 0x8000);
                for ch in white {
                    assert!(
                        (0x10000 - 0x1000..=0x10000 + 0x1000).contains(&ch),
                        "white channel {ch:#x} out of tolerance"
                    );
                }
                for ch in black {
                    assert!(
                        (-0x1000..=0x1000).contains(&ch),
                        "black channel {ch:#x} out of tolerance"
                    );
                }
            }
            k += 1;
        }
        i += 1;
    }
}

#[test]
fn lut_max_size_and_degenerate() {
    // Max-size identity + sRGB LUTs validate with exact endpoints.
    let mut buf = [0u16; 3 * 1024];
    assert_eq!(build_identity_lut(&mut buf, 1024, 3), Ok(1024));
    assert_eq!(validate_lut(&buf, 3), Ok(1024));
    assert_eq!(buf[0], 0);
    assert_eq!(buf[3 * 1023], LUT_MAX_VALUE);
    let mut sbuf = [0u16; 1024];
    assert_eq!(build_srgb_lut(&mut sbuf, 1024, 1), Ok(1024));
    assert_eq!(validate_lut(&sbuf, 1), Ok(1024));
    assert_eq!((sbuf[0], sbuf[1023]), (0, LUT_MAX_VALUE));
    // Degenerate 2-entry sRGB ramp is exactly the endpoints.
    let mut two = [9u16; 2];
    assert_eq!(build_srgb_lut(&mut two, 2, 1), Ok(2));
    assert_eq!(two, [0, LUT_MAX_VALUE]);
}

#[test]
fn cursor_pitch_planner() {
    assert_eq!(cursor_bytes_per_pixel(CursorFormat::Argb8888), 4);
    assert_eq!(cursor_bytes_per_pixel(CursorFormat::PremulArgb8888), 4);
    assert_eq!(
        cursor_min_pitch_bytes(CursorSize::S64, CursorFormat::Argb8888),
        256
    );
    assert_eq!(
        cursor_min_pitch_bytes(CursorSize::S256, CursorFormat::PremulArgb8888),
        1024
    );
    assert_eq!(
        cursor_min_pitch_bytes(CursorSize::S64, CursorFormat::XorMask),
        8
    );
    assert_eq!(
        cursor_min_pitch_bytes(CursorSize::S256, CursorFormat::XorMask),
        32
    );
    // Minimum and padded pitches accepted; below-minimum rejected.
    assert_eq!(
        validate_cursor_pitch(CursorSize::S64, CursorFormat::Argb8888, 256),
        Ok(256)
    );
    assert_eq!(
        validate_cursor_pitch(CursorSize::S64, CursorFormat::Argb8888, 512),
        Ok(512)
    );
    assert_eq!(
        validate_cursor_pitch(CursorSize::S64, CursorFormat::Argb8888, 255),
        Err(CursorError::BadPitch)
    );
    assert_eq!(
        validate_cursor_pitch(CursorSize::S128, CursorFormat::XorMask, 15),
        Err(CursorError::BadPitch)
    );
    assert_eq!(
        validate_cursor_pitch(CursorSize::S128, CursorFormat::XorMask, 16),
        Ok(16)
    );
}

#[test]
fn cursor_position_plan_hotspot_edges() {
    let mode = mode_1080p();
    let mut st = CursorState::new();
    // No programmed pointer: positioning is rejected (no fake visibility).
    assert_eq!(
        plan_cursor_position(&st, &mode, 100, 100),
        Err(CursorError::NotVisible)
    );
    // 64px pointer, hotspot (10, 20).
    plan_set_pointer(&mut st, 64, CursorFormat::Argb8888, 10, 20, 0x5000, true).unwrap();
    // Hotspot at (110, 120) -> top-left (100, 100), fully visible.
    let p = plan_cursor_position(&st, &mode, 110, 120).unwrap();
    assert_eq!((p.pos_x, p.pos_y), (110, 120));
    assert_eq!((p.top_left_x, p.top_left_y), (100, 100));
    assert_eq!(p.visibility, CursorVisibility::FullyVisible);
    assert_eq!(
        (p.clip.x0, p.clip.y0, p.clip.x1, p.clip.y1),
        (100, 100, 164, 164)
    );
    // Hotspot near the corner -> negative top-left, partially clipped.
    let p = plan_cursor_position(&st, &mode, 5, 5).unwrap();
    assert_eq!((p.top_left_x, p.top_left_y), (-5, -15));
    assert_eq!(p.visibility, CursorVisibility::PartiallyVisible);
    assert_eq!((p.clip.x0, p.clip.y0, p.clip.x1, p.clip.y1), (0, 0, 59, 49));
    // Planning does not mutate state.
    assert_eq!((st.x, st.y), (0, 0));
    // Saturating extremes never panic and classify off-screen.
    assert_eq!(cursor_top_left(i32::MIN, 10), i32::MIN);
    assert_eq!(cursor_top_left(i32::MAX, 10), i32::MAX - 10);
    let p = plan_cursor_position(&st, &mode, i32::MIN, i32::MIN).unwrap();
    assert_eq!(p.visibility, CursorVisibility::OffScreen);
    assert_eq!((p.clip.x0, p.clip.y0, p.clip.x1, p.clip.y1), (0, 0, 0, 0));
}

#[test]
fn lut_hw_entry_format_and_packing() {
    // OGM-confirmed shapes: 1025 HW entries, 4-entry VSS header, 8 B/entry.
    assert_eq!(HW_LUT_ENTRIES, 1025);
    assert_eq!(LUT_VSS_HEADER_ENTRIES, 4);
    assert_eq!(LUT_HW_SURFACE_ENTRIES, 1029);
    assert_eq!(LUT_ENTRY_BYTES, 8);
    assert_eq!(4 * core::mem::size_of::<u16>(), LUT_ENTRY_BYTES);
    // Surface validation: capacity bound is header + HW entries.
    assert_eq!(validate_lut_hw_surface(1024), Ok(1028));
    assert_eq!(validate_lut_hw_surface(1025), Ok(1029));
    assert_eq!(validate_lut_hw_surface(0), Err(LutError::Empty));
    assert_eq!(validate_lut_hw_surface(1026), Err(LutError::TooLong));
    // WAR conversion exact formula ((v >> 2) & ~7) + 0x6000.
    assert_eq!(unorm16_to_war14(0), 0x6000);
    assert_eq!(unorm16_to_war14(0xFFFF), 0x9FF8);
    assert_eq!(
        unorm16_to_war14(0x8000),
        ((0x8000u16 >> 2) & !7u16) + 0x6000
    );
    assert_eq!(
        unorm16_to_war14(0x1234),
        ((0x1234u16 >> 2) & !7u16) + 0x6000
    );
    // Planar -> HW quad packing with Unused=0.
    let red = [0u16, 21845, 43690, 65535];
    let green = [0u16, 100, 200, 65535];
    let blue = [65535u16, 300, 400, 0];
    let mut out = [9u16; 16];
    assert_eq!(pack_lut_hw_entries(&red, &green, &blue, &mut out), Ok(4));
    assert_eq!(&out[0..4], &[0, 0, 65535, 0]);
    assert_eq!(&out[4..8], &[21845, 100, 300, 0]);
    assert_eq!(&out[12..16], &[65535, 65535, 0, 0]);
    // Mismatched planar lengths and short outputs reject.
    assert_eq!(
        pack_lut_hw_entries(&red, &green[..3], &blue, &mut out),
        Err(LutError::BadChannels)
    );
    assert_eq!(
        pack_lut_hw_entries(&red, &green, &blue, &mut out[..8]),
        Err(LutError::TooLong)
    );
    assert_eq!(
        pack_lut_hw_entries(&[], &[], &[], &mut out),
        Err(LutError::Empty)
    );
}

fn sink_info(pq: bool, sm1: bool, bt2020: bool) -> SinkHdrInfo {
    SinkHdrInfo {
        hdr_static: Some(HdrStaticInfo {
            eotf_pq: pq,
            static_metadata_type1: sm1,
            ..HdrStaticInfo::NONE
        }),
        colorimetry: if bt2020 {
            Some(ColorimetryInfo {
                bt2020_rgb: true,
                ..ColorimetryInfo::NONE
            })
        } else {
            None
        },
    }
}

fn sink_from_decode(result: Result<SinkHdrInfo, HdrStaticError>) -> SinkHdrSupport {
    match result {
        Ok(info) => SinkHdrSupport::from_sink_hdr_info(&info),
        Err(_) => SinkHdrSupport::denied(),
    }
}

#[test]
fn sink_hdr_support_constructor_preserves_static_gate() {
    assert_eq!(
        SinkHdrSupport::from_sink_hdr_info(&SinkHdrInfo::NONE),
        SinkHdrSupport::denied()
    );
    // PQ without Static Metadata Type 1 is not HDR10-static.
    let pq_only = sink_info(true, false, false);
    assert!(!pq_only.supports_hdr10_static());
    assert_eq!(
        SinkHdrSupport::from_sink_hdr_info(&pq_only),
        SinkHdrSupport::denied()
    );
    // PQ + SM1 is the HDR10-static gate fact, with or without BT.2020.
    let pq_sm1 = sink_info(true, true, false);
    assert!(SinkHdrSupport::from_sink_hdr_info(&pq_sm1).hdr_static);
    let pq_sm1_bt2020 = sink_info(true, true, true);
    assert!(pq_sm1_bt2020.supports_hdr10_static());
    assert!(pq_sm1_bt2020.supports_hdr10_output());
    assert!(SinkHdrSupport::from_sink_hdr_info(&pq_sm1_bt2020).hdr_static);
    // SM1 alone cannot claim PQ.
    assert_eq!(
        SinkHdrSupport::from_sink_hdr_info(&sink_info(false, true, true)),
        SinkHdrSupport::denied()
    );
}

#[test]
fn sink_hdr_support_every_decode_error_denies() {
    let errors = [
        HdrStaticError::ShortBuffer { offset: 0 },
        HdrStaticError::Edid(EdidError::BadChecksum { block: 0 }),
        HdrStaticError::BadCta { offset: 0 },
        HdrStaticError::BadChecksum,
        HdrStaticError::BadRevision { revision: 2 },
        HdrStaticError::BadDataBlock { offset: 4 },
        HdrStaticError::BadExtendedTag { offset: 0 },
        HdrStaticError::BadLength { offset: 0, len: 2 },
        HdrStaticError::ReservedBitsSet { offset: 1 },
        HdrStaticError::InconsistentLuminance,
        HdrStaticError::DuplicateBlock { offset: 4 },
    ];
    for err in errors {
        assert_eq!(
            sink_from_decode(Err(err)),
            SinkHdrSupport::denied(),
            "{err:?}"
        );
    }
    // A real malformed EDID decode also fails closed to denied().
    assert_eq!(
        sink_from_decode(decode_edid_hdr_info(&[])),
        SinkHdrSupport::denied()
    );
}

#[test]
fn hdr_metadata_blob_rejected_when_sink_declares_no_hdr() {
    let no_hdr = SinkHdrSupport { hdr_static: false };
    let hdr = SinkHdrSupport { hdr_static: true };
    let blob = [0xdeu8, 0xad, 0xbe, 0xef];
    // Unsupported sink: rejected regardless of blob contents/length.
    assert_eq!(
        validate_hdr_metadata_blob_for_sink(&blob, no_hdr),
        Err(HdrMetadataError::UnsupportedBySink)
    );
    assert_eq!(
        validate_hdr_metadata_blob_for_sink(&[], no_hdr),
        Err(HdrMetadataError::UnsupportedBySink)
    );
    // Supported sink: a present blob passes (contents never parsed);
    // a present-but-empty blob is still malformed.
    assert_eq!(validate_hdr_metadata_blob_for_sink(&blob, hdr), Ok(()));
    assert_eq!(
        validate_hdr_metadata_blob_for_sink(&[], hdr),
        Err(HdrMetadataError::EmptyBlob)
    );
    // Full length × support matrix.
    let full = [0xffu8; 32];
    for len in [0usize, 1, 4, 32] {
        for supported in [false, true] {
            let sink = SinkHdrSupport {
                hdr_static: supported,
            };
            let got = validate_hdr_metadata_blob_for_sink(&full[..len], sink);
            let expected = if !supported {
                Err(HdrMetadataError::UnsupportedBySink)
            } else if len == 0 {
                Err(HdrMetadataError::EmptyBlob)
            } else {
                Ok(())
            };
            assert_eq!(got, expected, "len={len} supported={supported}");
        }
    }
}
