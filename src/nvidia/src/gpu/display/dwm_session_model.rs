//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` deterministic simulation
//! of a dxgkrnl/DWM session against a miniport with no real scanout yet.
//!
//! The session loop simulated here is the public WDDM contract:
//! AddDevice/StartDevice -> QueryAdapterInfo -> CommitVidPn ->
//! SetVidPnSourceVisibility, then per frame: CreateAllocation /
//! OpenAllocation -> SubmitCommand (DMA buffer) -> Present ->
//! SetVidPnSourceAddress -> wait for a completion notification.
//! Each wait carries the timeout/TDR rule public Microsoft Learn docs
//! state for it: VidSch DMA-completion waits are bounded by the TDR
//! delay (2 s by default, `TdrDelay` registry value), while DWM waits
//! on vblank / present progress and on fence-visibility progress have
//! no GPU watchdog of their own — with no DMA work outstanding there is
//! nothing for TDR to fire on, so a missing notification there is a
//! silent, unbounded hang (the presenting app's synchronous composition
//! wait never returns; input/mouse paths are unaffected).
//!
//! The notification truth table is read from the real kernel miniport
//! in this repo (clean-room: only this repo's own kernel-wddm sources):
//! - `DMA_COMPLETED` (1) raised synchronously from SubmitCommand:
//!   `kernel-wddm/src/dxgk.rs:5225` (`notify_dma_completed_sync`).
//! - `CRTC_VSYNC` (3) raised by a 60 Hz software timer with a hardcoded
//!   target id and physical address, started only from
//!   ControlInterrupt2: `kernel-wddm/src/dxgk.rs:2800` (timer started at `:2835`),
//!   `kernel-wddm/src/dxgk/kmdod/vsync.rs:27` (TARGET_ID 0x100),
//!   `kernel-wddm/src/dxgk/kmdod/vsync.rs:52`, `:54` (0x1000).
//!   ControlInterrupt3 starts no timer: `kernel-wddm/src/dxgk.rs:2845`.
//! - `MONITORED_FENCE_SIGNALED` (11) never raised as an interrupt; the
//!   SignalMonitoredFence handler only writes the CPU-visible fence:
//!   `kernel-wddm/src/dxgk.rs:4656`.
//! - ISR always returns 0 (not handled): `kernel-wddm/src/dxgk.rs:5943`.
//! - QueryCurrentFence always returns 0: `kernel-wddm/src/dxgk.rs:6210`.
//! - SetVidPnSourceVisibility: `kernel-wddm/src/dxgk.rs:2688`; the
//!   present-gate model mirror rejects visible-without-address per the
//!   blink rule: `kernel-wddm/src/dxgk/kmdod/present_gate.rs:145`.
//!
//! Composition: `present_model` (flip queue + vblank latch),
//! `irq_demux_model::classify` (notification -> DPC work events),
//! `hw_queue_model::MonitoredFenceState` (hw-queue fence timeline),
//! `power_lifecycle_model` (D0 submission admission), and
//! `submit_model::lookup_ampere_node` (node validity at submit).
//! Evidence: `[A]` static analysis of the cited kernel lines plus
//! public timeout rules; guest-capture inputs `[O]`-shaped fixtures
//! encoded as `guest_evidence()`; tests `[V]` offline.

use super::present_model::{FlipRequest, InterruptKind, PresentFormat, Presenter};
use crate::gpu::hw_queue_model::MonitoredFenceState;
use crate::gpu::irq_demux_model::{classify, IrqSnapshot, IrqWorkEvent};
use crate::gpu::power_lifecycle_model::{self, LifecycleState};
use crate::gpu::submit_model::lookup_ampere_node;

/// VidSch TDR delay default (Learn: "TdrDelay" registry value, 2 s).
pub const TDR_DELAY_MS: u64 = 2000;
/// Software vblank period the kernel timer uses (16 ms ~ 60 Hz).
pub const VSYNC_PERIOD_MS: u64 = 16;
/// Max wait rows recorded (one per wait kind per attempt).
pub const MAX_WAIT_ROWS: usize = 16;

