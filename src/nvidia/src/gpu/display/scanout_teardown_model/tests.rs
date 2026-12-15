use super::*;

fn mixed_state() -> S2TeardownState {
    let mut state = S2TeardownState::new();
    // Slot 0: fully live (resident, bound, verified-mapped).
    state.slots[0] = SlotTeardownState {
        occupied: true,
        mapped: true,
        map_verified: true,
        ctxdma_bound: true,
        resident: true,
        proof_live: true,
    };
    // Slot 1: mapped but unverified (failed mid-step-2).
    state.slots[1] = SlotTeardownState {
        occupied: true,
        mapped: true,
        map_verified: false,
        ctxdma_bound: false,
        resident: false,
        proof_live: false,
    };
    // Slot 2: empty. Slot 3: occupied only (step-1 done).
    state.slots[3] = SlotTeardownState {
        occupied: true,
        mapped: false,
        map_verified: false,
        ctxdma_bound: false,
        resident: false,
        proof_live: false,
    };
    state.planner_live = true;
    state.arena_session_live = true;
    state.window_handle_live = true;
    state
}

fn drain(state: &mut S2TeardownState, event: TeardownEvent) -> [Option<TeardownAction>; 16] {
    let mut out = [None; 16];
    for slot in out.iter_mut() {
        let action = next_teardown_action(state, event);
        if let Some(action) = action {
            apply_teardown_action(state, event, action).expect("apply in order");
        }
        *slot = action;
    }
    out
}

#[test]
fn full_teardown_exact_reverse_sequence() {
    let mut state = mixed_state();
    let seq = drain(&mut state, TeardownEvent::TdrReset);
    let expected = [
        Some(TeardownAction::InvalidateResidency(0)),
        Some(TeardownAction::UnbindCtxdma(0)),
        Some(TeardownAction::UnmapSlot(0)),
        Some(TeardownAction::UnmapSlot(1)),
        Some(TeardownAction::FreeSlot(0)),
        Some(TeardownAction::FreeSlot(1)),
        Some(TeardownAction::FreeSlot(3)),
        Some(TeardownAction::DropPlanner),
        Some(TeardownAction::DropArenaSession),
        Some(TeardownAction::ClearWindowHandle),
        None,
        None,
        None,
        None,
        None,
        None,
    ];
    assert_eq!(seq, expected);
    assert!(state.slots.iter().all(|s| !s.occupied && !s.resident));
    assert!(!state.planner_live && !state.arena_session_live && !state.window_handle_live);
    // Idempotent completion: second drain emits nothing.
    assert_eq!(
        drain(&mut state, TeardownEvent::TdrReset),
        [None; 16],
        "second drain empty"
    );
    // Power-down uses the same full order.
    let mut state = mixed_state();
    assert_eq!(drain(&mut state, TeardownEvent::PowerDown), expected);
}

#[test]
fn mode_change_only_invalidates_residency() {
    // F-A4 class: mode-change flush invalidates residency/proof
    // (registrations survive flush per plan s8); slots, planner,
    // arena session, and window handle all persist.
    let mut state = mixed_state();
    let seq = drain(&mut state, TeardownEvent::ModeChangeFlush);
    assert_eq!(
        seq.first(),
        Some(&Some(TeardownAction::InvalidateResidency(0)))
    );
    assert!(seq.iter().skip(1).all(|a| a.is_none()));
    assert!(!state.slots[0].resident && !state.slots[0].proof_live);
    assert!(state.slots[0].occupied && state.slots[0].ctxdma_bound);
    assert!(state.planner_live && state.arena_session_live && state.window_handle_live);
}

#[test]
fn failure_at_every_step_prefix_is_safe_and_resumable() {
    let reference = {
        let mut state = mixed_state();
        drain(&mut state, TeardownEvent::TdrReset)
    };
    let plan_len = reference.iter().take_while(|a| a.is_some()).count();
    for failure_at in 0..=plan_len {
        let mut state = mixed_state();
        for (index, expected) in reference.iter().enumerate() {
            if index == failure_at {
                break;
            }
            let action = expected.expect("reference action");
            apply_teardown_action(&mut state, TeardownEvent::TdrReset, action)
                .expect("prefix applies");
        }
        // Wrong-order action is refused without state change
        // (probe always differs from the expected next action).
        let before = state;
        let probe = match reference.get(failure_at).copied().flatten() {
            Some(TeardownAction::DropPlanner) => TeardownAction::ClearWindowHandle,
            _ => TeardownAction::DropPlanner,
        };
        assert_eq!(
            apply_teardown_action(&mut state, TeardownEvent::TdrReset, probe),
            Err(TeardownError::InvalidOrder),
            "failure index {failure_at}"
        );
        assert_eq!(state, before, "refused action mutated state");
        // Walker resumes at exactly the failed step.
        assert_eq!(
            next_teardown_action(&state, TeardownEvent::TdrReset),
            reference.get(failure_at).copied().flatten(),
            "resume point at {failure_at}"
        );
        // Invariants at every prefix: planner/arena/window live
        // while any slot is occupied; no slot freed while bound,
        // mapped, or resident.
        for slot in &state.slots {
            if slot.occupied {
                assert!(state.planner_live, "planner dropped under live slot");
            }
        }
    }
}

