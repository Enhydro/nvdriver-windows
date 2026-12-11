//! Tests for `power_lifecycle_model` (`[A]` static vectors, no VM/H).
use super::*;

fn has_step(plan: &LifecyclePlan, want: LifecycleStep) -> bool {
    let mut i = 0;
    while i < plan.len {
        if plan.steps[i] == Some(want) {
            return true;
        }
        i += 1;
    }
    false
}

#[test]
fn full_boot_cycle() {
    let (s1, p1) = transition(LifecycleState::Uninitialized, LifecycleEvent::StartDevice).unwrap();
    assert_eq!(s1, LifecycleState::Starting);
    // Bring-up order: PCI -> GSP -> VidMm -> channels -> display.
    assert_eq!(p1.steps[0], Some(LifecycleStep::MapPciBars));
    assert_eq!(p1.steps[7], Some(LifecycleStep::InitDisplayEvo));
    let (s2, _) = transition(s1, LifecycleEvent::StartComplete).unwrap();
    assert_eq!(s2, LifecycleState::RunningD0);
    assert!(submissions_allowed(s2));
}

#[test]
fn teardown_is_strict_reverse_of_bring_up() {
    let (bring, _) =
        transition(LifecycleState::Uninitialized, LifecycleEvent::StartDevice).unwrap();
    assert_eq!(bring, LifecycleState::Starting);
    // Reconstruct the bring-up tag sequence from the start plan.
    let (_, start_plan) =
        transition(LifecycleState::Uninitialized, LifecycleEvent::StartDevice).unwrap();
    let (stop_state, stop_plan) =
        transition(LifecycleState::RunningD0, LifecycleEvent::StopDevice).unwrap();
    assert_eq!(stop_state, LifecycleState::Stopping);
    // Teardown subsystem order must be the strict reverse of bring-up:
    // bring-up [1,1,2,3,3,4,4,5] -> teardown [5,4,3,2,1,1].
    let mut tags = [0u8; 6];
    let mut n = 0usize;
    let mut i = 0;
    while i < stop_plan.len {
        if let Some(s) = stop_plan.steps[i] {
            let t = subsystem(s);
            if t != 0 {
                tags[n] = t;
                n += 1;
            }
        }
        i += 1;
    }
    assert_eq!(&tags[..n], &[5, 4, 3, 2, 1, 1]);
    // And the bring-up start plan shows the forward order.
    let mut fwd = [0u8; 8];
    let mut m = 0usize;
    let mut j = 0;
    while j < start_plan.len {
        if let Some(s) = start_plan.steps[j] {
            fwd[m] = subsystem(s);
            m += 1;
        }
        j += 1;
    }
    assert_eq!(&fwd[..m], &[1, 1, 2, 3, 3, 4, 4, 5]);
    assert!(!submissions_allowed(stop_state));
}

#[test]
fn d3_sleep_resume_cycle() {
    let (t, p_d3) = transition(LifecycleState::RunningD0, LifecycleEvent::SetPowerD3).unwrap();
    assert_eq!(t, LifecycleState::TransitioningD3);
    // Quiesce + drain + save + blank + power-down, in that order.
    assert!(has_step(&p_d3, LifecycleStep::QuiesceSubmissions));
    assert!(has_step(
        &p_d3,
        LifecycleStep::DrainFences {
            timeout_ms: DRAIN_TIMEOUT_MS
        }
    ));
    assert!(has_step(&p_d3, LifecycleStep::SaveHeadState));
    assert!(has_step(&p_d3, LifecycleStep::BlankHeads));
    assert!(has_step(&p_d3, LifecycleStep::PowerDownToD3));
    assert!(!submissions_allowed(t));
    let (s, _) = transition(t, LifecycleEvent::PowerComplete).unwrap();
    assert_eq!(s, LifecycleState::SleepingD3);
    assert!(!submissions_allowed(s));
    let (r, p_d0) = transition(s, LifecycleEvent::SetPowerD0).unwrap();
    assert_eq!(r, LifecycleState::ResumingD0);
    assert!(has_step(&p_d0, LifecycleStep::PowerUpToD0));
    assert!(has_step(&p_d0, LifecycleStep::RestoreHeadState));
    assert!(has_step(&p_d0, LifecycleStep::UnblankHeads));
    assert!(has_step(&p_d0, LifecycleStep::ResumeSubmissions));
    let (run, _) = transition(r, LifecycleEvent::PowerComplete).unwrap();
    assert_eq!(run, LifecycleState::RunningD0);
    assert!(submissions_allowed(run));
    // Idempotent re-requests are no-ops, not errors.
    let (same, empty) = transition(LifecycleState::SleepingD3, LifecycleEvent::SetPowerD3).unwrap();
    assert_eq!((same, empty.len), (LifecycleState::SleepingD3, 0));
}

