//! Sink-side DPCD evaluation for DP link training (pure, heap-free).
//!
//! Reusable component for G5-3's interleaved gate-5 sequence: decode raw
//! lane-status and adjust-request bytes in the open library's read order
//! (3 status bytes at `0x202`, 2 adjust bytes at `0x206`), evaluate CR/EQ
//! completion, and compute the next drive levels from the sink's requests
//! with fail-closed exhaustion. The source-side RM half (SOR programming,
//! `DP_CTRL`, pattern generation) stays outside this module by design.
//!
//! Open-source basis (clean-room; cite, never copy):
//! - Read order + status bit meaning: `fetchLinkStatusLegacy`
//!   (`dp_configcaps.cpp:1889+`) reads 3 bytes at
//!   `NV_DPCD_LANE0_1_STATUS` (`0x202`); per lane nibble bit 0 =
//!   CR done, bit 1 = channel-EQ done, bit 2 = symbol locked; byte 2
//!   (`0x204`) bit 0 = interlane-align done. Register numbers/fields:
//!   `dpcd.h:648-680` (`LANE0_1_STATUS 0x202`, `LANE_ALIGN... 0x204`,
//!   per-lane `CR_DONE 0:0`, `CHN_EQ_DONE 1:1`, `SYMBOL_LOCKED 2:2`,
//!   `INTERLANE_ALIGN_DONE 0:0`).
//! - Adjust parsing: `readTraining` (`dp_configcaps.cpp:1931+`) reads
//!   `NV_DPCD_LANE0_1_ADJUST_REQ` (`0x206`, 2 bytes); per-lane VS is
//!   bits 1:0/5:4 and PE bits 3:2/7:6 (`dpcd.h:694-697`,
//!   `LANEX_DRIVE_CURRENT 1:0`, `LANEX_PREEMPHASIS 3:2`, ...;
//!   identical layout in nouveau `dp.h`: `LS06_LANE0_VOLTAGE_SWING 0x03`,
//!   `LS06_LANE0_PRE_EMPHASIS 0x0c`, ...). NOTE: neither header defines
//!   MAX_SWING/MAX_PREEMPHASIS bits in the adjust bytes (those live in the
//!   source-written lane-set byte `0x103`, nouveau `dp.h` `LC03_*`); rail
//!   detection here is request-at-rail (requested == programmed == 3),
//!   and same-level retries are counted by the caller against the
//!   `MAX_CR_SAME_VS`-style bound — matching nouveau's `adjusts++ <= 6`
//!   (`nouveau_dp.c:321-403`, which also bounds the outer retry at < 3).
//! - The KMD executes: status poll -> completion check -> adjust read ->
//!   program requested levels (source RM step, G5-3) -> re-poll, bounded.
//! - Post-LT adjustment flag: `0x204` bit 1 =
//!   `POST_LT_ADJ_REQ_IN_PROGRESS` (`dpcd.h:674`); the sink asserts it
//!   after training when the source granted post-LT adjustment
//!   (`0x101` bit 5, `dpcd.h:403`, granted only when caps `0x002` bit 5
//!   reports support, `dpcd.h:50`).

/// Active-lane ceiling (DPCD lane counts are 1/2/4; 3 is invalid).
pub const MAX_SINK_LANES: usize = 4;
/// Drive-level rail (2-bit VS/PE fields saturate at 3).
pub const MAX_DRIVE_LEVEL: u8 = 3;

/// Decoded per-lane status for all four lanes (caller masks by the active
/// lane count when evaluating).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaneStatus {
    pub cr_done: [bool; MAX_SINK_LANES],
    pub eq_done: [bool; MAX_SINK_LANES],
    pub symbol_locked: [bool; MAX_SINK_LANES],
    pub interlane_align_done: bool,
    /// `0x204` bit 1 (`POST_LT_ADJ_REQ_IN_PROGRESS`, `dpcd.h:674`):
    /// sink wants post-LT drive-level changes (P-Spark-21).
    pub post_lt_adj_req_in_progress: bool,
}

/// Decode 3 raw status bytes (`0x202`, `0x203`, `0x204`) in lib order.
pub fn decode_lane_status(raw: &[u8; 3]) -> LaneStatus {
    let mut st = LaneStatus {
        cr_done: [false; MAX_SINK_LANES],
        eq_done: [false; MAX_SINK_LANES],
        symbol_locked: [false; MAX_SINK_LANES],
        interlane_align_done: false,
        post_lt_adj_req_in_progress: false,
    };
    let mut lane = 0;
    while lane < MAX_SINK_LANES {
        let byte = match raw.get(lane / 2) {
            Some(&b) => b,
            None => break,
        };
        let nibble = if lane % 2 == 0 {
            byte & 0x0f
        } else {
            (byte >> 4) & 0x0f
        };
        match st.cr_done.get_mut(lane) {
            Some(slot) => *slot = nibble & 0x01 != 0,
            None => break,
        }
        match st.eq_done.get_mut(lane) {
            Some(slot) => *slot = nibble & 0x02 != 0,
            None => break,
        }
        match st.symbol_locked.get_mut(lane) {
            Some(slot) => *slot = nibble & 0x04 != 0,
            None => break,
        }
        lane += 1;
    }
    if let Some(&b) = raw.get(2) {
        st.interlane_align_done = b & 0x01 != 0;
        st.post_lt_adj_req_in_progress = b & 0x02 != 0;
    }
    st
}

