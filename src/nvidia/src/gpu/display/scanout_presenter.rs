#![forbid(unsafe_code)]
//! `present_gate` integration seam: the pure `ScanoutPresenter` facade
//! the KMD calls from `DxgkDdiPresentDisplayOnly` (flip submits),
//! `DxgkDdiSetVidPnSourceAddress`, `DxgkDdiGetScanLine`, and
//! `DxgkDdiQueryCurrentFence`, plus the lock-free ISR->DPC latch.
//!
//! Lock-rule contract (KMD lead):
//! - The ISR path is `AtomicVblankLatch::set` ONLY: single-writer,
//!   lock-free, no allocation, no `state_lock`, safe at DIRQL.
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
//! `flip_chain_model::HardwareVblank` (G5-4's chain is
//! `vblank_notify_model`, consumed inside the flip chain).

use super::flip_chain_model::{
    DrainReason, FlipChain, FlipChainBatch, FlipChainError, FlipChainOutcome, FlipSubmit,
    FlipTiming, HardwareVblank, SyncMode,
};
use super::present_model::{program_iso_params, PresentFormat, ScanoutError, ScanoutSession};
use super::scanout_backing::ScanoutBacking;
use crate::hw_gate::{evaluate_gate, GateDecision, GateInputs, GateResult};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// One latched hardware vblank snapshot (ISR-written, DPC-drained).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LatchedVblank {
    pub generation: u64,
    pub ts_ns: u64,
    pub vsync_boundary: bool,
}

/// Latch accounting snapshot. Under concurrent ISR/DPC use the
/// counters are diagnostic; under sequential schedules they are exact:
/// `sets == drained + dropped_overwritten + (1 if pending else 0)`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LatchStats {
    pub sets: u64,
    pub drained: u64,
    pub dropped_overwritten: u64,
    pub torn_retries: u64,
}

/// Fixed-size single-writer/multi-reader latch between the display ISR
/// and the DPC. `set` is the ONLY ISR-safe call (no locks, no loops
/// over caller-provided data, bounded stores). `drain` is
/// single-consumer (the DPC): it revalidates the generation sequence
/// around the payload so a racing `set` yields a bounded retry or a
/// clean `None`, never a torn snapshot.
#[derive(Debug)]
pub struct AtomicVblankLatch {
    seq: AtomicU64,
    ts: AtomicU64,
    boundary: AtomicBool,
    drained_seq: AtomicU64,
    sets: AtomicU64,
    drained_count: AtomicU64,
    dropped: AtomicU64,
    torn_retries: AtomicU64,
}

/// Bounded drain revalidations before giving up for this DPC round.
const MAX_DRAIN_ATTEMPTS: usize = 8;

impl AtomicVblankLatch {
    pub const fn new() -> Self {
        Self {
            seq: AtomicU64::new(0),
            ts: AtomicU64::new(0),
            boundary: AtomicBool::new(false),
            drained_seq: AtomicU64::new(0),
            sets: AtomicU64::new(0),
            drained_count: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            torn_retries: AtomicU64::new(0),
        }
    }

    /// ISR entry (single writer): publish one hardware vblank.
    /// Returns the new generation. An undrained previous generation is
    /// counted as dropped-overwritten (the DPC will see only the
    /// latest latch — a vblank, never a torn mix).
    pub fn set(&self, ts_ns: u64, vsync_boundary: bool) -> u64 {
        let drained_before = self.drained_seq.load(Ordering::Relaxed);
        let prev_gen = self.seq.load(Ordering::Relaxed);
        self.ts.store(ts_ns, Ordering::Relaxed);
        self.boundary.store(vsync_boundary, Ordering::Relaxed);
        let generation = prev_gen.wrapping_add(1);
        self.seq.store(generation, Ordering::Release);
        self.sets.fetch_add(1, Ordering::Relaxed);
        if prev_gen != 0 && prev_gen > drained_before {
            self.dropped.fetch_add(1, Ordering::Relaxed);
        }
        generation
    }

    /// True when an undrained generation exists (hint only; `drain`
    /// is authoritative).
    pub fn pending(&self) -> bool {
        self.seq.load(Ordering::Acquire) != self.drained_seq.load(Ordering::Relaxed)
    }

    /// Consistent payload snapshot without consuming (generation-
    /// checked; `None` if a set raced the read).
    pub fn peek(&self) -> Option<LatchedVblank> {
        let g1 = self.seq.load(Ordering::Acquire);
        let drained = self.drained_seq.load(Ordering::Relaxed);
        if g1 == drained {
            return None;
        }
        let ts = self.ts.load(Ordering::Relaxed);
        let boundary = self.boundary.load(Ordering::Relaxed);
        if self.seq.load(Ordering::Acquire) != g1 {
            self.torn_retries.fetch_add(1, Ordering::Relaxed);
            return None;
        }
        Some(LatchedVblank {
            generation: g1,
            ts_ns: ts,
            vsync_boundary: boundary,
        })
    }

