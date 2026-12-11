//! Gate-5 interleave rehearsal (test-only): drive `AuxTrainPlan`s against
//! the scripted DPCD sink with a scripted source-RM stub, evaluating live
//! status with `dp_sink_eval`. This is the exact shape G5-3 executes for
//! real: plan steps + live AUX readbacks + source-side calls interleaved,
//! with the stub standing in for the RM `DP_CTRL`/SOR steps.
//!
//! Two drivers share the transport and the stub:
//! - `drive_plan`: executes a whole `AuxTrainPlan` with eval-gated early
//!   exit (CR-done seeks TPS2, EQ-done seeks verify), consecutive-failure
//!   accounting, and a hard visit cap (termination proof).
//! - `drive_dynamic`: closes CR/EQ loops directly on `eval_cr_done` /
//!   `eval_eq_done` + `next_drive_levels`, ramping levels itself when the
//!   sink requests nothing new (bounded same-level retries, fail-closed).
//!
//! Evidence: `[V]` offline only. No VM/HW execution.

use nv_win_abi::rm_display_ctrl::{
    DpAuxchCtrl, NV0073_CTRL_DP_AUXCH_CMD_REQ_READ, NV0073_CTRL_DP_AUXCH_CMD_REQ_WRITE,
    NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX, NV0073_CTRL_DP_AUXCH_REPLY_ACK,
};
use nv_win_abi::Wire;
use nv_win_core::gpu::display::dp_aux_train::{
    next_aux_fallback_from, AuxFallbackTarget, AuxTrainPlan, AuxTrainStep,
};
use nv_win_core::gpu::display::dp_link_model::LinkRate;
use nv_win_core::gpu::display::dp_sink_eval::{
    decode_adjust_request, decode_lane_status, eval_cr_done, eval_eq_done, next_drive_levels,
    MAX_DRIVE_LEVEL, MAX_SINK_LANES,
};
use nv_win_core::gpu::display::dp_train_sequence::dpcd_rate_code;
use nv_win_core::gpu::display::sim_dp_sink::SimDpSink;

const DISPLAY_ID: u32 = 0x800;
/// Consecutive failed AUX transactions before the walk fails closed.
const CONSEC_FAIL_MAX: u32 = 8;
/// Unchanged drive-level rounds before the dynamic trainer gives up.
const SAME_LEVEL_MAX: u8 = 5;
/// Hard iteration cap per dynamic phase (termination proof).
const DYN_ITER_MAX: u32 = 24;
/// Hard step-visit cap per plan walk (termination proof).
const WALK_VISIT_MAX: u32 = 4000;

// ---------------------------------------------------------------------------
// Tolerant AUX transport over the 48-byte wire format.
// ---------------------------------------------------------------------------

fn aux_read(sink: &mut SimDpSink, addr: u32, len: u8) -> Result<[u8; 16], ()> {
    let req = DpAuxchCtrl {
        subdevice: 0,
        display_id: DISPLAY_ID,
        addr_only: false,
        cmd: NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX | NV0073_CTRL_DP_AUXCH_CMD_REQ_READ,
        addr,
        data: [0u8; 16],
        size: len.saturating_sub(1) as u32,
        reply: 0,
        retry_ms: 0,
    };
    let mut rq = [0u8; 48];
    if req.encode(&mut rq).is_err() {
        return Err(());
    }
    let mut rp = [0u8; 48];
    match sink.aux_transact(&rq, &mut rp) {
        Ok(_) => {}
        Err(_) => return Err(()),
    }
    let rep = match DpAuxchCtrl::decode(&rp) {
        Ok(r) => r,
        Err(_) => return Err(()),
    };
    if rep.reply != NV0073_CTRL_DP_AUXCH_REPLY_ACK {
        return Err(());
    }
    let mut out = [0u8; 16];
    let mut i = 0;
    while i < (len as usize) && i < 16 {
        match (out.get_mut(i), rep.data.get(i)) {
            (Some(o), Some(&v)) => *o = v,
            _ => return Err(()),
        }
        i += 1;
    }
    Ok(out)
}

