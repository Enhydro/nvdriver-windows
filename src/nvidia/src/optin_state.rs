//! KMD opt-in state (power-on deny) behind the [`crate::hw_gate`] interlock.
//!
//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` state machine the Windows
//! KMD owns in `kernel-wddm/src/dxgk/kmdod/present_gate.rs` (one instance
//! per adapter). The persistence medium ruling (`docs/GATE5_PERMIT_PERSISTENCE_DESIGN.md`
//! [A] design only): mutable Driver Store state is rejected; durable state,
//! when wired, belongs in WDM driver registry persistent state
//! (`DriverRegKeyPersistentState`), gated on a supported-baseline/API check.
//! Today the KMD seam is an in-memory per-load store that starts absent.
//! [`OptInState::load_into`] / [`OptInState::load`] always start from deny
//! defaults and apply only a validated [`PersistedOptIn`] record, mirroring
//! `Gate5Inputs` in `hw_gate.rs` (absent/malformed state =>
//! `opt_in_present=false`, `lock_clear=false`, `completed_stage=0`).
//!
//! Evidence: `[V]` host tests in `optin_state/tests.rs`; `[A]` + parity pins
//! for the kernel seat. The kernel crate cannot host-test (E0152 duplicate
//! panic handler), so this module owns the state/transition/consult
//! semantics and the KMD seat is a thin caller, following the
//! `gpu/display/proof_readiness.rs` precedent.
//!
//! State-ownership and completion rules (FLIP-B6 review):
//! - One authoritative state object: [`OptInState`] owns the opt-in fields,
//!   the active authorization/permit epoch, durable `completed_stage`, and
//!   the per-image `attempted_this_load` latch. `load`/`authorize`/`clear`
//!   /`consult` all operate on that same object.
//! - `authorize(stage)` records the exact stage permit in the current epoch
//!   and does NOT advance `completed_stage`; only an explicit
//!   [`OptInState::mark_stage_complete`] after the stage's operations and
//!   readbacks advances completion.
//! - `attempted_this_load` is set by [`OptInState::note_mutation_attempt`]
//!   immediately before the first mutating operation, and survives
//!   stop/restart/TDR/`clear_all`; it resets only at a genuine image-load
//!   boundary (`new`/`load_into`).
//! - `boot_kicks` is volatile/diagnostic only (never loaded from a persisted
//!   record) and excluded from policy without a trusted OS boot identity;
//!   unknown identity denies the legacy kick gate.
//! - Authorization is only an explicit, authenticated, administrator-
//!   controlled control-plane action; never a UMD/user escape, ordinary
//!   app, DDI callback, or automatic startup. The persisted record is input
//!   to the fail-closed policy, not proof of current user authorization.
//!
//! Enabling lock: no production path sets `opt_in_present` true. The only
//! way to obtain a true value is a validated persisted record supplied by a
//! store; the shipped in-memory per-load store starts absent.

use crate::hw_gate::{
    evaluate_gate6, next_gate6_stage_decision, DenyReason, Gate6Inputs, Gate6Stage, GateDecision,
};

/// Magic for the future persisted opt-in record (medium OPEN; format pinned
/// here so validation is testable before the durable store lands).
pub const OPTIN_RECORD_MAGIC: u32 = 0x4E56_4F31; // little-endian "NVO1"
/// Persisted record version.
pub const OPTIN_RECORD_VERSION: u8 = 1;
/// Highest valid `completed_stage` code (gate-6 6d = 4).
pub const MAX_COMPLETED_STAGE: u8 = 4;

/// Raw persisted opt-in record validated by [`PersistedOptIn::is_valid`].
/// Field meanings mirror [`OptInState`]; the durable encoding is OPEN.
/// `boot_kicks` is deliberately absent: it is per-OS-boot volatile state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PersistedOptIn {
    pub magic: u32,
    pub version: u8,
    pub opt_in_present: bool,
    pub lock_clear: bool,
    pub previous_boot_abrupt: bool,
    pub crash_acknowledged: bool,
    pub completed_stage: u8,
}

impl PersistedOptIn {
    /// Whole-record validation: absent/malformed records are rejected and
    /// [`OptInState::load`] falls back to deny defaults.
    pub const fn is_valid(&self) -> bool {
        self.magic == OPTIN_RECORD_MAGIC
            && self.version == OPTIN_RECORD_VERSION
            && self.completed_stage <= MAX_COMPLETED_STAGE
    }
}

