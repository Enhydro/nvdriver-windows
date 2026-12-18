//! Synthetic mutant self-checks for P1/P2/P7 pin predicates (`[V]` host-only).
//!
//! Each pin predicate must reject a marker-swap, logging, predicate, phase,
//! or ordering mutant derived from the real source text. No VM/GPU and no
//! KMD change.

#[path = "support/source_pins.rs"]
mod source_pins;

#[path = "power_pin_support/marker_checks.rs"]
mod marker_checks;
#[path = "power_pin_support/order_checks.rs"]
mod order_checks;
#[path = "power_pin_support/source_text.rs"]
mod source_text;
#[path = "power_pin_support/submit_checks.rs"]
mod submit_checks;

use marker_checks::{
    check_note_power_mapping, check_note_surprise, check_pwrplan_seat, check_srp_seat,
};
use order_checks::{
    check_reset_order, check_restart_order, check_stop_phase_order, phases_after_calls,
};
use source_text::{fn_block, squash};
use submit_checks::check_submit_predicate;

fn present_gate_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk/kmdod/present_gate.rs")
}
fn dxgk_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk.rs")
}
fn power_model_rs() -> &'static str {
    source_pins::source("src/nvidia/src/gpu/power_lifecycle_model.rs")
}

#[test]
fn p1_power_marker_checks_reject_synthetic_mutants() {
    let note_power = fn_block(present_gate_rs(), "pub fn note_power(");
    assert!(squash(note_power).contains("0xFFFF"));
    // Marker-swap mutant: D0 and D3 events exchanged.
    let swapped = note_power
        .replace(
            "1 => LifecycleEvent::SetPowerD0",
            "1 => LifecycleEvent::SetPowerD3",
        )
        .replace(
            "4 => LifecycleEvent::SetPowerD3",
            "4 => LifecycleEvent::SetPowerD0",
        );
    assert!(check_note_power_mapping(&swapped).is_err());
    // D1/D2 model-event mutant.
    let d1d2 = note_power.replace(
        "_ => return None,",
        "2 => return Some((from, 2, 0, 0)),\n            3 => return Some((from, 3, 0, 0)),\n            _ => return None,",
    );
    assert!(check_note_power_mapping(&d1d2).is_err());
    // BadTransition marker mutant.
    let bad = note_power.replace("0xFFFF", "from");
    assert!(check_note_power_mapping(&bad).is_err());

    let set_power = fn_block(
        dxgk_rs(),
        "unsafe extern \"system\" fn dxgk_ddi_set_power_state(",
    );
    let record_swap = set_power.replace(
        "power_log::log_power_plan(&plan);",
        "power_log::log_power_plan(&plan); klog::record(b\"PwrPlan\", 0, 0, 0, 0);",
    );
    assert_ne!(record_swap, set_power);
    assert!(check_pwrplan_seat(&record_swap, dxgk_rs()).is_err());
}

#[test]
fn p1_surprise_marker_checks_reject_synthetic_mutants() {
    let note_surprise = fn_block(present_gate_rs(), "pub fn note_surprise(");
    let gpu_steps = fn_block(present_gate_rs(), "fn gpu_steps(");
    let surprise_swap = note_surprise.replace(
        "(plan.len as u64, Self::gpu_steps(&plan))",
        "(Self::gpu_steps(&plan), plan.len as u64)",
    );
    assert_ne!(surprise_swap, note_surprise);
    assert!(check_note_surprise(&surprise_swap, gpu_steps).is_err());

    let surprise_seat = fn_block(
        dxgk_rs(),
        "unsafe extern \"system\" fn dxgk_ddi_notify_surprise_removal(",
    );
    let srp_swap = surprise_seat.replace(
        "klog::record(b\"SrpPlan\", plan_len, gpu_steps, 0, 0);",
        "klog::record(b\"SrpPlan\", gpu_steps, plan_len, 0, 0);",
    );
    assert_ne!(srp_swap, surprise_seat);
    assert!(check_srp_seat(&srp_swap, dxgk_rs()).is_err());
}

#[test]
fn p2_submit_predicate_check_rejects_synthetic_mutants() {
    // Submit predicate mutants (constant true / extra allowed state).
    let true_mutant =
        power_model_rs().replace("matches!(state, LifecycleState::RunningD0)", "true");
    assert_ne!(true_mutant, power_model_rs());
    assert!(check_submit_predicate(&true_mutant, present_gate_rs()).is_err());
    let extra_state = power_model_rs().replace(
        "matches!(state, LifecycleState::RunningD0)",
        "matches!(state, LifecycleState::RunningD0 | LifecycleState::Starting)",
    );
    assert_ne!(extra_state, power_model_rs());
    assert!(check_submit_predicate(&extra_state, present_gate_rs()).is_err());
}

#[test]
fn p7_stop_phase_check_rejects_synthetic_mutants() {
    // Stop phase order mutant: hoist/drop a mark phase.
    let stop_body = fn_block(
        dxgk_rs(),
        "unsafe extern \"system\" fn dxgk_ddi_stop_device(",
    );
    let mark = phases_after_calls(stop_body, "stop_trace::mark(");
    let proceed = phases_after_calls(stop_body, "stop_trace::proceed(");
    let mut dropped = mark.clone();
    dropped.remove(1);
    assert!(check_stop_phase_order(stop_body, &dropped, &proceed).is_err());
    let mut swapped = mark.clone();
    swapped.swap(3, 4);
    assert!(check_stop_phase_order(stop_body, &swapped, &proceed).is_err());
    let mut dropped_proceed = proceed.clone();
    dropped_proceed.pop();
    assert!(check_stop_phase_order(stop_body, &mark, &dropped_proceed).is_err());
}

#[test]
fn p7_tdr_order_checks_reject_synthetic_mutants() {
    // TDR order mutant: defer lifecycle flip/announce after EN clear
    // (violates the composed-base lifecycle-first order).
    let reordered = "let _ = crate::vblank_chain::control_vblank(&mut ctx.vblank_chain, &mut ctx.bar0_map, crate::vblank_chain::INTERRUPT_CRTC_VSYNC, false, true); ctx.present_gate.note_tdr(true); let retired = crate::vblank_chain::tdr_reset(&mut ctx.vblank_chain); notify_dma_completed_sync(ctx, sub, ch.node_ordinal, eng); klog::record(b\"TdrPlan\", tdr_to, tdr_len, 0, 0);";
    let reset = fn_block(
        dxgk_rs(),
        "unsafe extern \"system\" fn dxgk_ddi_reset_from_timeout(",
    );
    assert!(check_reset_order(reordered, present_gate_rs()).is_err());
    // EN-clear mutant: deinit flag false.
    let en_mutant = reset.replace(
        "crate::vblank_chain::INTERRUPT_CRTC_VSYNC,\n            false,\n            true,\n        );",
        "crate::vblank_chain::INTERRUPT_CRTC_VSYNC,\n            false,\n            false,\n        );",
    );
    assert_ne!(en_mutant, reset);
    assert!(check_reset_order(&en_mutant, present_gate_rs()).is_err());
    // Restart mutant: fresh chain construction is forbidden.
    let restart = fn_block(
        dxgk_rs(),
        "unsafe extern \"system\" fn dxgk_ddi_restart_from_timeout(",
    );
    let fresh_chain = restart.replace(
        "crate::vblank_chain::restart_after_tdr(&mut ctx.vblank_chain)",
        "crate::vblank_chain::VblankChainState::new()",
    );
    assert_ne!(fresh_chain, restart);
    assert!(check_restart_order(&fresh_chain).is_err());
}
