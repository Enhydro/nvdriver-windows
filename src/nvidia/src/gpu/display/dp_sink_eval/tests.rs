//! Host tests for `dp_sink_eval` (`[A]` vectors + seeded byte fuzz,
//! no VM/HW). Every test proves one lib-order rule: status bit meaning,
//! adjust nibble packing, active-lane masking, completion predicates, and
//! fail-closed drive-level decisions.

use super::{
    decode_adjust_request, decode_lane_status, eval_cr_done, eval_eq_done, next_drive_levels,
    MAX_DRIVE_LEVEL, MAX_SINK_LANES,
};

#[test]
fn status_bits_follow_lib_order() {
    // [A] Lanes 0-1 fully trained (0x77), lanes 2-3 idle, align set.
    let st = decode_lane_status(&[0x77, 0x00, 0x01]);
    assert!(eval_cr_done(&st, 2));
    assert!(eval_eq_done(&st, 2));
    assert!(!eval_cr_done(&st, 4));
    assert!(!eval_eq_done(&st, 4));
    // Inactive lanes never vote: 1-lane link reads lane 0 only.
    assert!(eval_cr_done(&st, 1));
    assert!(eval_eq_done(&st, 1));
}

#[test]
fn cr_without_eq_is_not_eq_done() {
    // [A] CR bits only (0x11), no EQ/lock/align: CR passes, EQ fails.
    let st = decode_lane_status(&[0x11, 0x11, 0x00]);
    assert!(eval_cr_done(&st, 4));
    assert!(!eval_eq_done(&st, 4));
    // Same bytes with align set still fail (EQ/symbol bits missing).
    let st2 = decode_lane_status(&[0x11, 0x11, 0x01]);
    assert!(!eval_eq_done(&st2, 4));
}

#[test]
fn align_bit_gates_eq() {
    // [A] All lanes CR+EQ+lock (0x77/0x77) but align clear: EQ fails.
    let st = decode_lane_status(&[0x77, 0x77, 0x00]);
    assert!(eval_cr_done(&st, 4));
    assert!(!eval_eq_done(&st, 4));
    let st_ok = decode_lane_status(&[0x77, 0x77, 0x01]);
    assert!(eval_eq_done(&st_ok, 4));
}

#[test]
fn bad_lane_counts_fail_closed() {
    let st = decode_lane_status(&[0x77, 0x77, 0x01]);
    assert!(!eval_cr_done(&st, 0));
    assert!(!eval_eq_done(&st, 0));
    assert!(!eval_cr_done(&st, 5));
    assert!(!eval_eq_done(&st, 9));
    // 3-lane check reads lanes 0..2 only.
    assert!(eval_cr_done(&st, 3));
}

#[test]
fn post_lt_in_progress_bit_decodes() {
    // [A] 0x204 bit1 = POST_LT_ADJ_REQ_IN_PROGRESS (dpcd.h:674), bit0 =
    // interlane align: the two bits decode independently.
    let st = decode_lane_status(&[0x77, 0x77, 0x03]);
    assert!(st.post_lt_adj_req_in_progress);
    assert!(st.interlane_align_done);
    let st = decode_lane_status(&[0x77, 0x77, 0x01]);
    assert!(!st.post_lt_adj_req_in_progress);
    assert!(st.interlane_align_done);
    let st = decode_lane_status(&[0x77, 0x77, 0x02]);
    assert!(st.post_lt_adj_req_in_progress);
    assert!(!st.interlane_align_done);
    let st = decode_lane_status(&[0x77, 0x77, 0x00]);
    assert!(!st.post_lt_adj_req_in_progress);
    assert!(!st.interlane_align_done);
}

#[test]
fn adjust_nibbles_follow_lib_packing() {
    // [A] Byte0 0x65: lane0 VS=1 PE=1, lane1 VS=2 PE=1.
    // Byte1 0x1B: lane2 VS=3 PE=2, lane3 VS=1 PE=0.
    // (dpcd.h LANEX_DRIVE_CURRENT 1:0 / PREEMPHASIS 3:2, odd lane 5:4/7:6;
    // identical in nouveau dp.h LS06_* 0x03/0x0c/0x30/0xc0.)
    let req = decode_adjust_request(&[0x65, 0x1b]);
    assert_eq!(req.vs, [1, 2, 3, 1]);
    assert_eq!(req.pe, [1, 1, 2, 0]);
}

