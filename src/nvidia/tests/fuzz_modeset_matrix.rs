//! Property sweeps for `modeset_matrix_model` (ticket C-22).
//! Evidence `[V]` offline only: deterministic seeded sweeps, oracle
//! formulas restated from the cited contracts (DP1 payload =
//! pclk*bpp/1000 vs capacity raw*lanes*4/5; nouveau watermark via
//! `dp_stream_params`; EVO raster_axis convention sync-1,
//! blank-end = blank-front-1, blank-start = active+blank-front-1).

use nv_win_core::gpu::display::dp_link_model::{
    available_mbps, choose_link, required_mbps, LinkRate,
};
use nv_win_core::gpu::display::dp_stream_params::{
    compute_dp_stream_watermark, dp1_symbol_rate_hz, DpStreamTiming,
};
use nv_win_core::gpu::display::edid::DetailedTiming;
use nv_win_core::gpu::display::gate5_rm_sequence_model::{
    dp_ctrl_words_full, rollback_plan, StepKind, TrainType, OD_AVI_PACKET_SIZE, OD_GCP_PACKET_SIZE,
};
use nv_win_core::gpu::display::modeset_matrix_model::{
    evaluate_mode_link, feasibility_matrix, matrix_choices, modes_from_dtds, plan_transition,
    raster_from_dtd, FeasibilityMatrix, InfeasibleReason, MatrixError, MatrixMode, TrainedLink,
    TransitionKind, DEFAULT_BPP, MAX_MATRIX_ENTRIES, MAX_MATRIX_MODES, MAX_TRANSITION_STEPS,
};

/// Tiny deterministic xorshift64 PRNG (fixed seeds; no external crates).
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
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
    fn u32v(&mut self) -> u32 {
        self.next_u64() as u32
    }
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
}

#[allow(clippy::too_many_arguments)]
fn dtd(
    pclk: u32,
    w: u32,
    hb: u32,
    hf: u32,
    hs: u32,
    h: u32,
    vb: u32,
    vf: u32,
    vs: u32,
    interlaced: bool,
) -> DetailedTiming {
    DetailedTiming {
        pixel_clock_khz: pclk,
        hactive: w,
        hblank: hb,
        hsync_offset: hf,
        hsync_width: hs,
        hsync_positive: true,
        vactive: h,
        vblank: vb,
        vsync_offset: vf,
        vsync_width: vs,
        vsync_positive: true,
        interlaced,
        hsize_mm: 0,
        vsize_mm: 0,
    }
}

fn mode_1080p() -> MatrixMode {
    MatrixMode {
        width: 1920,
        height: 1080,
        h_total: 2200,
        v_total: 1125,
        pixel_clock_khz: 148_500,
        interlaced: false,
        preferred: true,
    }
}

fn dtd_1080p() -> DetailedTiming {
    dtd(148_500, 1920, 280, 48, 32, 1080, 45, 3, 5, false)
}

