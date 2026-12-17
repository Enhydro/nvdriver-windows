//! Tests for `advanced_color_model` (`[A]` deny-matrix and public enum
//! value pins; `[V]` offline only, no VM/HW).

use super::*;
use crate::gpu::display::hdr_static_model::{ColorimetryInfo, HdrStaticInfo, SinkHdrInfo};

fn pq_sink(pq: bool, sm1: bool, bt2020: bool, hlg: bool) -> SinkHdrInfo {
    let hdr = HdrStaticInfo {
        eotf_traditional_sdr: true,
        eotf_traditional_hdr: false,
        eotf_pq: pq,
        eotf_hlg: hlg,
        static_metadata_type1: sm1,
        desired_content_max_luminance: Some(0x65),
        desired_content_max_frame_average_luminance: Some(0x50),
        desired_content_min_luminance: Some(0x20),
    };
    let mut c = ColorimetryInfo::NONE;
    c.bt2020_rgb = bt2020;
    SinkHdrInfo {
        hdr_static: Some(hdr),
        colorimetry: Some(c),
    }
}

fn hdr_input(sink: SinkHdrInfo, bits: BitsPerColor, siting: ChromaSiting) -> AdvancedColorInput {
    AdvancedColorInput {
        sink,
        primaries: Primaries::Bt2020,
        eotf: Eotf::Pq,
        range: NominalRange::Studio,
        siting,
        bits_per_color: bits,
    }
}

fn has_hdr_spaces(d: &AdvancedColorDecision) -> bool {
    d.supported_dxgi_spaces
        .contains(DxgiColorSpace::RgbFullG2084NoneP2020)
        || d.supported_dxgi_spaces
            .contains(DxgiColorSpace::RgbStudioG2084NoneP2020)
        || d.supported_dxgi_spaces
            .contains(DxgiColorSpace::YcbcrStudioG2084LeftP2020)
        || d.supported_dxgi_spaces
            .contains(DxgiColorSpace::YcbcrStudioG2084TopLeftP2020)
}

#[test]
fn pins_public_enum_values() {
    // [D] Microsoft Learn enum values fetched 2026-12-16.
    assert_eq!(DxgiColorSpace::RgbFullG22NoneP709 as u32, 0);
    assert_eq!(DxgiColorSpace::RgbStudioG22NoneP709 as u32, 2);
    assert_eq!(DxgiColorSpace::YcbcrStudioG22LeftP709 as u32, 8);
    assert_eq!(DxgiColorSpace::YcbcrFullG22LeftP709 as u32, 9);
    assert_eq!(DxgiColorSpace::RgbFullG2084NoneP2020 as u32, 12);
    assert_eq!(DxgiColorSpace::YcbcrStudioG2084LeftP2020 as u32, 13);
    assert_eq!(DxgiColorSpace::RgbStudioG2084NoneP2020 as u32, 14);
    assert_eq!(DxgiColorSpace::YcbcrStudioG2084TopLeftP2020 as u32, 16);
    assert_eq!(DxgiColorSpace::YcbcrStudioGHLGTopLeftP2020 as u32, 18);
    assert_eq!(DxgiColorSpace::YcbcrFullGHLGTopLeftP2020 as u32, 19);
    assert_eq!(DXGI_COLOR_SPACE_RESERVED_CODE, 4);
    assert_eq!(DXGI_COLOR_SPACE_YCBCR_STUDIO_GHLG_TOPLEFT_P2020_CODE, 18);
    assert_eq!(DXGI_COLOR_SPACE_YCBCR_FULL_GHLG_TOPLEFT_P2020_CODE, 19);
    assert_eq!(MfVideoPrimaries::Bt709.code(), 2);
    assert_eq!(MfVideoPrimaries::Smpte170M.code(), 5);
    assert_eq!(MfVideoPrimaries::Bt2020.code(), 9);
    assert_eq!(MfVideoTransferFunction::Bt709.code(), 5);
    assert_eq!(MfVideoTransferFunction::Smpte2084.code(), 15);
    assert_eq!(MfVideoTransferFunction::Hlg.code(), 16);
    assert_eq!(MfVideoTransferMatrix::Bt709.code(), 1);
    assert_eq!(MfVideoTransferMatrix::Bt601.code(), 2);
    assert_eq!(MfVideoTransferMatrix::Bt2020_10.code(), 4);
    assert_eq!(MfVideoTransferMatrix::Bt2020_12.code(), 5);
    assert_eq!(MfNominalRange::Full.code(), 1);
    assert_eq!(MfNominalRange::Studio.code(), 2);
    assert_eq!(
        MfVideoSubtype::P010.guid_bytes(),
        [
            0x50, 0x30, 0x31, 0x30, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38,
            0x9b, 0x71,
        ]
    );
    assert_eq!(
        MfVideoSubtype::Nv12.guid_bytes(),
        [
            0x4e, 0x56, 0x31, 0x32, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38,
            0x9b, 0x71,
        ]
    );
}

