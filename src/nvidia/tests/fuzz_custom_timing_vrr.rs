//! Deterministic adversarial fuzz/differential tests for the pure D1 custom
//! timing validator and D2 sink-declared VRR range parser.
//!
//! **[V]** Offline host-only tests; no VM/hardware execution. They assert
//! panic-free fail-closed behavior on random/mutated bytes and cross-check
//! simple viability invariants against the route/bandwidth oracles already in
//! `dp_link_model` and `mpo_model`.

use nv_win_core::gpu::display::custom_timing_model::{
    add_custom_timing, validate_custom_timing, validate_timing_geometry, CustomLink, CustomTiming,
    CustomTimingError, CustomTimingMerge,
};
use nv_win_core::gpu::display::dp_link_model::{available_mbps, required_mbps, LinkRate};
use nv_win_core::gpu::display::mode_list::ModeList;
use nv_win_core::gpu::display::vrr_range_model::parse_vrr_range;

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
}

#[test]
fn fuzz_custom_timing_validator_never_panics_and_keeps_bandwidth_gate() {
    let mut rng = Lcg(0xA11C_E501);
    let rates = [LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3];
    let mut i = 0u32;
    while i < 4_000 {
        let timing = CustomTiming {
            pixel_clock_khz: (rng.next() % 1_200_000) as u32,
            hactive: (rng.next() % 8_000) as u32,
            hblank: (rng.next() % 1_500) as u32,
            hsync_offset: (rng.next() % 400) as u32,
            hsync_width: (rng.next() % 200) as u32,
            hsync_positive: (rng.next() & 1) != 0,
            vactive: (rng.next() % 4_000) as u32,
            vblank: (rng.next() % 400) as u32,
            vsync_offset: (rng.next() % 80) as u32,
            vsync_width: (rng.next() % 80) as u32,
            vsync_positive: (rng.next() & 1) != 0,
            interlaced: (rng.next() & 15) == 0,
        };
        let link = CustomLink {
            rate: rates[(rng.next() % 4) as usize],
            lanes: (rng.next() % 7) as u8,
            bpp: (rng.next() % 64) as u32,
        };
        if let Ok(g) = validate_timing_geometry(&timing) {
            assert!(g.htotal > timing.hactive && g.vtotal > timing.vactive);
            assert!(g.refresh_hz >= 1);
        }
        match validate_custom_timing(&timing, &link) {
            Ok(v) => {
                assert!(matches!(link.lanes, 1 | 2 | 4));
                assert!(v.required_mbps <= v.available_mbps);
                assert_eq!(
                    v.required_mbps,
                    required_mbps(timing.pixel_clock_khz, link.bpp)
                );
                assert_eq!(v.available_mbps, available_mbps(link.rate, link.lanes));
                assert!(!v.mode.interlaced);
                let mut list = ModeList::new();
                assert_eq!(
                    add_custom_timing(&mut list, &timing, &link, false),
                    Ok(CustomTimingMerge::Added)
                );
                assert_eq!(list.len(), 1);
            }
            Err(e) => {
                if let CustomTimingError::LinkBandwidthExceeded {
                    required_mbps: req,
                    available_mbps: avail,
                } = e
                {
                    assert!(req > avail);
                }
            }
        }
        i += 1;
    }
}

#[test]
fn fuzz_vrr_range_parser_never_panics_and_rejects_bad_ranges() {
    let mut rng = Lcg(0xB22D_F002);
    let mut i = 0u32;
    while i < 2_000 {
        let len = (rng.next() % 512) as usize;
        let mut buf = [0u8; 512];
        let mut k = 0usize;
        while k < len {
            buf[k] = (rng.next() & 0xff) as u8;
            k += 1;
        }
        // Random bytes must never panic. Valid parsed ranges must be well formed
        // and stay within the model policy ceiling.
        if let Ok(Some(r)) = parse_vrr_range(&buf[..len]) {
            assert!(r.min_refresh_hz > 0);
            assert!(r.max_refresh_hz >= r.min_refresh_hz);
            assert!(r.max_refresh_hz <= 540);
            assert!(r.range.validate().is_ok());
        }
        i += 1;
    }

    // Mutating each single byte of a synthetic valid CTA+HF-VSDB EDID never panics
    // and never returns an invalid policy range.
    let mut base = [0u8; 128];
    base[0..8].copy_from_slice(&[0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00]);
    base[18] = 1;
    base[19] = 4;
    base[126] = 1;
    let mut sum: u32 = 0;
    for b in &base[..127] {
        sum = sum.wrapping_add(u32::from(*b));
    }
    base[127] = 0u8.wrapping_sub((sum & 0xff) as u8);
    let mut cta = [0u8; 128];
    cta[0] = 0x02;
    cta[1] = 3;
    cta[2] = 15;
    cta[4] = (3 << 5) | 10;
    cta[5..8].copy_from_slice(&[0xd8, 0x5d, 0xc4]);
    cta[8] = 1;
    cta[9] = 0x40;
    cta[10] = 0x80;
    cta[13] = 48;
    cta[14] = 144;
    sum = 0;
    for b in &cta[..127] {
        sum = sum.wrapping_add(u32::from(*b));
    }
    cta[127] = 0u8.wrapping_sub((sum & 0xff) as u8);
    let mut blob = [0u8; 256];
    blob[..128].copy_from_slice(&base);
    blob[128..].copy_from_slice(&cta);
    let ok = parse_vrr_range(&blob).unwrap().unwrap();
    assert_eq!((ok.min_refresh_hz, ok.max_refresh_hz), (48, 144));
    let mut idx = 0usize;
    while idx < 256 {
        let mut mutated = blob;
        mutated[idx] ^= 0x80;
        if let Ok(Some(r)) = parse_vrr_range(&mutated) {
            assert!(r.min_refresh_hz > 0 && r.max_refresh_hz >= r.min_refresh_hz);
            assert!(r.max_refresh_hz <= 540);
        }
        idx += 1;
    }
}
