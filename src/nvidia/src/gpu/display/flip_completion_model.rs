//! Flip-completion contract model (pure, heap-free, no WDK types).
//!
//! Encodes `docs/FLIP_COMPLETION_CONTRACT.md` as code: what `dxgkrnl`
//! may learn from a full-WDDM adapter that advertises `FlipOnVSyncMmIo`
//! (`DXGK_FLIPCAPS` bit 1), and what it can never learn from an adapter
//! with no hardware vblank source yet. The model consumes the DDI event
//! sequence — `DxgkDdiSetVidPnSourceAddress`, `DxgkDdiControlInterrupt`,
//! the G5-4 hardware vblank ISR events (`irq_demux_model` decode +
//! `vblank_notify_model` notify chain), `DxgkDdiGetScanLine` queries,
//! and scheduler/TDR ticks — and answers the three contract questions:
//!
//! 1. **Every flip the OS waits on completes only from a
//!    hardware-sourced vblank latch.** A flip reaches
//!    `FlipState::CompletedNotified` only through a
//!    `DdiEvent::HardwareVblank` whose evidence the notify chain accepts
//!    (`hardware_vblank_proven`: EVO UPDATE completion-notifier
//!    `Finished` + address match + the retrace timing anchor). Software
//!    ticks are structural no-ops (`DdiEvent::SoftwareTimerTick`), so no
//!    fake-vblank source can complete a flip through this module — the
//!    R1 regression guard (`docs/PRESENT_HANG_AUDIT.md` F1).
//! 2. **No completion without scanout proven by
//!    `hardware_vblank_proven`.** Every OS-visible completion is paired
//!    with a `CRTC_VSYNC` notify (`DXGK_INTERRUPT_CRTC_VSYNC`, documented
//!    type 3) carrying the proven hardware address, per the public
//!    `DXGK_FLIPCAPS` / `DXGKDDI_SETVIDPNSOURCEADDRESS` contract: program
//!    the DAC, notify at the following vertical sync, follow with
//!    `DxgkCbNotifyDpc`. A vblank whose latch evidence is torn
//!    (`AddressMismatch`) or whose update is not proven applied
//!    (`UpdateNotComplete`) sheds: counters and flips freeze, nothing
//!    completes.
//! 3. **Bounded behaviour — no infinite wait.** Every tracked flip is
//!    always in a named state (`Pending`, `LatchedAwaitingNotify`,
//!    `CompletedNotified`, `FailedHonest`), and every open OS wait is
//!    always in a named verdict (`Progressing` while the hardware path
//!    exists, or `HeldSilentHang{reason}` with an explicit held-reason —
//!    `NoSourceArmed`, `HeadNotRunning`, `InterruptsDisabled`). There is
//!    no state in which the model can only exit a wait "by luck"; the
//!    DWM flip-wait stall with no hardware vblank (the observed
//!    AppHang/no-TDR signature, `[O]` `docs/PRESENT_HANG_AUDIT.md`) is a
//!    first-class `HeldSilentHang` verdict, never a silent simulation
//!    loop.
//!
//! The kernel truth stays in [`VblankNotifyChain`] (which composes
//! `present_model`): this module routes every DDI event through it and
//! never completes a flip the chain did not retire. The model adds only
//! the OS-side wait bookkeeping (which flips the OS may be blocked on,
//! whether a completion could reach it, and the held/silent-hang
//! verdicts). IRQL/WDK pointer work stays KMD wiring
//! (`docs/FLIP_COMPLETION_CONTRACT.md` §5).

use super::evo_notifier::{decode_notifier, NotifierClass, NotifierStatus, NOTIFIER_DWORDS};
use super::present_model::{FlipRequest, InterruptKind, PresentFormat};
use super::vblank_notify_model::proof_count_fresh;
use super::vblank_notify_model::{ChainError, NotifyOp, VblankNotifyChain, VblankSource};

/// Documented `DXGK_INTERRUPT_CRTC_VSYNC` numeric (public Learn page
/// "DXGK_INTERRUPT_TYPE": value 3, "A scan out is completed ... after
/// video hardware entered into the vertical retrace period, and the
/// pending flip address was latched into the DAC and scanned out").
pub const INTERRUPT_CRTC_VSYNC: u32 = 3;

/// TDR delay assumed by the repo guest evidence (`[A]`
/// `docs/DWM_SESSION_MODEL.md`: 2 s default; a held flip/vblank wait has
/// no GPU work outstanding, so TDR never fires on it — the hang is
/// silent, not TDR-bounded).
pub const TDR_DELAY_MS: u32 = 2000;

/// Saturation bound for `held_ms` accounting so the model stays bounded
/// under unbounded `TdrTick` streams (the verdict itself never changes
/// after saturation).
pub const HELD_MS_SATURATION: u32 = u32::MAX;

/// Tracked flip slots. The presenter queue depth is 3
/// (`present_model::MAX_PENDING_FLIPS`); one extra slot admits the
/// latched-awaiting-notify case without unbounded growth.
pub const MAX_TRACKED_FLIPS: usize = 4;

