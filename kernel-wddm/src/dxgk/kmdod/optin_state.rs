//! KMD opt-in state seam (FLIP-6): one owner, power-on deny.
//!
//! The pure state machine lives in `nv_win_core::optin_state` (host-tested
//! [V]) because `kernel-wddm` cannot host-test (E0152); this file is the
//! thin kernel seat, following the `proof_readiness` precedent
//! (`docs/PROOF_READINESS_SEAM.md`). One authoritative [`OptInState`] lives
//! in [`PresentGate`]: `load` fills that instance at a genuine image-load
//! boundary, `authorize` validates then mutates that instance (publishing
//! the exact stage permit in the current epoch), `mark_stage_complete`
//! records durable completion only after operations/readbacks, and
//! `consume_gate6`/`consult_gate6` read that same instance.
//!
//! Design provenance: `docs/GATE5_PERMIT_PERSISTENCE_DESIGN.md` [A] (epoch
//! placement, persisted state, atomic-write ruling; design only) and
//! `docs/STAGE_B_FLIP_WIRING_PLAN.md` §11.7 Item 1(a) (opt-in is additive
//! per gate-5a/5b/6 selectors, never a bare constant flip).
//!
//! Rulings implemented/documented here:
//! - Persistence medium: mutable Driver Store state is REJECTED (staged
//!   package files must not be modified). Durable state, when wired, uses
//!   WDM driver registry persistent state (`DriverRegKeyPersistentState`,
//!   `IoOpenDriverRegistryKey`) — TODO(OPEN: supported-baseline/API check).
//!   Today the store is an in-memory per-load store only (absent => deny);
//!   no file, registry, or Driver Store I/O.
//! - Who may authorize: only an explicit, authenticated, administrator-
//!   controlled control plane with a protected interface/ACL and per-stage
//!   intent; NEVER a UMD/user escape, ordinary app, DDI callback, or
//!   automatic startup. A persisted record is input to the fail-closed
//!   policy, not proof of current user authorization by itself.
//! - Abrupt-boot acknowledgement: no trusted host-safety signal is exposed
//!   on integ, so this stays deny (`TODO(OPEN)`); acknowledgement must be
//!   explicit and privileged after review, never automatic/inferred.
//! - `boot_kicks`: volatile/diagnostic only (not in the persisted record).
//!   Trusted OS boot identity binding is `TODO(OPEN)`; unknown identity
//!   denies the legacy kick gate rather than treating it as "new boot = 0".
//! - Persistence I/O stays at PASSIVE_LEVEL, never under `state_lock` at
//!   raised IRQL (`docs/WDK_COMPAT.md`, `docs/KERNEL_COMPAT.md`).
//!
//! Enabling lock: the shipped store starts absent => deny defaults; no
//! production code constructs an opted-in record and no stage is authorized
//! by this module alone.

use super::present_gate::PresentGate;
use nv_win_core::hw_gate::{Gate6Stage, GateDecision};
pub use nv_win_core::optin_state::{OptInState, PersistedOptIn};

/// Narrow persistence seam (medium OPEN). The durable implementation lands
/// later behind this trait (`DriverRegKeyPersistentState` after the
/// supported-baseline/API check); validation/atomic-update semantics come
/// from `docs/GATE5_PERMIT_PERSISTENCE_DESIGN.md`. CRC is not authentication.
pub trait OptInStore {
    fn load_record(&self) -> Option<PersistedOptIn>;
}

/// In-memory per-load store: starts absent, so `load` leaves the owned
/// state at deny defaults. No production code holds a record.
#[derive(Clone, Copy, Debug, Default)]
pub struct InMemoryOptInStore {
    record: Option<PersistedOptIn>,
}

impl InMemoryOptInStore {
    pub const fn new() -> Self {
        Self { record: None }
    }

    #[cfg(test)]
    pub const fn with_record(record: PersistedOptIn) -> Self {
        Self {
            record: Some(record),
        }
    }
}

impl OptInStore for InMemoryOptInStore {
    fn load_record(&self) -> Option<PersistedOptIn> {
        self.record
    }
}

/// PASSIVE_LEVEL image-load entry: fill the gate's single owned
/// [`OptInState`] from a validated persisted record or deny defaults.
/// Resets the per-image mutation latch (genuine image-load boundary only;
/// never called from StopDevice/StartDevice restart).
pub fn load(gate: &mut PresentGate, store: &impl OptInStore) {
    gate.load_optin(store.load_record());
}

