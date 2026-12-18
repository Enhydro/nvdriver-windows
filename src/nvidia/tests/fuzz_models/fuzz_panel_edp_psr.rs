#[test]
fn fuzz_panel_edp_psr_random_sequences() {
    use nv_win_core::gpu::display::dp_link_model::LinkRate;
    use nv_win_core::gpu::display::mpo_model::Rect;
    use nv_win_core::gpu::display::panel_edp_psr_model::{
        brightness_nits, encode_backlight_plan, encode_panel_plan, encode_psr_plan,
        plan_brightness_ramp, stream_pbn_edp, validate_brightness, validate_timings, BacklightOp,
        BacklightPlan, Brightness, EdpTimings, PanelError, PanelEvent, PanelOp, PanelPlan,
        PanelSequencer, PanelState, PsrCaps, PsrController, PsrError, PsrEvent, PsrMode, PsrOp,
        PsrPlan, PsrState, TimingError, BRIGHTNESS_MAX, MAX_BACKLIGHT_OPS, MAX_LINK_RETRIES,
        MAX_PANEL_OPS, MAX_PSR_OPS, T12_MIN_US, TIMING_SANITY_CAP_US,
    };

    fn valid_timings() -> EdpTimings {
        EdpTimings {
            t1_vdd_to_hpd: 100,
            t2_hpd_to_aux: 100,
            t3_aux_to_train: 100,
            t4_train_to_video: 100,
            t5_video_to_bl_enable: 100,
            t6_bl_enable_to_pwm: 100,
            t7_pwm_to_image: 100,
            t8_image_to_bl_off: 100,
            t9_bl_off_to_link_off: 100,
            t10_link_off_to_idle: 100,
            t11_idle_to_vdd_off: 100,
            t12_power_cycle_cooldown: T12_MIN_US,
        }
    }

    fn random_timings(rng: &mut XorShift) -> EdpTimings {
        let pick = |rng: &mut XorShift| match rng.below(5) {
            0 => 0u32,
            1 => rng.below(1000) as u32,
            2 => TIMING_SANITY_CAP_US,
            3 => TIMING_SANITY_CAP_US + 1,
            _ => rng.u32v(),
        };
        EdpTimings {
            t1_vdd_to_hpd: pick(rng),
            t2_hpd_to_aux: pick(rng),
            t3_aux_to_train: pick(rng),
            t4_train_to_video: pick(rng),
            t5_video_to_bl_enable: pick(rng),
            t6_bl_enable_to_pwm: pick(rng),
            t7_pwm_to_image: pick(rng),
            t8_image_to_bl_off: pick(rng),
            t9_bl_off_to_link_off: pick(rng),
            t10_link_off_to_idle: pick(rng),
            t11_idle_to_vdd_off: pick(rng),
            t12_power_cycle_cooldown: [0, T12_MIN_US - 1, T12_MIN_US, T12_MIN_US + 1, u32::MAX]
                [rng.below(5)],
        }
    }

    fn timings_oracle(t: &EdpTimings) -> Result<(), TimingError> {
        let all = [
            t.t1_vdd_to_hpd,
            t.t2_hpd_to_aux,
            t.t3_aux_to_train,
            t.t4_train_to_video,
            t.t5_video_to_bl_enable,
            t.t6_bl_enable_to_pwm,
            t.t7_pwm_to_image,
            t.t8_image_to_bl_off,
            t.t9_bl_off_to_link_off,
            t.t10_link_off_to_idle,
            t.t11_idle_to_vdd_off,
            t.t12_power_cycle_cooldown,
        ];
        if all.iter().any(|&v| v > TIMING_SANITY_CAP_US) {
            Err(TimingError::Absurd)
        } else if t.t12_power_cycle_cooldown < T12_MIN_US {
            Err(TimingError::CooldownTooShort)
        } else {
            Ok(())
        }
    }

    // Timing validation oracle + sequencer BadTimings agreement.
    let mut rng = XorShift::new(0xD0_0018);
    for _ in 0..256 {
        let t = random_timings(&mut rng);
        assert_eq!(validate_timings(&t), timings_oracle(&t), "timings={t:?}");
        if timings_oracle(&t).is_err() {
            let mut seq = PanelSequencer::new();
            assert_eq!(
                seq.advance(PanelEvent::PowerOn, &t),
                Err(PanelError::BadTimings)
            );
            assert_eq!(seq.state, PanelState::Off);
        }
    }

    // Happy-path walk exercises every legal panel transition, then the
    // T12 cooldown gate.
    {
        let t = valid_timings();
        let mut seq = PanelSequencer::new();
        let walk = [
            PanelEvent::PowerOn,
            PanelEvent::HpdHigh,
            PanelEvent::AuxUp,
            PanelEvent::LinkOk,
            PanelEvent::VideoStable,
            PanelEvent::PowerOff,
        ];
        for ev in walk {
            let plan = seq.advance(ev, &t).expect("legal walk");
            assert!(plan.len <= MAX_PANEL_OPS);
        }
        assert_eq!(seq.state, PanelState::PoweringDown);
        assert!(seq.in_cooldown());
        assert_eq!(
            seq.advance(PanelEvent::PowerOn, &t),
            Err(PanelError::BadTransition)
        );
        seq.tick(T12_MIN_US);
        assert!(!seq.in_cooldown());
        seq.advance(PanelEvent::TickUs(1), &t)
            .expect("powering-down tick");
        assert_eq!(seq.state, PanelState::Off);
        seq.advance(PanelEvent::PowerOn, &t)
            .expect("repower after cooldown");
        assert_eq!(seq.link_retries, MAX_LINK_RETRIES);
    }

    // Random panel event sequences: bounded plans, retry budget held,
    // deterministic replay (same seed -> same encoded op log + end state).
    fn panel_run(seed: u64) -> (Vec<u8>, PanelState, u8) {
        let panel_events = [
            PanelEvent::PowerOn,
            PanelEvent::HpdHigh,
            PanelEvent::HpdTimeout,
            PanelEvent::AuxUp,
            PanelEvent::LinkOk,
            PanelEvent::LinkFailed,
            PanelEvent::VideoStable,
            PanelEvent::PowerOff,
        ];
        let mut rng = XorShift::new(seed);
        let t = valid_timings();
        let mut seq = PanelSequencer::new();
        let mut log: Vec<u8> = Vec::new();
        for _ in 0..128 {
            match rng.below(9) {
                8 => {
                    let us = [0u32, 1, 50_000, u32::MAX][rng.below(4)];
                    seq.tick(us);
                    log.push(0xFF);
                }
                pick => {
                    let ev = panel_events[pick];
                    match seq.advance(ev, &t) {
                        Ok(plan) => {
                            assert!(plan.len <= MAX_PANEL_OPS);
                            let mut out = vec![0u8; rng.below(64)];
                            let n = encode_panel_plan(&plan, &mut out);
                            assert!(n <= out.len());
                            log.extend_from_slice(&out[..n]);
                        }
                        Err(_) => log.push(0xEE),
                    }
                }
            }
            assert!(seq.link_retries <= MAX_LINK_RETRIES);
            assert!(seq.cooldown_us <= T12_MIN_US);
        }
        (log, seq.state, seq.link_retries)
    }
    let (log_a, state_a, retries_a) = panel_run(0xD0_0019);
    let (log_b, state_b, retries_b) = panel_run(0xD0_0019);
    assert_eq!(log_a, log_b, "panel replay must be deterministic");
    assert_eq!((state_a, retries_a), (state_b, retries_b));

    // PSR controller: caps gating, zero-rect no-op, SU op payload, replay.
    for supported in [false, true] {
        for gran in [false, true] {
            let caps = PsrCaps {
                psr_supported: supported,
                su_granularity_required: gran,
                su_y_coord_required: rng.boolean(),
            };
            let mut c = PsrController::new(caps);
            assert_eq!(c.state, PsrState::Inactive);
            let r1 = c.advance(PsrEvent::Enable(PsrMode::Psr1));
            if supported {
                assert!(r1.is_ok());
                assert_eq!(c.state, PsrState::Entering);
            } else {
                assert_eq!(r1, Err(PsrError::CapsUnsupported));
                assert_eq!(c.state, PsrState::Inactive);
            }
            let mut c2 = PsrController::new(caps);
            let r2 = c2.advance(PsrEvent::Enable(PsrMode::Psr2SelectiveUpdate));
            if supported && gran {
                assert!(r2.is_ok());
            } else {
                assert_eq!(r2, Err(PsrError::CapsUnsupported));
            }
            assert_eq!(
                PsrController::new(caps).advance(PsrEvent::Enable(PsrMode::Disabled)),
                Ok(PsrPlan::empty())
            );
        }
    }
    {
        // PSR2 selective update carries the exact rect geometry; a
        // zero-area rect is a no-op that stays Active.
        let caps = PsrCaps {
            psr_supported: true,
            su_granularity_required: true,
            su_y_coord_required: false,
        };
        let mut c = PsrController::new(caps);
        c.advance(PsrEvent::Enable(PsrMode::Psr2SelectiveUpdate))
            .expect("enable psr2");
        c.advance(PsrEvent::FrameLock).expect("frame lock");
        assert_eq!(c.state, PsrState::Active);
        let rect = Rect {
            x: -5,
            y: 7,
            width: 640,
            height: 480,
        };
        let plan = c.advance(PsrEvent::DirtyRect(rect)).expect("dirty rect");
        assert_eq!(plan.len, 1);
        assert_eq!(
            plan.ops[0],
            Some(PsrOp::SelectiveUpdate {
                x: rect.x as u32,
                y: rect.y as u32,
                w: rect.width,
                h: rect.height,
            })
        );
        let zero = Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 480,
        };
        let plan = c.advance(PsrEvent::DirtyRect(zero)).expect("zero rect");
        assert_eq!(plan, PsrPlan::empty());
        assert_eq!(c.state, PsrState::Active);
        c.advance(PsrEvent::FullUpdate).expect("full update");
        assert_eq!(c.state, PsrState::Exiting);
        c.advance(PsrEvent::Disable).expect("disable");
        assert_eq!((c.state, c.mode), (PsrState::Inactive, PsrMode::Disabled));
        assert_eq!(c.advance(PsrEvent::FrameLock), Err(PsrError::BadTransition));
    }

    // Random PSR event sequences with hostile rects: plans bounded,
    // encodings bounded + deterministic, replay identical.
    fn psr_run(seed: u64) -> (Vec<u8>, PsrState) {
        let mut rng = XorShift::new(seed);
        let mut c = PsrController::new(PsrCaps {
            psr_supported: true,
            su_granularity_required: true,
            su_y_coord_required: true,
        });
        let mut log: Vec<u8> = Vec::new();
        for _ in 0..128 {
            let ev = match rng.below(8) {
                0 => PsrEvent::Enable(PsrMode::Psr1),
                1 => PsrEvent::Enable(PsrMode::Psr2SelectiveUpdate),
                2 => PsrEvent::Enable(PsrMode::Disabled),
                3 => PsrEvent::FrameLock,
                4 => PsrEvent::FullUpdate,
                5 => PsrEvent::Disable,
                6 => PsrEvent::LinkLost,
                _ => PsrEvent::DirtyRect(Rect {
                    x: [i32::MIN, -1, 0, 1919, i32::MAX][rng.below(5)],
                    y: [i32::MIN, -1, 0, 1079, i32::MAX][rng.below(5)],
                    width: [0, 1, 640, u32::MAX][rng.below(4)],
                    height: [0, 1, 480, u32::MAX][rng.below(4)],
                }),
            };
            match c.advance(ev) {
                Ok(plan) => {
                    assert!(plan.len <= MAX_PSR_OPS);
                    let mut out = vec![0u8; rng.below(80)];
                    let n = encode_psr_plan(&plan, &mut out);
                    assert!(n <= out.len());
                    log.extend_from_slice(&out[..n]);
                }
                Err(_) => log.push(0xEE),
            }
        }
        (log, c.state)
    }
    let (log_a, state_a) = psr_run(0xD0_001A);
    let (log_b, state_b) = psr_run(0xD0_001A);
    assert_eq!(log_a, log_b, "psr replay must be deterministic");
    assert_eq!(state_a, state_b);

    // Brightness domain + ramp monotonicity/bounds/exact landing.
    assert_eq!(
        validate_brightness(BRIGHTNESS_MAX),
        Ok(Brightness {
            millipercent: BRIGHTNESS_MAX
        })
    );
    assert_eq!(
        validate_brightness(BRIGHTNESS_MAX + 1),
        Err(nv_win_core::gpu::display::panel_edp_psr_model::BacklightError::OutOfRange)
    );
    assert_eq!(
        brightness_nits(
            Brightness {
                millipercent: BRIGHTNESS_MAX
            },
            u32::MAX
        ),
        u32::MAX
    );
    assert_eq!(brightness_nits(Brightness { millipercent: 0 }, u32::MAX), 0);
    assert_eq!(
        brightness_nits(
            Brightness {
                millipercent: 50_000
            },
            200
        ),
        100
    );
    for _ in 0..256 {
        let from = rng.below(120_001) as u32;
        let to = rng.below(120_001) as u32;
        let step = [0u32, 1, 7, 1000, 5000, u32::MAX][rng.below(6)];
        match plan_brightness_ramp(from, to, step) {
            Err(e) => {
                use nv_win_core::gpu::display::panel_edp_psr_model::BacklightError;
                assert!(
                    from > BRIGHTNESS_MAX
                        || to > BRIGHTNESS_MAX
                        || step == 0
                        || e == BacklightError::PlanFull,
                    "from={from} to={to} step={step} err={e:?}"
                );
                if e != BacklightError::PlanFull {
                    assert!(from > BRIGHTNESS_MAX || to > BRIGHTNESS_MAX || step == 0);
                }
            }
            Ok(plan) => {
                assert!(plan.len <= MAX_BACKLIGHT_OPS);
                let mut prev = from;
                for op in plan.ops[..plan.len].iter().flatten() {
                    let BacklightOp::SetLevel { millipercent } = op;
                    if to >= from {
                        assert!(*millipercent > prev && *millipercent <= to);
                    } else {
                        assert!(*millipercent < prev && *millipercent >= to);
                    }
                    assert!(*millipercent <= BRIGHTNESS_MAX);
                    prev = *millipercent;
                }
                assert_eq!(prev, to, "ramp must land exactly on target");
                let mut out = vec![0u8; rng.below(80)];
                let n = encode_backlight_plan(&plan, &mut out);
                assert!(n <= out.len());
            }
        }
    }
    assert_eq!(
        plan_brightness_ramp(0, 100_000, 1),
        Err(nv_win_core::gpu::display::panel_edp_psr_model::BacklightError::PlanFull)
    );

    // Hostile hand-built plans (pub fields): absurd len must not panic
    // any encoder at any output size.
    for len in [MAX_PANEL_OPS + 1, 1000, usize::MAX] {
        let mut plan = PanelPlan::empty();
        plan.len = len;
        for out_len in [0usize, 1, 7, 64] {
            let mut out = vec![0u8; out_len];
            assert!(encode_panel_plan(&plan, &mut out) <= out_len);
        }
        let mut plan = PsrPlan::empty();
        plan.len = len;
        for out_len in [0usize, 1, 7, 64] {
            let mut out = vec![0u8; out_len];
            assert!(encode_psr_plan(&plan, &mut out) <= out_len);
        }
        let mut plan = BacklightPlan::empty();
        plan.len = len;
        for out_len in [0usize, 1, 7, 64] {
            let mut out = vec![0u8; out_len];
            assert!(encode_backlight_plan(&plan, &mut out) <= out_len);
        }
    }
    // Plan push capacity errors.
    {
        let mut plan = PanelPlan::empty();
        for _ in 0..MAX_PANEL_OPS {
            plan.push(PanelOp::AssertVdd).expect("push within capacity");
        }
        assert_eq!(
            plan.push(PanelOp::AssertVdd),
            Err(PanelError::BadTransition)
        );
        let mut plan = PsrPlan::empty();
        for _ in 0..MAX_PSR_OPS {
            plan.push(PsrOp::MainLinkOff).expect("push within capacity");
        }
        assert_eq!(plan.push(PsrOp::MainLinkOff), Err(PsrError::BadTransition));
        let mut plan = BacklightPlan::empty();
        for _ in 0..MAX_BACKLIGHT_OPS {
            plan.push(BacklightOp::SetLevel { millipercent: 1 })
                .expect("push within capacity");
        }
        assert!(plan
            .push(BacklightOp::SetLevel { millipercent: 1 })
            .is_err());
    }

    // PBN stream math over hostile inputs: never 0, sentinel when no
    // bandwidth is available, total over every rate/lane combination.
    let rates = [LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3];
    for rate in rates {
        for lanes in [0u8, 1, 2, 4, 8, 255] {
            for fec in [false, true] {
                for pclk in [0u32, 1, 533_250, u32::MAX] {
                    for bpp in [0u32, 1, 30, u32::MAX] {
                        let pbn = stream_pbn_edp(pclk, bpp, rate, lanes, fec);
                        assert!(
                            pbn >= 1,
                            "pbn must be positive: pclk={pclk} bpp={bpp} lanes={lanes} fec={fec}"
                        );
                    }
                }
            }
        }
    }
    assert_eq!(
        stream_pbn_edp(533_250, 30, LinkRate::Hbr2, 0, false),
        u64::MAX
    );
}
