//! `docs/POWER_AER_MULTIGPU_SPEC.md` P1 power-marker pins (`[V]` host-only).
//!
//! Pins `BadTransition -> PwrPlan.to=0xFFFF`, D1/D2 producing no `PwrPlan`
//! line, `SrpPlan.gpu_steps=0` from every live state, and the TDR plan
//! c-discriminator against `src/nvidia/src/gpu/power_lifecycle_model.rs`
//! and the current KMD call-site text. No VM/GPU and no KMD change.

#[path = "support/source_pins.rs"]
mod source_pins;

#[path = "power_pin_support/marker_checks.rs"]
mod marker_checks;
#[path = "power_pin_support/source_text.rs"]
mod source_text;

use marker_checks::{
    check_note_power_mapping, check_note_surprise, check_pwrplan_seat, check_srp_seat,
};
use nv_win_core::gpu::power_lifecycle_model::{
    transition, LifecycleError, LifecycleEvent, LifecyclePlan, LifecycleState, LifecycleStep,
};
use source_text::{fn_block, squash};

fn present_gate_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk/kmdod/present_gate.rs")
}
fn dxgk_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk.rs")
}
fn power_log_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk/power_log.rs")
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

const LIVE_STATES: [LifecycleState; 7] = [
    LifecycleState::Starting,
    LifecycleState::RunningD0,
    LifecycleState::TransitioningD3,
    LifecycleState::SleepingD3,
    LifecycleState::ResumingD0,
    LifecycleState::Stopping,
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

fn plan_steps(plan: &LifecyclePlan) -> Vec<LifecycleStep> {
    let mut out = Vec::new();
    for i in 0..plan.len {
        if let Some(Some(step)) = plan.steps.get(i) {
            out.push(*step);
        }
    }
    out
}

fn gpu_step_count(plan: &LifecyclePlan) -> usize {
    let mut count = 0usize;
    for i in 0..plan.len {
        if let Some(Some(step)) = plan.steps.get(i) {
            if step.requires_gpu() {
                count += 1;
            }
        }
    }
    count
}

#[test]
fn p1_bad_transition_is_ffff_and_model_rejects_with_bad_transition() {
    let note_power = fn_block(present_gate_rs(), "pub fn note_power(");
    check_note_power_mapping(note_power).expect("note_power marker pin");

    let set_power = fn_block(
        dxgk_rs(),
        "unsafe extern \"system\" fn dxgk_ddi_set_power_state(",
    );
    check_pwrplan_seat(set_power, dxgk_rs()).expect("PwrPlan seat pin");

    // Model errors on the full sweep are BadTransition, never PlanOverflow.
    let mut bad = 0usize;
    for state in ALL_STATES {
        for event in ALL_EVENTS {
            match transition(state, event) {
                Ok(_) => {}
                Err(err) => {
                    assert_eq!(err, LifecycleError::BadTransition, "{state:?} + {event:?}");
                    bad += 1;
                }
            }
        }
    }
    assert_eq!(bad, 100 - 21, "21 legal pairs, 79 BadTransition");
}

#[test]
fn p1_d1_d2_have_no_pwrplan_and_note_power_returns_none() {
    let note_power = fn_block(present_gate_rs(), "pub fn note_power(");
    let s = squash(note_power);
    // Only D0=1 and D3=4 have model events; D1=2/D2=3 and others None.
    assert!(s.contains(
        "matchdevice_power_state{1=>LifecycleEvent::SetPowerD0,4=>LifecycleEvent::SetPowerD3,_=>returnNone,};"
    ));
    assert!(!s.contains("SetPowerD1"));
    assert!(!s.contains("SetPowerD2"));
    assert!(!s.contains("2=>"));
    assert!(!s.contains("3=>"));

    // The sole PwrPlan record is inside `if let Some(..) = note_power(..)`.
    let set_power = fn_block(
        dxgk_rs(),
        "unsafe extern \"system\" fn dxgk_ddi_set_power_state(",
    );
    let sp = squash(set_power);
    assert_eq!(dxgk_rs().matches("b\"PwrPlan\"").count(), 0);
    assert_eq!(power_log_rs().matches("b\"PwrPlan\"").count(), 1);
    assert!(sp.contains("ctx.present_gate.note_power(decision)"));
    assert!(sp.contains("power_log::log_power_plan(&plan);"));
    assert!(squash(power_log_rs()).contains(
        "klog::record(b\"PwrPlan\",plan.packed_plan_word(),plan.decision.action.log_code(),plan.decision.uid.log_code(),u64::from(plan.decision.device_state_raw),);"
    ));
    assert!(
        sp.find("ifletSome(plan)=").expect("Some arm")
            < sp.find("power_log::log_power_plan(&plan);")
                .expect("PwrPlan log")
    );
}

#[test]
fn p1_srp_plan_gpu_steps_zero_from_every_live_state() {
    let note_surprise = fn_block(present_gate_rs(), "pub fn note_surprise(");
    let gpu_steps = fn_block(present_gate_rs(), "fn gpu_steps(");
    check_note_surprise(note_surprise, gpu_steps).expect("note_surprise pin");
    let surprise = fn_block(
        dxgk_rs(),
        "unsafe extern \"system\" fn dxgk_ddi_notify_surprise_removal(",
    );
    check_srp_seat(surprise, dxgk_rs()).expect("SrpPlan seat pin");

    for state in LIVE_STATES {
        let (next, plan) = transition(state, LifecycleEvent::SurpriseRemoval)
            .unwrap_or_else(|e| panic!("{state:?} surprise failed: {e:?}"));
        assert_eq!(next, LifecycleState::SurpriseRemoved);
        assert_eq!(plan.len, 4, "{state:?}");
        assert_eq!(
            gpu_step_count(&plan),
            0,
            "{state:?}: {:?}",
            plan_steps(&plan)
        );
        for step in plan_steps(&plan) {
            assert!(!step.requires_gpu(), "{state:?}: {step:?}");
        }
    }
    // Terminal/rejected states do not produce a surprise plan at all.
    assert_eq!(
        transition(
            LifecycleState::Uninitialized,
            LifecycleEvent::SurpriseRemoval
        ),
        Err(LifecycleError::BadTransition)
    );
    assert_eq!(
        transition(LifecycleState::Stopped, LifecycleEvent::SurpriseRemoval),
        Err(LifecycleError::BadTransition)
    );
    assert_eq!(
        transition(
            LifecycleState::SurpriseRemoved,
            LifecycleEvent::SurpriseRemoval
        ),
        Err(LifecycleError::BadTransition)
    );
}

#[test]
fn p1_tdr_plan_c_discriminator_and_bad_transition_markers() {
    let note_tdr = fn_block(present_gate_rs(), "pub fn note_tdr(");
    let s = squash(note_tdr);
    assert!(
        s.contains("letevent=ifreset{LifecycleEvent::TdrReset}else{LifecycleEvent::TdrRestart};")
    );
    assert!(s.contains("Err(_)=>(0xFFFF,0)"));
    assert_eq!(dxgk_rs().matches("b\"TdrPlan\"").count(), 2);
    let reset = fn_block(
        dxgk_rs(),
        "unsafe extern \"system\" fn dxgk_ddi_reset_from_timeout(",
    );
    let restart = fn_block(
        dxgk_rs(),
        "unsafe extern \"system\" fn dxgk_ddi_restart_from_timeout(",
    );
    assert!(squash(reset).contains("klog::record(b\"TdrPlan\",tdr_to,tdr_len,0,0);"));
    assert!(squash(restart).contains("klog::record(b\"TdrPlan\",tdr_to,tdr_len,1,restart_code);"));
}
