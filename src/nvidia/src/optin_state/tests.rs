//! Host tests for the opt-in state machine (`[V]`, no VM/HW).
//!
//! Power-on deny, absent/malformed record fallback, additive stage ladder,
//! once-per-load latch, and clear/restart preservation.

use super::*;
use crate::hw_gate::{
    evaluate_gate, evaluate_gate5, evaluate_gate6, Gate5Inputs, Gate5Stage, Gate6Inputs,
    Gate6Permit,
};

fn opted_in_record() -> PersistedOptIn {
    PersistedOptIn {
        magic: OPTIN_RECORD_MAGIC,
        version: OPTIN_RECORD_VERSION,
        opt_in_present: true,
        lock_clear: true,
        previous_boot_abrupt: false,
        crash_acknowledged: false,
        completed_stage: 0,
        boot_kicks: 0,
    }
}

fn gate6_inputs(state: &OptInState, permit: &Gate6Permit, stage: Gate6Stage) -> Gate6Inputs {
    Gate6Inputs {
        opt_in_present: state.opt_in_present(),
        lock_clear: state.lock_clear(),
        previous_boot_abrupt: state.previous_boot_abrupt(),
        crash_acknowledged: state.crash_acknowledged(),
        authorized_stage: permit.authorized_stage(),
        permit_epoch: permit.permit_epoch(),
        current_epoch: permit.current_epoch(),
        requested_stage: stage,
    }
}

fn gate5_inputs(state: &OptInState, stage: Gate5Stage) -> Gate5Inputs {
    Gate5Inputs {
        opt_in_present: state.opt_in_present(),
        lock_clear: state.lock_clear(),
        previous_boot_abrupt: state.previous_boot_abrupt(),
        crash_acknowledged: state.crash_acknowledged(),
        completed_stage: state.completed_stage(),
        attempted_this_load: state.attempted_this_load(),
        requested_stage: stage,
    }
}

#[test]
fn fresh_state_is_power_on_deny_for_every_gate() {
    let state = OptInState::new();
    assert!(!state.opt_in_present());
    assert!(!state.lock_clear());
    assert!(!state.previous_boot_abrupt());
    assert!(!state.crash_acknowledged());
    assert_eq!(state.completed_stage(), 0);
    assert!(!state.attempted_this_load());
    assert_eq!(state.boot_kicks(), 0);
    assert_eq!(state, OptInState::default());

    let kick = evaluate_gate(&crate::hw_gate::GateInputs {
        opt_in_present: state.opt_in_present(),
        boot_kicks: state.boot_kicks(),
        prev_boot_abrupt: state.previous_boot_abrupt(),
        ack_crash: state.crash_acknowledged(),
        requested_gate: 0,
    });
    assert_eq!(kick.decision, GateDecision::Deny(DenyReason::NoOptIn));
    assert_eq!(kick.new_counter, 0);
    assert_eq!(
        evaluate_gate5(&gate5_inputs(&state, Gate5Stage::RmOnly)),
        GateDecision::Deny(DenyReason::NoOptIn)
    );
    for stage in [
        Gate6Stage::StaticScanout,
        Gate6Stage::FlipChain,
        Gate6Stage::CursorGammaModeset,
        Gate6Stage::Lifecycle,
    ] {
        let permit = Gate6Permit::new();
        assert_eq!(
            evaluate_gate6(&gate6_inputs(&state, &permit, stage)),
            GateDecision::Deny(DenyReason::NoOptIn)
        );
    }
}

#[test]
fn fresh_state_authorize_denies_without_opt_in() {
    let mut state = OptInState::new();
    for stage in [
        Gate6Stage::StaticScanout,
        Gate6Stage::FlipChain,
        Gate6Stage::CursorGammaModeset,
        Gate6Stage::Lifecycle,
    ] {
        assert_eq!(
            state.authorize(stage),
            GateDecision::Deny(DenyReason::NoOptIn)
        );
    }
    assert_eq!(state.completed_stage(), 0);
    assert!(!state.attempted_this_load());
}

