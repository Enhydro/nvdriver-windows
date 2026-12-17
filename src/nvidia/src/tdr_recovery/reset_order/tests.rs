//! Sibling tests for the reset/restart order and GSP/FLR exclusion.

use super::*;
use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::power_lifecycle_model::{self, LifecycleEvent, LifecycleState};
use crate::tdr_recovery::TdrDdiOutcome;

const ALL_ARCH: [ArchFamily; 11] = [
    ArchFamily::Maxwell1,
    ArchFamily::Maxwell2,
    ArchFamily::Pascal,
    ArchFamily::Volta,
    ArchFamily::Turing,
    ArchFamily::Ampere,
    ArchFamily::Hopper,
    ArchFamily::Ada,
    ArchFamily::Blackwell1,
    ArchFamily::Blackwell2,
    ArchFamily::Rubin,
];

const ALL_STATES: [LifecycleState; 10] = [
    LifecycleState::Uninitialized,
    LifecycleState::Starting,
    LifecycleState::RunningD0,
    LifecycleState::TransitioningD3,
    LifecycleState::SleepingD3,
    LifecycleState::ResumingD0,
    LifecycleState::Stopping,
    LifecycleState::Stopped,
    LifecycleState::SurpriseRemoved,
    LifecycleState::TdrResetting,
];

#[test]
fn reset_order_pins_spec_section_4_sequence() {
    use TdrResetOrderStep::*;
    assert_eq!(
        TDR_RESET_ORDER,
        [
            LifecycleFlipFirst,
            ClearCrtcVsyncEnable,
            DrainFlipChain,
            UnbindNotifier,
            DisableRunlistDoorbell,
            StopChannel,
            PreemptRunlist,
            ResetEngine,
            FenceDisposition,
            CoreStateFlip,
            ReinitializeChannelRings,
            RestoreHeadState,
            MarkRestartReady,
        ]
    );
    assert_eq!(TDR_RESET_ORDER.len(), TDR_RESET_ORDER_LEN);
    let pos = |step| TDR_RESET_ORDER.iter().position(|s| *s == step).unwrap();
    assert_eq!(pos(LifecycleFlipFirst), 0);
    assert!(pos(LifecycleFlipFirst) < pos(ClearCrtcVsyncEnable));
    assert!(pos(ClearCrtcVsyncEnable) < pos(DrainFlipChain));
    assert!(pos(DrainFlipChain) < pos(UnbindNotifier));
    assert!(pos(UnbindNotifier) < pos(DisableRunlistDoorbell));
    assert!(pos(DisableRunlistDoorbell) < pos(StopChannel));
    assert!(pos(StopChannel) < pos(PreemptRunlist));
    assert!(pos(PreemptRunlist) < pos(ResetEngine));
    assert!(pos(ResetEngine) < pos(FenceDisposition));
    assert!(pos(FenceDisposition) < pos(CoreStateFlip));
    assert!(pos(CoreStateFlip) < pos(ReinitializeChannelRings));
    assert!(pos(ReinitializeChannelRings) < pos(RestoreHeadState));
    assert!(pos(RestoreHeadState) < pos(MarkRestartReady));
}

#[test]
fn reset_order_decisions_scope_disp_gsp_and_never_flr() {
    for scope in [TdrResetScope::AdapterWide, TdrResetScope::PerEngine] {
        for arch in ALL_ARCH {
            for wired in [false, true] {
                let d = tdr_reset_order_decision(scope, arch, wired);
                assert_eq!(d.steps, TDR_RESET_ORDER);
                assert_eq!(d.len, TDR_RESET_ORDER_LEN);
                assert_eq!(d.scope, scope);
                assert!(d.flr_forbidden);
                assert_eq!(d.quiesce_hw_wired, TDR_QUIESCE_HW_WIRED);
                assert_eq!(d.gsp_action, tdr_gsp_reset_action(arch, wired));
                assert_eq!(
                    d.fence_disposition,
                    match scope {
                        TdrResetScope::AdapterWide => {
                            TdrFenceDisposition::AdvanceToSubmittedAdapterWide
                        }
                        TdrResetScope::PerEngine => TdrFenceDisposition::ClampAbortedFence,
                    }
                );
            }
        }
    }
}

