//! Hardware-sourced vblank notify chain (pure, heap-free, no WDK types).
//!
//! Encodes the honest interim from `docs/PRESENT_HANG_AUDIT.md` as code,
//! extended with the hardware-sourced ISR->DPC chain from
//! `docs/VBLANK_HW_PATH.md`: a `NotifyInterrupt` is produced ONLY by a
//! real retrace from an armed AND running head (`arm_head` +
//! `set_head_running` from the latched `FE_CORE_HEAD_STATE` word).
//! `SoftwareTick` is explicitly ignored (counters stay frozen), so a
//! software timer can never become a fake-vblank source through this
//! module. Flip completion pairs ONLY when the hardware-latched address
//! matches (`hardware_vblank_latched` rejects a mismatch BEFORE any
//! counter advances; `report_hw_latch` is the post-hoc form).
//! `hardware_vblank_proven` (G5-4c, OQ-3) additionally requires the
//! EVO UPDATE completion-notifier snapshot to decode `Finished`:
//! with no address-readback register in open code, the latch is
//! proven by notifier + tracked address + retrace, never by one
//! read. OQ-W1 binds that record to the flips it proves: a retrace
//! that would latch/retire a queued flip must not replay the last
//! **accepted** `PRESENT_COUNT` nor be serial-older than a record
//! already **observed** while a flip was pending. A retry of the newest
//! observed (shed) record is allowed, so a shed address/timestamp/
//! storm gate does not burn the only proof (G5-7 R2). Retraces with
//! nothing to retire may reuse the last record, keeping CRTC_VSYNC
//! flowing between updates. A storm
//! guard sheds whole retraces once `STORM_LIMIT` notifies await the
//! DPC (`note_dpc_drained` resets it; `storm_dropped` stays sticky),
//! so a stalled DPC freezes counters instead of spamming the OS.
//! Head-to-source-to-target mapping is the single `head -> 0 -> 0x100`
//! path (`head_to_vidpn_source`, `target_for_source`).
//!
//! G6-11 (R1 flip fix): the proven path also carries the hardware
//! event timestamp (`hardware_vblank_proven_ts`): a backwards
//! timestamp rejects BEFORE anything advances, an accepted retrace
//! stamps its `NotifyInterrupt` op and re-anchors `scanline_at`
//! (monotonic, hardware-derived raster interpolation between
//! retraces), and every retired flip advances `completed_fence` —
//! the value the KMD reports for flip-token accounting. Legacy
//! entry points without a timestamp stamp the last anchored
//! timestamp (or 0 before the first): never a fabricated advancing
//! clock. The KMD keeps every WDK callback, BAR/MMIO access, and
//! ISR/DPC hookup (gate 5); this module decides the ordered notify
//! operations. It composes `present_model::Presenter` (flip queue,
//! blink rules, scanline math) and adds the source gate in front of
//! it. WDK numeric interrupt values live only in
//! `present_model::InterruptKind::wdk_type`, reused here.

use super::evo_notifier::{decode_notifier, NotifierClass, NotifierStatus};
use super::present_model::{
    FlipRequest, InterruptKind, PresentError, PresentOp, PresentPlan, Presenter,
};

/// Ops per `NotifyPlan` (small fixed array, no heap).
pub const MAX_NOTIFY_OPS: usize = 8;
/// EVO heads addressable by `arm_head` (head 0..3 recorded; the presenter
/// source stays 0 — single-source miniport, mapping documented, not probed).
pub const MAX_VBLANK_HEADS: u8 = 4;
/// VidPn target id for source 0 (`kernel-wddm/src/dxgk/kmdod/vsync.rs`
/// `TARGET_ID`, from the `KdEnum` ChildRelations dump: the single
/// `0 -> 0x100` path in `dxgk_ddi_is_supported_vid_pn`).
pub const VIDPN_TARGET_ID_SOURCE0: u32 = 0x100;
/// Undrained notifies tolerated before the storm guard sheds whole
/// retraces (see `note_dpc_drained`). A healthy DPC drains every
/// vblank, so this only trips when the DPC side is stalled.
pub const STORM_LIMIT: u32 = 8;

/// VidPn target id for a source. Only source 0 exists on this
/// single-source miniport (`0 -> 0x100`); anything else is `None`
/// (fail-closed: no invented target ids).
pub const fn target_for_source(source: u32) -> Option<u32> {
    match source {
        0 => Some(VIDPN_TARGET_ID_SOURCE0),
        _ => None,
    }
}

/// Where vblank may originate. `None` is the power-on state: every
/// `hardware_vblank` fails closed until a head is armed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VblankSource {
    None,
    HardwareHead { head: u8 },
}

/// Ordered ops the KMD performs for one hardware vblank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotifyOp {
    NotifyInterrupt {
        kind: InterruptKind,
        target_id: u32,
        address: u64,
        /// Hardware timestamp of the retrace that produced this op
        /// (G6-11): the `ts` given to `hardware_vblank_proven_ts`, or
        /// the last anchored timestamp on legacy entry points (0
        /// before the first timestamped retrace). Never a software
        /// timer's claim of a retrace — the op exists only because a
        /// hardware retrace was accepted.
        ts_ns: u64,
    },
    NotifyDpc,
    CompleteFlip {
        present_id: u64,
        address: u64,
    },
}

/// One vblank plan: fixed array + length, byte-encodable for determinism.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotifyPlan {
    pub ops: [Option<NotifyOp>; MAX_NOTIFY_OPS],
    pub len: usize,
}

