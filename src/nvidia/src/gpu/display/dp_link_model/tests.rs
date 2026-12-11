//! Tests for `dp_link_model` (`[A]` hand-built vectors, no VM/H).
use super::super::mode_list;
use super::*;

fn dpcd_caps(rate_code: u8, lanes: u8) -> [u8; DPCD_SET_POWER + 1] {
    // [A] Hand-built receiver-cap block from the DPCD layout.
    // Sized to the full DPCD space so absolute addresses stay in bounds.
    let mut d = [0u8; DPCD_SET_POWER + 1];
    d[DPCD_REV] = 0x14;
    d[DPCD_MAX_LINK_RATE] = rate_code;
    d[DPCD_MAX_LANE_COUNT] = lanes | DPCD_ENHANCED_FRAME_CAP | DPCD_TPS3_SUPPORTED;
    d[DPCD_MAX_DOWNSPREAD_TPS4] = DPCD_TPS4_SUPPORTED | DPCD_MAX_DOWNSPREAD;
    d[DPCD_AUX_RD_INTERVAL] = 0x01;
    // Lane status: all done + aligned.
    d[DPCD_LANE_STATUS_BASE] = 0x77;
    d[DPCD_LANE_STATUS_BASE + 1] = 0x77;
    d[DPCD_LANE_ALIGN_STATUS] = DPCD_INTERLANE_ALIGN_DONE;
    // Power on.
    d[DPCD_SET_POWER] = DPCD_SET_POWER_D0;
    // Fix the checksum? DPCD has no checksum; nothing to do.
    d
}

#[test]
fn receiver_caps_decode() {
    let d = dpcd_caps(0x1e, 4);
    let caps = parse_receiver_caps(&d).unwrap();
    assert_eq!(caps.dpcd_rev, 0x14);
    assert_eq!(caps.max_rate, LinkRate::Hbr3);
    assert_eq!(caps.max_lanes, 4);
    assert!(caps.enhanced_framing);
    assert!(caps.tps3);
    assert!(caps.tps4);
    assert_eq!(caps.aux_interval_us, AUX_RD_INTERVAL_US);
    // Bad lane count and bad rate rejected.
    let mut bad = d;
    bad[DPCD_MAX_LANE_COUNT] = 0x03;
    assert_eq!(
        parse_receiver_caps(&bad),
        Err(DpcdError::BadLaneCount {
            offset: DPCD_MAX_LANE_COUNT
        })
    );
    let mut bad_rate = d;
    bad_rate[DPCD_MAX_LINK_RATE] = 0x42;
    assert!(parse_receiver_caps(&bad_rate).is_err());
    // Truncated block fails closed at the first missing address (0x00E).
    assert_eq!(
        parse_receiver_caps(&d[..10]),
        Err(DpcdError::ShortBlock {
            offset: DPCD_AUX_RD_INTERVAL
        })
    );
}

#[test]
fn lane_status_and_adjust_decode() {
    let d = dpcd_caps(0x14, 4);
    let view = parse_lane_status(&d, 4).unwrap();
    assert_eq!(view.cr_done_mask, 0x0f);
    assert_eq!(view.eq_done_mask, 0x0f);
    assert!(view.interlane_align);
    // Adjust: lane 0 nibble requests VS=0 with the max-swing flag.
    let mut a = [0u8; DPCD_ADJUST_REQUEST_BASE + 2];
    a[DPCD_ADJUST_REQUEST_BASE] = 0x24; // lane1: max_vs + vs=... lane0 nibble 0x4? lane0: vs=0,max_vs
    let adj0 = parse_adjust(&a, 0).unwrap();
    assert_eq!(adj0.vs, 0);
    assert!(adj0.max_vs);
    assert!(parse_adjust(&a, 4).is_err());
    assert!(parse_lane_status(&a, 3).is_err());
}

#[test]
fn hbr2_1080p60_first_try() {
    // [A] 1080p60 (148.5 MHz) at HBR2 x4 succeeds on the first CR+EQ pass.
    let cfg = TrainConfig {
        rate: LinkRate::Hbr2,
        lanes: 4,
    };
    let samples = [StatusSample::all_done(), StatusSample::all_done()];
    let (outcome, log) = run_training(cfg, LinkRate::Hbr3, &samples, 0);
    assert_eq!(outcome, TrainOutcome::Done { config: cfg });
    assert!(log.len >= 4);
    // Deterministic bytes.
    let mut e1 = [0u8; 512];
    let mut e2 = [0u8; 512];
    let (_, log2) = run_training(cfg, LinkRate::Hbr3, &samples, 0);
    let n1 = encode_log(&log, &mut e1);
    let n2 = encode_log(&log2, &mut e2);
    assert_eq!(n1, n2);
    assert_eq!(&e1[..n1], &e2[..n2]);
}

#[test]
fn uhbr4k_4k60_hbr3_first_try() {
    // [A] 4K60 (594 MHz) needs HBR3 x4 and trains first try.
    let need = required_mbps(594_000, 24);
    assert!(available_mbps(LinkRate::Hbr3, 4) >= need);
    let cfg = TrainConfig {
        rate: LinkRate::Hbr3,
        lanes: 4,
    };
    let samples = [StatusSample::all_done(), StatusSample::all_done()];
    let (outcome, _) = run_training(cfg, LinkRate::Hbr3, &samples, 4000);
    assert_eq!(outcome, TrainOutcome::Done { config: cfg });
}

