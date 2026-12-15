//! Deterministic seeded fuzz + order oracle for
//! `scanout_teardown_model` (roadmap Item 2(c), the M1 seat):
//! random slot/flag states and events driven through
//! `next_teardown_action`/`apply_teardown_action` with failure
//! injected at random step indices. Evidence `[V]` offline
//! only: fixed xorshift seeds, no external crates, bounded
//! iterations (house fuzz style, see `fuzz_decoders`).
//!
//! Oracle: the phase order (invalidate < unbind < unmap <
//! free < planner < arena < window) must hold for every
//! emitted sequence; applying the walker's own next action
//! always succeeds; any other action is refused without state
//! change; every prefix is safe (planner/arena/window stay
//! live while slots are occupied) and resumable at the exact
//! failed step; full events converge to an empty seat,
//! mode-change only clears residency + proof.

use nv_win_core::gpu::display::scanout_teardown_model::{
    apply_teardown_action, next_teardown_action, S2TeardownState, SlotTeardownState,
    TeardownAction, TeardownError, TeardownEvent,
};

/// Tiny deterministic xorshift64 PRNG (fixed seeds; no external crates).
struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
    fn coin(&mut self) -> bool {
        self.below(2) == 0
    }
}

fn phase(action: TeardownAction) -> u32 {
    match action {
        TeardownAction::InvalidateResidency(_) => 0,
        TeardownAction::UnbindCtxdma(_) => 1,
        TeardownAction::UnmapSlot(_) => 2,
        TeardownAction::FreeSlot(_) => 3,
        TeardownAction::DropPlanner => 4,
        TeardownAction::DropArenaSession => 5,
        TeardownAction::ClearWindowHandle => 6,
    }
}

fn random_state(rng: &mut XorShift) -> S2TeardownState {
    let mut slots = [SlotTeardownState::default(); 4];
    for slot in slots.iter_mut() {
        // R6/R9a: ALL flag combinations are reachable,
        // including incoherent ones (verified without mapped,
        // proof without residency, flags without occupied) —
        // the walker must drain every one to default.
        *slot = SlotTeardownState {
            occupied: rng.coin(),
            mapped: rng.coin(),
            map_verified: rng.coin(),
            ctxdma_bound: rng.coin(),
            resident: rng.coin(),
            proof_live: rng.coin(),
        };
    }
    // Coherent seat states only (reachable in the real seat):
    // planner live whenever a slot is occupied; arena/window
    // liveness monotone above it.
    let planner_live = slots.iter().any(|s| s.occupied) || rng.coin();
    let arena_session_live = planner_live || rng.coin();
    let window_handle_live = arena_session_live || rng.coin();
    S2TeardownState {
        slots,
        planner_live,
        arena_session_live,
        window_handle_live,
    }
}

#[test]
fn seeded_teardown_sequences_hold_order_oracle() {
    let mut rng = XorShift::new(0x5EED_0002);
    let events = [
        TeardownEvent::ModeChangeFlush,
        TeardownEvent::TdrReset,
        TeardownEvent::PowerDown,
    ];
    for iter in 0..512u64 {
        let event = events[(iter % 3) as usize];
        let initial = random_state(&mut rng);
        let mut state = initial;
        let fail_at = rng.below(20) as usize;
        let mut last_phase = 0u32;
        let mut step = 0usize;
        while let Some(action) = next_teardown_action(&state, event) {
            assert!(step < 24, "walker must terminate (iter {iter})");
            assert!(
                phase(action) >= last_phase,
                "phase order broken iter {iter} step {step}: {action:?}"
            );
            last_phase = phase(action);
            if event == TeardownEvent::ModeChangeFlush {
                assert_eq!(phase(action), 0, "mode-change may only invalidate");
            }
            if step == fail_at {
                // Injected failure: a wrong action refuses cleanly,
                // then the walker resumes at the same step.
                let probe = if action == TeardownAction::DropPlanner {
                    TeardownAction::ClearWindowHandle
                } else {
                    TeardownAction::DropPlanner
                };
                let before = state;
                assert_eq!(
                    apply_teardown_action(&mut state, event, probe),
                    Err(TeardownError::InvalidOrder),
                    "iter {iter}"
                );
                assert_eq!(state, before, "refused action mutated state");
                assert_eq!(next_teardown_action(&state, event), Some(action));
            }
            apply_teardown_action(&mut state, event, action)
                .expect("walker's own next action must apply");
            // Prefix invariants after every applied step.
            if state.slots.iter().any(|s| s.occupied) {
                assert!(state.planner_live, "planner dropped under live slot");
            }
            step += 1;
        }
        match event {
            TeardownEvent::ModeChangeFlush => {
                assert!(
                    state.slots.iter().all(|s| !s.resident && !s.proof_live),
                    "iter {iter}"
                );
                // Everything else persists across a flush.
                for (now, before) in state.slots.iter().zip(initial.slots.iter()) {
                    assert_eq!(now.occupied, before.occupied);
                    assert_eq!(now.mapped, before.mapped);
                    assert_eq!(now.ctxdma_bound, before.ctxdma_bound);
                    assert_eq!(now.map_verified, before.map_verified);
                }
                assert_eq!(state.planner_live, initial.planner_live);
                assert_eq!(state.arena_session_live, initial.arena_session_live);
                assert_eq!(state.window_handle_live, initial.window_handle_live);
            }
            _ => {
                assert!(
                    state.slots.iter().all(|s| !s.occupied
                        && !s.mapped
                        && !s.map_verified
                        && !s.ctxdma_bound
                        && !s.resident
                        && !s.proof_live),
                    "full teardown must empty the seat iter {iter}"
                );
                assert!(
                    !state.planner_live && !state.arena_session_live && !state.window_handle_live
                );
            }
        }
        assert_eq!(
            next_teardown_action(&state, event),
            None,
            "converged iter {iter}"
        );
    }
}
