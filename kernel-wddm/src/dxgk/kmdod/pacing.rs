//! Frame-pacing shadow seat (P1–P8, spec §2.7).
//!
//! `PacingSeat` lives inside `VblankChainState` (plain field, same
//! `state_lock` concurrency domain as `flip_chain`) and computes the
//! pure-model frame-statistics decision in the KMD as a **shadow**:
//! it records on-change klog evidence only and never changes an
//! `NTSTATUS`, a `DXGK_DRIVERCAPS` field, or any flip-chain state.
//!
//! Honesty rules (spec §2.2, §3.3):
//! - `on_flip_completion` is fed only from a real flip-chain
//!   `Flipped` completion (accepted hardware vblank); `Cancelled` /
//!   `Superseded` are not presents and `FailedHonest` is a failure.
//! - `on_sync_sample` is fed from the DPC emit phase only (DISPATCH,
//!   after unlock, never DIRQL) with a real `KeQueryPerformanceCounter`
//!   sample; a refused backwards sample increments `bad_samples` and
//!   leaves the feed baseline unchanged.
//! - No timer, DPC cadence, or call count advances a pacing counter.
//! - `mode_epoch` bumps on stop/TDR/restart/mode-confirm so the next
//!   statistics snapshot is disjoint.
//!
//! IRQL: `new` is PASSIVE_LEVEL construction only. The mutation
//! methods are DISPATCH_LEVEL under `state_lock` (or PASSIVE with the
//! same lock); the log helpers are called outside `state_lock` after
//! collecting their fields.
//!
//! Evidence: `[A]` static wiring; `[V]` core model tests. Not
//! GPU/VM-verified.

use super::super::WddmAdapterContext;
use crate::nt::Pvoid;
use core::mem::size_of;
use core::sync::atomic::AtomicU64;
use nv_win_core::gpu::display::flip_chain_model::{CompletionKind, FlipChainCompletion};
use nv_win_core::gpu::display::frame_latency_model::{
    slot_completion_for, waitable_swapchain_fact_from_present_flags, FrameLatencyModel,
    PresentAdmission, WaitableSwapchainFact, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
};
use nv_win_core::gpu::display::frame_stats_model::{
    FrameStats, FrameStatsModel, FrameStatsSnapshot, StatsFeed,
};
use nv_win_core::gpu::display::mpo_model::VrrRange;
use nv_win_core::gpu::display::present_model::MAX_PENDING_FLIPS;
use nv_win_core::gpu::display::present_queue_model::{
    apply_decision, decide_present, modeled_present_flags, PresentDecision, PresentQueueContext,
    PresentReject, PresentToken, QueueWindow,
};
use nv_win_core::gpu::display::tearing_model::{
    tearing_eligibility, TearingInputs, TearingReject, TearingVerdict,
};

/// `FlipCaps` pin from `rmapi/mod.rs`: `FlipOnVSyncMmIo` only (0x2);
/// there is no VRR/tearing/FlipImmediateMmIo bit advertised (OQ-P4).
const FLIP_CAPS_PINNED: u64 = 0x2;
/// OQ-P4 fail-closed default: no tearing until the feature-support
/// carrier is measured and T1 immediate flips exist.
const CAPS_ALLOW_TEARING: bool = false;

/// Pacing shadow seat stored inside `VblankChainState` pool storage.
pub(crate) struct PacingSeat {
    stats: FrameStatsModel,
    feed: StatsFeed,
    mode_epoch: u64,
    bad_samples: u64,
    /// Shadow waitable-swapchain accountant; `None` until an explicit
    /// `Confirmed` waitable fact is supplied (no public KMD-visible
    /// signal exists today, so it stays uninitialized in this seat).
    latency: Option<FrameLatencyModel>,
    /// Count of dxgkrnl presents observed (shadow only).
    submits_seen: u64,
    /// Last latency admission code: 0 Accepted, 1 WouldBlock,
    /// 2 FailedHonest, 3 completion refused, 4 uninitialized/unknown
    /// waitable status.
    last_admission: u8,
    /// Completion refusals counted (sticky shadow).
    latency_refusals: u64,
    /// Shadow flip-model queued-token window (WI-3).
    queue: QueueWindow,
    /// Next shadow token id; starts at 1, token 0 is never used.
    next_shadow_token: u32,
    /// Sticky `Reject(..)` shadow count.
    shadow_rejects: u64,
    /// Sticky window/token mismatch count (window cleared on mismatch).
    shadow_divergence: u64,
    /// Sink VRR range recorded as data only (source 0 only, WI-4);
    /// never enables VRR (`VrrHeadState::configure` has no caller here).
    sink_vrr_range: Option<VrrRange>,
}

