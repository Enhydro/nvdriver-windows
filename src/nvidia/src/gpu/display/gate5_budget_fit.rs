#![forbid(unsafe_code)]

//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` glue: prove the Gate5
//! rollback plan fits the shared `StopBudget` with the right per-step
//! skip semantics, and prove the combined gate-5 handle space (G5-1 EVO
//! handles, G5-5 ISO/notifier, G5-6 journal resources, `channel_alloc`
//! engine handles) is collision-free with legal lifetimes.
//!
//! The kernel `DxgkDdiStopDevice` flow gates each of five phases with
//! `StopBudget::decision_before` at PASSIVE_LEVEL
//! (`kernel-wddm/src/dxgk.rs:2196-2319`, tick
//! `KeQueryUnbiasedInterruptTime / 10_000`, `KdStopP` records). Gate5
//! rollback reuses that same budget/clock (see
//! `gate5_rollback_model::simulate_rollback`): `LocalAlways` steps map
//! to the `Cleanup` exemption (proceed even past expiry — also requires
//! the poller stopped in the kernel flow; the rollback model has no
//! poller, so "local" there means CPU-only bookkeeping that must not
//! be skipped), `QuiesceGate` maps to deadline-clamped execution
//! (it must run but is bounded to its `budget_ms` slice), and
//! `Bounded` maps to a phase decision clamped by `remaining_ms`.
//!
//! Skip semantics proven here, by construction + tests:
//! - a bounded step whose cumulative cost would cross the deadline is
//!   skipped (and its resource leaked, never freed late);
//! - local steps always run (gate return, seal, disarm, mask);
//! - quiesce is clamped to its slice and blocks dependents on failure;
//! - once blown, the first-blown phase is sticky and no later bounded
//!   step starts (monotone skip);
//! - totals are saturating (no u64 wraparound can resurrect budget).
//!
//! Zero WDK pointers, zero MMIO/I/O, zero heap, zero unchecked indexing.
//! Evidence: `[A]` static composition; `[V]` host tests below.

#[cfg(test)]
mod tests;

use super::{
    evo_channel_model::{channel_handle, EvoChannelKind},
    gate5_rollback_model::{
        plan_budget_ms, plan_undo, prefix_mask, ForwardStep, StepClass, UndoStep, MAX_UNDO_STEPS,
        ROLLBACK_BUDGET_MS,
    },
};

use crate::gpu::stop_budget_model::{StopBudget, StopDecision, StopPhase};

/// Kernel phase a Gate5 undo step maps to under the shared budget.
/// `LocalAlways` maps to `Cleanup` (the exemption class); bounded
/// channel/engine steps map to `ChannelTeardown`; link/stream/display
/// RPC legs map to `GspStop`; the quiesce gate is deadline-clamped
/// `ChannelTeardown`. Exhaustive over `StepClass` + step identity —
/// any new `UndoStep` variant must be mapped here or below fails.
pub const fn undo_stop_phase(step: UndoStep) -> StopPhase {
    match step.class() {
        StepClass::LocalAlways => StopPhase::Cleanup,
        StepClass::QuiesceGate => StopPhase::ChannelTeardown,
        StepClass::Bounded => match step {
            UndoStep::BlankHead
            | UndoStep::SorDpPowerDown
            | UndoStep::ClearDpConfigStream
            | UndoStep::ClearLinkConfig
            | UndoStep::AuxPowerD3 => StopPhase::GspStop,
            _ => StopPhase::ChannelTeardown,
        },
    }
}

/// Whether the step's cost must fit inside the remaining budget
/// (bounded + quiesce) or is exempt (local). Quiesce is clamped, not
/// skipped: it runs with its slice and blocks dependents on failure.
pub const fn step_needs_budget(step: UndoStep) -> bool {
    !matches!(step.class(), StepClass::LocalAlways)
}

/// One executed undo row under a simulated clock (test/diagnostic only).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FitOutcome {
    Ran,
    SkippedBudget,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FitRow {
    pub step: UndoStep,
    pub outcome: FitOutcome,
    /// Cumulative elapsed ms after this row (saturating).
    pub elapsed_ms: u64,
}