#[test]
fn hdr10_requires_sink_pq_sm1_bt2020_and_10bpc() {
    let good_sink = pq_sink(true, true, true, false);
    // 10bpc Studio Left -> HDR10 RGB full/studio + YCbCr G2084 LEFT (13).
    let d = decide_advanced_color(hdr_input(
        good_sink,
        BitsPerColor::Bpc10,
        ChromaSiting::Left,
    ));
    assert!(d.hdr_allowed);
    assert!(d
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::RgbFullG2084NoneP2020));
    assert!(d
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::RgbStudioG2084NoneP2020));
    assert!(d
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::YcbcrStudioG2084LeftP2020));
    assert!(!d
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::YcbcrStudioG2084TopLeftP2020));
    // SDR fallback remains present.
    assert!(d
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::RgbFullG22NoneP709));
    // Public MF HDR10 mapping.
    assert_eq!(d.mf_primaries, 9);
    assert_eq!(d.mf_transfer, 15);
    assert_eq!(d.mf_matrix, 4);
    assert_eq!(d.mf_nominal_range, 2);
    assert_eq!(d.mf_chroma_siting, MF_VIDEO_CHROMA_SITING_LEFT);
    assert_eq!(d.subtype, Some(MfVideoSubtype::P010));

    // 12bpc Studio TopLeft -> HDR10 RGB + YCbCr TOPLEFT (16).
    let d12 = decide_advanced_color(hdr_input(
        good_sink,
        BitsPerColor::Bpc12,
        ChromaSiting::TopLeft,
    ));
    assert!(d12.hdr_allowed);
    assert!(d12
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::YcbcrStudioG2084TopLeftP2020));
    assert!(!d12
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::YcbcrStudioG2084LeftP2020));
    assert_eq!(d12.mf_matrix, 5);
    assert_eq!(d12.mf_chroma_siting, MF_VIDEO_CHROMA_SITING_TOPLEFT);
    // No verified 12-bpc MF subtype: fail closed.
    assert_eq!(d12.subtype, None);
}

