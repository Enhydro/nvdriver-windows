//! Tests for `dsc_model` (`[A]` spec-derived vectors, `[V]` offline only).
use super::*;

fn full_caps() -> DscCaps {
    DscCaps {
        supported: true,
        format_mask: 0x1,
        line_buf_kb: 64,
        rate_buf_kb: 32,
        bpp_precision: 8,
        max_slices: 4,
        line_buf_depth: 10,
    }
}

fn mode_4k60() -> DscMode {
    DscMode {
        width: 3840,
        pixel_clock_khz: 594_000,
        uncompressed_bpp: 24,
    }
}

fn link(rate: LinkRate, lanes: u8) -> DscLink {
    DscLink {
        rate,
        lanes,
        fec_supported: true,
    }
}

#[test]
fn uncompressed_fits_regression_never_uses_dsc() {
    // [A] 1080p60 24bpp needs 3564 Mbps and fits HBR2x1 (4320).
    let m1080 = DscMode {
        width: 1920,
        pixel_clock_khz: 148_500,
        uncompressed_bpp: 24,
    };
    assert_eq!(
        plan_dsc(&m1080, &link(LinkRate::Hbr2, 1), &zero_caps(), 0x1),
        DscVerdict::UncompressedFits {
            required_mbps: 3564,
            available_mbps: 4320
        }
    );
    // [A] 4K60 needs 14256 Mbps and fits HBR2x4 (17280) / HBR3x4 (25920).
    let m4k = mode_4k60();
    assert_eq!(
        plan_dsc(&m4k, &link(LinkRate::Hbr2, 4), &zero_caps(), 0x1),
        DscVerdict::UncompressedFits {
            required_mbps: 14_256,
            available_mbps: 17_280
        }
    );
    assert!(matches!(
        plan_dsc(&m4k, &link(LinkRate::Hbr3, 4), &zero_caps(), 0x1),
        DscVerdict::UncompressedFits { .. }
    ));
    // Uncompressed fits also does not require FEC or caps.
    let no_fec = DscLink {
        rate: LinkRate::Hbr2,
        lanes: 1,
        fec_supported: false,
    };
    assert_eq!(
        plan_dsc(&m1080, &no_fec, &zero_caps(), 0x1),
        DscVerdict::UncompressedFits {
            required_mbps: 3564,
            available_mbps: 4320
        }
    );
}

fn zero_caps() -> DscCaps {
    DscCaps {
        supported: false,
        format_mask: 0,
        line_buf_kb: 0,
        rate_buf_kb: 0,
        bpp_precision: 0,
        max_slices: 0,
        line_buf_depth: 0,
    }
}

#[test]
fn fec_capacity_matches_dp14_ratio() {
    // [A] DP 1.4a: 64000 data symbols per 65537 total symbols.
    assert_eq!(dsc_fec_capacity_mbps(DSC_FEC_TOTAL_SYMBOLS), 64_000);
    assert_eq!(dsc_fec_capacity_mbps(4320), 4218);
    assert_eq!(dsc_fec_capacity_mbps(12_960), 12_656);
    assert_eq!(dsc_fec_capacity_mbps(0), 0);
    // Overflow fails closed to zero.
    assert_eq!(dsc_fec_capacity_mbps(u64::MAX), 0);
}

#[test]
fn slice_and_chunk_math_matches_dsc12a() {
    // [A] ceil(width / slices), rightmost slice padded.
    assert_eq!(dsc_slice_width(3840, 4), Some(960));
    assert_eq!(dsc_slice_width(1001, 4), Some(251));
    assert_eq!(dsc_slice_width(0, 4), None);
    assert_eq!(dsc_slice_width(100, 0), None);

    // [A] chunk = ceil(bpp_x16 * slice_width / 128) bytes.
    assert_eq!(dsc_slice_chunk_bytes(160, 960), Some(1200));
    assert_eq!(dsc_slice_chunk_bytes(97, 1), Some(1));
    assert_eq!(dsc_slice_chunk_bytes(0, 960), None);
    assert_eq!(dsc_slice_chunk_bytes(160, 0), None);

    // [A] 4K60 at 10bpp (160) = 5940 Mbps whether 1 or 4 slices.
    assert_eq!(dsc_required_mbps(594_000, 3840, 1, 160), Some(5940));
    assert_eq!(dsc_required_mbps(594_000, 3840, 4, 160), Some(5940));
    // Slice padding increases required rate for non-divisible widths.
    let one = dsc_required_mbps(100_000, 1001, 1, 160).unwrap();
    let four = dsc_required_mbps(100_000, 1001, 4, 160).unwrap();
    assert!(four >= one);
    assert_eq!(dsc_required_mbps(0, 3840, 1, 160), None);
    assert_eq!(dsc_required_mbps(594_000, 0, 1, 160), None);
    assert_eq!(dsc_required_mbps(594_000, 3840, 0, 160), None);
    assert_eq!(dsc_required_mbps(594_000, 3840, 1, 0), None);
}

