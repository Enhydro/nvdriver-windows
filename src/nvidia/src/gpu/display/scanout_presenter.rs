#![forbid(unsafe_code)]
//! `present_gate` integration seam: the pure `ScanoutPresenter` facade
//! the KMD calls from `DxgkDdiPresentDisplayOnly` (flip submits),
//! `DxgkDdiSetVidPnSourceAddress`, `DxgkDdiGetScanLine`, and
//! `DxgkDdiQueryCurrentFence`, plus the lock-free ISR->DPC latch.
//!
//! Lock-rule contract (KMD lead, N2): the kernel `vblank_chain` ring
//! is the ONE wired ISR->DPC mechanism. `AtomicVblankLatch` here is a
//! pure MODEL of that ring with identical claim/drain/shed semantics
//! (SPSC ring, full sheds counted), never a second wired path.
//! - Producer claim is token-gated (A4): only a
//!   [`ProvenVblankToken`] minted by [`accept_proven_vblank`] after
//!   `hardware_vblank_proven` accepts can be claimed — there is no
//!   raw set, so no caller can synthesize a latch event.
//! - The DPC path single-consumer drains the latch and calls
//!   `ScanoutPresenter::drain_latch` / `on_vblank` under the adapter
//!   lock (the existing `present_gate::tick_vblank` pattern at
//!   DISPATCH_LEVEL). The facade itself never locks or allocates.
//! - DDI paths (PASSIVE_LEVEL) call `submit_present` /
//!   `set_primary_address` / `get_scanline` / `current_fence` under the
//!   same adapter lock, exactly like today's `present_gate` consults.
//!
//! Gate rule: the facade mirrors `present_gate::consult_kick` — every
//! submit consults the deny-by-default `hw_gate` first, and with the
//! gate closed behavior is exactly today's honest no-vblank state: no
//! submit stages, no hardware event advances the chain, zero
//! completions. The single latch/event type is
//! `flip_chain_model::HardwareVblank{ts_ns, vsync_boundary,
//! proven_address}`, constructed only from an accepted proven event
//! (M1/R-G61); the KMD-owned chain remains the sole proof gate.

use super::evo_notifier::NotifierClass;
use super::flip_chain_model::{
    DrainReason, FlipChain, FlipChainBatch, FlipChainError, FlipChainOutcome, FlipSubmit,
    FlipTiming, HardwareVblank, SyncMode, MAX_BUFFERS,
};
use super::present_model::{program_iso_params, PresentFormat, ScanoutError, ScanoutSession};
use super::scanout_backing::ScanoutBacking;
use super::vblank_notify_model::{ChainError, VblankNotifyChain};
use crate::gpu::irq_demux_model::IRQ_RING_CAP;
use crate::gpu::vram_vaspace_model::{
    scanout_frame_bytes, AllocError, ScanoutAlloc, SCANOUT_OFFSET_ALIGN,
};
use crate::hw_gate::{evaluate_gate, GateDecision, GateInputs, GateResult};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// One drained latch snapshot (kernel-ring FIFO order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LatchedVblank {
    pub generation: u64,
    pub ts_ns: u64,
    pub vsync_boundary: bool,
    pub proven_address: u64,
}

/// Latch accounting snapshot (N2: same counters as the kernel ring —
/// claimed/drained/shed-full).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LatchStats {
    pub claimed: u64,
    pub drained: u64,
    /// Claims shed because the ring was full (kernel `ring_dropped`).
    pub dropped_ring_full: u64,
}

/// Unforgeable proof token (A4): minted ONLY by
/// [`accept_proven_vblank`] after `hardware_vblank_proven` accepts a
/// retrace. Fields are private and there is no public constructor, so
/// safe callers cannot fabricate a latch event; the latch can only be
/// claimed with a token an accepted proof produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProvenVblankToken {
    ts_ns: u64,
    vsync_boundary: bool,
    proven_address: u64,
}

impl ProvenVblankToken {
    pub const fn ts_ns(&self) -> u64 {
        self.ts_ns
    }

    pub const fn vsync_boundary(&self) -> bool {
        self.vsync_boundary
    }

    pub const fn proven_address(&self) -> u64 {
        self.proven_address
    }
}