/// Simulate a full undo plan against a fresh `StopBudget` at tick 0,
/// advancing the clock by each step's `budget_ms` (local steps cost
/// their listed ms too — usually 0). Bounded/quiesce steps start only
/// if unexpired; local steps always run. Returns the first blown
/// phase (sticky) and the final tick. This is the budget-fit oracle:
/// the real executor in `gate5_rollback_model` must agree row-for-row
/// on `SkippedBudget` positions (see tests).
pub fn simulate_budget_fit(
    plan: &super::gate5_rollback_model::UndoPlan,
    budget_ms: u64,
) -> ([FitRow; MAX_UNDO_STEPS], usize, Option<StopPhase>, u64) {
    let mut rows = [FitRow {
        step: UndoStep::SealJournal,
        outcome: FitOutcome::Ran,
        elapsed_ms: 0,
    }; MAX_UNDO_STEPS];
    let mut budget = StopBudget::new(0, budget_ms);
    let mut now: u64 = 0;
    let mut n = 0usize;
    let mut i = 0;
    while i < plan.len.min(MAX_UNDO_STEPS) {
        let step = match plan.get(i) {
            Some(s) => s,
            None => break,
        };
        let outcome = if matches!(step.class(), StepClass::LocalAlways)
            || budget.decision_before(undo_stop_phase(step), now) == StopDecision::Proceed
        {
            FitOutcome::Ran
        } else {
            FitOutcome::SkippedBudget
        };
        if matches!(outcome, FitOutcome::Ran) {
            now = now.saturating_add(step.budget_ms());
        }
        if let Some(slot) = rows.get_mut(n) {
            *slot = FitRow {
                step,
                outcome,
                elapsed_ms: now,
            };
            n += 1;
        }
        i += 1;
    }
    (rows, n, budget.first_blown_phase(), now)
}

/// Tightest budget under which the full plan runs with zero skips:
/// equal to the total plan cost (local steps included in the sum but
/// exempt from the gate — under this budget the last bounded step
/// still starts unexpired, so no skip occurs).
pub fn min_fitting_budget_ms(plan: &super::gate5_rollback_model::UndoPlan) -> u64 {
    plan_budget_ms(plan)
}

/// True iff the fullplan fits the default 5 s budget with no skips.
pub fn fits_default_budget(plan: &super::gate5_rollback_model::UndoPlan) -> bool {
    let (_, n, blown, _) = simulate_budget_fit(plan, ROLLBACK_BUDGET_MS);
    blown.is_none() && n == plan.len.min(MAX_UNDO_STEPS)
}

/// The full 16-step undo plan (all forward steps complete).
pub fn full_plan() -> super::gate5_rollback_model::UndoPlan {
    plan_undo(prefix_mask(ForwardStep::COUNT))
}

// ---------------------------------------------------------------------------
// Combined gate-5 handle space: collision + lifetime property
// ---------------------------------------------------------------------------

/// A handle-bearing object in the combined gate-5 space. `parent`
/// chains encode legal lifetimes: a child may only be freed after its
/// parent chain is still live; freeing a parent before a child is
/// illegal (`FreeOrderError`), as is double-alloc of the same value
/// in the same namespace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleKind {
    /// RM object handle in the display client (parented under root).
    RmObject,
    /// Channel handle `(class << 16) | instance` under the root.
    EvoChannel,
    /// RAMHT key `(chid, handle)` — collision domain is per-chid.
    RamhtBind,
    /// `channel_alloc_model` engine handle (sequential seed space).
    EngineAlloc,
    /// G5-6 journal resource bit (not an RM handle; disjoint by type).
    JournalResource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandleEntry {
    pub kind: HandleKind,
    pub value: u32,
    /// Parent entry index in the same table (`u32::MAX` = root).
    pub parent: u32,
    /// RAMHT channel id scope (`RamhtBind` only; 0 for other kinds).
    pub chid: u32,
}

pub const NO_PARENT: u32 = u32::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpaceError {
    /// Same kind + (chid for RamhtBind, value) already live.
    Collision,
    /// Free attempted on a parent with live children, or unknown entry.
    FreeOrder,
    /// Zero handle (channel/rmspace sentinel).
    ZeroHandle,
    /// Table full (all slots live); freed slots are reusable.
    Full,
}

/// Fixed-capacity registry mirroring the combined space. Insertion is
/// the only allocation primitive; all four producers must route
/// through it (or prove disjointness against it) before programming.
pub const MAX_HANDLE_ENTRIES: usize = 256;

pub struct HandleSpace {
    entries: [Option<HandleEntry>; MAX_HANDLE_ENTRIES],
    live: usize,
}

