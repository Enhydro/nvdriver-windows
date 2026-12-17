//! KMD opt-in state seam (FLIP-6): power-on deny, in-memory per-load store only.
//!
//! The pure state machine lives in `nv_win_core::optin_state` (host-tested
//! [V]) because `kernel-wddm` cannot host-test (E0152); this file is the
//! thin kernel seat, following the `proof_readiness` precedent
//! (`docs/PROOF_READINESS_SEAM.md`). Design provenance:
//! `docs/GATE5_PERMIT_PERSISTENCE_DESIGN.md` [A] (epoch check placement,
//! persisted state, atomic-write ruling; design only) and
//! `docs/STAGE_B_FLIP_WIRING_PLAN.md` §11.7 Item 1(a) (opt-in is additive
//! per gate-5a/5b/6 selectors, never a bare constant flip).
//!
//! Enabling lock: the shipped store starts absent => deny defaults; no
//! production code constructs an opted-in record and no stage is authorized
//! by this module alone. The persistence medium is OPEN (registry vs file
//! vs boot parameter; crash-consistency ruling pending orchestrator
//! decision). All persistence I/O must stay at PASSIVE_LEVEL, never under
//! `state_lock` at raised IRQL (`docs/WDK_COMPAT.md`, `docs/KERNEL_COMPAT.md`).

use super::present_gate::PresentGate;
use nv_win_core::hw_gate::{Gate6Stage, GateDecision};
pub use nv_win_core::optin_state::{OptInState, PersistedOptIn};

/// Narrow persistence seam (medium OPEN). A durable implementation lands in
/// a follow-up after the orchestrator ruling; validation/CRC/atomic-write
/// semantics come from `docs/GATE5_PERMIT_PERSISTENCE_DESIGN.md`.
pub trait OptInStore {
    fn load_record(&self) -> Option<PersistedOptIn>;
}

/// In-memory per-load store: starts absent, so `load` returns deny defaults.
/// No production code holds a record (the durable medium is OPEN).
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

/// PASSIVE_LEVEL load entry: always start from deny defaults and apply only
/// a validated persisted record. The future durable store reads here before
/// `state_lock` is taken (never under the lock at DISPATCH_LEVEL).
pub fn load(store: &impl OptInStore) -> OptInState {
    OptInState::load(store.load_record())
}

/// PASSIVE_LEVEL authorize entry for one additive stage
/// (`6a -> 6b -> 6c -> 6d`; gate-5a/5b map onto the same predicate).
///
/// Validate-then-commit: `OptInState::authorize` validates the ladder and
/// commits the state transition; on `Allow` we then briefly publish the
/// permit into `PresentGate` (the sole production caller of
/// `note_gate6_authorized`). A future durable write belongs in this PASSIVE
/// entry before the brief lock-held publish, never under `state_lock`.
///
/// TODO(OPEN) abrupt-boot/ack inputs: no KMD-side host-safety preflight
/// signal is exposed on integ today; `previous_boot_abrupt` and
/// `crash_acknowledged` stay at the deny defaults from `OptInState` until
/// the orchestrator rules the signal source. No registry/file probe is
/// invented here.
pub fn authorize(
    state: &mut OptInState,
    gate: &mut PresentGate,
    stage: Gate6Stage,
) -> GateDecision {
    let decision = state.authorize(stage);
    if decision == GateDecision::Allow {
        publish_authorization(gate, stage);
    }
    decision
}

/// Brief lock-held publish (two-function split): the only production call
/// site of `PresentGate::note_gate6_authorized`. Callers hold `state_lock`
/// for this publish only.
fn publish_authorization(gate: &mut PresentGate, stage: Gate6Stage) {
    gate.note_gate6_authorized(stage);
}