// Notification bits in `SessionInputs::notif_mask` (miniport raises these).
pub const NOTIF_DMA_COMPLETED: u32 = 1 << 0; // DXGK_INTERRUPT_DMA_COMPLETED (1)
pub const NOTIF_DMA_PREEMPTED: u32 = 1 << 1; // DXGK_INTERRUPT_DMA_PREEMPTED (2)
pub const NOTIF_CRTC_VSYNC: u32 = 1 << 2; // DXGK_INTERRUPT_CRTC_VSYNC (3)
pub const NOTIF_DISPLAY_ONLY_VSYNC: u32 = 1 << 3; // DXGK_INTERRUPT_DISPLAYONLY_VSYNC (5)
pub const NOTIF_MONITORED_FENCE: u32 = 1 << 4; // DXGK_INTERRUPT_MONITORED_FENCE_SIGNALED (11)
pub const NOTIF_ALL: u32 = NOTIF_DMA_COMPLETED
    | NOTIF_DMA_PREEMPTED
    | NOTIF_CRTC_VSYNC
    | NOTIF_DISPLAY_ONLY_VSYNC
    | NOTIF_MONITORED_FENCE;

/// Which DDI path the OS used to enable display interrupts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnablePath {
    /// `DxgkDdiControlInterrupt2` — starts the software timer in the
    /// kernel handler (`dxgk.rs:2831`).
    ControlInterrupt2,
    /// `DxgkDdiControlInterrupt3` (per-source) — kernel handler starts
    /// no timer (`dxgk.rs:2847`).
    ControlInterrupt3,
    /// Display-only miniport control (timer with type 5).
    DisplayOnlyControl,
    /// Never enabled.
    Never,
}

/// Session inputs: which notifications the miniport actually raises and
/// whether their payloads are deliverable. Derived from the kernel
/// truth table cited in the module docs; `guest_evidence()` encodes
/// the captured hang (see `docs/DWM_SESSION_MODEL.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionInputs {
    pub notif_mask: u32,
    pub enable_path: EnablePath,
    /// CRTC_VSYNC notification carries the VidPnTargetId DWM committed.
    pub vsync_target_matches: bool,
    /// CRTC_VSYNC PhysicalAddress is a real scanout address.
    pub vsync_phys_addr_valid: bool,
    /// QueryCurrentFence returns the last completed fence (not stuck 0).
    pub query_current_fence_advances: bool,
    /// Fence id the composition submission was given (>0 in guest).
    pub submitted_fence: u64,
    /// SetVidPnSourceVisibility(TRUE) ever arrived.
    pub source_ever_visible: bool,
    /// A scanout address was programmed (gate-5 latch exists).
    pub scanout_programmed: bool,
    /// SubmitCommand completes DMA immediately (synchronous notify).
    pub submit_completes_immediately: bool,
    /// DWM presents through a hardware queue (PresentToHwQueue path).
    pub hw_queue_present_used: bool,
    /// Frames the simulation attempts before declaring progress.
    pub frames_to_try: u32,
}

impl SessionInputs {
    /// All-healthy baseline: every notification raised correctly.
    pub const fn healthy() -> Self {
        Self {
            notif_mask: NOTIF_ALL,
            enable_path: EnablePath::ControlInterrupt2,
            vsync_target_matches: true,
            vsync_phys_addr_valid: true,
            query_current_fence_advances: true,
            submitted_fence: 1,
            source_ever_visible: true,
            scanout_programmed: true,
            submit_completes_immediately: true,
            hw_queue_present_used: false,
            frames_to_try: 3,
        }
    }

    /// The observed guest hang, encoded from the capture: DMA completes
    /// at once, the 60 Hz timer runs from ControlInterrupt2 but reports
    /// CRTC_VSYNC with hardcoded target/physical address, QueryCurrentFence
    /// stuck at 0, visibility only ever FALSE, no scanout programmed.
    pub const fn guest_evidence() -> Self {
        let mut s = Self::healthy();
        s.notif_mask = NOTIF_DMA_COMPLETED | NOTIF_CRTC_VSYNC;
        s.vsync_target_matches = false;
        s.vsync_phys_addr_valid = false;
        s.query_current_fence_advances = false;
        s.source_ever_visible = false;
        s.scanout_programmed = false;
        s
    }