/// The one VidPn target this single-path adapter reports
/// (`vblank_notify_model::VIDPN_TARGET_ID_SOURCE0` = 0x100).
pub const VIDPN_TARGET_ID: u32 = super::vblank_notify_model::VIDPN_TARGET_ID_SOURCE0;

/// The single VidPn source this adapter supports (`0 -> 0x100`).
pub const VIDPN_SOURCE_ID: u32 = 0;

/// One `DxgkDdiSetVidPnSourceAddress` / flip request accepted by the
/// model (the presenter validated address and pitch). `present_id` is
/// the flip-chain allocator's `flip_token` (ruling M5), never minted
/// here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrackedFlip {
    pub present_id: u64,
    pub address: u64,
    pub is_flip: bool,
    pub state: FlipState,
}

/// Lifecycle of a tracked address program. Every state is named and
/// queryable (`flip_outcome`); there is no "waiting forever" state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipState {
    /// Queued; no hardware vblank has latched it yet.
    Pending,
    /// The hardware retired the flip (presenter latched it) while
    /// `CRTC_VSYNC` reporting was disabled, so the OS has not been told:
    /// the notify contract resumes reporting on the next enable.
    LatchedAwaitingNotify,
    /// Completed AND notified: a `CRTC_VSYNC` notify carrying this
    /// flip's proven hardware address was emitted.
    CompletedNotified,
    /// The adapter state changed so this flip can never complete
    /// (head disarmed while pending). Explicit honest failure — never
    /// reported complete.
    FailedHonest,
}

/// Why an open OS wait currently cannot complete. Priority order for
/// `wait_verdict` reporting: source, head, interrupts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HeldReason {
    /// No hardware head is armed as the vblank source
    /// (`VblankSource::None`): no retrace can ever be reported.
    NoSourceArmed,
    /// The armed head is not running (`FE_CORE_HEAD_STATE` != AWAKE
    /// latched by the KMD): retraces fail closed before notifying.
    HeadNotRunning,
    /// The OS disabled `CRTC_VSYNC` via `DxgkDdiControlInterrupt`: the
    /// driver is not required to report (public Learn page
    /// "DXGK_INTERRUPT_TYPE"), so flip waits cannot be signalled until
    /// the OS re-enables.
    InterruptsDisabled,
}

/// Per-flip outcome verdict (the `bounded behaviour` contract).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipOutcome {
    CompletedNotified,
    LatchedAwaitingNotify,
    /// A hardware vblank latch can still complete this flip.
    Completable,
    /// This flip cannot complete in the current adapter state; the
    /// reason is named. It is never reported complete.
    Held(HeldReason),
    FailedHonest,
}

/// OS-side wait verdict. `HeldSilentHang` is the honest pre-gate-5
/// state: the wait is open, no hardware completion path exists, and (no
/// GPU work outstanding) no TDR bounds it — the observed AppHang
/// signature (`[O]` `docs/PRESENT_HANG_AUDIT.md`), named rather than
/// simulated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitVerdict {
    NoWaitOpen,
    /// A flip wait is open and the hardware path (armed + running head,
    /// `CRTC_VSYNC` reporting enabled) can complete it.
    Progressing,
    HeldSilentHang {
        reason: HeldReason,
        held_ms: u32,
    },
    /// No wait is open anymore, but `failed` context flips died at a
    /// reset (`disarm`) instead of completing: the OS waits they held
    /// were abandoned, explicitly and counted (G5-7 A8). Agrees with
    /// the flip-chain's terminal `CompletionKind::FailedHonest` close:
    /// terminal, counted, never a silent hang.
    AbandonedOnReset {
        failed: u32,
    },
}

/// DDI-visible rejections (stable classes, never numeric NTSTATUS; the
/// KMD maps them). Hardware vblank sheds are NOT model errors — they are
/// recorded in `last_shed` / `hw_vblank_shed` because the OS never sees
/// them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipModelError {
    BadSource,
    NullAddress,
    BadPitch,
    QueueFull,
    /// `FlipImmediate` requested while only `FlipOnVSyncMmIo` is
    /// advertised (`DXGK_FLIPCAPS` bit 1 = 0x2, the load-bearing
    /// `[VM]` #153 cap): not advertised, refused.
    FlipImmediateNotAdvertised,
    /// Back-pressure: every tracking slot holds a non-terminal flip
    /// (`Pending` / `LatchedAwaitingNotify`), so this program is
    /// refused rather than silently dropping a tracked flip (C-23).
    /// Refused BEFORE the chain queues anything, so the two layers
    /// cannot diverge. Counted in `tracker_full_refusals`.
    TrackerFull,
}

/// Per-step report (what the KMD would have done outward).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StepReport {
    /// `CRTC_VSYNC` notifies emitted this step (0 or 1 per accepted
    /// retrace; the storm guard sheds whole retraces, never splits).
    pub notified: u32,
    /// Flips reaching `CompletedNotified` this step.
    pub completed: u32,
    /// Flips reaching `LatchedAwaitingNotify` this step (hardware done,
    /// reporting disabled).
    pub latched: u32,
    /// DDI-visible rejection for a request event, if any.
    pub error: Option<FlipModelError>,
}

