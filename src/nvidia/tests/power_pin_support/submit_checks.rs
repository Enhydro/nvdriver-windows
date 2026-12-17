//! Checker predicate for P2 submit-gating pins.

use super::source_text::{fn_block, squash};

pub fn check_submit_predicate(model_src: &str, present_gate: &str) -> Result<(), String> {
    let s = squash(fn_block(model_src, "pub const fn submissions_allowed("));
    let want = "pubconstfnsubmissions_allowed(state:LifecycleState)->bool{matches!(state,LifecycleState::RunningD0)}";
    if s != want {
        return Err("submissions_allowed predicate changed".into());
    }
    if present_gate.matches("submissions_allowed(").count() != 2 {
        return Err("expected exactly two KMD submissions_allowed call sites".into());
    }
    let present = squash(fn_block(present_gate, "pub fn note_present("));
    let seat =
        "letallowed=nv_win_core::gpu::power_lifecycle_model::submissions_allowed(self.lifecycle);";
    if !present.contains(seat) {
        return Err("note_present no longer derives allowed from the model predicate".into());
    }
    if !present.contains("(u64::from(allowed),pending,vsync,changed)") {
        return Err("note_present no longer returns the allowed flag".into());
    }
    let control = squash(fn_block(present_gate, "pub fn note_control("));
    if !control.contains(
        "u64::from(nv_win_core::gpu::power_lifecycle_model::submissions_allowed(self.lifecycle))",
    ) {
        return Err("note_control no longer reports the model predicate".into());
    }
    Ok(())
}
