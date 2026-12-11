//! Pure selector policy for the experimental EVO bring-up gates.
//!
//! Gate 5 is reserved for DP link training (the operator's "4a" stage).
//! It intentionally has no executor until its DP AUX-only sequence is
//! independently proven. In particular, it must not be interpreted as the
//! numeric `gate >= 4` bare-UPDATE path.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvoGateAction {
    Off,
    Probe,
    AllocateChannels,
    NopKick,
    LegacyBareUpdate,
    DpTrainingDenied,
    LegacyExperiment,
    Unsupported,
}

/// Map the file selector to one explicit action. Unknown values fail closed.
pub const fn action_for_gate(gate: u8) -> EvoGateAction {
    match gate {
        0 => EvoGateAction::Off,
        1 => EvoGateAction::Probe,
        2 => EvoGateAction::AllocateChannels,
        3 => EvoGateAction::NopKick,
        4 => EvoGateAction::LegacyBareUpdate,
        5 => EvoGateAction::DpTrainingDenied,
        9 => EvoGateAction::LegacyExperiment,
        _ => EvoGateAction::Unsupported,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gate_4a_selector_is_deny_only_and_distinct_from_update() {
        assert_eq!(action_for_gate(5), EvoGateAction::DpTrainingDenied);
        assert_ne!(action_for_gate(5), action_for_gate(4));
        assert_ne!(action_for_gate(5), EvoGateAction::AllocateChannels);
        assert_ne!(action_for_gate(5), EvoGateAction::NopKick);
        assert_ne!(action_for_gate(5), EvoGateAction::LegacyExperiment);
    }

    #[test]
    fn gate_4a_is_deny_only_and_evo_interlock_defaults_to_deny() {
        use crate::hw_gate::{evaluate_gate, DenyReason, GateDecision, GateInputs};

        assert_eq!(action_for_gate(5), EvoGateAction::DpTrainingDenied);
        let gate = evaluate_gate(&GateInputs {
            opt_in_present: false,
            boot_kicks: 0,
            prev_boot_abrupt: false,
            ack_crash: false,
            requested_gate: 0,
        });
        assert_eq!(gate.decision, GateDecision::Deny(DenyReason::NoOptIn));
    }

    #[test]
    fn unknown_selectors_fail_closed() {
        for gate in [6, 7, 8] {
            assert_eq!(action_for_gate(gate), EvoGateAction::Unsupported);
        }
    }
}