impl StepReport {
    pub const NONE: StepReport = StepReport {
        notified: 0,
        completed: 0,
        latched: 0,
        error: None,
    };
}

/// One DDI/scheduler event in the modelled sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DdiEvent {
    /// `DxgkDdiSetVidPnSourceAddress`: mode program (`mode_change`,
    /// `ContextCount == 0`) or context flip. Address 0 programs nothing.
    /// `flip_token` is the id minted by the single token allocator
    /// (`flip_chain_model`, ruling M5) — this model never allocates.
    SetVidPnSourceAddress {
        source: u32,
        segment: u32,
        address: u64,
        pitch_bytes: u32,
        mode_change: bool,
        flip_immediate: bool,
        flip_token: u64,
        format: PresentFormat,
    },
    /// `DxgkDdiControlInterrupt{,2,3}` collapsed to the per-source
    /// `CRTC_VSYNC` enable the notify contract is about.
    ControlInterrupt { source: u32, enable: bool },
    /// One head-timing retrace decoded by the ISR layer with the DPC's
    /// hardware-sourced latch evidence (EVO UPDATE completion-notifier
    /// snapshot + latched address; `vblank_notify_model::
    /// hardware_vblank_proven` decides).
    HardwareVblank {
        head: u8,
        hw_address: u64,
        notifier_class: NotifierClass,
        notifier_words: [u32; NOTIFIER_DWORDS],
    },
    /// A software timer tick. MUST be a no-op: the R1 regression guard.
    SoftwareTimerTick,
    /// `DxgkDdiGetScanLine` query.
    GetScanLine,
    /// The DPC drained the notify backlog (`note_dpc_drained`).
    DpcDrained,
    /// Scheduler tick: `elapsed_ms` of wall time while waits are open.
    TdrTick { elapsed_ms: u32 },
}

/// The model: notify chain (kernel truth) + tracked flips + OS wait
/// bookkeeping.
#[derive(Clone, Copy, Debug)]
pub struct FlipCompletionModel {
    chain: VblankNotifyChain,
    flips: [Option<TrackedFlip>; MAX_TRACKED_FLIPS],
    // No allocator here: `TrackedFlip.present_id` is the `flip_token`
    // minted by the single allocator (`flip_chain_model`, ruling M5)
    // and carried on the DDI event.
    /// Mirrored `CRTC_VSYNC` reporting gate (single source; the chain's
    /// presenter field is private, so the model keeps the mirror the
    /// differential tests check the plans against).
    vsync_enabled: bool,
    /// Last DDI-visible rejection (sticky, for klog-style queries).
    last_error: Option<FlipModelError>,
    // Counters.
    hw_vblank_accepted: u32,
    hw_vblank_shed: u32,
    /// Present-count of the newest `Finished` snapshot this model has
    /// **observed** while a flip was pending (G5-7 A1 / OQ-W1 R2).
    /// Advances on every fresh decode — including chain-shed ones — so
    /// a shed retrace does not burn the proof and a >127 shed gap
    /// cannot false-stale the next genuine proof. Cleared by `arm_head`
    /// / `note_notifier_rearmed` (a new proof epoch).
    last_seen_count: Option<u8>,
    /// Present-count of the last `Finished` snapshot that actually
    /// retired/latched a flip (OQ-W1 R2). An equal record is a replay
    /// and sheds; shed retraces do not move it. Cleared with the
    /// observed baseline on a new epoch.
    last_accepted_count: Option<u8>,
    stale_proof_shed: u32,
    notify_emitted: u32,
    completions_notified: u32,
    completions_latched_only: u32,
    failed_honest: u32,
    tracker_full_refusals: u32,
    software_ticks_ignored: u32,
    scanline_queries: u32,
    scanline_frozen_ticks: u32,
    last_shed: Option<ChainError>,
    // OS-side wait.
    last_scanline: (u32, bool),
    wait_held_ms: u32,
    silent_ticks: u32,
}

impl FlipCompletionModel {
    pub const fn new(htotal: u32, vtotal: u32, vactive: u32) -> Self {
        Self {
            chain: VblankNotifyChain::new(VIDPN_TARGET_ID, htotal, vtotal, vactive),
            flips: [None; MAX_TRACKED_FLIPS],
            vsync_enabled: false,
            last_error: None,
            hw_vblank_accepted: 0,
            hw_vblank_shed: 0,
            last_seen_count: None,
            last_accepted_count: None,
            stale_proof_shed: 0,
            notify_emitted: 0,
            completions_notified: 0,
            completions_latched_only: 0,
            failed_honest: 0,
            tracker_full_refusals: 0,
            software_ticks_ignored: 0,
            scanline_queries: 0,
            scanline_frozen_ticks: 0,
            last_shed: None,
            last_scanline: (0, false),
            wait_held_ms: 0,
            silent_ticks: 0,
        }
    }

    // -- Setup (mirrors of the chain's head state; the KMD drives these
    //    from modeset + latched FE_CORE_HEAD_STATE words). ---------------

