#![forbid(unsafe_code)]

//! Notifier-binding executor (C3 seat model) and the IRQ-tick sampler gate.
//!
//! Host model of the ordering the KMD executor must follow when it binds,
//! rebinds, and unbinds the core UPDATE completion record. It owns only the
//! ORDER of the steps and the tick refresh rule; the MMIO and mapping work
//! sits behind [`RecordMapper`] and [`RecordReader`]. The kernel crate cannot
//! host-test (E0152), so the seat is a thin caller of these methods.
//!
//! Protocol (design doc §3):
//!
//! - bind (first):  `stage` (PASSIVE, maps) -> `publish` (state_lock)
//! - rebind:        `withdraw` (state_lock) -> `release_pending` (PASSIVE,
//!   unmaps the old VA) -> `stage` (PASSIVE, maps) -> `publish` (state_lock)
//! - unbind/stop/TDR: `withdraw` (state_lock) -> `release_pending` (PASSIVE)
//! - tick refresh (DPC, state_lock): `refresh_on_tick(CrtcVsyncIrq, ..)`
//!   reads only the PUBLISHED VA and refuses every other source.
//!
//! Invariants (pinned by `notifier_bind_model/tests.rs` and the fuzz suite):
//!
//! - I1: a VA is visible to the sampler only after its map succeeded and
//!   only through `publish`.
//! - I2: a published VA is never unmapped; a VA is unmapped at most once.
//! - I3: `withdraw` unpublishes and clears readiness in one locked step, so
//!   a failed rebind is fail-closed (unbound), never stale-bound.
//! - I4: the sampler never reads a staged, withdrawn, or released VA.
//! - I5: the chain generation and the readiness mirror are equal whenever bound.
//!
//! Evidence: `[A]` ordering derived from the existing kernel seats and the
//! OQ-W1 pin; `[V]` host tests only. No `[VM]` or `[H]` claim.

use super::evo_notifier::{decode_notifier, NotifierClass, NOTIFIER_DWORDS};
use super::proof_readiness::{ClearReason, ProofReadiness};
use super::vblank_notify_model::VblankNotifyChain;

/// One UPDATE completion record: four 32-bit words (`clc67d.h:35`).
pub const RECORD_BYTES: u64 = (NOTIFIER_DWORDS * 4) as u64;

/// Origin of a refresh request. Only the real CRTC_VSYNC interrupt may drive
/// a sampler refresh; the display-only KMDOD timer and any synthetic source
/// are refused without a record read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TickSource {
    CrtcVsyncIrq,
    SyntheticTimer,
    DisplayOnlyTimer,
}

/// PASSIVE_LEVEL, `state_lock` NOT held. Maps the 16-byte record and unmaps
/// it. A returned VA of 0 is treated as a failed map.
pub trait RecordMapper {
    fn map_record(&mut self, record_pa: u64) -> Option<usize>;
    fn unmap_record(&mut self, va: usize);
}

/// Bounded volatile read of one published record. The caller holds the lock.
pub trait RecordReader {
    fn read_record(&self, va: usize) -> [u32; NOTIFIER_DWORDS];
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BindError {
    /// Zero, or not 16-byte aligned.
    BadPa,
    /// Stage requested while a binding is still published or staged.
    NotWithdrawn,
    /// Publish requested without a completed stage.
    NotStaged,
    /// The mapper refused; the executor stays unbound.
    MapFailed,
    /// A previous VA has not been released; stage must wait for it.
    UnmapPending,
    /// Release requested with nothing pending.
    NothingPending,
    /// The chain's u64 binding generation is exhausted (`u64::MAX`
    /// issued); publish refused fail-closed, executor stays staged.
    GenerationExhausted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TickRefusal {
    NotHardwareSource,
}

/// The result of one tick refresh: the words read (zeroed when no read
/// happened) and whether they are valid for the current binding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TickSample {
    pub words: [u32; NOTIFIER_DWORDS],
    pub valid: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Unbound,
    Staged { pa: u64, va: usize },
    Bound { pa: u64, va: usize },
}

/// Executor state: the current phase and at most one VA awaiting unmap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotifierBinder {
    phase: Phase,
    pending_unmap: Option<usize>,
}

impl Default for NotifierBinder {
    fn default() -> Self {
        Self::new()
    }
}

impl NotifierBinder {
    pub const fn new() -> Self {
        Self {
            phase: Phase::Unbound,
            pending_unmap: None,
        }
    }

    /// The VA the sampler may read (published binding only).
    pub fn published_va(&self) -> Option<usize> {
        match self.phase {
            Phase::Bound { va, .. } => Some(va),
            Phase::Unbound | Phase::Staged { .. } => None,
        }
    }

    pub fn published_pa(&self) -> Option<u64> {
        match self.phase {
            Phase::Bound { pa, .. } => Some(pa),
            Phase::Unbound | Phase::Staged { .. } => None,
        }
    }

    /// The staged (mapped, not yet published) VA, for the seat and tests.
    pub fn staged_va(&self) -> Option<usize> {
        match self.phase {
            Phase::Staged { va, .. } => Some(va),
            Phase::Unbound | Phase::Bound { .. } => None,
        }
    }

    /// The VA withdrawn and waiting for `release_pending`.
    pub fn pending_unmap(&self) -> Option<usize> {
        self.pending_unmap
    }

    fn current_va(&self) -> Option<usize> {
        match self.phase {
            Phase::Unbound => None,
            Phase::Staged { va, .. } | Phase::Bound { va, .. } => Some(va),
        }
    }