impl PacingSeat {
    /// Fresh seat: first snapshot is disjoint, zero bad samples.
    ///
    /// IRQL: PASSIVE_LEVEL construction only.
    pub(crate) const fn new() -> Self {
        Self {
            stats: FrameStatsModel::new(),
            feed: StatsFeed::new(),
            mode_epoch: 0,
            bad_samples: 0,
            latency: None,
            submits_seen: 0,
            last_admission: 0,
            latency_refusals: 0,
            queue: QueueWindow::new(),
            next_shadow_token: 1,
            shadow_rejects: 0,
            shadow_divergence: 0,
            sink_vrr_range: None,
        }
    }

    /// Feed one terminal flip-chain completion. Only `Flipped` advances
    /// the frame-statistics feed; other kinds are ignored here.
    ///
    /// IRQL: DISPATCH_LEVEL under `state_lock`.
    pub(crate) fn on_flip_completion(
        &mut self,
        completion: &FlipChainCompletion,
        hw_refresh_count: u64,
    ) {
        if completion.kind != CompletionKind::Flipped {
            return;
        }
        if self.feed.note_flipped(hw_refresh_count).is_err() {
            self.bad_samples = self.bad_samples.saturating_add(1);
        }
    }

    /// Feed one scheduler QPC sample (DPC emit phase only).
    ///
    /// IRQL: DISPATCH_LEVEL under `state_lock`.
    pub(crate) fn on_sync_sample(&mut self, hw_refresh_count: u64, qpc_ticks: u64) {
        if self
            .feed
            .note_sync_sample(hw_refresh_count, qpc_ticks)
            .is_err()
        {
            self.bad_samples = self.bad_samples.saturating_add(1);
        }
    }

    /// Advance the mode epoch on stop/TDR/restart/mode-confirm (never
    /// on a plain flip).
    ///
    /// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`.
    pub(crate) fn bump_mode_epoch(&mut self) {
        self.mode_epoch = self.mode_epoch.wrapping_add(1);
    }

    /// Take one statistics snapshot for the throttled shadow log.
    /// A refused (`NonMonotonic`) sample increments `bad_samples` and
    /// returns a fail-closed disjoint zero snapshot; state is unchanged.
    ///
    /// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`.
    pub(crate) fn snapshot_for_log(&mut self) -> FrameStatsSnapshot {
        match self.stats.snapshot(self.feed.input(self.mode_epoch)) {
            Ok(snapshot) => snapshot,
            Err(_) => {
                self.bad_samples = self.bad_samples.saturating_add(1);
                FrameStatsSnapshot {
                    stats: FrameStats::zeroed(),
                    disjoint: true,
                }
            }
        }
    }

    /// Observe one `DxgkDdiPresent` call with an explicit waitable
    /// swapchain fact. Only `WaitableSwapchainFact::Confirmed` creates
    /// the shadow `FrameLatencyModel`; `Unknown`/`NotWaitable` leave it
    /// uninitialized (`None`). Every call bumps `submits_seen`. No
    /// handle is created and nothing is signaled.
    ///
    /// The caller derives the fact from
    /// `waitable_swapchain_fact_from_present_flags` (always `Unknown`
    /// today: `DXGKARG_PRESENT.Flags` is `DXGK_PRESENTFLAGS`, whose bit
    /// `0x40` is `LinearToSrgb`, never a DXGI waitable flag; OPEN).
    ///
    /// IRQL: PASSIVE_LEVEL with `state_lock` held.
    pub(crate) fn on_present_observed(&mut self, waitable: WaitableSwapchainFact) {
        self.submits_seen = self.submits_seen.saturating_add(1);
        if self.latency.is_none() && waitable.is_waitable() {
            if let Ok(model) =
                FrameLatencyModel::new(DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT)
            {
                self.latency = Some(model);
            }
        }
        if let Some(latency) = self.latency.as_mut() {
            let admission = latency.note_present_submitted();
            self.last_admission = match admission {
                PresentAdmission::Accepted => 0,
                PresentAdmission::WouldBlock => 1,
                PresentAdmission::FailedHonest => 2,
            };
        }
    }

