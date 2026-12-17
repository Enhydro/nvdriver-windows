//! Gate-5b EVO channel and push executor seat.
//!
//! This is deliberately a plan-only skeleton. It consults the gate-6
//! FlipChain permit before reading request state and returns no channel
//! operation unless admitted. The current `PresentGate` is deny-by-default,
//! so this seat cannot reach any mutating operation under current selectors.
//! This file stays plan-only; the C4 fast publication capability lives in
//! the sibling `g5b_publish` module and still has no live channel state.
//!
//! IRQL: pure planning is nonblocking and may run at `<= DISPATCH_LEVEL`
//! Caller must hold the adapter `state_lock`; `consult_gate6` reads authorization
//! fields protected by that lock. Accepted §11.5 split: fast flip publication
//! is bounded/non-waiting at `<= DISPATCH_LEVEL`; channel allocation, initial
//! modeset push and timeout polling remain `PASSIVE_LEVEL`. Mapping/barrier
//! evidence and the numeric GET ceiling remain open; see
//! `docs/C4_PROGRAMFLIP_SEAT.md` §12 and
//! `docs/STAGE_B_FLIP_WIRING_PLAN.md` §11.5/§11.6.
//! Stack use is fixed-size and well below 1 KiB.

use crate::dxgk::PresentGate;
use nv_win_core::gpu::display::evo_channel_model::{
    ChannelPlan, EvoChannelKind, MAX_PLAN_CHANNELS,
};
use nv_win_core::hw_gate::{Gate6Stage, GateDecision};

/// Narrow gate-6 consult seam for the planner.
///
/// Production passes `PresentGate` (deny-by-default). Keeping the consult
/// behind a small trait lets sibling tests exercise Allow-path plan shape
/// with a fake gate without changing the production `opt_in_present: false`
/// literal in `present_gate.rs`.
pub trait Gate6Consult {
    fn consult_gate6(&self, requested: Gate6Stage) -> GateDecision;
}

impl Gate6Consult for PresentGate {
    fn consult_gate6(&self, requested: Gate6Stage) -> GateDecision {
        PresentGate::consult_gate6(self, requested)
    }
}

/// Ordered shell actions corresponding to the pure channel/ctxdma model.
/// These values describe work only; they do not invoke RM or touch memory.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum G5bStep {
    EstablishInstMem,
    EstablishRamht,
    AllocateCommon,
    AllocateRoot,
    RegisterPushbuffer(EvoChannelKind, u32),
    AllocateChannel(EvoChannelKind, u32),
}

/// Fixed-size plan returned only after the gate consult. `steps[..len]` is
/// Core first, then each selected Window channel, matching `ChannelPlan`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct G5bStepPlan {
    pub steps: [Option<G5bStep>; MAX_G5B_STEPS],
    pub len: u8,
}

const MAX_G5B_STEPS: usize = 4 + 2 * MAX_PLAN_CHANNELS;

/// Inputs already validated by their owning G5-1/G5-5 planners.
/// `ChannelPlan` is the same pure EVO model used by offline rehearsal. This
/// 5b seat accepts only Core plus Window channels; cursor/Pio channels must be
/// omitted by the caller and are deferred to a later cursor seat.
#[derive(Clone, Copy, Debug)]
pub struct G5bRequest<'a> {
    pub channel_plan: &'a ChannelPlan,
    pub instmem_carve_ready: bool,
    pub ramht_ready: bool,
}

/// Gate-first outcome. `Denied` is the only result reachable with today's
/// default `PresentGate`; `InvalidPlan` and `PlanOnly` are future pure-shell
/// outcomes and still perform no hardware or RM operation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum G5bSeatOutcome {
    Denied,
    InvalidPlan,
    PlanOnly(G5bStepPlan),
}

/// Which half of an interlocked update a publication descriptor targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum G5bPutChannel {
    Core,
    Window,
}

/// Caller-computed channel PUT target. It carries no mapped address and
/// cannot perform a write by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PutPublication {
    pub channel: G5bPutChannel,
    pub put_value: u32,
}

/// Pure description of the required paired publication ordering. The
/// eventual hardware executor must write both PUTs in this order, with no
/// GET reads or waits between them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct G5bPutPairPlan {
    pub first: PutPublication,
    pub second: PutPublication,
    /// Maximum GET reads per channel in the separate post-PUT sampler.
    /// No GET read is permitted between the Core and Window PUT writes.
    pub max_get_reads_per_channel: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum G5bPushPlanOutcome {
    Denied,
    Invalid,
    Plan(G5bPutPairPlan),
}

