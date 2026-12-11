//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` stop-device latency budget.
//!
//! Deterministic wall-clock budget for the `DxgkDdiStopDevice` /
//! `DxgkDdiRemoveDevice` teardown sequences: the KMD injects a monotonic
//! millisecond tick (`KeQueryUnbiasedInterruptTime / 10_000` in
//! `kernel-wddm/src/dxgk/stop_trace.rs`) and asks, before each teardown
//! phase, whether the phase may still start. Once the budget is blown the
//! remaining RPC-heavy phases are skipped; the local cleanup phase still
//! runs when (and only when) the completion-poller thread is confirmed
//! stopped, so nothing the poller could still dereference is freed or
//! unmapped underneath it. Skipped phases leak their pool/DMA ownership
//! to the OS (safe at shutdown/reboot); they never free memory a live
//! GSP or a live poller thread may still touch.
//!
//! Zero WDK pointers, zero MMIO, zero heap. Evidence: `[A]` static
//! analysis only (`docs/STOP_DEVICE_LATENCY.md`); host tests `[V]`.

/// Total wall-clock budget for one stop/remove teardown, milliseconds.
/// A healthy stop completes in well under 100 ms; 5 s leaves two orders
/// of magnitude of headroom while staying far below OS shutdown timeouts.
pub const STOP_BUDGET_MS: u64 = 5_000;

/// Bounded wait for the completion-poller thread to observe its stop flag.
/// The poller sleeps at most 1 ms per iteration (`dxgk.rs`
/// `hw_completion_poller`), so 250 ms is generous for one iteration plus
/// an in-flight submit/notify, yet finite if the thread is wedged.
pub const POLLER_JOIN_TIMEOUT_MS: u64 = 250;

/// `STATUS_TIMEOUT` (`0x0000_0102`, public WDK `ntstatus.h`): returned by
/// `KeWaitForSingleObject` when a relative timeout expires unsignaled.
pub const STATUS_TIMEOUT_RAW: i32 = 0x0000_0102;

/// One ordered teardown phase of `DxgkDdiStopDevice`/`RemoveDevice`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopPhase {
    /// `kmdod::vsync::stop()` (timer cancel + queued-DPC flush).
    VsyncStop,
    /// Bounded join of the `hw_completion_poller` system thread.
    PollerJoin,
    /// `HwExecManager::teardown_and_free` (serial GSP-RM RPCs per channel).
    ChannelTeardown,
    /// `GspRuntimeSession::stop_live` / `destroy` (GSP unload handshake).
    GspStop,
    /// Local-only cleanup: adapter state stop, BAR0 unmap, gate reset,
    /// klog flush. Runs after budget expiry iff the poller is stopped.
    Cleanup,
}

impl StopPhase {
    /// Stable numeric id used in the `KdStopP` klog record (`a=` field).
    pub const fn id(self) -> u64 {
        match self {
            StopPhase::VsyncStop => 0,
            StopPhase::PollerJoin => 1,
            StopPhase::ChannelTeardown => 2,
            StopPhase::GspStop => 3,
            StopPhase::Cleanup => 4,
        }
    }
}

/// Whether a teardown phase may still start under the budget.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopDecision {
    Proceed,
    SkipTeardown,
}

/// Monotonic-ms stop budget with an injected tick source.
///
/// `now_ms` values are supplied by the caller (kernel tick on target,
/// a simulated counter in host tests); a `now` behind `start` counts as
/// zero elapsed (tick-source switch safety, saturating arithmetic).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StopBudget {
    start_ms: u64,
    budget_ms: u64,
    poller_stopped: bool,
    first_blown_phase: Option<StopPhase>,
}

impl StopBudget {
    /// Budget starting at `start_ms` with an explicit `budget_ms` cap.
    pub const fn new(start_ms: u64, budget_ms: u64) -> Self {
        Self {
            start_ms,
            budget_ms,
            poller_stopped: false,
            first_blown_phase: None,
        }
    }

    /// Budget starting at `start_ms` with the default 5 s cap.
    pub const fn with_default_budget(start_ms: u64) -> Self {
        Self::new(start_ms, STOP_BUDGET_MS)
    }

    /// Record whether the poller thread is confirmed stopped (joined, or
    /// never started). Gates the always-cleanup phase: while the poller
    /// may still run, BAR0 and the adapter context must stay mapped/alive.
    pub fn set_poller_stopped(&mut self, stopped: bool) {
        self.poller_stopped = stopped;
    }

    /// Whether the poller has been confirmed stopped.
    pub const fn poller_stopped(&self) -> bool {
        self.poller_stopped
    }

    /// First phase at which a skip was decided, if any (sticky).
    pub const fn first_blown_phase(&self) -> Option<StopPhase> {
        self.first_blown_phase
    }

    /// Milliseconds elapsed since the budget started (saturating).
    pub const fn elapsed_ms(&self, now_ms: u64) -> u64 {
        now_ms.saturating_sub(self.start_ms)
    }

    /// Absolute tick at which the budget expires (start + budget,
    /// saturating). The KMD passes this to the channel-teardown loop and
    /// the live session's RPC deadline so in-flight phases also bound
    /// themselves instead of running to their per-RPC timeouts.
    pub const fn deadline_ms(&self) -> u64 {
        self.start_ms.saturating_add(self.budget_ms)
    }

    /// Milliseconds of budget remaining at `now_ms` (saturating at 0).
    pub const fn remaining_ms(&self, now_ms: u64) -> u64 {
        self.budget_ms.saturating_sub(self.elapsed_ms(now_ms))
    }