/// The ONLY mint site for [`ProvenVblankToken`]: run the consumed
/// chain's proven gate (`hardware_vblank_proven`: notifier `Finished`
///
/// Caveat (plainly): "unforgeable" is API-level only within safe
/// Rust — this helper TRUSTS the caller-supplied notifier words /
/// address snapshot, exactly as the kernel proven path trusts its
/// DMA snapshot. A caller that fabricates words can mint a token;
/// the guarantee is that no completion path exists WITHOUT going
/// through this accept function.
/// + latched-address match + armed/running head) and mint on accept.
///
/// A storm-shed retrace (empty plan) is NOT an accept: it returns
/// `NoVblankSource` and mints nothing.
pub fn accept_proven_vblank(
    chain: &mut VblankNotifyChain,
    head: u8,
    hw_address: u64,
    notifier_class: NotifierClass,
    notifier_words: &[u32],
    ts_ns: u64,
    vsync_boundary: bool,
) -> Result<ProvenVblankToken, ChainError> {
    let plan = chain.hardware_vblank_proven(head, hw_address, notifier_class, notifier_words)?;
    if plan.len == 0 {
        return Err(ChainError::NoVblankSource);
    }
    Ok(ProvenVblankToken {
        ts_ns,
        vsync_boundary,
        proven_address: hw_address,
    })
}

#[derive(Debug)]
struct LatchSlot {
    seq: AtomicU64,
    ts_ns: AtomicU64,
    boundary: AtomicBool,
    proven_address: AtomicU64,
}

/// Pure model of the kernel SPSC vblank ring (N2: G5-4's
/// `vblank_chain` ring is authoritative in production; this is its
/// core-side semantic twin, never a second wired path). Semantics
/// mirror the kernel ring: single producer `claim` (here gated by a
/// [`ProvenVblankToken`], A4), FIFO `drain_one` by the single
/// consumer, full ring sheds at claim (counted
/// `dropped_ring_full`, kernel `ring_dropped`), generation-stamped
/// slots so a racing claim/drain can never tear a snapshot.
#[derive(Debug)]
pub struct AtomicVblankLatch {
    slots: [LatchSlot; IRQ_RING_CAP],
    head: AtomicU64,
    tail: AtomicU64,
    ring_dropped: AtomicU64,
    claimed: AtomicU64,
    drained: AtomicU64,
}

impl AtomicVblankLatch {
    pub fn new() -> Self {
        Self {
            slots: core::array::from_fn(|i| LatchSlot {
                seq: AtomicU64::new(i as u64),
                ts_ns: AtomicU64::new(0),
                boundary: AtomicBool::new(false),
                proven_address: AtomicU64::new(0),
            }),
            head: AtomicU64::new(0),
            tail: AtomicU64::new(0),
            ring_dropped: AtomicU64::new(0),
            claimed: AtomicU64::new(0),
            drained: AtomicU64::new(0),
        }
    }

    fn slot_at(&self, pos: u64) -> Option<&LatchSlot> {
        self.slots.get((pos % IRQ_RING_CAP as u64) as usize)
    }

    /// Producer claim (single producer): publish one proven event.
    /// Returns false (shed, counted) when the ring is full — the
    /// kernel ring's full behavior. Requires a
    /// [`ProvenVblankToken`]; there is no raw set.
    pub fn claim(&self, token: &ProvenVblankToken) -> bool {
        let pos = self.head.load(Ordering::Relaxed);
        let slot = match self.slot_at(pos) {
            Some(s) => s,
            None => return false,
        };
        if slot.seq.load(Ordering::Acquire) != pos {
            self.ring_dropped.fetch_add(1, Ordering::Relaxed);
            return false;
        }
        slot.ts_ns.store(token.ts_ns, Ordering::Relaxed);
        slot.boundary.store(token.vsync_boundary, Ordering::Relaxed);
        slot.proven_address
            .store(token.proven_address, Ordering::Relaxed);
        slot.seq.store(pos.wrapping_add(1), Ordering::Release);
        self.head.store(pos.wrapping_add(1), Ordering::Relaxed);
        self.claimed.fetch_add(1, Ordering::Relaxed);
        true
    }