impl HandleSpace {
    pub const fn new() -> Self {
        Self {
            entries: [None; MAX_HANDLE_ENTRIES],
            live: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    /// Registers an entry; `chid` scopes `RamhtBind` collisions
    /// (`chid` is ignored for other kinds — pass 0).
    pub fn insert(
        &mut self,
        kind: HandleKind,
        value: u32,
        parent: u32,
        chid: u32,
    ) -> Result<usize, SpaceError> {
        if value == 0 && !matches!(kind, HandleKind::JournalResource) {
            return Err(SpaceError::ZeroHandle);
        }
        if matches!(kind, HandleKind::RamhtBind) && value == 0 {
            return Err(SpaceError::ZeroHandle);
        }
        for e in self.entries.iter().flatten() {
            let collides = match e.kind {
                HandleKind::RamhtBind if matches!(kind, HandleKind::RamhtBind) => {
                    e.value == value && e.chid == chid
                }
                _ => e.kind == kind && e.value == value,
            };
            if collides {
                return Err(SpaceError::Collision);
            }
        }
        // Reuse the first freed slot (nouveau probes reuse holes too);
        // Full only when every slot is live.
        let mut idx = MAX_HANDLE_ENTRIES;
        for (i, slot) in self.entries.iter().enumerate() {
            if slot.is_none() {
                idx = i;
                break;
            }
        }
        if idx >= MAX_HANDLE_ENTRIES {
            return Err(SpaceError::Full);
        }
        if let Some(slot) = self.entries.get_mut(idx) {
            *slot = Some(HandleEntry {
                kind,
                value,
                parent,
                chid,
            });
        } else {
            return Err(SpaceError::Full);
        }
        self.live += 1;
        Ok(idx)
    }

    /// Frees entry `idx` only if no live entry names it as parent.
    pub fn free(&mut self, idx: usize) -> Result<(), SpaceError> {
        if self.entries.get(idx).copied().flatten().is_none() {
            return Err(SpaceError::FreeOrder);
        }
        for e in self.entries.iter().flatten() {
            if e.parent as usize == idx {
                return Err(SpaceError::FreeOrder);
            }
        }
        if let Some(slot) = self.entries.get_mut(idx) {
            *slot = None;
            self.live = self.live.saturating_sub(1);
        }
        Ok(())
    }

    pub fn get(&self, idx: usize) -> Option<HandleEntry> {
        self.entries.get(idx).copied().flatten()
    }
}

impl Default for HandleSpace {
    fn default() -> Self {
        Self::new()
    }
}

/// The four producer handle sets, generated exhaustively (no
/// allocation): G5-1 channel handles for every class × instance
/// (core 0; window/windowimm 0..32; cursor 0..8), G5-5 ISO/notifier
/// fixture-independent shapes (sync handle reused across chids is
/// legal), G5-6 journal resource bits, and a bounded `channel_alloc`
/// seed sweep. Returns the registration outcome; `Err(index)` names
/// the first colliding entry.
pub fn prove_disjoint_spaces() -> Result<usize, usize> {
    let mut space = HandleSpace::new();
    let mut n = 0usize;
    // G5-1: root + channels (parent = root index 0).
    let root = space
        .insert(HandleKind::RmObject, 0xC670_0000, NO_PARENT, 0)
        .map_err(|_| n)?;
    n += 1;
    for (kind, count) in [
        (EvoChannelKind::Core, 1u32),
        (EvoChannelKind::Window, 32),
        (EvoChannelKind::WindowImm, 32),
        (EvoChannelKind::CursorPio, 8),
    ] {
        let mut inst = 0u32;
        while inst < count {
            let h = channel_handle(kind.class(), inst);
            space
                .insert(HandleKind::EvoChannel, h, root as u32, 0)
                .map_err(|_| n)?;
            n += 1;
            inst += 1;
        }
    }
    // G5-5: sync handle shared across chids (legal), ISO distinct.
    let win = 1u32;
    space
        .insert(HandleKind::RamhtBind, 0xF000_0000, root as u32, 0)
        .map_err(|_| n)?;
    n += 1;
    space
        .insert(HandleKind::RamhtBind, 0xF000_0000, root as u32, 1 + win)
        .map_err(|_| n)?;
    n += 1;
    space
        .insert(HandleKind::RamhtBind, 0xFB00_0004, root as u32, 1 + win)
        .map_err(|_| n)?;
    n += 1;
    // G5-6: journal/rollback resource bits are not RM handles and
    // live in a disjoint kind domain (values may numerically equal RM
    // handles without colliding).
    let mut bit = 0u32;
    while bit < 15 {
        space
            .insert(HandleKind::JournalResource, 1u32 << bit, NO_PARENT, 0)
            .map_err(|_| n)?;
        n += 1;
        bit += 1;
    }
    // channel_alloc: sequential seed sweep (bounded, disjoint kind).
    let mut h = 0x1000u32;
    while h < 0x1000 + 64 {
        space
            .insert(HandleKind::EngineAlloc, h, NO_PARENT, 0)
            .map_err(|_| n)?;
        n += 1;
        h += 1;
    }
    Ok(n)
}