#[test]
fn matrix_choices_and_modes_from_dtds_oracle() {
    assert_eq!(
        matrix_choices(),
        [
            (LinkRate::Hbr2, 1),
            (LinkRate::Hbr2, 2),
            (LinkRate::Hbr2, 4),
            (LinkRate::Hbr3, 1),
            (LinkRate::Hbr3, 2),
            (LinkRate::Hbr3, 4),
        ]
    );

    let mut rng = XorShift::new(0x7777_0001);
    for _ in 0..500 {
        let n = rng.below(40);
        let mut dtds = Vec::new();
        for _ in 0..n {
            dtds.push(dtd(
                *rng.pick(&[0u32, 1, 148_500, u32::MAX]),
                *rng.pick(&[0u32, 640, 1920, u32::MAX]),
                rng.below(300) as u32,
                rng.below(100) as u32,
                rng.below(50) as u32,
                *rng.pick(&[0u32, 480, 1080]),
                rng.below(100) as u32,
                rng.below(20) as u32,
                rng.below(20) as u32,
                rng.boolean(),
            ));
        }
        // Oracle: valid entries (nonzero active/pclk, non-overflowing
        // totals) in order, first valid preferred, capped at 16.
        let mut want: Vec<MatrixMode> = Vec::new();
        for d in &dtds {
            if want.len() >= MAX_MATRIX_MODES {
                break;
            }
            if d.hactive == 0 || d.vactive == 0 || d.pixel_clock_khz == 0 {
                continue;
            }
            let (Some(ht), Some(vt)) = (
                d.hactive.checked_add(d.hblank),
                d.vactive.checked_add(d.vblank),
            ) else {
                continue;
            };
            if ht == 0 || vt == 0 {
                continue;
            }
            want.push(MatrixMode {
                width: d.hactive,
                height: d.vactive,
                h_total: ht,
                v_total: vt,
                pixel_clock_khz: d.pixel_clock_khz,
                interlaced: d.interlaced,
                preferred: want.is_empty(),
            });
        }
        let got = modes_from_dtds(&dtds);
        for (i, g) in got.iter().enumerate() {
            assert_eq!(*g, want.get(i).copied(), "slot {i} (n={n})");
        }
    }
}

fn raster_axis_oracle(active: u32, blank: u32, front: u32, sync: u32) -> Option<(u16, u16, u16)> {
    if sync == 0 {
        return None;
    }
    let need = front.checked_add(sync)?;
    if blank < need {
        return None;
    }
    let after_front = blank - front;
    Some((
        u16::try_from(sync - 1).ok()?,
        u16::try_from(after_front - 1).ok()?,
        u16::try_from(active.checked_add(after_front)? - 1).ok()?,
    ))
}

#[test]
fn raster_from_dtd_oracle_sweep() {
    let mut rng = XorShift::new(0x7777_0002);
    for _ in 0..3000 {
        let d = dtd(
            rng.u32v(),
            *rng.pick(&[0u32, 640, 1920, 65_535, 65_536, u32::MAX]),
            rng.below(400) as u32,
            rng.below(200) as u32,
            rng.below(200) as u32,
            *rng.pick(&[0u32, 480, 1080, 65_536]),
            rng.below(200) as u32,
            rng.below(100) as u32,
            rng.below(100) as u32,
            rng.boolean(),
        );
        // Oracle restating raster_from_dtd's documented derivation.
        let want = (|| {
            if d.hactive > u16::MAX as u32 || d.vactive > u16::MAX as u32 {
                return None;
            }
            let tw = d.hactive.checked_add(d.hblank)?;
            let th = d.vactive.checked_add(d.vblank)?;
            if tw > u16::MAX as u32 || th > u16::MAX as u32 {
                return None;
            }
            let (hs, hb, hbs) =
                raster_axis_oracle(d.hactive, d.hblank, d.hsync_offset, d.hsync_width)?;
            let (vs, vb, vbs) =
                raster_axis_oracle(d.vactive, d.vblank, d.vsync_offset, d.vsync_width)?;
            Some(nv_win_core::gpu::display::evo_core::RasterTiming {
                active_width: d.hactive as u16,
                active_height: d.vactive as u16,
                total_width: tw as u16,
                total_height: th as u16,
                h_sync_end: hs,
                v_sync_end: vs,
                h_blank_end: hb,
                v_blank_end: vb,
                h_blank_start: hbs,
                v_blank_start: vbs,
                pixel_clock_khz: d.pixel_clock_khz,
            })
        })();
        assert_eq!(raster_from_dtd(&d), want, "dtd={d:?}");
    }
    // Anchor: 1080p60 DTD raster geometry.
    let r = raster_from_dtd(&dtd_1080p()).unwrap();
    assert_eq!((r.active_width, r.active_height), (1920, 1080));
    assert_eq!((r.total_width, r.total_height), (2200, 1125));
    assert_eq!(r.h_sync_end, 31); // hsync_width 32 - 1
    assert_eq!(r.h_blank_end, 280 - 48 - 1);
    assert_eq!(r.h_blank_start, 1920 + (280 - 48) - 1);
}

