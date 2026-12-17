//! Sibling tests for the `QueryEngineStatus` pure decision.

use super::*;
use crate::gpu::power_lifecycle_model::LifecycleState;
use nv_win_abi::wddm_args::ENGINESTATUS_RESPONSIVE;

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
fn query_engine_status_full_matrix() {
    for node in [false, true] {
        for state in ALL_STATES {
            for engine in [0u32, 1, 2, 0xffff_ffff] {
                let d = query_engine_status_decision(node, state, engine);
                let tdr = matches!(state, LifecycleState::TdrResetting);
                let want_responsive = node && !tdr;
                assert_eq!(d.tdr_resetting, tdr);
                assert_eq!(d.responsive, want_responsive, "{state:?} node={node}");
                assert_eq!(
                    d.engine_status,
                    if want_responsive { 1 } else { 0 },
                    "{state:?} node={node}"
                );
                assert_eq!(
                    d.engine_status,
                    if d.responsive {
                        ENGINESTATUS_RESPONSIVE
                    } else {
                        0
                    }
                );
                assert_eq!(d.engine_ordinal_valid, node && engine == 0);
            }
        }
    }
}

#[test]
fn query_engine_status_tdr_resetting_forces_not_responsive() {
    let d = query_engine_status_decision(true, LifecycleState::TdrResetting, 0);
    assert!(d.tdr_resetting);
    assert!(!d.responsive);
    assert_eq!(d.engine_status, 0);
    assert!(d.engine_ordinal_valid);
}

#[test]
fn engine_ordinal_validity_is_single_engine_ordinal_zero() {
    assert!(engine_ordinal_valid(true, 0));
    for e in [1u32, 2, 7, 0x8000_0000, u32::MAX] {
        assert!(!engine_ordinal_valid(true, e), "engine {e}");
    }
    assert!(!engine_ordinal_valid(false, 0));
    assert!(!engine_ordinal_valid(false, 1));
}