    /// Consumer drain (single consumer): pop the FIFO head exactly
    /// once, or `None` when empty. The slot frees for reuse at
    /// `pos + CAP` (kernel ring_tail discipline).
    pub fn drain_one(&self) -> Option<LatchedVblank> {
        let pos = self.tail.load(Ordering::Relaxed);
        let slot = self.slot_at(pos)?;
        if slot.seq.load(Ordering::Acquire) != pos.wrapping_add(1) {
            return None;
        }
        let snap = LatchedVblank {
            generation: pos.wrapping_add(1),
            ts_ns: slot.ts_ns.load(Ordering::Relaxed),
            vsync_boundary: slot.boundary.load(Ordering::Relaxed),
            proven_address: slot.proven_address.load(Ordering::Relaxed),
        };
        slot.seq
            .store(pos.wrapping_add(IRQ_RING_CAP as u64), Ordering::Release);
        self.tail.store(pos.wrapping_add(1), Ordering::Relaxed);
        self.drained.fetch_add(1, Ordering::Relaxed);
        Some(snap)
    }

    /// Events currently staged in the ring.
    pub fn len(&self) -> u64 {
        self.head
            .load(Ordering::Relaxed)
            .saturating_sub(self.tail.load(Ordering::Relaxed))
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn pending(&self) -> bool {
        !self.is_empty()
    }

    pub fn stats(&self) -> LatchStats {
        LatchStats {
            claimed: self.claimed.load(Ordering::Relaxed),
            drained: self.drained.load(Ordering::Relaxed),
            dropped_ring_full: self.ring_dropped.load(Ordering::Relaxed),
        }
    }
}

impl Default for AtomicVblankLatch {
    fn default() -> Self {
        Self::new()
    }
}

/// Facade configuration: gate inputs the KMD persists plus the ISO
/// context-DMA identity used for `Programmed` payloads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresenterConfig {
    pub opt_in_present: bool,
    pub prev_boot_abrupt: bool,
    pub ack_crash: bool,
    pub ctx_dma: u32,
    pub ctxdma_base: u64,
}

impl PresenterConfig {
    /// Deny-by-default: no opt-in, no ctxdma bound yet.
    pub const fn closed() -> Self {
        Self {
            opt_in_present: false,
            prev_boot_abrupt: false,
            ack_crash: false,
            ctx_dma: 0,
            ctxdma_base: 0,
        }
    }
}

/// A staged flip with its programming payloads, returned at submit
/// time (the KMD programs the EVO UPDATE from this; the token still
/// completes only at the hardware latch).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgrammedFlip {
    pub token: u64,
    /// CP-1: this token became the queue head and is the submit-ahead
    /// program candidate. The caller/seat programs it, then calls
    /// `note_program_accepted`; non-head tokens are programmed when the
    /// drain-batch `ProgramFlip` names them.
    pub became_head: bool,
    pub buffer: usize,
    pub address: u64,
    pub pitch_bytes: u32,
    pub format: PresentFormat,
    pub iso: super::present_model::IsoProgram,
}

/// `submit_present` outcome: programmed, denied by the gate (nothing
/// staged), or rejected by the chain (nothing staged).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitOutcome {
    Programmed(ProgrammedFlip),
    Denied(GateDecision),
    Rejected(FlipChainError),
}

/// Facade errors (KMD maps to NTSTATUS at the DDI boundary).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresenterError {
    Chain(FlipChainError),
    Session(ScanoutError),
    Alloc(AllocError),
}

/// S2 teardown certificate: the retired registration whose kernel
/// proof must be cleared before the identity may be reused. It carries
/// the source id (single-consumer per presenter), the VA/alloc id, the
/// retired physical range (cross-VA PA reuse must clear too), and a
/// generation (single-use: a stale or double clear is rejected).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProofInvalidation {
    /// Presenter/source identity: a certificate is single-consumer
    /// per source (another presenter's clear cannot consume it).
    pub source_id: u32,
    pub gpu_va: u64,
    pub alloc_id: u64,
    pub pa: u64,
    pub size_bytes: u64,
    pub generation: u64,
}

impl From<FlipChainError> for PresenterError {
    fn from(err: FlipChainError) -> Self {
        Self::Chain(err)
    }
}

impl From<ScanoutError> for PresenterError {
    fn from(err: ScanoutError) -> Self {
        Self::Session(err)
    }
}

impl From<AllocError> for PresenterError {
    fn from(err: AllocError) -> Self {
        Self::Alloc(err)
    }
}

/// Half-open physical-range overlap; overflow fails closed (treated
/// as overlapping) so a malformed certificate can never be bypassed.
fn ranges_overlap(a_pa: u64, a_size: u64, b_pa: u64, b_size: u64) -> bool {
    let a_end = a_pa.saturating_add(a_size);
    let b_end = b_pa.saturating_add(b_size);
    a_pa < b_end && b_pa < a_end
}

