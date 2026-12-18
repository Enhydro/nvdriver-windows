//! `docs/POWER_AER_MULTIGPU_SPEC.md` P2 submit-gating pins (`[V]` host-only).
//!
//! Enumerates every `LifecycleState` against `submissions_allowed`, sweeps all
//! legal transitions, and pins the model predicate plus both present-gate
//! call sites. No VM/GPU and no KMD change.

#[path = "support/source_pins.rs"]
mod source_pins;

#[path = "power_pin_support/source_text.rs"]
mod source_text;
#[path = "power_pin_support/submit_checks.rs"]
mod submit_checks;

use nv_win_core::gpu::power_lifecycle_model::{
    submissions_allowed, transition, LifecycleEvent, LifecycleState,
};
use submit_checks::check_submit_predicate;

fn present_gate_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk/kmdod/present_gate.rs")
}
fn power_model_rs() -> &'static str {
    source_pins::source("src/nvidia/src/gpu/power_lifecycle_model.rs")
}

const ALL_STATES: [LifecycleState; 10] = [
    LifecycleState::Uninitialized,
    LifecycleState::Starting,
    LifecycleState::RunningD0,
    LifecycleState::TransitioningD3,
    LifecycleState::SleepingD3,
    LifecycleState::ResumingD0,
    LifecycleState::Stopping,
    LifecycleState::Stopped,
    LifecycleState::SurpriseRemoved,
    LifecycleState::TdrResetting,
];

const ALL_EVENTS: [LifecycleEvent; 10] = [
    LifecycleEvent::StartDevice,
    LifecycleEvent::StartComplete,
    LifecycleEvent::SetPowerD3,
    LifecycleEvent::SetPowerD0,
    LifecycleEvent::PowerComplete,
    LifecycleEvent::StopDevice,
    LifecycleEvent::StopComplete,
    LifecycleEvent::SurpriseRemoval,
    LifecycleEvent::TdrReset,
    LifecycleEvent::TdrRestart,
];

fn state_label(state: LifecycleState) -> &'static str {
    // Exhaustive match: a new LifecycleState variant forces this harness
    // to be updated (compile failure = RED), never silently skipped.
    match state {
        LifecycleState::Uninitialized => "Uninitialized",
        LifecycleState::Starting => "Starting",
        LifecycleState::RunningD0 => "RunningD0",
        LifecycleState::TransitioningD3 => "TransitioningD3",
        LifecycleState::SleepingD3 => "SleepingD3",
        LifecycleState::ResumingD0 => "ResumingD0",
        LifecycleState::Stopping => "Stopping",
        LifecycleState::Stopped => "Stopped",
        LifecycleState::SurpriseRemoved => "SurpriseRemoved",
        LifecycleState::TdrResetting => "TdrResetting",
    }
}

#[test]
fn p2_submissions_allowed_only_in_running_d0() {
    let mut non_running = 0usize;
    for state in ALL_STATES {
        let allowed = submissions_allowed(state);
        assert_eq!(
            allowed,
            state == LifecycleState::RunningD0,
            "{}",
            state_label(state)
        );
        if state != LifecycleState::RunningD0 {
            assert!(!allowed, "{}", state_label(state));
            non_running += 1;
        }
    }
    assert_eq!(non_running, 9, "every non-RunningD0 state rejects submits");

    // Every legal transition lands with the predicate matching its next state.
    for state in ALL_STATES {
        for event in ALL_EVENTS {
            if let Ok((next, _)) = transition(state, event) {
                assert_eq!(
                    submissions_allowed(next),
                    next == LifecycleState::RunningD0,
                    "{} + {event:?} -> {}",
                    state_label(state),
                    state_label(next)
                );
            }
        }
    }

    check_submit_predicate(power_model_rs(), present_gate_rs()).expect("submit predicate pin");
}