    /// Arm a hardware head as the vblank source (chain `arm_head`).
    pub fn arm_head(&mut self, head: u8) {
        // BadHead is impossible for the constants used here; still, mirror
        // the chain exactly and ignore the impossible (fail-closed already
        // held before this call).
        let _ = self.chain.arm_head(head);
        // A re-armed source starts a new proof epoch (OQ-W1): the
        // executor re-arms/re-programs the completion record, so the
        // previous epoch's counts are no longer comparable.
        self.last_seen_count = None;
        self.last_accepted_count = None;
    }

    /// S1b per-flip re-arm hook (OQ-W1/R1), mirroring the chain:
    /// clears both serial baselines (the record may restart at 0) but
    /// keeps the pending override, the timestamp anchor, and the
    /// completed fence. Call once per notifier re-arm, before the
    /// UPDATE kick.
    pub fn note_notifier_rearmed(&mut self) {
        self.chain.note_notifier_rearmed();
        self.last_seen_count = None;
        self.last_accepted_count = None;
    }

    /// Record the head's running state (`FE_CORE_HEAD_STATE` AWAKE latch).
    pub fn set_head_running(&mut self, head: u8, running: bool) {
        let _ = self.chain.set_head_running(head, running);
    }

    /// Disarm the source. Pending flips can never complete afterwards:
    /// they are moved to `FailedHonest` (bounded, explicit).
    pub fn disarm(&mut self) {
        self.chain.disarm();
        let mut failed = 0u32;
        for slot in self.flips.iter_mut() {
            if let Some(mut flip) = *slot {
                if flip.state == FlipState::Pending
                    || flip.state == FlipState::LatchedAwaitingNotify
                {
                    flip.state = FlipState::FailedHonest;
                    failed = failed.saturating_add(1);
                    *slot = Some(flip);
                }
            }
        }
        self.failed_honest = self.failed_honest.saturating_add(failed);
    }

    // -- Event step ------------------------------------------------------

    /// Advance the model by one DDI/scheduler event. Never panics; every
    /// input leaves the model in a named state.
    pub fn step(&mut self, event: DdiEvent) -> StepReport {
        match event {
            DdiEvent::SetVidPnSourceAddress {
                source,
                segment,
                address,
                pitch_bytes,
                mode_change,
                flip_immediate,
                flip_token,
                format,
            } => self.set_vid_pn_source_address(
                source,
                segment,
                address,
                pitch_bytes,
                mode_change,
                flip_immediate,
                flip_token,
                format,
            ),
            DdiEvent::ControlInterrupt { source, enable } => self.control_interrupt(source, enable),
            DdiEvent::HardwareVblank {
                head,
                hw_address,
                notifier_class,
                notifier_words,
            } => self.hardware_vblank(head, hw_address, notifier_class, &notifier_words),
            DdiEvent::SoftwareTimerTick => self.software_timer_tick(),
            DdiEvent::GetScanLine => self.get_scan_line(),
            DdiEvent::DpcDrained => {
                self.chain.note_dpc_drained();
                StepReport::NONE
            }
            DdiEvent::TdrTick { elapsed_ms } => self.tdr_tick(elapsed_ms),
        }
    }

    // Nine params mirror the `SetVidPnSourceAddress` DDI payload 1:1;
    // bundling them would just rename the arity (sibling models use
    // the same targeted allow).
    #[allow(clippy::too_many_arguments)]
    fn set_vid_pn_source_address(
        &mut self,
        source: u32,
        segment: u32,
        address: u64,
        pitch_bytes: u32,
        mode_change: bool,
        flip_immediate: bool,
        flip_token: u64,
        format: PresentFormat,
    ) -> StepReport {
        let mut report = StepReport::NONE;
        if source != VIDPN_SOURCE_ID {
            // Single-source miniport: any other source id is refused
            // honestly (the KMD maps the class to a status).
            report.error = Some(FlipModelError::BadSource);
            self.last_error = report.error;
            return report;
        }
        if flip_immediate {
            // VsyncLocked only (ruling M7): `DXGK_FLIPCAPS` advertises
            // bit 1 (`FlipOnVSyncMmIo`) and nothing else, so an
            // immediate flip without `FlipImmediateMmIo` is refused
            // here AND at the flip-chain deny gate
            // (`flip_chain_model::FlipChainError::ImmediateNotAdvertised`,
            // R-G61 edit 5) — the two denials must not drift.
            report.error = Some(FlipModelError::FlipImmediateNotAdvertised);
            self.last_error = report.error;
            return report;
        }
        if address == 0 {
            // Nothing programmed: the blink rule keeps visibility false
            // and no flip can ever complete.
            report.error = Some(FlipModelError::NullAddress);
            self.last_error = report.error;
            return report;
        }
        if pitch_bytes == 0 || !pitch_bytes.is_multiple_of(4) {
            report.error = Some(FlipModelError::BadPitch);
            self.last_error = report.error;
            return report;
        }
        // C-23 back-pressure: never accept a flip the tracker cannot
        // hold. When every slot is non-terminal, refuse BEFORE the
        // chain queues anything, so the two layers cannot diverge
        // (the KMD maps the class to a DDI error status and retries
        // or fails the present; it never invents a completion).
        if self.flips.iter().all(|s| s.is_some()) && self.evictable_pos().is_none() {
            report.error = Some(FlipModelError::TrackerFull);
            self.last_error = report.error;
            self.tracker_full_refusals = self.tracker_full_refusals.saturating_add(1);
            return report;
        }
        // Ruling M5: the id is the flip-chain allocator's `flip_token`
        // carried on the event; this model never mints ids.
        let present_id = flip_token;
        let req = FlipRequest {
            present_id,
            address,
            segment,
            pitch_bytes,
            format,
        };
        match self.chain.queue_flip(req) {
            Ok(()) => {
                let flip = TrackedFlip {
                    present_id,
                    address,
                    is_flip: !mode_change,
                    state: FlipState::Pending,
                };
                self.push_flip(flip);
                report
            }
            Err(ChainError::Present(present_error)) => {
                report.error = Some(match present_error {
                    super::present_model::PresentError::BadSource => FlipModelError::BadSource,
                    super::present_model::PresentError::QueueFull => FlipModelError::QueueFull,
                    super::present_model::PresentError::NullAddress => FlipModelError::NullAddress,
                    super::present_model::PresentError::BadPitch => FlipModelError::BadPitch,
                    super::present_model::PresentError::OverlayUnsupported
                    | super::present_model::PresentError::NotVisible => FlipModelError::QueueFull,
                });
                self.last_error = report.error;
                report
            }
            Err(_) => {
                report.error = Some(FlipModelError::QueueFull);
                self.last_error = report.error;
                report
            }
        }
    }