/// PASSIVE_LEVEL authorize entry for one additive stage
/// (`6a -> 6b -> 6c -> 6d`; gate-5a/5b map onto the same predicate).
///
/// Validate-then-commit on the gate's single owned state: validation is
/// pure; on `Allow` the brief lock-held publish records the exact stage
/// permit in the current epoch. Authorization does NOT advance
/// `completed_stage`, does NOT set the mutation latch, and must never be
/// reachable from a UMD/escape/DDI/startup path. A future durable write
/// belongs in this PASSIVE entry before the brief lock-held publish, never
/// under `state_lock`.
///
/// TODO(OPEN) abrupt-boot/ack inputs: no trusted KMD-side host-safety
/// signal is exposed on integ today; `previous_boot_abrupt` and
/// `crash_acknowledged` stay at the deny defaults from `OptInState` until
/// an explicit privileged acknowledgement source is ruled. No registry/file
/// probe is invented here.
pub fn authorize(gate: &mut PresentGate, stage: Gate6Stage) -> GateDecision {
    let decision = gate.validate_gate6_authorize(stage);
    if decision == GateDecision::Allow {
        publish_authorization(gate, stage);
    }
    decision
}

/// Brief lock-held publish (two-function split): the only production call
/// site of `PresentGate::note_gate6_authorized`, mutating the same owned
/// `OptInState`. Callers hold `state_lock` for this publish only.
fn publish_authorization(gate: &mut PresentGate, stage: Gate6Stage) {
    gate.note_gate6_authorized(stage);
}

/// PASSIVE_LEVEL completion entry: record durable stage completion only
/// after the stage's operations and required readbacks succeed.
pub fn mark_stage_complete(gate: &mut PresentGate, stage: Gate6Stage) -> GateDecision {
    gate.mark_gate6_stage_complete(stage)
}

/// Set the once-per-loaded-image mutation latch immediately before the
/// first mutating operation (survives stop/restart/TDR/clear_all).
pub fn note_mutation_attempt(gate: &mut PresentGate) {
    gate.note_optin_mutation_attempt();
}

#[cfg(test)]
mod tests {
    use super::*;
    use nv_win_core::hw_gate::DenyReason;
    use nv_win_core::optin_state::{OPTIN_RECORD_MAGIC, OPTIN_RECORD_VERSION};

    fn record(completed_stage: u8) -> PersistedOptIn {
        PersistedOptIn {
            magic: OPTIN_RECORD_MAGIC,
            version: OPTIN_RECORD_VERSION,
            opt_in_present: true,
            lock_clear: true,
            previous_boot_abrupt: false,
            crash_acknowledged: false,
            completed_stage,
        }
    }

    #[test]
    fn load_authorize_consult_same_gate_instance() {
        let mut gate = PresentGate::new();
        let store = InMemoryOptInStore::with_record(record(0));
        load(&mut gate, &store);
        assert_eq!(
            gate.consult_gate6(Gate6Stage::StaticScanout),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
        assert_eq!(
            authorize(&mut gate, Gate6Stage::FlipChain),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
        assert_eq!(
            authorize(&mut gate, Gate6Stage::StaticScanout),
            GateDecision::Allow
        );
        assert_eq!(
            gate.consult_gate6(Gate6Stage::StaticScanout),
            GateDecision::Allow
        );
        assert_eq!(
            gate.consult_gate6(Gate6Stage::FlipChain),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
    }

    #[test]
    fn restart_keeps_latch_and_clear_drops_authorization() {
        let mut gate = PresentGate::new();
        let store = InMemoryOptInStore::with_record(record(0));
        load(&mut gate, &store);
        assert_eq!(
            authorize(&mut gate, Gate6Stage::StaticScanout),
            GateDecision::Allow
        );
        note_mutation_attempt(&mut gate);
        assert_eq!(
            gate.consult_gate6(Gate6Stage::StaticScanout),
            GateDecision::Allow
        );
        gate.reset_for_restart();
        assert_eq!(
            gate.consult_gate6(Gate6Stage::StaticScanout),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
        assert_eq!(
            authorize(&mut gate, Gate6Stage::StaticScanout),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
    }
}
