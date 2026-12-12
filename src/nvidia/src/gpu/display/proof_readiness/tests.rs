//! Host tests for the KMD proof-readiness seam (`[V]`, no VM/HW).
//!
//! Each test proves one clear/transition rule: unbound is fail-closed,
//! a bind/same-PA rebind invalidates the sampled record, a snapshot
//! needs the bound class, and stop/TDR/restart/unbind zero every field.

use super::super::evo_notifier::NotifierClass;
use super::*;

const WORDS: [u32; NOTIFIER_DWORDS] = [0x8000_0001, 0, 9, 2];

#[test]
fn new_is_unbound_and_not_ready() {
    let r = ProofReadiness::new();
    assert!(!r.program_flip_ready());
    assert!(!r.registration_ready());
    assert_eq!(r.binding_epoch(), 0);
    assert!(!r.notifier_valid());
    assert_eq!(r.notifier_words(), [0; NOTIFIER_DWORDS]);
    assert_eq!(r.notifier_class(), ProofReadiness::DEFAULT_CLASS);
    assert!(!r.ready_to_program());
    assert!(!r.proof_ready());
    assert_eq!(r, ProofReadiness::default());
}

#[test]
fn ready_to_program_requires_both_bits_and_a_binding() {
    let mut r = ProofReadiness::new();
    r.note_program_flip_ready(true);
    assert!(!r.ready_to_program(), "registration still missing");
    r.note_registration_ready(true);
    assert!(!r.ready_to_program(), "binding still missing");
    assert!(r.note_bound(NotifierClass::C67dCore, 1));
    assert!(r.ready_to_program());
    // The push gate does not require the sampler (it runs after push).
    assert!(!r.proof_ready());
    r.note_program_flip_ready(false);
    assert!(!r.ready_to_program());
    r.note_program_flip_ready(true);
    r.note_registration_ready(false);
    assert!(!r.ready_to_program());
}

#[test]
fn bind_and_same_pa_rebind_clear_the_sampled_record() {
    let mut r = ProofReadiness::new();
    r.note_program_flip_ready(true);
    r.note_registration_ready(true);
    assert!(r.note_bound(NotifierClass::C67dCore, 1));
    assert!(r.note_snapshot(NotifierClass::C67dCore, WORDS, true));
    assert!(r.notifier_valid());
    assert_eq!(r.notifier_words(), WORDS);
    assert!(r.proof_ready());
    // Same-PA rebind: a new epoch clears the stale sample.
    assert!(r.note_bound(NotifierClass::C67dCore, 2));
    assert_eq!(r.binding_epoch(), 2);
    assert!(!r.notifier_valid());
    assert_eq!(r.notifier_words(), [0; NOTIFIER_DWORDS]);
    assert!(!r.proof_ready());
    // An epoch-0 "bind" is an unbind.
    assert!(!r.note_bound(NotifierClass::C67dCore, 0));
    assert_eq!(r.binding_epoch(), 0);
    assert!(!r.ready_to_program());
}

#[test]
fn snapshot_requires_binding_and_bound_class() {
    let mut r = ProofReadiness::new();
    // Unbound: no sample can be stored.
    assert!(!r.note_snapshot(NotifierClass::C67dCore, WORDS, true));
    assert!(!r.notifier_valid());
    assert!(r.note_bound(NotifierClass::C67dCore, 1));
    // Wrong class is a binding mismatch.
    assert!(!r.note_snapshot(NotifierClass::C67eWindow, WORDS, true));
    assert!(!r.notifier_valid());
    // Correct class stores it; invalid clears it.
    assert!(r.note_snapshot(NotifierClass::C67dCore, WORDS, true));
    assert!(!r.note_snapshot(NotifierClass::C67dCore, WORDS, false));
    assert!(!r.notifier_valid());
    assert_eq!(r.notifier_words(), [0; NOTIFIER_DWORDS]);
}

#[test]
fn unbind_and_every_clear_reason_zero_everything() {
    for reason in [
        ClearReason::Stop,
        ClearReason::TdrReset,
        ClearReason::Restart,
        ClearReason::Unbind,
    ] {
        let mut r = ProofReadiness::new();
        r.note_program_flip_ready(true);
        r.note_registration_ready(true);
        assert!(r.note_bound(NotifierClass::Ca7eWindow, 7));
        assert!(r.note_snapshot(NotifierClass::Ca7eWindow, WORDS, true));
        assert!(r.ready_to_program() && r.proof_ready());
        r.clear(reason);
        assert!(!r.program_flip_ready(), "{reason:?}");
        assert!(!r.registration_ready(), "{reason:?}");
        assert_eq!(r.binding_epoch(), 0, "{reason:?}");
        assert!(!r.notifier_valid(), "{reason:?}");
        assert_eq!(r.notifier_words(), [0; NOTIFIER_DWORDS], "{reason:?}");
        assert_eq!(
            r.notifier_class(),
            ProofReadiness::DEFAULT_CLASS,
            "{reason:?}"
        );
        assert!(!r.ready_to_program() && !r.proof_ready(), "{reason:?}");
    }
    // After a clear the seat can bind and sample again (no wedge).
    let mut r = ProofReadiness::new();
    r.note_program_flip_ready(true);
    r.note_registration_ready(true);
    assert!(r.note_bound(NotifierClass::C67dCore, 1));
    assert!(r.note_snapshot(NotifierClass::C67dCore, WORDS, true));
    assert!(r.proof_ready());
}

#[test]
fn proof_ready_requires_a_valid_sample() {
    let mut r = ProofReadiness::new();
    assert!(r.note_bound(NotifierClass::C67dCore, 3));
    assert!(!r.proof_ready(), "no snapshot yet");
    assert!(r.note_snapshot(NotifierClass::C67dCore, WORDS, true));
    assert!(r.proof_ready());
    // A new epoch (same PA) invalidates the proof path.
    assert!(r.note_bound(NotifierClass::C67dCore, 4));
    assert!(!r.proof_ready());
}