#[test]
fn deny_matrix_never_claims_hdr_without_all_intersection_terms() {
    let good_sink = pq_sink(true, true, true, false);
    let deny_sinks = [
        SinkHdrInfo::NONE,
        pq_sink(false, true, true, false), // no PQ
        pq_sink(true, false, true, false), // no SM1
        pq_sink(true, true, false, false), // no BT2020 colorimetry
        pq_sink(false, false, true, true), // HLG only
        SinkHdrInfo {
            hdr_static: good_sink.hdr_static,
            colorimetry: None,
        },
        SinkHdrInfo {
            hdr_static: good_sink.hdr_static,
            colorimetry: Some(ColorimetryInfo::NONE),
        },
    ];

    for sink in deny_sinks {
        for bits in [BitsPerColor::Bpc8, BitsPerColor::Bpc10, BitsPerColor::Bpc12] {
            for siting in [
                ChromaSiting::None,
                ChromaSiting::Left,
                ChromaSiting::TopLeft,
            ] {
                let d = decide_advanced_color(hdr_input(sink, bits, siting));
                assert!(!d.hdr_allowed);
                assert!(!has_hdr_spaces(&d));
                assert!(!d.supported_dxgi_spaces.contains(DxgiColorSpace::Reserved));
                assert!(!d
                    .supported_dxgi_spaces
                    .contains(DxgiColorSpace::YcbcrStudioGHLGTopLeftP2020));
                assert!(!d
                    .supported_dxgi_spaces
                    .contains(DxgiColorSpace::YcbcrFullGHLGTopLeftP2020));
            }
        }
    }

    // PQ sink + 8bpc mode => no G2084 spaces even with everything else.
    let d8 = decide_advanced_color(hdr_input(
        good_sink,
        BitsPerColor::Bpc8,
        ChromaSiting::TopLeft,
    ));
    assert!(!d8.hdr_allowed);
    assert!(!has_hdr_spaces(&d8));
    assert!(d8
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::RgbFullG22NoneP709));
    assert_eq!(d8.mf_matrix, 4);
    assert_eq!(d8.subtype, Some(MfVideoSubtype::Nv12));

    // SDR sink => only SDR G22/P709-family spaces.
    for primaries in [Primaries::Bt601, Primaries::Bt709, Primaries::Bt2020] {
        for eotf in [Eotf::Gamma22, Eotf::Pq, Eotf::Hlg] {
            for range in [NominalRange::Full, NominalRange::Studio] {
                for siting in [
                    ChromaSiting::None,
                    ChromaSiting::Left,
                    ChromaSiting::TopLeft,
                ] {
                    let input = AdvancedColorInput {
                        sink: SinkHdrInfo::NONE,
                        primaries,
                        eotf,
                        range,
                        siting,
                        bits_per_color: BitsPerColor::Bpc10,
                    };
                    let d = decide_advanced_color(input);
                    assert!(!d.hdr_allowed);
                    let bits = d.supported_dxgi_spaces.bits();
                    // Only {0,2} plus {8,9} (P709 G22 family) may appear.
                    let allowed = (1u32 << 0) | (1u32 << 2) | (1u32 << 8) | (1u32 << 9);
                    assert_eq!(bits & !allowed, 0, "bits {bits:#x} not SDR P709 family");
                }
            }
        }
    }

    // HDR sink but model colorimetry is SDR/709 or HLG => no HDR spaces.
    let mut input = hdr_input(good_sink, BitsPerColor::Bpc10, ChromaSiting::Left);
    input.primaries = Primaries::Bt709;
    let d = decide_advanced_color(input);
    assert!(!d.hdr_allowed && !has_hdr_spaces(&d));
    input = hdr_input(good_sink, BitsPerColor::Bpc10, ChromaSiting::Left);
    input.eotf = Eotf::Gamma22;
    let d = decide_advanced_color(input);
    assert!(!d.hdr_allowed && !has_hdr_spaces(&d));
    input = hdr_input(good_sink, BitsPerColor::Bpc10, ChromaSiting::Left);
    input.eotf = Eotf::Hlg;
    let d = decide_advanced_color(input);
    assert!(!d.hdr_allowed && !has_hdr_spaces(&d));
    assert_eq!(d.mf_transfer, 16);

    // Siting controls the YCbCr HDR space: None yields neither 13 nor 16.
    let dn = decide_advanced_color(hdr_input(
        good_sink,
        BitsPerColor::Bpc10,
        ChromaSiting::None,
    ));
    assert!(dn.hdr_allowed);
    assert!(!dn
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::YcbcrStudioG2084LeftP2020));
    assert!(!dn
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::YcbcrStudioG2084TopLeftP2020));
}