    /// PASSIVE, no `state_lock`. Maps the record first; nothing is published.
    /// Only legal from unbound with no pending unmap (I1, I3).
    pub fn stage(
        &mut self,
        record_pa: u64,
        mapper: &mut impl RecordMapper,
    ) -> Result<(), BindError> {
        if record_pa == 0 || !record_pa.is_multiple_of(RECORD_BYTES) {
            return Err(BindError::BadPa);
        }
        if !matches!(self.phase, Phase::Unbound) {
            return Err(BindError::NotWithdrawn);
        }
        if self.pending_unmap.is_some() {
            return Err(BindError::UnmapPending);
        }
        let va = mapper
            .map_record(record_pa)
            .filter(|&va| va != 0)
            .ok_or(BindError::MapFailed)?;
        self.phase = Phase::Staged { pa: record_pa, va };
        Ok(())
    }

    /// `state_lock` held (DISPATCH). Publishes the staged PA and VA together:
    /// the chain issues its next u64 binding generation, readiness binds
    /// that generation and clears the sampled record, then the VA becomes
    /// visible to the sampler. Generation exhaustion (`u64::MAX`) refuses
    /// fail-closed: readiness is cleared and the executor stays staged.
    pub fn publish(
        &mut self,
        chain: &mut VblankNotifyChain,
        readiness: &mut ProofReadiness,
    ) -> Result<(), BindError> {
        let Phase::Staged { pa, va } = self.phase else {
            return Err(BindError::NotStaged);
        };
        let generation = chain.note_notifier_bound();
        if generation == 0 {
            readiness.clear(ClearReason::Unbind);
            return Err(BindError::GenerationExhausted);
        }
        let _ = readiness.note_bound(NotifierClass::C67dCore, generation);
        self.phase = Phase::Bound { pa, va };
        Ok(())
    }

    /// `state_lock` held. Unpublishes whatever is staged or bound, unbinds
    /// the chain (current generation 0; counter retained), and clears
    /// readiness in full. The VA moves to
    /// `pending_unmap` for a PASSIVE release after the lock is dropped.
    /// Safe from every phase, including after a failed rebind (I3).
    pub fn withdraw(
        &mut self,
        chain: &mut VblankNotifyChain,
        readiness: &mut ProofReadiness,
        reason: ClearReason,
    ) {
        chain.note_notifier_unbound();
        readiness.clear(reason);
        if let Some(va) = self.current_va() {
            debug_assert!(self.pending_unmap.is_none(), "one VA in flight at a time");
            self.pending_unmap = Some(va);
        }
        self.phase = Phase::Unbound;
    }

    /// PASSIVE, no `state_lock`. Unmaps the VA moved out by `withdraw`.
    /// Refuses while that VA is still reachable from the sampler (I2).
    pub fn release_pending(&mut self, mapper: &mut impl RecordMapper) -> Result<(), BindError> {
        let va = self.pending_unmap.ok_or(BindError::NothingPending)?;
        if self.current_va() == Some(va) {
            return Err(BindError::UnmapPending);
        }
        mapper.unmap_record(va);
        self.pending_unmap = None;
        Ok(())
    }

    /// `state_lock` held (DPC). Refreshes the sampled record for one tick.
    /// Reads happen only for a published binding whose generation matches
    /// the readiness mirror (I4, I5) — the generation check runs BEFORE
    /// any record read, so a mismatched generation never touches the
    /// record at all. Any
    /// other state publishes an invalid (zeroed) sample; a non-hardware
    /// source is refused before any read.
    pub fn refresh_on_tick(
        &self,
        source: TickSource,
        reader: &impl RecordReader,
        chain: &VblankNotifyChain,
        readiness: &mut ProofReadiness,
    ) -> Result<TickSample, TickRefusal> {
        if source != TickSource::CrtcVsyncIrq {
            return Err(TickRefusal::NotHardwareSource);
        }
        let sample = match self.phase {
            Phase::Bound { va, .. } => {
                // Generation currency BEFORE any record read (review fix):
                // a stale/mismatched binding is refused with zero reads
                // and a zeroed invalid sample, never a read-then-discard.
                let generation = chain.current_binding_generation();
                let current =
                    generation != 0 && readiness.binding_generation() == generation;
                if !current {
                    TickSample {
                        words: [0; NOTIFIER_DWORDS],
                        valid: false,
                    }
                } else {
                    let words = reader.read_record(va);
                    TickSample {
                        words,
                        valid: decode_notifier(NotifierClass::C67dCore, &words).is_ok(),
                    }
                }
            }
            Phase::Unbound | Phase::Staged { .. } => TickSample {
                words: [0; NOTIFIER_DWORDS],
                valid: false,
            },
        };
        let _ = readiness.note_snapshot(NotifierClass::C67dCore, sample.words, sample.valid);
        Ok(sample)
    }

    /// Gate for raising `program_flip_ready`: only a published binding whose
    /// generation is mirrored in readiness. A staged VA never opens the gate.
    pub fn may_set_program_ready(
        &self,
        chain: &VblankNotifyChain,
        readiness: &ProofReadiness,
    ) -> bool {
        let generation = chain.current_binding_generation();
        matches!(self.phase, Phase::Bound { .. })
            && generation != 0
            && readiness.binding_generation() == generation
    }
}

#[cfg(test)]
#[path = "notifier_bind_model/tests.rs"]
mod tests;