#[test]
fn load_absent_or_malformed_falls_back_to_deny_defaults() {
    assert_eq!(OptInState::load(None), OptInState::new());

    let bad_magic = PersistedOptIn {
        magic: 0,
        ..opted_in_record()
    };
    assert_eq!(OptInState::load(Some(bad_magic)), OptInState::new());

    let bad_version = PersistedOptIn {
        version: OPTIN_RECORD_VERSION + 1,
        ..opted_in_record()
    };
    assert_eq!(OptInState::load(Some(bad_version)), OptInState::new());

    let bad_stage = PersistedOptIn {
        completed_stage: MAX_COMPLETED_STAGE + 1,
        ..opted_in_record()
    };
    assert_eq!(OptInState::load(Some(bad_stage)), OptInState::new());
}

#[test]
fn load_valid_record_applies_fields_and_resets_per_load_latch() {
    let record = PersistedOptIn {
        completed_stage: 1,
        boot_kicks: 7,
        previous_boot_abrupt: true,
        crash_acknowledged: true,
        ..opted_in_record()
    };
    let state = OptInState::load(Some(record));
    assert!(state.opt_in_present());
    assert!(state.lock_clear());
    assert!(state.previous_boot_abrupt());
    assert!(state.crash_acknowledged());
    assert_eq!(state.completed_stage(), 1);
    assert!(!state.attempted_this_load());
    assert_eq!(state.boot_kicks(), 7);
}

