//! AUX-only DP link-training planner for gate 4a (pure, heap-free, no WDK).
//!
//! Gate 4a trains the DP link through AUX/DPCD transactions ONLY. This
//! module emits ordered single-transaction AUX steps and provably cannot
//! name anything else: `AuxTrainStep` has no SOR/head/EVO/`DP_CTRL`
//! variant, and `audit_aux_only` matches every variant exhaustively (no
//! wildcard), so adding a non-AUX step is a compile-time audit event.
//!
//! Audit basis (open sources only):
//! - AUX half: `nouveau_dp_train_link` (`linux-nouveau`,
//!   `nouveau_dp.c:321-403`) drives training through AUX DPCD reads/writes
//!   (`drm_dp_dpcd_read_phy_link_status`, `drm_dp_dpcd_writeb` on
//!   `DP_LANE_COUNT_SET`/`DP_SET_POWER`) with a bounded VS/PE adjust loop
//!   (at most 6 adjusts, 200 ms time bound, under 3 link retries); the
//!   GPU-side drive levels go through the separate `nvif_outp_dp_drive`
//!   op, never through AUX.
//! - SOR half (EXCLUDED here): open `DPSerializerLinkTrain`
//!   (`nvkms-evo.c:9383+`) programs the link through
//!   `NV0073_CTRL_CMD_DP_CTRL` (`SET_LINK_BW | SET_LANE_COUNT`, same words
//!   as `dp_train_sequence::dp_ctrl_set_cmd/data`) wrapped in
//!   `SetSORFlushMode(pDevEvo, sorNumber, headMask, ...)` — SOR clocks,
//!   head masks, and serializer state. Gate 4a never enters that path.
//! - DPCD numbers reuse `dp_link_model` (`dp.h` cites there); the per-read
//!   timeout is one `TRAINING_AUX_RD_INTERVAL` (`dp_link_model::
//!   AUX_RD_INTERVAL_US`, nouveau `dp.c:238` multiplies by 4000 us).
//!
//! The KMD executes the steps in order over `DP_AUXCH_CTRL`, stops each
//! phase early on real status (CR done / max-VS, EQ done), treats a read
//! that exceeds its timeout as failed, and seeks with
//! `next_aux_fallback_from` on exhaustion. SOR programming stays with the
//! firmware modeset / gate 5 (KMD lead).

use super::dp_link_model::{choose_link, LinkRate, AUX_RD_INTERVAL_US};
use super::dp_train_sequence::{effective_available, LinkCaps, TrainError};

/// Max link configs in one AUX-only plan (terminal `Abort` follows).
pub const MAX_AUX_ATTEMPTS: usize = 5;
/// Max fully expanded single-transaction AUX steps.
pub const MAX_AUX_TRAIN_STEPS: usize = 160;
/// VS/PE ramp rounds per phase (CR: VS 0..3; EQ: PE 0..3).
pub const AUX_RAMP_ROUNDS: u8 = 4;

/// Gate-4a inputs. Deliberately NO RM handles: with no `subdevice` /
/// `display_id` fields there is nothing in the input that could address
/// an RM control or an EVO method.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuxTrainInputs {
    pub pixel_clock_khz: u32,
    pub bpp: u32,
    pub caps: LinkCaps,
}

/// One AUX/DPCD transaction. Every variant names a DPCD register from
/// `dp_link_model`; no variant names a SOR, head, EVO method, or RM
/// control. The KMD maps each variant to exactly one `DP_AUXCH_CTRL`
/// transaction at the cited register.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuxTrainStep {
    /// Read sink caps (`0x000`-`0x00F`) to confirm `caps`.
    ReadCaps,
    /// Write sink power D0 (`0x600`).
    WritePowerD0,
    /// Program link rate (`0x100`; KMD encodes via `dpcd_rate_code`).
    WriteLinkBw { rate: LinkRate },
    /// Program lane count (`0x101`).
    WriteLaneCount { lanes: u8 },
    /// Write training pattern (`0x102`; 1 = TPS1, 2 = TPS2).
    WritePattern { tps: u8 },
    /// Drive levels for all lanes (`0x103`-`0x106`; KMD fans out per
    /// lane). CR rounds ramp `vs` 0..3 with `pe` 0; EQ rounds ramp `pe`
    /// 0..3 with `vs` held.
    WriteLaneSetAll { vs: u8, pe: u8 },
    /// Read lane/link status (`0x202`-`0x205`); fail the read past
    /// `timeout_us`.
    ReadStatus { timeout_us: u32 },
    /// Read VS/PE adjust requests (`0x206`-`0x207`); fail past
    /// `timeout_us`.
    ReadAdjust { timeout_us: u32 },
    /// Verify the trained link equals this config before proceeding.
    ExpectTrained { rate: LinkRate, lanes: u8 },
    /// Fallback branch marker: KMD seeks here on phase exhaustion.
    Fallback { rate: LinkRate, lanes: u8 },
    /// Terminal fail-closed marker: training abandoned, report link down.
    Abort,
}