    pub const fn has(self, bit: u32) -> bool {
        self.notif_mask & bit != 0
    }

    /// The kernel software-vsync timer runs only when enabled through
    /// ControlInterrupt2 (or the display-only control): the
    /// ControlInterrupt3 handler starts no timer (dxgk.rs:2845).
    pub const fn vsync_timer_runs(self) -> bool {
        matches!(
            self.enable_path,
            EnablePath::ControlInterrupt2 | EnablePath::DisplayOnlyControl
        )
    }

    /// A CRTC_VSYNC notification DWM can actually consume: timer
    /// running, type raised, committed target id, real physical address.
    pub const fn vsync_effective(self) -> bool {
        self.vsync_timer_runs()
            && self.has(NOTIF_CRTC_VSYNC)
            && self.vsync_target_matches
            && self.vsync_phys_addr_valid
    }
}

/// One wait in the per-frame session loop, in stall-check order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitKind {
    /// VidSch waits DMA completion after SubmitCommand (TDR-bounded).
    DmaCompletion,
    /// DWM waits the flip/vblank latch after Present (silent if lost).
    FlipVblank,
    /// Caller waits fence progress via QueryCurrentFence (silent).
    FenceProgress,
    /// Hw-queue monitored-fence wait (TDR-bounded via hang check).
    HwQueueMonitoredFence,
    /// Source must become visible with a latched address (silent).
    SourceVisibility,
}

impl WaitKind {
    pub const fn code(self) -> u32 {
        match self {
            Self::DmaCompletion => 0,
            Self::FlipVblank => 1,
            Self::FenceProgress => 2,
            Self::HwQueueMonitoredFence => 3,
            Self::SourceVisibility => 4,
        }
    }

    /// Whether this wait is bounded by the VidSch/hw-queue TDR machinery.
    pub const fn tdr_bounded(self) -> bool {
        matches!(self, Self::DmaCompletion | Self::HwQueueMonitoredFence)
    }
}

/// Result of one wait.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitOutcomeKind {
    Passed,
    Tdr,
    SilentHang,
}

/// One recorded wait row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaitRow {
    pub wait: WaitKind,
    pub outcome: WaitOutcomeKind,
    pub elapsed_ms: u64,
}

/// Terminal session outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionOutcome {
    /// All attempted frames progressed.
    Progress { frames: u32 },
    /// A TDR-bounded wait expired: TDR/reset, not a silent hang.
    Tdr { wait: WaitKind, after_ms: u64 },
    /// An unbounded wait never completes: silent hang (app-level).
    SilentHang { wait: WaitKind },
}

/// Session report: outcome, first stalled wait, ordered wait rows, and
/// composed-model counters (irq events, latched flips, fence query).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SessionReport {
    pub outcome: SessionOutcome,
    pub first_stalled: Option<WaitKind>,
    pub rows: [Option<WaitRow>; MAX_WAIT_ROWS],
    pub rows_len: usize,
    pub frames_completed: u32,
    pub flips_latched: u32,
    pub vsync_ticks: u32,
    pub dma_events: u32,
    pub vblank_events: u32,
    pub fence_query_value: u64,
    pub submissions_allowed: bool,
}

impl SessionReport {
    fn push_row(&mut self, wait: WaitKind, outcome: WaitOutcomeKind, elapsed_ms: u64) {
        if self.rows_len >= MAX_WAIT_ROWS {
            return;
        }
        if let Some(slot) = self.rows.get_mut(self.rows_len) {
            *slot = Some(WaitRow {
                wait,
                outcome,
                elapsed_ms,
            });
            self.rows_len += 1;
        }
    }

    pub const fn progress(&self) -> bool {
        matches!(self.outcome, SessionOutcome::Progress { .. })
    }
}

