//! Pure DP link-training sequence planner (no I/O, no heap).
//!
//! Given panel + sink capabilities and the EDID mode, emits the ordered
//! RM-control list a KMD executes to train a DP link: receiver/sink
//! capability reads, power-up, per-config link-config writes (`DP_CTRL`
//! with `SET_LANE_COUNT | SET_LINK_BW`), bounded clock-recovery and
//! channel-equalization loops, and expected readbacks, with fail-closed
//! fallbacks down to `Abort` (never an unbounded retry).
//!
//! Source model (read-only, clean-room):
//! - The open nvkms path programs link config through
//!   `NV0073_CTRL_CMD_DP_CTRL` with `SET_LANE_COUNT | SET_LINK_BW` data
//!   (`nvkms-evo.c:9470-9500`, including the force-retry on failure) and
//!   reads DPCD through `NV0073_CTRL_CMD_DP_AUXCH_CTRL` with a 0-based
//!   request size (`nvkms-rm.c:1466+`).
//! - DPCD register addresses come from `dp_link_model` (VESA DP +
//!   nouveau `dp.h` cites there): caps `0x000/0x001`, link config
//!   `0x100/0x101`, training pattern `0x102`, lane set `0x103+n`, lane
//!   status `0x202/0x203`, adjust request `0x206/0x207`, power `0x600`.
//! - RM struct bytes come from `nv_win_abi::rm_display_ctrl` (verified
//!   against the open headers with gcc; see `docs/RM_DISPLAY_CTRL.md`).
//!
//! Every branch is bounded: CR gives up after `MAX_SAME_VS` identical
//! swing requests or max-VS, EQ after `MAX_EQ_LOOPS` loops, and the ladder
//! has at most `MAX_ATTEMPTS` configs ending in `Abort`.
//!
//! This is not an AUX-only gate-4a executor: it emits `DpCtrlSetLink` and
//! DPCD link-configuration writes, and it does not model the source PHY's
//! training-pattern/drive operations. Do not wire it to gate 4a or claim
//! end-to-end link training from its sink-side steps alone.
//!
//! Evidence: every row `[A]` static analysis only. No VM/HW execution.

use super::dp_link_model::{available_mbps, choose_link, LinkRate};
use nv_win_abi::rm_display_ctrl::{
    NV0073_CTRL_DP_CMD_ENABLE_FEC, NV0073_CTRL_DP_CMD_SET_LANE_COUNT,
    NV0073_CTRL_DP_CMD_SET_LINK_BW, NV0073_CTRL_DP_DATA_LINK_BW_1_62GBPS,
    NV0073_CTRL_DP_DATA_LINK_BW_2_70GBPS, NV0073_CTRL_DP_DATA_LINK_BW_5_40GBPS,
    NV0073_CTRL_DP_DATA_LINK_BW_8_10GBPS, NV0073_CTRL_DP_DATA_TARGET_SINK,
};

/// Bounded clock-recovery iterations at the same voltage swing
/// (open nvkms path retries with `force` instead of looping forever).
pub const MAX_CR_SAME_VS: u8 = 5;
/// Bounded channel-EQ loops per attempt.
pub const MAX_EQ_LOOPS: u8 = 5;
/// Max fallback configs in one plan (terminal `Abort` follows).
pub const MAX_ATTEMPTS: usize = 6;
/// Max steps in a fully expanded plan.
pub const MAX_TRAIN_STEPS: usize = 48;

/// Intersected link caps (GPU `DP_GET_CAPS` x sink DPCD caps).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LinkCaps {
    pub max_rate: LinkRate,
    pub max_lanes: u8,
    pub fec: bool,
}

/// Planner inputs: KMD-supplied IDs, caps, and the EDID mode timing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrainInputs {
    pub subdevice: u32,
    pub display_id: u32,
    pub pixel_clock_khz: u32,
    pub bpp: u32,
    pub caps: LinkCaps,
}

/// One link configuration in the fallback ladder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrainConfig {
    pub rate: LinkRate,
    pub lanes: u8,
    pub fec: bool,
}