#[test]
fn mf_mapping_covers_sdr_601_709_and_ranges() {
    // SDR 8bpc full-range 601 left.
    let d = decide_advanced_color(AdvancedColorInput {
        sink: SinkHdrInfo::NONE,
        primaries: Primaries::Bt601,
        eotf: Eotf::Gamma22,
        range: NominalRange::Full,
        siting: ChromaSiting::Left,
        bits_per_color: BitsPerColor::Bpc8,
    });
    assert!(!d.hdr_allowed);
    assert_eq!(d.mf_primaries, 5);
    assert_eq!(d.mf_transfer, 5);
    assert_eq!(d.mf_matrix, 2);
    assert_eq!(d.mf_nominal_range, 1);
    assert_eq!(d.mf_chroma_siting, MF_VIDEO_CHROMA_SITING_LEFT);
    assert_eq!(d.subtype, Some(MfVideoSubtype::Nv12));
    assert!(d
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::YcbcrFullG22LeftP709));
    assert!(!d
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::YcbcrStudioG22LeftP709));
    assert!(!d.supported_dxgi_spaces.is_empty());

    // SDR 8bpc studio 709 none.
    let d = decide_advanced_color(AdvancedColorInput {
        sink: SinkHdrInfo::NONE,
        primaries: Primaries::Bt709,
        eotf: Eotf::Gamma22,
        range: NominalRange::Studio,
        siting: ChromaSiting::None,
        bits_per_color: BitsPerColor::Bpc8,
    });
    assert_eq!(d.mf_primaries, 2);
    assert_eq!(d.mf_transfer, 5);
    assert_eq!(d.mf_matrix, 1);
    assert_eq!(d.mf_nominal_range, 2);
    assert_eq!(d.mf_chroma_siting, MF_VIDEO_CHROMA_SITING_UNKNOWN);
    assert!(!d
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::YcbcrFullG22LeftP709));
    assert!(!d
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::YcbcrStudioG22LeftP709));
    // HLG DXGI spaces are never produced.
    assert!(!d
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::YcbcrStudioGHLGTopLeftP2020));
    assert!(!d
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::YcbcrFullGHLGTopLeftP2020));
    assert!(!d.supported_dxgi_spaces.contains(DxgiColorSpace::Reserved));
    assert!(!d.supported_dxgi_spaces.contains(DxgiColorSpace::Custom));
}

#[test]
fn space_set_bits_and_contains_bounds() {
    let empty = DxgiColorSpaceSet::EMPTY;
    assert!(empty.is_empty());
    assert_eq!(empty.bits(), 0);
    assert!(!empty.contains(DxgiColorSpace::Custom));
    assert!(!empty.contains(DxgiColorSpace::RgbFullG22NoneP709));
    let d = decide_advanced_color(hdr_input(
        pq_sink(true, true, true, false),
        BitsPerColor::Bpc10,
        ChromaSiting::Left,
    ));
    assert_ne!(d.supported_dxgi_spaces.bits(), 0);
    assert!(!d.supported_dxgi_spaces.is_empty());
    let set = d.supported_dxgi_spaces;
    assert!(set.contains(DxgiColorSpace::RgbFullG2084NoneP2020));
    assert!(!set.contains(DxgiColorSpace::Reserved));
    assert!(!set.contains(DxgiColorSpace::Custom));
    // [V] deterministic replay.
    assert_eq!(
        d,
        decide_advanced_color(hdr_input(
            pq_sink(true, true, true, false),
            BitsPerColor::Bpc10,
            ChromaSiting::Left,
        ))
    );
}