    /// DPC entry (single consumer): consume the latest latch exactly
    /// once. Bounded revalidation; `None` when empty or when the bound
    /// is exhausted by racing sets (retry next DPC round — the newest
    /// generation remains pending, never lost).
    pub fn drain(&self) -> Option<LatchedVblank> {
        let mut attempt = 0usize;
        while attempt < MAX_DRAIN_ATTEMPTS {
            attempt += 1;
            let g1 = self.seq.load(Ordering::Acquire);
            let drained = self.drained_seq.load(Ordering::Relaxed);
            if g1 == drained {
                return None;
            }
            let ts = self.ts.load(Ordering::Relaxed);
            let boundary = self.boundary.load(Ordering::Relaxed);
            if self.seq.load(Ordering::Acquire) != g1 {
                self.torn_retries.fetch_add(1, Ordering::Relaxed);
                continue;
            }
            self.drained_seq.store(g1, Ordering::Release);
            self.drained_count.fetch_add(1, Ordering::Relaxed);
            return Some(LatchedVblank {
                generation: g1,
                ts_ns: ts,
                vsync_boundary: boundary,
            });
        }
        None
    }

    pub fn stats(&self) -> LatchStats {
        LatchStats {
            sets: self.sets.load(Ordering::Relaxed),
            drained: self.drained_count.load(Ordering::Relaxed),
            dropped_overwritten: self.dropped.load(Ordering::Relaxed),
            torn_retries: self.torn_retries.load(Ordering::Relaxed),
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

    /// Register a buffer backing in both models.
    pub fn register_buffer(
        &mut self,
        idx: usize,
        backing: ScanoutBacking,
    ) -> Result<(), PresenterError> {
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
        // Resolve the buffer by address first, then pitch, so the
        // rejection names the actual mismatch.
        let mut addr_buffer: Option<usize> = None;
        let mut buffer: Option<usize> = None;
        let mut i = 0;
        while i < self.chain.num_buffers() {
            if let Some(s) = self.chain.slot(i) {
                if let Some(b) = s.backing {
                    if b.gpu_va == address {
                        addr_buffer = Some(i);
                        if b.pitch_bytes == pitch_bytes {
                            buffer = Some(i);
                        }
                    }
                }
            }
            i += 1;
        }
        let buffer = match buffer {
            Some(b) => b,
            None => {
                return SubmitOutcome::Rejected(if addr_buffer.is_some() {
                    FlipChainError::BadPitch
                } else {
                    FlipChainError::AddressMismatch
                });
            }
        };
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
        let token = match self.chain.submit(FlipSubmit {
            buffer,
            address,
            segment: 0,
            pitch_bytes,
            format,
            sync: SyncMode::VsyncLocked,
        }) {
            Ok(t) => t,
            Err(e) => return SubmitOutcome::Rejected(e),
        };
        SubmitOutcome::Programmed(ProgrammedFlip {
            token,
            buffer,
            address,
            pitch_bytes,
            format,
            iso,
        })
    }

    /// Hardware vblank entry (DPC, via `drain_latch` or directly):
    /// with the gate closed this is a no-op empty batch (today's exact
    /// no-vblank state — the event is dropped, counters frozen);
    /// otherwise the chain's batch is returned verbatim for the KMD to
    /// program (`ProgramFlip`) and notify (`Complete`/`NotifyVsync`).
    pub fn on_vblank(&mut self, ev: HardwareVblank) -> Result<FlipChainBatch, PresenterError> {
        if !self.gate_allowed {
            return Ok(FlipChainBatch::empty());
        }
        let batch = self.chain.on_hardware_vblank(ev)?;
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

    /// DPC drain: consume at most one ISR latch and run it through
    /// `on_vblank`. `None` when the latch is empty (or its bounded
    /// revalidation lost a race — retry next DPC round).
    pub fn drain_latch(
        &mut self,
        latch: &AtomicVblankLatch,
        proven_address: u64,
    ) -> Result<Option<FlipChainBatch>, PresenterError> {
        match latch.drain() {
            Some(l) => {
                let ev = HardwareVblank {
                    ts_ns: l.ts_ns,
                    vsync_boundary: l.vsync_boundary,
                    proven_address,
                };
                Ok(Some(self.on_vblank(ev)?))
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