#[test]
fn drive_levels_follow_requests_and_detect_no_progress() {
    // [A] Fresh link: requests become the programmed levels, changed.
    let req = decode_adjust_request(&[0x65, 0x1b]);
    let cur_vs = [0u8; MAX_SINK_LANES];
    let cur_pe = [0u8; MAX_SINK_LANES];
    let next = next_drive_levels(&req, 4, cur_vs, cur_pe);
    assert_eq!(next.vs, [1, 2, 3, 1]);
    assert_eq!(next.pe, [1, 1, 2, 0]);
    assert!(!next.unchanged);
    // Re-applying the same request changes nothing: caller counts this
    // round against the same-level retry bound (fail-closed on exhaustion).
    let again = next_drive_levels(&req, 4, next.vs, next.pe);
    assert!(again.unchanged);
    assert_eq!((again.vs, again.pe), (next.vs, next.pe));
    // Inactive lanes keep their current levels.
    let partial = next_drive_levels(&req, 1, cur_vs, cur_pe);
    assert_eq!(partial.vs, [1, 0, 0, 0]);
    assert_eq!(partial.pe, [1, 0, 0, 0]);
}

#[test]
fn rail_requests_clamp_and_stick() {
    // [A] Sink asks rail (3,3) everywhere from rail: nothing to program.
    let req = decode_adjust_request(&[0xff, 0xff]);
    assert_eq!(req.vs, [3, 3, 3, 3]);
    assert_eq!(req.pe, [3, 3, 3, 3]);
    let at_rail = next_drive_levels(&req, 4, [3; MAX_SINK_LANES], [3; MAX_SINK_LANES]);
    assert!(at_rail.unchanged);
}

#[test]
fn byte_fuzz_never_panics_and_matches_bits() {
    // [A] Seeded byte fuzz over status/adjust/lanes: decode never panics,
    // levels stay on the 2-bit rail, and eval_cr agrees with an
    // independent bit check.
    let mut seed: u64 = 0x51A8_3117;
    let mut next_u8 = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 32) as u8
    };
    let mut i = 0;
    while i < 512 {
        let raw = [next_u8(), next_u8(), next_u8()];
        let adj = [next_u8(), next_u8()];
        let lanes = next_u8() % 6;
        let st = decode_lane_status(&raw);
        let req = decode_adjust_request(&adj);
        let mut lane = 0;
        while lane < MAX_SINK_LANES {
            match (req.vs.get(lane), req.pe.get(lane)) {
                (Some(&v), Some(&p)) => {
                    assert!(v <= MAX_DRIVE_LEVEL && p <= MAX_DRIVE_LEVEL);
                }
                _ => break,
            }
            lane += 1;
        }
        // Independent bit check for eval_cr.
        let mut expect = lanes > 0 && lanes <= 4;
        lane = 0;
        while lane < (lanes as usize) && (lanes as usize) <= MAX_SINK_LANES {
            let byte = match raw.get(lane / 2) {
                Some(&b) => b,
                None => break,
            };
            let bit = if lane % 2 == 0 {
                byte & 0x01
            } else {
                (byte >> 4) & 0x01
            };
            if bit == 0 {
                expect = false;
            }
            lane += 1;
        }
        assert_eq!(eval_cr_done(&st, lanes), expect);
        // Independent bit check for the post-LT in-progress flag (0x204.1).
        assert_eq!(st.post_lt_adj_req_in_progress, raw[2] & 0x02 != 0);
        assert_eq!(st.interlane_align_done, raw[2] & 0x01 != 0);
        // Drive decision is total and rail-clamped.
        let dl = next_drive_levels(&req, lanes, [0; MAX_SINK_LANES], [0; MAX_SINK_LANES]);
        lane = 0;
        while lane < MAX_SINK_LANES {
            match (dl.vs.get(lane), dl.pe.get(lane)) {
                (Some(&v), Some(&p)) => {
                    assert!(v <= MAX_DRIVE_LEVEL && p <= MAX_DRIVE_LEVEL);
                }
                _ => break,
            }
            lane += 1;
        }
        i += 1;
    }
}

#[test]
fn adjust_max_bit_positions_are_not_fields() {
    // [A] Hardening: even with every bit set, only the 2+2 VS/PE fields
    // decode (upper nibble bits are not VS/PE; there are no MAX flags in
    // the adjust bytes per dpcd.h/nouveau dp.h — rail is detected by the
    // driver, not read here).
    let req = decode_adjust_request(&[0xff, 0xff]);
    assert_eq!(req.vs, [3, 3, 3, 3]);
    assert_eq!(req.pe, [3, 3, 3, 3]);
    // Bits at VESA-style MAX positions decode as ordinary VS/PE bits
    // under the open-header 2+2 layout (0x04: lane0 PE bit0 set;
    // 0x20: lane3 VS bit1 set) — never as MAX flags.
    let req2 = decode_adjust_request(&[0x04, 0x20]);
    assert_eq!(req2.vs, [0, 0, 0, 2]);
    assert_eq!(req2.pe, [1, 0, 0, 0]);
}