    /// Map one flip-chain terminal completion into the shadow latency
    /// accountant. An error never changes the model (the model guarantees
    /// state is unchanged) and is counted as a shadow refusal.
    ///
    /// IRQL: DISPATCH_LEVEL under `state_lock`.
    pub(crate) fn on_completion_mapped(&mut self, completion: &FlipChainCompletion) {
        let Some(mapped) = slot_completion_for(completion.kind) else {
            return;
        };
        if let Some(latency) = self.latency.as_mut() {
            if latency.on_completion(mapped).is_err() {
                self.latency_refusals = self.latency_refusals.saturating_add(1);
                self.last_admission = 3;
            }
        }
    }

    /// TDR/stop/remove/restart drain: every in-flight frame closes
    /// `FailedHonest`; the statistics epoch advances so the next read
    /// is disjoint, and a shadow latency model is drained terminally
    /// (permits stay 0, a drained swapchain never reads free).
    ///
    /// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`.
    pub(crate) fn drain_failed_honest(&mut self) {
        self.bump_mode_epoch();
        if let Some(latency) = self.latency.as_mut() {
            let _ = latency.drain_failed_honest();
        }
    }

    /// Shadow latency log fields: `(admission, permits, active_in_flight,
    /// failed_frames)`.
    pub(crate) fn latency_log_fields(&self) -> (u64, u64, u64, u64) {
        match self.latency.as_ref() {
            Some(latency) => (
                u64::from(self.last_admission),
                u64::from(latency.permits()),
                latency.active_in_flight(),
                latency.failed_frames(),
            ),
            // Explicit unknown/uninitialized code, never code 0 (Accepted).
            None => (4, 0, 0, 0),
        }
    }

    /// Change key for `PaceLat`: model presence, last admission code, and
    /// completion refusal count (change-gated log).
    pub(crate) fn latency_log_key(&self) -> u64 {
        let present = u64::from(self.latency.is_some());
        let refusal = self.latency_refusals & 0xff_ffff;
        present | (u64::from(self.last_admission) << 8) | (refusal << 16)
    }

    /// Decide one incoming present over the shadow queued window
    /// (WI-3 §5.2). The KMD cannot observe full-screen (a DXGI-runtime
    /// fact), so `full_screen` is `false` and RESTART shadows as
    /// `RestartNotFullscreen`. The token id advances only when the
    /// request was actually pushed; `Reject(..)` increments the sticky
    /// reject counter. No chain/status effect.
    ///
    /// IRQL: PASSIVE_LEVEL with `state_lock` held.
    pub(crate) fn on_present_decision(
        &mut self,
        flip_interval: u32,
        flags: u32,
    ) -> PresentDecision {
        let request = PresentToken::new(
            self.next_shadow_token,
            flip_interval,
            modeled_present_flags(flags),
        );
        let ctx = PresentQueueContext {
            max_pending: MAX_PENDING_FLIPS,
            full_screen: false,
            has_current_buffer: !self.queue.is_empty() || self.feed.committed_presents() > 0,
        };
        let decision = decide_present(&self.queue, request, ctx);
        if matches!(decision, PresentDecision::Reject(_)) {
            self.shadow_rejects = self.shadow_rejects.saturating_add(1);
        }
        let pushed = matches!(
            decision,
            PresentDecision::Accept { .. } | PresentDecision::DiscardQueued { .. }
        );
        if apply_decision(&mut self.queue, request, decision).is_ok() && pushed {
            self.next_shadow_token = self.next_shadow_token.wrapping_add(1);
            if self.next_shadow_token == 0 {
                self.next_shadow_token = 1;
            }
        }
        decision
    }