fn aux_write(sink: &mut SimDpSink, addr: u32, bytes: &[u8]) -> Result<(), ()> {
    if bytes.is_empty() || bytes.len() > 16 {
        return Err(());
    }
    let mut data = [0u8; 16];
    let mut i = 0;
    while i < bytes.len() {
        match (data.get_mut(i), bytes.get(i)) {
            (Some(d), Some(&b)) => *d = b,
            _ => return Err(()),
        }
        i += 1;
    }
    let req = DpAuxchCtrl {
        subdevice: 0,
        display_id: DISPLAY_ID,
        addr_only: false,
        cmd: NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX | NV0073_CTRL_DP_AUXCH_CMD_REQ_WRITE,
        addr,
        data,
        size: (bytes.len() - 1) as u32,
        reply: 0,
        retry_ms: 0,
    };
    let mut rq = [0u8; 48];
    if req.encode(&mut rq).is_err() {
        return Err(());
    }
    let mut rp = [0u8; 48];
    match sink.aux_transact(&rq, &mut rp) {
        Ok(_) => Ok(()),
        Err(_) => Err(()),
    }
}

// ---------------------------------------------------------------------------
// Scripted source-RM stub: stands in for G5-3's RM `DP_CTRL`/SOR steps.
// The rehearsal asserts its state matches the DPCD readback after every
// program (interleave coherence: RM side and AUX side agree).
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
pub struct SourceStub {
    pub pattern: u8,
    pub vs: [u8; MAX_SINK_LANES],
    pub pe: [u8; MAX_SINK_LANES],
    pub rate: Option<LinkRate>,
    pub lanes: u8,
    pub pattern_writes: [u32; 4],
    pub lane_programs: u32,
    pub link_programs: u32,
}

impl Default for SourceStub {
    fn default() -> Self {
        Self::new()
    }
}

impl SourceStub {
    pub fn new() -> Self {
        Self {
            pattern: 0,
            vs: [0; MAX_SINK_LANES],
            pe: [0; MAX_SINK_LANES],
            rate: None,
            lanes: 0,
            pattern_writes: [0; 4],
            lane_programs: 0,
            link_programs: 0,
        }
    }

    pub fn emit_pattern(&mut self, tps: u8) {
        self.pattern = tps & 0x03;
        if let Some(slot) = self.pattern_writes.get_mut(self.pattern as usize) {
            *slot = slot.saturating_add(1);
        }
    }

    pub fn program_all(&mut self, vs: u8, pe: u8) {
        let mut lane = 0;
        while lane < MAX_SINK_LANES {
            if let Some(slot) = self.vs.get_mut(lane) {
                *slot = vs & 0x03;
            }
            if let Some(slot) = self.pe.get_mut(lane) {
                *slot = pe & 0x03;
            }
            lane += 1;
        }
        self.lane_programs = self.lane_programs.saturating_add(1);
    }

    pub fn program_link(&mut self, rate: LinkRate, lanes: u8) {
        self.rate = Some(rate);
        self.lanes = lanes;
        self.link_programs = self.link_programs.saturating_add(1);
    }
}

/// DPCD readback agrees with the stub (RM side and AUX side agree).
/// Compares exact lane-set bytes per the sink's packing, including the
/// MAX_SWING / MAX_PRE_EMPHASIS echo bits at the rail.
pub fn check_coherence(sink: &mut SimDpSink, stub: &SourceStub) -> bool {
    let pat = match aux_read(sink, 0x102, 1) {
        Ok(b) => b,
        Err(_) => return false,
    };
    if pat[0] != stub.pattern {
        return false;
    }
    let set = match aux_read(sink, 0x103, 4) {
        Ok(b) => b,
        Err(_) => return false,
    };
    let mut lane = 0;
    while lane < MAX_SINK_LANES {
        let (want_vs, want_pe) = match (stub.vs.get(lane), stub.pe.get(lane)) {
            (Some(&v), Some(&p)) => (v, p),
            _ => return false,
        };
        // Mirror the sink's lane-set byte packing exactly, including the
        // MAX_SWING / MAX_PRE_EMPHASIS echo bits at the rail.
        let mut want = want_vs | (want_pe << 2);
        if want_vs >= MAX_DRIVE_LEVEL {
            want |= 0x04;
        }
        if want_pe >= MAX_DRIVE_LEVEL {
            want |= 0x20;
        }
        match set.get(lane) {
            Some(&v) if v == want => {}
            _ => return false,
        }
        lane += 1;
    }
    true
}