/// Power-on deny state, active stage authorization, durable completion, and
/// per-image attempt latch for one adapter.
///
/// Every field is private: the public methods are the only writer surface
/// so no caller can construct an opted-in state without a validated record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OptInState {
    opt_in_present: bool,
    lock_clear: bool,
    previous_boot_abrupt: bool,
    crash_acknowledged: bool,
    /// Last successfully completed stage code (0, 1..=4); durable progress,
    /// advanced only by `mark_stage_complete`.
    completed_stage: u8,
    /// Currently authorized stage code (0 = none); exact-match permit in
    /// `permit_epoch`.
    authorized_stage: u8,
    permit_epoch: u32,
    current_epoch: u32,
    /// Once-per-loaded-image mutation latch; set before first mutation and
    /// preserved across stop/restart/TDR/`clear_all`.
    attempted_this_load: bool,
    /// Volatile per-OS-boot diagnostic counter; never persisted/loaded.
    boot_kicks: u32,
    /// Trusted OS boot identity; `None` = unknown => kick gate denies.
    boot_identity: Option<u64>,
}

impl OptInState {
    /// Power-on/fresh state: nothing authorized, no persisted opt-in, zero
    /// stage progress, unknown boot identity and zero kick counter.
    pub const fn new() -> Self {
        Self {
            opt_in_present: false,
            lock_clear: false,
            previous_boot_abrupt: false,
            crash_acknowledged: false,
            completed_stage: 0,
            authorized_stage: 0,
            permit_epoch: 0,
            current_epoch: 0,
            attempted_this_load: false,
            boot_kicks: 0,
            boot_identity: None,
        }
    }

    /// Load state from a store record: always start from deny defaults and
    /// apply the record only when it validates. Absent/malformed => deny.
    pub fn load(record: Option<PersistedOptIn>) -> Self {
        let mut state = Self::new();
        state.load_into(record);
        state
    }

    /// Fill this instance at a genuine image-load boundary: reset to deny
    /// defaults (clearing the per-image latch, authorization/epochs, and
    /// volatile kick counter) and apply only a validated persisted record.
    pub fn load_into(&mut self, record: Option<PersistedOptIn>) {
        *self = Self::new();
        if let Some(record) = record {
            if record.is_valid() {
                self.commit_load(&record);
            }
        }
    }

    fn commit_load(&mut self, record: &PersistedOptIn) {
        self.opt_in_present = record.opt_in_present;
        self.lock_clear = record.lock_clear;
        self.previous_boot_abrupt = record.previous_boot_abrupt;
        self.crash_acknowledged = record.crash_acknowledged;
        self.completed_stage = record.completed_stage;
    }

    pub const fn opt_in_present(&self) -> bool {
        self.opt_in_present
    }

    pub const fn lock_clear(&self) -> bool {
        self.lock_clear
    }

    pub const fn previous_boot_abrupt(&self) -> bool {
        self.previous_boot_abrupt
    }

    pub const fn crash_acknowledged(&self) -> bool {
        self.crash_acknowledged
    }

    pub const fn completed_stage(&self) -> u8 {
        self.completed_stage
    }

    pub const fn authorized_stage(&self) -> u8 {
        self.authorized_stage
    }

    pub const fn permit_epoch(&self) -> u32 {
        self.permit_epoch
    }

    pub const fn current_epoch(&self) -> u32 {
        self.current_epoch
    }

    pub const fn attempted_this_load(&self) -> bool {
        self.attempted_this_load
    }

    /// Volatile per-OS-boot diagnostic counter (not policy input).
    pub const fn boot_kicks(&self) -> u32 {
        self.boot_kicks
    }

    /// Whether a trusted OS boot identity is bound; unknown denies.
    pub const fn boot_identity_known(&self) -> bool {
        self.boot_identity.is_some()
    }

    /// Opt-in input for the legacy kick gate: persisted opt-in AND a known
    /// trusted boot identity; unknown identity denies rather than treating
    /// the boot counter as "new boot = zero".
    pub const fn kick_opt_in_present(&self) -> bool {
        self.opt_in_present && self.boot_identity.is_some()
    }

    /// Update the volatile per-boot kick counter with the value returned by
    /// `evaluate_gate` (diagnostic only; never persisted or loaded).
    pub fn note_boot_kicks(&mut self, kicks: u32) {
        self.boot_kicks = kicks;
    }

