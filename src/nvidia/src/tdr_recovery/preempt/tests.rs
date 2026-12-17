//! Sibling tests for the mandatory-success `PreemptCommand` decision.

use super::*;
use crate::tdr_recovery::TdrDdiOutcome;

#[test]
fn preempt_command_always_succeeds() {
    for args in [false, true] {
        for ctx in [false, true] {
            for pending in [false, true] {
                for fence in [0u32, 1, 7, 0xffff_ffff] {
                    for completed in [0u32, 7, 0xffff_ffff] {
                        let d = preempt_command_decision(args, ctx, fence, pending, completed);
                        assert_eq!(d.outcome, TdrDdiOutcome::Success);
                        if !args || !ctx {
                            assert_eq!(d.action, PreemptAction::MissingArguments);
                            assert!(!d.notify_dma_preempted);
                        } else if !pending {
                            assert_eq!(
                                d.action,
                                PreemptAction::ReportCompletedOnly {
                                    last_completed_fence: completed,
                                }
                            );
                            assert!(d.notify_dma_preempted);
                        } else {
                            assert_eq!(
                                d.action,
                                PreemptAction::SubmitPreempt {
                                    preemption_fence_id: fence,
                                }
                            );
                            assert!(d.notify_dma_preempted);
                        }
                    }
                }
            }
        }
    }
}