impl NotifyPlan {
    pub const fn empty() -> Self {
        Self {
            ops: [None; MAX_NOTIFY_OPS],
            len: 0,
        }
    }

    pub fn push(&mut self, op: NotifyOp) -> Result<(), ChainError> {
        if self.len >= MAX_NOTIFY_OPS {
            return Err(ChainError::Present(PresentError::QueueFull));
        }
        match self.ops.get_mut(self.len) {
            Some(slot) => {
                *slot = Some(op);
                self.len += 1;
                Ok(())
            }
            None => Err(ChainError::Present(PresentError::QueueFull)),
        }
    }
}

/// Stable chain failures (NOT numeric NTSTATUS; the KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChainError {
    BadHead,
    NoVblankSource,
    HeadNotRunning,
    AddressMismatch,
    /// The EVO UPDATE completion notifier for this flip is not
    /// `Finished` (or its snapshot is torn/unreadable): the update
    /// carrying the address is not proven applied.
    UpdateNotComplete,
    /// The notifier proof is a replay of the last **accepted** record
    /// (the record that retired the previous flip), or is serial-older
    /// than a record already **observed** while a flip was pending
    /// (OQ-W1, the flip-scoped form of G5-7 A1). A retry of the newest
    /// observed but shed record is allowed (R2). Rejected BEFORE any
    /// counter advances or flip is consumed.
    StaleNotifier,
    /// A timestamped retrace arrived with a timestamp behind the
    /// last accepted anchor (G6-11): stale/torn evidence, rejected
    /// BEFORE any counter advances (frozen-state discipline, like
    /// `AddressMismatch`).
    NonMonotonicTimestamp,
    /// Timestamp 0 is the unset sentinel (A9): not valid evidence.
    InvalidTimestamp,
    Present(PresentError),
}

/// OQ-W1/R2 proof freshness with two serial baselines:
///
/// - `accepted`: the count of the last record that actually retired a
///   flip. An equal count here is a replay of that proof — stale.
/// - `observed`: the newest count seen while a flip was pending,
///   including records later shed by the address/timestamp/storm gates.
///   A count equal to `observed` is a retry of a shed record (R2: a
///   shed must not burn the only proof), so it is fresh; a count
///   serial-older than `observed` (distance >= 128) is stale. This
///   also keeps a long (>127) run of shed-but-genuine counts from
///   making the next genuine proof look old.
///
/// `None` accepted/observed accepts the first record of an epoch.
pub(crate) fn proof_count_fresh(count: u8, accepted: Option<u8>, observed: Option<u8>) -> bool {
    if accepted == Some(count) {
        return false;
    }
    match observed {
        None => true,
        Some(last) => count.wrapping_sub(last) < 128,
    }
}

/// Persistent `PRESENT_COUNT` serial baselines for one notifier
/// consumer (the OQ-W1 two-baseline rule, G5-7 Ruling 1).
///
/// `VblankNotifyChain` keeps its own baselines for the vblank proof.
/// This is the same rule for a second consumer (the CP-3 ack): sharing
/// one pair would let one consumer's acceptance hide a replay from the
/// other, so each consumer owns its epoch.
///
/// `accepted` is the count of the last record this consumer acted on;
/// an equal count is a replay. `observed` is the newest count seen,
/// including records not acted on: a retry of it stays fresh (R2), a
/// serial distance >= 128 is stale, and 255 -> 0 is forward.
///
/// `None`/`None` accepts the first record of an epoch: the ack phase
/// machine already proves a program is in flight, so this is the
/// first-record case, not a fail-open idle claim. `note_rearmed` is
/// the only reset.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PresentCountEpoch {
    accepted: Option<u8>,
    observed: Option<u8>,
}

impl PresentCountEpoch {
    pub const fn new() -> Self {
        Self {
            accepted: None,
            observed: None,
        }
    }

    /// Admit one decoded `PRESENT_COUNT`. `true` advances `observed`;
    /// `false` (a replay of `accepted`, or serial distance >= 128 from
    /// `observed`) leaves the epoch unchanged so the newest observed
    /// record stays retryable (R2).
    #[must_use]
    pub fn admit(&mut self, count: u8) -> bool {
        if !proof_count_fresh(count, self.accepted, self.observed) {
            return false;
        }
        self.observed = Some(count);
        true
    }

    /// The admitted record was consumed (acked): an equal later record
    /// is a replay.
    pub fn note_accepted(&mut self, count: u8) {
        self.accepted = Some(count);
        self.observed = Some(count);
    }

    /// New proof epoch (R1): the S1b re-arm may restart the hardware
    /// count at 0, so both baselines restart. Call exactly where the
    /// chain's `note_notifier_rearmed` is called.
    pub fn note_rearmed(&mut self) {
        self.accepted = None;
        self.observed = None;
    }
}

/// QPC counts -> monotonic ns from a fixed base (M3). Pure and total:
/// a zero frequency, a count before the base (a backwards sample), or a
/// base-equal count (which yields the unset value 0) is never wrapped into
/// a forward jump; the caller sheds 0 as invalid (A9). The conversion
/// saturates; it never wraps.
pub fn qpc_counts_to_ns(freq: u64, base: u64, now: u64) -> u64 {
    if freq == 0 {
        return 0;
    }
    let Some(delta) = now.checked_sub(base) else {
        return 0;
    };
    let whole = delta / freq;
    let rem = delta % freq;
    whole
        .saturating_mul(1_000_000_000)
        .saturating_add(rem.saturating_mul(1_000_000_000) / freq)
}

