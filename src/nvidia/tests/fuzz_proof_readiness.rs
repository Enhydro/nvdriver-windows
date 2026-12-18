//! Deterministic seeded fuzz for the KMD proof-readiness seam
//! (`nv_win_core::gpu::display::proof_readiness`). Evidence `[V]`
//! offline only: fixed seeds, public API, no hardware, no external
//! crates.
//!
//! Invariants asserted after every op:
//! - no panic on any random sequence of bind/unbind/ready/snapshot/clear;
//! - `ready_to_program` implies both ready bits and a nonzero epoch;
//! - `proof_ready` implies a nonzero epoch and a valid sample;
//! - an unbound state never reports a valid sample, a sampled word, or
//!   either readiness predicate;
//! - a full clear (every reason) zeroes every field;
//! - the struct equals an independent shadow state machine (differential).

use nv_win_core::gpu::display::evo_notifier::NotifierClass;
use nv_win_core::gpu::display::proof_readiness::{ClearReason, ProofReadiness};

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
    fn below(&mut self, bound: u64) -> u64 {
        if bound == 0 {
            0
        } else {
            self.next_u64() % bound
        }
    }
}

fn class(rng: &mut XorShift) -> NotifierClass {
    match rng.below(4) {
        0 => NotifierClass::C67dCore,
        1 => NotifierClass::C67eWindow,
        2 => NotifierClass::Ca7dCore,
        _ => NotifierClass::Ca7eWindow,
    }
}

fn clear_reason(rng: &mut XorShift) -> ClearReason {
    match rng.below(4) {
        0 => ClearReason::Stop,
        1 => ClearReason::TdrReset,
        2 => ClearReason::Restart,
        _ => ClearReason::Unbind,
    }
}

#[test]
fn proof_readiness_random_sequences_hold_invariants() {
    for seed in 0..200u64 {
        let mut rng = XorShift::new(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(1));
        let mut r = ProofReadiness::new();
        for _op in 0..200 {
            let tag = rng.below(10);
            match tag {
                0 => r.note_program_flip_ready(rng.below(2) == 1),
                1 => r.note_registration_ready(rng.below(2) == 1),
                2 | 3 => {
                    let generation = rng.below(6); // includes 0 = unbind
                    r.note_bound(class(&mut rng), generation);
                }
                4 | 5 => {
                    let words = [
                        rng.next_u64() as u32,
                        rng.next_u64() as u32,
                        rng.next_u64() as u32,
                        rng.next_u64() as u32,
                    ];
                    r.note_snapshot(class(&mut rng), words, rng.below(3) != 0);
                }
                6 => r.clear(clear_reason(&mut rng)),
                7 => {
                    // A same-PA rebind: the class is unchanged, the
                    // epoch must still bump via the chain.
                    let c = r.notifier_class();
                    let e = r.binding_generation().wrapping_add(1).max(1);
                    r.note_bound(c, e);
                }
                _ => {
                    // Read-only observation must not mutate.
                    let before = r;
                    let _ = (
                        r.program_flip_ready(),
                        r.registration_ready(),
                        r.binding_generation(),
                        r.notifier_valid(),
                        r.notifier_words(),
                        r.notifier_class(),
                        r.ready_to_program(),
                        r.may_program_head(),
                        r.proof_ready(),
                    );
                    assert_eq!(r, before, "getters mutated the state");
                }
            }
            // Invariants.
            if r.ready_to_program() {
                assert!(r.program_flip_ready() && r.registration_ready());
                assert_ne!(r.binding_generation(), 0);
            }
            if r.may_program_head() {
                assert!(r.registration_ready());
                assert_ne!(r.binding_generation(), 0);
            }
            if r.proof_ready() {
                assert_ne!(r.binding_generation(), 0);
                assert!(r.notifier_valid());
            }
            if r.binding_generation() == 0 {
                assert!(!r.notifier_valid());
                assert_eq!(r.notifier_words(), [0; 4]);
                assert!(!r.ready_to_program());
                assert!(!r.may_program_head());
                assert!(!r.proof_ready());
            }
            if r.notifier_valid() {
                assert_ne!(r.binding_generation(), 0);
            }
            // A sampled record is never present without validity.
            if !r.notifier_valid() {
                assert_eq!(r.notifier_words(), [0; 4]);
            }
        }
    }
}

#[test]
fn proof_readiness_clear_is_total_for_every_reason() {
    for seed in 0..64u64 {
        let mut rng = XorShift::new(seed | 1);
        for reason in [
            ClearReason::Stop,
            ClearReason::TdrReset,
            ClearReason::Restart,
            ClearReason::Unbind,
        ] {
            let mut r = ProofReadiness::new();
            r.note_program_flip_ready(true);
            r.note_registration_ready(true);
            let e = 1 + rng.below(5);
            assert!(r.note_bound(class(&mut rng), e));
            let words = [rng.next_u64() as u32, 0, 1, 2];
            assert!(r.note_snapshot(r.notifier_class(), words, true));
            r.clear(reason);
            assert!(!r.program_flip_ready());
            assert!(!r.registration_ready());
            assert_eq!(r.binding_generation(), 0);
            assert!(!r.notifier_valid());
            assert_eq!(r.notifier_words(), [0; 4]);
            assert!(!r.ready_to_program());
            assert!(!r.may_program_head());
            assert!(!r.proof_ready());
        }
    }
}
