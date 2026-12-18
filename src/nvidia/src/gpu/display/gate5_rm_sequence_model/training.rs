use super::constants::{
    DP_ERR_CHANNEL_EQUALIZATION, DP_ERR_CLOCK_RECOVERY, DP_ERR_CR_DONE_LANE_SHIFT,
    DP_ERR_DISCONNECTED, DP_ERR_ENABLE_FEC, MAX_DP_CTRL_ATTEMPTS, MAX_OD_PACKET,
    MAX_RBR_FALLBACK_TRIES,
};
use super::gate_policy::{PlanError, TrainType};
use super::params_control::dp_ctrl_words_full;

/// DP_CTRL `err` word is clean iff no error bit is set (`ctrl0073dp.h:545-575`:
/// bits 0,1,2,4,5,6,7,29,30,31 are errors; done-lane fields are status).
pub const fn dp_ctrl_err_clean(err: u32) -> bool {
    // Error bits 0,1,2,4,5,6,7 (0xF7) and 29,30,31 (0xE000_0000); bit 3 is
    // unused and bits 8..16 are done-lane status fields.
    err & 0xe000_00f7 == 0
}

/// Retry decision after a DP_CTRL attempt: retry only while attempts
/// remain and the error is not a hard invalid-parameter (bit 30).
pub const fn dp_ctrl_should_retry(err: u32, attempt: u32) -> bool {
    if dp_ctrl_err_clean(err) {
        return false;
    }
    if err & (1 << 30) != 0 {
        return false;
    }
    attempt + 1 < MAX_DP_CTRL_ATTEMPTS
}

/// Final outcome of a training loop. Mirrors the DPLib rule **[A]**
/// (`dp_evoadapter.cpp:1689-1699`): success is the control-call *status*,
/// not the `err` word — `err != 0` on success is diagnostic only, except
/// the FEC error bit, which clears `bEnableFEC` in the returned config.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrainOutcome {
    Trained,
    TrainedFecDisabled,
    Failed,
}

/// Classify one DP_CTRL attempt result the DPLib way.
pub const fn classify_train_outcome(
    status_success: bool,
    err: u32,
    fec_requested: bool,
) -> TrainOutcome {
    if !status_success {
        return TrainOutcome::Failed;
    }
    if fec_requested && err & DP_ERR_ENABLE_FEC != 0 {
        return TrainOutcome::TrainedFecDisabled;
    }
    TrainOutcome::Trained
}

/// What the trainer does next after an attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrainNext {
    /// Same config again after `delay_ms` (RM `retryTimeMs`; KMD sleeps).
    RetrySame {
        delay_ms: u32,
    },
    /// Next attempt uses the fallback config (FALLBACK_CONFIG bit set).
    FallbackAttempt,
    Done(TrainOutcome),
}

/// DPLib `EvoMainLink::train` loop state (`dp_evoadapter.cpp:1356-1675`).
/// `link_bw`/`lanes` mutate only via [`advance_train`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrainState {
    pub lanes: u32,
    pub link_bw: u32,
    pub orig_link_bw: u32,
    pub train_type: TrainType,
    pub fec_requested: bool,
    /// Total attempts issued (fallback attempts included).
    pub attempt: u32,
    /// Calls made for the current config (reset on fallback; cap 3).
    pub retries: u32,
    pub cr_rbr_fallback_count: u32,
}

impl TrainState {
    pub const fn new(lanes: u32, link_bw: u32, train_type: TrainType, fec_requested: bool) -> Self {
        Self {
            lanes,
            link_bw,
            orig_link_bw: link_bw,
            train_type,
            fec_requested,
            attempt: 0,
            retries: 0,
            cr_rbr_fallback_count: 0,
        }
    }
    /// (cmd, data) for the current attempt; FALLBACK bit set after attempt 0.
    pub fn attempt_words(&self) -> Result<(u32, u32), PlanError> {
        dp_ctrl_words_full(
            self.lanes,
            self.link_bw,
            self.train_type,
            self.fec_requested,
            self.attempt > 0,
        )
    }
    pub const fn lane_count(&self) -> u32 {
        self.lanes
    }
    pub const fn link_bw_code(&self) -> u32 {
        self.link_bw
    }
}

const fn lower_rate_code(link_bw: u32) -> Option<u32> {
    // DP1 DPCD ladder descending (`ctrl0073dp.h:519-524`); DP2 128b/132b
    // codes are outside this ladder (OQ-10).
    match link_bw {
        0x1e => Some(0x14),
        0x14 => Some(0x0a),
        0x0a => Some(0x06),
        _ => None,
    }
}

