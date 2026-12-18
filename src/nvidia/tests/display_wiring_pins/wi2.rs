//! WI-2 RecommendMonitorModes base list and custom store pins (C9).
//! `[A]`/`[V]` offline host pins only.

use super::common::*;
use nv_win_core::gpu::display::custom_timing_model::{
    add_custom_timing, validate_custom_timing, CustomLink, CustomTiming, CustomTimingError,
    CustomTimingMerge,
};
use nv_win_core::gpu::display::dp_link_model::LinkRate;
use nv_win_core::gpu::display::mode_list::{ModeList, ModeSource, MAX_MODES};
use nv_win_core::gpu::display::modeset_matrix_model::{
    collect_edid_supplemental_modes, SupplementalMode, MAX_SUPPLEMENTAL_MODES,
};

fn timing_1080p60() -> CustomTiming {
    CustomTiming {
        pixel_clock_khz: 148_500,
        hactive: 1920,
        hblank: 280,
        hsync_offset: 88,
        hsync_width: 44,
        hsync_positive: true,
        vactive: 1080,
        vblank: 45,
        vsync_offset: 4,
        vsync_width: 5,
        vsync_positive: true,
        interlaced: false,
    }
}

fn hbr2x1_link() -> CustomLink {
    CustomLink {
        rate: LinkRate::Hbr2,
        lanes: 1,
        bpp: 24,
    }
}

#[test]
fn wi2_recommend_offers_feasible_4k_and_1080p_dtds() {
    // Base list path: a 4K60 DTD feasible on HBR2x4 is offered.
    let edid = edid_with_one_dtd(594_000, 3840, 2160, 560, 176, 88, 90, 8, 10);
    let mut out = [SupplementalMode::EMPTY; MAX_SUPPLEMENTAL_MODES];
    let n = collect_edid_supplemental_modes(&edid, 24, &mut out).unwrap();
    assert_eq!(n, 1);
    assert_eq!(out[0].width, 3840);
    assert_eq!(out[0].height, 2160);
    assert_eq!(out[0].h_total, 4400);
    assert_eq!(out[0].v_total, 2250);
    assert!(out[0].preferred);

    // 1080p60 DTD offered; custom validated timing merge semantics.
    let d1080 = edid_with_one_dtd(148_500, 1920, 1080, 280, 88, 44, 45, 4, 5);
    let mut out1 = [SupplementalMode::EMPTY; MAX_SUPPLEMENTAL_MODES];
    assert_eq!(
        collect_edid_supplemental_modes(&d1080, 24, &mut out1).unwrap(),
        1
    );
    assert_eq!((out1[0].width, out1[0].height), (1920, 1080));
    assert_eq!((out1[0].h_total, out1[0].v_total), (2200, 1125));
    assert_eq!(out1[0].refresh_hz, 60);
}

#[test]
fn wi2_recommend_refuses_uncompressed_over_bandwidth_dtd() {
    // A DTD whose uncompressed bandwidth exceeds even HBR3x4 (max DTD pclk
    // at 48 bpp: 31456 > 25920 Mbps) is not offered: the base matrix column
    // gates it and the advisory DSC column never offers by itself.
    let d8k = edid_with_one_dtd(655_350, 10240, 4320, 1600, 400, 200, 400, 40, 40);
    let mut out8 = [SupplementalMode::EMPTY; MAX_SUPPLEMENTAL_MODES];
    assert_eq!(
        collect_edid_supplemental_modes(&d8k, 48, &mut out8).unwrap(),
        0
    );
}

#[test]
fn wi2_custom_timing_validate_and_merge() {
    let timing = timing_1080p60();
    let link = hbr2x1_link();
    // Landed model is the oracle; kernel entry calls these exact functions.
    let validated = validate_custom_timing(&timing, &link).unwrap();
    assert_eq!(validated.mode.source, ModeSource::Custom);
    assert_eq!(validated.geometry.htotal, 2200);
    assert_eq!(validated.geometry.vtotal, 1125);
    let mut list = ModeList::new();
    assert_eq!(
        add_custom_timing(&mut list, &timing, &link, true),
        Ok(CustomTimingMerge::Added)
    );
    assert_eq!(
        add_custom_timing(&mut list, &timing, &link, false),
        Ok(CustomTimingMerge::Deduplicated)
    );
    assert_eq!(list.len(), 1);
}

