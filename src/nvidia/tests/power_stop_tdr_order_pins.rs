//! `docs/POWER_AER_MULTIGPU_SPEC.md` P7 stop/TDR ordering pins (`[V]` host-only).
//!
//! Pins `stop_trace` phase order against model teardown order, TDR
//! retire-before-announce / EN-clear-before-permit-clear, and restart
//! ordering. No VM/GPU and no KMD change.

#[path = "support/source_pins.rs"]
mod source_pins;

#[path = "power_pin_support/order_checks.rs"]
mod order_checks;
#[path = "power_pin_support/source_text.rs"]
mod source_text;

use nv_win_core::gpu::power_lifecycle_model::{
    subsystem, transition, LifecycleEvent, LifecyclePlan, LifecycleState, LifecycleStep,
    DRAIN_TIMEOUT_MS,
};
use order_checks::{
    check_reset_order, check_restart_order, check_stop_phase_order, phases_after_calls,
};
use source_text::{fn_block, squash};

fn present_gate_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk/kmdod/present_gate.rs")
}
fn dxgk_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk.rs")
}

fn plan_steps(plan: &LifecyclePlan) -> Vec<LifecycleStep> {
    let mut out = Vec::new();
    for i in 0..plan.len {
        if let Some(Some(step)) = plan.steps.get(i) {
            out.push(*step);
        }
    }
    out
}

#[test]
fn p7_stop_trace_phase_order_pin() {
    let stop_body = fn_block(
        dxgk_rs(),
        "unsafe extern \"system\" fn dxgk_ddi_stop_device(",
    );
    let mark = phases_after_calls(stop_body, "stop_trace::mark(");
    let proceed = phases_after_calls(stop_body, "stop_trace::proceed(");
    let mark_strs: Vec<&str> = mark.iter().map(String::as_str).collect();
    let proceed_strs: Vec<&str> = proceed.iter().map(String::as_str).collect();
    assert_eq!(
        mark_strs,
        [
            "VsyncStop",
            "PollerJoin",
            "Cleanup",
            "ChannelTeardown",
            "GspStop",
            "Cleanup"
        ]
    );
    assert_eq!(proceed_strs, ["ChannelTeardown", "GspStop", "Cleanup"]);
    check_stop_phase_order(stop_body, &mark, &proceed).expect("stop phase order pin");
}

#[test]
fn p7_stop_plan_matches_model_reverse_teardown_order() {
    let (next, plan) =
        transition(LifecycleState::RunningD0, LifecycleEvent::StopDevice).expect("stop model");
    assert_eq!(next, LifecycleState::Stopping);
    assert_eq!(
        plan_steps(&plan),
        vec![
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
        ]
    );
    // KMD phases map to teardown subsystems 5 -> 4 -> 2 -> 1, matching the
    // model's strict reverse teardown tags [5,4,3,2,1,1].
    let teardown_tags: Vec<u8> = [
        LifecycleStep::TeardownDisplay,
        LifecycleStep::TeardownChannels,
        LifecycleStep::TeardownVidMm,
        LifecycleStep::TeardownGspRm,
        LifecycleStep::DisableInterrupts,
        LifecycleStep::UnmapBars,
    ]
    .map(subsystem)
    .to_vec();
    assert_eq!(teardown_tags, vec![5, 4, 3, 2, 1, 1]);
    let kmd_phase_tags: Vec<u8> = ["VsyncStop", "ChannelTeardown", "GspStop", "Cleanup"]
        .map(|phase| match phase {
            "VsyncStop" => subsystem(LifecycleStep::TeardownDisplay),
            "ChannelTeardown" => subsystem(LifecycleStep::TeardownChannels),
            "GspStop" => subsystem(LifecycleStep::TeardownGspRm),
            "Cleanup" => subsystem(LifecycleStep::UnmapBars),
            other => panic!("unexpected stop phase {other}"),
        })
        .to_vec();
    assert_eq!(kmd_phase_tags, vec![5, 4, 2, 1]);
    // The mapped KMD tags are the model teardown sequence after filtering
    // out VidMm (3): [5,4,2,1,1], where KMD Cleanup covers both
    // DisableInterrupts and UnmapBars; the distinct phase order is [5,4,2,1].
    let filtered: Vec<u8> = teardown_tags
        .iter()
        .copied()
        .filter(|tag| *tag != 3)
        .collect();
    assert_eq!(filtered, vec![5, 4, 2, 1, 1]);
    assert_eq!(kmd_phase_tags, vec![5, 4, 2, 1]);
}

#[test]
fn p7_tdr_retire_before_announce_and_en_clear_before_permit_clear() {
    let reset = fn_block(
        dxgk_rs(),
        "unsafe extern \"system\" fn dxgk_ddi_reset_from_timeout(",
    );
    check_reset_order(reset, present_gate_rs()).expect("TDR reset order pin");

    let restart = fn_block(
        dxgk_rs(),
        "unsafe extern \"system\" fn dxgk_ddi_restart_from_timeout(",
    );
    check_restart_order(restart).expect("TDR restart order pin");

    // Permit clearing precedes model transition in stop/TDR/surprise seats,
    // and TDR reset logs md/mode exactly once.
    for marker in [
        "pub fn note_stop(",
        "pub fn note_surprise(",
        "pub fn note_tdr(",
    ] {
        let s = squash(fn_block(present_gate_rs(), marker));
        let clear = s
            .find("self.clear_gate6_permits();")
            .unwrap_or_else(|| panic!("{marker}: clear_gate6_permits missing"));
        let trans = s
            .find("power_lifecycle_model::transition")
            .unwrap_or_else(|| panic!("{marker}: transition missing"));
        assert!(clear < trans, "{marker}: permits cleared after transition");
    }
    assert_eq!(
        reset.matches("b\"TdrPlan\"").count() + restart.matches("b\"TdrPlan\"").count(),
        2
    );
}