/// Read-only copy of every input the proven gate consults (G6-11 ISR
/// contract). The owned chain publishes one of these under the driver
/// lock; the lock-free ISR admission (`isr_handoff_model::isr_admit`)
/// decides on the copy and never touches the chain.
///
/// `expected_address == 0` means nothing is latched (fail closed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProofSnapshot {
    /// Armed head (the only head whose retraces can be proven).
    pub armed_head: Option<u8>,
    /// Whether the armed head is observed running.
    pub head_running: bool,
    /// Whether CRTC_VSYNC notification is enabled (presenter gate).
    pub vsync_enabled: bool,
    /// Address the next proven retrace must latch (pending head or
    /// programmed address, as `expected_latch_address`).
    pub expected_address: u64,
    /// The completion notifier decodes `Finished`.
    pub notifier_finished: bool,
    /// That `Finished` record is a fresh proof (OQ-W1/R2): not the
    /// last accepted record, and not serial-older than one already
    /// observed while a flip was pending. Only consulted when
    /// `flip_retire_pending` is true; retraces with nothing to retire
    /// may reuse the last record.
    pub notifier_count_fresh: bool,
    /// A queued flip would latch/retire on this retrace. The kernel
    /// path sets this from `FlipChain::head_queued()` (OQ-W1 seat
    /// note); an **unset feed is fail-closed (`true`)** so a half-landed
    /// or regressed stack sheds a replayed record instead of admitting
    /// it for a real queued flip. Only an explicit idle claim is false.
    pub flip_retire_pending: bool,
    /// Current notifier-binding generation (G5-7 Ruling 4): the live
    /// binding's monotonic `u64` generation, or 0 while unbound. Never
    /// resets and never reuses a value, so an in-flight ISR admit
    /// captured under an older generation must not retire a flip after
    /// a withdraw/rebind (even at the same PA).
    pub binding_generation: u64,
}

/// The chain: source gate in front of a `Presenter`.
#[derive(Clone, Copy, Debug)]
pub struct VblankNotifyChain {
    presenter: Presenter,
    source: VblankSource,
    /// `presenter.vblank` at the last emitted `NotifyInterrupt`.
    notified_vblank: u32,
    /// Per-head running flag: the KMD sets it from the latched
    /// `FE_CORE_HEAD_STATE` word (`OPERATING_MODE == AWAKE`, see
    /// `irq_demux_model::head_state_is_awake`). A vblank from a head
    /// that is not running fails closed (`HeadNotRunning`) even when
    /// that head is armed: `CRTC_VSYNC` is emitted ONLY after the
    /// head is running.
    head_running: [bool; MAX_VBLANK_HEADS as usize],
    /// Notifies emitted since the last `note_dpc_drained`.
    pending_notifies: u32,
    /// Retraces shed by the storm guard (sticky; never cleared by
    /// `note_dpc_drained`, only by constructing a new chain).
    storm_dropped: u64,
    /// Timestamp anchor of the last ACCEPTED timestamped retrace
    /// (G6-11). `None` until the first `hardware_vblank_proven_ts`
    /// accepts; cleared by `disarm` (a re-armed head re-anchors on
    /// its first retrace). Storm-shed retraces never move it.
    last_hw_ts_ns: Option<u64>,
    /// `PRESENT_COUNT` of the newest `Finished` record **accepted**
    /// (a flip actually latched/retired) for OQ-W1. A record equal to
    /// this is a replay of that proof and is stale. Shed retraces do
    /// not move it (R2: a shed must not burn the only proof).
    last_flip_proof_count: Option<u8>,
    /// `PRESENT_COUNT` of the newest `Finished` record **observed**
    /// while a flip was pending, including records later shed by the
    /// address/timestamp/storm gates (R2). A retry of the newest
    /// observed record is fresh; a count serial-older than this is
    /// stale (and a >127 shed gap cannot false-stale the next genuine
    /// proof). Cleared with the accepted baseline on `arm_head` /
    /// `note_notifier_rearmed`.
    last_observed_proof_count: Option<u8>,
    /// Present id of the last retired flip (G6-11 fence): advances
    /// only when a `CompleteFlip` op is emitted, in latch order.
    /// Sticky across `disarm` (a fence must never go backwards);
    /// 0 before any retire.
    completed_present_id: u64,
    /// The single proof address source (A2): the flip-chain HEAD token's
    /// address when a flip is queued, else the latest tracked address. The
    /// kernel sets it on every head change; `None` falls back to the
    /// presenter-derived expectation (presenter-only callers and tests).
    head_latch_override: Option<u64>,
    /// Kernel path override for [`Self::presenter_has_pending_flip`]
    /// (OQ-W1): the KMD's queued flips live in `FlipChain`, not this
    /// chain's presenter, so the seat surfaces `head_queued()` here
    /// before publishing/replaying. `None` (no feed yet) is
    /// **fail-closed**: the serial rule applies. Only `Some(false)`
    /// claims idle reuse; the pure model sets the exact truth on every
    /// proof.
    flip_retire_pending_override: Option<bool>,
    /// Monotonic binding generation counter (G5-7 Ruling 4): the last
    /// generation issued by `note_notifier_bound`. 0 only before the
    /// first bind; never reset by unbind/rearm (only chain recreation
    /// restarts it), never wraps (bind at `u64::MAX` is refused).
    binding_generation_counter: u64,
    /// Whether a binding is currently live. The snapshot/ring currency
    /// view is `current_binding_generation()` (counter while active,
    /// else 0); unbind clears only this flag, never the counter.
    binding_active: bool,
}

