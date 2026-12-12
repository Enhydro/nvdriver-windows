//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` gate-6 end-to-end
//! rehearsal driver: boot -> gate-5a RM-only -> gate-5b first modeset ->
//! N flips through the real `flip_chain_model` (G6-1) -> stop/TDR ->
//! disable cycles, all on a caller-supplied platform seam (the offline
//! `SimGpuDevice` in tests).
//!
//! G6-14 swap: the G6-7 local adapter is gone. Flips now drive the real
//! `flip_chain_model::FlipChain` (hardware-vblank-only completion,
//! FIFO exactly-once tokens, drain-as-cancel on stop/TDR), and a
//! `ProgramFlip` outcome is encoded with the real G6-2 window flip
//! stream (`evo_window::encode_window_flip_pre_blackwell`) inside
//! [`FlipChainAdapter`] behind the [`FlipChainSeam`] trait. Hardware
//! vblank events arrive either directly (harness-injected at
//! 16.667 ms virtual cadence) or through the ISR->DPC latch path:
//! `irq_demux_model::classify_head_timing` decodes the latched
//! DISPATCH+STAT snapshot into a head-carrying `DisplayHeadVblank`
//! event (G6-13 ScanoutPresenter/AtomicVblankLatch when it lands plugs
//! in at the same seam and produces the same event type).
//!
//! The DWM-style flip-token waiter reproduces the observed hang:
//! with no hardware vblank the waiter blocks forever (verdict `Hang`);
//! with vblank it unblocks within one frame. Stop/TDR mid-flip drains
//! staged tokens as cancellations via the chain and runs the G5-6
//! rollback simulator, whose `Clean`/`LeakedSafe` terminal is the
//! BasicDisplay runbook condition (`docs/GATE5_ROLLBACK.md`).
//!
//! Evidence: `[A]` composition of existing models; scenarios `[V]`.

use super::evo_window::{self, XrgbSurface};
use super::flip_chain_model::{
    DrainReason, FlipChain, FlipChainBatch, FlipChainError, FlipChainOutcome, FlipSubmit,
    FlipTiming, HardwareVblank, SyncMode,
};
use super::gate5_rollback_model::{self, ForwardFailure, ForwardStep, RollbackConfig, Terminal};
use super::present_model::{PresentFormat, ScanoutSession};
use super::scanout_backing::{
    back_scanout_surface, release_scanout_surface, ScanoutBacking, ScanoutBackingError,
};
use crate::gpu::irq_demux_model::{classify_head_timing, HeadTimingSnapshot, IrqWorkEvent};
use crate::gpu::vidmm_model::{PagingPlan, SegmentConfig, VidMmModel};

/// DisplayId of the rehearsal panel (DP-A), as in first_modeset_model.
pub const PANEL_DISPLAY_ID: u32 = 0x800;
/// Hardware vblank cadence injected by the harness (60 Hz, microseconds).
pub const VBLANK_PERIOD_US: u64 = 16_667;
/// Max recorded flip completions.
pub const MAX_COMPLETED: usize = 64;

/// Microseconds -> nanoseconds (saturating widening). The flip chain's
/// `HardwareVblank.ts_ns` is nanoseconds (R-G61 M3); the rehearsal
/// driver works in microseconds and converts only here, at the edge.
pub const fn us_to_ns(us: u64) -> u64 {
    us.saturating_mul(1000)
}
/// Window flip stream buffer (G6-2 encoder writes 20 dwords).
pub const WINDOW_FLIP_DWORDS: usize = 20;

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

