//! Tests for `panel_edp_psr_model` (`[A]` hand-built vectors, no VM/H).
use super::super::dp_link_model::LinkRate;
use super::super::mpo_model::Rect;
use super::*;

fn timings() -> EdpTimings {
    // [A] Hand-built policy timings (microseconds); minima enforced below.
    EdpTimings {
        t1_vdd_to_hpd: 1_000,
        t2_hpd_to_aux: 2_000,
        t3_aux_to_train: 3_000,
        t4_train_to_video: 4_000,
        t5_video_to_bl_enable: 5_000,
        t6_bl_enable_to_pwm: 6_000,
        t7_pwm_to_image: 7_000,
        t8_image_to_bl_off: 8_000,
        t9_bl_off_to_link_off: 9_000,
        t10_link_off_to_idle: 10_000,
        t11_idle_to_vdd_off: 11_000,
        t12_power_cycle_cooldown: 500_000,
    }
}

fn dirty(x: i32, y: i32, w: u32, h: u32) -> Rect {
    Rect {
        x,
        y,
        width: w,
        height: h,
    }
}

#[test]
fn power_on_happy_path_has_exact_waits() {
    let t = timings();
    let mut s = PanelSequencer::new();
    let p0 = s.advance(PanelEvent::PowerOn, &t).unwrap();
    assert_eq!(s.state, PanelState::VddStable);
    // AssertVdd + WaitUs(T1).
    assert_eq!(p0.len, 2);
    assert_eq!(p0.ops[1], Some(PanelOp::WaitUs(1_000)));
    let p1 = s.advance(PanelEvent::HpdHigh, &t).unwrap();
    assert_eq!(s.state, PanelState::AuxReady);
    assert!(p1.len >= 2);
    let p2 = s.advance(PanelEvent::AuxUp, &t).unwrap();
    assert!(p2.len >= 1);
    let p3 = s.advance(PanelEvent::LinkOk, &t).unwrap();
    assert_eq!(s.state, PanelState::LinkTrained);
    assert_eq!(p3.len, 0);
    let p4 = s.advance(PanelEvent::VideoStable, &t).unwrap();
    assert_eq!(s.state, PanelState::BacklightOn);
    // Save + T5 wait + enable + T6 + T7 waits.
    assert_eq!(p4.len, 5);
    // Deterministic bytes.
    let mut a = PanelSequencer::new();
    a.advance(PanelEvent::PowerOn, &t).unwrap();
    let mut e1 = [0u8; 128];
    let mut e2 = [0u8; 128];
    let n1 = encode_panel_plan(&p0, &mut e1);
    let p0b = {
        let mut b = PanelSequencer::new();
        b.advance(PanelEvent::PowerOn, &t).unwrap()
    };
    let n2 = encode_panel_plan(&p0b, &mut e2);
    assert_eq!((n1, n2), (16, 16));
    assert_eq!(&e1[..n1], &e2[..n2]);
    let _ = a;
}

#[test]
fn invalid_transitions_rejected() {
    let t = timings();
    let mut s = PanelSequencer::new();
    // No skipping: Off + HpdHigh is invalid.
    assert_eq!(
        s.advance(PanelEvent::HpdHigh, &t),
        Err(PanelError::BadTransition)
    );
    // Bad timings rejected before anything happens.
    let mut bad = timings();
    bad.t12_power_cycle_cooldown = 1_000;
    assert_eq!(
        s.advance(PanelEvent::PowerOn, &bad),
        Err(PanelError::BadTimings)
    );
    let mut absurd = timings();
    absurd.t1_vdd_to_hpd = u32::MAX;
    assert_eq!(
        s.advance(PanelEvent::PowerOn, &absurd),
        Err(PanelError::BadTimings)
    );
    // HPD timeout powers back off.
    s.advance(PanelEvent::PowerOn, &t).unwrap();
    let p = s.advance(PanelEvent::HpdTimeout, &t).unwrap();
    assert_eq!(s.state, PanelState::Off);
    assert_eq!(p.ops[0], Some(PanelOp::DeassertVdd));
}