#[test]
fn dsc_required_and_selection_bounds() {
    // [A] 4K60 on HBR3x2 (raw 12960, post-FEC 12656) cannot carry
    // uncompressed 14256; max fitting 1/16-bpp is 340 (21.25 bpp).
    let v = plan_dsc(&mode_4k60(), &link(LinkRate::Hbr3, 2), &full_caps(), 0x1);
    match v {
        DscVerdict::DscRequiredFeasible(sel) => {
            assert_eq!(sel.slice_count, 1);
            assert_eq!(sel.bpp_x16, 340);
            assert_eq!(sel.required_mbps, 12_623);
            assert_eq!(sel.dsc_capacity_mbps, 12_656);
            assert_eq!(sel.link_available_mbps, 12_960);
            assert!(sel.required_mbps <= sel.dsc_capacity_mbps);
            assert!(sel.bpp_x16 >= DSC_MIN_BPP_X16);
            assert!(sel.bpp_x16 <= DSC_MAX_PPS_BPP_X16);
        }
        other => panic!("expected DSC feasible, got {other:?}"),
    }

    // [A] Synthetic 1280-wide 100MHz 24bpp (2400 Mbps) on HBRx1
    // (raw 2160, post-FEC 2109): max fitting bpp_x16 is 337 (2107).
    let m = DscMode {
        width: 1280,
        pixel_clock_khz: 100_000,
        uncompressed_bpp: 24,
    };
    match plan_dsc(&m, &link(LinkRate::Hbr, 1), &full_caps(), 0x1) {
        DscVerdict::DscRequiredFeasible(sel) => {
            assert_eq!(
                (sel.slice_count, sel.bpp_x16, sel.required_mbps),
                (1, 337, 2107)
            );
            assert_eq!(sel.dsc_capacity_mbps, 2109);
        }
        other => panic!("expected DSC feasible, got {other:?}"),
    }
}

#[test]
fn caps_are_fail_closed_when_dsc_is_needed() {
    let m = mode_4k60();
    let l = link(LinkRate::Hbr3, 2);

    // Unsupported sink.
    let caps = zero_caps();
    assert_eq!(
        plan_dsc(&m, &l, &caps, 0x1),
        DscVerdict::Infeasible(DscInfeasibleReason::UnsupportedBySink)
    );

    // Supported but any capability field zero -> incomplete.
    for field_zero in 0..6 {
        let mut c = full_caps();
        match field_zero {
            0 => c.format_mask = 0,
            1 => c.line_buf_kb = 0,
            2 => c.rate_buf_kb = 0,
            3 => c.bpp_precision = 0,
            4 => c.max_slices = 0,
            _ => c.line_buf_depth = 0,
        }
        assert_eq!(
            plan_dsc(&m, &l, &c, 0x1),
            DscVerdict::Infeasible(DscInfeasibleReason::IncompleteCaps)
        );
    }

    // Multi-bit format mask is ambiguous even if it contains the requested bit.
    let mut c = full_caps();
    c.format_mask = 0x3;
    assert_eq!(
        plan_dsc(&m, &l, &c, 0x1),
        DscVerdict::Infeasible(DscInfeasibleReason::AmbiguousFormatMask)
    );
    c.format_mask = 0xf;
    assert_eq!(
        plan_dsc(&m, &l, &c, 0x2),
        DscVerdict::Infeasible(DscInfeasibleReason::AmbiguousFormatMask)
    );

    // Single-bit mismatch or invalid required-format request.
    let c = full_caps();
    assert_eq!(
        plan_dsc(&m, &l, &c, 0x2),
        DscVerdict::Infeasible(DscInfeasibleReason::UnsupportedFormat)
    );
    assert_eq!(
        plan_dsc(&m, &l, &c, 0x0),
        DscVerdict::Infeasible(DscInfeasibleReason::UnsupportedFormat)
    );
    assert_eq!(
        plan_dsc(&m, &l, &c, 0x3),
        DscVerdict::Infeasible(DscInfeasibleReason::UnsupportedFormat)
    );
}

