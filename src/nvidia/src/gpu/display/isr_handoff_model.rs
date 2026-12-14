//! ISR-side admission and ISR -> DPC handoff for the hardware vblank
//! chain (G6-11 contract fix; pure, heap-free, `#![forbid(unsafe_code)]`).
//!
//! The WDDM contract (public DXGK interrupt docs; glm audit
//! `docs/ACTIVATION_FAILURE_AUDIT.md` T-g rows N1/N2/N7) requires the
//! `CRTC_VSYNC` notify to be issued from the interrupt routine at DIRQL,
//! followed by `DxgkCbQueueDpc` before the ISR returns TRUE, and the
//! dismiss of the hardware interrupt before TRUE. The authoritative
//! proven gate (`VblankNotifyChain::hardware_vblank_proven_ts`) mutates
//! presenter state and must run under the driver's `state_lock`, which
//! the ISR may never take. So:
//!
//! - The locked paths publish a [`ProofSnapshot`] of the owned chain
//!   through [`ProofSeqlock`] (single writer: the lock holder).
//! - The ISR reads it lock-free and runs [`isr_admit`], a pure function
//!   that makes the SAME decisions, in the SAME order, as the chain's
//!   gate. Admission is the only thing the ISR decides; it never
//!   mutates the chain.
//! - An admitted retrace is pushed into [`HandoffRing`] (SPSC, ISR
//!   producer, DPC consumer). The DPC replays every entry through the
//!   owned chain (the sole authority, M1/M2); a replay rejection of an
//!   admitted entry is counted as a divergence and fails the flip
//!   completion closed.
//!
//! Admission reproduces the chain's gate ordering exactly
//! (`check_head`, notifier `Finished`, flip-scoped freshness (OQ-W1),
//! address, monotonic timestamp, storm) plus the binding-generation check
//! (0/unbound sheds; in-flight entries are re-checked at replay with
//! [`binding_is_current`]); the
//! equivalence property is fuzzed against the live chain in
//! `isr_handoff_model/tests.rs`. Storm accounting: the ring's `pending`
//! counter is the count of OS-facing notifies not yet drained by the DPC
//! (incremented by admission, decremented by pop), which is exactly the
//! storm guard's meaning (`STORM_LIMIT` undrained notifies).
//!
//! Evidence: [A] static analysis of the in-repo contract rows, [V]
//! host unit + fuzz tests. No VM or hardware run.

use core::sync::atomic::{fence, AtomicBool, AtomicU32, AtomicU64, Ordering};

use crate::gpu::irq_demux_model::IRQ_RING_CAP;

use super::vblank_notify_model::{ProofSnapshot, STORM_LIMIT};

/// Ring capacity (the same bound the ISR decode ring uses).
pub const HANDOFF_CAP: usize = IRQ_RING_CAP;

/// Seqlock read retries before the ISR gives up and sheds (fail closed).
pub const PROOF_READ_RETRIES: u32 = 4;

/// Why the ISR refused to admit a retrace (fail closed; never notifies).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IsrShed {
    /// Head is not the armed source (or nothing is armed).
    NoSource,
    /// Armed head has not been observed running (`FE_CORE_HEAD_STATE`).
    HeadNotRunning,
    /// EVO completion notifier does not decode `Finished`.
    NotifierIncomplete,
    /// No notifier binding generation is published (0 = unbound) or the
    /// admission's binding was invalidated: fail closed.
    StaleBinding,
    /// A queued flip would retire on this retrace, but the `Finished`
    /// record's `PRESENT_COUNT` is not newer than the record that
    /// proved the previous flip (OQ-W1, flip-scoped A1). A replayed
    /// snapshot cannot authorize another flip.
    StaleNotifier,
    /// No address is programmed (non-NULL PhysicalAddress contract, C-4).
    AddressUnset,
    /// Timestamp equal to or behind the last admitted retrace (A3: the
    /// timestamps are strictly increasing; an equal one is a duplicate).
    NonMonotonic,
    /// Timestamp 0 is the unset sentinel, never valid evidence (A9).
    InvalidTimestamp,
    /// `STORM_LIMIT` OS notifies are still awaiting the DPC.
    StormLimit,
}