/// Flip-chain seam. Implementations submit a flip and report completion
/// exactly once per submitted flip; completion requires a hardware
/// vblank event (never a software tick).
pub trait FlipChainSeam {
    fn register_buffer(
        &mut self,
        idx: usize,
        backing: ScanoutBacking,
    ) -> Result<(), FlipChainError>;
    fn note_resident(&mut self, idx: usize, resident: bool) -> Result<(), FlipChainError>;
    /// Stage a flip; returns the chain token (DWM token-thread id).
    fn submit_flip(
        &mut self,
        buffer: usize,
        address: u64,
        pitch_bytes: u32,
    ) -> Result<u64, FlipChainError>;
    /// One harness-injected hardware vblank; returns notify ops emitted.
    fn on_hardware_vblank(&mut self, ts_us: u64) -> Result<u32, FlipChainError>;
    /// One ISR->DPC latched vblank event (head provenance required).
    fn on_vblank_irq(&mut self, ts_us: u64, irq: IrqWorkEvent) -> Result<u32, FlipChainError>;
    /// Drain one completion, if any (exactly-once per flip).
    /// Returns (token, flipped): false for drain cancellations.
    fn poll_completed(&mut self) -> Option<(u64, bool)>;
    /// Harness source gate: while disabled, vblank events are withheld
    /// (no notify, no latch) — the token waiter stays blocked.
    fn set_enabled(&mut self, enabled: bool);
    /// Stop/TDR drain: staged tokens complete as cancellations.
    fn drain(&mut self, ts_us: u64, reason: DrainReason) -> Result<u32, FlipChainError>;
    /// Mode change at new raster totals (no flip outstanding).
    fn retime(&mut self, timing: FlipTiming) -> Result<(), FlipChainError>;
    fn invalid_events(&self) -> u64;
    /// `ts_ns` of the most recent completion (0 if none yet).
    fn last_completion_ts_ns(&self) -> u64;
    /// Restart a TDR-drained chain (refused after Stop: fresh chain only).
    fn restart_after_tdr(&mut self) -> Result<(), FlipChainError>;
    /// Replace with a fresh chain (D3 power-cycle D0 re-entry).
    fn reset_fresh(&mut self) -> Result<(), FlipChainError>;
    /// Dwords written by the last ProgramFlip window-stream encode.
    fn programmed_dwords(&self) -> usize;
}

/// Real G6-1 flip chain + G6-2 window flip stream behind the seam.
/// `ProgramFlip` outcomes are encoded with
/// `encode_window_flip_pre_blackwell`; the surface address passed is
/// the programmed address relative to ISO base 0 (single-surface
/// rehearsal), documented here because the seam carries no ISO base.
pub struct FlipChainAdapter {
    chain: FlipChain,
    head: u8,
    iso_ctx_dma: u32,
    timing: FlipTiming,
    enabled: bool,
    expected_address: u64,
    local_invalid: u64,
    completed: [Option<(u64, bool)>; MAX_COMPLETED],
    completed_len: usize,
    last_program_dwords: usize,
    last_completion_ts_ns: u64,
    /// Latest virtual-clock ts handed to the chain (monotonic ns);
    /// the deterministic flush stamps its completions with it (A7).
    last_ts_ns: u64,
}

impl FlipChainAdapter {
    pub fn new(
        head: u8,
        num_buffers: usize,
        timing: FlipTiming,
        iso_ctx_dma: u32,
    ) -> Result<Self, FlipChainError> {
        Ok(Self {
            chain: FlipChain::new(head, num_buffers, timing)?,
            head,
            iso_ctx_dma,
            timing,
            enabled: true,
            expected_address: 0,
            local_invalid: 0,
            completed: [None; MAX_COMPLETED],
            completed_len: 0,
            last_program_dwords: 0,
            last_completion_ts_ns: 0,
            last_ts_ns: 0,
        })
    }

    fn process_batch(&mut self, batch: &FlipChainBatch) -> u32 {
        let mut notifies = 0u32;
        let mut i = 0;
        while i < batch.len {
            match batch.get(i) {
                Some(FlipChainOutcome::NotifyVsync { .. }) => {
                    notifies = notifies.saturating_add(1);
                }
                Some(FlipChainOutcome::Complete(c)) => {
                    self.last_completion_ts_ns = c.ts_ns;
                    if self.completed_len < MAX_COMPLETED {
                        if let Some(slot) = self.completed.get_mut(self.completed_len) {
                            *slot = Some((
                                c.token,
                                c.kind == super::flip_chain_model::CompletionKind::Flipped,
                            ));
                            self.completed_len += 1;
                        }
                    }
                }
                Some(FlipChainOutcome::ProgramFlip {
                    address,
                    pitch_bytes,
                    ..
                }) => {
                    self.encode_program(pitch_bytes, address);
                }
                None => {}
            }
            i += 1;
        }
        notifies
    }
}