    /// Completion side of the shadow queue: on a `Flipped` retirement,
    /// pop the oldest shadow token; a mismatch with the flip-chain
    /// completion token clears the window and counts divergence (never
    /// forces alignment — token spaces differ today, OQ-NEW-1).
    ///
    /// IRQL: DISPATCH_LEVEL under `state_lock`.
    pub(crate) fn on_flip_retirement(&mut self, completion: &FlipChainCompletion) {
        if completion.kind != CompletionKind::Flipped || self.queue.is_empty() {
            return;
        }
        let oldest = self.queue.token(0);
        let mut shifted = QueueWindow::new();
        let mut i = 1usize;
        while i < self.queue.len() {
            if let Some(token) = self.queue.token(i) {
                let _ = shifted.push(token);
            }
            i += 1;
        }
        self.queue = shifted;
        if let Some(token) = oldest {
            if u64::from(token.token) != completion.token {
                self.queue = QueueWindow::new();
                self.shadow_divergence = self.shadow_divergence.saturating_add(1);
            }
        }
    }

    /// Change key for `PaceDec`: decision kind, shadow divergence, and a
    /// sticky reject-seen bit (never per-reject churn).
    pub(crate) fn decision_log_key(&self, decision: PresentDecision) -> u64 {
        let reject_seen = u64::from(self.shadow_rejects > 0) << 63;
        decision_kind_code(decision) | (self.shadow_divergence << 8) | reject_seen
    }

    /// `PaceDec` fields: `(decision_kind, sync_interval, flags,
    /// queue_len_low32 | shadow_divergence_high32)`.
    pub(crate) fn decision_log_fields(
        &self,
        decision: PresentDecision,
        flip_interval: u32,
        flags: u32,
    ) -> (u64, u64, u64, u64) {
        let queue_len = self.queue.len() as u32 as u64;
        (
            decision_kind_code(decision),
            u64::from(flip_interval),
            u64::from(flags),
            queue_len | (self.shadow_divergence << 32),
        )
    }

    /// Record the sink-declared VRR range for source 0 (data only;
    /// no VRR enablement). Wired when multi-block EDID retention reaches
    /// the KMD (OPEN; the current KMD caches one 128-byte base block).
    ///
    /// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`.
    #[allow(dead_code)]
    pub(crate) fn note_sink_vrr_range(&mut self, source_id: u32, range: Option<VrrRange>) {
        if source_id == 0 {
            self.sink_vrr_range = range;
        }
    }

    /// Shadow tearing eligibility (WI-4, kernel shadow only).
    /// `swap_effect_is_flip` uses the existing DXGKARG_PRESENT flags
    /// bit0 = Blt note (zero => flip path); `sync_interval` is
    /// `FlipInterval`; `swapchain_flags` and `windowed_not_exclusive`
    /// are unobservable in the DDI and stay fail-closed (0 / false);
    /// `caps_allow_tearing` is the pinned literal `false`.
    ///
    /// IRQL: PASSIVE_LEVEL with `state_lock` held.
    pub(crate) fn on_tearing_verdict(&self, sync_interval: u32, flags: u32) -> TearingVerdict {
        let inputs = TearingInputs {
            swap_effect_is_flip: (flags & 1) == 0,
            sync_interval,
            present_flags: flags,
            swapchain_flags: 0,
            windowed_not_exclusive: false,
            caps_allow_tearing: CAPS_ALLOW_TEARING,
        };
        tearing_eligibility(&inputs)
    }

    /// Change key for `PaceTear`: verdict code plus sink VRR range data.
    pub(crate) fn tearing_log_key(&self, verdict: TearingVerdict) -> u64 {
        let (allowed, reason) = tearing_verdict_codes(verdict);
        let vrr_present = u64::from(self.sink_vrr_range.is_some());
        let vrr_hash = match self.sink_vrr_range {
            Some(range) => {
                u64::from(range.min_refresh_millihz) ^ (u64::from(range.max_refresh_millihz) << 20)
            }
            None => 0,
        };
        allowed | (reason << 1) | (vrr_present << 8) | (vrr_hash << 16)
    }