#[test]
fn gsp_reset_is_ga104_noop_never_flr_and_fail_closed_unwired() {
    assert!(!tdr_may_use_flr());
    for arch in ALL_ARCH {
        for wired in [false, true] {
            let want = if !arch.requires_gsp() {
                TdrGspResetAction::LogOnlyNoOp
            } else if wired {
                TdrGspResetAction::GspRmRpc
            } else {
                TdrGspResetAction::FailClosedUnwired
            };
            assert_eq!(
                tdr_gsp_reset_action(arch, wired),
                want,
                "{arch:?} wired={wired}"
            );
        }
    }
    // GA104 (Ampere) has no GSP-RM TDR executor: log-only/no-op
    // regardless of the GSP-RM RPC gate state; never FLR.
    assert_eq!(
        tdr_gsp_reset_action(ArchFamily::Ampere, false),
        TdrGspResetAction::LogOnlyNoOp
    );
    assert_eq!(
        tdr_gsp_reset_action(ArchFamily::Ampere, true),
        TdrGspResetAction::LogOnlyNoOp
    );
    // Hopper+ requires GSP-RM; unwired must fail closed, never FLR.
    assert_eq!(
        tdr_gsp_reset_action(ArchFamily::Hopper, false),
        TdrGspResetAction::FailClosedUnwired
    );
    assert_eq!(
        tdr_gsp_reset_action(ArchFamily::Hopper, true),
        TdrGspResetAction::GspRmRpc
    );
}

#[test]
fn lifecycle_transition_matrix_matches_power_model() {
    for state in ALL_STATES {
        let reset = tdr_lifecycle_transition(state, true);
        let want_reset = power_lifecycle_model::transition(state, LifecycleEvent::TdrReset);
        assert_eq!(reset.ok, want_reset.is_ok());
        match want_reset {
            Ok((to, plan)) => {
                assert_eq!(reset.from, state);
                assert_eq!(reset.to, to);
                assert_eq!(reset.to, LifecycleState::TdrResetting);
                assert_eq!(reset.plan_len, plan.len as u64);
                assert_eq!(reset.plan_len, 5);
            }
            Err(_) => {
                assert_eq!(reset.from, state);
                assert_eq!(reset.to, state);
                assert_eq!(reset.plan_len, 0);
            }
        }
        let restart = tdr_lifecycle_transition(state, false);
        let want_restart = power_lifecycle_model::transition(state, LifecycleEvent::TdrRestart);
        assert_eq!(restart.ok, want_restart.is_ok());
        match want_restart {
            Ok((to, plan)) => {
                assert_eq!(restart.from, state);
                assert_eq!(restart.to, to);
                assert_eq!(restart.to, LifecycleState::RunningD0);
                assert_eq!(restart.plan_len, plan.len as u64);
                assert_eq!(restart.plan_len, 2);
            }
            Err(_) => {
                assert_eq!(restart.from, state);
                assert_eq!(restart.to, state);
                assert_eq!(restart.plan_len, 0);
            }
        }
    }
}

#[test]
fn reset_from_timeout_decision_status_lifecycle_and_order() {
    for state in ALL_STATES {
        for scope in [TdrResetScope::AdapterWide, TdrResetScope::PerEngine] {
            for args in [false, true] {
                let d = reset_from_timeout_decision(args, state, scope, ArchFamily::Ampere, false);
                assert_eq!(
                    d.outcome,
                    if args {
                        TdrDdiOutcome::Success
                    } else {
                        TdrDdiOutcome::InvalidParameter
                    }
                );
                assert_eq!(d.lifecycle, tdr_lifecycle_transition(state, true));
                assert_eq!(
                    d.order,
                    tdr_reset_order_decision(scope, ArchFamily::Ampere, false)
                );
                assert!(d.order.flr_forbidden);
            }
        }
    }
    let ok = reset_from_timeout_decision(
        true,
        LifecycleState::RunningD0,
        TdrResetScope::AdapterWide,
        ArchFamily::Ampere,
        false,
    );
    assert!(ok.lifecycle.ok);
    assert_eq!(ok.lifecycle.to, LifecycleState::TdrResetting);
}

#[test]
fn restart_order_and_decision_matrix() {
    use TdrRestartOrderStep::*;
    assert_eq!(
        TDR_RESTART_ORDER,
        [
            LifecycleFlipRestart,
            RearmProofChain,
            RearmFlipChain,
            CoreStateRestart,
        ]
    );
    for state in ALL_STATES {
        for args in [false, true] {
            for code in [0u64, 1, 2, 3, 99, u64::MAX] {
                let d = restart_from_timeout_decision(args, state, code);
                assert_eq!(
                    d.outcome,
                    if args {
                        TdrDdiOutcome::Success
                    } else {
                        TdrDdiOutcome::InvalidParameter
                    }
                );
                assert_eq!(d.order, TDR_RESTART_ORDER);
                assert_eq!(d.chain_restart_code, code);
                assert!(d.must_return_success);
                assert_eq!(d.lifecycle, tdr_lifecycle_transition(state, false));
            }
        }
    }
}
