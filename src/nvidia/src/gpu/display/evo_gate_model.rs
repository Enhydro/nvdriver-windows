//! Pure selector policy for the experimental EVO bring-up gates.
//!
//! Legacy EVO digits are an explicit, fail-closed selector map. Digit 4
//! retains the legacy bare-UPDATE meaning; digit 5 is the deny-only 4a slot;
//! digit 9 is retired. From-scratch G5 uses a separate file selector in the
//! KMD and has no executor here. Never interpret a numeric range as a G5 path.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvoGateAction {
    Off,
    Probe,
    AllocateChannels,
    NopKick,
    LegacyBareUpdate,
    DpTrainingDenied,
    /// Gate 9 is a retired legacy route that is intentionally fail-closed.
    LegacyExperimentDenied,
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
        9 => EvoGateAction::LegacyExperimentDenied,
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
        assert_ne!(action_for_gate(5), EvoGateAction::LegacyExperimentDenied);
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

    #[test]
    fn legacy_gate_nine_is_closed_without_aliasing_gate_four() {
        assert_eq!(action_for_gate(4), EvoGateAction::LegacyBareUpdate);
        assert_eq!(action_for_gate(9), EvoGateAction::LegacyExperimentDenied);
        assert_ne!(action_for_gate(4), action_for_gate(9));
    }
}