/// Verdict of one ISR admission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IsrVerdict {
    /// Proven retrace. `notify` = the OS must be told now (VSYNC enabled);
    /// `address` is the latched address the notify carries (proven).
    Admit {
        notify: bool,
        ts_ns: u64,
        address: u64,
    },
    Shed(IsrShed),
}

/// Pure ISR admission. Mirrors `VblankNotifyChain::hardware_vblank_inner`
/// in ordering and predicates; `pending_notifies` is the storm counter.
///
/// IRQL: any (pure function over copied data; used at DIRQL by the ISR).
pub fn isr_admit(
    snap: &ProofSnapshot,
    head: u8,
    ts_ns: u64,
    last_ts_ns: Option<u64>,
    pending_notifies: u32,
) -> IsrVerdict {
    match snap.armed_head {
        Some(armed) if armed == head => {}
        _ => return IsrVerdict::Shed(IsrShed::NoSource),
    }
    if !snap.head_running {
        return IsrVerdict::Shed(IsrShed::HeadNotRunning);
    }
    // C4 in-flight invalidation: a snapshot with no binding
    // generation (0 = unbound) is not provable. The DPC replay
    // additionally rejects entries whose captured generation no
    // longer matches
    // (`binding_is_current`).
    if snap.binding_generation == 0 {
        return IsrVerdict::Shed(IsrShed::StaleBinding);
    }
    if !snap.notifier_finished {
        return IsrVerdict::Shed(IsrShed::NotifierIncomplete);
    }
    // OQ-W1: mirrors the chain's flip-scoped freshness gate. Idle
    // retraces (nothing to retire) may reuse the last record.
    if snap.flip_retire_pending && !snap.notifier_count_fresh {
        return IsrVerdict::Shed(IsrShed::StaleNotifier);
    }
    if snap.expected_address == 0 {
        return IsrVerdict::Shed(IsrShed::AddressUnset);
    }
    if ts_ns == 0 {
        return IsrVerdict::Shed(IsrShed::InvalidTimestamp);
    }
    if let Some(last) = last_ts_ns {
        if ts_ns <= last {
            return IsrVerdict::Shed(IsrShed::NonMonotonic);
        }
    }
    if snap.vsync_enabled && pending_notifies >= STORM_LIMIT {
        return IsrVerdict::Shed(IsrShed::StormLimit);
    }
    IsrVerdict::Admit {
        notify: snap.vsync_enabled,
        ts_ns,
        address: snap.expected_address,
    }
}

/// Whether an ISR-captured binding generation still matches the
/// current chain generation (full `u64`, G5-7 Ruling 4). The DPC
/// replay must shed (counted, no flip feed) when this is false: the
/// notifier binding changed (bind, same-PA rebind, or unbind)
/// between the DIRQL admit and the replay. Generations are monotonic
/// and never reused, so a stale same-PA entry can never match a
/// rebind. 0 (unbound) is never current.
///
/// IRQL: any (pure).
pub const fn binding_is_current(entry_generation: u64, current_generation: u64) -> bool {
    entry_generation != 0 && entry_generation == current_generation
}

/// Seqlock-published copy of [`ProofSnapshot`] (single writer under the
/// driver lock; any number of lock-free readers at DIRQL).
///
/// Writer: `seq` goes odd, fields are stored, `seq` goes even again.
/// Reader: retries while `seq` is odd or changed across the field reads,
/// and returns `None` after [`PROOF_READ_RETRIES`] (the ISR then sheds).
pub struct ProofSeqlock {
    seq: AtomicU32,
    /// 0 = nothing armed, otherwise armed head + 1.
    armed: AtomicU32,
    running: AtomicBool,
    vsync: AtomicBool,
    address: AtomicU64,
    notifier: AtomicBool,
    notifier_fresh: AtomicBool,
    flip_pending: AtomicBool,
    binding_generation: AtomicU64,
}