#[test]
fn boot_sequence_denies_until_explicit_authorize() {
    // A valid persisted opt-in record authorizes nothing by itself: every
    // gate-6 consult denies until an explicit authorize in the test.
    let mut state = OptInState::load(Some(opted_in_record()));
    let mut permit = Gate6Permit::new();
    for stage in [
        Gate6Stage::StaticScanout,
        Gate6Stage::FlipChain,
        Gate6Stage::CursorGammaModeset,
        Gate6Stage::Lifecycle,
    ] {
        assert_eq!(
            evaluate_gate6(&gate6_inputs(&state, &permit, stage)),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
    }

    // Explicit authorize of the first stage (6a) opens exactly that touch.
    assert_eq!(
        state.authorize(Gate6Stage::StaticScanout),
        GateDecision::Allow
    );
    permit.note_authorized(Gate6Stage::StaticScanout);
    assert_eq!(
        evaluate_gate6(&gate6_inputs(&state, &permit, Gate6Stage::StaticScanout)),
        GateDecision::Allow
    );
    assert_eq!(
        evaluate_gate6(&gate6_inputs(&state, &permit, Gate6Stage::FlipChain)),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
    assert_eq!(state.completed_stage(), Gate6Stage::StaticScanout.code());
    assert!(state.attempted_this_load());
}

#[test]
fn authorize_6b_before_6a_is_out_of_order() {
    let mut state = OptInState::load(Some(opted_in_record()));
    assert_eq!(
        state.authorize(Gate6Stage::FlipChain),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
    // Regression (6c before 6b, 6a before 6b when 6b done) is denied too.
    let mut at_6b = OptInState::load(Some(PersistedOptIn {
        completed_stage: Gate6Stage::FlipChain.code(),
        ..opted_in_record()
    }));
    assert_eq!(
        at_6b.authorize(Gate6Stage::StaticScanout),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
    assert_eq!(
        at_6b.authorize(Gate6Stage::CursorGammaModeset),
        GateDecision::Allow
    );
}

#[test]
fn authorize_requires_lock_clear_ack_and_once_per_load() {
    let mut no_lock = OptInState::load(Some(PersistedOptIn {
        lock_clear: false,
        ..opted_in_record()
    }));
    assert_eq!(
        no_lock.authorize(Gate6Stage::StaticScanout),
        GateDecision::Deny(DenyReason::NeedAckCrash)
    );

    let mut unacked = OptInState::load(Some(PersistedOptIn {
        previous_boot_abrupt: true,
        crash_acknowledged: false,
        ..opted_in_record()
    }));
    assert_eq!(
        unacked.authorize(Gate6Stage::StaticScanout),
        GateDecision::Deny(DenyReason::NeedAckCrash)
    );
    assert_eq!(unacked.completed_stage(), 0);

    let mut acked = OptInState::load(Some(PersistedOptIn {
        previous_boot_abrupt: true,
        crash_acknowledged: true,
        ..opted_in_record()
    }));
    assert_eq!(
        acked.authorize(Gate6Stage::StaticScanout),
        GateDecision::Allow
    );
    // Once-per-load latch: a second authorize in the same load denies.
    assert_eq!(
        acked.authorize(Gate6Stage::FlipChain),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
    assert_eq!(acked.completed_stage(), 1);
}

#[test]
fn additive_ladder_continues_across_loads() {
    let mut state = OptInState::load(Some(PersistedOptIn {
        completed_stage: Gate6Stage::StaticScanout.code(),
        ..opted_in_record()
    }));
    assert_eq!(
        state.authorize(Gate6Stage::StaticScanout),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
    assert_eq!(state.authorize(Gate6Stage::FlipChain), GateDecision::Allow);
    assert_eq!(state.completed_stage(), Gate6Stage::FlipChain.code());

    let mut next = OptInState::load(Some(PersistedOptIn {
        completed_stage: Gate6Stage::FlipChain.code(),
        ..opted_in_record()
    }));
    assert_eq!(
        next.authorize(Gate6Stage::CursorGammaModeset),
        GateDecision::Allow
    );
    let mut last = OptInState::load(Some(PersistedOptIn {
        completed_stage: Gate6Stage::CursorGammaModeset.code(),
        ..opted_in_record()
    }));
    assert_eq!(last.authorize(Gate6Stage::Lifecycle), GateDecision::Allow);
}

#[test]
fn clear_all_resets_to_deny_and_keeps_kicks_and_latch() {
    let mut state = OptInState::load(Some(PersistedOptIn {
        boot_kicks: 3,
        ..opted_in_record()
    }));
    assert_eq!(
        state.authorize(Gate6Stage::StaticScanout),
        GateDecision::Allow
    );
    state.clear_all();
    assert!(!state.opt_in_present());
    assert!(!state.lock_clear());
    assert!(!state.previous_boot_abrupt());
    assert!(!state.crash_acknowledged());
    assert_eq!(state.completed_stage(), 0);
    assert!(state.attempted_this_load());
    assert_eq!(state.boot_kicks(), 3);
    assert_eq!(
        state.authorize(Gate6Stage::FlipChain),
        GateDecision::Deny(DenyReason::NoOptIn)
    );
}

#[test]
fn clear_epoch_advance_invalidates_stale_permit() {
    let mut state = OptInState::load(Some(opted_in_record()));
    let mut permit = Gate6Permit::new();
    assert_eq!(
        state.authorize(Gate6Stage::StaticScanout),
        GateDecision::Allow
    );
    permit.note_authorized(Gate6Stage::StaticScanout);
    assert_eq!(
        evaluate_gate6(&gate6_inputs(&state, &permit, Gate6Stage::StaticScanout)),
        GateDecision::Allow
    );
    let old_epoch = permit.permit_epoch();
    let old_permit_epoch = permit.current_epoch();
    permit.clear();
    state.clear_all();
    assert!(permit.current_epoch() > old_permit_epoch);
    assert_eq!(permit.authorized_stage(), 0);
    // A stale permit from the previous epoch still denies even if the
    // stage field were re-noted without a new authorization.
    let stale = Gate6Inputs {
        opt_in_present: true,
        lock_clear: true,
        previous_boot_abrupt: false,
        crash_acknowledged: false,
        authorized_stage: Gate6Stage::StaticScanout.code(),
        permit_epoch: old_epoch,
        current_epoch: permit.current_epoch(),
        requested_stage: Gate6Stage::StaticScanout,
    };
    assert_eq!(
        evaluate_gate6(&stale),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
}