    /// First terminal slot (`CompletedNotified` / `FailedHonest`),
    /// if any. Only terminal entries are ever evicted: both are
    /// counted (`completions_notified` / `failed_honest`) so recycling
    /// their slots loses no unaccounted outcome (C-23).
    fn evictable_pos(&self) -> Option<usize> {
        self.flips.iter().position(|s| {
            matches!(
                s,
                Some(f) if f.state == FlipState::CompletedNotified
                    || f.state == FlipState::FailedHonest
            )
        })
    }

    fn push_flip(&mut self, flip: TrackedFlip) {
        // Pack: shift out the oldest terminal entry when full.
        // `set_address` refuses with `TrackerFull` before queueing
        // when no terminal slot exists, so `evict` below always finds
        // one; the `if let` keeps this total without indexing even if
        // that ever changed (then the flip is simply not stored — the
        // chain already queued it, so callers must keep the pre-check).
        if self.flips.iter().all(|s| s.is_some()) {
            if let Some(evict) = self.evictable_pos() {
                // Compact the slot out (keep FIFO order of the rest).
                // `evict` is an enumerated in-bounds index, so both the
                // shift source and the tail clear are in bounds by
                // construction; no indexing is used.
                self.flips.copy_within(evict.saturating_add(1).., evict);
                if let Some(tail) = self.flips.iter_mut().last() {
                    *tail = None;
                }
            }
        }
        for slot in self.flips.iter_mut() {
            if slot.is_none() {
                *slot = Some(flip);
                return;
            }
        }
    }

    fn control_interrupt(&mut self, source: u32, enable: bool) -> StepReport {
        if source == VIDPN_SOURCE_ID {
            // Per the notify contract, enabled means the OS requires
            // reporting of every retrace; disabled means reporting is
            // not required but must resume on re-enable.
            self.vsync_enabled = enable;
            self.chain
                .control_interrupt(InterruptKind::CrtcVsync, enable);
        }
        // Nonzero source ids are recorded and programmed nowhere: the
        // single-path miniport has no head for them (the honest stall of
        // `docs/PRESENT_HANG_AUDIT.md` "No-scanout obligations").
        StepReport::NONE
    }

    /// G5-7 A1 / OQ-W1 R2 freshness gate, flip-scoped: a `Finished`
    /// snapshot authorizes at most one flip latch/retirement. `count`
    /// is the decoded `PRESENT_COUNT`. Returns false (stale) when it
    /// equals the last accepted record or is serial-older than a record
    /// already observed while a flip was pending; a retry of the newest
    /// observed (shed) record is fresh, so a shed retrace does not burn
    /// the only proof. Non-`Finished` snapshots are not this gate's
    /// business — they fall through to the chain, which sheds them as
    /// before.
    fn proof_is_fresh(&mut self, count: u8) -> bool {
        if !proof_count_fresh(count, self.last_accepted_count, self.last_seen_count) {
            return false;
        }
        if self.last_seen_count != Some(count) {
            self.last_seen_count = Some(count);
        }
        true
    }

    /// Whether a queued flip would latch/retire on the next retrace
    /// (`Pending` in the tracker; the chain's presenter queue holds
    /// exactly these). `LatchedAwaitingNotify` flips already consumed
    /// their proof and only need the notify.
    fn has_pending_flip(&self) -> bool {
        self.flips
            .iter()
            .flatten()
            .any(|f| f.state == FlipState::Pending)
    }