/// The `present_gate` seam facade: owns the flip chain (tokens) and
/// the DDI-order session (residency/address bookkeeping) for one
/// source. Not `Sync`: the KMD serializes it under `state_lock`,
/// exactly like `PresentGate` today; only the latch crosses to DIRQL.
#[derive(Debug)]
pub struct ScanoutPresenter {
    chain: FlipChain,
    session: ScanoutSession,
    source_id: u32,
    config: PresenterConfig,
    boot_kicks: u32,
    gate_allowed: bool,
    last_gate: Option<GateDecision>,
    active_width: u16,
    /// Unregistered VAs awaiting the kernel's proof clear. A
    /// registration/submit at one of these is refused until
    /// `note_proof_cleared` consumes the certificate.
    proof_pending: [Option<ProofInvalidation>; MAX_BUFFERS],
    /// Monotonic certificate id (saturating; uniqueness per unregister).
    proof_generation: u64,
    /// Newest proof-clear timestamp; proven events stamped at or
    /// before it are stale and cannot complete a flip.
    proof_clear_fence_ts: u64,
}

impl ScanoutPresenter {
    pub fn new(
        source_id: u32,
        head: u8,
        target_id: u32,
        num_buffers: usize,
        timing: FlipTiming,
        config: PresenterConfig,
    ) -> Result<Self, PresenterError> {
        let chain = FlipChain::new(head, num_buffers, timing)?;
        let session = ScanoutSession::new(target_id, timing.htotal, timing.vtotal, timing.vactive);
        Ok(Self {
            chain,
            session,
            source_id,
            config,
            boot_kicks: 0,
            gate_allowed: false,
            last_gate: None,
            active_width: timing.active_width as u16,
            proof_pending: [None; MAX_BUFFERS],
            proof_generation: 0,
            proof_clear_fence_ts: 0,
        })
    }

    /// Mirror of `present_gate::consult_kick`: evaluate the
    /// deny-by-default gate (requested slot derived from the kick
    /// counter), persist the new counter, cache the decision.
    /// `submit_present` consults this first; until a consult allows,
    /// the facade is in today's exact no-vblank state.
    pub fn consult_gate(&mut self) -> GateResult {
        let result = evaluate_gate(&GateInputs {
            opt_in_present: self.config.opt_in_present,
            boot_kicks: self.boot_kicks,
            prev_boot_abrupt: self.config.prev_boot_abrupt,
            ack_crash: self.config.ack_crash,
            requested_gate: (self.boot_kicks % 256) as u8,
        });
        self.boot_kicks = result.new_counter;
        self.gate_allowed = result.decision == GateDecision::Allow;
        self.last_gate = Some(result.decision);
        result
    }

    pub const fn gate_allowed(&self) -> bool {
        self.gate_allowed
    }

    pub const fn last_gate_decision(&self) -> Option<GateDecision> {
        self.last_gate
    }

    /// Update the persisted opt-in flag (takes effect at the next
    /// `consult_gate`; never opens the gate by itself).
    pub fn set_gate_opt_in(&mut self, opt_in: bool) {
        self.config.opt_in_present = opt_in;
    }

    fn denied_decision(&self) -> GateDecision {
        match self.last_gate {
            Some(d) => d,
            None => GateDecision::Deny(crate::hw_gate::DenyReason::NoOptIn),
        }
    }

    /// Register a buffer backing in both models. S2 pin: only
    /// `B8G8R8A8` registers until allocation-desc format decode lands,
    /// a live slot is `BufferInUse` (unregister first), and a
    /// quarantined identity (same VA/alloc or overlapping retired PA,
    /// proof not yet cleared) is refused. The chain enforces
    /// VA/alloc/phys-range uniqueness.
    pub fn register_buffer(
        &mut self,
        idx: usize,
        backing: ScanoutBacking,
    ) -> Result<(), PresenterError> {
        // R1: a live registration must be unregistered first, so the
        // S2 certificate path cannot be bypassed and residency cannot
        // be inherited by a replacement backing.
        if let Some(slot) = self.chain.slot(idx) {
            if slot.backing.is_some() || slot.on_screen || slot.in_flight_token.is_some() {
                return Err(FlipChainError::BufferInUse.into());
            }
        }
        if backing.format != PresentFormat::B8G8R8A8 {
            return Err(FlipChainError::UnsupportedFormat.into());
        }
        let mut i = 0;
        while i < MAX_BUFFERS {
            if let Some(Some(pending)) = self.proof_pending.get(i) {
                if pending.gpu_va == backing.gpu_va
                    || pending.alloc_id == backing.alloc_id
                    || ranges_overlap(
                        pending.pa,
                        pending.size_bytes,
                        backing.pa,
                        backing.size_bytes,
                    )
                {
                    return Err(FlipChainError::ProofPending.into());
                }
            }
            i += 1;
        }
        self.chain.register_buffer(idx, backing)?;
        Ok(())
    }