    /// `PaceTear` fields: `(allowed, reason_code, flip_caps, 0)`.
    pub(crate) fn tearing_log_fields(&self, verdict: TearingVerdict) -> (u64, u64, u64, u64) {
        let (allowed, reason) = tearing_verdict_codes(verdict);
        (allowed, reason, FLIP_CAPS_PINNED, 0)
    }

    pub(crate) const fn mode_epoch(&self) -> u64 {
        self.mode_epoch
    }

    pub(crate) const fn bad_samples(&self) -> u64 {
        self.bad_samples
    }

    pub(crate) const fn committed_presents(&self) -> u64 {
        self.feed.committed_presents()
    }
}

/// Size bound for the WI-3 seat fields inside `VblankChainState`
/// (spec §3.3: the bound is updated when queue state pushes the seat
/// past WI-2's 256 B; WI-3 bound is 512 B).
const _: () = assert!(size_of::<PacingSeat>() <= 512);

const fn decision_kind_code(decision: PresentDecision) -> u64 {
    match decision {
        PresentDecision::Accept { .. } => 0,
        PresentDecision::DiscardQueued { .. } => 1,
        PresentDecision::WouldBlock => 2,
        PresentDecision::DoNotWaitWouldStillDrawing => 3,
        PresentDecision::DoNotSequenceIgnored => 4,
        PresentDecision::Reject(PresentReject::InvalidSyncInterval) => 5,
        PresentDecision::Reject(PresentReject::InvalidCapacity) => 6,
        PresentDecision::Reject(PresentReject::InvalidQueueWindow) => 7,
        PresentDecision::Reject(PresentReject::NonCanonicalQueue) => 8,
        PresentDecision::Reject(PresentReject::RestartNotFullscreen) => 9,
    }
}

fn tearing_verdict_codes(verdict: TearingVerdict) -> (u64, u64) {
    match verdict {
        TearingVerdict::Allowed => (1, 0),
        TearingVerdict::InvalidCall(TearingReject::NotFlipEffect) => (0, 1),
        TearingVerdict::InvalidCall(TearingReject::SyncIntervalNotZero) => (0, 2),
        TearingVerdict::InvalidCall(TearingReject::TearingFlagNotSetOnSwapchain) => (0, 3),
        TearingVerdict::InvalidCall(TearingReject::ExclusiveFullscreen) => (0, 4),
        TearingVerdict::InvalidCall(TearingReject::CapsDoNotAllowTearing) => (0, 5),
    }
}

static PACE_STAT_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
static PACE_BAD_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
static PACE_LAT_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
static PACE_DEC_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
static PACE_TEAR_LAST: AtomicU64 = AtomicU64::new(u64::MAX);

/// Emit the change-gated `PaceLat` shadow record outside `state_lock`.
///
/// IRQL: PASSIVE..DISPATCH_LEVEL outside `state_lock`.
pub(crate) fn emit_latency_log(key: u64, fields: (u64, u64, u64, u64)) {
    crate::dxgk::record_if_changed(
        &PACE_LAT_LAST,
        b"PaceLat",
        key,
        fields.0,
        fields.1,
        fields.2,
        fields.3,
    );
}

/// Emit the change-gated `PaceDec` shadow record outside `state_lock`.
///
/// IRQL: PASSIVE_LEVEL outside `state_lock`.
pub(crate) fn emit_decision_log(key: u64, fields: (u64, u64, u64, u64)) {
    crate::dxgk::record_if_changed(
        &PACE_DEC_LAST,
        b"PaceDec",
        key,
        fields.0,
        fields.1,
        fields.2,
        fields.3,
    );
}

/// Emit the change-gated `PaceTear` shadow record outside `state_lock`.
///
/// IRQL: PASSIVE_LEVEL outside `state_lock`.
pub(crate) fn emit_tearing_log(key: u64, fields: (u64, u64, u64, u64)) {
    crate::dxgk::record_if_changed(
        &PACE_TEAR_LAST,
        b"PaceTear",
        key,
        fields.0,
        fields.1,
        fields.2,
        fields.3,
    );
}

