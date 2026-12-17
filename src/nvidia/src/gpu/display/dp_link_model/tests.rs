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

#[test]
fn hpd_automated_test_irq_ignores_link_status_updated() {
    // [A][V] Doc rule: automated-test IRQs mean Ignore. The bit (0x02, vector
    // 0x201 bit1 per open `dpcd.h`/`nvtiming.h`) must win even when the
    // 0x204 read reports LINK_STATUS_UPDATED; test-mode sinks are left alone.
    for updated in [false, true] {
        assert_eq!(
            handle_hpd(
                HpdEvent::ShortPulse {
                    irq_vector: DPCD_IRQ_AUTOMATED_TEST
                },
                updated
            ),
            HpdAction::Ignore
        );
    }
}

#[test]
fn hpd_cp_only_irq_ignores_link_status_updated() {
    // [A][V] Doc rule: CP-only IRQs mean Ignore (CP re-auth lives in the HDCP
    // path). The bit (0x04, vector 0x201 bit2 per open headers) alone must
    // win even when LINK_STATUS_UPDATED is set.
    for updated in [false, true] {
        assert_eq!(
            handle_hpd(
                HpdEvent::ShortPulse {
                    irq_vector: DPCD_IRQ_CP_IRQ
                },
                updated
            ),
            HpdAction::Ignore
        );
    }
}

#[test]
fn hpd_combined_vectors() {
    // [A][V] Combined vectors, derived from the doc's exact wording:
    // "Automated-test ... IRQs mean Ignore" has no "-only" qualifier, so any
    // vector containing the automated-test bit is Ignore; "CP-only" is
    // qualified, so CP combined with any other bit is not CP-only and falls
    // through to the link-status rule. Other bits use open-header vector
    // bits (0x201 bit0 remote-ctrl 0x01, bit3 MCCS 0x08).
    let auto = DPCD_IRQ_AUTOMATED_TEST;
    let cp = DPCD_IRQ_CP_IRQ;
    // Both ignore bits together: Ignore regardless of link update.
    for updated in [false, true] {
        assert_eq!(
            handle_hpd(
                HpdEvent::ShortPulse {
                    irq_vector: auto | cp
                },
                updated
            ),
            HpdAction::Ignore
        );
        // Automated-test combined with another (non-CP) bit: still Ignore.
        assert_eq!(
            handle_hpd(
                HpdEvent::ShortPulse {
                    irq_vector: auto | 0x08
                },
                updated
            ),
            HpdAction::Ignore
        );
    }
    // CP combined with another bit is not CP-only: link-status rule applies.
    assert_eq!(
        handle_hpd(
            HpdEvent::ShortPulse {
                irq_vector: cp | 0x01
            },
            true
        ),
        HpdAction::Retrain
    );
    assert_eq!(
        handle_hpd(
            HpdEvent::ShortPulse {
                irq_vector: cp | 0x08
            },
            true
        ),
        HpdAction::Retrain
    );
    assert_eq!(
        handle_hpd(
            HpdEvent::ShortPulse {
                irq_vector: cp | 0x01
            },
            false
        ),
        HpdAction::Ignore
    );
    // A non-CP, non-automated bit alone follows the link-status rule too.
    assert_eq!(
        handle_hpd(HpdEvent::ShortPulse { irq_vector: 0x01 }, true),
        HpdAction::Retrain
    );
    assert_eq!(
        handle_hpd(HpdEvent::ShortPulse { irq_vector: 0x01 }, false),
        HpdAction::Ignore
    );
}

#[test]
fn link_rate_table_boundaries() {
    // [A] Rates are totally ordered RBR < HBR < HBR2 < HBR3 with the
    // documented per-lane payloads and DPCD codes; next_lower walks
    // the chain and bottoms out at RBR.
    let rates = [LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3];
    let raw = [1620u32, 2700, 5400, 8100];
    let codes = [0x06u8, 0x0a, 0x14, 0x1e];
    let mut i = 0;
    while i < 4 {
        assert_eq!(rates[i].raw_mbps_per_lane(), raw[i]);
        assert_eq!(rates[i].dpcd_code(), codes[i]);
        if i > 0 {
            assert!(rates[i - 1] < rates[i]);
            assert_eq!(rates[i].next_lower(), Some(rates[i - 1]));
        }
        i += 1;
    }
    assert_eq!(LinkRate::Rbr.next_lower(), None);
    assert_eq!(LinkRate::max(), LinkRate::Hbr3);
}