    /// Mirror residency into chain + session (session residency is
    /// the OR over buffers: the single-source session gate).
    pub fn note_buffer_resident(
        &mut self,
        idx: usize,
        resident: bool,
    ) -> Result<(), PresenterError> {
        self.chain.note_buffer_resident(idx, resident)?;
        self.mirror_session_residency()
    }

    fn mirror_session_residency(&mut self) -> Result<(), PresenterError> {
        let mut any = false;
        let mut i = 0;
        while i < self.chain.num_buffers() {
            if let Some(s) = self.chain.slot(i) {
                any = any || s.resident;
            }
            i += 1;
        }
        self.session.note_resident(self.source_id, any)?;
        Ok(())
    }

    /// S2 registration planning (pure): derive the chain backing
    /// record for a bound scanout allocation. `backing_va` is the
    /// GMMU-mapped aperture VA the kernel seat programs (nonzero,
    /// 1024-byte aligned like the ISO offset contract); `phys_base` is
    /// the FB physical base, validated to lie inside the allocation
    /// with the whole frame. `format` is pinned to `B8G8R8A8` until
    /// allocation-desc format decode lands. No residency is implied:
    /// `note_buffer_resident(true)` follows only after the GMMU map
    /// and ISO ctxdma are live (contract order in FLIP_CHAIN_MODEL).
    pub fn plan_registration_backing(
        alloc: &ScanoutAlloc,
        phys_base: u64,
        backing_va: u64,
        format: PresentFormat,
    ) -> Result<ScanoutBacking, PresenterError> {
        if format != PresentFormat::B8G8R8A8 {
            return Err(FlipChainError::UnsupportedFormat.into());
        }
        alloc.geometry.validate()?;
        if backing_va == 0 {
            return Err(FlipChainError::NullAddress.into());
        }
        if !backing_va.is_multiple_of(SCANOUT_OFFSET_ALIGN)
            || !phys_base.is_multiple_of(SCANOUT_OFFSET_ALIGN)
        {
            return Err(AllocError::InvalidAlignment.into());
        }
        let size_bytes = scanout_frame_bytes(alloc.geometry)?;
        let alloc_end = alloc
            .base
            .checked_add(alloc.size)
            .ok_or(AllocError::Overflow)?;
        let surface_end = phys_base
            .checked_add(size_bytes)
            .ok_or(AllocError::Overflow)?;
        if phys_base < alloc.base || surface_end > alloc_end {
            return Err(AllocError::OutOfRange.into());
        }
        Ok(ScanoutBacking {
            alloc_id: alloc.id as u64,
            gpu_va: backing_va,
            pa: phys_base,
            size_bytes,
            pitch_bytes: alloc.geometry.pitch_bytes,
            format,
        })
    }

    /// S2 teardown step (pure): drop residency, unregister, clear the
    /// session's latched address when it named this buffer, and
    /// quarantine the identity (VA/alloc + physical range) behind a
    /// [`ProofInvalidation`] certificate.
    /// The kernel must clear/publish its proof chain for the retired
    /// VA and then call [`Self::note_proof_cleared`]; until then a
    /// same-VA registration/submit is refused (`ProofPending`), so an
    /// unregister + reuse cannot alias a stale retrace (ABA).
    /// Refuses (chain `BufferInUse`) while a flip is in flight or the
    /// buffer is on screen — drains must settle tokens first.
    /// IRQL: PASSIVE..DISPATCH under `state_lock` (facade discipline).
    pub fn unregister_buffer(
        &mut self,
        idx: usize,
    ) -> Result<Option<ProofInvalidation>, PresenterError> {
        let slot = self.chain.slot(idx).ok_or(FlipChainError::BadBuffer)?;
        let backing = slot.backing;
        if backing.is_some() && self.proof_pending.iter().all(|p| p.is_some()) {
            return Err(FlipChainError::ProofPending.into());
        }
        self.chain.unregister_buffer(idx)?;
        self.mirror_session_residency()?;
        let backing = match backing {
            Some(b) => b,
            None => return Ok(None),
        };
        self.session
            .clear_latched_address(self.source_id, backing.gpu_va)?;
        self.proof_generation = self.proof_generation.saturating_add(1);
        let invalidation = ProofInvalidation {
            source_id: self.source_id,
            gpu_va: backing.gpu_va,
            alloc_id: backing.alloc_id,
            pa: backing.pa,
            size_bytes: backing.size_bytes,
            generation: self.proof_generation,
        };
        let mut i = 0;
        while i < MAX_BUFFERS {
            if let Some(slot) = self.proof_pending.get_mut(i) {
                if slot.is_none() {
                    *slot = Some(invalidation);
                    return Ok(Some(invalidation));
                }
            }
            i += 1;
        }
        Err(FlipChainError::ProofPending.into())
    }

