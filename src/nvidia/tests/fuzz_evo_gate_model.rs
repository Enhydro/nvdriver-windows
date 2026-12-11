//! Exhaustive `[V]` check of `evo_gate_model::action_for_gate` over every
//! `u8` selector, plus the hw_gate deny-by-default interplay.
//!
//! Invariants: only the documented selectors map to a non-`Unsupported`
//! action, gate 5 (operator "4a") is deny-only and never aliases the
//! allocate/kick/UPDATE actions, and with no opt-in `hw_gate` denies
//! every requested selector regardless of kick count.

use nv_win_core::gpu::display::evo_gate_model::{action_for_gate, EvoGateAction};
use nv_win_core::hw_gate::{evaluate_gate, DenyReason, GateDecision, GateInputs};

#[test]
fn every_selector_maps_to_documented_action_or_fails_closed() {
    for gate in 0..=u8::MAX {
        let action = action_for_gate(gate);
        let expected = match gate {
            0 => EvoGateAction::Off,
            1 => EvoGateAction::Probe,
            2 => EvoGateAction::AllocateChannels,
            3 => EvoGateAction::NopKick,
            4 => EvoGateAction::LegacyBareUpdate,
            5 => EvoGateAction::DpTrainingDenied,
            9 => EvoGateAction::LegacyExperimentDenied,
            _ => EvoGateAction::Unsupported,
        };
        assert_eq!(action, expected, "selector {gate}");
    }
}

#[test]
fn gate_4a_selector_never_aliases_a_mutating_action() {
    let denied = action_for_gate(5);
    for other in [
        EvoGateAction::AllocateChannels,
        EvoGateAction::NopKick,
        EvoGateAction::LegacyBareUpdate,
        EvoGateAction::LegacyExperimentDenied,
    ] {
        assert_ne!(denied, other);
    }
    // No other selector maps to the deny-only action.
    for gate in (0..=u8::MAX).filter(|g| *g != 5) {
        assert_ne!(action_for_gate(gate), EvoGateAction::DpTrainingDenied);
    }
}

#[test]
fn no_opt_in_denies_every_selector_and_kick_count() {
    for gate in 0..=u8::MAX {
        for kicks in [0u32, 1, 2, 7, 255, u32::MAX] {
            let d = evaluate_gate(&GateInputs {
                opt_in_present: false,
                boot_kicks: kicks,
                prev_boot_abrupt: false,
                ack_crash: false,
                requested_gate: gate,
            });
            assert_eq!(
                d.decision,
                GateDecision::Deny(DenyReason::NoOptIn),
                "gate {gate} kicks {kicks}"
            );
        }
    }
}