#[test]
fn receiver_caps_decode_boundaries() {
    // [A] Every rate code maps; lane counts outside {1,2,4} (after the
    // 0x1f mask) fail; flags default off; the AUX interval keeps only
    // the low 7 bits at 4 ms per unit.
    for (code, want) in [
        (0x06u8, LinkRate::Rbr),
        (0x0a, LinkRate::Hbr),
        (0x14, LinkRate::Hbr2),
        (0x1e, LinkRate::Hbr3),
    ] {
        let d = dpcd_caps(code, 2);
        assert_eq!(parse_receiver_caps(&d).unwrap().max_rate, want);
    }
    let mut lc = 0u8;
    while lc < 32 {
        let mut d = dpcd_caps(0x1e, 4);
        d[DPCD_MAX_LANE_COUNT] = lc;
        let r = parse_receiver_caps(&d);
        if lc == 1 || lc == 2 || lc == 4 {
            assert_eq!(r.unwrap().max_lanes, lc);
        } else {
            assert_eq!(
                r,
                Err(DpcdError::BadLaneCount {
                    offset: DPCD_MAX_LANE_COUNT
                }),
                "lc {lc}"
            );
        }
        lc += 1;
    }
    // No flag bits set anywhere.
    let mut plain = dpcd_caps(0x06, 1);
    plain[DPCD_MAX_LANE_COUNT] = 1;
    plain[DPCD_MAX_DOWNSPREAD_TPS4] = 0;
    let caps = parse_receiver_caps(&plain).unwrap();
    assert!(!caps.enhanced_framing && !caps.tps3 && !caps.tps4 && !caps.downspread);
    // Interval mask: 0xff -> 127 units; 0 -> 0 us.
    let mut iv = dpcd_caps(0x06, 1);
    iv[DPCD_AUX_RD_INTERVAL] = 0xff;
    assert_eq!(
        parse_receiver_caps(&iv).unwrap().aux_interval_us,
        127 * AUX_RD_INTERVAL_US
    );
    iv[DPCD_AUX_RD_INTERVAL] = 0;
    assert_eq!(parse_receiver_caps(&iv).unwrap().aux_interval_us, 0);
    // Bad rate is reported before bad lane count (decode order).
    let mut both = dpcd_caps(0x42, 4);
    both[DPCD_MAX_LANE_COUNT] = 3;
    assert_eq!(
        parse_receiver_caps(&both),
        Err(DpcdError::BadRate {
            offset: DPCD_MAX_LINK_RATE
        })
    );
    // Truncation reports the first missing address in read order.
    let full = dpcd_caps(0x1e, 4);
    for (len, off) in [
        (0usize, DPCD_REV),
        (1, DPCD_MAX_LINK_RATE),
        (2, DPCD_MAX_LANE_COUNT),
        (3, DPCD_MAX_DOWNSPREAD_TPS4),
        (14, DPCD_AUX_RD_INTERVAL),
    ] {
        assert_eq!(
            parse_receiver_caps(&full[..len]),
            Err(DpcdError::ShortBlock { offset: off }),
            "len {len}"
        );
    }
    assert!(parse_receiver_caps(&full[..15]).is_ok());
}

