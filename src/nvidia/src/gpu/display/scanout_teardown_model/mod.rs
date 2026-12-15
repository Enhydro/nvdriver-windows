#![forbid(unsafe_code)]

//! M1 teardown-seat model for the S2 scanout registration
//! session (roadmap s11.7 Item 2(c)): pure, heap-free ordering
//! of slot/steps/planner/arena/window teardown across
//! mode-change flush, TDR reset, and power-down (D3 entry).
//!
//! Composition: this seat model runs INSIDE the gate-5
//! rollback tiers (`docs/GATE5_ROLLBACK.md`): chain
//! disarm/mask/blank/quiesce and EVO channel teardown precede
//! these frees; the seat never frees while a channel may still
//! reference the surface (s8.3). Within the seat the order is
//! exact reverse of registration: invalidate residency/proof
//! FIRST (the F-A4 class — no slot may remain resident-marked
//! across teardown, cf. the s11.6 proof-clear sequence), then
//! unbind ctxdma (bare free, no unbind control), leaf-only
//! unmap, slot free, planner drop, arena-session drop, window
//! handle clear. Mode-change flush inverts residency only:
//! registrations survive flush/confirm (s8), so slots, planner,
//! arena, and window persist.
//!
//! Executor contract (R12, for the kernel glue): the walker
//! functions here are pure and bounded, but EXECUTION of the
//! emitted actions is a PASSIVE_LEVEL-only, serialized
//! next -> execute -> apply loop (plan s11.5 IRQL split): never
//! under `state_lock` or any spinlock, never at DISPATCH_LEVEL
//! or above, and never concurrently from two threads. A
//! diagnosis/interrupt path at raised IRQL may only snapshot
//! intent; the slow executor performs the actions.
//!
//! Single-phase precondition (R4, the admitted F3 gap):
//! `apply_teardown_action` commits model state with no execute
//! result. Glue must therefore apply an action ONLY AFTER its
//! hardware execution succeeded (execute-then-apply), so a
//! failed execution is re-emitted by the next call; applying
//! before execution is safe only if that execution cannot fail.
//! Converged model state alone never proves hardware state.
//!
//! Arena-borrow constraint (for the kernel glue): the
//! registration session's builder owns the arena borrow for
//! its lifetime (see `GmmuRegistrationSession`), so
//! `DropArenaSession` here means "end the builder session";
//! the kernel DMA arena buffer itself is freed only after
//! that, by the glue's ownership split (arena outlives the
//! builder session — see the Item 2(a) plan note).

/// Teardown trigger for the S2 seat.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeardownEvent {
    /// Mode-set/flush: residency invalidation only; the
    /// registration (slots/planner/arena/window) survives.
    ModeChangeFlush,
    /// TDR reset: full reverse teardown to an empty session.
    TdrReset,
    /// Power-down (D3 entry): full reverse teardown; resume
    /// builds a fresh session.
    PowerDown,
}

/// One atomic seat-teardown step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeardownAction {
    /// Clear residency + proof for the slot (F-A4 class; first
    /// action class in every full teardown). Clears both the
    /// resident mark and the proof-live mark (R5).
    InvalidateResidency(usize),
    /// Bare-free the slot's ISO ctxdma.
    UnbindCtxdma(usize),
    /// Leaf-only GMMU unmap of the slot's plan.
    UnmapSlot(usize),
    /// Free the slot's planner allocation.
    FreeSlot(usize),
    /// Drop the session planner (all slots freed first).
    DropPlanner,
    /// End the registration builder session (arena borrow ends;
    /// the arena DMA itself is glue-owned, freed after this).
    DropArenaSession,
    /// Clear the retained window-channel handle.
    ClearWindowHandle,
}

/// Per-slot teardown-relevant state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SlotTeardownState {
    pub occupied: bool,
    pub mapped: bool,
    pub map_verified: bool,
    pub ctxdma_bound: bool,
    pub resident: bool,
    /// A live flip proof (`Finished` notifier proof) is still
    /// held against this slot. Cleared by `InvalidateResidency`
    /// together with `resident` (R5, the F-A4 proof-clear step).
    pub proof_live: bool,
}

/// Whole-seat state the teardown order is computed from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct S2TeardownState {
    pub slots: [SlotTeardownState; 4],
    pub planner_live: bool,
    pub arena_session_live: bool,
    pub window_handle_live: bool,
}