/// An ordered, bounded AUX-only training plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AuxTrainPlan {
    pub steps: [Option<AuxTrainStep>; MAX_AUX_TRAIN_STEPS],
    pub len: usize,
    pub attempts: u8,
}

impl AuxTrainPlan {
    pub const fn empty() -> Self {
        Self {
            steps: [None; MAX_AUX_TRAIN_STEPS],
            len: 0,
            attempts: 0,
        }
    }

    pub fn push(&mut self, step: AuxTrainStep) -> Result<(), TrainError> {
        if self.len >= MAX_AUX_TRAIN_STEPS {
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

/// Construction proof: every step of every plan is an AUX/DPCD
/// transaction. Exhaustive over variants (no variant wildcard; the `None`
/// arms only cover gap slots): adding a non-AUX variant to `AuxTrainStep`
/// breaks this function until the auditor re-verdicts
/// the new variant here.
pub fn audit_aux_only(plan: &AuxTrainPlan) -> bool {
    let mut i = 0;
    while i < plan.len {
        // Exhaustive over every `AuxTrainStep` variant (no variant
        // wildcard): adding a non-AUX variant breaks this match until the
        // auditor re-verdicts it. The `None` arms only cover gap slots.
        let aux = match plan.steps.get(i) {
            Some(Some(AuxTrainStep::ReadCaps)) => true,
            Some(Some(AuxTrainStep::WritePowerD0)) => true,
            Some(Some(AuxTrainStep::WriteLinkBw { .. })) => true,
            Some(Some(AuxTrainStep::WriteLaneCount { .. })) => true,
            Some(Some(AuxTrainStep::WritePattern { .. })) => true,
            Some(Some(AuxTrainStep::WriteLaneSetAll { .. })) => true,
            Some(Some(AuxTrainStep::ReadStatus { .. })) => true,
            Some(Some(AuxTrainStep::ReadAdjust { .. })) => true,
            Some(Some(AuxTrainStep::ExpectTrained { .. })) => true,
            Some(Some(AuxTrainStep::Fallback { .. })) => true,
            Some(Some(AuxTrainStep::Abort)) => true,
            Some(None) | None => false,
        };
        if !aux {
            return false;
        }
        i += 1;
    }
    true
}

/// Reusable sink-side phase builders for G5-3's interleaved gate-5
/// sequence. Each appends its AUX steps to the caller's plan so source
/// RM control steps can be interleaved between phases (caps -> link
/// config -> TPS1 -> CR rounds -> TPS2 -> EQ rounds -> verify -> branch,
/// matching the lib's fetch-status/adjust order). Behavior is identical
/// to the monolithic `dp_aux_train_sequence` emission below.
pub fn push_sink_setup(plan: &mut AuxTrainPlan) -> Result<(), TrainError> {
    plan.push(AuxTrainStep::ReadCaps)?;
    plan.push(AuxTrainStep::WritePowerD0)?;
    Ok(())
}

/// Program one link config (`0x100` rate, `0x101` lane count).
pub fn push_link_config(
    plan: &mut AuxTrainPlan,
    rate: LinkRate,
    lanes: u8,
) -> Result<(), TrainError> {
    plan.push(AuxTrainStep::WriteLinkBw { rate })?;
    plan.push(AuxTrainStep::WriteLaneCount { lanes })?;
    Ok(())
}

/// Write the training pattern (`0x102`; 1 = TPS1, 2 = TPS2).
pub fn push_pattern(plan: &mut AuxTrainPlan, tps: u8) -> Result<(), TrainError> {
    plan.push(AuxTrainStep::WritePattern { tps })?;
    Ok(())
}

/// One CR round at swing `vs`: program all lanes, read status, read
/// adjust requests. The KMD stops early on CR-done / max-VS.
pub fn push_cr_round(plan: &mut AuxTrainPlan, vs: u8) -> Result<(), TrainError> {
    plan.push(AuxTrainStep::WriteLaneSetAll { vs, pe: 0 })?;
    plan.push(AuxTrainStep::ReadStatus {
        timeout_us: AUX_RD_INTERVAL_US,
    })?;
    plan.push(AuxTrainStep::ReadAdjust {
        timeout_us: AUX_RD_INTERVAL_US,
    })?;
    Ok(())
}

/// One EQ round: program all lanes, read status, read adjust requests.
/// The KMD stops early on EQ-done (CR + EQ + lock + align).
pub fn push_eq_round(plan: &mut AuxTrainPlan, vs: u8, pe: u8) -> Result<(), TrainError> {
    plan.push(AuxTrainStep::WriteLaneSetAll { vs, pe })?;
    plan.push(AuxTrainStep::ReadStatus {
        timeout_us: AUX_RD_INTERVAL_US,
    })?;
    plan.push(AuxTrainStep::ReadAdjust {
        timeout_us: AUX_RD_INTERVAL_US,
    })?;
    Ok(())
}

/// Verify the trained link equals this config before proceeding.
pub fn push_verify(plan: &mut AuxTrainPlan, rate: LinkRate, lanes: u8) -> Result<(), TrainError> {
    plan.push(AuxTrainStep::ExpectTrained { rate, lanes })?;
    Ok(())
}

/// Branch marker: `Some(next)` seeks the next attempt on phase
/// exhaustion, `None` terminates fail-closed.
pub fn push_branch(
    plan: &mut AuxTrainPlan,
    next: Option<(LinkRate, u8)>,
) -> Result<(), TrainError> {
    match next {
        Some((rate, lanes)) => plan.push(AuxTrainStep::Fallback { rate, lanes })?,
        None => plan.push(AuxTrainStep::Abort)?,
    }
    Ok(())
}

/// Where `next_aux_fallback_from` points: another plan index or terminal
/// `Abort`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuxFallbackTarget {
    Step(usize),
    Abort,
}

/// Strictly-forward fallback edge lookup (provably terminating: the index
/// only moves forward and the plan ends in `Abort`).
pub fn next_aux_fallback_from(plan: &AuxTrainPlan, pc: usize) -> AuxFallbackTarget {
    let mut i = pc.saturating_add(1);
    while i < plan.len {
        match plan.steps.get(i) {
            Some(Some(AuxTrainStep::Fallback { .. })) => return AuxFallbackTarget::Step(i),
            Some(Some(AuxTrainStep::Abort)) => return AuxFallbackTarget::Abort,
            _ => {}
        }
        i += 1;
    }
    AuxFallbackTarget::Abort
}

/// Build the ordered AUX-only training plan. Starts at the minimal
/// sufficient link (`choose_link` over the intersected caps, same
/// bandwidth math as `dp_link_model`) and falls back through strictly
/// easier configs, ending in a terminal `Abort`, never an unbounded
/// retry. Each attempt emits link-config writes, TPS1, bounded CR rounds
/// (VS 0..3), TPS2, bounded EQ rounds (PE 0..3), a verify step, and a
/// fallback branch marker.
pub fn dp_aux_train_sequence(inputs: &AuxTrainInputs) -> Result<AuxTrainPlan, TrainError> {
    if inputs.caps.max_lanes != 1 && inputs.caps.max_lanes != 2 && inputs.caps.max_lanes != 4 {
        return Err(TrainError::BadLanes);
    }
    let start = match choose_link(
        inputs.pixel_clock_khz,
        inputs.bpp,
        inputs.caps.max_rate,
        inputs.caps.max_lanes,
    ) {
        Some((rate, lanes)) => (rate, lanes),
        None => {
            // Fail closed: nothing can carry the mode.
            let mut plan = AuxTrainPlan::empty();
            plan.push(AuxTrainStep::ReadCaps)?;
            plan.push(AuxTrainStep::Abort)?;
            plan.attempts = 0;
            return Ok(plan);
        }
    };
    // Ladder: configs with payload <= start payload, rate descending then
    // lanes descending, capped and deduplicated.
    let mut ladder = [(LinkRate::Rbr, 1u8); MAX_AUX_ATTEMPTS];
    ladder[0] = start;
    let mut n = 1usize;
    let mut rate = LinkRate::Hbr3;
    loop {
        let mut lanes: u8 = 4;
        loop {
            if lanes == 0 {
                break;
            }
            let within =
                (rate as u8) <= (inputs.caps.max_rate as u8) && lanes <= inputs.caps.max_lanes;
            let avail = effective_available(rate, lanes, inputs.caps.fec);
            let easier = avail < effective_available(start.0, start.1, inputs.caps.fec);
            // Skip exact dupes AND equal-availability configs: the ladder
            // is strictly decreasing edge-to-edge, so a fallback never
            // steps up to a bigger pipe. Generation order (rate desc,
            // lanes desc) keeps the more capable of each tied pair.
            let mut dupe = false;
            let mut k = 0;
            while k < n {
                match ladder.get(k) {
                    Some(&(r, l))
                        if (r == rate && l == lanes)
                            || effective_available(r, l, inputs.caps.fec) == avail =>
                    {
                        dupe = true;
                    }
                    _ => {}
                }
                k += 1;
            }
            if within && easier && !dupe && n < MAX_AUX_ATTEMPTS {
                match ladder.get_mut(n) {
                    Some(slot) => {
                        *slot = (rate, lanes);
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
        if rate == LinkRate::Rbr || n >= MAX_AUX_ATTEMPTS {
            break;
        }
        rate = match rate {
            LinkRate::Hbr3 => LinkRate::Hbr2,
            LinkRate::Hbr2 => LinkRate::Hbr,
            LinkRate::Hbr => LinkRate::Rbr,
            LinkRate::Rbr => LinkRate::Rbr,
        };
    }
    // Sort strictly decreasing by available payload: generation order is
    // rate-major, so without this a fallback edge could step up to a
    // bigger pipe. `start` is the strict maximum (every candidate is
    // easier-than-start and equal-availability pairs were deduped), so it
    // stays at index 0.
    let mut s = 0;
    while s < n {
        let mut t = s + 1;
        while t < n {
            let swap_needed = match (ladder.get(s), ladder.get(t)) {
                (Some(&(rs, ls)), Some(&(rt, lt))) => {
                    effective_available(rt, lt, inputs.caps.fec)
                        > effective_available(rs, ls, inputs.caps.fec)
                }
                _ => false,
            };
            if swap_needed && s < MAX_AUX_ATTEMPTS && t < MAX_AUX_ATTEMPTS {
                ladder.swap(s, t);
            }
            t += 1;
        }
        s += 1;
    }
    // Emit the linear plan through the reusable phase builders (G5-3
    // interleaves source RM steps between the same phases).
    let mut plan = AuxTrainPlan::empty();
    push_sink_setup(&mut plan)?;
    let mut a = 0;
    while a < n {
        let (rate, lanes) = match ladder.get(a) {
            Some(&(r, l)) => (r, l),
            None => break,
        };
        push_link_config(&mut plan, rate, lanes)?;
        push_pattern(&mut plan, 1)?;
        let mut round: u8 = 0;
        while round < AUX_RAMP_ROUNDS {
            push_cr_round(&mut plan, round)?;
            round += 1;
        }
        push_pattern(&mut plan, 2)?;
        round = 0;
        while round < AUX_RAMP_ROUNDS {
            // EQ holds the CR-achieved swing (scripted max) and ramps PE.
            push_eq_round(&mut plan, 3, round)?;
            round += 1;
        }
        push_verify(&mut plan, rate, lanes)?;
        if a + 1 < n {
            match ladder.get(a + 1) {
                Some(&(r, l)) => push_branch(&mut plan, Some((r, l)))?,
                None => return Err(TrainError::DanglingFallback),
            }
        } else {
            push_branch(&mut plan, None)?;
        }
        a += 1;
    }
    plan.attempts = n as u8;
    if validate_aux_plan(&plan).is_err() {
        return Err(TrainError::BadShape);
    }
    Ok(plan)
}

/// Structural check: setup prefix, branch targets land on the next
/// attempt's link-config write, plan ends in terminal `Abort`.
pub fn validate_aux_plan(plan: &AuxTrainPlan) -> Result<(), TrainError> {
    match (plan.steps.first(), plan.steps.get(1)) {
        (Some(Some(AuxTrainStep::ReadCaps)), Some(Some(AuxTrainStep::WritePowerD0))) => {}
        (Some(Some(AuxTrainStep::ReadCaps)), Some(Some(AuxTrainStep::Abort))) if plan.len == 2 => {
            return Ok(());
        }
        _ => return Err(TrainError::BadShape),
    }
    let mut i = 2;
    while i < plan.len {
        match plan.steps.get(i) {
            Some(Some(AuxTrainStep::Fallback { rate, lanes })) => {
                match (plan.steps.get(i + 1), plan.steps.get(i + 2)) {
                    (
                        Some(Some(AuxTrainStep::WriteLinkBw { rate: r })),
                        Some(Some(AuxTrainStep::WriteLaneCount { lanes: l })),
                    ) if *r == *rate && *l == *lanes => {}
                    _ => return Err(TrainError::DanglingFallback),
                }
            }
            Some(Some(AuxTrainStep::Abort)) => {
                if i + 1 == plan.len {
                    return Ok(());
                }
                return Err(TrainError::BadShape);
            }
            Some(Some(_)) => {}
            _ => return Err(TrainError::BadShape),
        }
        i += 1;
    }
    Err(TrainError::BadShape)
}

/// Stable byte encoding of a plan (determinism checks).
pub fn encode_aux_plan(plan: &AuxTrainPlan, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < plan.len {
        let op = match plan.steps.get(i) {
            Some(Some(o)) => *o,
            _ => break,
        };
        let (tag, a, b, c) = op_code(&op);
        pos = push_u32(out, pos, tag);
        pos = push_u32(out, pos, a);
        pos = push_u32(out, pos, b);
        pos = push_u32(out, pos, c);
        i += 1;
    }
    pos
}

fn rate_code(rate: LinkRate) -> u32 {
    match rate {
        LinkRate::Rbr => 0,
        LinkRate::Hbr => 1,
        LinkRate::Hbr2 => 2,
        LinkRate::Hbr3 => 3,
    }
}

fn op_code(op: &AuxTrainStep) -> (u32, u32, u32, u32) {
    match *op {
        AuxTrainStep::ReadCaps => (1, 0, 0, 0),
        AuxTrainStep::WritePowerD0 => (2, 0, 0, 0),
        AuxTrainStep::WriteLinkBw { rate } => (3, rate_code(rate), 0, 0),
        AuxTrainStep::WriteLaneCount { lanes } => (4, u32::from(lanes), 0, 0),
        AuxTrainStep::WritePattern { tps } => (5, u32::from(tps), 0, 0),
        AuxTrainStep::WriteLaneSetAll { vs, pe } => (6, u32::from(vs), u32::from(pe), 0),
        AuxTrainStep::ReadStatus { timeout_us } => (7, timeout_us, 0, 0),
        AuxTrainStep::ReadAdjust { timeout_us } => (8, timeout_us, 0, 0),
        AuxTrainStep::ExpectTrained { rate, lanes } => (9, rate_code(rate), u32::from(lanes), 0),
        AuxTrainStep::Fallback { rate, lanes } => (10, rate_code(rate), u32::from(lanes), 0),
        AuxTrainStep::Abort => (11, 0, 0, 0),
    }
}

fn push_u32(out: &mut [u8], pos: usize, v: u32) -> usize {
    if pos.saturating_add(4) > out.len() {
        return pos;
    }
    match out.get_mut(pos..pos + 4) {
        Some(slot) => {
            let b = v.to_le_bytes();
            slot[0] = b[0];
            slot[1] = b[1];
            slot[2] = b[2];
            slot[3] = b[3];
            pos + 4
        }
        None => pos,
    }
}

#[cfg(test)]
#[path = "dp_aux_train/tests.rs"]
mod tests;