#[test]
fn evaluate_mode_link_precedence_and_bandwidth_sweep() {
    // Bandwidth boundary equality is feasible-side (required >
    // available refuses; required == available passes to stream calc):
    // pclk 360000 kHz * 24 bpp / 1000 = 8640 Mbps == HBR2x2 capacity.
    let eq_mode = MatrixMode {
        pixel_clock_khz: 360_000,
        ..mode_1080p()
    };
    assert_eq!(
        required_mbps(360_000, 24),
        available_mbps(LinkRate::Hbr2, 2)
    );
    let e = evaluate_mode_link(0, &eq_mode, None, LinkRate::Hbr2, 2, 24);
    assert_ne!(e.reason, Some(InfeasibleReason::InsufficientBandwidth));

    let mut rng = XorShift::new(0x7777_0003);
    for _ in 0..4000 {
        let mode = MatrixMode {
            width: *rng.pick(&[0u32, 640, 1920, 3840]),
            height: *rng.pick(&[0u32, 480, 1080, 2160]),
            h_total: *rng.pick(&[0u32, 800, 2200, 4400]),
            v_total: 1125,
            pixel_clock_khz: *rng.pick(&[0u32, 25_000, 148_500, 360_000, 600_000, u32::MAX]),
            interlaced: rng.boolean(),
            preferred: rng.boolean(),
        };
        let dtd_opt = if rng.boolean() {
            Some(dtd(
                mode.pixel_clock_khz,
                mode.width,
                mode.h_total.saturating_sub(mode.width),
                48,
                32,
                mode.height,
                45,
                3,
                5,
                mode.interlaced,
            ))
        } else {
            None
        };
        let rate = *rng.pick(&[LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3]);
        let lanes = *rng.pick(&[0u8, 1, 2, 3, 4, 8]);
        let bpp = *rng.pick(&[0u32, 18, 24, 30, 32]);
        let e = evaluate_mode_link(3, &mode, dtd_opt.as_ref(), rate, lanes, bpp);
        assert_eq!(e.mode_index, 3);
        assert_eq!(e.rate, rate);
        assert_eq!(e.lanes, lanes);
        assert_eq!(e.required_mbps, required_mbps(mode.pixel_clock_khz, bpp));
        assert_eq!(e.available_mbps, available_mbps(rate, lanes));
        assert_eq!(e.feasible(), e.reason.is_none());
        // Documented precedence: interlaced -> invalid -> bandwidth ->
        // stream calc -> raster.
        let want_reason: Option<InfeasibleReason> = if mode.interlaced {
            Some(InfeasibleReason::Interlaced)
        } else if mode.width == 0
            || mode.height == 0
            || mode.pixel_clock_khz == 0
            || mode.h_total <= mode.width
        {
            Some(InfeasibleReason::InvalidTiming)
        } else if e.required_mbps > e.available_mbps {
            Some(InfeasibleReason::InsufficientBandwidth)
        } else {
            // Stream calc oracle (nouveau units via dpcd code).
            let sym = dp1_symbol_rate_hz(rate.dpcd_code() as u32);
            match sym {
                None => Some(InfeasibleReason::StreamCalcFailed),
                Some(sr) => {
                    let timing = DpStreamTiming {
                        pixel_clock_hz: u64::from(mode.pixel_clock_khz) * 1000,
                        surface_width: mode.width,
                        raster_width: mode.h_total,
                        bits_per_component: bpp / 3,
                        enhanced_framing: true,
                        increased_watermark: false,
                    };
                    match compute_dp_stream_watermark(&timing, sr, u32::from(lanes)) {
                        Err(_) => Some(InfeasibleReason::StreamCalcFailed),
                        Ok(_) if dtd_opt.as_ref().and_then(raster_from_dtd).is_none() => {
                            Some(InfeasibleReason::UnsupportedRaster)
                        }
                        Ok(_) => None,
                    }
                }
            }
        };
        assert_eq!(
            e.reason, want_reason,
            "mode={mode:?} rate={rate:?} lanes={lanes} bpp={bpp}"
        );
        if e.feasible() {
            assert!(e.stream.is_some() && e.raster.is_some());
            assert_eq!(e.stream_error, None);
        }
        if e.reason == Some(InfeasibleReason::StreamCalcFailed) {
            assert!(e.stream_error.is_some() && e.stream.is_none());
        }
        if e.reason == Some(InfeasibleReason::UnsupportedRaster) {
            assert!(e.stream.is_some() && e.raster.is_none());
        }
        if matches!(
            e.reason,
            Some(
                InfeasibleReason::Interlaced
                    | InfeasibleReason::InvalidTiming
                    | InfeasibleReason::InsufficientBandwidth
            )
        ) {
            assert!(e.stream.is_none() && e.raster.is_none());
        }
    }
}

