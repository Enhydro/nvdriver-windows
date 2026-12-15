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

const ALL_EVENTS: [LifecycleEvent; 10] = [
    LifecycleEvent::StartDevice,
    LifecycleEvent::StartComplete,
    LifecycleEvent::SetPowerD3,
    LifecycleEvent::SetPowerD0,
    LifecycleEvent::PowerComplete,
    LifecycleEvent::StopDevice,
    LifecycleEvent::StopComplete,
    LifecycleEvent::SurpriseRemoval,
    LifecycleEvent::TdrReset,
    LifecycleEvent::TdrRestart,
];

#[test]
fn transition_table_full_sweep() {
    // [A] Doc table: exactly 21 of the 100 (state, event) pairs are
    // legal; everything else is BadTransition, never a silent no-op.
    let valid: [(LifecycleState, LifecycleEvent, LifecycleState); 21] = [
        (
            LifecycleState::Uninitialized,
            LifecycleEvent::StartDevice,
            LifecycleState::Starting,
        ),
        (
            LifecycleState::Starting,
            LifecycleEvent::StartComplete,
            LifecycleState::RunningD0,
        ),
        (
            LifecycleState::RunningD0,
            LifecycleEvent::SetPowerD3,
            LifecycleState::TransitioningD3,
        ),
        (
            LifecycleState::TransitioningD3,
            LifecycleEvent::PowerComplete,
            LifecycleState::SleepingD3,
        ),
        (
            LifecycleState::SleepingD3,
            LifecycleEvent::SetPowerD0,
            LifecycleState::ResumingD0,
        ),
        (
            LifecycleState::ResumingD0,
            LifecycleEvent::PowerComplete,
            LifecycleState::RunningD0,
        ),
        (
            LifecycleState::SleepingD3,
            LifecycleEvent::SetPowerD3,
            LifecycleState::SleepingD3,
        ),
        (
            LifecycleState::RunningD0,
            LifecycleEvent::SetPowerD0,
            LifecycleState::RunningD0,
        ),
        (
            LifecycleState::RunningD0,
            LifecycleEvent::StopDevice,
            LifecycleState::Stopping,
        ),
        (
            LifecycleState::SleepingD3,
            LifecycleEvent::StopDevice,
            LifecycleState::Stopping,
        ),
        (
            LifecycleState::TdrResetting,
            LifecycleEvent::StopDevice,
            LifecycleState::Stopping,
        ),
        (
            LifecycleState::Stopping,
            LifecycleEvent::StopComplete,
            LifecycleState::Stopped,
        ),
        (
            LifecycleState::RunningD0,
            LifecycleEvent::TdrReset,
            LifecycleState::TdrResetting,
        ),
        (
            LifecycleState::TdrResetting,
            LifecycleEvent::TdrRestart,
            LifecycleState::RunningD0,
        ),
        (
            LifecycleState::Starting,
            LifecycleEvent::SurpriseRemoval,
            LifecycleState::SurpriseRemoved,
        ),
        (
            LifecycleState::RunningD0,
            LifecycleEvent::SurpriseRemoval,
            LifecycleState::SurpriseRemoved,
        ),
        (
            LifecycleState::TransitioningD3,
            LifecycleEvent::SurpriseRemoval,
            LifecycleState::SurpriseRemoved,
        ),
        (
            LifecycleState::SleepingD3,
            LifecycleEvent::SurpriseRemoval,
            LifecycleState::SurpriseRemoved,
        ),
        (
            LifecycleState::ResumingD0,
            LifecycleEvent::SurpriseRemoval,
            LifecycleState::SurpriseRemoved,
        ),
        (
            LifecycleState::Stopping,
            LifecycleEvent::SurpriseRemoval,
            LifecycleState::SurpriseRemoved,
        ),
        (
            LifecycleState::TdrResetting,
            LifecycleEvent::SurpriseRemoval,
            LifecycleState::SurpriseRemoved,
        ),
    ];
    let mut ok_count = 0usize;
    let mut si = 0;
    while si < ALL_STATES.len() {
        let mut ei = 0;
        while ei < ALL_EVENTS.len() {
            let (state, event) = (ALL_STATES[si], ALL_EVENTS[ei]);
            let want = valid.iter().find(|v| v.0 == state && v.1 == event);
            match (transition(state, event), want) {
                (Ok((next, _)), Some(w)) => {
                    ok_count += 1;
                    assert_eq!(next, w.2, "{state:?} + {event:?}");
                }
                (Err(LifecycleError::BadTransition), None) => {}
                (got, w) => panic!("{state:?} + {event:?}: got {got:?}, valid={w:?}"),
            }
            ei += 1;
        }
        si += 1;
    }
    assert_eq!(ok_count, 21);
}

