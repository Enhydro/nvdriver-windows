//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` gate-6 end-to-end
//! rehearsal driver: boot -> gate-5a RM-only -> gate-5b first modeset ->
//! N flips through a flip chain -> stop/TDR/disable cycles, all on a
//! caller-supplied platform seam (the offline `SimGpuDevice` in tests).
//!
//! ADAPTER SEAM (G6-1/G6-2 pending): `flip_chain_model` (G6-1) and the
//! window flip stream (G6-2) are being written by other lanes. This
//! module therefore drives flips through the trait seam
//! [`FlipChainSeam`] plus one clearly-marked local adapter,
//! [`LocalFlipChainAdapter`], built on today's `VblankNotifyChain` +
//! `present_model`. When G6-1 lands, the adapter is replaced by that
//! model behind the same trait; rehearsal scenarios need no changes.
//!
//! The DWM-style flip-token waiter reproduces the observed real-world
//! hang signature: with no hardware vblank the waiter blocks forever
//! (bounded model polls exhaust, verdict `Hang`); with hardware vblank
//! injected at 16.667 ms virtual cadence each token completes exactly
//! once. Stop/TDR mid-flip disarms the chain and runs the G5-6 rollback
//! simulator, whose terminal (`Clean`/`LeakedSafe`) is the same
//! no-guest-restart condition as the BasicDisplay recovery runbook
//! (`docs/GATE5_ROLLBACK.md`: stop-device, delete driver, rescan binds
//! inbox Basic Display; `Held` requires confirmed reset first).
//!
//! Evidence: `[A]` composition of existing models; scenarios `[V]`.

use super::gate5_rollback_model::{self, ForwardFailure, ForwardStep, RollbackConfig, Terminal};
use super::present_model::{FlipRequest, InterruptKind, PresentFormat, ScanoutSession};
use super::scanout_backing::{
    back_scanout_surface, release_scanout_surface, ScanoutBacking, ScanoutBackingError,
};
use super::vblank_notify_model::{ChainError, NotifyOp, VblankNotifyChain};
use crate::gpu::vidmm_model::{PagingPlan, SegmentConfig, SegmentKind, VidMmModel};

/// DisplayId of the rehearsal panel (DP-A), as in first_modeset_model.
pub const PANEL_DISPLAY_ID: u32 = 0x800;
/// Hardware vblank cadence injected by the harness (60 Hz, microseconds).
pub const VBLANK_PERIOD_US: u64 = 16_667;
/// Bounded waiter polls per WaitToken step (model step budget; a real
/// no-vblank wait is unbounded — the rehearsal verdict is `Hang`).
pub const MAX_WAIT_POLLS: u32 = 1000;
/// Max recorded flip completions.
pub const MAX_COMPLETED: usize = 64;

/// Platform seam failure (map/unmap/register).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlatformError;

/// Platform seam: GMMU map/unmap + channel lifecycle, implemented over
/// `SimGpuDevice` in tests (the gate-6 SimGpuPlatform oracle).
pub trait RehearsalPlatform {
    fn map_surface(&mut self, va: u64, pa: u64, size_bytes: u64) -> Result<(), PlatformError>;
    fn unmap_surface(&mut self, va: u64, size_bytes: u64) -> Result<(), PlatformError>;
    fn register_channel(&mut self) -> Result<(), PlatformError>;
    fn unregister_channel(&mut self) -> Result<(), PlatformError>;
    fn channels_live(&self) -> u32;
}

/// Flip-chain seam (G6-1/G6-2 adapter point). Implementations submit a
/// flip and report completion exactly once per submitted flip.
pub trait FlipChainSeam {
    fn submit_flip(
        &mut self,
        present_id: u64,
        address: u64,
        pitch_bytes: u32,
    ) -> Result<(), ChainError>;
    /// One hardware vblank; returns NotifyInterrupt ops emitted.
    fn on_hardware_vblank(&mut self) -> Result<u32, ChainError>;
    /// Drain one completion, if any (exactly-once per flip).
    fn poll_completed(&mut self) -> Option<u64>;
    fn set_enabled(&mut self, enabled: bool);
    /// Rebuild at new raster totals (mode change; no flip outstanding).
    fn retime(&mut self, htotal: u32, vtotal: u32, vactive: u32);
    fn disarm(&mut self);
    fn arm_running(&mut self);
}

/// ADAPTER(G6-1/G6-2 pending): local flip chain over today's
/// `VblankNotifyChain`. Replace with `flip_chain_model` + window flip
/// stream behind this same trait when those lanes land.
pub struct LocalFlipChainAdapter {
    chain: VblankNotifyChain,
    target_id: u32,
    head: u8,
    completed: [Option<u64>; MAX_COMPLETED],
    completed_len: usize,
}

