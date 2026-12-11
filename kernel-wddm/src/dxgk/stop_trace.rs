//! Bounded stop-device tracing: `StopBudget` (pure core model) wired to
//! the kernel tick and to one klog tag. See `docs/STOP_DEVICE_LATENCY.md`.
//!
//! IRQL: PASSIVE_LEVEL. Every function here runs only from
//! `DxgkDdiStopDevice`/`DxgkDdiRemoveDevice` (PASSIVE_LEVEL per public WDK
//! `DxgkDdiStopDevice` contract); the tick read is IRQL-safe regardless.

use crate::klog;
use crate::nt::KeQueryUnbiasedInterruptTime;
use nv_win_core::gpu::stop_budget_model::{StopBudget, StopDecision, StopPhase, STOP_BUDGET_MS};

/// klog `c=` code: phase completed / proceeding.
pub const CODE_OK: u64 = 0;
/// klog `c=` code: phase skipped, stop budget already blown.
pub const CODE_SKIP_BUDGET: u64 = 1;
/// klog `c=` code: poller join timed out (thread may still be running).
pub const CODE_POLLER_TIMEOUT: u64 = 2;
/// klog `c=` code: cleanup skipped because the poller is unconfirmed.
pub const CODE_SKIP_POLLER_ALIVE: u64 = 3;

/// Monotonic kernel tick in milliseconds (the injected tick source the
/// pure `StopBudget` model is evaluated against).
#[inline(never)]
pub fn now_ms() -> u64 {
    // SAFETY: KeQueryUnbiasedInterruptTime takes no arguments and is callable at any IRQL (public WDK contract)
    unsafe { KeQueryUnbiasedInterruptTime() / 10_000 }
}

/// Starts a stop budget stamped with the current tick (5 s default cap).
#[inline(never)]
pub fn begin() -> StopBudget {
    StopBudget::with_default_budget(now_ms())
}

/// Starts a stop budget with an explicit cap in milliseconds.
#[inline(never)]
pub fn begin_with_budget_ms(budget_ms: u64) -> StopBudget {
    StopBudget::new(now_ms(), budget_ms)
}

/// Emits the single per-phase `KdStopP` record: `a=` phase id, `b=` elapsed
/// ms since `begin`, `c=` outcome code, `d=` remaining ms. Called once per
/// phase boundary (never per poll iteration), so one stop emits <= 6 lines
/// and the next VM run shows exactly which phase consumed the wall time.
#[inline(never)]
pub fn mark(budget: &StopBudget, phase: StopPhase, code: u64) {
    let now = now_ms();
    klog::record(
        b"KdStopP",
        phase.id(),
        budget.elapsed_ms(now),
        code,
        budget.remaining_ms(now),
    );
}

/// Asks the budget whether `phase` may start now. On `Proceed` nothing is
/// logged (the caller marks completion); on skip exactly one `KdStopP`
/// line is emitted (budget-blown, or poller-alive for `Cleanup`) and the
/// caller must skip the phase's RPC/free work (leak-safe path, see
/// `StopBudget` docs).
#[inline(never)]
pub fn proceed(budget: &mut StopBudget, phase: StopPhase) -> bool {
    match budget.decision_before(phase, now_ms()) {
        StopDecision::Proceed => true,
        StopDecision::SkipTeardown => {
            let code = if phase == StopPhase::Cleanup && !budget.poller_stopped() {
                CODE_SKIP_POLLER_ALIVE
            } else {
                CODE_SKIP_BUDGET
            };
            mark(budget, phase, code);
            false
        }
    }
}

/// The default stop budget cap, re-exported for call-site documentation.
pub const DEFAULT_BUDGET_MS: u64 = STOP_BUDGET_MS;