impl VblankNotifyChain {
    pub const fn new(target_id: u32, htotal: u32, vtotal: u32, vactive: u32) -> Self {
        Self {
            presenter: Presenter::new(target_id, htotal, vtotal, vactive),
            source: VblankSource::None,
            notified_vblank: 0,
            head_running: [false; MAX_VBLANK_HEADS as usize],
            pending_notifies: 0,
            storm_dropped: 0,
            last_hw_ts_ns: None,
            last_flip_proof_count: None,
            last_observed_proof_count: None,
            completed_present_id: 0,
            head_latch_override: None,
            flip_retire_pending_override: None,
            binding_generation_counter: 0,
            binding_active: false,
        }
    }

    /// Set the proof address source (A2). The kernel passes the flip-chain
    /// head's address when a flip is queued, else the tracked address; a
    /// stale or other-token address is then refused by the gate
    /// (`AddressMismatch`) instead of being proven.
    pub fn set_head_latch_address(&mut self, addr: Option<u64>) {
        self.head_latch_override = addr;
    }

    /// Kernel path (OQ-W1): surface `FlipChain::head_queued()` so the
    /// flip-scoped freshness rule applies to flips the kernel completes
    /// through `FlipChain`, whose queue is not this chain's presenter.
    /// The seat calls this on every publish/replay. An unset value is
    /// fail-closed (treated as pending); the pure model and its tests
    /// set the exact truth, including an explicit `false` for idle.
    pub fn set_flip_retire_pending(&mut self, pending: bool) {
        self.flip_retire_pending_override = Some(pending);
    }

    /// S1b per-flip re-arm hook (OQ-W1/R1): the executor resets and
    /// re-programs the completion record before each flip's UPDATE, so
    /// the previous epoch's `PRESENT_COUNT` is no longer comparable
    /// (the record may restart at 0). Clears both serial baselines but
    /// keeps the pending override, the timestamp anchor, and the
    /// completed fence. A no-op when the record is not re-armed; the
    /// S1b seat must call it exactly once per re-arm, before the
    /// UPDATE kick. Never touches the binding generation (Ruling 4):
    /// re-arm resets only the PRESENT_COUNT serial baselines.
    pub fn note_notifier_rearmed(&mut self) {
        self.last_flip_proof_count = None;
        self.last_observed_proof_count = None;
    }

    /// Issue the next binding generation (G5-7 Ruling 4): call on every
    /// bind and on **same-PA rebind** (the context/record identity
    /// changed even if the address did not). Returns the new `u64`
    /// generation (1, 2, 3, ...; never reset, never reused). At
    /// `u64::MAX` the bind is refused fail-closed: returns 0 and leaves
    /// the chain unbound (no wrap, no skip-to-1 reuse). An in-flight
    /// ISR admit captured under an older generation must be rejected
    /// at the DPC replay (`isr_handoff_model::binding_is_current`).
    pub fn note_notifier_bound(&mut self) -> u64 {
        match self.binding_generation_counter.checked_add(1) {
            Some(next) => {
                self.binding_generation_counter = next;
                self.binding_active = true;
                // A new binding invalidates the serial proof epoch too:
                // the record/base changed, so old counts are not
                // comparable. Keep the pending override (the caller's
                // claim is independent).
                self.note_notifier_rearmed();
                next
            }
            None => {
                // Exhausted: refuse fail-closed, never wrap/reuse.
                self.binding_active = false;
                0
            }
        }
    }

    /// Unbind the notifier (or stop/TDR/restart): the binding goes
    /// inactive (current generation 0), so the published snapshot
    /// fails `isr_admit` and every in-flight entry is stale. The
    /// generation counter is deliberately NOT reset (Ruling 4): the
    /// next bind issues a fresh generation above every prior one, so
    /// a stale same-PA ring entry can never match again. Serial
    /// baselines are cleared; the pending override and fence are
    /// preserved.
    pub fn note_notifier_unbound(&mut self) {
        self.binding_active = false;
        self.note_notifier_rearmed();
    }

    /// Last issued binding generation: 0 only before the first bind;
    /// retained across unbind (never resets except chain recreation).
    pub const fn binding_generation(&self) -> u64 {
        self.binding_generation_counter
    }

    /// The live binding's generation, or 0 while unbound. This is the
    /// currency view carried by `ProofSnapshot`, the handoff ring, and
    /// the seqlock.
    pub const fn current_binding_generation(&self) -> u64 {
        if self.binding_active {
            self.binding_generation_counter
        } else {
            0
        }
    }

    /// Legacy compatibility alias: the current generation truncated to
    /// `u32` (0 while unbound). Deprecated (Ruling 4): generations past
    /// `u32::MAX` alias/truncate here; new sites must use
    /// [`Self::current_binding_generation`] (full `u64`).
    pub fn notifier_binding_epoch(&self) -> u32 {
        self.current_binding_generation() as u32
    }

    /// Arm a hardware head as the vblank source. Rejects heads the
    /// hardware has no routing for; the head starts NOT running (the
    /// KMD must observe `AWAKE` via `set_head_running` before any
    /// vblank notifies). Does not enable interrupts (that is
    /// `control_interrupt`, tracked separately like the OS drives it).
    pub fn arm_head(&mut self, head: u8) -> Result<(), ChainError> {
        if head >= MAX_VBLANK_HEADS {
            return Err(ChainError::BadHead);
        }
        self.source = VblankSource::HardwareHead { head };
        if let Some(slot) = self.head_running.get_mut(head as usize) {
            *slot = false;
        }
        // A re-armed head starts a new proof epoch: the executor
        // re-arms/re-programs the completion record, so the previous
        // epoch's counts are no longer comparable (OQ-W1).
        self.last_flip_proof_count = None;
        self.last_observed_proof_count = None;
        self.flip_retire_pending_override = None;
        Ok(())
    }