/// Gate-first, non-mutating C4 publication planner.
///
/// IRQL: caller's current level, constrained to `<= DISPATCH_LEVEL` by the
/// fast-push caller contract; pure and nonblocking. Caller must hold the
/// adapter `state_lock`: `consult_gate6` reads `PresentGate` authorization
/// fields written under that lock. This function does not issue either PUT
/// or perform GET polling.
pub fn plan_interlocked_publication(
    gate: &impl Gate6Consult,
    core: PutPublication,
    window: PutPublication,
    max_get_reads_per_channel: u16,
) -> G5bPushPlanOutcome {
    let decision = gate.consult_gate6(Gate6Stage::FlipChain);
    if decision != GateDecision::Allow {
        return G5bPushPlanOutcome::Denied;
    }
    if core.channel != G5bPutChannel::Core
        || window.channel != G5bPutChannel::Window
        || max_get_reads_per_channel == 0
    {
        return G5bPushPlanOutcome::Invalid;
    }
    G5bPushPlanOutcome::Plan(G5bPutPairPlan {
        first: core,
        second: window,
        max_get_reads_per_channel,
    })
}

/// Consult the single gate-6 permit first, then make a non-mutating plan.
///
/// IRQL: caller's current level, constrained to `<= DISPATCH_LEVEL` by the
/// fast-push caller contract; pure and nonblocking. Caller must hold the
/// adapter `state_lock` because `consult_gate6` reads authorization fields
/// that are written under that lock.
pub fn consult_and_plan(gate: &impl Gate6Consult, request: &G5bRequest<'_>) -> G5bSeatOutcome {
    let decision = gate.consult_gate6(Gate6Stage::FlipChain);
    if decision != GateDecision::Allow {
        return G5bSeatOutcome::Denied;
    }

    if !request.instmem_carve_ready || !request.ramht_ready {
        return G5bSeatOutcome::InvalidPlan;
    }
    let channel_plan = request.channel_plan;
    if channel_plan.channel_count < 2 || channel_plan.channel_count > channel_plan.channels.len() {
        return G5bSeatOutcome::InvalidPlan;
    }

    let mut out = G5bStepPlan {
        steps: [None; MAX_G5B_STEPS],
        len: 0,
    };
    if !push_step(&mut out, G5bStep::EstablishInstMem) {
        return G5bSeatOutcome::InvalidPlan;
    }
    if !push_step(&mut out, G5bStep::EstablishRamht) {
        return G5bSeatOutcome::InvalidPlan;
    }
    if !push_step(&mut out, G5bStep::AllocateCommon) {
        return G5bSeatOutcome::InvalidPlan;
    }
    if !push_step(&mut out, G5bStep::AllocateRoot) {
        return G5bSeatOutcome::InvalidPlan;
    }

    let mut saw_core = false;
    let mut saw_window = false;
    let mut observed_channels = 0usize;
    for channel in channel_plan
        .channels
        .iter()
        .take(channel_plan.channel_count)
        .flatten()
    {
        observed_channels = observed_channels.saturating_add(1);
        match channel.kind {
            EvoChannelKind::Core if channel.instance == 0 && !saw_core => saw_core = true,
            EvoChannelKind::Window if saw_core => saw_window = true,
            _ => return G5bSeatOutcome::InvalidPlan,
        }
        if channel.kind.is_dma() {
            if channel.pushbuffer.is_none() {
                return G5bSeatOutcome::InvalidPlan;
            }
            if !push_step(
                &mut out,
                G5bStep::RegisterPushbuffer(channel.kind, channel.instance),
            ) {
                return G5bSeatOutcome::InvalidPlan;
            }
        }
        if !push_step(
            &mut out,
            G5bStep::AllocateChannel(channel.kind, channel.instance),
        ) {
            return G5bSeatOutcome::InvalidPlan;
        }
    }
    if !saw_core || !saw_window || observed_channels != channel_plan.channel_count {
        return G5bSeatOutcome::InvalidPlan;
    }
    G5bSeatOutcome::PlanOnly(out)
}