/// Observe one `DxgkDdiPresent` call for the shadow seats: frame-latency
/// admission (`PaceLat`), present-queue decision (`PaceDec`), and tearing
/// eligibility (`PaceTear`). Each tag is emitted change-gated outside the
/// `state_lock`. Kept here (a `dxgk/` submodule) so the shared `dxgk.rs`
/// handler body only carries one call; shadow observe/log only — no
/// returned status, caps field, or flip-chain state changes.
///
/// IRQL: PASSIVE_LEVEL (`DxgkDdiPresent` contract; `state_lock` is
/// acquired only for the pure shadow updates).
///
/// # Safety
/// `h_context` must be the non-null live `WddmAdapterContext` stored for
/// this adapter, and `args` must be the non-null dxgkrnl-owned
/// `DXGKARG_PRESENT` block (`0xA8` bytes) for this call, as validated by
/// the caller handler.
#[inline(never)]
// SAFETY: caller guarantees h_context is the non-null live
// WddmAdapterContext and args is the non-null DXGKARG_PRESENT block
// (0xA8 B) for this call, per the handler's entry null checks.
pub(crate) unsafe fn observe_present(h_context: Pvoid, args: Pvoid) {
    // SAFETY: per the caller contract above, both pointers are non-null
    // and valid for the duration of this call.
    let ctx = unsafe { &mut *h_context.cast::<WddmAdapterContext>() };
    // `[A]` d3dkmddi.h 10.0.26100.0 DXGKARG_PRESENT (x64, WDDM2_6):
    // FlipInterval +0x68, Flags +0x6C (one unaligned u64 read covers both).
    // SAFETY: args is the dxgkrnl-owned DXGKARG_PRESENT block (0xA8 B,
    // null-checked by the caller); +0x68..0x70 is in-bounds.
    let flip_word = unsafe { args.cast::<u8>().add(0x68).cast::<u64>().read_unaligned() };
    let flip_interval = flip_word as u32;
    let flip_flags = (flip_word >> 32) as u32;

    let latency_key;
    let latency_fields;
    let decision_key;
    let decision_fields;
    let tearing_key;
    let tearing_fields;
    {
        // SAFETY: state_lock was initialized at AddDevice before first use;
        // acquisition only raises IRQL (contract in sync.rs).
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let pacing = &mut ctx.vblank_chain.pacing;
        let waitable = waitable_swapchain_fact_from_present_flags(flip_flags);
        pacing.on_present_observed(waitable);
        latency_key = pacing.latency_log_key();
        latency_fields = pacing.latency_log_fields();
        let decision = pacing.on_present_decision(flip_interval, flip_flags);
        decision_key = pacing.decision_log_key(decision);
        decision_fields = pacing.decision_log_fields(decision, flip_interval, flip_flags);
        let tearing = pacing.on_tearing_verdict(flip_interval, flip_flags);
        tearing_key = pacing.tearing_log_key(tearing);
        tearing_fields = pacing.tearing_log_fields(tearing);
    }
    emit_latency_log(latency_key, latency_fields);
    emit_decision_log(decision_key, decision_fields);
    emit_tearing_log(tearing_key, tearing_fields);
}

/// Emit the throttled shadow stats evidence (outside `state_lock`):
/// `PaceStat` on epoch/disjoint change, `PaceBad` on `bad_samples`
/// change. `disjoint_reason` is 1 for a disjoint snapshot (first read,
/// epoch change, or u32 wrap) and 0 otherwise.
///
/// IRQL: DISPATCH_LEVEL outside `state_lock` (klog takes its own lock).
pub(crate) fn emit_stats_log(
    epoch: u64,
    snapshot: FrameStatsSnapshot,
    bad_samples: u64,
    last_good_present: u64,
) {
    let reason = u64::from(snapshot.disjoint);
    let stat_key = epoch.wrapping_shl(1) | reason;
    crate::dxgk::record_if_changed(
        &PACE_STAT_LAST,
        b"PaceStat",
        stat_key,
        epoch,
        reason,
        u64::from(snapshot.stats.present_count),
        0,
    );
    crate::dxgk::record_if_changed(
        &PACE_BAD_LAST,
        b"PaceBad",
        bad_samples,
        bad_samples,
        last_good_present,
        0,
        0,
    );
}