impl ProofSeqlock {
    /// Unpublished state: nothing armed, so every read sheds.
    ///
    /// IRQL: any (construction).
    pub fn new() -> Self {
        Self {
            seq: AtomicU32::new(0),
            armed: AtomicU32::new(0),
            running: AtomicBool::new(false),
            vsync: AtomicBool::new(false),
            address: AtomicU64::new(0),
            notifier: AtomicBool::new(false),
            notifier_fresh: AtomicBool::new(false),
            flip_pending: AtomicBool::new(false),
            binding_generation: AtomicU64::new(0),
        }
    }

    /// Publish a snapshot. Caller must hold the driver lock (single writer).
    ///
    /// IRQL: PASSIVE..DISPATCH_LEVEL under the state lock.
    pub fn publish(&self, snap: &ProofSnapshot) {
        let s0 = self.seq.load(Ordering::Relaxed);
        self.seq.store(s0.wrapping_add(1), Ordering::Relaxed);
        fence(Ordering::Release);
        let armed = match snap.armed_head {
            Some(h) => u32::from(h) + 1,
            None => 0,
        };
        self.armed.store(armed, Ordering::Relaxed);
        self.running.store(snap.head_running, Ordering::Relaxed);
        self.vsync.store(snap.vsync_enabled, Ordering::Relaxed);
        self.address.store(snap.expected_address, Ordering::Relaxed);
        self.notifier
            .store(snap.notifier_finished, Ordering::Relaxed);
        self.notifier_fresh
            .store(snap.notifier_count_fresh, Ordering::Relaxed);
        self.flip_pending
            .store(snap.flip_retire_pending, Ordering::Relaxed);
        self.binding_generation
            .store(snap.binding_generation, Ordering::Relaxed);
        self.seq.store(s0.wrapping_add(2), Ordering::Release);
    }

    /// Lock-free read of the last published snapshot, or `None` when a
    /// publish stayed in flight for every attempt (fail closed).
    ///
    /// IRQL: any (atomics only).
    pub fn read(&self) -> Option<ProofSnapshot> {
        let mut attempt: u32 = 0;
        while attempt <= PROOF_READ_RETRIES {
            let s1 = self.seq.load(Ordering::Acquire);
            if s1 & 1 == 0 {
                let armed = self.armed.load(Ordering::Relaxed);
                let running = self.running.load(Ordering::Relaxed);
                let vsync = self.vsync.load(Ordering::Relaxed);
                let address = self.address.load(Ordering::Relaxed);
                let notifier = self.notifier.load(Ordering::Relaxed);
                let notifier_fresh = self.notifier_fresh.load(Ordering::Relaxed);
                let flip_pending = self.flip_pending.load(Ordering::Relaxed);
                let binding_generation = self.binding_generation.load(Ordering::Relaxed);
                fence(Ordering::Acquire);
                if self.seq.load(Ordering::Relaxed) == s1 {
                    let armed_head = if armed == 0 {
                        None
                    } else {
                        u8::try_from(armed - 1).ok()
                    };
                    return Some(ProofSnapshot {
                        armed_head,
                        head_running: running,
                        vsync_enabled: vsync,
                        expected_address: address,
                        notifier_finished: notifier,
                        notifier_count_fresh: notifier_fresh,
                        flip_retire_pending: flip_pending,
                        binding_generation,
                    });
                }
            }
            attempt += 1;
        }
        None
    }
}

impl Default for ProofSeqlock {
    fn default() -> Self {
        Self::new()
    }
}

/// What the ISR decided for one admitted retrace, carried to the DPC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandoffKind {
    /// Proven, VSYNC disabled: the DPC replays it for flip accounting only.
    ReplayOnly,
    /// Proven and the OS was notified by the ISR (DxgkCbNotifyInterrupt).
    NotifiedInIsr,
    /// Proven and due a notify, but a DMA completion was pending (C-3):
    /// the DPC emits the CRTC_VSYNC notify after the DMA notifies.
    DeferredNotify,
}