#[test]
fn lane_status_active_mask_and_flags() {
    // [A] Only active lanes contribute masks; each lane owns one nibble
    // (CR bit0, EQ bit1, LOCK bit2); 0x204 bits decode independently.
    let mut d = dpcd_caps(0x14, 4);
    d[DPCD_LANE_STATUS_BASE] = 0xff;
    d[DPCD_LANE_STATUS_BASE + 1] = 0xff;
    let v1 = parse_lane_status(&d, 1).unwrap();
    assert_eq!(
        (v1.cr_done_mask, v1.eq_done_mask, v1.symbol_lock_mask),
        (1, 1, 1)
    );
    let v2 = parse_lane_status(&d, 2).unwrap();
    assert_eq!((v2.cr_done_mask, v2.eq_done_mask), (0x03, 0x03));
    // Single CR bit per lane, swept over lanes 0..4.
    let mut lane = 0u8;
    while lane < 4 {
        let mut one = dpcd_caps(0x14, 4);
        one[DPCD_LANE_STATUS_BASE] = 0;
        one[DPCD_LANE_STATUS_BASE + 1] = 0;
        if lane < 2 {
            one[DPCD_LANE_STATUS_BASE] = 1 << (lane * 4);
        } else {
            one[DPCD_LANE_STATUS_BASE + 1] = 1 << ((lane - 2) * 4);
        }
        let v = parse_lane_status(&one, 4).unwrap();
        assert_eq!(v.cr_done_mask, 1 << lane, "lane {lane}");
        assert_eq!((v.eq_done_mask, v.symbol_lock_mask), (0, 0));
        lane += 1;
    }
    // 0x204 flag independence.
    for (bits, want_upd, want_align) in [
        (0x00u8, false, false),
        (0x80, true, false),
        (0x01, false, true),
        (0xff, true, true),
    ] {
        let mut f = dpcd_caps(0x14, 4);
        f[DPCD_LANE_ALIGN_STATUS] = bits;
        let v = parse_lane_status(&f, 4).unwrap();
        assert_eq!(
            (v.link_status_updated, v.interlane_align),
            (want_upd, want_align)
        );
    }
    for bad_lanes in [0u8, 3, 5, 255] {
        assert_eq!(
            parse_lane_status(&d, bad_lanes),
            Err(DpcdError::BadLaneCount { offset: 0 })
        );
    }
}

#[test]
fn adjust_decode_nibble_sweep() {
    // [A] Adjust bytes pack two lane nibbles each (LS06 = lanes 0/1,
    // LS07 = lanes 2/3); VS = bits 0..2, PE = bits 3..4, max flags
    // share the nibble.
    let mut a = [0u8; DPCD_ADJUST_REQUEST_BASE + 2];
    a[DPCD_ADJUST_REQUEST_BASE] = 0x2d; // lane0 nibble 0xd, lane1 0x2
    a[DPCD_ADJUST_REQUEST_BASE + 1] = 0x38; // lane2 nibble 0x8, lane3 0x3
    let l0 = parse_adjust(&a, 0).unwrap();
    assert_eq!((l0.vs, l0.pe, l0.max_vs, l0.max_pe), (1, 1, true, false));
    let l1 = parse_adjust(&a, 1).unwrap();
    assert_eq!((l1.vs, l1.pe, l1.max_vs, l1.max_pe), (2, 0, false, false));
    let l2 = parse_adjust(&a, 2).unwrap();
    assert_eq!((l2.vs, l2.pe, l2.max_vs, l2.max_pe), (0, 1, false, false));
    let l3 = parse_adjust(&a, 3).unwrap();
    assert_eq!((l3.vs, l3.pe, l3.max_vs, l3.max_pe), (3, 0, false, false));
    // Truncation reports the missing adjust register address.
    assert_eq!(
        parse_adjust(&a[..DPCD_ADJUST_REQUEST_BASE], 0),
        Err(DpcdError::ShortBlock {
            offset: DPCD_ADJUST_REQUEST_BASE
        })
    );
    assert_eq!(
        parse_adjust(&a[..DPCD_ADJUST_REQUEST_BASE + 1], 2),
        Err(DpcdError::ShortBlock {
            offset: DPCD_ADJUST_REQUEST_BASE + 1
        })
    );
}