#[test]
fn t12_cooldown_blocks_reenable() {
    let t = timings();
    let mut s = PanelSequencer::new();
    // Boot to BacklightOn, then power off.
    s.advance(PanelEvent::PowerOn, &t).unwrap();
    s.advance(PanelEvent::HpdHigh, &t).unwrap();
    s.advance(PanelEvent::AuxUp, &t).unwrap();
    s.advance(PanelEvent::LinkOk, &t).unwrap();
    s.advance(PanelEvent::VideoStable, &t).unwrap();
    let pd = s.advance(PanelEvent::PowerOff, &t).unwrap();
    // Reverse order: disable backlight first, VDD off + cooldown last.
    assert_eq!(pd.ops[0], Some(PanelOp::DisableBacklight));
    assert_eq!(pd.ops[pd.len - 1], Some(PanelOp::StartCooldown(500_000)));
    assert!(s.in_cooldown());
    // PoweringDown drains to Off on the tick; re-enable too early fails.
    s.advance(PanelEvent::TickUs(500_000), &t).unwrap();
    assert_eq!(s.state, PanelState::Off);
    assert_eq!(
        s.advance(PanelEvent::PowerOn, &t),
        Err(PanelError::CooldownActive)
    );
    // Partial elapse still blocks; full elapse releases.
    s.tick(499_999);
    assert_eq!(
        s.advance(PanelEvent::PowerOn, &t),
        Err(PanelError::CooldownActive)
    );
    s.tick(1);
    assert!(!s.in_cooldown());
    assert!(s.advance(PanelEvent::PowerOn, &t).is_ok());
}

#[test]
fn link_retry_then_power_off() {
    let t = timings();
    let mut s = PanelSequencer::new();
    s.advance(PanelEvent::PowerOn, &t).unwrap();
    s.advance(PanelEvent::HpdHigh, &t).unwrap();
    s.advance(PanelEvent::AuxUp, &t).unwrap();
    // Bounded retries stay in AuxReady emitting TrainLink.
    s.advance(PanelEvent::LinkFailed, &t).unwrap();
    assert_eq!(s.state, PanelState::AuxReady);
    s.advance(PanelEvent::LinkFailed, &t).unwrap();
    s.advance(PanelEvent::LinkFailed, &t).unwrap();
    // Budget exhausted -> safe power-off, not a hang.
    let p = s.advance(PanelEvent::LinkFailed, &t).unwrap();
    assert_eq!(s.state, PanelState::Off);
    assert!(p.len >= 1);
}

#[test]
fn psr_enter_active_exit() {
    let caps = PsrCaps {
        psr_supported: true,
        su_granularity_required: true,
        su_y_coord_required: true,
    };
    let mut c = PsrController::new(caps);
    // PSR2 needs SU caps; PSR1 on a non-capable sink fails.
    assert_eq!(
        c.advance(PsrEvent::Enable(PsrMode::Psr2SelectiveUpdate)),
        Ok({
            let mut p = PsrPlan::empty();
            p.push(PsrOp::WriteDpcdEnable { psr2: true }).unwrap();
            p.push(PsrOp::WaitCapture { frames: 2 }).unwrap();
            p
        })
    );
    assert_eq!(c.state, PsrState::Entering);
    let p = c.advance(PsrEvent::FrameLock).unwrap();
    assert_eq!(c.state, PsrState::Active);
    // PSR2 keeps the link up (no MainLinkOff on entry).
    assert_eq!(p.len, 0);
    let bad_caps = PsrCaps {
        psr_supported: false,
        su_granularity_required: false,
        su_y_coord_required: false,
    };
    let mut c2 = PsrController::new(bad_caps);
    assert_eq!(
        c2.advance(PsrEvent::Enable(PsrMode::Psr1)),
        Err(PsrError::CapsUnsupported)
    );
    let mut c3 = PsrController::new(PsrCaps {
        psr_supported: true,
        su_granularity_required: false,
        su_y_coord_required: false,
    });
    assert_eq!(
        c3.advance(PsrEvent::Enable(PsrMode::Psr2SelectiveUpdate)),
        Err(PsrError::CapsUnsupported)
    );
    // PSR1 parks the link off after capture.
    let mut c4 = PsrController::new(PsrCaps {
        psr_supported: true,
        su_granularity_required: false,
        su_y_coord_required: false,
    });
    c4.advance(PsrEvent::Enable(PsrMode::Psr1)).unwrap();
    let pe = c4.advance(PsrEvent::FrameLock).unwrap();
    assert_eq!(pe.ops[0], Some(PsrOp::MainLinkOff));
}