fn push_step(plan: &mut G5bStepPlan, step: G5bStep) -> bool {
    let Some(next_len) = plan.len.checked_add(1) else {
        return false;
    };
    let Some(slot) = plan.steps.get_mut(usize::from(plan.len)) else {
        return false;
    };
    *slot = Some(step);
    plan.len = next_len;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use nv_win_core::gpu::display::evo_channel_model::{
        PlannedChannel, PushbufferDesc, ADDR_SYSMEM,
    };
    use nv_win_core::hw_gate::DenyReason;

    struct AllowGate;

    impl Gate6Consult for AllowGate {
        fn consult_gate6(&self, _requested: Gate6Stage) -> GateDecision {
            GateDecision::Allow
        }
    }

    fn core_publication() -> PutPublication {
        PutPublication {
            channel: G5bPutChannel::Core,
            put_value: 0x100,
        }
    }

    fn window_publication() -> PutPublication {
        PutPublication {
            channel: G5bPutChannel::Window,
            put_value: 0x200,
        }
    }

    fn fixture_channel_plan() -> ChannelPlan {
        let pb = PushbufferDesc {
            phys_addr: 0x1000,
            address_space: ADDR_SYSMEM,
            cache_snoop: 0,
        };
        let channels = [
            PlannedChannel {
                kind: EvoChannelKind::Core,
                instance: 0,
                pushbuffer: Some(pb),
                initial_put: 0,
            },
            PlannedChannel {
                kind: EvoChannelKind::Window,
                instance: 0,
                pushbuffer: Some(pb),
                initial_put: 0,
            },
        ];
        match ChannelPlan::build(1, 2, 3, 4, 5, 6, &channels) {
            Ok(plan) => plan,
            Err(_) => panic!("fixture channel plan must build"),
        }
    }

    fn expected_channel_plan() -> G5bStepPlan {
        let steps = [
            Some(G5bStep::EstablishInstMem),
            Some(G5bStep::EstablishRamht),
            Some(G5bStep::AllocateCommon),
            Some(G5bStep::AllocateRoot),
            Some(G5bStep::RegisterPushbuffer(EvoChannelKind::Core, 0)),
            Some(G5bStep::AllocateChannel(EvoChannelKind::Core, 0)),
            Some(G5bStep::RegisterPushbuffer(EvoChannelKind::Window, 0)),
            Some(G5bStep::AllocateChannel(EvoChannelKind::Window, 0)),
        ];
        let mut plan = G5bStepPlan {
            steps: [None; MAX_G5B_STEPS],
            len: 0,
        };
        for (slot, step) in plan.steps.iter_mut().zip(steps) {
            *slot = step;
            plan.len += 1;
        }
        plan
    }

    #[test]
    fn production_gate_denies_both_planners() {
        let gate = PresentGate::new();
        assert_eq!(
            gate.consult_gate6(Gate6Stage::FlipChain),
            GateDecision::Deny(DenyReason::NoOptIn)
        );
        assert_eq!(
            plan_interlocked_publication(&gate, core_publication(), window_publication(), 8),
            G5bPushPlanOutcome::Denied
        );
        let plan = fixture_channel_plan();
        let request = G5bRequest {
            channel_plan: &plan,
            instmem_carve_ready: true,
            ramht_ready: true,
        };
        assert_eq!(consult_and_plan(&gate, &request), G5bSeatOutcome::Denied);
    }

    #[test]
    fn allow_gate_plans_core_then_window_put_pair() {
        let outcome =
            plan_interlocked_publication(&AllowGate, core_publication(), window_publication(), 8);
        assert_eq!(
            outcome,
            G5bPushPlanOutcome::Plan(G5bPutPairPlan {
                first: core_publication(),
                second: window_publication(),
                max_get_reads_per_channel: 8,
            })
        );
    }

    #[test]
    fn allow_gate_rejects_wrong_channel_pair() {
        let swapped_core = PutPublication {
            channel: G5bPutChannel::Window,
            put_value: 0x100,
        };
        let swapped_window = PutPublication {
            channel: G5bPutChannel::Core,
            put_value: 0x200,
        };
        assert_eq!(
            plan_interlocked_publication(&AllowGate, swapped_core, window_publication(), 8),
            G5bPushPlanOutcome::Invalid
        );
        assert_eq!(
            plan_interlocked_publication(&AllowGate, core_publication(), swapped_window, 8),
            G5bPushPlanOutcome::Invalid
        );
    }

    #[test]
    fn allow_gate_rejects_zero_get_budget() {
        assert_eq!(
            plan_interlocked_publication(&AllowGate, core_publication(), window_publication(), 0),
            G5bPushPlanOutcome::Invalid
        );
    }

    #[test]
    fn allow_gate_plans_channel_step_order() {
        let plan = fixture_channel_plan();
        let request = G5bRequest {
            channel_plan: &plan,
            instmem_carve_ready: true,
            ramht_ready: true,
        };
        assert_eq!(
            consult_and_plan(&AllowGate, &request),
            G5bSeatOutcome::PlanOnly(expected_channel_plan())
        );
    }
}