const fn valid_lane_floor(mut lanes: u32) -> u32 {
    // DPLib: decrement until valid lane count (`dp_evoadapter.cpp:1622-1625`).
    while lanes != 0 && lanes != 1 && lanes != 2 && lanes != 4 && lanes != 8 {
        lanes -= 1;
    }
    lanes
}

/// `lowerConfig(false)`: rate down if possible, else lanes/2; false at 0
/// (`dp_linkconfig.cpp:36-73`).
fn lower_config_rate_first(st: &mut TrainState) -> bool {
    if let Some(r) = lower_rate_code(st.link_bw) {
        st.link_bw = r;
    } else {
        st.lanes /= 2;
    }
    st.lanes != 0
}

/// `lowerConfig(true)`: lanes/2 (1 lane wraps to 4 at the lower rate);
/// false when lanes reach 0.
fn lower_config_lanes_first(st: &mut TrainState) -> bool {
    if st.lanes == 1 {
        if let Some(r) = lower_rate_code(st.link_bw) {
            st.lanes = 4;
            st.link_bw = r;
        } else {
            st.lanes = 0;
        }
    } else {
        st.lanes /= 2;
    }
    st.lanes != 0
}

/// Advance the training loop after one DP_CTRL attempt, exactly per
/// `dp_evoadapter.cpp:1510-1675`: success ends (status rules); failure
/// retries the same config while RM asks (`retryTimeMs > 0`, < 3 calls),
/// then falls back — CR failure lowers rate (at RBR, lanes from
/// CR_DONE_LANE at the original rate, ≤3 rounds), EQ failure lowers
/// lanes (rate instead when no lane passed CR); disconnected or
/// no-fallback policy stops immediately.
pub fn advance_train(
    st: &mut TrainState,
    status_success: bool,
    retry_ms: u32,
    err: u32,
    allow_fallback: bool,
) -> TrainNext {
    st.attempt = st.attempt.saturating_add(1);
    st.retries = st.retries.saturating_add(1);
    if status_success {
        let o = classify_train_outcome(true, err, st.fec_requested);
        if o == TrainOutcome::TrainedFecDisabled {
            st.fec_requested = false;
        }
        return TrainNext::Done(o);
    }
    if retry_ms > 0 && st.retries < MAX_DP_CTRL_ATTEMPTS {
        return TrainNext::RetrySame { delay_ms: retry_ms };
    }
    if !allow_fallback || err & DP_ERR_DISCONNECTED != 0 {
        return TrainNext::Done(TrainOutcome::Failed);
    }
    let cr_done = (err >> DP_ERR_CR_DONE_LANE_SHIFT) & 0xf;
    let mut fell_back = false;
    if err & DP_ERR_CLOCK_RECOVERY != 0 {
        if st.link_bw != 0x06 {
            fell_back = lower_config_rate_first(st);
        } else {
            // At RBR: lanes = CR_DONE_LANE↓, else half the lanes, rate restored.
            let mut lanes = valid_lane_floor(cr_done);
            if lanes == 0 {
                lanes = valid_lane_floor(st.lanes / 2);
            }
            if lanes == 0 {
                return TrainNext::Done(TrainOutcome::Failed);
            }
            st.lanes = lanes;
            st.link_bw = st.orig_link_bw;
            st.cr_rbr_fallback_count = st.cr_rbr_fallback_count.saturating_add(1);
            fell_back = st.cr_rbr_fallback_count < MAX_RBR_FALLBACK_TRIES;
            if !fell_back {
                return TrainNext::Done(TrainOutcome::Failed);
            }
        }
    }
    if err & DP_ERR_CHANNEL_EQUALIZATION != 0 {
        if cr_done == 0 {
            fell_back = st.link_bw != 0x06 && lower_config_rate_first(st);
        } else {
            fell_back = lower_config_lanes_first(st);
        }
    }
    if !fell_back {
        return TrainNext::Done(TrainOutcome::Failed);
    }
    // FLT/NLT failure retries as NORMAL training (`dp_connectorimpl.cpp:7296`).
    st.train_type = TrainType::Normal;
    st.retries = 0;
    TrainNext::FallbackAttempt
}

/// Packet-size guard for OD_PACKET steps (header or explicit size).
pub const fn od_packet_size_ok(packet_size: u32) -> bool {
    packet_size != 0 && packet_size as usize <= MAX_OD_PACKET
}