/// A single ordered RM-control step. AUX steps name the DPCD register and
/// byte; CR/EQ steps name the bounded loop the KMD executes with live
/// AUX readbacks (`DP_AUXCH_CTRL` status/VS/PE reads); `ExpectTrained`
/// names the `DP_GET_LINK_CONFIG` readback the KMD must verify.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrainStep {
    /// Read sink caps (`0x000` DPCD_REV, `0x001` MAX_LINK_RATE,
    /// `0x002` MAX_LANE_COUNT) to confirm `caps`.
    AuxReadCaps,
    /// Power the sink up (`0x600` = D0).
    AuxPowerD0,
    /// Program the link config registers (`0x100` rate, `0x101` lanes).
    AuxWriteLinkConfig { rate: LinkRate, lanes: u8 },
    /// `DP_CTRL` with `SET_LANE_COUNT | SET_LINK_BW` (+FEC).
    DpCtrlSetLink {
        rate: LinkRate,
        lanes: u8,
        fec: bool,
    },
    /// Bounded clock-recovery loop (TPS1, lane VS reads).
    ClockRecovery { max_same_vs: u8 },
    /// Bounded channel-EQ loop (TPS2/3, lane adjust reads).
    ChannelEq { max_loops: u8 },
    /// Verify `GET_LINK_CONFIG` equals this config before proceeding.
    ExpectTrained {
        rate: LinkRate,
        lanes: u8,
        fec: bool,
    },
    /// Fallback branch marker: KMD seeks here on CR/EQ exhaustion.
    Fallback { rate: LinkRate, lanes: u8 },
    /// Terminal fail-closed marker: training abandoned, report link down.
    Abort,
    /// Terminal success marker.
    Done,
}

/// An ordered, bounded training plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrainPlan {
    pub steps: [Option<TrainStep>; MAX_TRAIN_STEPS],
    pub len: usize,
    pub attempts: u8,
}

impl TrainPlan {
    pub const fn empty() -> Self {
        Self {
            steps: [None; MAX_TRAIN_STEPS],
            len: 0,
            attempts: 0,
        }
    }

    pub fn push(&mut self, step: TrainStep) -> Result<(), TrainError> {
        if self.len >= MAX_TRAIN_STEPS {
            return Err(TrainError::TooLong);
        }
        match self.steps.get_mut(self.len) {
            Some(slot) => {
                *slot = Some(step);
                self.len += 1;
                Ok(())
            }
            None => Err(TrainError::TooLong),
        }
    }
}

/// Planner failures (NOT RM status; the KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrainError {
    BadLanes,
    TooLong,
    /// A fallback edge points at nothing (internal; never emitted).
    DanglingFallback,
    /// Plan shape break (setup prefix, branch targets, terminal).
    BadShape,
}

/// Where `next_fallback_from` points: another plan index or terminal `Abort`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FallbackTarget {
    Step(usize),
    Abort,
}

/// Link-BW DPCD code for a rate (`dp_link_model::dpcd_code` parity:
/// 0x06/0x0A/0x14/0x1E).
pub const fn dpcd_rate_code(rate: LinkRate) -> u8 {
    match rate {
        LinkRate::Rbr => 0x06,
        LinkRate::Hbr => 0x0a,
        LinkRate::Hbr2 => 0x14,
        LinkRate::Hbr3 => 0x1e,
    }
}

/// RM `DP_CTRL.data` link-BW field for a rate
/// (`ctrl0073dp.h:519-524` field at bits 15:8).
pub const fn dp_ctrl_bw_code(rate: LinkRate) -> u32 {
    match rate {
        LinkRate::Rbr => NV0073_CTRL_DP_DATA_LINK_BW_1_62GBPS,
        LinkRate::Hbr => NV0073_CTRL_DP_DATA_LINK_BW_2_70GBPS,
        LinkRate::Hbr2 => NV0073_CTRL_DP_DATA_LINK_BW_5_40GBPS,
        LinkRate::Hbr3 => NV0073_CTRL_DP_DATA_LINK_BW_8_10GBPS,
    }
}