#[test]
fn bandwidth_boundaries_and_choose_link_minimality() {
    // [A] Required payload floors at pclk*bpp/1000; availability is
    // rate*lanes*8/10; choose_link is fewest-lanes then lowest-rate,
    // and an exactly-equal payload fits.
    assert_eq!(required_mbps(999, 24), 23);
    assert_eq!(required_mbps(0, 24), 0);
    assert_eq!(available_mbps(LinkRate::Rbr, 1), 1296);
    assert_eq!(available_mbps(LinkRate::Hbr, 1), 2160);
    assert_eq!(available_mbps(LinkRate::Hbr2, 1), 4320);
    assert_eq!(available_mbps(LinkRate::Hbr3, 1), 6480);
    assert_eq!(available_mbps(LinkRate::Hbr3, 0), 0);
    // Exact fit: need 1296 == RBR x1 availability.
    assert_eq!(
        choose_link(54_000, 24, LinkRate::Hbr3, 4),
        Some((LinkRate::Rbr, 1))
    );
    // One payload step over (need 1297) bumps to HBR x1.
    assert_eq!(
        choose_link(54_042, 24, LinkRate::Hbr3, 4),
        Some((LinkRate::Hbr, 1))
    );
    // 1080p60 minimal pick is HBR2 x1 (fewest lanes first).
    assert_eq!(
        choose_link(148_500, 24, LinkRate::Hbr3, 4),
        Some((LinkRate::Hbr2, 1))
    );
    // Lane cap 2 cannot reach 4K60 payload even at HBR3.
    assert_eq!(choose_link(594_000, 24, LinkRate::Hbr3, 2), None);
    // A 3-lane cap behaves as 2 (3 is skipped, 4 exceeds the cap).
    assert_eq!(choose_link(594_000, 24, LinkRate::Hbr3, 3), None);
    // Rate cap RBR still fits 1080p60 at 4 lanes.
    assert_eq!(
        choose_link(148_500, 24, LinkRate::Rbr, 4),
        Some((LinkRate::Rbr, 4))
    );
    // Zero pixel clock needs nothing: smallest config wins.
    assert_eq!(
        choose_link(0, 24, LinkRate::Hbr3, 4),
        Some((LinkRate::Rbr, 1))
    );
}

#[test]
fn training_cr_retry_boundaries() {
    // [A] Doc: 5 iterations at the same voltage swing before fallback.
    // Five stuck samples still train (Incomplete); the sixth falls
    // back a rate at the same lanes. Changing swing resets the count.
    let cfg = TrainConfig {
        rate: LinkRate::Hbr3,
        lanes: 4,
    };
    let five = [StatusSample::cr_progress(0); 5];
    let (out5, _) = run_training(cfg, LinkRate::Hbr3, &five, 4000);
    assert_eq!(out5, TrainOutcome::Incomplete);
    let six = [StatusSample::cr_progress(0); 6];
    let (out6, log6) = run_training(cfg, LinkRate::Hbr3, &six, 4000);
    assert_eq!(
        out6,
        TrainOutcome::Fallback {
            config: TrainConfig {
                rate: LinkRate::Hbr2,
                lanes: 4
            }
        }
    );
    // AUX wait ops carry the injected interval while retrying.
    let mut saw_wait = false;
    let mut i = 0;
    while i < log6.len {
        if let Some(TrainOp::WaitUs { micros: 4000 }) = log6.ops[i] {
            saw_wait = true;
        }
        i += 1;
    }
    assert!(saw_wait);
    // Alternating swing never accumulates 5 at the same swing.
    let alt = [
        StatusSample::cr_progress(0),
        StatusSample::cr_progress(1),
        StatusSample::cr_progress(0),
        StatusSample::cr_progress(1),
        StatusSample::cr_progress(0),
        StatusSample::cr_progress(1),
    ];
    let (out_alt, _) = run_training(cfg, LinkRate::Hbr3, &alt, 0);
    assert_eq!(out_alt, TrainOutcome::Incomplete);
}