    /// S2 proof-clear acknowledgement: the kernel cleared/published the
    /// proof chain for the retired registration at monotonic `ts_ns`.
    /// Consumes the exact source-scoped certificate (a stale/double
    /// clear is refused) and advances the stale-event fence: proven
    /// events stamped at or before `ts_ns` can never complete a flip
    /// afterwards. `ts_ns` is the clear event time, never 0 (A9), and
    /// must share the event clock (one monotonic domain).
    pub fn note_proof_cleared(
        &mut self,
        invalidation: ProofInvalidation,
        ts_ns: u64,
    ) -> Result<(), PresenterError> {
        if ts_ns == 0 {
            return Err(FlipChainError::InvalidTimestamp.into());
        }
        let mut i = 0;
        while i < MAX_BUFFERS {
            if let Some(slot) = self.proof_pending.get_mut(i) {
                if *slot == Some(invalidation) {
                    *slot = None;
                    self.proof_clear_fence_ts = self.proof_clear_fence_ts.max(ts_ns);
                    return Ok(());
                }
            }
            i += 1;
        }
        Err(FlipChainError::StaleProofInvalidation.into())
    }

    /// Newest proof-clear fence (`0` when no clear has landed).
    pub const fn proof_clear_fence_ts(&self) -> u64 {
        self.proof_clear_fence_ts
    }

    /// Number of unregister certificates still awaiting a proof clear.
    pub fn pending_proof_invalidations(&self) -> usize {
        self.proof_pending.iter().filter(|p| p.is_some()).count()
    }

    /// `DxgkDdiSetVidPnSourceAddress` bookkeeping: latch the primary
    /// address into the session iff a registered buffer with that
    /// address is currently resident.
    pub fn set_primary_address(
        &mut self,
        segment: u32,
        address: u64,
    ) -> Result<(), PresenterError> {
        let mut ok = false;
        let mut i = 0;
        while i < self.chain.num_buffers() {
            if let Some(s) = self.chain.slot(i) {
                if s.resident {
                    if let Some(b) = s.backing {
                        if b.gpu_va == address {
                            ok = true;
                        }
                    }
                }
            }
            i += 1;
        }
        if !ok {
            return Err(PresenterError::Session(ScanoutError::NotResident));
        }
        self.session.set_address(self.source_id, segment, address)?;
        Ok(())
    }

