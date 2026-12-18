#![forbid(unsafe_code)]

//! KMD proof-readiness / clear seam (C4/S2/S3 seats).
//!
//! The kernel seats keep a small set of "may I push a program / may I
//! publish a proof" bits: `program_flip_ready`, `registration_ready`,
//! the notifier binding generation, and the sampled record's
//! validity/words/class. The kernel crate cannot host-test (E0152), so
//! this pure `#![no_std]` struct owns the exact state and clear
//! semantics; the KMD seats become thin callers. Every field is
//! private: the public methods are the sole-writer surface.
//!
//! Rules encoded here (C4 seam review, G5-7 condition 6):
//!
//! - `bind_notifier` records the **chain-owned** u64 generation
//!   returned by `VblankNotifyChain::note_notifier_bound()` (G5-7
//!   Ruling 4: monotonic, never resets); bind and every same-PA rebind
//!   pass a new generation and therefore clear the sampled record
//!   (valid/words). A rebind invalidates any in-flight ISR admit at
//!   the chain layer (`binding_is_current`).
//! - `note_snapshot` accepts a record only while bound and only for
//!   the bound class; `valid == false` clears it.
//! - `clear` (stop / TDR reset / restart / unbind) zeroes every field:
//!   ready bits false, current generation 0, record invalid/zeroed.
//!   There is no partial clear. (The chain's generation counter is not
//!   reset here; readiness only mirrors the current generation.)
//! - `ready_to_program` requires the two ready bits and a nonzero
//!   binding generation; `may_program_head` is the head-bootstrap
//!   predicate (registration ready + nonzero binding) used before the
//!   first head publish can set `program_flip_ready`; `proof_ready`
//!   additionally requires a valid sampled record. The program push
//!   happens before the sampler, so the seat uses `ready_to_program`
//!   for the non-head/full gate and `proof_ready` for the proof path.
//!
//! Adoption calls are listed in `docs/PROOF_READINESS_SEAM.md`.
//! Evidence: `[A]`/`[D]`/`[V]` host tests only; no VM/H.

use super::evo_notifier::{NotifierClass, NOTIFIER_DWORDS};

/// Why a full clear happened. All reasons clear every field; the reason
/// exists for logs and for the behavioral tests to prove each trigger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClearReason {
    Stop,
    TdrReset,
    Restart,
    Unbind,
}

/// Readiness/clear state shared by the KMD proof seats.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProofReadiness {
    program_flip_ready: bool,
    registration_ready: bool,
    binding_generation: u64,
    notifier_valid: bool,
    notifier_words: [u32; NOTIFIER_DWORDS],
    notifier_class: NotifierClass,
}

impl ProofReadiness {
    /// Default class: the core-channel EVO UPDATE completion record
    /// (OQ-W1 pin). The class is documentary for the record layout.
    pub const DEFAULT_CLASS: NotifierClass = NotifierClass::C67dCore;

    /// Power-on/unbound state: nothing ready, generation 0, record zeroed.
    pub const fn new() -> Self {
        Self {
            program_flip_ready: false,
            registration_ready: false,
            binding_generation: 0,
            notifier_valid: false,
            notifier_words: [0; NOTIFIER_DWORDS],
            notifier_class: Self::DEFAULT_CLASS,
        }
    }

    /// Set the program-flip readiness bit (S3/S4 executor seat).
    pub fn note_program_flip_ready(&mut self, ready: bool) {
        self.program_flip_ready = ready;
    }

    /// Set the registration readiness bit (scanout buffers registered
    /// and resident, S2 seat).
    pub fn note_registration_ready(&mut self, ready: bool) {
        self.registration_ready = ready;
    }

    /// Record a notifier binding generation. `generation` is the `u64`
    /// value the chain returned from `note_notifier_bound()` (G5-7
    /// Ruling 4, never-reset monotonic); 0 means unbound/refused and is
    /// recorded as a full unbind (fail-closed). Every call clears the
    /// sampled record because the binding may have changed even when the
    /// PA/class is identical (same-PA rebind). Returns whether a bound
    /// generation was recorded.
    pub fn note_bound(&mut self, class: NotifierClass, generation: u64) -> bool {
        if generation == 0 {
            self.clear(ClearReason::Unbind);
            return false;
        }
        self.binding_generation = generation;
        self.notifier_class = class;
        self.notifier_valid = false;
        self.notifier_words = [0; NOTIFIER_DWORDS];
        true
    }

    /// Record a sampled completion record. Accepted only while bound and
    /// for the bound class; `valid == false` clears the sample. Returns
    /// whether a valid sample was stored.
    pub fn note_snapshot(
        &mut self,
        class: NotifierClass,
        words: [u32; NOTIFIER_DWORDS],
        valid: bool,
    ) -> bool {
        if !valid || self.binding_generation == 0 || class != self.notifier_class {
            self.notifier_valid = false;
            self.notifier_words = [0; NOTIFIER_DWORDS];
            return false;
        }
        self.notifier_valid = true;
        self.notifier_words = words;
        true
    }

    /// Full clear for stop / TDR reset / restart / unbind: every field
    /// returns to the power-on state. Never partial.
    pub fn clear(&mut self, _reason: ClearReason) {
        self.program_flip_ready = false;
        self.registration_ready = false;
        self.binding_generation = 0;
        self.notifier_valid = false;
        self.notifier_words = [0; NOTIFIER_DWORDS];
        self.notifier_class = Self::DEFAULT_CLASS;
    }

    pub const fn program_flip_ready(&self) -> bool {
        self.program_flip_ready
    }

    pub const fn registration_ready(&self) -> bool {
        self.registration_ready
    }

    /// Current binding generation (0 = unbound); mirrors the chain's
    /// current u64 generation (full width, Ruling 4).
    pub const fn binding_generation(&self) -> u64 {
        self.binding_generation
    }

    /// Legacy compatibility alias: the generation truncated to `u32`.
    /// Deprecated; new sites must use [`Self::binding_generation`].
    pub const fn binding_epoch(&self) -> u32 {
        self.binding_generation as u32
    }

    pub const fn notifier_valid(&self) -> bool {
        self.notifier_valid
    }

    pub const fn notifier_words(&self) -> [u32; NOTIFIER_DWORDS] {
        self.notifier_words
    }

    pub const fn notifier_class(&self) -> NotifierClass {
        self.notifier_class
    }

    /// True when both ready bits and a live binding hold. The sampler
    /// runs after the push, so a valid record is not required.
    pub const fn ready_to_program(&self) -> bool {
        self.program_flip_ready && self.registration_ready && self.binding_generation != 0
    }

    /// C4 head-bootstrap predicate: registration ready and a live
    /// binding, deliberately WITHOUT `program_flip_ready` (which the
    /// first successful head publish sets). Non-head submits still use
    /// `ready_to_program` / `program_flip_ready`.
    pub const fn may_program_head(&self) -> bool {
        self.registration_ready && self.binding_generation != 0
    }

    /// True when a live binding and a valid sampled record hold.
    /// (`ready_to_program` is the push gate.)
    pub const fn proof_ready(&self) -> bool {
        self.binding_generation != 0 && self.notifier_valid
    }
}

impl Default for ProofReadiness {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "proof_readiness/tests.rs"]
mod tests;
