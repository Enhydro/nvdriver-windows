//! Checker predicates for P1 power marker pins.

use super::source_text::squash;

pub fn check_note_power_mapping(body: &str) -> Result<(), String> {
    let s = squash(body);
    let want_map = "letevent=matchdevice_power_state{1=>LifecycleEvent::SetPowerD0,4=>LifecycleEvent::SetPowerD3,_=>returnNone,};";
    if !s.contains(want_map) {
        return Err("note_power D-state mapping changed".into());
    }
    if s.contains("2=>") || s.contains("3=>") {
        return Err("D1/D2 gained a model mapping".into());
    }
    let want_err = "matchpower_lifecycle_model::transition(self.lifecycle,event){Ok(v)=>v,Err(_)=>{returnSome(PowerPlanLog{";
    if !s.contains(want_err) {
        return Err("BadTransition 0xFFFF marker changed".into());
    }
    if !s.contains("Some(PowerPlanLog{from,to:0xFFFF,plan_len:0,gpu_steps:0,decision,});") {
        return Err("BadTransition PowerPlanLog marker fields changed".into());
    }
    if s.matches("0xFFFF").count() != 1 {
        return Err("note_power must carry exactly one 0xFFFF marker".into());
    }
    Ok(())
}

pub fn check_pwrplan_seat(set_power_body: &str, dxgk: &str) -> Result<(), String> {
    let s = squash(set_power_body);
    let want = "ifletSome(plan)={let_guard=unsafe{ctx.state_lock.lock_raise_to_dpc()};ctx.present_gate.note_power(decision)}{power_log::log_power_plan(&plan);}";
    if !s.contains(want) {
        return Err("PwrPlan seat is not gated by note_power Some arm".into());
    }
    if dxgk.matches("b\"PwrPlan\"").count() != 0 {
        return Err("PwrPlan record must live only in dxgk/power_log.rs".into());
    }
    if dxgk.matches("power_log::log_power_plan(&plan)").count() != 1 {
        return Err("expected exactly one PwrPlan log call in dxgk_ddi_set_power_state".into());
    }
    Ok(())
}

pub fn check_note_surprise(body: &str, gpu_steps_body: &str) -> Result<(), String> {
    let s = squash(body);
    let want = "matchpower_lifecycle_model::transition(self.lifecycle,LifecycleEvent::SurpriseRemoval){Ok((to,plan))=>{self.lifecycle=to;(plan.lenasu64,Self::gpu_steps(&plan))}Err(_)=>(0,0),}";
    if !s.contains(want) {
        return Err("note_surprise return/transition shape changed".into());
    }
    let g = squash(gpu_steps_body);
    if !g.contains("step.requires_gpu()") || !g.contains("n=n.saturating_add(1)") {
        return Err("gpu_steps no longer counts requires_gpu steps".into());
    }
    Ok(())
}

pub fn check_srp_seat(surprise_body: &str, dxgk: &str) -> Result<(), String> {
    let s = squash(surprise_body);
    let want = "let(plan_len,gpu_steps)={let_guard=unsafe{ctx.state_lock.lock_raise_to_dpc()};ctx.present_gate.note_surprise()};klog::record(b\"SrpPlan\",plan_len,gpu_steps,0,0);";
    if !s.contains(want) {
        return Err("SrpPlan seat no longer logs model gpu_steps".into());
    }
    if dxgk.matches("b\"SrpPlan\"").count() != 1 {
        return Err("expected exactly one SrpPlan log site in dxgk.rs".into());
    }
    Ok(())
}