const ALL_DXGI_SPACES: [DxgiColorSpace; 26] = [
    DxgiColorSpace::RgbFullG22NoneP709,
    DxgiColorSpace::RgbFullG10NoneP709,
    DxgiColorSpace::RgbStudioG22NoneP709,
    DxgiColorSpace::RgbStudioG22NoneP2020,
    DxgiColorSpace::Reserved,
    DxgiColorSpace::YcbcrFullG22NoneP709X601,
    DxgiColorSpace::YcbcrStudioG22LeftP601,
    DxgiColorSpace::YcbcrFullG22LeftP601,
    DxgiColorSpace::YcbcrStudioG22LeftP709,
    DxgiColorSpace::YcbcrFullG22LeftP709,
    DxgiColorSpace::YcbcrStudioG22LeftP2020,
    DxgiColorSpace::YcbcrFullG22LeftP2020,
    DxgiColorSpace::RgbFullG2084NoneP2020,
    DxgiColorSpace::YcbcrStudioG2084LeftP2020,
    DxgiColorSpace::RgbStudioG2084NoneP2020,
    DxgiColorSpace::YcbcrStudioG22TopLeftP2020,
    DxgiColorSpace::YcbcrStudioG2084TopLeftP2020,
    DxgiColorSpace::RgbFullG22NoneP2020,
    DxgiColorSpace::YcbcrStudioGHLGTopLeftP2020,
    DxgiColorSpace::YcbcrFullGHLGTopLeftP2020,
    DxgiColorSpace::RgbStudioG24NoneP709,
    DxgiColorSpace::RgbStudioG24NoneP2020,
    DxgiColorSpace::YcbcrStudioG24LeftP709,
    DxgiColorSpace::YcbcrStudioG24LeftP2020,
    DxgiColorSpace::YcbcrStudioG24TopLeftP2020,
    DxgiColorSpace::Custom,
];

#[test]
fn pins_every_public_dxgi_color_space_enum_value() {
    // [D] Microsoft Learn DXGI_COLOR_SPACE_TYPE / dxgicommon.h
    // (fetched 2026-12-16): complete non-custom numeric table 0..24 and CUSTOM.
    for (space, code) in [
        (DxgiColorSpace::RgbFullG22NoneP709, 0u32),
        (DxgiColorSpace::RgbFullG10NoneP709, 1),
        (DxgiColorSpace::RgbStudioG22NoneP709, 2),
        (DxgiColorSpace::RgbStudioG22NoneP2020, 3),
        (DxgiColorSpace::Reserved, 4),
        (DxgiColorSpace::YcbcrFullG22NoneP709X601, 5),
        (DxgiColorSpace::YcbcrStudioG22LeftP601, 6),
        (DxgiColorSpace::YcbcrFullG22LeftP601, 7),
        (DxgiColorSpace::YcbcrStudioG22LeftP709, 8),
        (DxgiColorSpace::YcbcrFullG22LeftP709, 9),
        (DxgiColorSpace::YcbcrStudioG22LeftP2020, 10),
        (DxgiColorSpace::YcbcrFullG22LeftP2020, 11),
        (DxgiColorSpace::RgbFullG2084NoneP2020, 12),
        (DxgiColorSpace::YcbcrStudioG2084LeftP2020, 13),
        (DxgiColorSpace::RgbStudioG2084NoneP2020, 14),
        (DxgiColorSpace::YcbcrStudioG22TopLeftP2020, 15),
        (DxgiColorSpace::YcbcrStudioG2084TopLeftP2020, 16),
        (DxgiColorSpace::RgbFullG22NoneP2020, 17),
        (DxgiColorSpace::YcbcrStudioGHLGTopLeftP2020, 18),
        (DxgiColorSpace::YcbcrFullGHLGTopLeftP2020, 19),
        (DxgiColorSpace::RgbStudioG24NoneP709, 20),
        (DxgiColorSpace::RgbStudioG24NoneP2020, 21),
        (DxgiColorSpace::YcbcrStudioG24LeftP709, 22),
        (DxgiColorSpace::YcbcrStudioG24LeftP2020, 23),
        (DxgiColorSpace::YcbcrStudioG24TopLeftP2020, 24),
        (DxgiColorSpace::Custom, 0xffff_ffff),
    ] {
        assert_eq!(space as u32, code);
    }
}