    pub fn disarm(&mut self) {
        self.source = VblankSource::None;
        self.head_running = [false; MAX_VBLANK_HEADS as usize];
        self.pending_notifies = 0;
        // The raster anchor belongs to the armed head's retraces; a
        // re-armed head re-anchors on its first accepted retrace.
        // The completed fence deliberately survives (never backwards).
        self.last_hw_ts_ns = None;
    }

    pub fn source(&self) -> VblankSource {
        self.source
    }

    /// Whether CRTC_VSYNC notification is currently enabled (read-only).
    pub fn vsync_enabled(&self) -> bool {
        self.presenter.vsync_enabled
    }

    /// Address the next proven retrace must latch (read-only).
    pub fn expected_address(&self) -> u64 {
        self.expected_latch_address()
    }

    /// Read-only copy of every proven-gate input (see [`ProofSnapshot`]).
    /// `class` and `words` are the current completion-notifier snapshot.
    pub fn proof_snapshot(&self, class: NotifierClass, words: &[u32]) -> ProofSnapshot {
        let armed_head = match self.source {
            VblankSource::HardwareHead { head } => Some(head),
            VblankSource::None => None,
        };
        let head_running = match armed_head {
            Some(h) => self.head_running(h),
            None => false,
        };
        let decoded = decode_notifier(class, words).ok();
        let notifier_finished = matches!(
            decoded,
            Some(state) if state.status == NotifierStatus::Finished
        );
        let notifier_count_fresh = match decoded {
            Some(state) if state.status == NotifierStatus::Finished => proof_count_fresh(
                state.present_count,
                self.last_flip_proof_count,
                self.last_observed_proof_count,
            ),
            _ => false,
        };
        ProofSnapshot {
            armed_head,
            head_running,
            vsync_enabled: self.presenter.vsync_enabled,
            expected_address: self.expected_latch_address(),
            notifier_finished,
            notifier_count_fresh,
            flip_retire_pending: self.presenter_has_pending_flip(),
            binding_generation: self.current_binding_generation(),
        }
    }

    /// Whether this retrace would latch/retire a queued flip. The
    /// **fail-closed default is `true`** (KMD lead defense in depth):
    /// only an explicit claim of idle (`set_flip_retire_pending(false)`,
    /// made by the pure model when no flip is `Pending`) may reuse the
    /// last record. An unfed kernel path therefore applies the serial
    /// rule (shedding replayed records) instead of silently admitting a
    /// stale `Finished` for a real flip; the feed then sets the exact
    /// truth on every publish/replay.
    fn presenter_has_pending_flip(&self) -> bool {
        self.flip_retire_pending_override.unwrap_or(true)
    }

    /// Record the head's running state from the latched CORE state
    /// word. The KMD calls this from the ISR/DPC path with
    /// `irq_demux_model::head_state_is_awake` of the head's
    /// `FE_CORE_HEAD_STATE` latch; a head that stops driving (mode
    /// tear-down, head sleep) must be marked not running so its
    /// vblanks fail closed instead of notifying.
    pub fn set_head_running(&mut self, head: u8, running: bool) -> Result<(), ChainError> {
        if head >= MAX_VBLANK_HEADS {
            return Err(ChainError::BadHead);
        }
        match self.head_running.get_mut(head as usize) {
            Some(slot) => {
                *slot = running;
                Ok(())
            }
            None => Err(ChainError::BadHead),
        }
    }

    pub fn head_running(&self, head: u8) -> bool {
        match self.head_running.get(head as usize) {
            Some(running) => *running,
            None => false,
        }
    }

    /// VidPn source id driven by a head on this single-source
    /// miniport: the armed head drives source 0, every other head
    /// maps to nothing (fail-closed until a multi-source miniport
    /// exists). Combined with `target_for_source`, this is the full
    /// `head -> VidPnSourceId -> VidPnTargetId` mapping for the
    /// `CRTC_VSYNC` notify (`DxgkCbNotifyInterrupt` takes the target
    /// id; the source id selects the presenter queue).
    pub fn head_to_vidpn_source(&self, head: u8) -> Option<u32> {
        match self.source {
            VblankSource::HardwareHead { head: armed } if armed == head => Some(0),
            _ => None,
        }
    }

    /// Mirror of the OS `ControlInterrupt` enable (single plane, one
    /// queued flip enforced inside the presenter).
    pub fn control_interrupt(&mut self, kind: InterruptKind, enable: bool) {
        self.presenter.control_interrupt(kind, enable);
    }

    /// Queue one flip (single plane enforced inside the presenter).
    pub fn queue_flip(&mut self, req: FlipRequest) -> Result<(), ChainError> {
        self.presenter
            .request_flip(0, req, 1)
            .map_err(ChainError::Present)
    }

    /// Software-track the address a mode program (or
    /// `SetVidPnSourceAddress` without a flip token) latched into
    /// the DAC — the address later proven-retrace checks compare
    /// against (`expected_latch_address`). Source 0 only (the
    /// presenter enforces it); pure bookkeeping, programs nothing.
    pub fn latch_address(&mut self, segment: u32, address: u64) -> Result<(), ChainError> {
        self.presenter
            .latch_address(0, segment, address)
            .map_err(ChainError::Present)
    }