#[test]
fn invalid_inputs_fec_and_insufficient_bandwidth() {
    let l = link(LinkRate::Hbr3, 2);
    let c = full_caps();
    for bad in [
        DscMode {
            width: 0,
            pixel_clock_khz: 594_000,
            uncompressed_bpp: 24,
        },
        DscMode {
            width: 3840,
            pixel_clock_khz: 0,
            uncompressed_bpp: 24,
        },
        DscMode {
            width: 3840,
            pixel_clock_khz: 594_000,
            uncompressed_bpp: 0,
        },
        DscMode {
            width: 3840,
            pixel_clock_khz: 594_000,
            uncompressed_bpp: 49,
        },
        DscMode {
            width: 70_000,
            pixel_clock_khz: 594_000,
            uncompressed_bpp: 24,
        },
    ] {
        assert_eq!(
            plan_dsc(&bad, &l, &c, 0x1),
            DscVerdict::Infeasible(DscInfeasibleReason::InvalidMode)
        );
    }
    let m = mode_4k60();
    for bad_lanes in [0u8, 3, 5] {
        assert_eq!(
            plan_dsc(
                &m,
                &DscLink {
                    rate: LinkRate::Hbr3,
                    lanes: bad_lanes,
                    fec_supported: true,
                },
                &c,
                0x1
            ),
            DscVerdict::Infeasible(DscInfeasibleReason::InvalidLink)
        );
    }
    let no_fec = DscLink {
        rate: LinkRate::Hbr3,
        lanes: 2,
        fec_supported: false,
    };
    assert_eq!(
        plan_dsc(&m, &no_fec, &c, 0x1),
        DscVerdict::Infeasible(DscInfeasibleReason::FecUnavailable)
    );

    // Extreme clock: even 6.0 bpp does not fit RBRx1 (post-FEC 1265).
    let huge = DscMode {
        width: 1280,
        pixel_clock_khz: 1_000_000,
        uncompressed_bpp: 24,
    };
    assert_eq!(
        plan_dsc(&huge, &link(LinkRate::Rbr, 1), &c, 0x1),
        DscVerdict::Infeasible(DscInfeasibleReason::InsufficientBandwidth)
    );

    // bpp below the DSC minimum cannot be selected even if payload fits:
    // uncompressed 5bpp at 1GHz exceeds HBRx1 but DSC's 6.0bpp floor does too.
    let low = DscMode {
        width: 1280,
        pixel_clock_khz: 1_000_000,
        uncompressed_bpp: 5,
    };
    assert_eq!(
        plan_dsc(&low, &link(LinkRate::Hbr, 1), &c, 0x1),
        DscVerdict::Infeasible(DscInfeasibleReason::InsufficientBandwidth)
    );
}

#[test]
fn slice_limit_and_determinism() {
    let m = DscMode {
        width: 1280,
        pixel_clock_khz: 100_000,
        uncompressed_bpp: 24,
    };
    let l = link(LinkRate::Hbr, 1);
    let mut c = full_caps();
    c.max_slices = 1;
    let a = plan_dsc(&m, &l, &c, 0x1);
    let b = plan_dsc(&m, &l, &c, 0x1);
    assert_eq!(a, b);
    match a {
        DscVerdict::DscRequiredFeasible(sel) => {
            assert_eq!(sel.slice_count, 1);
            assert!(sel.slice_count <= c.max_slices);
        }
        other => panic!("expected feasible, got {other:?}"),
    }

    // Model slice cap prevents huge caps from unbounded work and still
    // produces a deterministic minimum-slice selection when it fits.
    c.max_slices = u32::MAX;
    match plan_dsc(&m, &l, &c, 0x1) {
        DscVerdict::DscRequiredFeasible(sel) => {
            assert!((1..=DSC_MAX_MODEL_SLICES).contains(&sel.slice_count));
        }
        other => panic!("expected feasible, got {other:?}"),
    }

    // Small width below slice candidates: width=3 still allows 1 slice.
    let narrow = DscMode {
        width: 3,
        pixel_clock_khz: 100_000,
        uncompressed_bpp: 24,
    };
    c.max_slices = 16;
    match plan_dsc(&narrow, &l, &c, 0x1) {
        DscVerdict::DscRequiredFeasible(sel) => assert_eq!(sel.slice_count, 1),
        other => panic!("expected feasible for narrow width, got {other:?}"),
    }
}

#[test]
fn fuzz_no_panic() {
    let mut state: u64 = 0xD5C0_0001;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..500 {
        let mode = DscMode {
            width: (next() % 20_000) as u32,
            pixel_clock_khz: (next() % 2_000_000) as u32,
            uncompressed_bpp: (next() % 80) as u32,
        };
        let lanes = (next() % 8) as u8;
        let rate = match next() % 4 {
            0 => LinkRate::Rbr,
            1 => LinkRate::Hbr,
            2 => LinkRate::Hbr2,
            _ => LinkRate::Hbr3,
        };
        let l = DscLink {
            rate,
            lanes,
            fec_supported: (next() & 1) != 0,
        };
        let caps = DscCaps {
            supported: (next() & 1) != 0,
            format_mask: (next() % 16) as u32,
            line_buf_kb: (next() % 128) as u32,
            rate_buf_kb: (next() % 128) as u32,
            bpp_precision: (next() % 16) as u32,
            max_slices: (next() % 40) as u32,
            line_buf_depth: (next() % 16) as u32,
        };
        let bit = 1u32 << (next() % 32);
        let v1 = plan_dsc(&mode, &l, &caps, bit);
        let v2 = plan_dsc(&mode, &l, &caps, bit);
        assert_eq!(v1, v2);
        if let DscVerdict::DscRequiredFeasible(sel) = v1 {
            assert!(sel.required_mbps <= sel.dsc_capacity_mbps);
            assert!((1..=DSC_MAX_MODEL_SLICES).contains(&sel.slice_count));
            assert!((DSC_MIN_BPP_X16..=DSC_MAX_PPS_BPP_X16).contains(&sel.bpp_x16));
        }
    }
}