#[test]
fn feasibility_matrix_structure_and_first_feasible_oracle() {
    let mut rng = XorShift::new(0x7777_0004);
    for _ in 0..300 {
        // Modes with possible holes (None slots preserved as index gaps).
        let mut modes: [Option<MatrixMode>; MAX_MATRIX_MODES] = [None; MAX_MATRIX_MODES];
        let mut dtds: Vec<DetailedTiming> = Vec::new();
        let mut want_modes: Vec<MatrixMode> = Vec::new();
        for i in 0..MAX_MATRIX_MODES {
            dtds.push(dtd(
                *rng.pick(&[74_250u32, 148_500, 297_000, 600_000]),
                *rng.pick(&[1280u32, 1920, 3840]),
                280,
                48,
                32,
                *rng.pick(&[720u32, 1080, 2160]),
                45,
                3,
                5,
                rng.below(8) == 0,
            ));
            if rng.below(4) != 0 {
                let m = MatrixMode {
                    width: dtds[i].hactive,
                    height: dtds[i].vactive,
                    h_total: dtds[i].hactive + dtds[i].hblank,
                    v_total: dtds[i].vactive + dtds[i].vblank,
                    pixel_clock_khz: dtds[i].pixel_clock_khz,
                    interlaced: dtds[i].interlaced,
                    preferred: i == 0,
                };
                modes[i] = Some(m);
                want_modes.push(m);
            }
        }
        let m = feasibility_matrix(&modes, &dtds, DEFAULT_BPP);
        assert_eq!(m.mode_count, want_modes.len());
        assert_eq!(m.entry_count, want_modes.len() * 6);
        assert!(m.entry_count <= MAX_MATRIX_ENTRIES);
        for (i, wm) in want_modes.iter().enumerate() {
            assert_eq!(m.modes[i], Some(*wm), "compacted mode {i}");
        }
        // Entry lookup agrees with a linear scan; mode_index keeps the
        // ORIGINAL slot index even when earlier slots are holes.
        for e in m.entries[..m.entry_count].iter().flatten() {
            assert_eq!(m.entry(e.mode_index, e.rate, e.lanes), Some(*e));
            assert_eq!(
                e.required_mbps,
                required_mbps(modes[e.mode_index].unwrap().pixel_clock_khz, DEFAULT_BPP)
            );
        }
        assert_eq!(m.entry(usize::MAX, LinkRate::Hbr2, 1), None);
        // first_feasible: min by (lanes, rate) among feasible entries.
        for mi in 0..MAX_MATRIX_MODES {
            let mut want = None;
            for e in m.entries[..m.entry_count].iter().flatten() {
                if e.mode_index != mi || !e.feasible() {
                    continue;
                }
                want = match want {
                    None => Some(*e),
                    Some(b) if (e.lanes, e.rate as u8) < (b.lanes, b.rate as u8) => Some(*e),
                    Some(b) => Some(b),
                };
            }
            assert_eq!(m.first_feasible(mi), want, "mode {mi}");
        }
    }

    // Discriminating case for first_feasible ordering (C-21 N14):
    // required = 225_000*24/1000 = 5400 Mbps fits Hbr3x1 (6480) and
    // Hbr2x2 (8640) but not Hbr2x1 (4320). Lane-first ordering must
    // pick Hbr3x1 (1 lane); rate-first would pick Hbr2x2.
    let disc_mode = MatrixMode {
        pixel_clock_khz: 225_000,
        ..mode_1080p()
    };
    let disc_dtd = dtd(225_000, 1920, 280, 48, 32, 1080, 45, 3, 5, false);
    let mut one_modes: [Option<MatrixMode>; MAX_MATRIX_MODES] = [None; MAX_MATRIX_MODES];
    one_modes[0] = Some(disc_mode);
    let one_dtds = [disc_dtd];
    let dm = feasibility_matrix(&one_modes, &one_dtds, DEFAULT_BPP);
    assert!(!dm.entry(0, LinkRate::Hbr2, 1).unwrap().feasible());
    assert!(dm.entry(0, LinkRate::Hbr3, 1).unwrap().feasible());
    assert!(dm.entry(0, LinkRate::Hbr2, 2).unwrap().feasible());
    let first = dm.first_feasible(0).unwrap();
    assert_eq!(
        (first.rate, first.lanes),
        (LinkRate::Hbr3, 1),
        "lane-first ordering"
    );

    // Full capacity: 16 modes -> 96 entries, all lookup-able.
    let modes: [Option<MatrixMode>; MAX_MATRIX_MODES] =
        core::array::from_fn(|_| Some(mode_1080p()));
    let dtds: Vec<DetailedTiming> = (0..MAX_MATRIX_MODES).map(|_| dtd_1080p()).collect();
    let m = feasibility_matrix(&modes, &dtds, DEFAULT_BPP);
    assert_eq!(m.mode_count, 16);
    assert_eq!(m.entry_count, MAX_MATRIX_ENTRIES);
    assert!(m.first_feasible(15).unwrap().feasible());
    assert_eq!(m.entry(15, LinkRate::Hbr3, 4).unwrap().mode_index, 15);
}