/// Honest fix kinds, in ranked application order. A fix corrects exactly
/// one kernel-side cause; `minimal_fixes` applies them greedily against
/// the first stalled wait until the session progresses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fix {
    /// Report CRTC_VSYNC with the committed VidPnTargetId and the real
    /// scanout physical address, and start the timer from
    /// ControlInterrupt3 enables too.
    VsyncDelivery,
    /// Program/latch a scanout address so SetVidPnSourceVisibility(true)
    /// can succeed (blink rule) and the flip completes visibly.
    ScanoutProgrammed,
    /// QueryCurrentFence returns the last completed fence.
    FenceQuery,
    /// Raise MONITORED_FENCE_SIGNALED when the hw-queue fence completes
    /// (or stop advertising hw-queue present until then).
    MonitoredFence,
}

impl Fix {
    pub const fn code(self) -> u32 {
        match self {
            Self::VsyncDelivery => 0,
            Self::ScanoutProgrammed => 1,
            Self::FenceQuery => 2,
            Self::MonitoredFence => 3,
        }
    }

    pub const fn apply(self, inp: &mut SessionInputs) {
        match self {
            Self::VsyncDelivery => {
                inp.enable_path = EnablePath::ControlInterrupt2;
                inp.notif_mask |= NOTIF_CRTC_VSYNC;
                inp.vsync_target_matches = true;
                inp.vsync_phys_addr_valid = true;
            }
            Self::ScanoutProgrammed => {
                inp.scanout_programmed = true;
                inp.source_ever_visible = true;
            }
            Self::FenceQuery => {
                inp.query_current_fence_advances = true;
            }
            Self::MonitoredFence => {
                inp.notif_mask |= NOTIF_MONITORED_FENCE;
            }
        }
    }

    /// The fix that addresses a stalled wait, if any.
    pub const fn for_wait(wait: WaitKind) -> Option<Self> {
        match wait {
            WaitKind::FlipVblank => Some(Self::VsyncDelivery),
            WaitKind::SourceVisibility => Some(Self::ScanoutProgrammed),
            WaitKind::FenceProgress => Some(Self::FenceQuery),
            WaitKind::HwQueueMonitoredFence => Some(Self::MonitoredFence),
            WaitKind::DmaCompletion => None,
        }
    }
}

/// Greedy minimal fix set: simulate, fix the first stalled wait, repeat
/// (bounded). Returns (fix mask in `Fix::code` bits, final report).
pub fn minimal_fixes(inputs: &SessionInputs) -> (u32, SessionReport) {
    let mut cur = *inputs;
    let mut mask: u32 = 0;
    let mut rep = run_session(&cur);
    let mut guard = 0;
    while !rep.progress() && guard < 8 {
        guard += 1;
        let stalled = match rep.first_stalled {
            Some(w) => w,
            None => break,
        };
        let fix = match Fix::for_wait(stalled) {
            Some(f) => f,
            None => break, // DMA TDR: no notification fix applies
        };
        let bit = 1u32 << fix.code();
        if mask & bit != 0 {
            break; // fix already applied but still stalled: honest stop
        }
        mask |= bit;
        fix.apply(&mut cur);
        rep = run_session(&cur);
    }
    (mask, rep)
}

fn classify_notifs(inputs: &SessionInputs, fence_id: u64) -> (u32, u32) {
    // Compose irq_demux_model: classify one synthetic snapshot per
    // raised notification family and count DPC work events.
    let mut dma_events: u32 = 0;
    let mut vblank_events: u32 = 0;
    if inputs.has(NOTIF_DMA_COMPLETED) {
        let snap = IrqSnapshot {
            nonstall_mask: 1,
            node_ordinal: 0,
            engine_ordinal: 0,
            fence_id,
            ..IrqSnapshot::empty()
        };
        let (_claim, events, n) = classify(&snap);
        let mut i = 0;
        while i < n {
            if let Some(Some(ev)) = events.get(i) {
                if matches!(ev, IrqWorkEvent::NonstallNotify { .. }) {
                    dma_events = dma_events.saturating_add(1);
                }
            }
            i += 1;
        }
    }
    if inputs.vsync_effective() {
        let snap = IrqSnapshot {
            display_mask: 1,
            ..IrqSnapshot::empty()
        };
        let (_claim, events, n) = classify(&snap);
        let mut i = 0;
        while i < n {
            if let Some(Some(IrqWorkEvent::DisplayVblank)) = events.get(i) {
                vblank_events = vblank_events.saturating_add(1);
            }
            i += 1;
        }
    }
    (dma_events, vblank_events)
}