    /// Flip submit for `DxgkDdiPresentDisplayOnly` with flip semantics
    /// (and the Present flip path): gate first (denied stages nothing),
    /// then buffer resolution by address+pitch, then the chain submit.
    /// On success returns the programming payloads; the token still
    /// completes only at the hardware latch.
    pub fn submit_present(
        &mut self,
        address: u64,
        pitch_bytes: u32,
        format: PresentFormat,
    ) -> SubmitOutcome {
        if !self.gate_allowed {
            return SubmitOutcome::Denied(self.denied_decision());
        }
        // A retired VA stays quarantined until the kernel proof clear;
        // no submission may name it (stale-latch ABA guard).
        let mut pending = 0;
        while pending < MAX_BUFFERS {
            if let Some(Some(p)) = self.proof_pending.get(pending) {
                if p.gpu_va == address {
                    return SubmitOutcome::Rejected(FlipChainError::ProofPending);
                }
            }
            pending += 1;
        }
        // First-match resolution, matching the kernel's
        // `registered_buffer_at` discipline (uniqueness is enforced at
        // registration, so at most one slot can match).
        let mut saw_address = false;
        let mut resolved: Option<(usize, ScanoutBacking)> = None;
        let mut i = 0;
        while i < self.chain.num_buffers() {
            if let Some(s) = self.chain.slot(i) {
                if let Some(b) = s.backing {
                    if b.gpu_va == address {
                        saw_address = true;
                        if b.pitch_bytes == pitch_bytes {
                            resolved = Some((i, b));
                        }
                        break;
                    }
                }
            }
            i += 1;
        }
        let (buffer, backing) = match resolved {
            Some(v) => v,
            None => {
                return SubmitOutcome::Rejected(if saw_address {
                    FlipChainError::BadPitch
                } else {
                    FlipChainError::AddressMismatch
                });
            }
        };
        // The submitted format must be the registered one: metadata
        // divergence would program the wrong SET_PARAMS word.
        if format != backing.format {
            return SubmitOutcome::Rejected(FlipChainError::FormatMismatch);
        }
        // ISO precheck so a staged token never lacks payloads.
        let offset = match address.checked_sub(self.config.ctxdma_base) {
            Some(o) => o,
            None => return SubmitOutcome::Rejected(FlipChainError::AddressMismatch),
        };
        let iso = match program_iso_params(
            self.config.ctx_dma,
            offset,
            pitch_bytes,
            self.active_width,
            format,
        ) {
            Ok(v) => v,
            Err(e) => return SubmitOutcome::Rejected(FlipChainError::Iso(e)),
        };
        let submitted = match self.chain.submit_with_head(FlipSubmit {
            buffer,
            address,
            segment: 0,
            pitch_bytes,
            format,
            sync: SyncMode::VsyncLocked,
        }) {
            Ok(result) => result,
            Err(e) => return SubmitOutcome::Rejected(e),
        };
        SubmitOutcome::Programmed(ProgrammedFlip {
            token: submitted.token,
            became_head: submitted.became_head,
            buffer,
            address,
            pitch_bytes,
            format,
            iso,
        })
    }

    /// CP-3 ack: the caller/seat pushed the program for the current
    /// queued head. The facade owns no ack policy; it delegates to the
    /// chain. Head submits return `ProgrammedFlip.became_head`; non-head
    /// tokens are acked after the drain-batch `ProgramFlip` names them.
    pub fn note_program_accepted(&mut self, token: u64) -> Result<(), PresenterError> {
        Ok(self.chain.note_program_accepted(token)?)
    }

    /// CP-3 refusal: legal only in the program-pending window. Returns
    /// the `Complete{Cancelled}` (+ next-head `ProgramFlip`) batch for
    /// the seat to consume; no synthetic notify, never a flip.
    pub fn note_program_refused(
        &mut self,
        token: u64,
        ts_ns: u64,
    ) -> Result<FlipChainBatch, PresenterError> {
        Ok(self.chain.note_program_refused(token, ts_ns)?)
    }

    /// Proven-vblank entry (A4 residual fix): the ONLY public
    /// completion path besides `drain_latch`, and it requires an
    /// unforgeable [`ProvenVblankToken`] minted by
    /// [`accept_proven_vblank`]. There is no raw-event entry point:
    /// a caller-supplied `HardwareVblank` struct can no longer
    /// complete a flip through the facade. Gate-closed drops the
    /// event (today's exact no-vblank state, counters frozen).
    pub fn on_vblank(
        &mut self,
        token: &ProvenVblankToken,
    ) -> Result<FlipChainBatch, PresenterError> {
        self.on_hardware_vblank(HardwareVblank {
            ts_ns: token.ts_ns,
            vsync_boundary: token.vsync_boundary,
            proven_address: token.proven_address,
        })
    }

