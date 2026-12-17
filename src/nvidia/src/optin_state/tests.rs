//! Host tests for the opt-in state machine (`[V]`, no VM/HW).
//!
//! Power-on deny, absent/malformed record fallback, one-owner
//! load/authorize/consult integration, additive stage ladder, separate
//! completion, once-per-image latch, volatile boot_kicks identity rule,
//! and clear/restart preservation.

use super::*;
use crate::hw_gate::{evaluate_gate, evaluate_gate5, Gate5Inputs, Gate5Stage, GateInputs};

fn opted_in_record() -> PersistedOptIn {
    PersistedOptIn {
        magic: OPTIN_RECORD_MAGIC,
        version: OPTIN_RECORD_VERSION,
        opt_in_present: true,
        lock_clear: true,
        previous_boot_abrupt: false,
        crash_acknowledged: false,
        completed_stage: 0,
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
    assert_eq!(state.authorized_stage(), 0);
    assert_eq!(state.permit_epoch(), 0);
    assert_eq!(state.current_epoch(), 0);
    assert!(!state.attempted_this_load());
    assert_eq!(state.boot_kicks(), 0);
    assert!(!state.boot_identity_known());
    assert!(!state.kick_opt_in_present());
    assert_eq!(state, OptInState::default());

    let kick = evaluate_gate(&GateInputs {
        opt_in_present: state.kick_opt_in_present(),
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
        assert_eq!(
            state.consult_gate6(stage),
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
    assert_eq!(state.authorized_stage(), 0);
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
    assert_eq!(state.boot_kicks(), 0);
    assert_eq!(state.authorized_stage(), 0);
}

#[test]
fn integration_load_authorize_consult_same_state() {
    // One instance: load -> authorize -> consult on the SAME OptInState.
    let mut state = OptInState::load(Some(opted_in_record()));
    for stage in [
        Gate6Stage::StaticScanout,
        Gate6Stage::FlipChain,
        Gate6Stage::CursorGammaModeset,
        Gate6Stage::Lifecycle,
    ] {
        assert_eq!(
            state.consult_gate6(stage),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
    }

    // Skip-ahead is denied (6b before 6a).
    assert_eq!(
        state.authorize(Gate6Stage::FlipChain),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
    // Explicit authorize of 6a opens exactly that stage in the epoch.
    assert_eq!(
        state.authorize(Gate6Stage::StaticScanout),
        GateDecision::Allow
    );
    assert_eq!(state.authorized_stage(), Gate6Stage::StaticScanout.code());
    assert_eq!(state.permit_epoch(), state.current_epoch());
    assert_eq!(
        state.consult_gate6(Gate6Stage::StaticScanout),
        GateDecision::Allow
    );
    for other in [
        Gate6Stage::FlipChain,
        Gate6Stage::CursorGammaModeset,
        Gate6Stage::Lifecycle,
    ] {
        assert_eq!(
            state.consult_gate6(other),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
    }
    // Authorizing does not record completion.
    assert_eq!(state.completed_stage(), 0);
    assert!(!state.attempted_this_load());
}

#[test]
fn authorize_does_not_complete_stage_until_explicit_mark() {
    let mut state = OptInState::load(Some(opted_in_record()));
    assert_eq!(
        state.authorize(Gate6Stage::StaticScanout),
        GateDecision::Allow
    );
    // Completion is a separate explicit step after operations/readbacks.
    assert_eq!(state.completed_stage(), 0);
    assert_eq!(
        state.mark_stage_complete(Gate6Stage::FlipChain),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
    assert_eq!(state.completed_stage(), 0);
    assert_eq!(
        state.mark_stage_complete(Gate6Stage::StaticScanout),
        GateDecision::Allow
    );
    assert_eq!(state.completed_stage(), Gate6Stage::StaticScanout.code());
    assert_eq!(state.authorized_stage(), 0);
    // Consumed permit: the same stage no longer allows until re-authorized.
    assert_eq!(
        state.consult_gate6(Gate6Stage::StaticScanout),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
}

#[test]
fn mark_complete_requires_active_authorization_in_current_epoch() {
    let mut state = OptInState::load(Some(opted_in_record()));
    assert_eq!(
        state.mark_stage_complete(Gate6Stage::StaticScanout),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
    assert_eq!(
        state.authorize(Gate6Stage::StaticScanout),
        GateDecision::Allow
    );
    state.clear_all();
    // Authorization cleared / epoch advanced -> stale completion denied.
    assert_eq!(
        state.mark_stage_complete(Gate6Stage::StaticScanout),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
    assert_eq!(state.completed_stage(), 0);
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
    // A second active authorization is denied until the first completes or
    // clears; after mutation attempt the once-per-image latch denies too.
    assert_eq!(
        acked.authorize(Gate6Stage::StaticScanout),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
    acked.clear_all();
    acked.note_mutation_attempt();
    assert_eq!(
        acked.authorize(Gate6Stage::StaticScanout),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
    assert_eq!(acked.completed_stage(), 0);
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
    assert_eq!(state.authorized_stage(), Gate6Stage::FlipChain.code());
    // Complete after readbacks, then next load advances to 6c.
    assert_eq!(
        state.mark_stage_complete(Gate6Stage::FlipChain),
        GateDecision::Allow
    );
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
fn clear_all_resets_authorization_and_keeps_latch_and_progress() {
    let mut state = OptInState::load(Some(opted_in_record()));
    assert_eq!(
        state.authorize(Gate6Stage::StaticScanout),
        GateDecision::Allow
    );
    state.note_mutation_attempt();
    assert_eq!(
        state.mark_stage_complete(Gate6Stage::StaticScanout),
        GateDecision::Allow
    );
    let epoch_before = state.current_epoch();
    state.clear_all();
    assert_eq!(state.authorized_stage(), 0);
    assert_eq!(state.current_epoch(), epoch_before.saturating_add(1));
    assert_eq!(state.completed_stage(), Gate6Stage::StaticScanout.code());
    assert!(state.attempted_this_load());
    assert!(state.opt_in_present());
    assert_eq!(
        state.consult_gate6(Gate6Stage::StaticScanout),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
    // Latch still blocks re-authorization in the same loaded image.
    assert_eq!(
        state.authorize(Gate6Stage::FlipChain),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
}

#[test]
fn clear_epoch_advance_invalidates_stale_permit() {
    let mut state = OptInState::load(Some(opted_in_record()));
    assert_eq!(
        state.authorize(Gate6Stage::StaticScanout),
        GateDecision::Allow
    );
    let granted_epoch = state.permit_epoch();
    state.clear_all();
    assert!(state.current_epoch() > granted_epoch);
    assert_eq!(state.authorized_stage(), 0);
    // A stale permit from the previous epoch denies against the new epoch.
    let stale = Gate6Inputs {
        opt_in_present: true,
        lock_clear: true,
        previous_boot_abrupt: false,
        crash_acknowledged: false,
        authorized_stage: Gate6Stage::StaticScanout.code(),
        permit_epoch: granted_epoch,
        current_epoch: state.current_epoch(),
        requested_stage: Gate6Stage::StaticScanout,
    };
    assert_eq!(
        crate::hw_gate::evaluate_gate6(&stale),
        GateDecision::Deny(DenyReason::OutOfOrder)
    );
}

#[test]
fn image_load_resets_latch_and_volatile_boot_kicks() {
    let mut state = OptInState::load(Some(opted_in_record()));
    assert_eq!(
        state.authorize(Gate6Stage::StaticScanout),
        GateDecision::Allow
    );
    state.note_mutation_attempt();
    state.note_boot_kicks(9);
    state.clear_all();
    assert!(state.attempted_this_load());
    assert_eq!(state.boot_kicks(), 9);

    // Genuine image load: latch false, kicks 0, deny-new epoch, record
    // completion applied, explicit authorize works again.
    state.load_into(Some(PersistedOptIn {
        completed_stage: Gate6Stage::StaticScanout.code(),
        ..opted_in_record()
    }));
    assert!(!state.attempted_this_load());
    assert_eq!(state.boot_kicks(), 0);
    assert_eq!(state.completed_stage(), Gate6Stage::StaticScanout.code());
    assert_eq!(state.authorized_stage(), 0);
    assert_eq!(state.authorize(Gate6Stage::FlipChain), GateDecision::Allow);
    assert_eq!(
        state.consult_gate6(Gate6Stage::FlipChain),
        GateDecision::Allow
    );
}

#[test]
fn boot_kicks_volatile_diagnostic_and_unknown_identity_denies() {
    let mut state = OptInState::load(Some(opted_in_record()));
    // Loaded opt-in with unknown boot identity must not authorize the
    // legacy kick gate; counter is volatile/diagnostic only.
    assert!(!state.boot_identity_known());
    assert!(!state.kick_opt_in_present());
    let unknown = evaluate_gate(&GateInputs {
        opt_in_present: state.kick_opt_in_present(),
        boot_kicks: state.boot_kicks(),
        prev_boot_abrupt: state.previous_boot_abrupt(),
        ack_crash: state.crash_acknowledged(),
        requested_gate: 0,
    });
    assert_eq!(unknown.decision, GateDecision::Deny(DenyReason::NoOptIn));

    state.note_boot_kicks(4);
    assert_eq!(state.boot_kicks(), 4);
    state.clear_all();
    assert_eq!(state.boot_kicks(), 4);
    state.load_into(Some(opted_in_record()));
    assert_eq!(state.boot_kicks(), 0);

    // Test-only identity binding makes the identity known.
    state.note_boot_identity_for_test(0x1234);
    assert!(state.boot_identity_known());
    assert!(state.kick_opt_in_present());
}