impl FlipChainAdapter {
    /// G6-2 real window flip stream encode (a program-ahead push).
    fn encode_program(&mut self, pitch_bytes: u32, address: u64) {
        let surface = XrgbSurface {
            width: u16::try_from(self.timing.active_width).unwrap_or(0),
            height: u16::try_from(self.timing.active_height).unwrap_or(0),
            crop_width: u16::try_from(self.timing.active_width).unwrap_or(0),
            crop_height: u16::try_from(self.timing.active_height).unwrap_or(0),
            output_width: u16::try_from(self.timing.active_width).unwrap_or(0),
            output_height: u16::try_from(self.timing.active_height).unwrap_or(0),
            pitch_bytes,
            control: 0,
            update_flags: evo_window::release_elv(false),
        };
        let mut words = [0u32; WINDOW_FLIP_DWORDS];
        self.last_program_dwords = evo_window::encode_window_flip_pre_blackwell(
            &mut words,
            &surface,
            self.iso_ctx_dma,
            address,
        )
        .unwrap_or(0);
    }

    /// Model the C4 seat: ack every next-head ProgramFlip after the
    /// batch is produced (the adapter treats the push as successful).
    fn ack_programmed(&mut self, batch: &FlipChainBatch) {
        let mut i = 0;
        while i < batch.len {
            if let Some(FlipChainOutcome::ProgramFlip { token, .. }) = batch.get(i) {
                let _ = self.chain.note_program_accepted(token);
            }
            i += 1;
        }
    }
}

impl FlipChainSeam for FlipChainAdapter {
    fn register_buffer(
        &mut self,
        idx: usize,
        backing: ScanoutBacking,
    ) -> Result<(), FlipChainError> {
        self.chain.register_buffer(idx, backing)
    }

    fn note_resident(&mut self, idx: usize, resident: bool) -> Result<(), FlipChainError> {
        self.chain.note_buffer_resident(idx, resident)
    }

    fn submit_flip(
        &mut self,
        buffer: usize,
        address: u64,
        pitch_bytes: u32,
    ) -> Result<u64, FlipChainError> {
        self.expected_address = address;
        let result = self.chain.submit_with_head(FlipSubmit {
            buffer,
            address,
            segment: 0,
            pitch_bytes,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        })?;
        if result.became_head {
            self.chain.note_program_accepted(result.token)?;
            self.encode_program(pitch_bytes, address);
        }
        Ok(result.token)
    }

    fn on_hardware_vblank(&mut self, ts_us: u64) -> Result<u32, FlipChainError> {
        if !self.enabled {
            return Ok(0);
        }
        self.last_ts_ns = self.last_ts_ns.max(us_to_ns(ts_us));
        let batch = self.chain.on_hardware_vblank(HardwareVblank {
            ts_ns: us_to_ns(ts_us),
            vsync_boundary: true,
            proven_address: self.expected_address,
        })?;
        self.ack_programmed(&batch);
        Ok(self.process_batch(&batch))
    }

    fn on_vblank_irq(&mut self, ts_us: u64, irq: IrqWorkEvent) -> Result<u32, FlipChainError> {
        if !self.enabled {
            return Ok(0);
        }
        if irq.to_vblank_head() != Some(self.head) {
            self.local_invalid = self.local_invalid.saturating_add(1);
            return Err(FlipChainError::NotHardwareVblank);
        }
        self.last_ts_ns = self.last_ts_ns.max(us_to_ns(ts_us));
        let batch = self.chain.on_hardware_vblank(HardwareVblank {
            ts_ns: us_to_ns(ts_us),
            vsync_boundary: true,
            proven_address: self.expected_address,
        })?;
        self.ack_programmed(&batch);
        Ok(self.process_batch(&batch))
    }

