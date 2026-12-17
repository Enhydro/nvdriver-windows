//! Offline `[V]` unit tests for `custom_timing_model`.
//!
//! Hand-built DTD-style vectors and adversarial random/extreme sweeps; no
//! hardware, VM, or register access.

use super::super::dp_link_model::LinkRate;
use super::super::mode_list::MAX_MODES;
use super::*;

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

fn timing_4k60() -> CustomTiming {
    CustomTiming {
        pixel_clock_khz: 594_000,
        hactive: 3840,
        hblank: 560,
        hsync_offset: 176,
        hsync_width: 88,
        hsync_positive: true,
        vactive: 2160,
        vblank: 90,
        vsync_offset: 8,
        vsync_width: 10,
        vsync_positive: true,
        interlaced: false,
    }
}

fn link(rate: LinkRate, lanes: u8, bpp: u32) -> CustomLink {
    CustomLink { rate, lanes, bpp }
}

#[test]
fn valid_1080p60_on_hbr2x1_matches_matrix_oracle() {
    let t = timing_1080p60();
    let g = validate_timing_geometry(&t).unwrap();
    assert_eq!((g.htotal, g.vtotal), (2200, 1125));
    assert_eq!(g.refresh_hz, 60);
    assert_eq!(g.refresh_millihz, 60_000);
    let v = validate_custom_timing(&t, &link(LinkRate::Hbr2, 1, 24)).unwrap();
    assert_eq!(v.required_mbps, 3564);
    assert_eq!(v.available_mbps, 4320);
    assert_eq!(v.mode.width, 1920);
    assert_eq!(v.mode.height, 1080);
    assert_eq!(v.mode.refresh_hz, 60);
    assert_eq!(v.mode.source, ModeSource::Custom);
    assert_eq!(
        (
            v.raster.h_sync_end,
            v.raster.h_blank_end,
            v.raster.h_blank_start
        ),
        (43, 191, 2111)
    );
    assert_eq!((v.raster.total_width, v.raster.total_height), (2200, 1125));
    assert_eq!(v.stream.watermark, 20);
}

#[test]
fn bandwidth_gate_fails_closed_and_names_numbers() {
    let t = timing_4k60();
    assert_eq!(
        validate_custom_timing(&t, &link(LinkRate::Hbr3, 2, 24)),
        Err(CustomTimingError::LinkBandwidthExceeded {
            required_mbps: 14_256,
            available_mbps: 12_960,
        })
    );
    assert!(validate_custom_timing(&t, &link(LinkRate::Hbr2, 4, 24)).is_ok());
    assert!(validate_custom_timing(&t, &link(LinkRate::Hbr3, 4, 24)).is_ok());
    // 10 bpc raises payload; HBR2x4 (17280) still cannot carry 4K60 RGB101010 (17820).
    assert_eq!(
        validate_custom_timing(&t, &link(LinkRate::Hbr2, 4, 30)),
        Err(CustomTimingError::LinkBandwidthExceeded {
            required_mbps: 17_820,
            available_mbps: 17_280,
        })
    );
    assert!(validate_custom_timing(&t, &link(LinkRate::Hbr3, 4, 30)).is_ok());
}

#[test]
fn rejects_interlaced_and_malformed_geometry() {
    let mut t = timing_1080p60();
    t.interlaced = true;
    assert_eq!(
        validate_timing_geometry(&t),
        Err(CustomTimingError::Interlaced)
    );
    assert_eq!(
        validate_custom_timing(&t, &link(LinkRate::Hbr3, 4, 24)),
        Err(CustomTimingError::Interlaced)
    );

    t = timing_1080p60();
    t.hactive = 0;
    assert_eq!(
        validate_timing_geometry(&t),
        Err(CustomTimingError::ZeroActiveArea)
    );
    t = timing_1080p60();
    t.vactive = 0;
    assert_eq!(
        validate_timing_geometry(&t),
        Err(CustomTimingError::ZeroActiveArea)
    );
    t = timing_1080p60();
    t.pixel_clock_khz = 0;
    assert_eq!(
        validate_timing_geometry(&t),
        Err(CustomTimingError::ZeroPixelClock)
    );
    t = timing_1080p60();
    t.hblank = 0;
    assert_eq!(
        validate_timing_geometry(&t),
        Err(CustomTimingError::ZeroBlanking)
    );
    t = timing_1080p60();
    t.vblank = 0;
    assert_eq!(
        validate_timing_geometry(&t),
        Err(CustomTimingError::ZeroBlanking)
    );
    t = timing_1080p60();
    t.hsync_width = 0;
    assert_eq!(
        validate_timing_geometry(&t),
        Err(CustomTimingError::ZeroSyncWidth)
    );
    t = timing_1080p60();
    t.vsync_width = 0;
    assert_eq!(
        validate_timing_geometry(&t),
        Err(CustomTimingError::ZeroSyncWidth)
    );
    t = timing_1080p60();
    t.hsync_offset = 237;
    t.hsync_width = 44;
    assert_eq!(
        validate_timing_geometry(&t),
        Err(CustomTimingError::SyncExceedsBlanking)
    );
    t = timing_1080p60();
    t.vsync_offset = 41;
    t.vsync_width = 5;
    assert_eq!(
        validate_timing_geometry(&t),
        Err(CustomTimingError::SyncExceedsBlanking)
    );
    t = timing_1080p60();
    t.hactive = u32::MAX;
    t.hblank = 1;
    t.hsync_offset = 0;
    t.hsync_width = 1;
    assert_eq!(
        validate_timing_geometry(&t),
        Err(CustomTimingError::TotalOverflow)
    );
    t = timing_1080p60();
    t.hactive = 65_535;
    t.hblank = 1;
    t.hsync_offset = 0;
    t.hsync_width = 1;
    assert_eq!(
        validate_timing_geometry(&t),
        Err(CustomTimingError::RasterTooLarge)
    );
    t = timing_1080p60();
    t.pixel_clock_khz = 1;
    assert_eq!(
        validate_timing_geometry(&t),
        Err(CustomTimingError::RefreshTooLow)
    );
    t = timing_1080p60();
    t.pixel_clock_khz = 4_000_000;
    assert_eq!(
        validate_timing_geometry(&t),
        Err(CustomTimingError::RefreshAboveCeiling)
    );
}