#[test]
fn submissions_allowed_only_running() {
    // [A] Doc rule: new submissions are accepted only in RunningD0.
    let mut i = 0;
    while i < ALL_STATES.len() {
        assert_eq!(
            submissions_allowed(ALL_STATES[i]),
            ALL_STATES[i] == LifecycleState::RunningD0,
            "{:?}",
            ALL_STATES[i]
        );
        i += 1;
    }
}

#[test]
fn requires_gpu_classification_all_steps() {
    // [A] Exactly the nine CPU-side steps need no live GPU; every
    // other step (bring-up, display power, teardown, TDR rebuild)
    // does. This is the structural surprise-removal invariant set.
    let cpu_only = [
        LifecycleStep::MapPciBars,
        LifecycleStep::UnmapBars,
        LifecycleStep::QuiesceSubmissions,
        LifecycleStep::DrainFences { timeout_ms: 0 },
        LifecycleStep::ForcePreempt,
        LifecycleStep::AbandonFences,
        LifecycleStep::ReleaseCpuState,
        LifecycleStep::NotifyOsStopped,
        LifecycleStep::ResumeSubmissions,
    ];
    let gpu_steps = [
        LifecycleStep::EnableInterrupts,
        LifecycleStep::BootGspRm,
        LifecycleStep::InitVidMm,
        LifecycleStep::InitFences,
        LifecycleStep::InitChannels,
        LifecycleStep::InitVidSch,
        LifecycleStep::InitDisplayEvo,
        LifecycleStep::SaveHeadState,
        LifecycleStep::BlankHeads,
        LifecycleStep::PowerDownToD3,
        LifecycleStep::PowerUpToD0,
        LifecycleStep::RestoreHeadState,
        LifecycleStep::UnblankHeads,
        LifecycleStep::TeardownDisplay,
        LifecycleStep::TeardownChannels,
        LifecycleStep::TeardownVidMm,
        LifecycleStep::TeardownGspRm,
        LifecycleStep::DisableInterrupts,
        LifecycleStep::ResetGspRm,
        LifecycleStep::ReinitializeChannels,
    ];
    let mut i = 0;
    while i < cpu_only.len() {
        assert!(!cpu_only[i].requires_gpu(), "{:?}", cpu_only[i]);
        i += 1;
    }
    let mut j = 0;
    while j < gpu_steps.len() {
        assert!(gpu_steps[j].requires_gpu(), "{:?}", gpu_steps[j]);
        j += 1;
    }
    // Drain timeout does not change the classification.
    assert!(!LifecycleStep::DrainFences {
        timeout_ms: u32::MAX
    }
    .requires_gpu());
}