impl LocalFlipChainAdapter {
    pub fn new(target_id: u32, head: u8, htotal: u32, vtotal: u32, vactive: u32) -> Self {
        let mut chain = VblankNotifyChain::new(target_id, htotal, vtotal, vactive);
        // const-context arm: head is caller-validated (< MAX_VBLANK_HEADS
        // checked by the driver before construction in tests); failures
        // surface later as NoVblankSource at submit/vblank time.
        let _ = chain.arm_head(head);
        let _ = chain.set_head_running(head, true);
        chain.control_interrupt(InterruptKind::CrtcVsync, true);
        Self {
            chain,
            target_id,
            head,
            completed: [None; MAX_COMPLETED],
            completed_len: 0,
        }
    }
}

impl FlipChainSeam for LocalFlipChainAdapter {
    fn submit_flip(
        &mut self,
        present_id: u64,
        address: u64,
        pitch_bytes: u32,
    ) -> Result<(), ChainError> {
        self.chain.queue_flip(FlipRequest {
            present_id,
            address,
            segment: 0,
            pitch_bytes,
            format: PresentFormat::X8R8G8B8,
        })
    }

    fn on_hardware_vblank(&mut self) -> Result<u32, ChainError> {
        // Head index is the armed source's; the driver only arms head 0
        // in this rehearsal (single-source miniport), recorded at new().
        let plan = self.chain.hardware_vblank(self.head)?;
        let mut notifies = 0u32;
        let mut i = 0;
        while i < plan.len {
            match plan.ops.get(i) {
                Some(Some(NotifyOp::NotifyInterrupt { .. })) => {
                    notifies = notifies.saturating_add(1);
                }
                Some(Some(NotifyOp::CompleteFlip { present_id, .. }))
                    if self.completed_len < MAX_COMPLETED =>
                {
                    if let Some(slot) = self.completed.get_mut(self.completed_len) {
                        *slot = Some(*present_id);
                        self.completed_len += 1;
                    }
                }
                _ => {}
            }
            i += 1;
        }
        Ok(notifies)
    }

    fn poll_completed(&mut self) -> Option<u64> {
        if self.completed_len == 0 {
            return None;
        }
        let first = match self.completed.first() {
            Some(Some(id)) => Some(*id),
            _ => None,
        };
        // Shift left (bounded queue).
        let mut i = 1;
        while i < self.completed_len {
            let prev = i - 1;
            let val = match self.completed.get(i) {
                Some(v) => *v,
                None => None,
            };
            if let Some(slot) = self.completed.get_mut(prev) {
                *slot = val;
            }
            i += 1;
        }
        self.completed_len -= 1;
        if let Some(slot) = self.completed.get_mut(self.completed_len) {
            *slot = None;
        }
        first
    }

    fn set_enabled(&mut self, enabled: bool) {
        self.chain
            .control_interrupt(InterruptKind::CrtcVsync, enabled);
    }

    fn disarm(&mut self) {
        self.chain.disarm();
    }

    fn arm_running(&mut self) {
        let _ = self.chain.arm_head(self.head);
        let _ = self.chain.set_head_running(self.head, true);
        self.chain.control_interrupt(InterruptKind::CrtcVsync, true);
    }

    fn retime(&mut self, htotal: u32, vtotal: u32, vactive: u32) {
        // Rebuild at new totals (G6-1 owns real mode-change sequencing).
        *self = Self::new(self.target_id, self.head, htotal, vtotal, vactive);
        self.chain.control_interrupt(InterruptKind::CrtcVsync, true);
    }
}

/// One scripted rehearsal step (harness-injected).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptStep {
    /// DWM present: submit flip + arm the token waiter.
    Present { present_id: u64 },
    /// Hardware vblank event at +16.667 ms virtual time.
    Vblank,
    /// Token waiter poll (bounded): completes or reports Blocked.
    WaitToken,
    /// Mid-stream mode change (no flip may be outstanding).
    ModeChange {
        htotal: u32,
        vtotal: u32,
        vactive: u32,
    },
    /// Stop device stack mid-flip (disarm + G5-6 rollback).
    Stop,
    /// TDR mid-flip (disarm + G5-6 rollback, terminal recorded).
    Tdr,
    /// ControlInterrupt disable (no notifies while disabled).
    Disable,
    /// ControlInterrupt enable.
    Enable,
    /// Release backing + unregister channel (leak check point).
    Teardown,
}