fn sink_combo(
    hdr_present: bool,
    pq: bool,
    sm1: bool,
    colorimetry_present: bool,
    bt2020_rgb: bool,
    bt2020_ycc: bool,
    bt2020_cycc: bool,
) -> SinkHdrInfo {
    let mut hdr = HdrStaticInfo {
        eotf_traditional_sdr: true,
        eotf_traditional_hdr: false,
        eotf_pq: pq,
        eotf_hlg: false,
        static_metadata_type1: sm1,
        desired_content_max_luminance: Some(0x65),
        desired_content_max_frame_average_luminance: Some(0x50),
        desired_content_min_luminance: Some(0x20),
    };
    if !hdr_present {
        hdr = HdrStaticInfo::NONE;
    }
    let mut colorimetry = ColorimetryInfo::NONE;
    colorimetry.bt2020_rgb = bt2020_rgb;
    colorimetry.bt2020_ycc = bt2020_ycc;
    colorimetry.bt2020_cycc = bt2020_cycc;
    SinkHdrInfo {
        hdr_static: if hdr_present { Some(hdr) } else { None },
        colorimetry: if colorimetry_present {
            Some(colorimetry)
        } else {
            None
        },
    }
}

fn expected_mask(input: &AdvancedColorInput) -> (bool, u32) {
    // [D] Independent oracle from the Microsoft Learn DXGI table and the
    // model's documented deny rules: HDR10 requires model PQ/BT.2020/10-or-12
    // bpc AND sink PQ+SM1 AND sink BT.2020; baseline is {0,2}; Left adds one
    // YCbCr G22/P709 code (8 studio / 9 full); HDR adds 12/14 and siting
    // dependent 13/16. RESERVED(4), HLG(18,19), CUSTOM never appear.
    let hdr = input.eotf == Eotf::Pq
        && input.primaries == Primaries::Bt2020
        && matches!(
            input.bits_per_color,
            BitsPerColor::Bpc10 | BitsPerColor::Bpc12
        )
        && input.sink.supports_hdr10_static()
        && input.sink.supports_bt2020();
    let mut mask = (1u32 << 0) | (1u32 << 2);
    if input.siting == ChromaSiting::Left {
        match input.range {
            NominalRange::Full => mask |= 1u32 << 9,
            NominalRange::Studio => mask |= 1u32 << 8,
        }
    }
    if hdr {
        mask |= (1u32 << 12) | (1u32 << 14);
        match input.siting {
            ChromaSiting::Left => mask |= 1u32 << 13,
            ChromaSiting::TopLeft => mask |= 1u32 << 16,
            ChromaSiting::None => {}
        }
    }
    (hdr, mask)
}