    fn poll_completed(&mut self) -> Option<(u64, bool)> {
        if self.completed_len == 0 {
            return None;
        }
        let first = match self.completed.first() {
            Some(Some(v)) => Some(*v),
            _ => None,
        };
        let mut i = 1;
        while i < self.completed_len {
            let val = match self.completed.get(i) {
                Some(v) => *v,
                None => None,
            };
            if let Some(slot) = self.completed.get_mut(i - 1) {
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
        self.enabled = enabled;
    }

    fn drain(&mut self, ts_us: u64, reason: DrainReason) -> Result<u32, FlipChainError> {
        let batch = self.chain.drain(us_to_ns(ts_us), reason)?;
        Ok(self.process_batch(&batch))
    }

    fn retime(&mut self, timing: FlipTiming) -> Result<(), FlipChainError> {
        self.timing = timing;
        // A7: flush completes deterministically at the adapter's
        // virtual clock; retirements flow through process_batch so
        // poll_completed still returns them exactly once.
        let batch = self.chain.flush_for_mode_change(timing, self.last_ts_ns)?;
        let _ = self.process_batch(&batch);
        self.chain.confirm_mode_change()
    }

    fn invalid_events(&self) -> u64 {
        self.chain
            .counters()
            .invalid_events
            .saturating_add(self.local_invalid)
    }

    fn last_completion_ts_ns(&self) -> u64 {
        self.last_completion_ts_ns
    }

    fn restart_after_tdr(&mut self) -> Result<(), FlipChainError> {
        self.chain.restart_after_tdr()
    }

    fn reset_fresh(&mut self) -> Result<(), FlipChainError> {
        self.chain = FlipChain::new(self.head, 2, self.timing)?;
        self.completed = [None; MAX_COMPLETED];
        self.completed_len = 0;
        self.expected_address = 0;
        self.last_completion_ts_ns = 0;
        self.last_ts_ns = 0;
        Ok(())
    }

    fn programmed_dwords(&self) -> usize {
        self.last_program_dwords
    }
}

/// One scripted rehearsal step (harness-injected).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptStep {
    /// DWM present: submit flip + arm the token waiter (DWM token id).
    Present { token: u64 },
    /// Hardware vblank event at +16.667 ms virtual time.
    Vblank,
    /// Hardware vblank via the ISR->DPC latch for `head`
    /// (`classify_head_timing` decode; stale snapshots rejected).
    VblankFromIsr { head: u8 },
    /// Token waiter poll: completes or reports Blocked (Hang verdict
    /// only when the script ends still blocked).
    WaitToken,
    /// Pending cursor update (applied at next vblank; dropped on TDR).
    CursorMove { x: u32, y: u32 },
    /// Mid-stream mode change (no flip may be outstanding).
    ModeChange { timing: FlipTiming },
    /// Stop device stack (drain as cancel + G5-6 rollback).
    Stop,
    /// TDR mid-flip (drain as cancel + G5-6 rollback recorded).
    Tdr,
    /// Disable the vblank source (events withheld downstream).
    Disable,
    /// Re-enable the vblank source.
    Enable,
    /// Restart a TDR-drained chain (refused after Stop).
    RestartAfterTdr,
    /// D3 power cycle: drain(Stop) + release, fresh chain, re-boot at D0.
    PowerCycleD3,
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
    pub cursor_applied: u32,
    pub cursor_dropped: u32,
    pub invalid_events: u64,
    pub programmed_dwords: usize,
}

/// Gate-6 rehearsal driver over a platform seam + flip-chain seam.
pub struct Gate6Rehearsal<P: RehearsalPlatform, F: FlipChainSeam> {
    platform: P,
    flip_chain: F,
    vidmm: VidMmModel,
    session: ScanoutSession,
    backings: [Option<ScanoutBacking>; 2],
    waiter_token: Option<u64>,
    next_buffer: usize,
    flips_submitted: u32,
    flips_completed: u32,
    notify_ops: u32,
    vblank_ticks: u32,
    virtual_time_us: u64,
    surface_va: u64,
    iso_base: u64,
    pitch_bytes: u32,
    width_px: u16,
    height_px: u16,
    size_bytes: u64,
    cursor_pending: bool,
    cursor_applied: u32,
    cursor_dropped: u32,
}

/// Allocate+mapped one scanout backing for the rehearsal (X8R8G8B8,
/// matching the adapter's submit format). Each chain slot gets its own
/// distinct backing so the S2 registration alias rule holds.
#[allow(clippy::too_many_arguments)]
fn allocate_backing<P: RehearsalPlatform>(
    vidmm: &mut VidMmModel,
    session: &mut ScanoutSession,
    platform: &mut P,
    alloc_id: u64,
    gpu_va: u64,
    iso_base: u64,
    pitch_bytes: u32,
    width_px: u16,
    height_px: u16,
    size_bytes: u64,
) -> Result<ScanoutBacking, ScanoutBackingError> {
    let mut paging = PagingPlan::empty();
    let mut mapper = |va: u64, pa: u64, size: u64| {
        platform
            .map_surface(va, pa, size)
            .map_err(|_| super::scanout_backing::MapError::OutOfRange)
    };
    back_scanout_surface(
        vidmm,
        session,
        0,
        alloc_id,
        gpu_va,
        iso_base,
        pitch_bytes,
        width_px,
        height_px,
        size_bytes,
        PresentFormat::X8R8G8B8,
        &mut paging,
        &mut mapper,
    )
}

impl<P: RehearsalPlatform, F: FlipChainSeam> Gate6Rehearsal<P, F> {
    /// Boot: register the sim channel and back two distinct scanout
    /// surfaces (pinned VRAM + platform GMMU map + session residency),
    /// then register one backing per flip-chain slot (the rehearsal
    /// alternates slots so the on-screen slot can retire; distinct
    /// backings satisfy the S2 registration alias rule). Any failure
    /// leaves nothing held.
    #[allow(clippy::too_many_arguments)]
    pub fn boot(
        mut platform: P,
        mut flip_chain: F,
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
        platform
            .register_channel()
            .map_err(|_| ScanoutBackingError::InvalidSize)?;
        let first = allocate_backing(
            &mut vidmm,
            &mut session,
            &mut platform,
            1,
            surface_va,
            iso_base,
            pitch_bytes,
            width_px,
            height_px,
            size_bytes,
        );
        let b0 = match first {
            Ok(b) => b,
            Err(e) => {
                let _ = platform.unregister_channel();
                return Err(e);
            }
        };
        let second = allocate_backing(
            &mut vidmm,
            &mut session,
            &mut platform,
            2,
            surface_va + size_bytes,
            iso_base,
            pitch_bytes,
            width_px,
            height_px,
            size_bytes,
        );
        let b1 = match second {
            Ok(b) => b,
            Err(e) => {
                let mut unmapper = |va: u64, size: u64| {
                    platform
                        .unmap_surface(va, size)
                        .map_err(|_| super::scanout_backing::MapError::OutOfRange)
                };
                let _ = release_scanout_surface(&mut vidmm, &mut session, 0, &b0, &mut unmapper);
                let _ = platform.unregister_channel();
                return Err(e);
            }
        };
        let reg = flip_chain
            .register_buffer(0, b0)
            .and_then(|()| flip_chain.register_buffer(1, b1))
            .and_then(|()| flip_chain.note_resident(0, true))
            .and_then(|()| flip_chain.note_resident(1, true));
        match reg {
            Ok(()) => Ok(Self {
                platform,
                flip_chain,
                vidmm,
                session,
                backings: [Some(b0), Some(b1)],
                waiter_token: None,
                next_buffer: 0,
                flips_submitted: 0,
                flips_completed: 0,
                notify_ops: 0,
                vblank_ticks: 0,
                virtual_time_us: 0,
                surface_va,
                iso_base,
                pitch_bytes,
                width_px,
                height_px,
                size_bytes,
                cursor_pending: false,
                cursor_applied: 0,
                cursor_dropped: 0,
            }),
            Err(_) => {
                let mut unmapper = |va: u64, size: u64| {
                    platform
                        .unmap_surface(va, size)
                        .map_err(|_| super::scanout_backing::MapError::OutOfRange)
                };
                let _ = release_scanout_surface(&mut vidmm, &mut session, 0, &b0, &mut unmapper);
                let _ = release_scanout_surface(&mut vidmm, &mut session, 0, &b1, &mut unmapper);
                let _ = platform.unregister_channel();
                Err(ScanoutBackingError::InvalidSize)
            }
        }
    }

