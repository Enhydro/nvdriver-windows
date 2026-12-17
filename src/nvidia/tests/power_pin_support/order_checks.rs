//! Checker predicates for P7 stop/TDR ordering pins.

use super::source_text::{fn_block, squash};

pub fn phases_after_calls(body: &str, call: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(pos) = rest.find(call) {
        let after = &rest[pos + call.len()..];
        let Some(sp) = after.find("StopPhase::") else {
            break;
        };
        let tail = &after[sp + "StopPhase::".len()..];
        let name: String = tail
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
            .collect();
        if !name.is_empty() {
            out.push(name);
        }
        rest = tail;
    }
    out
}

pub fn check_stop_phase_order(
    stop_body: &str,
    mark: &[String],
    proceed: &[String],
) -> Result<(), String> {
    let want_mark = [
        "VsyncStop",
        "PollerJoin",
        "Cleanup",
        "ChannelTeardown",
        "GspStop",
        "Cleanup",
    ];
    let want_proceed = ["ChannelTeardown", "GspStop", "Cleanup"];
    let mark_strs: Vec<&str> = mark.iter().map(String::as_str).collect();
    let proceed_strs: Vec<&str> = proceed.iter().map(String::as_str).collect();
    if mark_strs != want_mark {
        return Err(format!("stop_trace mark phases changed: {mark:?}"));
    }
    if proceed_strs != want_proceed {
        return Err(format!("stop_trace proceed phases changed: {proceed:?}"));
    }
    let s = squash(stop_body);
    let p_vsync = s.find("StopPhase::VsyncStop").ok_or("VsyncStop missing")?;
    let p_poller = s
        .find("StopPhase::PollerJoin")
        .ok_or("PollerJoin missing")?;
    let p_chan = s
        .find("StopPhase::ChannelTeardown")
        .ok_or("ChannelTeardown missing")?;
    let p_gsp = s.find("StopPhase::GspStop").ok_or("GspStop missing")?;
    let p_cleanup = s.rfind("StopPhase::Cleanup").ok_or("Cleanup missing")?;
    if !(p_vsync < p_poller && p_poller < p_chan && p_chan < p_gsp && p_gsp < p_cleanup) {
        return Err("stop_trace normal-path phase order changed".into());
    }
    let phase_marks = phases_after_calls(stop_body, "stop_trace::mark(");
    let phase_proceeds = phases_after_calls(stop_body, "stop_trace::proceed(");
    if phase_marks != want_mark || phase_proceeds != want_proceed {
        return Err("stop_trace call extraction drifted".into());
    }
    Ok(())
}

pub fn check_reset_order(reset_body: &str, present_gate: &str) -> Result<(), String> {
    let s = squash(reset_body);
    let en_clear = s
        .find("let_=crate::vblank_chain::control_vblank(")
        .ok_or("EN-clear control_vblank call missing")?;
    let en_end = s[en_clear..]
        .find(");")
        .map(|off| en_clear + off + 2)
        .ok_or("EN-clear control_vblank terminator missing")?;
    let en_call = &s[en_clear..en_end];
    if !en_call.contains("crate::vblank_chain::INTERRUPT_CRTC_VSYNC,false,true") {
        return Err("EN-clear call is not enable=false/deinit=true".into());
    }
    let retire = s
        .find("letretired=crate::vblank_chain::tdr_reset(&mutctx.vblank_chain);")
        .ok_or("tdr_reset call missing")?;
    let fixup = s
        .find("notify_dma_completed_sync(ctx,sub,ch.node_ordinal,eng)")
        .ok_or("fence fixup announce missing")?;
    let announce = s
        .find("ctx.present_gate.note_tdr(true)")
        .ok_or("note_tdr(true) missing")?;
    let plan_log = s
        .find("klog::record(b\"TdrPlan\",tdr_to,tdr_len,0,0);")
        .ok_or("TdrPlan reset log missing")?;
    // impl3-tdr R2 landed lifecycle-first order: note_tdr(true) (permit
    // clear + TdrResetting flip) before EN clear, then flip drain, then
    // plan log, then fence fixup. Composed-base pin.
    if !(announce < en_clear && en_clear < retire && retire < plan_log && plan_log < fixup) {
        return Err("TDR reset ordering violated".into());
    }
    let note_tdr = squash(fn_block(present_gate, "pub fn note_tdr("));
    let clear = note_tdr
        .find("self.clear_gate6_permits();")
        .ok_or("note_tdr permit clear missing")?;
    let trans = note_tdr
        .find("power_lifecycle_model::transition")
        .ok_or("note_tdr transition missing")?;
    if clear >= trans {
        return Err("note_tdr must clear permits before model transition".into());
    }
    Ok(())
}

pub fn check_restart_order(restart_body: &str) -> Result<(), String> {
    let s = squash(restart_body);
    let note = s
        .find("letr=ctx.present_gate.note_tdr(false);")
        .ok_or("note_tdr(false) missing")?;
    let rearm = s
        .find("letrestart_code=crate::vblank_chain::restart_after_tdr(&mutctx.vblank_chain);")
        .ok_or("restart_after_tdr missing")?;
    let log = s
        .find("klog::record(b\"TdrPlan\",tdr_to,tdr_len,1,restart_code);")
        .ok_or("TdrPlan restart log missing")?;
    if !(note < rearm && rearm < log) {
        return Err("TDR restart ordering violated".into());
    }
    if s.contains("VblankChainState::") {
        return Err("restart must not build a fresh chain".into());
    }
    Ok(())
}