impl S2TeardownState {
    pub const fn new() -> Self {
        Self {
            slots: [SlotTeardownState {
                occupied: false,
                mapped: false,
                map_verified: false,
                ctxdma_bound: false,
                resident: false,
                proof_live: false,
            }; 4],
            planner_live: false,
            arena_session_live: false,
            window_handle_live: false,
        }
    }
}

impl Default for S2TeardownState {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeardownError {
    InvalidOrder,
    BadSlot,
}

/// The next required action for `event` from `state`, or `None`
/// when the teardown for that event is complete. Pure and
/// resumable: applying `None` is a no-op in `apply` terms (the
/// walker has converged, idempotent by construction). Flag
/// phases are independent of `occupied` (E5 F2): an incoherent
/// slot drains residency/binding/mapping before any free, and
/// `FreeSlot` leaves the slot fully default.
pub fn next_teardown_action(
    state: &S2TeardownState,
    event: TeardownEvent,
) -> Option<TeardownAction> {
    for (slot, s) in state.slots.iter().enumerate() {
        // Residency OR proof gates invalidation (R5): a
        // proof-only slot still owes its F-A4 clear.
        if s.resident || s.proof_live {
            return Some(TeardownAction::InvalidateResidency(slot));
        }
    }
    if event == TeardownEvent::ModeChangeFlush {
        return None;
    }
    for (slot, s) in state.slots.iter().enumerate() {
        if s.ctxdma_bound {
            return Some(TeardownAction::UnbindCtxdma(slot));
        }
    }
    for (slot, s) in state.slots.iter().enumerate() {
        // Mapped OR map_verified gates unmap (E5 F2, R6): an
        // incoherent slot (mapped but not occupied, or a stale
        // verified bit with no mapping) must still drain before
        // the planner/arena drop — never converge dirty.
        if s.mapped || s.map_verified {
            return Some(TeardownAction::UnmapSlot(slot));
        }
    }
    for (slot, s) in state.slots.iter().enumerate() {
        if s.occupied {
            return Some(TeardownAction::FreeSlot(slot));
        }
    }
    if state.planner_live {
        return Some(TeardownAction::DropPlanner);
    }
    if state.arena_session_live {
        return Some(TeardownAction::DropArenaSession);
    }
    if state.window_handle_live {
        return Some(TeardownAction::ClearWindowHandle);
    }
    None
}

/// Apply one action, refusing anything but the exact next
/// required action (fail-closed, state unchanged on refusal).
pub fn apply_teardown_action(
    state: &mut S2TeardownState,
    event: TeardownEvent,
    action: TeardownAction,
) -> Result<(), TeardownError> {
    let slot_of = match action {
        TeardownAction::InvalidateResidency(slot)
        | TeardownAction::UnbindCtxdma(slot)
        | TeardownAction::UnmapSlot(slot)
        | TeardownAction::FreeSlot(slot) => Some(slot),
        _ => None,
    };
    if let Some(slot) = slot_of {
        if slot >= state.slots.len() {
            return Err(TeardownError::BadSlot);
        }
    }
    if next_teardown_action(state, event) != Some(action) {
        return Err(TeardownError::InvalidOrder);
    }
    match action {
        TeardownAction::InvalidateResidency(slot) => {
            if let Some(s) = state.slots.get_mut(slot) {
                s.resident = false;
                s.proof_live = false;
            }
        }
        TeardownAction::UnbindCtxdma(slot) => {
            if let Some(s) = state.slots.get_mut(slot) {
                s.ctxdma_bound = false;
            }
        }
        TeardownAction::UnmapSlot(slot) => {
            if let Some(s) = state.slots.get_mut(slot) {
                s.mapped = false;
                s.map_verified = false;
            }
        }
        TeardownAction::FreeSlot(slot) => {
            // Freeing leaves the slot fully default (E5 F2):
            // no flag may survive its slot's free.
            if let Some(s) = state.slots.get_mut(slot) {
                *s = SlotTeardownState::default();
            }
        }
        TeardownAction::DropPlanner => state.planner_live = false,
        TeardownAction::DropArenaSession => state.arena_session_live = false,
        TeardownAction::ClearWindowHandle => state.window_handle_live = false,
    }
    Ok(())
}

#[cfg(test)]
mod tests;