    fn drain_completions(&mut self) {
        while let Some((id, flipped)) = self.flip_chain.poll_completed() {
            if self.waiter_token == Some(id) {
                self.waiter_token = None;
                if flipped {
                    self.flips_completed = self.flips_completed.saturating_add(1);
                }
            }
        }
    }

    fn rollback_report(&mut self) -> gate5_rollback_model::RollbackReport {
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

    fn apply_cursor_if_pending(&mut self) {
        if self.cursor_pending {
            self.cursor_pending = false;
            self.cursor_applied = self.cursor_applied.saturating_add(1);
        }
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
                ScriptStep::Present { .. } => {
                    // DWM-style serialization: next present only after
                    // the previous token completed.
                    if self.waiter_token.is_some() {
                        outcome = RehearsalOutcome::Failed { step };
                        break;
                    }
                    let buffer = self.next_buffer;
                    let address = self.surface_va + buffer as u64 * self.size_bytes;
                    match self
                        .flip_chain
                        .submit_flip(buffer, address, self.pitch_bytes)
                    {
                        Ok(token) => {
                            self.next_buffer = 1 - buffer;
                            self.flips_submitted = self.flips_submitted.saturating_add(1);
                            self.waiter_token = Some(token);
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
                    match self.flip_chain.on_hardware_vblank(self.virtual_time_us) {
                        Ok(n) => {
                            self.notify_ops = self.notify_ops.saturating_add(n);
                            self.drain_completions();
                            self.apply_cursor_if_pending();
                        }
                        Err(_) => {
                            outcome = RehearsalOutcome::Failed { step };
                            break;
                        }
                    }
                }
                ScriptStep::VblankFromIsr { head } => {
                    self.virtual_time_us = self.virtual_time_us.saturating_add(VBLANK_PERIOD_US);
                    self.vblank_ticks = self.vblank_ticks.saturating_add(1);
                    // ISR latch: DISPATCH+LAST_DATA snapshot for `head`,
                    // decoded by irq_demux (G6-13 seam produces the
                    // same DisplayHeadVblank event when it lands).
                    let mut snapshot = HeadTimingSnapshot::empty();
                    snapshot.dispatch = 1u32 << u32::from(head.min(31));
                    if let Some(word) = snapshot.stat.get_mut(usize::from(head)) {
                        *word = 1 << crate::gpu::irq_demux_model::PDISP_LAST_DATA_BIT;
                    }
                    let (_claim, events, count) = classify_head_timing(&snapshot, false);
                    let event = match events.first() {
                        Some(Some(ev)) if count > 0 => Some(*ev),
                        _ => None,
                    };
                    if let Some(ev) = event {
                        if let Ok(n) = self.flip_chain.on_vblank_irq(self.virtual_time_us, ev) {
                            self.notify_ops = self.notify_ops.saturating_add(n);
                            self.drain_completions();
                            self.apply_cursor_if_pending();
                        }
                        // Rejected latch (stale/wrong head): no completion,
                        // no panic — recorded via invalid_events.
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
                ScriptStep::CursorMove { .. } => {
                    self.cursor_pending = true;
                }
                ScriptStep::ModeChange { timing } => {
                    if self.waiter_token.is_some() {
                        outcome = RehearsalOutcome::Failed { step };
                        break;
                    }
                    self.session
                        .presenter
                        .retime(timing.htotal, timing.vtotal, timing.vactive);
                    if self.flip_chain.retime(timing).is_err() {
                        outcome = RehearsalOutcome::Failed { step };
                        break;
                    }
                }
                ScriptStep::Stop | ScriptStep::Tdr => {
                    let reason = if step == ScriptStep::Tdr {
                        DrainReason::TdrReset
                    } else {
                        DrainReason::Stop
                    };
                    let _ = self.flip_chain.drain(self.virtual_time_us, reason);
                    self.drain_completions();
                    if self.waiter_token.is_some() {
                        // Drained as cancelled: token retired exactly
                        // once by the drain; clear the waiter.
                        self.waiter_token = None;
                    }
                    if self.cursor_pending {
                        self.cursor_pending = false;
                        self.cursor_dropped = self.cursor_dropped.saturating_add(1);
                    }
                    let rb = self.rollback_report();
                    rollback_terminal = Some(rb.terminal);
                    if matches!(outcome, RehearsalOutcome::Complete) {
                        outcome = RehearsalOutcome::Failed { step };
                    }
                    // Continue: subsequent steps observe the terminal
                    // drain state (submit/vblank/restart all refuse).
                }
                ScriptStep::RestartAfterTdr => {
                    if self.flip_chain.restart_after_tdr().is_err()
                        && matches!(outcome, RehearsalOutcome::Complete)
                    {
                        outcome = RehearsalOutcome::Failed { step };
                    }
                }
                ScriptStep::PowerCycleD3 => {
                    // D3: drain(Stop) everything, release the backing,
                    // then a FRESH chain + re-boot at D0 (Stop is
                    // terminal for the old chain instance).
                    let _ = self
                        .flip_chain
                        .drain(self.virtual_time_us, DrainReason::Stop);
                    self.drain_completions();
                    if self.waiter_token.is_some() {
                        self.waiter_token = None;
                    }
                    if self.cursor_pending {
                        self.cursor_pending = false;
                        self.cursor_dropped = self.cursor_dropped.saturating_add(1);
                    }
                    self.teardown();
                    let fresh = self.flip_chain.reset_fresh().is_ok();
                    let reborn = fresh && self.reboot().is_ok();
                    if !reborn && matches!(outcome, RehearsalOutcome::Complete) {
                        outcome = RehearsalOutcome::Failed { step };
                    }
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
        let held = self.backings.iter().any(|b| b.is_some());
        RehearsalReport {
            outcome,
            flips_submitted: self.flips_submitted,
            flips_completed: self.flips_completed,
            notify_ops: self.notify_ops,
            vblank_ticks: self.vblank_ticks,
            virtual_time_us: self.virtual_time_us,
            outstanding_token: self.waiter_token,
            backing_held: held,
            channels_live_end: self.platform.channels_live(),
            vram_alloc_live_end: held,
            rollback_terminal,
            gate_deny_after: rollback_terminal.is_some(),
            cursor_applied: self.cursor_applied,
            cursor_dropped: self.cursor_dropped,
            invalid_events: self.flip_chain.invalid_events(),
            programmed_dwords: self.flip_chain.programmed_dwords(),
        }
    }

    /// Re-establish channel + backings after teardown (D3 -> D0).
    fn reboot(&mut self) -> Result<(), ScanoutBackingError> {
        self.platform
            .register_channel()
            .map_err(|_| ScanoutBackingError::InvalidSize)?;
        let first = allocate_backing(
            &mut self.vidmm,
            &mut self.session,
            &mut self.platform,
            1,
            self.surface_va,
            self.iso_base,
            self.pitch_bytes,
            self.width_px,
            self.height_px,
            self.size_bytes,
        );
        let b0 = match first {
            Ok(b) => b,
            Err(e) => {
                let _ = self.platform.unregister_channel();
                return Err(e);
            }
        };
        let second = allocate_backing(
            &mut self.vidmm,
            &mut self.session,
            &mut self.platform,
            2,
            self.surface_va + self.size_bytes,
            self.iso_base,
            self.pitch_bytes,
            self.width_px,
            self.height_px,
            self.size_bytes,
        );
        let b1 = match second {
            Ok(b) => b,
            Err(e) => {
                let mut unmapper = |va: u64, size: u64| {
                    self.platform
                        .unmap_surface(va, size)
                        .map_err(|_| super::scanout_backing::MapError::OutOfRange)
                };
                let _ = release_scanout_surface(
                    &mut self.vidmm,
                    &mut self.session,
                    0,
                    &b0,
                    &mut unmapper,
                );
                let _ = self.platform.unregister_channel();
                return Err(e);
            }
        };
        let reg = self
            .flip_chain
            .register_buffer(0, b0)
            .and_then(|()| self.flip_chain.register_buffer(1, b1))
            .and_then(|()| self.flip_chain.note_resident(0, true))
            .and_then(|()| self.flip_chain.note_resident(1, true));
        match reg {
            Ok(()) => {
                self.backings = [Some(b0), Some(b1)];
                self.next_buffer = 0;
                Ok(())
            }
            Err(_) => {
                let mut unmapper = |va: u64, size: u64| {
                    self.platform
                        .unmap_surface(va, size)
                        .map_err(|_| super::scanout_backing::MapError::OutOfRange)
                };
                let _ = release_scanout_surface(
                    &mut self.vidmm,
                    &mut self.session,
                    0,
                    &b0,
                    &mut unmapper,
                );
                let _ = release_scanout_surface(
                    &mut self.vidmm,
                    &mut self.session,
                    0,
                    &b1,
                    &mut unmapper,
                );
                Err(ScanoutBackingError::InvalidSize)
            }
        }
    }

    fn teardown(&mut self) {
        let mut i = 0;
        while i < 2 {
            let Some(slot) = self.backings.get_mut(i) else {
                break;
            };
            if let Some(backing) = slot.take() {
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
            i += 1;
        }
        let _ = self.platform.unregister_channel();
    }
}

#[cfg(test)]
#[path = "gate6_rehearsal/tests.rs"]
mod tests;