    /// Whether a chain plan retired a flip (`CompleteFlip` op). The
    /// accepted OQ-W1 baseline advances exactly when this is true (R2).
    fn plan_has_complete(plan: &super::vblank_notify_model::NotifyPlan) -> bool {
        let mut i = 0;
        while i < plan.len {
            if let Some(Some(NotifyOp::CompleteFlip { .. })) = plan.ops.get(i) {
                return true;
            }
            i += 1;
        }
        false
    }

    fn hardware_vblank(
        &mut self,
        head: u8,
        hw_address: u64,
        notifier_class: NotifierClass,
        notifier_words: &[u32],
    ) -> StepReport {
        // OQ-W1: claim the exact pending state for the chain's gate.
        // The chain's unset default is fail-closed, and the model knows
        // its tracker exactly; only an explicit false claims idle reuse.
        let pending = self.has_pending_flip();
        self.chain.set_flip_retire_pending(pending);
        let proof_count = match decode_notifier(notifier_class, notifier_words) {
            Ok(state) if state.status == NotifierStatus::Finished => Some(state.present_count),
            _ => None,
        };
        // A1 binding first, flip-scoped (OQ-W1/R2): a replay of the last
        // accepted record, or a count serial-older than one already
        // observed, sheds here and is counted, before the chain can
        // complete anything on evidence that predates this flip. A shed
        // retrace does not burn the proof: a retry of the newest
        // observed record stays fresh. Retraces with nothing queued
        // skip the gate so the last record keeps notifying.
        if pending {
            if let Some(count) = proof_count {
                if !self.proof_is_fresh(count) {
                    self.hw_vblank_shed = self.hw_vblank_shed.saturating_add(1);
                    self.stale_proof_shed = self.stale_proof_shed.saturating_add(1);
                    return StepReport::NONE;
                }
            }
        }
        match self
            .chain
            .hardware_vblank_proven(head, hw_address, notifier_class, notifier_words)
        {
            Ok(plan) => {
                self.hw_vblank_accepted = self.hw_vblank_accepted.saturating_add(1);
                // The accepted baseline advances only when the chain
                // actually retired a flip (R2), matching the chain's
                // `last_flip_proof_count`.
                if Self::plan_has_complete(&plan) {
                    if let Some(count) = proof_count {
                        self.last_accepted_count = Some(count);
                    }
                }
                self.apply_plan(&plan)
            }
            Err(chain_error) => {
                // The chain shed this retrace BEFORE any advance: flips
                // wait intact, counters frozen. Named, not silent.
                self.hw_vblank_shed = self.hw_vblank_shed.saturating_add(1);
                self.last_shed = Some(chain_error);
                StepReport::NONE
            }
        }
    }

    /// Route one accepted chain plan into flip bookkeeping. This is the
    /// differential seam: model counters are updated ONLY from the ops
    /// the chain emitted, so the property tests can assert equality with
    /// a recount of the plans themselves.
    fn apply_plan(&mut self, plan: &super::vblank_notify_model::NotifyPlan) -> StepReport {
        let mut report = StepReport::NONE;
        let mut notify_address: Option<u64> = None;
        // Pass 1: find the CRTC_VSYNC notify (at most one per plan).
        let mut i = 0;
        while i < plan.len {
            if let Some(Some(NotifyOp::NotifyInterrupt { kind, address, .. })) = plan.ops.get(i) {
                if *kind == InterruptKind::CrtcVsync {
                    notify_address = Some(*address);
                    report.notified = report.notified.saturating_add(1);
                    self.notify_emitted = self.notify_emitted.saturating_add(1);
                }
            }
            i += 1;
        }
        // Pass 2: complete/latch flips from the retire ops.
        let mut i = 0;
        while i < plan.len {
            if let Some(Some(NotifyOp::CompleteFlip {
                present_id,
                address,
            })) = plan.ops.get(i)
            {
                let os_sees_it = notify_address.is_some();
                if let Some(slot) = self.flips.iter_mut().find(|s| {
                    matches!(s, Some(f) if f.present_id == *present_id && f.address == *address)
                }) {
                    if let Some(f) = slot.as_mut() {
                        if f.state == FlipState::Pending || f.state == FlipState::LatchedAwaitingNotify {
                            if os_sees_it {
                                f.state = FlipState::CompletedNotified;
                                report.completed = report.completed.saturating_add(1);
                                self.completions_notified =
                                    self.completions_notified.saturating_add(1);
                            } else {
                                f.state = FlipState::LatchedAwaitingNotify;
                                report.latched = report.latched.saturating_add(1);
                                self.completions_latched_only =
                                    self.completions_latched_only.saturating_add(1);
                            }
                        }
                    }
                }
            }
            i += 1;
        }
        // A notify that carries the programmed address also completes
        // flips that latched on an earlier (reporting-disabled) retrace
        // with the same address: the contract reports the effective scan
        // address, and the effective address is what the OS waits on.
        if let Some(addr) = notify_address {
            for slot in self.flips.iter_mut() {
                if let Some(f) = slot.as_mut() {
                    if f.state == FlipState::LatchedAwaitingNotify && f.address == addr {
                        f.state = FlipState::CompletedNotified;
                        report.completed = report.completed.saturating_add(1);
                        self.completions_notified = self.completions_notified.saturating_add(1);
                    }
                }
            }
        }
        report
    }