/// Run one deterministic DWM session against the notification inputs.
/// Per frame: DmaCompletion -> FlipVblank -> FenceProgress ->
/// HwQueueMonitoredFence (when used) -> SourceVisibility. The first
/// failing wait decides the outcome; later waits are not reached.
pub fn run_session(inputs: &SessionInputs) -> SessionReport {
    let submissions_allowed = power_lifecycle_model::submissions_allowed(LifecycleState::RunningD0);
    let node_ok = lookup_ampere_node(0).is_some();
    let (dma_events, vblank_events) = classify_notifs(inputs, inputs.submitted_fence);
    let fence_query_value = if inputs.query_current_fence_advances {
        inputs.submitted_fence
    } else {
        0
    };

    // Hw-queue fence timeline: submit always; complete only when the
    // miniport raises MONITORED_FENCE_SIGNALED (it never does today).
    let mut hw_fence = match MonitoredFenceState::new(0x1000, 0x2000) {
        Ok(f) => f,
        Err(_) => MonitoredFenceState::empty(),
    };
    let _ = hw_fence.note_submit(1);
    if inputs.has(NOTIF_MONITORED_FENCE) {
        let _ = hw_fence.note_complete(1);
    }
    let hw_fence_done = hw_fence.is_satisfied(1);

    // Present model: one flip queued per frame; latches only on
    // effective-vsync ticks, and only with a programmed address.
    let mut presenter = Presenter::new(0x100, 2200, 1125, 1080);
    presenter.control_interrupt(InterruptKind::CrtcVsync, inputs.vsync_effective());

    let mut rep = SessionReport {
        outcome: SessionOutcome::Progress { frames: 0 },
        first_stalled: None,
        rows: [None; MAX_WAIT_ROWS],
        rows_len: 0,
        frames_completed: 0,
        flips_latched: 0,
        vsync_ticks: 0,
        dma_events,
        vblank_events,
        fence_query_value,
        submissions_allowed,
    };

    // Literal bounds: clamp cannot panic here (1 <= 16 by construction).
    let frames = inputs.frames_to_try.clamp(1, 16);
    let mut frame = 0u32;
    while frame < frames {
        frame += 1;
        // W1: DMA completion (VidSch, TDR-bounded at TDR_DELAY_MS).
        let dma_ok = submissions_allowed
            && node_ok
            && (inputs.submit_completes_immediately || inputs.has(NOTIF_DMA_COMPLETED));
        if dma_ok {
            rep.push_row(WaitKind::DmaCompletion, WaitOutcomeKind::Passed, 0);
        } else {
            rep.push_row(WaitKind::DmaCompletion, WaitOutcomeKind::Tdr, TDR_DELAY_MS);
            rep.first_stalled = Some(WaitKind::DmaCompletion);
            rep.outcome = SessionOutcome::Tdr {
                wait: WaitKind::DmaCompletion,
                after_ms: TDR_DELAY_MS,
            };
            return rep;
        }

        // W2: flip/vblank latch (DWM present progress, silent if lost).
        let addr = if inputs.scanout_programmed {
            0x1000_0000u64
        } else {
            0
        };
        let queued = presenter
            .request_flip(
                0,
                FlipRequest {
                    present_id: u64::from(frame),
                    address: addr,
                    segment: 0,
                    pitch_bytes: 7680,
                    format: PresentFormat::X8R8G8B8,
                },
                1,
            )
            .is_ok();
        let mut latched = false;
        if inputs.vsync_effective() {
            // Drive up to 3 vblank ticks; the flip latches on the first.
            let mut t = 0;
            while t < 3 {
                t += 1;
                rep.vsync_ticks = rep.vsync_ticks.saturating_add(1);
                if presenter.on_vblank(0).is_ok() && queued {
                    while presenter.take_completion(0).is_some() {
                        latched = true;
                    }
                }
            }
        }
        if latched {
            rep.flips_latched = rep.flips_latched.saturating_add(1);
            rep.push_row(
                WaitKind::FlipVblank,
                WaitOutcomeKind::Passed,
                VSYNC_PERIOD_MS,
            );
        } else if inputs.vsync_effective() && !queued {
            // Vsync arrives but no flip could be queued: no scanout
            // address was ever programmed (guest: visibility FALSE spin).
            rep.push_row(WaitKind::SourceVisibility, WaitOutcomeKind::SilentHang, 0);
            rep.first_stalled = Some(WaitKind::SourceVisibility);
            rep.outcome = SessionOutcome::SilentHang {
                wait: WaitKind::SourceVisibility,
            };
            return rep;
        } else {
            rep.push_row(WaitKind::FlipVblank, WaitOutcomeKind::SilentHang, 0);
            rep.first_stalled = Some(WaitKind::FlipVblank);
            rep.outcome = SessionOutcome::SilentHang {
                wait: WaitKind::FlipVblank,
            };
            return rep;
        }

        // W3: fence progress query (caller poll, silent if stuck at 0).
        if inputs.submitted_fence == 0 || fence_query_value >= inputs.submitted_fence {
            rep.push_row(WaitKind::FenceProgress, WaitOutcomeKind::Passed, 0);
        } else {
            rep.push_row(WaitKind::FenceProgress, WaitOutcomeKind::SilentHang, 0);
            rep.first_stalled = Some(WaitKind::FenceProgress);
            rep.outcome = SessionOutcome::SilentHang {
                wait: WaitKind::FenceProgress,
            };
            return rep;
        }

        // W4: hw-queue monitored fence (only on the hw-queue path).
        if inputs.hw_queue_present_used {
            if hw_fence_done {
                rep.push_row(WaitKind::HwQueueMonitoredFence, WaitOutcomeKind::Passed, 0);
            } else {
                rep.push_row(
                    WaitKind::HwQueueMonitoredFence,
                    WaitOutcomeKind::Tdr,
                    TDR_DELAY_MS,
                );
                rep.first_stalled = Some(WaitKind::HwQueueMonitoredFence);
                rep.outcome = SessionOutcome::Tdr {
                    wait: WaitKind::HwQueueMonitoredFence,
                    after_ms: TDR_DELAY_MS,
                };
                return rep;
            }
        }

        // W5: source visibility with a latched address (blink rule).
        let visible_ok = inputs.source_ever_visible
            && inputs.scanout_programmed
            && presenter.set_visibility(0, true).is_ok();
        if visible_ok {
            rep.push_row(WaitKind::SourceVisibility, WaitOutcomeKind::Passed, 0);
            rep.frames_completed = rep.frames_completed.saturating_add(1);
        } else {
            rep.push_row(WaitKind::SourceVisibility, WaitOutcomeKind::SilentHang, 0);
            rep.first_stalled = Some(WaitKind::SourceVisibility);
            rep.outcome = SessionOutcome::SilentHang {
                wait: WaitKind::SourceVisibility,
            };
            return rep;
        }
    }

    rep.outcome = SessionOutcome::Progress {
        frames: rep.frames_completed,
    };
    rep
}

/// Ranked cause table for the doc: evaluates the guest-evidence inputs
/// with each single cause corrected in isolation. Returns one row per
/// cause in rank order (fix applied, resulting first stall).
pub fn ranked_causes() -> [(Fix, Option<WaitKind>, bool); 4] {
    let fixes = [
        Fix::VsyncDelivery,
        Fix::ScanoutProgrammed,
        Fix::FenceQuery,
        Fix::MonitoredFence,
    ];
    let mut out = [(Fix::VsyncDelivery, None, false); 4];
    let mut i = 0;
    while i < 4 {
        if let Some(fix) = fixes.get(i) {
            let mut inp = SessionInputs::guest_evidence();
            fix.apply(&mut inp);
            let rep = run_session(&inp);
            if let Some(slot) = out.get_mut(i) {
                *slot = (*fix, rep.first_stalled, rep.progress());
            }
        }
        i += 1;
    }
    out
}

#[cfg(test)]
#[path = "dwm_session_model/tests.rs"]
mod tests;