/// RM `DP_CTRL.cmd` word for a set-link-config call
/// (`ctrl0073dp.h:455-461`, plus FEC bit 15).
pub const fn dp_ctrl_set_cmd(fec: bool) -> u32 {
    let mut cmd = NV0073_CTRL_DP_CMD_SET_LANE_COUNT | NV0073_CTRL_DP_CMD_SET_LINK_BW;
    if fec {
        cmd |= NV0073_CTRL_DP_CMD_ENABLE_FEC;
    }
    cmd
}

/// RM `DP_CTRL.data` word for a set-link-config call: lane count in bits
/// 4:0, link BW in bits 15:8, target sink in bits 22:19.
pub const fn dp_ctrl_set_data(rate: LinkRate, lanes: u8) -> u32 {
    ((lanes as u32) & 0x1f)
        | (dp_ctrl_bw_code(rate) << 8)
        | ((NV0073_CTRL_DP_DATA_TARGET_SINK & 0x1ff) << 19)
}

/// Effective payload with the repo-wide FEC derating policy (see
/// `mst_topology_model::stream_pbn`; UNVERIFIED factor, documented here).
pub fn effective_available(rate: LinkRate, lanes: u8, fec: bool) -> u64 {
    let mut avail = available_mbps(rate, lanes);
    if fec {
        avail = avail * 250 / 256;
    }
    avail
}

fn rate_le(a: LinkRate, b: LinkRate) -> bool {
    (a as u8) <= (b as u8)
}

/// Build the ordered training plan. Starts at the minimal sufficient link
/// (`choose_link` over the intersected caps) and falls back through
/// strictly easier configs, ending in terminal `Abort`.
pub fn dp_train_sequence(inputs: &TrainInputs) -> Result<TrainPlan, TrainError> {
    if inputs.caps.max_lanes != 1 && inputs.caps.max_lanes != 2 && inputs.caps.max_lanes != 4 {
        return Err(TrainError::BadLanes);
    }
    let start = match choose_link(
        inputs.pixel_clock_khz,
        inputs.bpp,
        inputs.caps.max_rate,
        inputs.caps.max_lanes,
    ) {
        Some((rate, lanes)) => TrainConfig {
            rate,
            lanes,
            fec: inputs.caps.fec,
        },
        None => {
            // Fail closed: nothing can carry the mode.
            let mut plan = TrainPlan::empty();
            plan.push(TrainStep::AuxReadCaps)?;
            plan.push(TrainStep::Abort)?;
            plan.attempts = 0;
            return Ok(plan);
        }
    };
    // Ladder: configs with payload <= start payload, ordered easiest-last
    // (rate descending, then lanes descending), capped and deduplicated.
    let mut ladder = [TrainConfig {
        rate: LinkRate::Rbr,
        lanes: 1,
        fec: false,
    }; MAX_ATTEMPTS];
    ladder[0] = start;
    let mut n = 1usize;
    let mut rate = LinkRate::Hbr3;
    loop {
        let mut lanes: u8 = 4;
        loop {
            if lanes == 0 {
                break;
            }
            let within_rate = rate_le(rate, inputs.caps.max_rate);
            let within_lanes = lanes <= inputs.caps.max_lanes;
            let easier = effective_available(rate, lanes, inputs.caps.fec)
                < effective_available(start.rate, start.lanes, start.fec);
            let dupe = {
                let mut d = false;
                let mut k = 0;
                while k < n {
                    match ladder.get(k) {
                        Some(c) if c.rate == rate && c.lanes == lanes => d = true,
                        _ => {}
                    }
                    k += 1;
                }
                d
            };
            if within_rate && within_lanes && easier && !dupe && n < MAX_ATTEMPTS {
                match ladder.get_mut(n) {
                    Some(slot) => {
                        *slot = TrainConfig {
                            rate,
                            lanes,
                            fec: inputs.caps.fec,
                        };
                        n += 1;
                    }
                    None => break,
                }
            }
            if lanes == 1 {
                break;
            }
            lanes = if lanes == 4 { 2 } else { 1 };
        }
        if rate == LinkRate::Rbr || n >= MAX_ATTEMPTS {
            break;
        }
        rate = match rate {
            LinkRate::Hbr3 => LinkRate::Hbr2,
            LinkRate::Hbr2 => LinkRate::Hbr,
            LinkRate::Hbr => LinkRate::Rbr,
            LinkRate::Rbr => LinkRate::Rbr,
        };
    }
    // Emit the linear plan: setup, then per-attempt
    // (AuxWriteLinkConfig, DpCtrlSetLink, CR, EQ, Expect, branch),
    // ending in terminal Abort.
    let mut plan = TrainPlan::empty();
    plan.push(TrainStep::AuxReadCaps)?;
    plan.push(TrainStep::AuxPowerD0)?;
    let mut a = 0;
    while a < n {
        let cfg = match ladder.get(a) {
            Some(&c) => c,
            None => return Err(TrainError::DanglingFallback),
        };
        plan.push(TrainStep::AuxWriteLinkConfig {
            rate: cfg.rate,
            lanes: cfg.lanes,
        })?;
        plan.push(TrainStep::DpCtrlSetLink {
            rate: cfg.rate,
            lanes: cfg.lanes,
            fec: cfg.fec,
        })?;
        plan.push(TrainStep::ClockRecovery { max_same_vs: 5 })?;
        plan.push(TrainStep::ChannelEq { max_loops: 5 })?;
        plan.push(TrainStep::ExpectTrained {
            rate: cfg.rate,
            lanes: cfg.lanes,
            fec: cfg.fec,
        })?;
        if a + 1 < n {
            let next = match ladder.get(a + 1) {
                Some(&c) => c,
                None => return Err(TrainError::DanglingFallback),
            };
            plan.push(TrainStep::Fallback {
                rate: next.rate,
                lanes: next.lanes,
            })?;
        } else {
            plan.push(TrainStep::Abort)?;
        }
        a += 1;
    }
    plan.attempts = n as u8;
    Ok(plan)
}