#[test]
fn psr_dirty_rect_selective_vs_exit() {
    let caps = PsrCaps {
        psr_supported: true,
        su_granularity_required: true,
        su_y_coord_required: true,
    };
    let mut c = PsrController::new(caps);
    c.advance(PsrEvent::Enable(PsrMode::Psr2SelectiveUpdate))
        .unwrap();
    c.advance(PsrEvent::FrameLock).unwrap();
    // Small dirty rect -> selective update, stays Active.
    let p = c
        .advance(PsrEvent::DirtyRect(dirty(10, 20, 320, 200)))
        .unwrap();
    assert_eq!(c.state, PsrState::Active);
    assert_eq!(
        p.ops[0],
        Some(PsrOp::SelectiveUpdate {
            x: 10,
            y: 20,
            w: 320,
            h: 200
        })
    );
    // Empty rect -> no-op.
    let p0 = c.advance(PsrEvent::DirtyRect(dirty(0, 0, 0, 0))).unwrap();
    assert_eq!(p0.len, 0);
    // Full update -> exit with link-on + fast retrain.
    let p2 = c.advance(PsrEvent::FullUpdate).unwrap();
    assert_eq!(c.state, PsrState::Exiting);
    assert_eq!(p2.ops[0], Some(PsrOp::MainLinkOn));
    assert_eq!(p2.ops[1], Some(PsrOp::FastRetrain));
    // Re-lock re-enters Active; disable always lands Inactive.
    c.advance(PsrEvent::FrameLock).unwrap();
    assert_eq!(c.state, PsrState::Active);
    c.advance(PsrEvent::Disable).unwrap();
    assert_eq!(c.state, PsrState::Inactive);
    // Link lost from anywhere recovers the main link.
    c.advance(PsrEvent::Enable(PsrMode::Psr1)).unwrap();
    let pl = c.advance(PsrEvent::LinkLost).unwrap();
    assert_eq!(c.state, PsrState::Inactive);
    assert_eq!(pl.ops[0], Some(PsrOp::MainLinkOn));
    // Determinism.
    let mut d1 = PsrController::new(caps);
    let mut d2 = PsrController::new(caps);
    d1.advance(PsrEvent::Enable(PsrMode::Psr1)).unwrap();
    d2.advance(PsrEvent::Enable(PsrMode::Psr1)).unwrap();
    let mut e1 = [0u8; 64];
    let mut e2 = [0u8; 64];
    let q1 = d1.advance(PsrEvent::FrameLock).unwrap();
    let q2 = d2.advance(PsrEvent::FrameLock).unwrap();
    let n1 = encode_psr_plan(&q1, &mut e1);
    let n2 = encode_psr_plan(&q2, &mut e2);
    assert_eq!(n1, n2);
    assert_eq!(&e1[..n1], &e2[..n2]);
}

#[test]
fn backlight_clamp_ramp_guard() {
    assert_eq!(
        validate_brightness(100_001),
        Err(BacklightError::OutOfRange)
    );
    assert_eq!(validate_brightness(100_000).unwrap().millipercent, 100_000);
    assert_eq!(
        brightness_nits(validate_brightness(50_000).unwrap(), 400),
        200
    );
    // 0 -> 100_000 in 25_000 steps: 4 monotone SetLevels ending exactly.
    let p = plan_brightness_ramp(0, 100_000, 25_000).unwrap();
    assert_eq!(p.len, 4);
    assert_eq!(
        p.ops[3],
        Some(BacklightOp::SetLevel {
            millipercent: 100_000
        })
    );
    // Down-ramp monotone decreasing.
    let d = plan_brightness_ramp(100_000, 0, 40_000).unwrap();
    assert_eq!(d.len, 3);
    // Zero step can never converge.
    assert_eq!(
        plan_brightness_ramp(0, 10_000, 0),
        Err(BacklightError::ZeroStep)
    );
    // Equal endpoints: empty plan, still valid.
    assert_eq!(plan_brightness_ramp(5_000, 5_000, 1_000).unwrap().len, 0);
    // Determinism.
    let mut e1 = [0u8; 128];
    let mut e2 = [0u8; 128];
    let n1 = encode_backlight_plan(&p, &mut e1);
    let n2 = encode_backlight_plan(&plan_brightness_ramp(0, 100_000, 25_000).unwrap(), &mut e2);
    assert_eq!(n1, n2);
    assert_eq!(&e1[..n1], &e2[..n2]);
}

#[test]
fn edp_pbn_spot_check() {
    // 1080p60 eDP SST over HBR2 x4 fits in a handful of slots.
    let pbn = stream_pbn_edp(148_500, 24, LinkRate::Hbr2, 4, false);
    assert!((1..=63).contains(&pbn));
    assert_eq!(
        stream_pbn_edp(148_500, 24, LinkRate::Hbr2, 0, false),
        u64::MAX
    );
}