#[test]
fn quiesce_drain_then_abandon() {
    // The drain plan bounds the wait and always schedules forced
    // preemption + abandonment: the shutdown-hang bisection point.
    let mut plan = LifecyclePlan::empty();
    plan_quiesce(&mut plan, 100).unwrap();
    assert_eq!(
        plan.steps[1],
        Some(LifecycleStep::DrainFences { timeout_ms: 100 })
    );
    assert!(has_step(&plan, LifecycleStep::ForcePreempt));
    assert!(has_step(&plan, LifecycleStep::AbandonFences));
}

#[test]
fn surprise_removal_never_touches_gpu() {
    let states = [
        LifecycleState::Starting,
        LifecycleState::RunningD0,
        LifecycleState::TransitioningD3,
        LifecycleState::SleepingD3,
        LifecycleState::ResumingD0,
        LifecycleState::Stopping,
        LifecycleState::TdrResetting,
    ];
    let mut k = 0;
    while k < states.len() {
        let (s, plan) = transition(states[k], LifecycleEvent::SurpriseRemoval).unwrap();
        assert_eq!(s, LifecycleState::SurpriseRemoved);
        let mut i = 0;
        while i < plan.len {
            if let Some(step) = plan.steps[i] {
                assert!(!step.requires_gpu());
            }
            i += 1;
        }
        assert!(!submissions_allowed(s));
        k += 1;
    }
    // Terminal: nothing leaves SurpriseRemoved.
    assert_eq!(
        transition(LifecycleState::SurpriseRemoved, LifecycleEvent::SetPowerD0),
        Err(LifecycleError::BadTransition)
    );
}

#[test]
fn tdr_reset_restart_cycle() {
    let (t, p_reset) = transition(LifecycleState::RunningD0, LifecycleEvent::TdrReset).unwrap();
    assert_eq!(t, LifecycleState::TdrResetting);
    assert!(has_step(&p_reset, LifecycleStep::ForcePreempt));
    assert!(has_step(&p_reset, LifecycleStep::AbandonFences));
    assert!(has_step(&p_reset, LifecycleStep::ResetGspRm));
    assert!(has_step(&p_reset, LifecycleStep::ReinitializeChannels));
    assert!(!submissions_allowed(t));
    let (run, p_restart) = transition(t, LifecycleEvent::TdrRestart).unwrap();
    assert_eq!(run, LifecycleState::RunningD0);
    assert!(has_step(&p_restart, LifecycleStep::ResumeSubmissions));
    assert!(submissions_allowed(run));
    // TDR then stop still tears down cleanly.
    let (stopping, _) = transition(t, LifecycleEvent::StopDevice).unwrap();
    assert_eq!(stopping, LifecycleState::Stopping);
}

#[test]
fn bad_transitions_rejected() {
    assert_eq!(
        transition(LifecycleState::Uninitialized, LifecycleEvent::SetPowerD0),
        Err(LifecycleError::BadTransition)
    );
    assert_eq!(
        transition(LifecycleState::Stopped, LifecycleEvent::StartDevice),
        Err(LifecycleError::BadTransition)
    );
    assert_eq!(
        transition(LifecycleState::RunningD0, LifecycleEvent::StartDevice),
        Err(LifecycleError::BadTransition)
    );
    assert_eq!(
        transition(LifecycleState::SleepingD3, LifecycleEvent::StopComplete),
        Err(LifecycleError::BadTransition)
    );
    let (stopped, _) = transition(LifecycleState::Stopping, LifecycleEvent::StopComplete).unwrap();
    assert_eq!(stopped, LifecycleState::Stopped);
    assert!(!submissions_allowed(stopped));
}

#[test]
fn determinism_byte_identical() {
    let (s1, p1) = transition(LifecycleState::RunningD0, LifecycleEvent::SetPowerD3).unwrap();
    let (s2, p2) = transition(LifecycleState::RunningD0, LifecycleEvent::SetPowerD3).unwrap();
    assert_eq!((s1, p1), (s2, p2));
    let mut e1 = [0u8; 512];
    let mut e2 = [0u8; 512];
    let n1 = encode_plan(&p1, &mut e1);
    let n2 = encode_plan(&p2, &mut e2);
    assert_eq!(n1, n2);
    assert_eq!(&e1[..n1], &e2[..n2]);
}