#[test]
fn wi2_custom_timing_geometry_and_pixel_format_errors() {
    let timing = timing_1080p60();
    let link = hbr2x1_link();
    assert_eq!(
        validate_custom_timing(
            &CustomTiming {
                interlaced: true,
                ..timing
            },
            &link
        ),
        Err(CustomTimingError::Interlaced)
    );
    assert_eq!(
        validate_custom_timing(
            &CustomTiming {
                hactive: 0,
                ..timing
            },
            &link
        ),
        Err(CustomTimingError::ZeroActiveArea)
    );
    assert_eq!(
        validate_custom_timing(
            &CustomTiming {
                pixel_clock_khz: 0,
                ..timing
            },
            &link
        ),
        Err(CustomTimingError::ZeroPixelClock)
    );
    assert_eq!(
        validate_custom_timing(&timing, &CustomLink { lanes: 3, ..link }),
        Err(CustomTimingError::InvalidLaneCount)
    );
    assert_eq!(
        validate_custom_timing(&timing, &CustomLink { bpp: 16, ..link }),
        Err(CustomTimingError::InvalidPixelFormat)
    );
}

#[test]
fn wi2_custom_timing_bandwidth_and_ceiling_limits() {
    let timing = timing_1080p60();
    let link = hbr2x1_link();
    assert!(matches!(
        validate_custom_timing(
            &CustomTiming {
                pixel_clock_khz: 200_000,
                ..timing
            },
            &link
        ),
        Err(CustomTimingError::LinkBandwidthExceeded { .. })
    ));
    assert_eq!(
        validate_custom_timing(
            &CustomTiming {
                pixel_clock_khz: 3_000_000,
                ..timing
            },
            &link
        ),
        Err(CustomTimingError::RefreshAboveCeiling)
    );
}

#[test]
fn wi2_custom_timing_full_mode_list_refuses() {
    let timing = timing_1080p60();
    let link = hbr2x1_link();
    let mut full = ModeList::new();
    while full.len() < MAX_MODES {
        assert!(full.push(nv_win_core::gpu::display::mode_list::Mode {
            width: 640 + full.len() as u32,
            height: 480,
            refresh_hz: 60,
            pixel_clock_khz: 25_175,
            hsync_positive: true,
            vsync_positive: true,
            interlaced: false,
            preferred: false,
            source: ModeSource::Custom,
        }));
    }
    assert_eq!(
        add_custom_timing(&mut full, &timing, &link, false),
        Err(CustomTimingError::ModeListFull)
    );
}

#[test]
fn wi2_recommend_seat_source_pins() {
    // Seat source pins: recommendation uses retained EDID, matrix base
    // feasibility (never DSC-only), custom validation entry, and callbacks
    // outside the state_lock; synthetic fallback preserved byte-for-byte.
    let vidpn = normalized_code(crate::source_pins::source(
        "kernel-wddm/src/dxgk/kmdod/vidpn.rs",
    ));
    let state = normalized_code(display_state_rs());
    assert!(vidpn.contains("retained_descriptor_source()"));
    assert!(vidpn.contains("collect_edid_supplemental_modes(&edid_snapshot[..extent],24,out)"));
    assert!(vidpn.contains("recommend_synthetic_mode(h_set,create,add)"));
    assert!(vidpn.contains("add_supplemental_modes(h_set,create,add,&out[..len])"));
    assert!(!vidpn.contains("feasibility_matrix_with_dsc"));
    assert!(!vidpn.contains("DscVerdict"));
    assert!(!vidpn.contains("gsp_edid_preferred_mode"));
    // Synthetic fallback still writes the original fixed signal + preferred.
    let vidpn_raw = crate::source_pins::source("kernel-wddm/src/dxgk/kmdod/vidpn.rs");
    let synth = normalized_code(handler_body(vidpn_raw, "fn recommend_synthetic_mode("));
    assert!(synth.contains("fill_signal(m.add(8))"));
    assert!(synth.contains("w32(m,0,0)"));
    assert!(synth.contains("w32(m,0x58,1)"));
    // Custom ingestion calls the landed validator/merge entry points.
    assert!(state.contains("add_custom_timing(&mutself.custom_modes,timing,link,preferred)"));
    assert!(state.contains("validate_custom_timing(timing,link)"));
    // dxgk wrapper delegates directly (no old zero-supplement early return).
    let wrapper = normalized_code(handler_body(
        dxgk_rs(),
        "fn dxgk_ddi_recommend_monitor_modes(",
    ));
    assert!(wrapper.contains("kmdod::vidpn::recommend_monitor_modes(miniport_device_context,args)"));
    assert!(!wrapper.contains("gsp_edid_preferred_mode"));
}
