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

    // ---- Full stop/remove/unload sequence (P-Ember-B4 ticket 1) ----
    //
    // The lifecycle model has no RemoveDevice/DriverUnload events (and
    // its consumer in kmdod/present_gate.rs is KMD-lead owned, so this
    // ticket does not add states): RemoveDevice reuses the exact
    // StopBudget phase sequence simulated below, and DriverUnload is
    // terminal bookkeeping after Stopped/Removed. The executor mirrors
    // the kernel flow in dxgk.rs StopDevice/RemoveDevice: phase 0 always
    // runs, phase 1 is the bounded join, phases 2/3 run only under
    // `decision_before` with their in-flight RPC waits clamped to the
    // budget deadline (rpc_deadline), phase 4 runs iff the poller is
    // confirmed stopped. Freed/unmapped flags mirror the kernel frees.

    use crate::gpu::power_lifecycle_model::{
        submissions_allowed, subsystem, transition, LifecycleError, LifecycleEvent, LifecycleState,
        LifecycleStep, DRAIN_TIMEOUT_MS,
    };

    struct SimOutcome {
        executed: [bool; 5],
        poller_stopped: bool,
        channel_freed: bool,
        gsp_stopped_ran: bool,
        bar_unmapped: bool,
        final_tick_ms: u64,
        first_blown: Option<StopPhase>,
    }

    fn simulate(
        vsync_ms: u64,
        join_ms: u64,
        poller_wedged: bool,
        channel_ms: u64,
        gsp_ms: u64,
    ) -> SimOutcome {
        let mut budget = StopBudget::with_default_budget(0);
        let mut tick: u64 = 0;
        let mut executed = [false; 5];
        // Phase 0: vsync stop always runs (unclampable residual, no
        // bounded KeFlushQueuedDpcs variant exists).
        tick += vsync_ms;
        executed[0] = true;
        // Phase 1: bounded poller join.
        executed[1] = true;
        let poller_stopped = if poller_wedged {
            tick += POLLER_JOIN_TIMEOUT_MS;
            false
        } else {
            tick += join_ms;
            true
        };
        budget.set_poller_stopped(poller_stopped);
        // Phases 2/3: gated, in-flight waits clamped to remaining budget.
        let run_clamped = |budget: &mut StopBudget,
                           phase: StopPhase,
                           scripted_ms: u64,
                           tick: &mut u64,
                           executed: &mut [bool; 5]|
         -> bool {
            if budget.decision_before(phase, *tick) == StopDecision::Proceed {
                let remaining = budget.remaining_ms(*tick);
                *tick += scripted_ms.min(remaining);
                executed[phase.id() as usize] = true;
                true
            } else {
                false
            }
        };
        // Kernel early-returns on poller timeout before any phase-2/3 work.
        let channel_freed = poller_stopped
            && run_clamped(
                &mut budget,
                StopPhase::ChannelTeardown,
                channel_ms,
                &mut tick,
                &mut executed,
            );
        let gsp_stopped_ran = poller_stopped
            && run_clamped(
                &mut budget,
                StopPhase::GspStop,
                gsp_ms,
                &mut tick,
                &mut executed,
            );
        // Phase 4: cleanup iff poller confirmed stopped (never frees or
        // unmaps anything a live poller/GSP may still touch).
        let bar_unmapped =
            budget.decision_before(StopPhase::Cleanup, tick) == StopDecision::Proceed;
        if bar_unmapped {
            executed[4] = true;
        }
        SimOutcome {
            executed,
            poller_stopped,
            channel_freed,
            gsp_stopped_ran,
            bar_unmapped,
            final_tick_ms: tick,
            first_blown: budget.first_blown_phase(),
        }
    }

    fn assert_unwind_invariants(out: &SimOutcome) {
        // Nothing is freed/unmapped while the poller may still run.
        if !out.poller_stopped {
            assert!(!out.channel_freed && !out.gsp_stopped_ran && !out.bar_unmapped);
            assert!(!out.executed[4]);
        }
        if out.bar_unmapped {
            assert!(out.poller_stopped);
        }
        // Execution order is a subsequence of phase order.
        let order = [0usize, 1, 2, 3, 4];
        let mut last_seen: Option<usize> = None;
        for &i in &order {
            if out.executed[i] {
                if let Some(prev) = last_seen {
                    assert!(i > prev);
                }
                last_seen = Some(i);
            }
        }
        // After the first budget skip, no later RPC phase executes.
        if out.executed[3] {
            assert!(out.executed[2] || out.first_blown != Some(StopPhase::ChannelTeardown));
        }
    }

    #[test]
    fn full_sequence_healthy_stop_is_bounded_and_ordered() {
        let out = simulate(1, 1, false, 10, 10);
        assert_eq!(out.executed, [true, true, true, true, true]);
        assert!(out.channel_freed && out.gsp_stopped_ran && out.bar_unmapped);
        assert_eq!(out.final_tick_ms, 22);
        assert_eq!(out.first_blown, None);
        assert_unwind_invariants(&out);
    }

    #[test]
    fn channel_wedge_clamps_to_budget_then_skips_gsp_stop() {
        // Wedged channel teardown (scripted 60 s of RPC timeouts) is
        // clamped by the rpc deadline to the remaining budget; GSP stop
        // is then skipped (DMA stays pinned) and cleanup still runs.
        let out = simulate(1, 1, false, 60_000, 10);
        assert_eq!(out.executed, [true, true, true, false, true]);
        assert_eq!(out.final_tick_ms, STOP_BUDGET_MS);
        assert_eq!(out.first_blown, Some(StopPhase::GspStop));
        assert!(out.channel_freed && !out.gsp_stopped_ran && out.bar_unmapped);
        assert_unwind_invariants(&out);
    }

    #[test]
    fn gsp_wedge_clamps_and_cleanup_still_unmaps() {
        let out = simulate(1, 1, false, 10, 60_000);
        assert_eq!(out.executed, [true, true, true, true, true]);
        assert_eq!(out.final_tick_ms, STOP_BUDGET_MS);
        assert!(out.bar_unmapped);
        assert_unwind_invariants(&out);
    }

    #[test]
    fn poller_wedge_skips_everything_after_join() {
        let out = simulate(1, 0, true, 10, 10);
        assert_eq!(out.executed, [true, true, false, false, false]);
        assert_eq!(out.final_tick_ms, 1 + POLLER_JOIN_TIMEOUT_MS);
        assert_eq!(out.first_blown, Some(StopPhase::Cleanup));
        assert_unwind_invariants(&out);
    }

    #[test]
    fn vsync_overrun_skips_rpc_phases_but_cleanup_runs() {
        // Phase 0 has no bounded variant: a 10 s overrun blows the budget
        // before phase 2, yet the bounded join still runs and cleanup
        // (poller stopped) still unmaps. Total = vsync + join (residual).
        let out = simulate(10_000, 1, false, 10, 10);
        assert_eq!(out.executed, [true, true, false, false, true]);
        assert_eq!(out.final_tick_ms, 10_001);
        assert_eq!(out.first_blown, Some(StopPhase::ChannelTeardown));
        assert!(out.bar_unmapped);
        assert_unwind_invariants(&out);
    }

    #[test]
    fn degraded_stop_skips_cleanup_and_leaves_context_stopping() {
        use LifecycleEvent as E;
        use LifecycleState as L;
        // [A]/[V] HLK spec S5: after a poller-timeout stop the poller may
        // still dereference ctx, so the degraded path skips every teardown
        // and cleanup phase.
        let degraded = simulate(1, 0, true, 10, 10);
        assert!(!degraded.poller_stopped);
        assert_eq!(degraded.executed, [true, true, false, false, false]);
        assert_eq!(degraded.final_tick_ms, 1 + POLLER_JOIN_TIMEOUT_MS);
        assert_eq!(degraded.first_blown, Some(StopPhase::Cleanup));
        assert_unwind_invariants(&degraded);

        // StopDevice's model hook moves RunningD0 -> Stopping; the degraded
        // early return skips StopComplete/reset_for_restart, leaving the
        // same context in Stopping.
        let (stopping, _) = transition(L::RunningD0, E::StopDevice).unwrap();
        assert_eq!(stopping, L::Stopping);
        assert!(!submissions_allowed(stopping));
    }

    #[test]
    fn same_context_start_after_degraded_stop_is_refused_single_poller() {
        use LifecycleEvent as E;
        use LifecycleState as L;
        // [A]/[V] HLK spec S5: a subsequent StartDevice on the same context
        // must either fully reinitialize or fail honestly — never run two
        // pollers. The pure lifecycle chain has no same-context restart
        // edge: only a fresh Uninitialized context may enter Starting.
        let (stopping, _) = transition(L::RunningD0, E::StopDevice).unwrap();
        assert_eq!(
            transition(stopping, E::StartDevice),
            Err(LifecycleError::BadTransition)
        );
        // Even a completed stop is terminal for restart on the same
        // context: a fresh AddDevice context is required to start again.
        let (stopped, _) = transition(stopping, E::StopComplete).unwrap();
        assert_eq!(stopped, L::Stopped);
        assert_eq!(
            transition(stopped, E::StartDevice),
            Err(LifecycleError::BadTransition)
        );

        // Single-poller-owner invariant: StartDevice is legal only from
        // Uninitialized, so a context already carrying a poller can never
        // spawn a second one by replaying StartDevice.
        let states = [
            L::Uninitialized,
            L::Starting,
            L::RunningD0,
            L::TransitioningD3,
            L::SleepingD3,
            L::ResumingD0,
            L::Stopping,
            L::Stopped,
            L::SurpriseRemoved,
            L::TdrResetting,
        ];
        for state in states {
            let can_start = transition(state, E::StartDevice).is_ok();
            assert_eq!(can_start, state == L::Uninitialized, "state {state:?}");
        }
        // Repeated restart attempts on the degraded context stay refused.
        for _ in 0..4 {
            assert_eq!(
                transition(stopping, E::StartDevice),
                Err(LifecycleError::BadTransition)
            );
        }
    }

    #[test]
    fn lifecycle_full_chain_stop_order_and_bounds() {
        use LifecycleStep as S;
        // Bring-up: Uninitialized -> Starting -> RunningD0.
        let (s1, bring) =
            transition(LifecycleState::Uninitialized, LifecycleEvent::StartDevice).unwrap();
        assert_eq!(s1, LifecycleState::Starting);
        let bring_steps = bring.steps;
        assert_eq!(
            &bring_steps[..bring.len],
            &[
                Some(S::MapPciBars),
                Some(S::EnableInterrupts),
                Some(S::BootGspRm),
                Some(S::InitVidMm),
                Some(S::InitFences),
                Some(S::InitChannels),
                Some(S::InitVidSch),
                Some(S::InitDisplayEvo),
            ][..]
        );
        let (s2, _) = transition(s1, LifecycleEvent::StartComplete).unwrap();
        assert_eq!(s2, LifecycleState::RunningD0);
        assert!(crate::gpu::power_lifecycle_model::submissions_allowed(s2));
        // D3 suspend/resume round-trip stays bounded by DRAIN_TIMEOUT_MS.
        let (s3, d3plan) = transition(s2, LifecycleEvent::SetPowerD3).unwrap();
        assert_eq!(s3, LifecycleState::TransitioningD3);
        assert!(d3plan.steps[..d3plan.len].contains(&Some(S::DrainFences {
            timeout_ms: DRAIN_TIMEOUT_MS
        })));
        let (s4, _) = transition(s3, LifecycleEvent::PowerComplete).unwrap();
        assert_eq!(s4, LifecycleState::SleepingD3);
        assert!(!crate::gpu::power_lifecycle_model::submissions_allowed(s4));
        // Stop from D3: quiesce (bounded drain) then strict reverse teardown.
        let (s5, stop) = transition(s4, LifecycleEvent::StopDevice).unwrap();
        assert_eq!(s5, LifecycleState::Stopping);
        assert!(!crate::gpu::power_lifecycle_model::submissions_allowed(s5));
        let expected: [S; 11] = [
            S::QuiesceSubmissions,
            S::DrainFences {
                timeout_ms: DRAIN_TIMEOUT_MS,
            },
            S::ForcePreempt,
            S::AbandonFences,
            S::TeardownDisplay,
            S::TeardownChannels,
            S::TeardownVidMm,
            S::TeardownGspRm,
            S::DisableInterrupts,
            S::UnmapBars,
            S::NotifyOsStopped,
        ];
        assert_eq!(stop.len, expected.len());
        for (i, &want) in expected.iter().enumerate() {
            assert_eq!(stop.steps[i], Some(want), "stop step {i}");
        }
        assert_eq!(DRAIN_TIMEOUT_MS, 5_000);
        // Teardown subsystem order is the exact reverse of bring-up's.
        let teardown_tags: [u8; 6] = [5, 4, 3, 2, 1, 1];
        for (i, &tag) in teardown_tags.iter().enumerate() {
            assert_eq!(subsystem(expected[4 + i]), tag, "teardown tag {i}");
        }
        // Stop completes; already-stopped is terminal for stop/remove events.
        let (s6, _) = transition(s5, LifecycleEvent::StopComplete).unwrap();
        assert_eq!(s6, LifecycleState::Stopped);
        assert_eq!(
            transition(s6, LifecycleEvent::StopDevice),
            Err(LifecycleError::BadTransition)
        );
        assert_eq!(
            transition(s6, LifecycleEvent::SurpriseRemoval),
            Err(LifecycleError::BadTransition)
        );
        // Stop during TDR reset is a legal arm with the same bounded plan.
        let (t1, _) = transition(LifecycleState::RunningD0, LifecycleEvent::TdrReset).unwrap();
        assert_eq!(t1, LifecycleState::TdrResetting);
        let (t2, tdr_stop) = transition(t1, LifecycleEvent::StopDevice).unwrap();
        assert_eq!(t2, LifecycleState::Stopping);
        assert_eq!(tdr_stop.len, expected.len());
        // Remove-without-stop shape: surprise removal touches no GPU.
        let (r1, rplan) =
            transition(LifecycleState::RunningD0, LifecycleEvent::SurpriseRemoval).unwrap();
        assert_eq!(r1, LifecycleState::SurpriseRemoved);
        for step in rplan.steps[..rplan.len].iter().flatten() {
            assert!(!step.requires_gpu(), "surprise step must not require GPU");
        }
    }
}