#[test]
fn exact_plan_sequences() {
    // [A] Doc orders, step for step: bring-up, D3 suspend head
    // (quiesce-first), D0 resume, stop (quiesce + reverse teardown +
    // notify), TDR reset/restart, surprise removal.
    let (_, start) =
        transition(LifecycleState::Uninitialized, LifecycleEvent::StartDevice).unwrap();
    assert_eq!(start.len, 8);
    let bring = [
        LifecycleStep::MapPciBars,
        LifecycleStep::EnableInterrupts,
        LifecycleStep::BootGspRm,
        LifecycleStep::InitVidMm,
        LifecycleStep::InitFences,
        LifecycleStep::InitChannels,
        LifecycleStep::InitVidSch,
        LifecycleStep::InitDisplayEvo,
    ];
    let mut i = 0;
    while i < bring.len() {
        assert_eq!(start.steps[i], Some(bring[i]));
        i += 1;
    }
    let (_, d3) = transition(LifecycleState::RunningD0, LifecycleEvent::SetPowerD3).unwrap();
    let want_d3 = [
        LifecycleStep::QuiesceSubmissions,
        LifecycleStep::DrainFences {
            timeout_ms: DRAIN_TIMEOUT_MS,
        },
        LifecycleStep::ForcePreempt,
        LifecycleStep::AbandonFences,
        LifecycleStep::SaveHeadState,
        LifecycleStep::BlankHeads,
        LifecycleStep::PowerDownToD3,
    ];
    assert_eq!(d3.len, want_d3.len());
    let mut i = 0;
    while i < want_d3.len() {
        assert_eq!(d3.steps[i], Some(want_d3[i]));
        i += 1;
    }
    let (_, d0) = transition(LifecycleState::SleepingD3, LifecycleEvent::SetPowerD0).unwrap();
    let want_d0 = [
        LifecycleStep::PowerUpToD0,
        LifecycleStep::RestoreHeadState,
        LifecycleStep::UnblankHeads,
        LifecycleStep::ResumeSubmissions,
    ];
    assert_eq!(d0.len, want_d0.len());
    let mut i = 0;
    while i < want_d0.len() {
        assert_eq!(d0.steps[i], Some(want_d0[i]));
        i += 1;
    }
    let (_, stop) = transition(LifecycleState::RunningD0, LifecycleEvent::StopDevice).unwrap();
    let want_stop = [
        LifecycleStep::QuiesceSubmissions,
        LifecycleStep::DrainFences {
            timeout_ms: DRAIN_TIMEOUT_MS,
        },
        LifecycleStep::ForcePreempt,
        LifecycleStep::AbandonFences,
        LifecycleStep::TeardownDisplay,
        LifecycleStep::TeardownChannels,
        LifecycleStep::TeardownVidMm,
        LifecycleStep::TeardownGspRm,
        LifecycleStep::DisableInterrupts,
        LifecycleStep::UnmapBars,
        LifecycleStep::NotifyOsStopped,
    ];
    assert_eq!(stop.len, want_stop.len());
    let mut i = 0;
    while i < want_stop.len() {
        assert_eq!(stop.steps[i], Some(want_stop[i]));
        i += 1;
    }
    let (_, tdr) = transition(LifecycleState::RunningD0, LifecycleEvent::TdrReset).unwrap();
    let want_tdr = [
        LifecycleStep::ForcePreempt,
        LifecycleStep::AbandonFences,
        LifecycleStep::ResetGspRm,
        LifecycleStep::ReinitializeChannels,
        LifecycleStep::RestoreHeadState,
    ];
    assert_eq!(tdr.len, want_tdr.len());
    let mut i = 0;
    while i < want_tdr.len() {
        assert_eq!(tdr.steps[i], Some(want_tdr[i]));
        i += 1;
    }
    let (_, restart) =
        transition(LifecycleState::TdrResetting, LifecycleEvent::TdrRestart).unwrap();
    assert_eq!(restart.len, 2);
    assert_eq!(restart.steps[0], Some(LifecycleStep::UnblankHeads));
    assert_eq!(restart.steps[1], Some(LifecycleStep::ResumeSubmissions));
    let (_, removal) =
        transition(LifecycleState::RunningD0, LifecycleEvent::SurpriseRemoval).unwrap();
    let want_removal = [
        LifecycleStep::QuiesceSubmissions,
        LifecycleStep::AbandonFences,
        LifecycleStep::ReleaseCpuState,
        LifecycleStep::NotifyOsStopped,
    ];
    assert_eq!(removal.len, want_removal.len());
    let mut i = 0;
    while i < want_removal.len() {
        assert_eq!(removal.steps[i], Some(want_removal[i]));
        i += 1;
    }
}

#[test]
fn stop_plan_same_from_running_sleeping_tdr() {
    // [A] Doc: StopDevice from RunningD0, SleepingD3, or TdrResetting
    // runs the identical quiesce + teardown + notify plan.
    let (_, from_running) =
        transition(LifecycleState::RunningD0, LifecycleEvent::StopDevice).unwrap();
    for from in [LifecycleState::SleepingD3, LifecycleState::TdrResetting] {
        let (next, plan) = transition(from, LifecycleEvent::StopDevice).unwrap();
        assert_eq!(next, LifecycleState::Stopping);
        assert_eq!(plan, from_running, "stop from {from:?}");
    }
}

#[test]
fn plan_overflow_boundaries() {
    // [A] Plans fail closed at MAX_LIFECYCLE_STEPS: the overflowing
    // push errors and leaves the plan untouched; a quiesce appended
    // to a nearly-full plan stops exactly at capacity.
    let mut plan = LifecyclePlan::empty();
    let mut n = 0;
    while n < MAX_LIFECYCLE_STEPS {
        plan.push(LifecycleStep::QuiesceSubmissions).unwrap();
        n += 1;
    }
    assert_eq!(plan.len, MAX_LIFECYCLE_STEPS);
    assert_eq!(
        plan.push(LifecycleStep::QuiesceSubmissions),
        Err(LifecycleError::PlanOverflow)
    );
    assert_eq!(plan.len, MAX_LIFECYCLE_STEPS);
    let mut almost = LifecyclePlan::empty();
    let mut n = 0;
    while n + 1 < MAX_LIFECYCLE_STEPS {
        almost.push(LifecycleStep::QuiesceSubmissions).unwrap();
        n += 1;
    }
    assert_eq!(
        plan_quiesce(&mut almost, 1),
        Err(LifecycleError::PlanOverflow)
    );
    assert_eq!(almost.len, MAX_LIFECYCLE_STEPS);
    assert_eq!(
        almost.steps[MAX_LIFECYCLE_STEPS - 1],
        Some(LifecycleStep::QuiesceSubmissions)
    );
}