    fn software_timer_tick(&mut self) -> StepReport {
        // Regression guard for R1 (`docs/PRESENT_HANG_AUDIT.md` F1): a
        // timer tick must not advance vblank, scanline, or any flip. The
        // chain's `software_tick` is a `&self` no-op by construction.
        let (v_before, tick_before) = self.chain.software_tick();
        self.software_ticks_ignored = self.software_ticks_ignored.saturating_add(1);
        let (v_after, tick_after) = self.chain.software_tick();
        debug_assert_eq!(v_before, v_after);
        debug_assert_eq!(tick_before, tick_after);
        StepReport::NONE
    }

    fn get_scan_line(&mut self) -> StepReport {
        let (line, in_vblank) = self.chain.scanline();
        self.scanline_queries = self.scanline_queries.saturating_add(1);
        if (line, in_vblank) == self.last_scanline {
            self.scanline_frozen_ticks = self.scanline_frozen_ticks.saturating_add(1);
        }
        self.last_scanline = (line, in_vblank);
        StepReport::NONE
    }

    fn tdr_tick(&mut self, elapsed_ms: u32) -> StepReport {
        if self.wait_verdict().held() {
            self.wait_held_ms = self.wait_held_ms.saturating_add(elapsed_ms);
            self.silent_ticks = self.silent_ticks.saturating_add(1);
        }
        StepReport::NONE
    }

    // -- Verdicts --------------------------------------------------------

    /// Held reason unless a hardware vblank completion can currently
    /// reach the OS (`None` when the path is open).
    fn completion_held_reason(&self) -> Option<HeldReason> {
        if !matches!(self.chain.source(), VblankSource::HardwareHead { head: 0 }) {
            return Some(HeldReason::NoSourceArmed);
        }
        if !self.chain.head_running(VIDPN_SOURCE_ID as u8) {
            return Some(HeldReason::HeadNotRunning);
        }
        if !self.vsync_enabled {
            return Some(HeldReason::InterruptsDisabled);
        }
        None
    }

    pub fn flip_outcome(&self, present_id: u64) -> Option<FlipOutcome> {
        let flip = self.flips.iter().find_map(|s| match s {
            Some(f) if f.present_id == present_id => Some(*f),
            _ => None,
        })?;
        Some(match flip.state {
            FlipState::CompletedNotified => FlipOutcome::CompletedNotified,
            FlipState::LatchedAwaitingNotify => FlipOutcome::LatchedAwaitingNotify,
            FlipState::FailedHonest => FlipOutcome::FailedHonest,
            FlipState::Pending => match self.completion_held_reason() {
                None => FlipOutcome::Completable,
                Some(reason) => FlipOutcome::Held(reason),
            },
        })
    }

    pub fn wait_verdict(&self) -> WaitVerdict {
        // The OS wait is open while any context flip can still complete
        // or is still awaited: `Pending` / `LatchedAwaitingNotify`.
        // `FailedHonest` is TERMINAL (G5-7 A8, aligned with the
        // flip-chain's `CompletionKind::FailedHonest` close): the reset
        // abandoned the wait, so it reports `AbandonedOnReset`, never a
        // silent hang — the KMD maps the terminal outcome to an OS-wait
        // failure. (`disarm` is the model's reset entry; distinct
        // TDR/stop/D3 DDI events are a follow-up once the KMD consult
        // order fixes which DDI maps to disarm.)
        let open = self.flips.iter().any(|s| {
            matches!(
                s,
                Some(f) if f.is_flip
                    && (f.state == FlipState::Pending
                        || f.state == FlipState::LatchedAwaitingNotify)
            )
        });
        let completable = open && self.completion_held_reason().is_none();
        if open && completable {
            WaitVerdict::Progressing
        } else if open {
            WaitVerdict::HeldSilentHang {
                reason: self
                    .completion_held_reason()
                    .unwrap_or(HeldReason::NoSourceArmed),
                held_ms: self.wait_held_ms,
            }
        } else {
            let failed = self
                .flips
                .iter()
                .flatten()
                .filter(|f| f.is_flip && f.state == FlipState::FailedHonest)
                .count() as u32;
            if failed > 0 {
                WaitVerdict::AbandonedOnReset { failed }
            } else {
                WaitVerdict::NoWaitOpen
            }
        }
    }

    // -- Queries ---------------------------------------------------------

    pub fn chain(&self) -> &VblankNotifyChain {
        &self.chain
    }

    pub fn flips(&self) -> &[Option<TrackedFlip>; MAX_TRACKED_FLIPS] {
        &self.flips
    }

    pub fn vsync_enabled(&self) -> bool {
        self.vsync_enabled
    }

    pub fn hw_vblank_accepted(&self) -> u32 {
        self.hw_vblank_accepted
    }