    /// Visibility follows the blink rule (never visible without a
    /// programmed address) enforced inside the presenter.
    pub fn set_visibility(&mut self, visible: bool) -> Result<(), ChainError> {
        self.presenter
            .set_visibility(0, visible)
            .map_err(ChainError::Present)
    }

    fn programmed_address(&self) -> u64 {
        match self.presenter.sources.first() {
            Some(s) => s.programmed_address,
            None => 0,
        }
    }

    /// Address the next `on_vblank` would latch: the head of the
    /// pending queue when one waits, else the programmed address.
    fn expected_latch_address(&self) -> u64 {
        if let Some(addr) = self.head_latch_override {
            return addr;
        }
        match self.presenter.sources.first() {
            Some(s) if s.pending_len > 0 => match s.pending.first() {
                Some(Some(req)) => req.address,
                _ => s.programmed_address,
            },
            Some(s) => s.programmed_address,
            None => 0,
        }
    }

    /// Gate-5 ISR hook, pure half: the KMD passes the address its ISR
    /// latched from hardware. A mismatch is a stale/torn latch — reject it
    /// instead of completing a flip against the wrong frame.
    pub fn report_hw_latch(&self, hw_address: u64) -> Result<(), ChainError> {
        if hw_address != self.programmed_address() {
            return Err(ChainError::AddressMismatch);
        }
        Ok(())
    }

    /// Shared source/running gates for both vblank entry points.
    fn check_head(&self, head: u8) -> Result<(), ChainError> {
        match self.source {
            VblankSource::HardwareHead { head: armed } if armed == head => {}
            _ => return Err(ChainError::NoVblankSource),
        }
        if !self.head_running(head) {
            return Err(ChainError::HeadNotRunning);
        }
        Ok(())
    }

    /// Map one presenter plan to chain ops. `NotifyInterrupt` carries
    /// the latched address (post-latch programmed address, which the
    /// latched entry point has already proven equal to the hardware
    /// latch). Returns whether a `NotifyInterrupt` was emitted so the
    /// storm guard can count it.
    fn map_plan(
        &mut self,
        plan: &PresentPlan,
        ts: Option<u64>,
    ) -> Result<(NotifyPlan, bool), ChainError> {
        let mut out = NotifyPlan::empty();
        let mut notified = false;
        let address = self.programmed_address();
        // Timestamped retraces stamp their own `ts`; legacy entry
        // points stamp the last anchor (0 before the first), never a
        // fabricated advancing clock.
        let stamp = ts.or(self.last_hw_ts_ns).unwrap_or(0);
        let mut i = 0;
        while i < plan.len {
            match plan.ops.get(i) {
                Some(Some(PresentOp::NotifyVsync {
                    target_id,
                    address: _,
                })) => {
                    out.push(NotifyOp::NotifyInterrupt {
                        kind: self.presenter.interrupt,
                        target_id: *target_id,
                        address,
                        ts_ns: stamp,
                    })?;
                    self.notified_vblank = self.presenter.vblank;
                    notified = true;
                }
                Some(Some(PresentOp::NotifyDpc)) => {
                    out.push(NotifyOp::NotifyDpc)?;
                }
                // Hardware programming belongs to gate 5: the chain records
                // the latched address in `address` but never emits it.
                Some(Some(PresentOp::ProgramScanout { .. })) => {}
                Some(Some(PresentOp::RetireFlip { present_id })) => {
                    self.completed_present_id = *present_id;
                    out.push(NotifyOp::CompleteFlip {
                        present_id: *present_id,
                        address,
                    })?;
                }
                _ => break,
            }
            i += 1;
        }
        Ok((out, notified))
    }

    /// Storm-guard shed decision: when interrupts are enabled and
    /// `STORM_LIMIT` notifies are already awaiting the DPC, this
    /// retrace is shed whole (counters frozen, `storm_dropped`
    /// incremented, empty plan). Shedding freezes nothing but this
    /// chain's counters — the hardware keeps running and the ISR
    /// keeps acking — and pending flips wait intact for the next
    /// drained vblank instead of completing against a torn state.
    fn shed_storm(&mut self) -> bool {
        if self.presenter.vsync_enabled && self.pending_notifies >= STORM_LIMIT {
            self.storm_dropped = self.storm_dropped.saturating_add(1);
            return true;
        }
        false
    }

    /// One real retrace from the armed head. Advances the monotonic vblank
    /// counter and latches at most one flip (presenter rules); emits
    /// `NotifyInterrupt` + `NotifyDpc` exactly when interrupts are enabled,
    /// and `CompleteFlip` for the latched flip with the latched address.
    /// Fails closed when disarmed, when the head does not match, or when
    /// the head is not running. Uses the model's latch (offline
    /// rehearsal); the KMD fast path uses `hardware_vblank_latched`
    /// with the ISR-latched address instead.
    pub fn hardware_vblank(&mut self, head: u8) -> Result<NotifyPlan, ChainError> {
        self.hardware_vblank_inner(head, None, None, None)
    }

    /// Gate-5 KMD fast path: one real retrace with the ISR-latched
    /// scanout address. The `CRTC_VSYNC` PhysicalAddress contract is
    /// enforced up front — the hardware latch must equal the address
    /// this retrace would program — so a stale/torn latch rejects
    /// with `AddressMismatch` BEFORE any counter advances, any flip
    /// is consumed, or any notify is emitted. On success the emitted
    /// `NotifyInterrupt`/`CompleteFlip` addresses are the proven
    /// hardware address (equal to the post-latch programmed address
    /// by the check above).
    pub fn hardware_vblank_latched(
        &mut self,
        head: u8,
        hw_address: u64,
    ) -> Result<NotifyPlan, ChainError> {
        self.hardware_vblank_inner(head, Some(hw_address), None, None)
    }