#[test]
fn subsystem_tags_and_encode_uniqueness() {
    // [A] Subsystem groups per doc (PCI/IRQ 1, GSP-RM 2, VidMm 3,
    // channels 4, display 5, other 0); every step encodes to a
    // distinct tag and DrainFences carries its timeout as the arg.
    for (step, want) in [
        (LifecycleStep::MapPciBars, 1u8),
        (LifecycleStep::DisableInterrupts, 1),
        (LifecycleStep::BootGspRm, 2),
        (LifecycleStep::ResetGspRm, 2),
        (LifecycleStep::InitFences, 3),
        (LifecycleStep::TeardownVidMm, 3),
        (LifecycleStep::InitVidSch, 4),
        (LifecycleStep::ReinitializeChannels, 4),
        (LifecycleStep::SaveHeadState, 5),
        (LifecycleStep::UnblankHeads, 5),
        (LifecycleStep::QuiesceSubmissions, 0),
        (LifecycleStep::DrainFences { timeout_ms: 1 }, 0),
        (LifecycleStep::NotifyOsStopped, 0),
        (LifecycleStep::ReleaseCpuState, 0),
    ] {
        assert_eq!(subsystem(step), want, "{step:?}");
    }
    let all = [
        LifecycleStep::MapPciBars,
        LifecycleStep::EnableInterrupts,
        LifecycleStep::BootGspRm,
        LifecycleStep::InitVidMm,
        LifecycleStep::InitFences,
        LifecycleStep::InitChannels,
        LifecycleStep::InitVidSch,
        LifecycleStep::InitDisplayEvo,
        LifecycleStep::QuiesceSubmissions,
        LifecycleStep::DrainFences { timeout_ms: 12345 },
        LifecycleStep::ForcePreempt,
        LifecycleStep::AbandonFences,
        LifecycleStep::SaveHeadState,
        LifecycleStep::BlankHeads,
        LifecycleStep::PowerDownToD3,
        LifecycleStep::PowerUpToD0,
        LifecycleStep::RestoreHeadState,
        LifecycleStep::UnblankHeads,
        LifecycleStep::ResumeSubmissions,
        LifecycleStep::TeardownDisplay,
        LifecycleStep::TeardownChannels,
        LifecycleStep::TeardownVidMm,
        LifecycleStep::TeardownGspRm,
        LifecycleStep::DisableInterrupts,
        LifecycleStep::UnmapBars,
        LifecycleStep::ResetGspRm,
        LifecycleStep::ReinitializeChannels,
        LifecycleStep::ReleaseCpuState,
        LifecycleStep::NotifyOsStopped,
    ];
    let mut seen = [false; 64];
    let mut i = 0;
    while i < all.len() {
        let mut plan = LifecyclePlan::empty();
        plan.push(all[i]).unwrap();
        let mut buf = [0u8; 8];
        let n = encode_plan(&plan, &mut buf);
        assert_eq!(n, 8);
        let tag = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
        assert!((1..=29).contains(&tag), "step {:?} tag {tag}", all[i]);
        assert!(!seen[tag as usize], "duplicate tag {tag}");
        seen[tag as usize] = true;
        if i == 9 {
            let arg = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]);
            assert_eq!(arg, 12345);
        }
        i += 1;
    }
}

#[test]
fn idempotent_and_terminal_states() {
    // [A] Idempotent re-requests return the same state with an empty
    // plan; SurpriseRemoved and Stopped reject every event.
    let (same, empty) = transition(LifecycleState::RunningD0, LifecycleEvent::SetPowerD0).unwrap();
    assert_eq!((same, empty.len), (LifecycleState::RunningD0, 0));
    for terminal in [LifecycleState::SurpriseRemoved, LifecycleState::Stopped] {
        let mut ei = 0;
        while ei < ALL_EVENTS.len() {
            assert_eq!(
                transition(terminal, ALL_EVENTS[ei]),
                Err(LifecycleError::BadTransition),
                "{terminal:?} + {:?}",
                ALL_EVENTS[ei]
            );
            ei += 1;
        }
    }
    // Uninitialized is not a live state: surprise removal is rejected.
    assert_eq!(
        transition(
            LifecycleState::Uninitialized,
            LifecycleEvent::SurpriseRemoval
        ),
        Err(LifecycleError::BadTransition)
    );
}