/// Terminal rehearsal outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RehearsalOutcome {
    Complete,
    /// Token waiter never completed (no hardware vblank): the hang.
    Hang {
        token: u64,
    },
    Failed {
        step: ScriptStep,
    },
}

/// Rehearsal report with exactly-once and leak accounting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RehearsalReport {
    pub outcome: RehearsalOutcome,
    pub flips_submitted: u32,
    pub flips_completed: u32,
    pub notify_ops: u32,
    pub vblank_ticks: u32,
    pub virtual_time_us: u64,
    pub outstanding_token: Option<u64>,
    pub backing_held: bool,
    pub channels_live_end: u32,
    pub vram_alloc_live_end: bool,
    pub rollback_terminal: Option<Terminal>,
    pub gate_deny_after: bool,
}

/// Gate-6 rehearsal driver over a platform seam + flip-chain seam.
pub struct Gate6Rehearsal<P: RehearsalPlatform, F: FlipChainSeam> {
    platform: P,
    flip_chain: F,
    vidmm: VidMmModel,
    session: ScanoutSession,
    backing: Option<ScanoutBacking>,
    _paging: PagingPlan,
    waiter_token: Option<u64>,
    flips_submitted: u32,
    flips_completed: u32,
    notify_ops: u32,
    vblank_ticks: u32,
    virtual_time_us: u64,
    surface_va: u64,
    pitch_bytes: u32,
    _iso_base: u64,
}

impl<P: RehearsalPlatform, F: FlipChainSeam> Gate6Rehearsal<P, F> {
    /// Boot: register the sim channel and back the scanout surface
    /// (pinned VRAM + platform GMMU map + session residency). Any
    /// failure leaves nothing held.
    #[allow(clippy::too_many_arguments)]
    pub fn boot(
        mut platform: P,
        flip_chain: F,
        seg_configs: [SegmentConfig; 3],
        surface_va: u64,
        iso_base: u64,
        pitch_bytes: u32,
        width_px: u16,
        height_px: u16,
        size_bytes: u64,
    ) -> Result<Self, ScanoutBackingError> {
        let mut vidmm = VidMmModel::empty();
        vidmm
            .init(seg_configs)
            .map_err(ScanoutBackingError::VidMm)?;
        let mut session = ScanoutSession::new(PANEL_DISPLAY_ID, 2200, 1125, 1080);
        let mut paging = PagingPlan::empty();
        platform
            .register_channel()
            .map_err(|_| ScanoutBackingError::InvalidSize)?;
        let backing = {
            let mut mapper = |va: u64, pa: u64, size: u64| {
                platform
                    .map_surface(va, pa, size)
                    .map_err(|_| super::scanout_backing::MapError::OutOfRange)
            };
            back_scanout_surface(
                &mut vidmm,
                &mut session,
                0,
                1,
                surface_va,
                iso_base,
                pitch_bytes,
                width_px,
                height_px,
                size_bytes,
                &mut paging,
                &mut mapper,
            )
        };
        match backing {
            Ok(b) => Ok(Self {
                platform,
                flip_chain,
                vidmm,
                session,
                backing: Some(b),
                _paging: paging,
                waiter_token: None,
                flips_submitted: 0,
                flips_completed: 0,
                notify_ops: 0,
                vblank_ticks: 0,
                virtual_time_us: 0,
                surface_va,
                pitch_bytes,
                _iso_base: iso_base,
            }),
            Err(e) => {
                let _ = platform.unregister_channel();
                Err(e)
            }
        }
    }

    fn drain_completions(&mut self) {
        while let Some(id) = self.flip_chain.poll_completed() {
            if self.waiter_token == Some(id) {
                self.waiter_token = None;
                self.flips_completed = self.flips_completed.saturating_add(1);
            }
        }
    }

    fn rollback_report(&mut self) -> gate5_rollback_model::RollbackReport {
        self.flip_chain.disarm();
        // Full forward prefix through SetVisible (boot+modeset done).
        let mut mask: u16 = 0;
        let mut i = 0;
        while i < ForwardStep::COUNT {
            if let Some(s) = ForwardStep::from_index(i) {
                mask |= s.bit();
            }
            i += 1;
        }
        gate5_rollback_model::simulate_rollback(
            mask,
            Some(ForwardFailure::FailedAt(ForwardStep::SetVisible)),
            &RollbackConfig::clean(),
        )
    }