#[test]
fn plan_transition_reuse_retrain_and_errors() {
    let mut rng = XorShift::new(0x7777_0005);
    let mut reuses = 0;
    let mut retrains = 0;
    for _ in 0..2000 {
        let to = MatrixMode {
            width: *rng.pick(&[1280u32, 1920, 2560, 3840]),
            height: *rng.pick(&[720u32, 1080, 1440, 2160]),
            h_total: 2200,
            v_total: 1125,
            pixel_clock_khz: *rng.pick(&[74_250u32, 148_500, 297_000, 594_000]),
            interlaced: rng.below(6) == 0,
            preferred: false,
        };
        let to = MatrixMode {
            h_total: to.width + 280,
            v_total: to.height + 45,
            ..to
        };
        let mut from = mode_1080p();
        if rng.below(6) == 0 {
            from.interlaced = true;
        }
        let current = TrainedLink {
            rate: *rng.pick(&[LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3]),
            lanes: *rng.pick(&[1u8, 2, 4]),
        };
        let head_idx = rng.below(4) as u32;
        let sor = rng.below(4) as u32;
        let dtd = dtd(
            to.pixel_clock_khz,
            to.width,
            280,
            48,
            32,
            to.height,
            45,
            3,
            5,
            to.interlaced,
        );
        let got = plan_transition(&current, &from, &to, Some(&dtd), 0x800, head_idx, sor);
        if from.interlaced || to.interlaced {
            assert_eq!(got, Err(MatrixError::SourceOrTargetInterlaced), "to={to:?}");
            continue;
        }
        let cur = evaluate_mode_link(0, &to, Some(&dtd), current.rate, current.lanes, DEFAULT_BPP);
        match choose_link(to.pixel_clock_khz, DEFAULT_BPP, LinkRate::Hbr3, 4) {
            _ if cur.feasible() => {
                reuses += 1;
                let plan = got.unwrap();
                assert_eq!(plan.kind, TransitionKind::ReuseLink);
                assert_eq!(
                    (plan.target_rate, plan.target_lanes),
                    (current.rate, current.lanes)
                );
                assert_eq!(plan.target_stream, cur.stream);
                // Exact reuse step shape: blank, stream, avi, unblank.
                assert_eq!(plan.steps.len, 4);
                let kinds: Vec<StepKind> = (0..plan.steps.len)
                    .map(|i| plan.steps.steps[i].kind)
                    .collect();
                assert_eq!(
                    kinds,
                    vec![
                        StepKind::OdPacketGcpAvMuteEnable,
                        StepKind::DpConfigStream,
                        StepKind::OdPacketAviEnable,
                        StepKind::OdPacketGcpAvMuteDisable,
                    ]
                );
                assert_eq!(plan.steps.steps[0].arg, OD_GCP_PACKET_SIZE);
                assert_eq!(plan.steps.steps[0].arg2, head_idx);
                assert_eq!(plan.steps.steps[1].arg, head_idx);
                assert_eq!(plan.steps.steps[1].arg2, sor);
                assert_eq!(plan.steps.steps[2].arg, OD_AVI_PACKET_SIZE);
                assert_eq!(plan.steps.steps[3].arg, OD_GCP_PACKET_SIZE);
            }
            _ => match choose_link(to.pixel_clock_khz, DEFAULT_BPP, LinkRate::Hbr3, 4) {
                None => assert_eq!(got, Err(MatrixError::TargetInfeasible)),
                Some((r, l)) => {
                    let min_e = evaluate_mode_link(0, &to, Some(&dtd), r, l, DEFAULT_BPP);
                    if !min_e.feasible() {
                        assert_eq!(got, Err(MatrixError::TargetInfeasible), "to={to:?}");
                    } else {
                        retrains += 1;
                        let plan = got.unwrap();
                        assert_eq!(plan.kind, TransitionKind::RetrainLink);
                        assert_eq!((plan.target_rate, plan.target_lanes), (r, l));
                        assert_eq!(plan.target_stream, min_e.stream);
                        assert_eq!(plan.steps.len, 7);
                        assert!(plan.steps.len <= MAX_TRANSITION_STEPS);
                        let pos = |k: StepKind| {
                            (0..plan.steps.len)
                                .find(|&i| plan.steps.steps[i].kind == k)
                                .unwrap()
                        };
                        assert!(
                            pos(StepKind::OdPacketGcpAvMuteEnable) < pos(StepKind::NotifyLtStart)
                        );
                        assert!(pos(StepKind::NotifyLtStart) < pos(StepKind::DpCtrlTrain));
                        assert!(pos(StepKind::DpCtrlTrain) < pos(StepKind::NotifyLtEnd));
                        assert!(pos(StepKind::NotifyLtEnd) < pos(StepKind::DpConfigStream));
                        assert_eq!(
                            plan.steps.steps[plan.steps.len - 1].kind,
                            StepKind::OdPacketGcpAvMuteDisable
                        );
                        let train = plan.steps.steps[pos(StepKind::DpCtrlTrain)];
                        let (cmd, data) = dp_ctrl_words_full(
                            u32::from(l),
                            r.dpcd_code() as u32,
                            TrainType::Normal,
                            false,
                            false,
                        )
                        .unwrap();
                        assert_eq!((train.arg, train.arg2), (cmd, data));
                        // Rollback of any completed prefix stays bounded
                        // by the completed count (no invented steps).
                        for mask_word in [0u32, u32::MAX, 0x5555_5555, 0xaaaa_aaaa] {
                            let mut completed = [false;
                                nv_win_core::gpu::display::gate5_rm_sequence_model::MAX_STEPS];
                            for (i, c) in completed.iter_mut().enumerate() {
                                *c = (mask_word >> (i % 32)) & 1 == 1;
                            }
                            let rb = rollback_plan(&plan.steps, &completed);
                            let done_count =
                                completed[..plan.steps.len].iter().filter(|&&c| c).count();
                            assert!(
                                rb.len <= done_count,
                                "rollback longer than completed prefix"
                            );
                            assert!(rb.len <= plan.steps.len);
                        }
                    }
                }
            },
        }
    }
    assert!(
        reuses > 20 && retrains > 20,
        "reuses={reuses} retrains={retrains}"
    );
}