    /// Gate-5 proven latch (OQ-3 resolution, G5-4c): no surveyed
    /// open source provides a surface-address readback register, so
    /// the latch is proven by three facts instead of one read —
    /// (1) the notifier snapshot decodes `Finished` (the EVO
    /// interlocked UPDATE carrying the address was consumed by
    /// hardware; `evo_notifier::decode_notifier`), (2) the address
    /// equals the expected latch (software-tracked program, as both
    /// nvkms and nouveau track the current surface in software),
    /// (3) this retrace's `LAST_DATA` vblank arrived after the
    /// submission (timing anchor; the caller only invokes this from
    /// the `DisplayHeadVblank` DPC path). Any other notifier status,
    /// torn snapshot, or address mismatch rejects with
    /// `UpdateNotComplete`/`AddressMismatch` BEFORE any counter
    /// advances or flip is consumed. `notifier_words` is the raw
    /// 16-byte completion record the KMD snapshot from the armed
    /// slot; decoding inside (never trusting a caller claim) keeps
    /// the proof at the model boundary.
    pub fn hardware_vblank_proven(
        &mut self,
        head: u8,
        hw_address: u64,
        notifier_class: NotifierClass,
        notifier_words: &[u32],
    ) -> Result<NotifyPlan, ChainError> {
        self.hardware_vblank_inner(
            head,
            Some(hw_address),
            Some((notifier_class, notifier_words)),
            None,
        )
    }

    /// Timestamped proven latch (G6-11, the gate-5/6 KMD path): as
    /// `hardware_vblank_proven`, plus the retrace's hardware
    /// timestamp `ts` (monotonic counter units of the caller's
    /// choice — QPC counts in the KMD). A `ts` behind the last
    /// accepted anchor rejects with `NonMonotonicTimestamp` BEFORE
    /// any counter advances or flip is consumed (frozen-state
    /// discipline, like the address check); an accepted retrace
    /// stamps its `NotifyInterrupt` op with `ts` and re-anchors
    /// `scanline_at`. Storm-shed retraces do not move the anchor.
    pub fn hardware_vblank_proven_ts(
        &mut self,
        head: u8,
        hw_address: u64,
        notifier_class: NotifierClass,
        notifier_words: &[u32],
        ts_ns: u64,
    ) -> Result<NotifyPlan, ChainError> {
        self.hardware_vblank_inner(
            head,
            Some(hw_address),
            Some((notifier_class, notifier_words)),
            Some(ts_ns),
        )
    }

    /// Shared gated core of every hardware-vblank entry point. All
    /// rejections happen BEFORE the presenter advances: head/source
    /// gate, notifier proof (when given), OQ-W1 flip-scoped freshness
    /// (when a flip would retire), address match (when given),
    /// timestamp monotonicity (when given). The storm shed returns an
    /// empty plan without touching the anchor or the proof baseline.
    fn hardware_vblank_inner(
        &mut self,
        head: u8,
        hw_address: Option<u64>,
        proof: Option<(NotifierClass, &[u32])>,
        ts: Option<u64>,
    ) -> Result<NotifyPlan, ChainError> {
        self.check_head(head)?;
        let flip_pending = self.presenter_has_pending_flip();
        let proof_count = if let Some((class, words)) = proof {
            match decode_notifier(class, words) {
                Ok(state) if state.status == NotifierStatus::Finished => Some(state.present_count),
                _ => return Err(ChainError::UpdateNotComplete),
            }
        } else {
            None
        };
        // OQ-W1/R2: a retrace that would latch/retire a queued flip must
        // not replay the last accepted proof, nor present a record
        // serial-older than one already observed. A retry of the newest
        // observed (shed) record is allowed, so a shed retrace does not
        // burn the only proof. The observed baseline advances on every
        // fresh record (including sheds); the accepted baseline advances
        // only when the chain accepts the retrace below (R2).
        if let Some(count) = proof_count {
            if flip_pending {
                if !proof_count_fresh(
                    count,
                    self.last_flip_proof_count,
                    self.last_observed_proof_count,
                ) {
                    return Err(ChainError::StaleNotifier);
                }
                if self.last_observed_proof_count != Some(count) {
                    self.last_observed_proof_count = Some(count);
                }
            }
        }
        if let Some(addr) = hw_address {
            if addr != self.expected_latch_address() {
                return Err(ChainError::AddressMismatch);
            }
        }
        if let Some(ts) = ts {
            // A9: 0 is the unset sentinel, never valid evidence.
            if ts == 0 {
                return Err(ChainError::InvalidTimestamp);
            }
            // A3: timestamps are strictly increasing. An equal timestamp is
            // a duplicate of a vblank already consumed; it is refused (and
            // counted by the caller), never replayed into a second flip.
            if let Some(last) = self.last_hw_ts_ns {
                if ts <= last {
                    return Err(ChainError::NonMonotonicTimestamp);
                }
            }
        }
        if self.shed_storm() {
            return Ok(NotifyPlan::empty());
        }
        let plan = self.presenter.on_vblank(0).map_err(ChainError::Present)?;
        let (out, notified) = self.map_plan(&plan, ts)?;
        if notified {
            self.pending_notifies = self.pending_notifies.saturating_add(1);
        }
        // R2: only an accepted retrace advances the accepted baseline; a
        // shed (address/timestamp/storm) leaves it unchanged so the same
        // record stays retryable. In the kernel path the FlipChain retires
        // the flip after this acceptance (the chain's own presenter is
        // empty), so acceptance — not a local CompleteFlip — is the proof
        // consumption point.
        if flip_pending {
            if let Some(count) = proof_count {
                self.last_flip_proof_count = Some(count);
            }
        }
        if let Some(ts) = ts {
            self.last_hw_ts_ns = Some(ts);
        }
        Ok(out)
    }