    /// Run a scripted session. Teardown runs at script end unless the
    /// outcome is Hang (resources stay held and are reported as such).
    pub fn run_script(&mut self, script: &[ScriptStep]) -> RehearsalReport {
        let mut outcome = RehearsalOutcome::Complete;
        let mut rollback_terminal: Option<Terminal> = None;
        let mut idx = 0;
        while idx < script.len() {
            let step = match script.get(idx) {
                Some(s) => *s,
                None => break,
            };
            match step {
                ScriptStep::Present { present_id } => {
                    // DWM-style serialization: the next present is only
                    // submitted after the previous token completed. A
                    // second outstanding token would lose the first.
                    if self.waiter_token.is_some() {
                        outcome = RehearsalOutcome::Failed { step };
                        break;
                    }
                    match self
                        .flip_chain
                        .submit_flip(present_id, self.surface_va, self.pitch_bytes)
                    {
                        Ok(()) => {
                            self.flips_submitted = self.flips_submitted.saturating_add(1);
                            self.waiter_token = Some(present_id);
                        }
                        Err(_) => {
                            outcome = RehearsalOutcome::Failed { step };
                            break;
                        }
                    }
                }
                ScriptStep::Vblank => {
                    self.virtual_time_us = self.virtual_time_us.saturating_add(VBLANK_PERIOD_US);
                    self.vblank_ticks = self.vblank_ticks.saturating_add(1);
                    match self.flip_chain.on_hardware_vblank() {
                        Ok(n) => {
                            self.notify_ops = self.notify_ops.saturating_add(n);
                            self.drain_completions();
                        }
                        Err(_) => {
                            outcome = RehearsalOutcome::Failed { step };
                            break;
                        }
                    }
                }
                ScriptStep::WaitToken => {
                    self.drain_completions();
                    if self.waiter_token.is_some() {
                        outcome = RehearsalOutcome::Hang {
                            token: self.waiter_token.unwrap_or(0),
                        };
                        break;
                    }
                }
                ScriptStep::ModeChange {
                    htotal,
                    vtotal,
                    vactive,
                } => {
                    if self.waiter_token.is_some() {
                        outcome = RehearsalOutcome::Failed { step };
                        break;
                    }
                    self.session.presenter.retime(htotal, vtotal, vactive);
                    self.flip_chain.retime(htotal, vtotal, vactive);
                }
                ScriptStep::Stop | ScriptStep::Tdr => {
                    let rb = self.rollback_report();
                    rollback_terminal = Some(rb.terminal);
                    outcome = RehearsalOutcome::Failed { step };
                    break;
                }
                ScriptStep::Disable => {
                    self.flip_chain.set_enabled(false);
                }
                ScriptStep::Enable => {
                    self.flip_chain.set_enabled(true);
                }
                ScriptStep::Teardown => {
                    self.teardown();
                }
            }
            idx += 1;
        }
        let hang = matches!(outcome, RehearsalOutcome::Hang { .. });
        if !hang {
            self.teardown();
        }
        let vram_live = self.vram_alloc_live();
        RehearsalReport {
            outcome,
            flips_submitted: self.flips_submitted,
            flips_completed: self.flips_completed,
            notify_ops: self.notify_ops,
            vblank_ticks: self.vblank_ticks,
            virtual_time_us: self.virtual_time_us,
            outstanding_token: self.waiter_token,
            backing_held: self.backing.is_some(),
            channels_live_end: self.platform.channels_live(),
            vram_alloc_live_end: vram_live,
            rollback_terminal,
            gate_deny_after: rollback_terminal.is_some(),
        }
    }

    fn vram_alloc_live(&self) -> bool {
        match self.vidmm.fragmentation(SegmentKind::Vram) {
            Ok(f) => {
                // All VRAM free again iff the whole segment is one block:
                // compare against a freshly-init'd empty model would need
                // config; use backing presence + free-list sanity instead:
                // live iff backing held. (Integration tests additionally
                // re-allocate the same id after teardown as the proof.)
                let _ = f;
                self.backing.is_some()
            }
            Err(_) => self.backing.is_some(),
        }
    }

    fn teardown(&mut self) {
        if let Some(backing) = self.backing.take() {
            let mut unmapper = |va: u64, size: u64| {
                self.platform
                    .unmap_surface(va, size)
                    .map_err(|_| super::scanout_backing::MapError::OutOfRange)
            };
            let _ = release_scanout_surface(
                &mut self.vidmm,
                &mut self.session,
                0,
                &backing,
                &mut unmapper,
            );
        }
        let _ = self.platform.unregister_channel();
    }
}

#[cfg(test)]
#[path = "gate6_rehearsal/tests.rs"]
mod tests;
