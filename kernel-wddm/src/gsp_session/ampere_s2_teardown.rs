//! M1 S2 teardown execution seat (plan s11.7 Item 2(c), R12):
//! PASSIVE_LEVEL, serialized execute-then-apply driver over the pure
//! core `scanout_teardown_model` walker. A walker action is applied
//! only after its hardware execution succeeded, so a failed
//! execution is re-emitted by the next call and converged model
//! state never proves hardware state (R4/F3 gap remains OPEN).
//!
//! Executor failure unwind uses the same driver on the failed slot
//! only (free ctxdma -> leaf-only GMMU unmap -> slot free), leaving
//! the session planner, arena, window channel, and other slots
//! intact. The full-session seat (TDR/power/mode-change) is present
//! for the future wiring but has no caller in this landing.
//!
//! IRQL/lock: PASSIVE_LEVEL only, never under `state_lock` or any
//! spinlock (caller holds the executor discipline; chain bookkeeping
//! calls take their own lock boundary).

use super::{GspRuntimeSession, S2SlotState};
use crate::vblank_chain::VblankChainState;
use nv_win_core::gpu::display::scanout_register_model::S2StepIo;
use nv_win_core::gpu::display::scanout_teardown_model::{
    apply_teardown_action, next_teardown_action, S2TeardownState, SlotTeardownState,
    TeardownAction, TeardownEvent,
};

const MAX_TEARDOWN_ACTIONS: usize = 32;

fn slot_teardown_state(slot: &S2SlotState, clear_residency: bool) -> SlotTeardownState {
    let (mapped, map_verified, ctxdma_bound) = match slot.steps.as_ref() {
        Some(steps) => (
            steps.map.is_some(),
            steps.map_verified,
            steps.ctxdma.is_some(),
        ),
        None => (false, false, false),
    };
    SlotTeardownState {
        occupied: true,
        mapped,
        map_verified,
        ctxdma_bound,
        resident: clear_residency,
        proof_live: clear_residency,
    }
}

fn build_slot_model(session: &GspRuntimeSession, slot: usize) -> Option<S2TeardownState> {
    let slot_state = session.s2_slots.get(slot)?.as_ref()?;
    let mut model = S2TeardownState::new();
    let dest = model.slots.get_mut(slot)?;
    *dest = slot_teardown_state(slot_state, false);
    Some(model)
}

fn build_session_model(session: &GspRuntimeSession) -> S2TeardownState {
    let mut model = S2TeardownState::new();
    let mut index = 0usize;
    while index < session.s2_slots.len() {
        if let Some(Some(slot)) = session.s2_slots.get(index) {
            if let Some(dest) = model.slots.get_mut(index) {
                *dest = slot_teardown_state(slot, true);
            }
        }
        index += 1;
    }
    model.planner_live = session.s2_planner.is_some();
    model.arena_session_live = session.s2_arena_dma.is_some();
    model.window_handle_live = session.window_channel != 0;
    model
}

fn execute_teardown_action(
    session: &mut GspRuntimeSession,
    cap: &mut dyn S2StepIo,
    chain: &mut VblankChainState,
    action: TeardownAction,
) -> bool {
    match action {
        TeardownAction::InvalidateResidency(slot) => {
            let resident = crate::vblank_chain::note_buffer_resident(chain, slot, false);
            let unregistered = crate::vblank_chain::unregister_buffer(chain, slot);
            resident != 2 && unregistered != 2
        }
        TeardownAction::UnbindCtxdma(slot) => {
            let handle = session
                .s2_slots
                .get(slot)
                .and_then(|s| s.as_ref())
                .and_then(|s| s.steps.as_ref())
                .and_then(|steps| steps.ctxdma);
            match handle {
                Some(ctxdma) => cap.free_ctxdma(ctxdma).is_ok(),
                None => false,
            }
        }
        TeardownAction::UnmapSlot(slot) => {
            let plan = session
                .s2_slots
                .get(slot)
                .and_then(|s| s.as_ref())
                .and_then(|s| s.steps.as_ref())
                .and_then(|steps| steps.map);
            match plan {
                Some(plan) => session.ampere_s2_clear_arena(&plan),
                None => true,
            }
        }
        TeardownAction::FreeSlot(slot) => {
            let handle = session
                .s2_slots
                .get(slot)
                .and_then(|s| s.as_ref())
                .map(|s| s.handle);
            match (session.s2_planner.as_mut(), handle) {
                (Some(planner), Some(handle)) => planner.free(handle).is_ok(),
                _ => false,
            }
        }
        TeardownAction::DropPlanner
        | TeardownAction::DropArenaSession
        | TeardownAction::ClearWindowHandle => true,
    }
}

fn apply_session_action(session: &mut GspRuntimeSession, action: TeardownAction) {
    match action {
        TeardownAction::UnbindCtxdma(slot) => {
            if let Some(steps) = session
                .s2_slots
                .get_mut(slot)
                .and_then(|s| s.as_mut())
                .and_then(|s| s.steps.as_mut())
            {
                steps.ctxdma = None;
                steps.channel = None;
            }
        }
        TeardownAction::UnmapSlot(slot) => {
            if let Some(steps) = session
                .s2_slots
                .get_mut(slot)
                .and_then(|s| s.as_mut())
                .and_then(|s| s.steps.as_mut())
            {
                steps.map = None;
                steps.map_verified = false;
            }
        }
        TeardownAction::FreeSlot(slot) => {
            if let Some(entry) = session.s2_slots.get_mut(slot) {
                *entry = None;
            }
        }
        TeardownAction::DropPlanner => session.s2_planner = None,
        TeardownAction::DropArenaSession => {
            if let Some(mut dma) = session.s2_arena_dma.take() {
                dma.free();
            }
        }
        TeardownAction::ClearWindowHandle => session.window_channel = 0,
        TeardownAction::InvalidateResidency(_) => {}
    }
}

fn drive_teardown(
    session: &mut GspRuntimeSession,
    cap: &mut dyn S2StepIo,
    chain: &mut VblankChainState,
    model: &mut S2TeardownState,
    event: TeardownEvent,
) -> bool {
    let mut actions = 0usize;
    while actions < MAX_TEARDOWN_ACTIONS {
        let Some(action) = next_teardown_action(model, event) else {
            return true;
        };
        if !execute_teardown_action(session, cap, chain, action) {
            return false;
        }
        if apply_teardown_action(model, event, action).is_err() {
            return false;
        }
        apply_session_action(session, action);
        actions += 1;
    }
    false
}

/// Execute-then-apply unwind for one failed slot (the executor's
/// undo ladder): free ctxdma -> leaf-only unmap -> slot free. The
/// session planner, arena, window handle, and other slots persist.
pub(crate) fn ampere_s2_teardown_slot(
    session: &mut GspRuntimeSession,
    cap: &mut dyn S2StepIo,
    chain: &mut VblankChainState,
    slot: usize,
) -> bool {
    let Some(mut model) = build_slot_model(session, slot) else {
        return false;
    };
    drive_teardown(session, cap, chain, &mut model, TeardownEvent::TdrReset)
}

/// Full-session M1 seat across TDR/power/mode-change (unwired in this
/// landing: no DDI/TDR/power caller is added; the default deny and
/// single-capability gates keep it unreachable).
#[allow(dead_code)]
pub(crate) fn ampere_s2_teardown_session(
    session: &mut GspRuntimeSession,
    cap: &mut dyn S2StepIo,
    chain: &mut VblankChainState,
    event: TeardownEvent,
) -> bool {
    let mut model = build_session_model(session);
    drive_teardown(session, cap, chain, &mut model, event)
}