/// Follow fallback edges strictly after step index `pc`: returns where the
/// KMD resumes after CR/EQ exhaustion at `pc` (`Abort` terminates, never
/// loops: every edge points strictly forward, and repeated calls advance).
pub fn next_fallback_from(plan: &TrainPlan, pc: usize) -> FallbackTarget {
    let mut i = pc.saturating_add(1);
    while i < plan.len {
        match plan.steps.get(i) {
            Some(Some(TrainStep::Fallback { .. })) => return FallbackTarget::Step(i),
            Some(Some(TrainStep::Abort)) => return FallbackTarget::Abort,
            Some(_) => {}
            None => break,
        }
        i += 1;
    }
    FallbackTarget::Abort
}

/// Validate plan shape: setup prefix (`AuxReadCaps`, then `AuxPowerD0`
/// or a fail-closed `Abort` when nothing can carry the mode), per-attempt
/// blocks ending in a branch (`Fallback`) or terminal `Abort`,
/// forward-only edges, bounded length.
pub fn validate_plan(plan: &TrainPlan) -> Result<(), TrainError> {
    if plan.len > MAX_TRAIN_STEPS || plan.len < 2 {
        return Err(TrainError::TooLong);
    }
    match (plan.steps.first(), plan.steps.get(1)) {
        (Some(Some(TrainStep::AuxReadCaps)), Some(Some(TrainStep::AuxPowerD0))) => {}
        (Some(Some(TrainStep::AuxReadCaps)), Some(Some(TrainStep::Abort))) if plan.len == 2 => {
            return Ok(())
        }
        _ => return Err(TrainError::BadShape),
    }
    // Every Fallback must be followed by an AuxWriteLinkConfig whose
    // config matches the Fallback target; the plan must end in Abort.
    let mut i = 2;
    while i < plan.len {
        match plan.steps.get(i) {
            Some(Some(TrainStep::Fallback { rate, lanes })) => match plan.steps.get(i + 1) {
                Some(Some(TrainStep::AuxWriteLinkConfig { rate: r, lanes: l }))
                    if *r == *rate && *l == *lanes => {}
                _ => return Err(TrainError::DanglingFallback),
            },
            Some(_) => {}
            None => return Err(TrainError::DanglingFallback),
        }
        i += 1;
    }
    match plan.steps.get(plan.len.saturating_sub(1)) {
        Some(Some(TrainStep::Abort)) => Ok(()),
        _ => Err(TrainError::BadShape),
    }
}

#[cfg(test)]
mod tests;