#[test]
fn exhaustive_decision_matches_dxgi_and_mf_contract() {
    // [D] Microsoft Learn DXGI_COLOR_SPACE_TYPE + MF enum pages
    // (mfobjects.h / mfapi.h, fetched 2026-12-16) + the model's documented
    // honesty rules. Exhaustive over sink facts x model colorimetry x bpc.
    let primaries = [Primaries::Bt601, Primaries::Bt709, Primaries::Bt2020];
    let eotfs = [Eotf::Gamma22, Eotf::Pq, Eotf::Hlg];
    let ranges = [NominalRange::Full, NominalRange::Studio];
    let sitings = [
        ChromaSiting::None,
        ChromaSiting::Left,
        ChromaSiting::TopLeft,
    ];
    let bpcs = [BitsPerColor::Bpc8, BitsPerColor::Bpc10, BitsPerColor::Bpc12];

    for hdr_present in [false, true] {
        for pq in [false, true] {
            for sm1 in [false, true] {
                for color_present in [false, true] {
                    for bt_rgb in [false, true] {
                        for bt_ycc in [false, true] {
                            for bt_cycc in [false, true] {
                                let sink = sink_combo(
                                    hdr_present,
                                    pq,
                                    sm1,
                                    color_present,
                                    bt_rgb,
                                    bt_ycc,
                                    bt_cycc,
                                );
                                for primaries in primaries {
                                    for eotf in eotfs {
                                        for range in ranges {
                                            for siting in sitings {
                                                for bits in bpcs {
                                                    let input = AdvancedColorInput {
                                                        sink,
                                                        primaries,
                                                        eotf,
                                                        range,
                                                        siting,
                                                        bits_per_color: bits,
                                                    };
                                                    let d = decide_advanced_color(input);
                                                    let (hdr, mask) = expected_mask(&input);
                                                    assert_eq!(d.hdr_allowed, hdr);
                                                    assert_eq!(
                                                        d.supported_dxgi_spaces.bits(),
                                                        mask
                                                    );
                                                    assert!(!d.supported_dxgi_spaces.is_empty());
                                                    for &space in &ALL_DXGI_SPACES {
                                                        let code = space as u32;
                                                        let want = if code < 32 {
                                                            (mask & (1u32 << code)) != 0
                                                        } else {
                                                            false
                                                        };
                                                        assert_eq!(
                                                            d.supported_dxgi_spaces.contains(space),
                                                            want,
                                                            "space {code}"
                                                        );
                                                    }
                                                    let mf_primaries = match primaries {
                                                        Primaries::Bt601 => 5,
                                                        Primaries::Bt709 => 2,
                                                        Primaries::Bt2020 => 9,
                                                    };
                                                    let mf_transfer = match eotf {
                                                        Eotf::Gamma22 => 5,
                                                        Eotf::Pq => 15,
                                                        Eotf::Hlg => 16,
                                                    };
                                                    let mf_matrix = match primaries {
                                                        Primaries::Bt601 => 2,
                                                        Primaries::Bt709 => 1,
                                                        Primaries::Bt2020 => {
                                                            if bits == BitsPerColor::Bpc12 {
                                                                5
                                                            } else {
                                                                4
                                                            }
                                                        }
                                                    };
                                                    let mf_range = match range {
                                                        NominalRange::Full => 1,
                                                        NominalRange::Studio => 2,
                                                    };
                                                    let mf_siting = match siting {
                                                        ChromaSiting::None => 0,
                                                        ChromaSiting::Left => 5,
                                                        ChromaSiting::TopLeft => 7,
                                                    };
                                                    assert_eq!(d.mf_primaries, mf_primaries);
                                                    assert_eq!(d.mf_transfer, mf_transfer);
                                                    assert_eq!(d.mf_matrix, mf_matrix);
                                                    assert_eq!(d.mf_nominal_range, mf_range);
                                                    assert_eq!(d.mf_chroma_siting, mf_siting);
                                                    let expected_subtype = match bits {
                                                        BitsPerColor::Bpc8 => {
                                                            Some(MfVideoSubtype::Nv12)
                                                        }
                                                        BitsPerColor::Bpc10 => {
                                                            Some(MfVideoSubtype::P010)
                                                        }
                                                        BitsPerColor::Bpc12 => None,
                                                    };
                                                    assert_eq!(d.subtype, expected_subtype);
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn space_set_never_contains_out_of_range_bits() {
    // [D] Codes >= 32 (including CUSTOM 0xffff_ffff) cannot be represented
    // by the 32-bit set; contains() must fail closed. [V] Pin every enum.
    let empty = DxgiColorSpaceSet::EMPTY;
    for &space in &ALL_DXGI_SPACES {
        assert!(
            !empty.contains(space),
            "empty set contains {:#x}",
            space as u32
        );
    }
    let hdr = decide_advanced_color(hdr_input(
        pq_sink(true, true, true, false),
        BitsPerColor::Bpc12,
        ChromaSiting::TopLeft,
    ));
    assert!(hdr.hdr_allowed);
    assert!(hdr
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::RgbFullG2084NoneP2020));
    assert!(hdr
        .supported_dxgi_spaces
        .contains(DxgiColorSpace::YcbcrStudioG2084TopLeftP2020));
    assert!(!hdr.supported_dxgi_spaces.contains(DxgiColorSpace::Reserved));
    assert!(!hdr.supported_dxgi_spaces.contains(DxgiColorSpace::Custom));
    assert_eq!(hdr.subtype, None);
}