    pub fn hw_vblank_shed(&self) -> u32 {
        self.hw_vblank_shed
    }

    pub fn notify_emitted(&self) -> u32 {
        self.notify_emitted
    }

    pub fn completions_notified(&self) -> u32 {
        self.completions_notified
    }

    pub fn completions_latched_only(&self) -> u32 {
        self.completions_latched_only
    }

    pub fn failed_honest(&self) -> u32 {
        self.failed_honest
    }

    pub fn tracker_full_refusals(&self) -> u32 {
        self.tracker_full_refusals
    }

    pub fn stale_proof_shed(&self) -> u32 {
        self.stale_proof_shed
    }

    pub fn software_ticks_ignored(&self) -> u32 {
        self.software_ticks_ignored
    }

    pub fn scanline_queries(&self) -> u32 {
        self.scanline_queries
    }

    pub fn scanline_frozen_ticks(&self) -> u32 {
        self.scanline_frozen_ticks
    }

    pub fn last_shed(&self) -> Option<ChainError> {
        self.last_shed
    }

    pub fn last_error(&self) -> Option<FlipModelError> {
        self.last_error
    }

    pub fn silent_ticks(&self) -> u32 {
        self.silent_ticks
    }

    /// Last raster observed by a `GetScanLine` query (line, in_vblank).
    pub fn last_scanline(&self) -> (u32, bool) {
        self.last_scanline
    }

    pub fn wait_held_ms(&self) -> u32 {
        self.wait_held_ms
    }

    /// Stable byte encoding of the full model state (determinism
    /// checks). Four bytes per field-group, little-endian, in a fixed
    /// order; `out` truncation keeps it total.
    pub fn encode_state(&self, out: &mut [u8]) -> usize {
        let mut pos = 0usize;
        let push = |pos: &mut usize, v: u32, out: &mut [u8]| {
            if pos.saturating_add(4) <= out.len() {
                let b = v.to_le_bytes();
                for (dst, src) in out.iter_mut().skip(*pos).take(4).zip(b.iter()) {
                    *dst = *src;
                }
                *pos = pos.saturating_add(4);
            }
        };
        for slot in self.flips.iter() {
            match slot {
                Some(f) => {
                    let state_tag: u32 = match f.state {
                        FlipState::Pending => 0,
                        FlipState::LatchedAwaitingNotify => 1,
                        FlipState::CompletedNotified => 2,
                        FlipState::FailedHonest => 3,
                    };
                    push(&mut pos, state_tag, out);
                    push(&mut pos, f.present_id as u32, out);
                    push(&mut pos, (f.present_id >> 32) as u32, out);
                    push(&mut pos, f.address as u32, out);
                    push(&mut pos, (f.address >> 32) as u32, out);
                }
                None => push(&mut pos, u32::MAX, out),
            }
        }
        push(&mut pos, u32::from(self.vsync_enabled), out);
        push(&mut pos, self.hw_vblank_accepted, out);
        push(&mut pos, self.hw_vblank_shed, out);
        push(&mut pos, self.stale_proof_shed, out);
        push(
            &mut pos,
            self.last_seen_count.map_or(u32::MAX, u32::from),
            out,
        );
        push(&mut pos, self.notify_emitted, out);
        push(&mut pos, self.completions_notified, out);
        push(&mut pos, self.completions_latched_only, out);
        push(&mut pos, self.failed_honest, out);
        push(&mut pos, self.tracker_full_refusals, out);
        push(&mut pos, self.software_ticks_ignored, out);
        push(&mut pos, self.scanline_queries, out);
        push(&mut pos, self.scanline_frozen_ticks, out);
        push(&mut pos, self.wait_held_ms, out);
        push(&mut pos, self.silent_ticks, out);
        push(&mut pos, self.last_scanline.0, out);
        push(&mut pos, u32::from(self.last_scanline.1), out);
        push(&mut pos, self.chain.vblank(), out);
        push(&mut pos, self.chain.notified_vblank(), out);
        push(&mut pos, self.chain.storm_dropped() as u32, out);
        pos
    }
}

impl WaitVerdict {
    /// True when an open wait cannot complete in the current adapter
    /// state (the honest-stall family).
    pub const fn held(&self) -> bool {
        matches!(self, WaitVerdict::HeldSilentHang { .. })
    }
}

/// Convenience: a hardware vblank event with a `Finished` EVO UPDATE
/// completion-notifier record (the proof triple `hardware_vblank_proven`
/// wants: notifier + tracked address + retrace). `present_count`/`field`
/// ride the header word; the timestamp must not be the NVKMS invalid
/// markers.
pub const fn finished_notifier_record(present_count: u8) -> [u32; NOTIFIER_DWORDS] {
    // Status FINISHED (2) << 30 | present_count (7:0) | field bit 8.
    let header: u32 = 2u32 << 30 | (present_count as u32);
    // Timestamp 0x0000_0002_89ab_cdef (both halves valid per nvkms-sync.c).
    [header, 0, 0x89ab_cdef, 0x0000_0002]
}

#[cfg(test)]
#[path = "flip_completion_model/tests.rs"]
mod tests;