#[test]
fn plan_transition_error_precedence() {
    let good_to = mode_1080p();
    let d = dtd_1080p();
    let cur = TrainedLink {
        rate: LinkRate::Hbr2,
        lanes: 4,
    };
    // Interlaced beats invalid timing (checked first).
    let mut bad = good_to;
    bad.interlaced = true;
    bad.width = 0;
    assert_eq!(
        plan_transition(&cur, &mode_1080p(), &bad, Some(&d), 0x800, 0, 0),
        Err(MatrixError::SourceOrTargetInterlaced)
    );
    // Interlaced source likewise.
    let mut src = mode_1080p();
    src.interlaced = true;
    assert_eq!(
        plan_transition(&cur, &src, &good_to, Some(&d), 0x800, 0, 0),
        Err(MatrixError::SourceOrTargetInterlaced)
    );
    // Invalid timing variants (no bandwidth even evaluated).
    for mutate in [
        MatrixMode {
            width: 0,
            ..good_to
        },
        MatrixMode {
            pixel_clock_khz: 0,
            ..good_to
        },
        MatrixMode {
            h_total: good_to.width,
            ..good_to
        },
    ] {
        assert_eq!(
            plan_transition(&cur, &mode_1080p(), &mutate, Some(&d), 0x800, 0, 0),
            Err(MatrixError::InvalidTiming),
            "mutate={mutate:?}"
        );
    }
    // Hopeless pixel clock: fill MAX width at max u32 pclk -> no link.
    let huge = MatrixMode {
        width: 7680,
        height: 4320,
        h_total: 8000,
        v_total: 4400,
        pixel_clock_khz: u32::MAX,
        interlaced: false,
        preferred: false,
    };
    assert_eq!(
        plan_transition(&cur, &mode_1080p(), &huge, None, 0x800, 0, 0),
        Err(MatrixError::TargetInfeasible)
    );
    assert_eq!(DEFAULT_BPP, 24);
    let _ = FeasibilityMatrix::empty();
}