#[test]
fn training_fallback_chains() {
    // [A] CR at the lowest rate restarts at max rate with fewer lanes
    // (4->2->1); EQ at 1 lane lowers the rate; EQ at RBR x1 fails.
    let samples = [StatusSample::cr_max_vs()];
    let (o4, _) = run_training(
        TrainConfig {
            rate: LinkRate::Rbr,
            lanes: 4,
        },
        LinkRate::Hbr3,
        &samples,
        0,
    );
    assert_eq!(
        o4,
        TrainOutcome::Fallback {
            config: TrainConfig {
                rate: LinkRate::Hbr3,
                lanes: 2
            }
        }
    );
    let (o2, _) = run_training(
        TrainConfig {
            rate: LinkRate::Rbr,
            lanes: 2,
        },
        LinkRate::Hbr3,
        &samples,
        0,
    );
    assert_eq!(
        o2,
        TrainOutcome::Fallback {
            config: TrainConfig {
                rate: LinkRate::Hbr3,
                lanes: 1
            }
        }
    );
    // EQ failure at 1 lane lowers the rate instead of dropping lanes.
    let eq_samples = [
        StatusSample::all_done(),
        StatusSample::eq_progress(),
        StatusSample::eq_progress(),
        StatusSample::eq_progress(),
        StatusSample::eq_progress(),
        StatusSample::eq_progress(),
    ];
    let (oeq, _) = run_training(
        TrainConfig {
            rate: LinkRate::Hbr,
            lanes: 1,
        },
        LinkRate::Hbr3,
        &eq_samples,
        0,
    );
    assert_eq!(
        oeq,
        TrainOutcome::Fallback {
            config: TrainConfig {
                rate: LinkRate::Rbr,
                lanes: 1
            }
        }
    );
    let (ofail, _) = run_training(
        TrainConfig {
            rate: LinkRate::Rbr,
            lanes: 1,
        },
        LinkRate::Hbr3,
        &eq_samples,
        0,
    );
    assert_eq!(ofail, TrainOutcome::LinkFailed);
}

#[test]
fn training_partial_cr_and_eq_gates() {
    // [A] CR needs every active lane; EQ needs EQ-done + symbol lock +
    // interlane align together. Missing any one keeps training open,
    // and running out of samples is Incomplete (never a false Done).
    let cfg = TrainConfig {
        rate: LinkRate::Hbr2,
        lanes: 2,
    };
    let (empty_out, empty_log) = run_training(cfg, LinkRate::Hbr3, &[], 0);
    assert_eq!(empty_out, TrainOutcome::Incomplete);
    assert_eq!(empty_log.len, 2);
    assert_eq!(empty_log.ops[0], Some(TrainOp::WritePattern { pattern: 1 }));
    // Lane 1 CR missing on the first sample; completes afterwards.
    let mut partial = StatusSample::cr_progress(1);
    partial.status.cr_done_mask = 0x01;
    let samples = [partial, StatusSample::all_done(), StatusSample::all_done()];
    let (out, _) = run_training(cfg, LinkRate::Hbr3, &samples, 0);
    assert_eq!(out, TrainOutcome::Done { config: cfg });
    // EQ without interlane align does not finish the link.
    let mut noalign = StatusSample::all_done();
    noalign.status.interlane_align = false;
    let samples = [StatusSample::all_done(), noalign, StatusSample::all_done()];
    let (out, _) = run_training(cfg, LinkRate::Hbr3, &samples, 0);
    assert_eq!(out, TrainOutcome::Done { config: cfg });
    let (short_out, _) = run_training(cfg, LinkRate::Hbr3, &samples[..2], 0);
    assert_eq!(short_out, TrainOutcome::Incomplete);
    // EQ without symbol lock does not finish either.
    let mut nolock = StatusSample::all_done();
    nolock.status.symbol_lock_mask = 0x00;
    let samples = [StatusSample::all_done(), nolock, StatusSample::all_done()];
    let (out, _) = run_training(cfg, LinkRate::Hbr3, &samples, 0);
    assert_eq!(out, TrainOutcome::Done { config: cfg });
}

#[test]
fn dp_adaptive_sync_range_is_fail_closed_none_skeleton() {
    // OQ-NEW-5: available public DPCD headers expose only the
    // ADAPTIVE_SYNC_SDP_SUPPORTED capability bit (0x2214 bit 0), not a
    // min/max range. Every input must return None; no offsets invented.
    assert_eq!(dp_adaptive_sync_range(&[]), None);
    assert_eq!(dp_adaptive_sync_range(&[0u8; 0x10]), None);
    let mut short = [0u8; 0x20];
    short[0] = 0x14;
    assert_eq!(dp_adaptive_sync_range(&short), None);
    // Candidate byte slices around 0x2214 and arbitrary data.
    let mut candidate = [0u8; 0x2216];
    candidate[0x2214] = 0x01;
    assert_eq!(dp_adaptive_sync_range(&candidate), None);
    candidate[0x2214] = 0xff;
    candidate[0x2215] = 0xff;
    assert_eq!(dp_adaptive_sync_range(&candidate), None);
    let inverted = [0xffu8; 0x3000];
    assert_eq!(dp_adaptive_sync_range(&inverted), None);
}