    /// DPC-side drain marker: the KMD calls this after its DPC has
    /// drained the completions and queued the OS notify for the last
    /// emitted plan. Resets the storm-guard counter; the sticky
    /// `storm_dropped` is deliberately NOT cleared.
    pub fn note_dpc_drained(&mut self) {
        self.pending_notifies = 0;
    }

    pub fn pending_notifies(&self) -> u32 {
        self.pending_notifies
    }

    pub fn storm_dropped(&self) -> u64 {
        self.storm_dropped
    }

    /// A software timer tick. Deliberately a no-op returning the frozen
    /// counters: timers must never advance vblank or scanline state, so no
    /// fake-vblank source can flow through this module. Takes `&self` to
    /// prove no mutation at the type level.
    pub fn software_tick(&self) -> (u32, u64) {
        (self.presenter.vblank, self.presenter.tick)
    }

    pub fn scanline(&self) -> (u32, bool) {
        self.presenter.scanline()
    }

    /// Hardware-anchored raster at `now_ts` (G6-11): interpolates
    /// the beam position between accepted retraces from the last
    /// anchor (`last_hw_ts_ns`, the START of vertical blanking, line
    /// `vactive`) at `frame_period_ns` per frame. `now_ts` must use
    /// the same monotonic units as the `ts` given to
    /// `hardware_vblank_proven_ts`; `frame_period_ns` is the mode's
    /// frame period in those units. Returns `None` before the first
    /// accepted timestamped retrace, for a zero period, or for a
    /// backwards `now_ts` — callers fall back to `scanline()` then.
    /// Successive calls with non-decreasing `now_ts` never move the
    /// unwrapped position backwards (monotonic by construction).
    pub fn scanline_at(&self, now_ts_ns: u64, frame_period_ns: u64) -> Option<(u32, bool)> {
        let anchor = self.last_hw_ts_ns?;
        if frame_period_ns == 0 || self.presenter.vtotal == 0 {
            return None;
        }
        let elapsed = now_ts_ns.checked_sub(anchor)?;
        let into_frame = elapsed as u128 * self.presenter.vtotal as u128 / frame_period_ns as u128;
        let line128 = (self.presenter.vactive as u128 + into_frame) % self.presenter.vtotal as u128;
        let line = line128 as u32;
        Some((line, line >= self.presenter.vactive))
    }

    /// Timestamp anchor of the last accepted timestamped retrace
    /// (`None` before the first, or after `disarm`).
    pub fn last_hw_ts_ns(&self) -> Option<u64> {
        self.last_hw_ts_ns
    }

    /// Present id of the last retired flip: the flip fence the KMD
    /// reports for flip-token accounting (G6-11). Advances only
    /// when a `CompleteFlip` op is emitted; 0 before any retire;
    /// never goes backwards, including across `disarm`.
    pub fn last_retired_present_id(&self) -> u64 {
        self.completed_present_id
    }

    /// `PRESENT_COUNT` of the newest record consumed while a flip was
    /// pending (OQ-W1); `None` before the first such record or after
    /// `arm_head`.
    pub fn last_flip_proof_count(&self) -> Option<u8> {
        self.last_flip_proof_count
    }

    pub fn vblank(&self) -> u32 {
        self.presenter.vblank
    }

    pub fn notified_vblank(&self) -> u32 {
        self.notified_vblank
    }
}

/// Stable byte encoding of a notify plan (determinism checks). Four words
/// per op; interrupt addresses above 4 GiB are truncated to the low word
/// (test vectors stay below it; the KMD uses the full `u64`). The G6-11
/// timestamp is likewise excluded (lossy test encoding, like the address
/// high word); determinism checks compare encodings of identical inputs.
pub fn encode_notify_plan(plan: &NotifyPlan, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < plan.len {
        let op = match plan.ops.get(i) {
            Some(Some(o)) => *o,
            _ => break,
        };
        let (tag, a, b, c) = op_code(&op);
        pos = push_u32(out, pos, tag);
        pos = push_u32(out, pos, a);
        pos = push_u32(out, pos, b);
        pos = push_u32(out, pos, c);
        i += 1;
    }
    pos
}

fn op_code(op: &NotifyOp) -> (u32, u32, u32, u32) {
    match *op {
        NotifyOp::NotifyInterrupt {
            kind,
            target_id,
            address,
            ts_ns: _,
        } => (1, kind.wdk_type(), target_id, address as u32),
        NotifyOp::NotifyDpc => (2, 0, 0, 0),
        NotifyOp::CompleteFlip {
            present_id,
            address,
        } => (3, present_id as u32, address as u32, 0),
    }
}

fn push_u32(out: &mut [u8], pos: usize, v: u32) -> usize {
    if pos.saturating_add(4) > out.len() {
        return pos;
    }
    match out.get_mut(pos..pos + 4) {
        Some(slot) => {
            let b = v.to_le_bytes();
            slot[0] = b[0];
            slot[1] = b[1];
            slot[2] = b[2];
            slot[3] = b[3];
            pos + 4
        }
        None => pos,
    }
}

#[cfg(test)]
#[path = "vblank_notify_model/tests.rs"]
mod tests;