    /// Bind a trusted boot identity (test-only until a supported OS source
    /// is wired; production leaves identity unknown => kick gate denies).
    #[cfg(test)]
    pub fn note_boot_identity_for_test(&mut self, identity: u64) {
        self.boot_identity = Some(identity);
    }

    /// Validate one additive stage authorization before committing it.
    /// Stage ladder: 0 -> 6a(1) -> 6b(2) -> 6c(3) -> 6d(4). Only one active
    /// authorization at a time; completion is recorded separately.
    pub fn validate_authorize(&self, stage: Gate6Stage) -> GateDecision {
        if !self.opt_in_present {
            return GateDecision::Deny(DenyReason::NoOptIn);
        }
        if !self.lock_clear {
            return GateDecision::Deny(DenyReason::NeedAckCrash);
        }
        if self.previous_boot_abrupt && !self.crash_acknowledged {
            return GateDecision::Deny(DenyReason::NeedAckCrash);
        }
        if self.attempted_this_load {
            return GateDecision::Deny(DenyReason::OutOfOrder);
        }
        if self.authorized_stage != 0 {
            return GateDecision::Deny(DenyReason::OutOfOrder);
        }
        next_gate6_stage_decision(self.completed_stage, stage)
    }

    /// Authorize the next additive stage in the ladder. Validate first and
    /// commit only on `Allow`; returns the validation decision. Does not
    /// advance `completed_stage` and does not set the mutation latch.
    pub fn authorize(&mut self, stage: Gate6Stage) -> GateDecision {
        let decision = self.validate_authorize(stage);
        if decision == GateDecision::Allow {
            self.note_authorized(stage);
        }
        decision
    }

    /// Commit half of validate-then-commit: record `stage` authorized in the
    /// current epoch. Callers must validate first (the KMD authorize path
    /// validates then publishes via `PresentGate::note_gate6_authorized`).
    pub fn note_authorized(&mut self, stage: Gate6Stage) {
        self.authorized_stage = stage.code();
        self.permit_epoch = self.current_epoch;
    }

    /// Mark `stage` successfully completed after its operations and required
    /// readbacks. Requires an active authorization for exactly `stage` in the
    /// current epoch; advances `completed_stage` and consumes the permit.
    pub fn mark_stage_complete(&mut self, stage: Gate6Stage) -> GateDecision {
        if self.authorized_stage != stage.code() || self.permit_epoch != self.current_epoch {
            return GateDecision::Deny(DenyReason::OutOfOrder);
        }
        let decision = next_gate6_stage_decision(self.completed_stage, stage);
        if decision == GateDecision::Allow {
            self.completed_stage = stage.code();
            self.authorized_stage = 0;
        }
        decision
    }

    /// Set the per-loaded-image mutation latch immediately before the first
    /// mutating operation. Survives clear/restart/TDR; reset only by image
    /// load (`new`/`load_into`).
    pub fn note_mutation_attempt(&mut self) {
        self.attempted_this_load = true;
    }

    /// Consult the single gate-6 predicate against this same state object.
    pub fn consult_gate6(&self, requested: Gate6Stage) -> GateDecision {
        evaluate_gate6(&Gate6Inputs {
            opt_in_present: self.opt_in_present,
            lock_clear: self.lock_clear,
            previous_boot_abrupt: self.previous_boot_abrupt,
            crash_acknowledged: self.crash_acknowledged,
            authorized_stage: self.authorized_stage,
            permit_epoch: self.permit_epoch,
            current_epoch: self.current_epoch,
            requested_stage: requested,
        })
    }

    /// Fail-closed clear on stop/TDR/surprise/restart: drop authorization and
    /// advance the epoch so any prior permit is stale. Preserves the
    /// per-image latch, durable completion, loaded opt-in fields, and
    /// volatile kick counter.
    pub fn clear_all(&mut self) {
        self.validate_clear();
        self.commit_clear();
    }

    /// Clear is unconditional (fail-closed); the validation step is kept as
    /// a separate function so every transition has the same
    /// validate-then-commit shape.
    fn validate_clear(&self) {}

    fn commit_clear(&mut self) {
        self.authorized_stage = 0;
        self.current_epoch = self.current_epoch.saturating_add(1);
        self.permit_epoch = self.current_epoch;
    }
}

impl Default for OptInState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "optin_state/tests.rs"]
mod tests;