    /// Hardware vblank core, reached only from `on_vblank(token)` /
    /// `drain_latch` (both token-bound). Private: no raw path.
    fn on_hardware_vblank(&mut self, ev: HardwareVblank) -> Result<FlipChainBatch, PresenterError> {
        if !self.gate_allowed {
            return Ok(FlipChainBatch::empty());
        }
        // Stale-proof fence: an event stamped at or before the newest
        // proof clear predates the current registrations and can never
        // latch a new same-VA token (ABA guard).
        if self.proof_clear_fence_ts != 0 && ev.ts_ns <= self.proof_clear_fence_ts {
            return Err(FlipChainError::StaleProof.into());
        }
        let batch = self.chain.on_hardware_vblank(ev)?;
        // The caller/seat owns the program ack: a head submit acks
        // `ProgrammedFlip.became_head`; a non-head is acked after the
        // drain-batch `ProgramFlip` is consumed. No auto-ack here.
        // Mirror the latch into the session bookkeeping (best effort:
        // the chain is authoritative for tokens; a residency race
        // here must not fail the DPC notify path).
        let mut i = 0;
        while i < batch.len {
            if let Some(FlipChainOutcome::ProgramFlip {
                address, segment, ..
            }) = batch.get(i)
            {
                let _ = self.session.set_address(self.source_id, segment, address);
            }
            i += 1;
        }
        Ok(batch)
    }

    /// DPC drain: pop at most one proven latch and run it through
    /// `on_vblank` as the single `HardwareVblank` type. The proven
    /// address comes from the token stored in the latch by `claim`
    /// (never caller-supplied, A4).
    pub fn drain_latch(
        &mut self,
        latch: &AtomicVblankLatch,
    ) -> Result<Option<FlipChainBatch>, PresenterError> {
        match latch.drain_one() {
            Some(l) => {
                let ev = HardwareVblank {
                    ts_ns: l.ts_ns,
                    vsync_boundary: l.vsync_boundary,
                    proven_address: l.proven_address,
                };
                Ok(Some(self.on_hardware_vblank(ev)?))
            }
            None => Ok(None),
        }
    }

    /// `DxgkDdiGetScanLine` seam: raster estimate anchored on the last
    /// hardware event (`None` before the first).
    pub fn get_scanline(&self, now_ts_ns: u64) -> Option<(u32, bool)> {
        self.chain.estimated_scanline_ns(now_ts_ns)
    }

    /// `DxgkDdiQueryCurrentFence` seam: last emitted token.
    pub const fn current_fence(&self) -> u64 {
        self.chain.last_emitted_token()
    }

    /// Mode-change flush (A7): deterministic supersede completions
    /// at flush time stamped `ts_ns`; gate state untouched.
    pub fn flush_for_mode_change(
        &mut self,
        timing: FlipTiming,
        ts_ns: u64,
    ) -> Result<FlipChainBatch, PresenterError> {
        Ok(self.chain.flush_for_mode_change(timing, ts_ns)?)
    }

    /// Cancel a staged flip (completion at next hardware event).
    pub fn cancel_present(&mut self, token: u64) -> Result<(), PresenterError> {
        Ok(self.chain.cancel(token)?)
    }

    /// Supersede a staged flip (completion at next hardware event).
    pub fn supersede_present(&mut self, token: u64) -> Result<(), PresenterError> {
        Ok(self.chain.supersede(token)?)
    }

    /// TDR drain (`DxgkDdiResetFromTimeout`): staged tokens retire as
    /// cancellations at `ts`; the gate closes until re-consulted after
    /// `restart_after_tdr`.
    pub fn drain_for_tdr(&mut self, ts: u64) -> Result<FlipChainBatch, PresenterError> {
        let batch = self.chain.drain(ts, DrainReason::TdrReset)?;
        self.gate_allowed = false;
        Ok(batch)
    }

    /// Stop drain (`DxgkDdiStopDevice`).
    pub fn drain_for_stop(&mut self, ts: u64) -> Result<FlipChainBatch, PresenterError> {
        let batch = self.chain.drain(ts, DrainReason::Stop)?;
        self.gate_allowed = false;
        Ok(batch)
    }

    /// Dx-disable drain (device disable without stop): same terminal
    /// cancellation discipline as stop.
    pub fn dx_disable(&mut self, ts: u64) -> Result<FlipChainBatch, PresenterError> {
        self.drain_for_stop(ts)
    }

    /// Restart after TDR drain: chain reopens; the gate stays closed
    /// until the next `consult_gate` allows (deny-by-default across
    /// the reset boundary).
    pub fn restart_after_tdr(&mut self) -> Result<(), PresenterError> {
        self.chain.restart_after_tdr()?;
        self.gate_allowed = false;
        Ok(())
    }

    pub const fn chain(&self) -> &FlipChain {
        &self.chain
    }

    pub const fn session(&self) -> &ScanoutSession {
        &self.session
    }
}

#[cfg(test)]
#[path = "scanout_presenter/tests.rs"]
mod tests;