#[test]
fn rejects_invalid_link_parameters() {
    let t = timing_1080p60();
    for lanes in [0u8, 3, 5, 255] {
        assert_eq!(
            validate_custom_timing(&t, &link(LinkRate::Hbr3, lanes, 24)),
            Err(CustomTimingError::InvalidLaneCount)
        );
    }
    for bpp in [0u32, 8, 20, 25, 42, 64] {
        assert_eq!(
            validate_custom_timing(&t, &link(LinkRate::Hbr3, 4, bpp)),
            Err(CustomTimingError::InvalidPixelFormat)
        );
    }
    // Every supported bpp value is structurally accepted when bandwidth permits.
    for bpp in SUPPORTED_BPP {
        assert!(validate_custom_timing(&t, &link(LinkRate::Hbr3, 4, bpp)).is_ok());
    }
}

#[test]
fn mode_list_dedup_preferred_and_cap_are_fail_closed() {
    let t = timing_1080p60();
    let lk = link(LinkRate::Hbr2, 1, 24);
    let mut list = ModeList::new();
    assert_eq!(
        add_custom_timing(&mut list, &t, &lk, false),
        Ok(CustomTimingMerge::Added)
    );
    assert_eq!(list.len(), 1);
    assert_eq!(
        add_custom_timing(&mut list, &t, &lk, true),
        Ok(CustomTimingMerge::Deduplicated)
    );
    assert_eq!(list.len(), 1);
    assert!(list.get(0).unwrap().preferred);

    // Fill to 64 unique modes with narrow-bandwidth progressive timings.
    let mut filled = ModeList::new();
    let tiny_link = link(LinkRate::Rbr, 1, 24);
    let mut w = 640u32;
    while w < 640 + 64 {
        let mut m = timing_1080p60();
        m.hactive = w;
        m.hblank = 160;
        m.hsync_offset = 16;
        m.hsync_width = 32;
        m.vactive = 480;
        m.vblank = 45;
        m.vsync_offset = 4;
        m.vsync_width = 5;
        m.pixel_clock_khz = 25_175;
        assert!(add_custom_timing(&mut filled, &m, &tiny_link, false).is_ok());
        w += 1;
    }
    assert_eq!(filled.len(), MAX_MODES);
    // Duplicate still dedupes at the cap; a new distinct mode is refused.
    let mut dup = timing_1080p60();
    dup.hactive = 640;
    dup.hblank = 160;
    dup.hsync_offset = 16;
    dup.hsync_width = 32;
    dup.vactive = 480;
    dup.vblank = 45;
    dup.vsync_offset = 4;
    dup.vsync_width = 5;
    dup.pixel_clock_khz = 25_175;
    assert_eq!(
        add_custom_timing(&mut filled, &dup, &tiny_link, true),
        Ok(CustomTimingMerge::Deduplicated)
    );
    let mut extra = dup;
    extra.hactive = 800;
    assert_eq!(
        add_custom_timing(&mut filled, &extra, &tiny_link, false),
        Err(CustomTimingError::ModeListFull)
    );
    assert_eq!(filled.len(), MAX_MODES);
    let _ = list;
}

#[test]
fn adversarial_random_and_extreme_inputs_never_panic() {
    let mut state: u64 = 0xC057_0001;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let rates = [LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3];
    let mut i = 0;
    while i < 2_000 {
        let t = CustomTiming {
            pixel_clock_khz: next() as u32,
            hactive: (next() % 8000) as u32,
            hblank: (next() % 1500) as u32,
            hsync_offset: (next() % 500) as u32,
            hsync_width: (next() % 300) as u32,
            hsync_positive: (next() & 1) != 0,
            vactive: (next() % 4500) as u32,
            vblank: (next() % 600) as u32,
            vsync_offset: (next() % 100) as u32,
            vsync_width: (next() % 100) as u32,
            vsync_positive: (next() & 1) != 0,
            interlaced: (next() & 7) == 0,
        };
        let _ = validate_timing_geometry(&t);
        let lk = CustomLink {
            rate: rates[(next() % 4) as usize],
            lanes: (next() % 8) as u8,
            bpp: (next() % 64) as u32,
        };
        let _ = validate_custom_timing(&t, &lk);
        i += 1;
    }
    // Explicit u32::MAX field sweep: no arithmetic wrap/panic.
    for field in 0..12 {
        let mut t = timing_1080p60();
        match field {
            0 => t.pixel_clock_khz = u32::MAX,
            1 => t.hactive = u32::MAX,
            2 => t.hblank = u32::MAX,
            3 => t.hsync_offset = u32::MAX,
            4 => t.hsync_width = u32::MAX,
            5 => t.vactive = u32::MAX,
            6 => t.vblank = u32::MAX,
            7 => t.vsync_offset = u32::MAX,
            8 => t.vsync_width = u32::MAX,
            _ => t.interlaced = true,
        }
        let _ = validate_timing_geometry(&t);
    }
}
