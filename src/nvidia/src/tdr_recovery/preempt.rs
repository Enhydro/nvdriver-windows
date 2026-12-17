//! `DxgkDdiPreemptCommand` mandatory-success pure decision (spec
//! §1.4/§2.4).
//!
//! Public contract (Microsoft Learn "DxgkDdiPreemptCommand"):
//! DISPATCH_LEVEL, nonpageable; any non-success return bugchecks as
//! `0x119` with parameter 1 = `0x2`. When hardware already finished and
//! completions were reported, the driver reports the preemption info
//! without submitting a preempt fence.

use super::TdrDdiOutcome;

/// `DxgkDdiPreemptCommand` action shape (§1.4). Success is mandatory
/// on every path; a null args/context is logged and still returns
/// success (the old `INVALID_PARAMETER` is the `0x119` p1=`0x2` shape).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreemptAction {
    /// Null args/context: log only and return success.
    MissingArguments,
    /// Hardware already finished and completions were reported: report
    /// the preemption info, do not submit a preempt fence.
    ReportCompletedOnly {
        /// Last completed fence reported in the notify payload.
        last_completed_fence: u32,
    },
    /// Work is pending: record/submit the preempt fence and notify.
    SubmitPreempt {
        /// Preemption fence ID used for the preempt operation.
        preemption_fence_id: u32,
    },
}

/// Pure `DxgkDdiPreemptCommand` decision.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreemptCommandDecision {
    /// Always `Success` (mandatory-success contract).
    pub outcome: TdrDdiOutcome,
    /// Action shape for the seat.
    pub action: PreemptAction,
    /// Whether to emit the `DXGK_INTERRUPT_DMA_PREEMPTED` notify.
    pub notify_dma_preempted: bool,
}

/// Pure `DxgkDdiPreemptCommand` decision. `work_pending` is the
/// caller's serial-order check (`last_submitted` ahead of
/// `last_notified`).
pub const fn preempt_command_decision(
    args_present: bool,
    context_present: bool,
    preemption_fence_id: u32,
    work_pending: bool,
    last_completed_fence: u32,
) -> PreemptCommandDecision {
    if !args_present || !context_present {
        PreemptCommandDecision {
            outcome: TdrDdiOutcome::Success,
            action: PreemptAction::MissingArguments,
            notify_dma_preempted: false,
        }
    } else if !work_pending {
        PreemptCommandDecision {
            outcome: TdrDdiOutcome::Success,
            action: PreemptAction::ReportCompletedOnly {
                last_completed_fence,
            },
            notify_dma_preempted: true,
        }
    } else {
        PreemptCommandDecision {
            outcome: TdrDdiOutcome::Success,
            action: PreemptAction::SubmitPreempt {
                preemption_fence_id,
            },
            notify_dma_preempted: true,
        }
    }
}

#[cfg(test)]
#[path = "preempt/tests.rs"]
mod tests;