#[test]
fn cr_fail_falls_back_to_lower_rate() {
    // CR stuck with swing maxed at HBR3 x4 -> fallback to HBR2 x4.
    let cfg = TrainConfig {
        rate: LinkRate::Hbr3,
        lanes: 4,
    };
    let samples = [StatusSample::cr_max_vs()];
    let (outcome, log) = run_training(cfg, LinkRate::Hbr3, &samples, 0);
    assert_eq!(
        outcome,
        TrainOutcome::Fallback {
            config: TrainConfig {
                rate: LinkRate::Hbr2,
                lanes: 4
            }
        }
    );
    let mut saw_fallback = false;
    let mut i = 0;
    while i < log.len {
        if let Some(TrainOp::Fallback { .. }) = log.ops[i] {
            saw_fallback = true;
        }
        i += 1;
    }
    assert!(saw_fallback);
}

#[test]
fn eq_fail_reduces_lanes() {
    // CR passes, EQ never completes (5 loops) at 4 lanes -> 2 lanes.
    let cfg = TrainConfig {
        rate: LinkRate::Hbr2,
        lanes: 4,
    };
    let samples = [
        StatusSample::all_done(),
        StatusSample::eq_progress(),
        StatusSample::eq_progress(),
        StatusSample::eq_progress(),
        StatusSample::eq_progress(),
        StatusSample::eq_progress(),
    ];
    let (outcome, _) = run_training(cfg, LinkRate::Hbr3, &samples, 0);
    assert_eq!(
        outcome,
        TrainOutcome::Fallback {
            config: TrainConfig {
                rate: LinkRate::Hbr2,
                lanes: 2
            }
        }
    );
}

#[test]
fn all_fail_link_failed() {
    // RBR x1 with maxed swing and no progress -> LinkFailed.
    let cfg = TrainConfig {
        rate: LinkRate::Rbr,
        lanes: 1,
    };
    let samples = [StatusSample::cr_max_vs()];
    let (outcome, _) = run_training(cfg, LinkRate::Hbr3, &samples, 0);
    assert_eq!(outcome, TrainOutcome::LinkFailed);
}

#[test]
fn bandwidth_math() {
    // 1080p60 fits in HBR x1 (2.16 Gbps >= 3.56? no) -> picks HBR2 x1 or HBR x2.
    let need_1080 = required_mbps(148_500, 24);
    assert_eq!(need_1080, 3564);
    let pick = choose_link(148_500, 24, LinkRate::Hbr3, 4).unwrap();
    assert!(available_mbps(pick.0, pick.1) >= need_1080);
    // 4K60 on RBR x1 is impossible.
    let need_4k = required_mbps(594_000, 24);
    assert!(available_mbps(LinkRate::Rbr, 1) < need_4k);
    assert_eq!(choose_link(594_000, 24, LinkRate::Rbr, 1), None);
    // ...but fits at HBR2 x4 (17.28 Gbps >= 14.26 Gbps).
    let pick4k = choose_link(594_000, 24, LinkRate::Hbr3, 4).unwrap();
    assert_eq!(pick4k, (LinkRate::Hbr2, 4));
    // mode_list cross-check: 1920x1080@60 VIC-16 timing trains at HBR2 x4.
    assert_eq!(mode_list::vic_timing(16).unwrap().0, 1920);
}

#[test]
fn truncated_dpcd_fails_closed() {
    // [A] Every truncated length fails closed, never panics.
    let full = dpcd_caps(0x1e, 4);
    let mut len = 0usize;
    while len <= 256 {
        let take = if len < 256 { len } else { 256 };
        if len < 15 {
            assert!(parse_receiver_caps(&full[..take]).is_err());
        }
        if len < 0x205 {
            assert!(parse_lane_status(&full[..take.min(0x205)], 4).is_err());
        }
        len += 1;
    }
    assert!(parse_adjust(&full[..10], 0).is_err());
}

#[test]
fn hpd_rules() {
    // Long pulse always reprobes.
    assert_eq!(handle_hpd(HpdEvent::LongPulse, false), HpdAction::Reprobe);
    assert_eq!(handle_hpd(HpdEvent::LongPulse, true), HpdAction::Reprobe);
    // Short pulse + link-status-updated -> retrain.
    assert_eq!(
        handle_hpd(HpdEvent::ShortPulse { irq_vector: 0 }, true),
        HpdAction::Retrain
    );
    // Automated-test and CP-only IRQs are ignored (no link update).
    assert_eq!(
        handle_hpd(
            HpdEvent::ShortPulse {
                irq_vector: DPCD_IRQ_AUTOMATED_TEST
            },
            false
        ),
        HpdAction::Ignore
    );
    assert_eq!(
        handle_hpd(
            HpdEvent::ShortPulse {
                irq_vector: DPCD_IRQ_CP_IRQ
            },
            false
        ),
        HpdAction::Ignore
    );
    // Idle short pulse ignored.
    assert_eq!(
        handle_hpd(HpdEvent::ShortPulse { irq_vector: 0 }, false),
        HpdAction::Ignore
    );
}
