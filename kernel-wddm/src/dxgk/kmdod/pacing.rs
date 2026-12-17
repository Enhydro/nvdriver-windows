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

use core::mem::size_of;
use core::sync::atomic::AtomicU64;
use nv_win_core::gpu::display::flip_chain_model::{CompletionKind, FlipChainCompletion};
use nv_win_core::gpu::display::frame_stats_model::{
    FrameStats, FrameStatsModel, FrameStatsSnapshot, StatsFeed,
};

/// Pacing shadow seat stored inside `VblankChainState` pool storage.
pub(crate) struct PacingSeat {
    stats: FrameStatsModel,
    feed: StatsFeed,
    mode_epoch: u64,
    bad_samples: u64,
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

    /// TDR/stop/remove/restart drain: every in-flight frame closes
    /// `FailedHonest`; the statistics epoch advances so the next read
    /// is disjoint.
    ///
    /// IRQL: PASSIVE..DISPATCH_LEVEL under `state_lock`.
    pub(crate) fn drain_failed_honest(&mut self) {
        self.bump_mode_epoch();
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

/// Size bound for the WI-1 seat fields inside `VblankChainState`.
const _: () = assert!(size_of::<PacingSeat>() <= 256);

static PACE_STAT_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
static PACE_BAD_LAST: AtomicU64 = AtomicU64::new(u64::MAX);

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
