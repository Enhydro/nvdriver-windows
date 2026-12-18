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
    assert!(!r.may_program_head());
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
fn head_gate_true_without_program_bit() {
    let mut r = ProofReadiness::new();
    assert!(!r.may_program_head());
    r.note_registration_ready(true);
    assert!(!r.may_program_head(), "binding still missing");
    assert!(r.note_bound(NotifierClass::C67dCore, 1));
    assert!(!r.program_flip_ready());
    assert!(
        r.may_program_head(),
        "head bootstrap ignores program_flip_ready"
    );
    assert!(
        !r.ready_to_program(),
        "full gate still needs program_flip_ready"
    );
    r.note_registration_ready(false);
    assert!(!r.may_program_head());
    assert!(!r.ready_to_program());
}

#[test]
fn non_head_gate_requires_program_bit() {
    let mut r = ProofReadiness::new();
    r.note_registration_ready(true);
    assert!(r.note_bound(NotifierClass::C67dCore, 1));
    assert!(r.may_program_head());
    assert!(
        !r.ready_to_program(),
        "non-head gate requires program_flip_ready"
    );
    r.note_program_flip_ready(true);
    assert!(r.ready_to_program());
    assert!(r.may_program_head());
    r.note_program_flip_ready(false);
    assert!(!r.ready_to_program());
    assert!(r.may_program_head());
}

#[test]
fn clear_resets_head_gate() {
    for reason in [
        ClearReason::Stop,
        ClearReason::TdrReset,
        ClearReason::Restart,
        ClearReason::Unbind,
    ] {
        let mut r = ProofReadiness::new();
        r.note_registration_ready(true);
        assert!(r.note_bound(NotifierClass::C67dCore, 7));
        assert!(r.may_program_head());
        r.clear(reason);
        assert!(!r.may_program_head(), "{reason:?}");
        assert!(!r.ready_to_program(), "{reason:?}");
    }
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
fn sampler_invalid_on_withdraw_and_not_stale_valid() {
    // G5-7 Ruling 4: withdraw invalidates the sampled record, and a
    // post-withdraw sample can never be recorded as stale-valid.
    let mut r = ProofReadiness::new();
    assert!(r.note_bound(NotifierClass::C67dCore, 1));
    assert!(r.note_snapshot(NotifierClass::C67dCore, WORDS, true));
    assert!(r.proof_ready());
    r.clear(ClearReason::Unbind);
    assert!(!r.notifier_valid(), "withdraw invalidates the sample");
    assert!(!r.proof_ready());
    assert_eq!(r.binding_generation(), 0);
    // Not stale-valid: a fresh valid-looking record while unbound is refused.
    assert!(!r.note_snapshot(NotifierClass::C67dCore, WORDS, true));
    assert!(!r.notifier_valid());
    assert_eq!(r.notifier_words(), [0; NOTIFIER_DWORDS]);
}

#[test]
fn readiness_binding_generation_matches_chain() {
    use super::super::vblank_notify_model::VblankNotifyChain;
    let mut c = VblankNotifyChain::new(0x100, 2200, 1125, 1080);
    let mut r = ProofReadiness::new();
    assert_eq!(r.binding_generation(), c.current_binding_generation());
    let g1 = c.note_notifier_bound();
    assert!(r.note_bound(NotifierClass::C67dCore, g1));
    assert_eq!(r.binding_generation(), g1);
    assert_eq!(r.binding_generation(), c.current_binding_generation());
    // Same-PA rebind: both move to the new generation together.
    c.note_notifier_unbound();
    r.clear(ClearReason::Unbind);
    let g2 = c.note_notifier_bound();
    assert!(g2 > g1);
    assert!(r.note_bound(NotifierClass::C67dCore, g2));
    assert_eq!(r.binding_generation(), c.current_binding_generation());
    // Unbind: readiness current clears; the chain counter is retained.
    c.note_notifier_unbound();
    r.clear(ClearReason::Unbind);
    assert_eq!(r.binding_generation(), 0);
    assert_eq!(c.current_binding_generation(), 0);
    assert_eq!(c.binding_generation(), g2, "chain counter never resets");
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