#[test]
fn fuzz_dsc_model_and_scaler_model_no_panic_and_bounds() {
    use nv_win_abi::rm_display_ctrl::DscCaps;
    use nv_win_core::gpu::display::dsc_model::{
        plan_dsc, DscInfeasibleReason, DscLink, DscMode, DscVerdict, DSC_MAX_PPS_BPP_X16,
        DSC_MIN_BPP_X16,
    };
    use nv_win_core::gpu::display::scaler_model::{
        plan_viewport, ScaleError, ScaleMode, Size, Viewport,
    };
    let mut rng = XorShift::new(0xD5C5_CA1E);
    let rates = [LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3];
    let modes = [
        ScaleMode::Stretched,
        ScaleMode::Centered,
        ScaleMode::AspectFit,
        ScaleMode::Integer,
    ];
    let edges = [0u32, 1, 2, 1280, 1920, 3840, 7680, u32::MAX / 2, u32::MAX];
    for iter in 0..512 {
        // DSC planner: arbitrary modes/links/caps bytes never panic and any
        // feasible selection keeps bpp_x16 in [6.0, 63.9375] and slices > 0.
        let mode = DscMode {
            width: if iter % 4 == 0 {
                edges[rng.below(edges.len())]
            } else {
                rng.u32v()
            },
            pixel_clock_khz: if iter % 5 == 0 {
                edges[rng.below(edges.len())]
            } else {
                rng.u32v()
            },
            uncompressed_bpp: if iter % 3 == 0 {
                edges[rng.below(edges.len())]
            } else {
                rng.u32v()
            },
        };
        let link = DscLink {
            rate: *rng.pick(&rates),
            lanes: (rng.next_u64() & 0xff) as u8,
            fec_supported: rng.boolean(),
        };
        let mut caps_bytes = [0u8; DscCaps::SIZE];
        for b in caps_bytes.iter_mut() {
            *b = rng.next_u64() as u8;
        }
        let caps = DscCaps::decode(&caps_bytes, 0).unwrap_or(DscCaps {
            supported: rng.boolean(),
            format_mask: rng.u32v(),
            line_buf_kb: rng.u32v(),
            rate_buf_kb: rng.u32v(),
            bpp_precision: rng.u32v(),
            max_slices: rng.u32v(),
            line_buf_depth: rng.u32v(),
        });
        let fmt = [0u32, 1, 2, 3, u32::MAX][rng.below(5)];
        let select = plan_dsc(&mode, &link, &caps, fmt);
        match select {
            DscVerdict::DscRequiredFeasible(sel) => {
                assert!((DSC_MIN_BPP_X16..=DSC_MAX_PPS_BPP_X16).contains(&sel.bpp_x16));
                assert!(sel.slice_count >= 1);
                assert!(sel.required_mbps <= sel.dsc_capacity_mbps);
            }
            DscVerdict::UncompressedFits {
                required_mbps,
                available_mbps,
            } => assert!(required_mbps <= available_mbps),
            DscVerdict::Infeasible(reason) => {
                assert!(matches!(
                    reason,
                    DscInfeasibleReason::InvalidMode
                        | DscInfeasibleReason::InvalidLink
                        | DscInfeasibleReason::UnsupportedBySink
                        | DscInfeasibleReason::IncompleteCaps
                        | DscInfeasibleReason::AmbiguousFormatMask
                        | DscInfeasibleReason::UnsupportedFormat
                        | DscInfeasibleReason::FecUnavailable
                        | DscInfeasibleReason::InsufficientBandwidth
                ));
            }
        }
        // Scaler planner: arbitrary sizes/modes never panic/overflow; every
        // Ok viewport fits its target and integer plans carry factor >= 1.
        let pick_size = |rng: &mut XorShift| Size {
            width: if rng.boolean() {
                edges[rng.below(edges.len())]
            } else {
                rng.u32v()
            },
            height: if rng.boolean() {
                edges[rng.below(edges.len())]
            } else {
                rng.u32v()
            },
        };
        let source = pick_size(&mut rng);
        let target = pick_size(&mut rng);
        for mode in modes {
            match plan_viewport(mode, source, target) {
                Ok(plan) => {
                    let fits: bool = plan.viewport.fits_within(target);
                    assert!(fits, "mode={mode:?} {source:?}->{target:?}");
                    let contained = |v: &Viewport, t: Size| {
                        u64::from(v.x) + u64::from(v.width) <= u64::from(t.width)
                            && u64::from(v.y) + u64::from(v.height) <= u64::from(t.height)
                    };
                    assert!(contained(&plan.viewport, target));
                    if mode == ScaleMode::Integer {
                        assert!(plan.integer_factor.is_some_and(|f| f >= 1));
                    } else {
                        assert_eq!(plan.integer_factor, None);
                    }
                }
                Err(e) => assert!(matches!(
                    e,
                    ScaleError::InvalidSource
                        | ScaleError::InvalidTarget
                        | ScaleError::SourceExceedsTarget
                        | ScaleError::DegenerateViewport
                        | ScaleError::IntegerFactorBelowOne
                        | ScaleError::Overflow
                )),
            }
        }
    }
}