    /// True once `now_ms` reaches start + budget (inclusive boundary:
    /// a budget of 0 is already expired at its start tick).
    pub const fn expired(&self, now_ms: u64) -> bool {
        self.elapsed_ms(now_ms) >= self.budget_ms
    }

    /// Decide whether `phase` may start at `now_ms`, recording the first
    /// blown phase. `Cleanup` is exempt from expiry (it is local-only)
    /// but requires the poller to be confirmed stopped; every other
    /// phase requires unexpired budget.
    pub fn decision_before(&mut self, phase: StopPhase, now_ms: u64) -> StopDecision {
        let allowed = match phase {
            StopPhase::Cleanup => self.poller_stopped,
            _ => !self.expired(now_ms),
        };
        if allowed {
            StopDecision::Proceed
        } else {
            if self.first_blown_phase.is_none() {
                self.first_blown_phase = Some(phase);
            }
            StopDecision::SkipTeardown
        }
    }
}

/// Relative `KeWaitForSingleObject` timeout in 100 ns units (negative =
/// relative) for a millisecond budget, saturating at `i64::MIN + delta`
/// instead of overflowing. `0 ms` yields 0 (immediate poll).
pub const fn timeout_100ns_from_ms(ms: u64) -> i64 {
    // 1 ms = 10_000 x 100 ns. Clamp before multiplying so the product
    // always fits i64; the clamp bound keeps the negation representable.
    let cap: u64 = (i64::MAX as u64) / 10_000;
    let clamped = if ms > cap { cap } else { ms };
    -(clamped as i64) * 10_000
}

/// True when a `KeWaitForSingleObject` status is `STATUS_TIMEOUT`.
pub const fn join_timed_out(status_raw: i32) -> bool {
    status_raw == STATUS_TIMEOUT_RAW
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn elapsed_and_remaining_saturate() {
        let b = StopBudget::new(1_000, 5_000);
        assert_eq!(b.elapsed_ms(1_000), 0);
        assert_eq!(b.elapsed_ms(2_500), 1_500);
        assert_eq!(b.elapsed_ms(500), 0); // tick behind start: no wrap
        assert_eq!(b.remaining_ms(1_000), 5_000);
        assert_eq!(b.remaining_ms(6_000), 0);
        assert_eq!(b.remaining_ms(9_999), 0);
    }

    #[test]
    fn deadline_is_start_plus_budget_saturating() {
        assert_eq!(StopBudget::new(1_000, 5_000).deadline_ms(), 6_000);
        assert_eq!(StopBudget::new(u64::MAX, 5_000).deadline_ms(), u64::MAX);
    }

    #[test]
    fn expiry_boundary_is_inclusive() {
        let b = StopBudget::new(0, 5_000);
        assert!(!b.expired(4_999));
        assert!(b.expired(5_000));
        let zero = StopBudget::new(7, 0);
        assert!(zero.expired(7)); // zero budget expires at its start tick
    }

    #[test]
    fn phases_proceed_before_budget_and_skip_after() {
        let mut b = StopBudget::with_default_budget(100);
        assert_eq!(
            b.decision_before(StopPhase::ChannelTeardown, 200),
            StopDecision::Proceed
        );
        assert_eq!(b.first_blown_phase(), None);
        assert_eq!(
            b.decision_before(StopPhase::ChannelTeardown, 5_100),
            StopDecision::SkipTeardown
        );
        assert_eq!(b.first_blown_phase(), Some(StopPhase::ChannelTeardown));
        // First blown phase is sticky even if a later phase also skips.
        assert_eq!(
            b.decision_before(StopPhase::GspStop, 9_999),
            StopDecision::SkipTeardown
        );
        assert_eq!(b.first_blown_phase(), Some(StopPhase::ChannelTeardown));
    }

    #[test]
    fn cleanup_runs_after_expiry_only_when_poller_stopped() {
        let mut b = StopBudget::new(0, 5_000);
        // Poller not confirmed stopped: cleanup must not run, even pre-expiry.
        assert_eq!(
            b.decision_before(StopPhase::Cleanup, 10),
            StopDecision::SkipTeardown
        );
        b.set_poller_stopped(true);
        assert!(b.poller_stopped());
        // Expired but poller stopped: local cleanup still proceeds.
        assert_eq!(
            b.decision_before(StopPhase::Cleanup, 60_000),
            StopDecision::Proceed
        );
    }

    #[test]
    fn timeout_conversion_and_join_status() {
        assert_eq!(timeout_100ns_from_ms(0), 0);
        assert_eq!(timeout_100ns_from_ms(1), -10_000);
        assert_eq!(timeout_100ns_from_ms(250), -2_500_000);
        assert_eq!(
            timeout_100ns_from_ms(u64::MAX),
            -(i64::MAX / 10_000) * 10_000
        );
        assert!(join_timed_out(STATUS_TIMEOUT_RAW));
        assert!(!join_timed_out(0));
        assert!(!join_timed_out(-1));
    }

    #[test]
    fn phase_ids_are_stable_and_ordered() {
        assert_eq!(StopPhase::VsyncStop.id(), 0);
        assert_eq!(StopPhase::PollerJoin.id(), 1);
        assert_eq!(StopPhase::ChannelTeardown.id(), 2);
        assert_eq!(StopPhase::GspStop.id(), 3);
        assert_eq!(StopPhase::Cleanup.id(), 4);
    }
}