// ---------------------------------------------------------------------------
// Plan-walk driver with eval-gated early exit.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailKind {
    Aborted,
    Transport,
    Overrun,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WalkOutcome {
    Converged {
        rate: LinkRate,
        lanes: u8,
        fallbacks: u32,
        visits: u32,
        verified: bool,
        coherent: u32,
        incoherent: u32,
    },
    Failed {
        kind: FailKind,
        fallbacks: u32,
        visits: u32,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Cr,
    Eq,
}

fn seek_step(plan: &AuxTrainPlan, from: usize, want: &AuxTrainStep) -> Option<usize> {
    let mut i = from.saturating_add(1);
    while i < plan.len {
        match plan.steps.get(i) {
            Some(Some(s)) if s == want => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// Execute a whole plan. Early-exits phases on live eval, fails closed on
/// transport errors, always terminates (visit cap).
pub fn drive_plan(sink: &mut SimDpSink, stub: &mut SourceStub, plan: &AuxTrainPlan) -> WalkOutcome {
    let mut pc = 0usize;
    let mut fallbacks = 0u32;
    let mut visits = 0u32;
    let mut fails = 0u32;
    let mut phase = Phase::Cr;
    let mut lanes: u8 = 0;
    let mut coherent = 0u32;
    let mut incoherent = 0u32;
    while pc < plan.len {
        if visits >= WALK_VISIT_MAX {
            return WalkOutcome::Failed {
                kind: FailKind::Overrun,
                fallbacks,
                visits,
            };
        }
        visits += 1;
        let step = match plan.steps.get(pc) {
            Some(Some(s)) => *s,
            _ => {
                return WalkOutcome::Failed {
                    kind: FailKind::Overrun,
                    fallbacks,
                    visits,
                }
            }
        };
        let ok = match step {
            AuxTrainStep::ReadCaps => aux_read(sink, 0x000, 16).is_ok(),
            AuxTrainStep::WritePowerD0 => aux_write(sink, 0x600, &[0x01]).is_ok(),
            AuxTrainStep::WriteLinkBw { rate } => {
                stub.program_link(rate, lanes);
                aux_write(sink, 0x100, &[dpcd_rate_code(rate)]).is_ok()
            }
            AuxTrainStep::WriteLaneCount { lanes: l } => {
                lanes = l;
                stub.program_link(stub.rate.unwrap_or(LinkRate::Rbr), lanes);
                aux_write(sink, 0x101, &[lanes]).is_ok()
            }
            AuxTrainStep::WritePattern { tps } => {
                stub.emit_pattern(tps);
                phase = if tps == 2 { Phase::Eq } else { Phase::Cr };
                // Pattern takes effect before any status poll.
                aux_write(sink, 0x102, &[tps]).is_ok()
            }
            AuxTrainStep::WriteLaneSetAll { vs, pe } => {
                stub.program_all(vs, pe);
                let b = vs | (pe << 2);
                if aux_write(sink, 0x103, &[b, b, b, b]).is_ok() {
                    if check_coherence(sink, stub) {
                        coherent += 1;
                    } else {
                        incoherent += 1;
                    }
                    true
                } else {
                    false
                }
            }
            AuxTrainStep::ReadStatus { .. } => match aux_read(sink, 0x202, 3) {
                Ok(b) => {
                    let raw = [b[0], b[1], b[2]];
                    let st = decode_lane_status(&raw);
                    let done = match phase {
                        Phase::Cr => eval_cr_done(&st, lanes),
                        Phase::Eq => eval_eq_done(&st, lanes),
                    };
                    if done {
                        // Early exit: seek the next phase gate and execute
                        // it (the pattern write / verify must take effect).
                        let target = match phase {
                            Phase::Cr => {
                                seek_step(plan, pc, &AuxTrainStep::WritePattern { tps: 2 })
                            }
                            Phase::Eq => seek_expect(plan, pc),
                        };
                        if let Some(i) = target {
                            fails = 0;
                            pc = i;
                            continue;
                        }
                    }
                    true
                }
                Err(_) => false,
            },
            AuxTrainStep::ReadAdjust { .. } => match aux_read(sink, 0x206, 2) {
                Ok(b) => {
                    let req = decode_adjust_request(&[b[0], b[1]]);
                    let _next = next_drive_levels(&req, lanes, stub.vs, stub.pe);
                    // Scripted rounds already ramp; the eval observes.
                    true
                }
                Err(_) => false,
            },
            AuxTrainStep::ExpectTrained { rate, lanes: l } => {
                match sink.trained_link() {
                    Some((r, ll)) if r == rate && ll == l => {
                        // Post-hoc cross-check: live status must show EQ.
                        // Bounded retries: a flaky transport may drop the
                        // diagnostic read without invalidating the latch.
                        let mut verified = false;
                        let mut tries = 0;
                        while tries < 3 && !verified {
                            if let Ok(b) = aux_read(sink, 0x202, 3) {
                                let st = decode_lane_status(&[b[0], b[1], b[2]]);
                                verified = eval_eq_done(&st, l);
                            }
                            tries += 1;
                        }
                        return WalkOutcome::Converged {
                            rate,
                            lanes: l,
                            fallbacks,
                            visits,
                            verified,
                            coherent,
                            incoherent,
                        };
                    }
                    _ => match next_aux_fallback_from(plan, pc) {
                        AuxFallbackTarget::Step(i) => {
                            pc = i;
                            fallbacks += 1;
                            continue;
                        }
                        AuxFallbackTarget::Abort => {
                            return WalkOutcome::Failed {
                                kind: FailKind::Aborted,
                                fallbacks,
                                visits,
                            }
                        }
                    },
                }
            }
            AuxTrainStep::Fallback { .. } => true,
            AuxTrainStep::Abort => {
                return WalkOutcome::Failed {
                    kind: FailKind::Aborted,
                    fallbacks,
                    visits,
                }
            }
        };
        if ok {
            fails = 0;
        } else {
            fails += 1;
            if fails > CONSEC_FAIL_MAX {
                return WalkOutcome::Failed {
                    kind: FailKind::Transport,
                    fallbacks,
                    visits,
                };
            }
        }
        pc += 1;
    }
    WalkOutcome::Failed {
        kind: FailKind::Overrun,
        fallbacks,
        visits,
    }
}

/// Seek the next `ExpectTrained` step (EQ-done early exit target).
fn seek_expect(plan: &AuxTrainPlan, from: usize) -> Option<usize> {
    let mut i = from.saturating_add(1);
    while i < plan.len {
        if let Some(Some(AuxTrainStep::ExpectTrained { .. })) = plan.steps.get(i) {
            return Some(i);
        }
        i += 1;
    }
    None
}

// ---------------------------------------------------------------------------
// Dynamic eval-driven trainer: closes CR/EQ loops on live eval.
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DynOutcome {
    Converged { reads: u32 },
    Exhausted,
    Transport,
}

fn bump_all(levels: &mut [u8; MAX_SINK_LANES]) -> bool {
    // Returns true when every lane already sits at the rail.
    let mut railed = true;
    let mut lane = 0;
    while lane < MAX_SINK_LANES {
        match levels.get(lane) {
            Some(&v) if v < MAX_DRIVE_LEVEL => {
                railed = false;
            }
            _ => {}
        }
        lane += 1;
    }
    if !railed {
        lane = 0;
        while lane < MAX_SINK_LANES {
            if let Some(slot) = levels.get_mut(lane) {
                if *slot < MAX_DRIVE_LEVEL {
                    *slot += 1;
                }
            }
            lane += 1;
        }
    }
    railed
}

fn program_all(
    sink: &mut SimDpSink,
    stub: &mut SourceStub,
    vs: &[u8; MAX_SINK_LANES],
    pe: &[u8; MAX_SINK_LANES],
) -> bool {
    let mut lane = 0;
    while lane < MAX_SINK_LANES {
        let (v, p) = match (vs.get(lane), pe.get(lane)) {
            (Some(&v), Some(&p)) => (v, p),
            _ => return false,
        };
        if aux_write(sink, 0x103 + lane as u32, &[v | (p << 2)]).is_err() {
            return false;
        }
        lane += 1;
    }
    // Stub mirrors the DPCD program (uniform ramps in this trainer).
    if let (Some(&v), Some(&p)) = (vs.first(), pe.first()) {
        stub.program_all(v, p);
    }
    check_coherence(sink, stub)
}

/// Train one config end-to-end: link config, TPS1 + eval-gated CR loop,
/// TPS2 + eval-gated EQ loop. Returns how the attempt ended.
pub fn drive_dynamic(
    sink: &mut SimDpSink,
    stub: &mut SourceStub,
    rate: LinkRate,
    lanes: u8,
) -> DynOutcome {
    if aux_write(sink, 0x600, &[0x01]).is_err() {
        return DynOutcome::Transport;
    }
    stub.program_link(rate, lanes);
    if aux_write(sink, 0x100, &[dpcd_rate_code(rate)]).is_err() {
        return DynOutcome::Transport;
    }
    if aux_write(sink, 0x101, &[lanes]).is_err() {
        return DynOutcome::Transport;
    }
    let mut reads = 0u32;
    let mut fails = 0u32;
    // Clock recovery at TPS1.
    stub.emit_pattern(1);
    if aux_write(sink, 0x102, &[0x01]).is_err() {
        return DynOutcome::Transport;
    }
    let mut vs = [0u8; MAX_SINK_LANES];
    let mut pe = [0u8; MAX_SINK_LANES];
    if !program_all(sink, stub, &vs, &pe) {
        return DynOutcome::Transport;
    }
    let mut same = 0u8;
    let mut it = 0u32;
    let cr = loop {
        if it >= DYN_ITER_MAX {
            break false;
        }
        it += 1;
        let (st, req) = match (aux_read(sink, 0x202, 3), aux_read(sink, 0x206, 2)) {
            (Ok(b), Ok(a)) => {
                fails = 0;
                reads += 2;
                (
                    decode_lane_status(&[b[0], b[1], b[2]]),
                    decode_adjust_request(&[a[0], a[1]]),
                )
            }
            _ => {
                fails += 1;
                if fails > CONSEC_FAIL_MAX {
                    return DynOutcome::Transport;
                }
                continue;
            }
        };
        if eval_cr_done(&st, lanes) {
            break true;
        }
        let next = next_drive_levels(&req, lanes, vs, pe);
        if next.unchanged {
            // Sink asks for nothing new: push harder unless railed, else
            // count the round against the same-level bound.
            if bump_all(&mut vs) {
                same += 1;
                if same > SAME_LEVEL_MAX {
                    break false;
                }
            } else if !program_all(sink, stub, &vs, &pe) {
                return DynOutcome::Transport;
            }
        } else {
            same = 0;
            vs = next.vs;
            pe = next.pe;
            if !program_all(sink, stub, &vs, &pe) {
                return DynOutcome::Transport;
            }
        }
    };
    if !cr {
        return DynOutcome::Exhausted;
    }
    // Channel EQ at TPS2, swing held at the CR level is scripted max here
    // because the echo sink reports CR at the ramped level.
    stub.emit_pattern(2);
    if aux_write(sink, 0x102, &[0x02]).is_err() {
        return DynOutcome::Transport;
    }
    same = 0;
    it = 0;
    loop {
        if it >= DYN_ITER_MAX {
            return DynOutcome::Exhausted;
        }
        it += 1;
        let (st, req) = match (aux_read(sink, 0x202, 3), aux_read(sink, 0x206, 2)) {
            (Ok(b), Ok(a)) => {
                fails = 0;
                reads += 2;
                (
                    decode_lane_status(&[b[0], b[1], b[2]]),
                    decode_adjust_request(&[a[0], a[1]]),
                )
            }
            _ => {
                fails += 1;
                if fails > CONSEC_FAIL_MAX {
                    return DynOutcome::Transport;
                }
                continue;
            }
        };
        if eval_eq_done(&st, lanes) {
            return DynOutcome::Converged { reads };
        }
        let next = next_drive_levels(&req, lanes, vs, pe);
        if next.unchanged {
            if bump_all(&mut pe) {
                same += 1;
                if same > SAME_LEVEL_MAX {
                    return DynOutcome::Exhausted;
                }
            } else if !program_all(sink, stub, &vs, &pe) {
                return DynOutcome::Transport;
            }
        } else {
            same = 0;
            vs = next.vs;
            pe = next.pe;
            if !program_all(sink, stub, &vs, &pe) {
                return DynOutcome::Transport;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{drive_dynamic, drive_plan, DynOutcome, FailKind, SourceStub, WalkOutcome};
    use nv_win_core::gpu::display::dp_aux_train::{dp_aux_train_sequence, AuxTrainInputs};
    use nv_win_core::gpu::display::dp_link_model::LinkRate;
    use nv_win_core::gpu::display::dp_train_sequence::LinkCaps;
    use nv_win_core::gpu::display::sim_dp_sink::{SimDpSink, SinkProfile};

    fn inputs(pclk: u32) -> AuxTrainInputs {
        AuxTrainInputs {
            pixel_clock_khz: pclk,
            bpp: 24,
            caps: LinkCaps {
                max_rate: LinkRate::Hbr3,
                max_lanes: 4,
                fec: false,
            },
        }
    }

    #[test]
    fn rehearsal_clean_converges_first_try() {
        // [A] 1080p60 against a clean sink: full plan walk converges at
        // the minimal config with zero fallbacks; live eval verifies EQ;
        // stub and DPCD agree on every program.
        let plan = dp_aux_train_sequence(&inputs(148_500)).unwrap();
        let mut sink = SimDpSink::new(SinkProfile::CleanHbr3x4);
        let mut stub = SourceStub::new();
        let out = drive_plan(&mut sink, &mut stub, &plan);
        match out {
            WalkOutcome::Converged {
                rate,
                lanes,
                fallbacks,
                verified,
                coherent,
                incoherent,
                ..
            } => {
                assert_eq!((rate, lanes), (LinkRate::Hbr2, 1));
                assert_eq!(fallbacks, 0);
                assert!(verified);
                assert!(coherent > 0);
                assert_eq!(incoherent, 0);
            }
            other => panic!("clean link must converge: {:?}", other),
        }
        assert_eq!(sink.trained_link(), Some((LinkRate::Hbr2, 1)));
        // Source stub saw TPS1 then TPS2 and ends on TPS2.
        assert!(stub.pattern_writes[1] >= 1);
        assert!(stub.pattern_writes[2] >= 1);
        assert_eq!(stub.pattern, 2);
    }

    #[test]
    fn rehearsal_dynamic_marginal_falls_back_then_converges() {
        // [A] Eval-driven training: HBR3 CR exhausts (max rail, no
        // progress) and the HBR2 fallback converges with trained state.
        let mut sink = SimDpSink::new(SinkProfile::MarginalCable);
        let mut stub = SourceStub::new();
        assert_eq!(
            drive_dynamic(&mut sink, &mut stub, LinkRate::Hbr3, 4),
            DynOutcome::Exhausted
        );
        assert_eq!(sink.trained_link(), None);
        match drive_dynamic(&mut sink, &mut stub, LinkRate::Hbr2, 4) {
            DynOutcome::Converged { .. } => {}
            _ => panic!("HBR2 must converge on a marginal cable"),
        }
        assert_eq!(sink.trained_link(), Some((LinkRate::Hbr2, 4)));
        // Full plan walk takes the fallback edge and converges there.
        let plan = dp_aux_train_sequence(&AuxTrainInputs {
            pixel_clock_khz: 800_000,
            bpp: 24,
            caps: LinkCaps {
                max_rate: LinkRate::Hbr3,
                max_lanes: 4,
                fec: false,
            },
        })
        .unwrap();
        let mut sink2 = SimDpSink::new(SinkProfile::MarginalCable);
        let mut stub2 = SourceStub::new();
        match drive_plan(&mut sink2, &mut stub2, &plan) {
            WalkOutcome::Converged { fallbacks, .. } => assert!(fallbacks >= 1),
            WalkOutcome::Failed { .. } => panic!("fallback must converge"),
        }
        assert_eq!(sink2.trained_link(), Some((LinkRate::Hbr2, 4)));
    }

    #[test]
    fn rehearsal_all_fail_reaches_abort() {
        // [A] Stuck profiles walk every fallback edge to terminal Abort
        // with no trained state and a bounded visit count.
        for profile in [SinkProfile::CrStuck, SinkProfile::EqStuck] {
            let plan = dp_aux_train_sequence(&inputs(148_500)).unwrap();
            let mut sink = SimDpSink::new(profile);
            let mut stub = SourceStub::new();
            match drive_plan(&mut sink, &mut stub, &plan) {
                WalkOutcome::Failed {
                    kind: FailKind::Aborted,
                    ..
                } => {}
                other => panic!("stuck link must abort, got {:?}", other),
            }
            assert_eq!(sink.trained_link(), None);
        }
    }

    #[test]
    fn rehearsal_gentle_flaky_converges() {
        // [A] Sparse transport faults are absorbed by the retry accounting
        // and the link still trains first try.
        let plan = dp_aux_train_sequence(&inputs(148_500)).unwrap();
        let mut sink = SimDpSink::new(SinkProfile::FlakyAux {
            defer_every: 7,
            nack_every: 13,
            timeout_every: 31,
        });
        let mut stub = SourceStub::new();
        match drive_plan(&mut sink, &mut stub, &plan) {
            WalkOutcome::Converged { verified, .. } => assert!(verified),
            WalkOutcome::Failed { .. } => panic!("sparse faults must not kill training"),
        }
        assert_eq!(sink.trained_link(), Some((LinkRate::Hbr2, 1)));
    }

    #[test]
    fn rehearsal_harsh_flaky_stays_bounded() {
        // [A] Dense faults may kill training, but the walk always
        // terminates without overrun or panic.
        let plan = dp_aux_train_sequence(&inputs(148_500)).unwrap();
        let mut sink = SimDpSink::new(SinkProfile::FlakyAux {
            defer_every: 3,
            nack_every: 11,
            timeout_every: 29,
        });
        let mut stub = SourceStub::new();
        if let WalkOutcome::Failed {
            kind: FailKind::Overrun,
            ..
        } = drive_plan(&mut sink, &mut stub, &plan)
        {
            panic!("walk must stay bounded");
        }
    }

    #[test]
    fn rehearsal_all_timeout_fails_transport() {
        // [A] Every transaction timing out fails the walk closed via the
        // transport branch (no hang, no trained state).
        let plan = dp_aux_train_sequence(&inputs(148_500)).unwrap();
        let mut sink = SimDpSink::new(SinkProfile::FlakyAux {
            defer_every: 1,
            nack_every: 0,
            timeout_every: 0,
        });
        let mut stub = SourceStub::new();
        match drive_plan(&mut sink, &mut stub, &plan) {
            WalkOutcome::Failed {
                kind: FailKind::Transport,
                ..
            } => {}
            other => panic!("total timeout must fail transport, got {:?}", other),
        }
        assert_eq!(sink.trained_link(), None);
    }

    #[test]
    fn rehearsal_link_loss_fails_closed() {
        // [A] Link loss mid-training cannot converge; the walk ends
        // without trained state.
        let plan = dp_aux_train_sequence(&inputs(148_500)).unwrap();
        let mut sink = SimDpSink::new(SinkProfile::LinkLossAfterReads(3));
        let mut stub = SourceStub::new();
        match drive_plan(&mut sink, &mut stub, &plan) {
            WalkOutcome::Converged { .. } => panic!("dead link must not converge"),
            WalkOutcome::Failed { .. } => {}
        }
        assert_eq!(sink.trained_link(), None);
    }

    #[test]
    fn rehearsal_fault_matrix_terminates_and_agrees() {
        // [A] Seeded fault matrix: every run terminates (never Overrun),
        // convergence always agrees with the sink's latched state, and
        // reruns are bit-identical.
        let run = |seed: u64| {
            let profile = match seed % 7 {
                0 => SinkProfile::CleanHbr3x4,
                1 => SinkProfile::MarginalCable,
                2 => SinkProfile::CrStuck,
                3 => SinkProfile::EqStuck,
                4 => SinkProfile::FlakyAux {
                    defer_every: (seed % 6) as u32,
                    nack_every: ((seed / 6) % 6) as u32,
                    timeout_every: ((seed / 36) % 6) as u32,
                },
                5 => SinkProfile::LinkLossAfterReads((seed % 10) as u32),
                _ => SinkProfile::CleanHbr3x4,
            };
            let pclk = [148_500u32, 594_000, 800_000][(seed / 7 % 3) as usize];
            let plan = dp_aux_train_sequence(&inputs(pclk)).unwrap();
            let mut sink = SimDpSink::new(profile);
            let mut stub = SourceStub::new();
            let out = drive_plan(&mut sink, &mut stub, &plan);
            (out, sink.trained_link())
        };
        let mut seed = 0u64;
        while seed < 64 {
            let (out, trained) = run(seed);
            match out {
                WalkOutcome::Converged { rate, lanes, .. } => {
                    assert_eq!(trained, Some((rate, lanes)));
                }
                WalkOutcome::Failed {
                    kind: FailKind::Overrun,
                    ..
                } => panic!("seed {} overran", seed),
                WalkOutcome::Failed { .. } => {}
            }
            // Determinism: rerun agrees exactly.
            assert_eq!(run(seed), (out, trained));
            seed += 1;
        }
    }
}
