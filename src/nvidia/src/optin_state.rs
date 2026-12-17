//! KMD opt-in state (power-on deny) behind the [`crate::hw_gate`] interlock.
//!
//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` state machine the Windows
//! KMD consults from `kernel-wddm/src/dxgk/kmdod/present_gate.rs`. The
//! persistence medium is OPEN (`docs/GATE5_PERMIT_PERSISTENCE_DESIGN.md`
//! [A] — design only; registry vs file vs boot parameter is an orchestrator
//! ruling): [`OptInState::load`] starts from deny defaults and applies only
//! a validated [`PersistedOptIn`] record, mirroring `Gate5Inputs` in
//! `hw_gate.rs` (absent/malformed state => `opt_in_present=false`,
//! `lock_clear=false`, `completed_stage=0`).
//!
//! Evidence: `[V]` host tests in `optin_state/tests.rs`; `[A]` + parity pins
//! for the kernel seat. The kernel crate cannot host-test (E0152 duplicate
//! panic handler), so this module owns the state/transition semantics and
//! the KMD seat (`kernel-wddm/src/dxgk/kmdod/optin_state.rs`) is a thin
//! caller, following the `gpu/display/proof_readiness.rs` precedent.
//!
//! Enabling lock: no production path sets `opt_in_present` true. The only
//! way to obtain a true value is a validated persisted record supplied by a
//! store; the shipped in-memory per-load store starts absent.

use crate::hw_gate::{next_gate6_stage_decision, DenyReason, Gate6Stage, GateDecision};

/// Magic for the future persisted opt-in record (medium OPEN; format pinned
/// here so validation is testable before the durable store lands).
pub const OPTIN_RECORD_MAGIC: u32 = 0x4E56_4F31; // little-endian "NVO1"
/// Persisted record version.
pub const OPTIN_RECORD_VERSION: u8 = 1;
/// Highest valid `completed_stage` code (gate-6 6d = 4).
pub const MAX_COMPLETED_STAGE: u8 = 4;

/// Raw persisted opt-in record validated by [`PersistedOptIn::is_valid`].
/// Field meanings mirror [`OptInState`]; the durable encoding is OPEN.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PersistedOptIn {
    pub magic: u32,
    pub version: u8,
    pub opt_in_present: bool,
    pub lock_clear: bool,
    pub previous_boot_abrupt: bool,
    pub crash_acknowledged: bool,
    pub completed_stage: u8,
    pub boot_kicks: u32,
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

/// Power-on deny state plus additive gate-6 stage authorization.
///
/// Every field is private: the public methods are the only writer surface
/// so no caller can construct an opted-in state without a validated record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OptInState {
    opt_in_present: bool,
    lock_clear: bool,
    previous_boot_abrupt: bool,
    crash_acknowledged: bool,
    completed_stage: u8,
    attempted_this_load: bool,
    boot_kicks: u32,
}

impl OptInState {
    /// Power-on/fresh state: nothing authorized, no persisted opt-in, zero
    /// stage progress and kick counter.
    pub const fn new() -> Self {
        Self {
            opt_in_present: false,
            lock_clear: false,
            previous_boot_abrupt: false,
            crash_acknowledged: false,
            completed_stage: 0,
            attempted_this_load: false,
            boot_kicks: 0,
        }
    }

    /// Load state from a store record: always start from deny and apply the
    /// record only when it validates. Absent/malformed => deny defaults.
    /// `attempted_this_load` is a per-load latch and resets to false here
    /// (TODO(OPEN): reset-site ruling pending before enabling).
    pub fn load(record: Option<PersistedOptIn>) -> Self {
        let mut state = Self::new();
        if let Some(record) = record {
            if record.is_valid() {
                state.commit_load(&record);
            }
        }
        state
    }

    fn commit_load(&mut self, record: &PersistedOptIn) {
        self.opt_in_present = record.opt_in_present;
        self.lock_clear = record.lock_clear;
        self.previous_boot_abrupt = record.previous_boot_abrupt;
        self.crash_acknowledged = record.crash_acknowledged;
        self.completed_stage = record.completed_stage;
        self.attempted_this_load = false;
        self.boot_kicks = record.boot_kicks;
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

    pub const fn attempted_this_load(&self) -> bool {
        self.attempted_this_load
    }

    pub const fn boot_kicks(&self) -> u32 {
        self.boot_kicks
    }

    /// Update the per-boot kick counter with the value returned by
    /// `evaluate_gate` (persisted per boot once the durable store lands).
    pub fn note_boot_kicks(&mut self, kicks: u32) {
        self.boot_kicks = kicks;
    }

    /// Validate one additive stage authorization before committing it.
    /// Stage ladder: 0 -> 6a(1) -> 6b(2) -> 6c(3) -> 6d(4).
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
        next_gate6_stage_decision(self.completed_stage, stage)
    }

    /// Authorize the next additive stage in the ladder. Validate first and
    /// commit only on `Allow`; returns the validation decision.
    pub fn authorize(&mut self, stage: Gate6Stage) -> GateDecision {
        let decision = self.validate_authorize(stage);
        if decision == GateDecision::Allow {
            self.commit_authorize(stage);
        }
        decision
    }

    fn commit_authorize(&mut self, stage: Gate6Stage) {
        self.completed_stage = stage.code();
        self.attempted_this_load = true;
    }

    /// Fail-closed clear on stop/TDR/surprise/restart: reset every field to
    /// power-on deny, preserving the per-boot kick counter and the
    /// once-per-driver-load attempt latch.
    pub fn clear_all(&mut self) {
        self.validate_clear();
        self.commit_clear();
    }

    /// Clear is unconditional (fail-closed); the validation step is kept as
    /// a separate function so every transition has the same
    /// validate-then-commit shape.
    fn validate_clear(&self) {}

    fn commit_clear(&mut self) {
        let kicks = self.boot_kicks;
        let attempted = self.attempted_this_load;
        *self = Self::new();
        self.boot_kicks = kicks;
        self.attempted_this_load = attempted;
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