impl HandoffKind {
    /// Whether the OS is (or will be) told about this retrace.
    pub const fn notifies(self) -> bool {
        !matches!(self, HandoffKind::ReplayOnly)
    }

    const fn code(self) -> u32 {
        match self {
            HandoffKind::ReplayOnly => 1,
            HandoffKind::NotifiedInIsr => 2,
            HandoffKind::DeferredNotify => 3,
        }
    }

    fn from_code(code: u32) -> Option<Self> {
        match code {
            1 => Some(HandoffKind::ReplayOnly),
            2 => Some(HandoffKind::NotifiedInIsr),
            3 => Some(HandoffKind::DeferredNotify),
            _ => None,
        }
    }
}

/// One admitted retrace queued for the DPC replay.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandoffEntry {
    pub head: u8,
    pub kind: HandoffKind,
    /// Monotonic ns (M3), already clamped by [`HandoffRing::clamp_ts`].
    pub ts_ns: u64,
    /// Latched address the admission proved.
    pub address: u64,
}

struct Slot {
    head: AtomicU32,
    kind: AtomicU32,
    ts_ns: AtomicU64,
    address: AtomicU64,
    binding_generation: AtomicU64,
}

/// SPSC handoff ring with the storm counter and the ISR timestamp clamp.
/// Producer: the ISR (one display MSI). Consumer: the DPC (under the
/// driver lock). All state is atomic; no allocation, no locks.
pub struct HandoffRing {
    slots: [Slot; HANDOFF_CAP],
    produced: AtomicU64,
    consumed: AtomicU64,
    dropped: AtomicU64,
    /// OS-facing notifies admitted and not yet popped by the DPC.
    pending: AtomicU32,
    /// Largest timestamp admitted so far (ISR monotonic clamp).
    last_ts_ns: AtomicU64,
}

impl HandoffRing {
    /// IRQL: any (construction).
    pub fn new() -> Self {
        Self {
            slots: core::array::from_fn(|_| Slot {
                head: AtomicU32::new(0),
                kind: AtomicU32::new(0),
                ts_ns: AtomicU64::new(0),
                address: AtomicU64::new(0),
                binding_generation: AtomicU64::new(0),
            }),
            produced: AtomicU64::new(0),
            consumed: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            pending: AtomicU32::new(0),
            last_ts_ns: AtomicU64::new(0),
        }
    }

    /// Undrained OS-facing notifies (the storm counter).
    ///
    /// IRQL: any (atomic read).
    pub fn pending(&self) -> u32 {
        self.pending.load(Ordering::Relaxed)
    }

    /// Entries dropped because the ring was full (sticky).
    ///
    /// IRQL: any (atomic read).
    pub fn dropped(&self) -> u64 {
        self.dropped.load(Ordering::Relaxed)
    }

    /// Queued entries not yet popped.
    ///
    /// IRQL: any (atomic read).
    pub fn len(&self) -> u64 {
        let p = self.produced.load(Ordering::Acquire);
        let c = self.consumed.load(Ordering::Relaxed);
        p.wrapping_sub(c)
    }

    /// Whether no entry is queued.
    ///
    /// IRQL: any (atomic reads).
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Clamp a raw timestamp to the admitted monotonic anchor. Returns
    /// `(previous_anchor, effective_ts)` where `effective_ts >= previous`.
    ///
    /// IRQL: any (atomic fetch_max).
    pub fn clamp_ts(&self, now_ns: u64) -> (u64, u64) {
        let prev = self.last_ts_ns.fetch_max(now_ns, Ordering::AcqRel);
        (prev, prev.max(now_ns))
    }

    /// Whether one more entry fits (ISR pre-check before notifying).
    ///
    /// IRQL: any (atomic reads).
    pub fn has_space(&self) -> bool {
        self.len() < HANDOFF_CAP as u64
    }