/// Decoded per-lane adjust requests for all four lanes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdjustReq {
    pub vs: [u8; MAX_SINK_LANES],
    pub pe: [u8; MAX_SINK_LANES],
}

/// Decode 2 raw adjust bytes (`0x206`, `0x207`) in lib order: per lane
/// pair, even lane VS = bits 1:0 / PE = bits 3:2, odd lane VS = bits 5:4
/// / PE = bits 7:6.
pub fn decode_adjust_request(raw: &[u8; 2]) -> AdjustReq {
    let mut req = AdjustReq {
        vs: [0; MAX_SINK_LANES],
        pe: [0; MAX_SINK_LANES],
    };
    let mut lane = 0;
    while lane < MAX_SINK_LANES {
        let byte = match raw.get(lane / 2) {
            Some(&b) => b,
            None => break,
        };
        let (vs, pe) = if lane % 2 == 0 {
            (byte & 0x03, (byte >> 2) & 0x03)
        } else {
            ((byte >> 4) & 0x03, (byte >> 6) & 0x03)
        };
        match req.vs.get_mut(lane) {
            Some(slot) => *slot = vs,
            None => break,
        }
        match req.pe.get_mut(lane) {
            Some(slot) => *slot = pe,
            None => break,
        }
        lane += 1;
    }
    req
}

/// Clock-recovery complete: every active lane reports CR done.
pub fn eval_cr_done(status: &LaneStatus, lanes: u8) -> bool {
    lanes_in(status.cr_done, lanes)
}

/// Channel-EQ complete: every active lane reports CR + EQ + symbol lock,
/// and the link reports interlane alignment (lib order: per-lane bits
/// first, then the `0x204` align bit).
pub fn eval_eq_done(status: &LaneStatus, lanes: u8) -> bool {
    if !status.interlane_align_done {
        return false;
    }
    if !lanes_in(status.cr_done, lanes) {
        return false;
    }
    if !lanes_in(status.symbol_locked, lanes) {
        return false;
    }
    lanes_in(status.eq_done, lanes)
}

fn lanes_in(flags: [bool; MAX_SINK_LANES], lanes: u8) -> bool {
    if lanes == 0 || (lanes as usize) > MAX_SINK_LANES {
        return false;
    }
    let mut lane = 0;
    while lane < lanes as usize {
        match flags.get(lane) {
            Some(true) => {}
            _ => return false,
        }
        lane += 1;
    }
    true
}

/// Next source drive levels from the sink's adjust request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DriveLevels {
    pub vs: [u8; MAX_SINK_LANES],
    pub pe: [u8; MAX_SINK_LANES],
    /// True when every active lane already sits at the requested level:
    /// re-programming changes nothing, so the caller counts this round
    /// against its same-level retry bound (fail-closed on exhaustion).
    pub unchanged: bool,
}

/// Compute the levels the source must program (G5-3 RM step) from the
/// sink's request and the currently programmed levels. Requests are
/// clamped to the 2-bit rail; inactive lanes keep their current levels.
pub fn next_drive_levels(
    req: &AdjustReq,
    lanes: u8,
    cur_vs: [u8; MAX_SINK_LANES],
    cur_pe: [u8; MAX_SINK_LANES],
) -> DriveLevels {
    let mut out = DriveLevels {
        vs: cur_vs,
        pe: cur_pe,
        unchanged: true,
    };
    let mut lane = 0;
    while lane < MAX_SINK_LANES {
        let active = (lane as u8) < lanes && lanes as usize <= MAX_SINK_LANES;
        if active {
            let want_vs = match req.vs.get(lane) {
                Some(&v) if v <= MAX_DRIVE_LEVEL => v,
                _ => MAX_DRIVE_LEVEL,
            };
            let want_pe = match req.pe.get(lane) {
                Some(&v) if v <= MAX_DRIVE_LEVEL => v,
                _ => MAX_DRIVE_LEVEL,
            };
            match out.vs.get_mut(lane) {
                Some(slot) => {
                    if *slot != want_vs {
                        *slot = want_vs;
                        out.unchanged = false;
                    }
                }
                None => break,
            }
            match out.pe.get_mut(lane) {
                Some(slot) => {
                    if *slot != want_pe {
                        *slot = want_pe;
                        out.unchanged = false;
                    }
                }
                None => break,
            }
        }
        lane += 1;
    }
    out
}

#[cfg(test)]
#[path = "dp_sink_eval/tests.rs"]
mod tests;