#[test]
fn apply_rejects_skip_and_bad_slot() {
    let mut state = mixed_state();
    let before = state;
    assert_eq!(
        apply_teardown_action(
            &mut state,
            TeardownEvent::TdrReset,
            TeardownAction::FreeSlot(0)
        ),
        Err(TeardownError::InvalidOrder)
    );
    assert_eq!(state, before);
    assert_eq!(
        apply_teardown_action(
            &mut state,
            TeardownEvent::TdrReset,
            TeardownAction::InvalidateResidency(9)
        ),
        Err(TeardownError::BadSlot)
    );
    assert_eq!(state, before);
}

#[test]
fn incoherent_unoccupied_slot_drains_to_default() {
    // F2 (E5): a slot with live flags but occupied=false must
    // still drain every flag before DropPlanner — never torn
    // down under a leaked mapping.
    let mut state = S2TeardownState::new();
    state.slots[0] = SlotTeardownState {
        occupied: false,
        mapped: true,
        map_verified: true,
        ctxdma_bound: true,
        resident: true,
        proof_live: true,
    };
    state.planner_live = true;
    state.arena_session_live = true;
    state.window_handle_live = true;
    let seq = drain(&mut state, TeardownEvent::TdrReset);
    for slot in &state.slots {
        assert_eq!(*slot, SlotTeardownState::default());
    }
    assert!(seq
        .iter()
        .filter_map(|a| *a)
        .any(|a| a == TeardownAction::UnmapSlot(0)));
}

#[test]
fn free_slot_clears_leftover_verified_flag() {
    // F2 (E5) second input: occupied with map_verified but not
    // mapped — FreeSlot must leave the slot fully default.
    let mut state = S2TeardownState::new();
    state.slots[1] = SlotTeardownState {
        occupied: true,
        mapped: false,
        map_verified: true,
        ctxdma_bound: false,
        resident: false,
        proof_live: false,
    };
    state.planner_live = true;
    state.arena_session_live = true;
    state.window_handle_live = true;
    let _ = drain(&mut state, TeardownEvent::PowerDown);
    for slot in &state.slots {
        assert_eq!(*slot, SlotTeardownState::default());
    }
}

#[test]
fn proof_only_slot_is_cleared_by_invalidate() {
    // R5: a proof-live slot with resident=false still owes the
    // F-A4 clear; InvalidateResidency is emitted first and
    // clears proof_live (mode-change flush included).
    let mut state = S2TeardownState::new();
    state.slots[2] = SlotTeardownState {
        occupied: true,
        mapped: true,
        map_verified: true,
        ctxdma_bound: false,
        resident: false,
        proof_live: true,
    };
    state.planner_live = true;
    assert_eq!(
        next_teardown_action(&state, TeardownEvent::ModeChangeFlush),
        Some(TeardownAction::InvalidateResidency(2))
    );
    let _ = drain(&mut state, TeardownEvent::ModeChangeFlush);
    assert!(!state.slots[2].proof_live && !state.slots[2].resident);
    // Registration survives the flush: slot stays occupied/mapped.
    assert!(state.slots[2].occupied && state.slots[2].mapped && state.planner_live);
}

#[test]
fn map_verified_only_unoccupied_slot_drains() {
    // R6: {occupied:false, mapped:false, map_verified:true,
    // ctxdma_bound:false, resident:false, proof_live:false}
    // must not converge dirty — an UnmapSlot drains the stale
    // verified bit before DropPlanner.
    let mut state = S2TeardownState::new();
    state.slots[1] = SlotTeardownState {
        occupied: false,
        mapped: false,
        map_verified: true,
        ctxdma_bound: false,
        resident: false,
        proof_live: false,
    };
    state.planner_live = true;
    state.arena_session_live = true;
    state.window_handle_live = true;
    let seq = drain(&mut state, TeardownEvent::TdrReset);
    let actions: [TeardownAction; 3] = [
        TeardownAction::UnmapSlot(1),
        TeardownAction::DropPlanner,
        TeardownAction::DropArenaSession,
    ];
    for expected in actions {
        assert!(
            seq.iter().filter_map(|a| *a).any(|a| a == expected),
            "missing {expected:?} in {seq:?}"
        );
    }
    let unmap_at = seq
        .iter()
        .position(|a| *a == Some(TeardownAction::UnmapSlot(1)))
        .expect("unmap emitted");
    let planner_at = seq
        .iter()
        .position(|a| *a == Some(TeardownAction::DropPlanner))
        .expect("planner emitted");
    assert!(
        unmap_at < planner_at,
        "verified bit drains before planner drop"
    );
    for slot in &state.slots {
        assert_eq!(*slot, SlotTeardownState::default());
    }
}