    /// Enqueue from the ISR. `Err(entry)` when full (counted in `dropped`).
    /// Notify-bearing entries increment the storm counter. The legacy
    /// form carries generation 0 (no binding check); the C4 seat uses
    /// [`Self::try_push_with_binding`].
    ///
    /// IRQL: DIRQL (ISR, sole producer).
    pub fn try_push(&self, entry: HandoffEntry) -> Result<(), HandoffEntry> {
        self.try_push_with_binding(entry, 0)
    }

    /// Enqueue an admitted retrace with the notifier-binding
    /// generation the ISR captured (full `u64`). The DPC pairs this
    /// with [`Self::pop_with_binding`] and [`binding_is_current`]; an
    /// entry captured under an older generation is shed (in-flight
    /// invalidation, G5-7 Ruling 4).
    ///
    /// IRQL: DIRQL (ISR, sole producer).
    pub fn try_push_with_binding(
        &self,
        entry: HandoffEntry,
        binding_generation: u64,
    ) -> Result<(), HandoffEntry> {
        if !self.has_space() {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return Err(entry);
        }
        let p = self.produced.load(Ordering::Relaxed);
        let idx = (p % HANDOFF_CAP as u64) as usize;
        if let Some(slot) = self.slots.get(idx) {
            slot.head.store(u32::from(entry.head), Ordering::Relaxed);
            slot.kind.store(entry.kind.code(), Ordering::Relaxed);
            slot.ts_ns.store(entry.ts_ns, Ordering::Relaxed);
            slot.address.store(entry.address, Ordering::Relaxed);
            slot.binding_generation
                .store(binding_generation, Ordering::Relaxed);
        } else {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return Err(entry);
        }
        if entry.kind.notifies() {
            self.pending.fetch_add(1, Ordering::Relaxed);
        }
        self.produced.store(p.wrapping_add(1), Ordering::Release);
        Ok(())
    }

    /// Dequeue for the DPC replay (sole consumer). Notify-bearing entries
    /// leave the storm counter.
    ///
    /// IRQL: DISPATCH_LEVEL under the state lock (consumer).
    pub fn pop(&self) -> Option<HandoffEntry> {
        self.pop_with_binding().map(|(entry, _)| entry)
    }

    /// Dequeue with the notifier-binding generation the ISR captured
    /// for this entry (full `u64`). The DPC must reject it when
    /// [`binding_is_current`] is false (C4 in-flight invalidation).
    ///
    /// IRQL: DISPATCH_LEVEL under the state lock (consumer).
    pub fn pop_with_binding(&self) -> Option<(HandoffEntry, u64)> {
        let p = self.produced.load(Ordering::Acquire);
        let c = self.consumed.load(Ordering::Relaxed);
        if c == p {
            return None;
        }
        let idx = (c % HANDOFF_CAP as u64) as usize;
        let slot = self.slots.get(idx)?;
        let head = slot.head.load(Ordering::Relaxed);
        let kind = HandoffKind::from_code(slot.kind.load(Ordering::Relaxed))?;
        let ts_ns = slot.ts_ns.load(Ordering::Relaxed);
        let address = slot.address.load(Ordering::Relaxed);
        let binding_generation = slot.binding_generation.load(Ordering::Relaxed);
        self.consumed.store(c.wrapping_add(1), Ordering::Release);
        if kind.notifies() {
            // Single decrementer (the DPC pop), and the only concurrent
            // writer is the ISR's increment, so a positive load guarantees
            // the subtraction cannot underflow.
            if self.pending.load(Ordering::Relaxed) > 0 {
                self.pending.fetch_sub(1, Ordering::Relaxed);
            }
        }
        Some((
            HandoffEntry {
                head: u8::try_from(head).ok()?,
                kind,
                ts_ns,
                address,
            },
            binding_generation,
        ))
    }

    /// Discard every queued entry (StopDevice / TDR). Returns how many
    /// were discarded; the storm counter is settled entry by entry.
    ///
    /// IRQL: DISPATCH_LEVEL or PASSIVE under the state lock.
    pub fn discard_all(&self) -> u64 {
        let mut n = 0u64;
        while self.pop().is_some() {
            n = n.saturating_add(1);
        }
        n
    }
}

impl Default for HandoffRing {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests;
