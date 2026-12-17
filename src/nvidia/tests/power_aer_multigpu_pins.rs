//! `docs/POWER_AER_MULTIGPU_SPEC.md` P1/P2/P5/P7 host-only pin tests.
//!
//! Evidence `[V]` offline only; no VM/GPU and no KMD change. P1/P2/P7
//! pin the existing `power_lifecycle_model` behavior plus the current KMD
//! call-site text (`present_gate.rs`/`dxgk.rs`) so marker-swap, D1/D2
//! logging, submit-predicate, stop-phase, and TDR-order mutants go RED.
//! P5 pins the read-only decoder module (no write path) and the existing
//! FLR-only reset selection in `pci.rs`.

use std::fs;
use std::path::{Path, PathBuf};

use nv_win_core::gpu::power_lifecycle_model::{
    submissions_allowed, subsystem, transition, LifecycleError, LifecycleEvent, LifecyclePlan,
    LifecycleState, LifecycleStep, DRAIN_TIMEOUT_MS,
};

const PRESENT_GATE_RS: &str = include_str!("../../../kernel-wddm/src/dxgk/kmdod/present_gate.rs");
const DXGK_RS: &str = include_str!("../../../kernel-wddm/src/dxgk.rs");
const PCI_RS: &str = include_str!("../../../kernel-wddm/src/pci.rs");
const POWER_MODEL_RS: &str = include_str!("../src/gpu/power_lifecycle_model.rs");
const PCIE_ASPM_AER_RS: &str = include_str!("../src/gpu/pcie_aspm_aer.rs");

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

/// Extract a brace-balanced item starting at `marker`, skipping comments
/// and string literals so braces inside docs/strings do not confuse it.
fn fn_block<'a>(src: &'a str, marker: &str) -> &'a str {
    let start = src
        .find(marker)
        .unwrap_or_else(|| panic!("marker not found: {marker}"));
    let bytes = src.as_bytes();
    let mut i = src[start..]
        .find('{')
        .map(|off| start + off)
        .unwrap_or_else(|| panic!("opening brace not found for: {marker}"));
    let mut depth = 0i32;
    while i < bytes.len() {
        match bytes[i] {
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'/' => {
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b'/' if i + 1 < bytes.len() && bytes[i + 1] == b'*' => {
                i += 2;
                while i + 1 < bytes.len() && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(bytes.len());
            }
            b'"' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == b'"' {
                        i += 1;
                        break;
                    }
                    i += 1;
                }
            }
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return &src[start..=i];
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    panic!("unterminated block for marker: {marker}");
}

/// Whitespace- and line-comment-insensitive rendering for stable pins.
fn squash(src: &str) -> String {
    let mut out = String::new();
    for line in src.lines() {
        let code = line.split("//").next().unwrap_or("");
        for ch in code.chars() {
            if !ch.is_whitespace() {
                out.push(ch);
            }
        }
    }
    out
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

fn state_label(state: LifecycleState) -> &'static str {
    // Exhaustive match: a new LifecycleState variant forces this harness
    // to be updated (compile failure = RED), never silently skipped.
    match state {
        LifecycleState::Uninitialized => "Uninitialized",
        LifecycleState::Starting => "Starting",
        LifecycleState::RunningD0 => "RunningD0",
        LifecycleState::TransitioningD3 => "TransitioningD3",
        LifecycleState::SleepingD3 => "SleepingD3",
        LifecycleState::ResumingD0 => "ResumingD0",
        LifecycleState::Stopping => "Stopping",
        LifecycleState::Stopped => "Stopped",
        LifecycleState::SurpriseRemoved => "SurpriseRemoved",
        LifecycleState::TdrResetting => "TdrResetting",
    }
}

// ---------------------------------------------------------------------------
// Checker predicates (also exercised with synthetic mutants below).
// ---------------------------------------------------------------------------

fn check_note_power_mapping(body: &str) -> Result<(), String> {
    let s = squash(body);
    let want_map = "letevent=matchdevice_power_state{1=>LifecycleEvent::SetPowerD0,4=>LifecycleEvent::SetPowerD3,_=>returnNone,};";
    if !s.contains(want_map) {
        return Err("note_power D-state mapping changed".into());
    }
    if s.contains("2=>") || s.contains("3=>") {
        return Err("D1/D2 gained a model mapping".into());
    }
    let want_err = "matchpower_lifecycle_model::transition(self.lifecycle,event){Ok(v)=>v,Err(_)=>returnSome((from,0xFFFF,0,0)),};";
    if !s.contains(want_err) {
        return Err("BadTransition 0xFFFF marker changed".into());
    }
    if s.matches("0xFFFF").count() != 1 {
        return Err("note_power must carry exactly one 0xFFFF marker".into());
    }
    Ok(())
}

fn check_pwrplan_seat(set_power_body: &str, dxgk: &str) -> Result<(), String> {
    let s = squash(set_power_body);
    let want = "ifletSome((from,to,plan_len,gpu_steps))={let_guard=unsafe{ctx.state_lock.lock_raise_to_dpc()};ctx.present_gate.note_power(device_power_state)}{klog::record(b\"PwrPlan\",from,to,plan_len,gpu_steps);}";
    if !s.contains(want) {
        return Err("PwrPlan seat is not gated by note_power Some arm".into());
    }
    if dxgk.matches("b\"PwrPlan\"").count() != 1 {
        return Err("expected exactly one PwrPlan log site in dxgk.rs".into());
    }
    Ok(())
}

fn check_note_surprise(body: &str, gpu_steps_body: &str) -> Result<(), String> {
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

fn check_srp_seat(surprise_body: &str, dxgk: &str) -> Result<(), String> {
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

fn check_submit_predicate(model_src: &str, present_gate: &str) -> Result<(), String> {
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

fn phases_after_calls(body: &str, call: &str) -> Vec<String> {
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

fn check_stop_phase_order(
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

fn check_reset_order(reset_body: &str, present_gate: &str) -> Result<(), String> {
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
    if !(en_clear < retire && retire < fixup && fixup < announce && announce < plan_log) {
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

fn check_restart_order(restart_body: &str) -> Result<(), String> {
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

// ---------------------------------------------------------------------------
// P1: power markers (PwrPlan 0xFFFF, D1/D2 absence, SrpPlan gpu_steps=0).
// ---------------------------------------------------------------------------

#[test]
fn p1_bad_transition_is_ffff_and_model_rejects_with_bad_transition() {
    let note_power = fn_block(PRESENT_GATE_RS, "pub fn note_power(");
    check_note_power_mapping(note_power).expect("note_power marker pin");

    let set_power = fn_block(
        DXGK_RS,
        "unsafe extern \"system\" fn dxgk_ddi_set_power_state(",
    );
    check_pwrplan_seat(set_power, DXGK_RS).expect("PwrPlan seat pin");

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
    let note_power = fn_block(PRESENT_GATE_RS, "pub fn note_power(");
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
        DXGK_RS,
        "unsafe extern \"system\" fn dxgk_ddi_set_power_state(",
    );
    let sp = squash(set_power);
    assert_eq!(DXGK_RS.matches("b\"PwrPlan\"").count(), 1);
    assert!(sp.contains("ctx.present_gate.note_power(device_power_state)"));
    assert!(sp.contains("klog::record(b\"PwrPlan\",from,to,plan_len,gpu_steps);"));
    assert!(
        sp.find("ifletSome((from,to,plan_len,gpu_steps))=")
            .expect("Some arm")
            < sp.find("klog::record(b\"PwrPlan\"").expect("PwrPlan log")
    );
}

#[test]
fn p1_srp_plan_gpu_steps_zero_from_every_live_state() {
    let note_surprise = fn_block(PRESENT_GATE_RS, "pub fn note_surprise(");
    let gpu_steps = fn_block(PRESENT_GATE_RS, "fn gpu_steps(");
    check_note_surprise(note_surprise, gpu_steps).expect("note_surprise pin");
    let surprise = fn_block(
        DXGK_RS,
        "unsafe extern \"system\" fn dxgk_ddi_notify_surprise_removal(",
    );
    check_srp_seat(surprise, DXGK_RS).expect("SrpPlan seat pin");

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
    let note_tdr = fn_block(PRESENT_GATE_RS, "pub fn note_tdr(");
    let s = squash(note_tdr);
    assert!(
        s.contains("letevent=ifreset{LifecycleEvent::TdrReset}else{LifecycleEvent::TdrRestart};")
    );
    assert!(s.contains("Err(_)=>(0xFFFF,0)"));
    assert_eq!(DXGK_RS.matches("b\"TdrPlan\"").count(), 2);
    let reset = fn_block(
        DXGK_RS,
        "unsafe extern \"system\" fn dxgk_ddi_reset_from_timeout(",
    );
    let restart = fn_block(
        DXGK_RS,
        "unsafe extern \"system\" fn dxgk_ddi_restart_from_timeout(",
    );
    assert!(squash(reset).contains("klog::record(b\"TdrPlan\",tdr_to,tdr_len,0,0);"));
    assert!(squash(restart).contains("klog::record(b\"TdrPlan\",tdr_to,tdr_len,1,restart_code);"));
}

// ---------------------------------------------------------------------------
// P2: submit gating matrix.
// ---------------------------------------------------------------------------

#[test]
fn p2_submissions_allowed_only_in_running_d0() {
    let mut non_running = 0usize;
    for state in ALL_STATES {
        let allowed = submissions_allowed(state);
        assert_eq!(
            allowed,
            state == LifecycleState::RunningD0,
            "{}",
            state_label(state)
        );
        if state != LifecycleState::RunningD0 {
            assert!(!allowed, "{}", state_label(state));
            non_running += 1;
        }
    }
    assert_eq!(non_running, 9, "every non-RunningD0 state rejects submits");

    // Every legal transition lands with the predicate matching its next state.
    for state in ALL_STATES {
        for event in ALL_EVENTS {
            if let Ok((next, _)) = transition(state, event) {
                assert_eq!(
                    submissions_allowed(next),
                    next == LifecycleState::RunningD0,
                    "{} + {event:?} -> {}",
                    state_label(state),
                    state_label(next)
                );
            }
        }
    }

    check_submit_predicate(POWER_MODEL_RS, PRESENT_GATE_RS).expect("submit predicate pin");
}

// ---------------------------------------------------------------------------
// P7: stop/reset ordering pins.
// ---------------------------------------------------------------------------

#[test]
fn p7_stop_phase_order_matches_model_teardown_order() {
    let stop_body = fn_block(DXGK_RS, "unsafe extern \"system\" fn dxgk_ddi_stop_device(");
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
        DXGK_RS,
        "unsafe extern \"system\" fn dxgk_ddi_reset_from_timeout(",
    );
    check_reset_order(reset, PRESENT_GATE_RS).expect("TDR reset order pin");

    let restart = fn_block(
        DXGK_RS,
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
        let s = squash(fn_block(PRESENT_GATE_RS, marker));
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

// ---------------------------------------------------------------------------
// P5: decoder zero-write pin + FLR-only reset selection pin.
// ---------------------------------------------------------------------------

#[test]
fn p5_decoder_module_has_no_write_path_and_kmd_has_no_aspm_writes() {
    let code = squash(PCIE_ASPM_AER_RS);
    for forbidden in [
        "unsafe",
        "write32",
        "write_volatile",
        "write_bytes",
        "write_unaligned",
        ".write(",
        "MmioAccess",
        "DxgkDdi",
    ] {
        assert!(
            !code.contains(forbidden),
            "read-only decoder module must not contain {forbidden:?}"
        );
    }

    // Current KMD carries zero Link Control / ASPM write paths.
    let kmd_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kernel-wddm/src");
    let mut files = Vec::new();
    collect_rs_files(&kmd_root, &mut files);
    assert!(!files.is_empty(), "kernel-wddm source tree not found");
    for path in files {
        let text = fs::read_to_string(&path).expect("read kernel source");
        assert!(
            !text.contains("PCI_EXPRESS_LINK_CONTROL"),
            "{} contains a Link Control path",
            path.display()
        );
    }
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()));
    for entry in entries {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

#[test]
fn p5_pci_reset_selection_is_flr_only_no_secondary_bus_reset() {
    let pci = squash(PCI_RS);
    let want = "ifbst>=0&&count>=1{letmutchosen:Option<(usize,u64)>=None;letpriorities:[u64;2]=[1<<5,1<<0];for&bitin&priorities{foridxin0..(countasusize).min(2){if(infos[idx].reset_type_supported&bit)!=0{chosen=Some((idx,bit));break;}}ifchosen.is_some(){break;}}ifletSome((idx,bit))=chosen{";
    assert_eq!(
        pci.matches(want).count(),
        1,
        "FLR-only priority selection block changed"
    );
    assert!(
        !pci.contains("1<<6"),
        "secondary-bus-reset bit 6 must stay unselected"
    );
    assert!(
        !pci.contains("1<<2"),
        "secondary-bus-reset bit 2 must stay unselected"
    );
    assert!(PCI_RS.contains("Secondary-bus reset is deliberately NOT selected (D18)"));
}

// ---------------------------------------------------------------------------
// Synthetic mutant self-checks: each pin predicate must reject its mutant.
// ---------------------------------------------------------------------------

#[test]
fn p1_p2_p7_pin_helpers_reject_synthetic_mutants() {
    let note_power = fn_block(PRESENT_GATE_RS, "pub fn note_power(");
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
        DXGK_RS,
        "unsafe extern \"system\" fn dxgk_ddi_set_power_state(",
    );
    let record_swap = set_power.replace(
        "klog::record(b\"PwrPlan\", from, to, plan_len, gpu_steps);",
        "klog::record(b\"PwrPlan\", to, from, plan_len, gpu_steps);",
    );
    assert_ne!(record_swap, set_power);
    assert!(check_pwrplan_seat(&record_swap, DXGK_RS).is_err());

    let note_surprise = fn_block(PRESENT_GATE_RS, "pub fn note_surprise(");
    let gpu_steps = fn_block(PRESENT_GATE_RS, "fn gpu_steps(");
    let surprise_swap = note_surprise.replace(
        "(plan.len as u64, Self::gpu_steps(&plan))",
        "(Self::gpu_steps(&plan), plan.len as u64)",
    );
    assert_ne!(surprise_swap, note_surprise);
    assert!(check_note_surprise(&surprise_swap, gpu_steps).is_err());

    let surprise_seat = fn_block(
        DXGK_RS,
        "unsafe extern \"system\" fn dxgk_ddi_notify_surprise_removal(",
    );
    let srp_swap = surprise_seat.replace(
        "klog::record(b\"SrpPlan\", plan_len, gpu_steps, 0, 0);",
        "klog::record(b\"SrpPlan\", gpu_steps, plan_len, 0, 0);",
    );
    assert_ne!(srp_swap, surprise_seat);
    assert!(check_srp_seat(&srp_swap, DXGK_RS).is_err());

    // Submit predicate mutants (constant true / extra allowed state).
    let true_mutant = POWER_MODEL_RS.replace("matches!(state, LifecycleState::RunningD0)", "true");
    assert_ne!(true_mutant, POWER_MODEL_RS);
    assert!(check_submit_predicate(&true_mutant, PRESENT_GATE_RS).is_err());
    let extra_state = POWER_MODEL_RS.replace(
        "matches!(state, LifecycleState::RunningD0)",
        "matches!(state, LifecycleState::RunningD0 | LifecycleState::Starting)",
    );
    assert_ne!(extra_state, POWER_MODEL_RS);
    assert!(check_submit_predicate(&extra_state, PRESENT_GATE_RS).is_err());

    // Stop phase order mutant: hoist/drop a mark phase.
    let stop_body = fn_block(DXGK_RS, "unsafe extern \"system\" fn dxgk_ddi_stop_device(");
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

    // TDR order mutant: announce note_tdr before retire (all calls present).
    let reordered = "let _ = crate::vblank_chain::control_vblank(&mut ctx.vblank_chain, &mut ctx.bar0_map, crate::vblank_chain::INTERRUPT_CRTC_VSYNC, false, true); ctx.present_gate.note_tdr(true); let retired = crate::vblank_chain::tdr_reset(&mut ctx.vblank_chain); notify_dma_completed_sync(ctx, sub, ch.node_ordinal, eng); klog::record(b\"TdrPlan\", tdr_to, tdr_len, 0, 0);";
    let reset = fn_block(
        DXGK_RS,
        "unsafe extern \"system\" fn dxgk_ddi_reset_from_timeout(",
    );
    assert!(check_reset_order(reordered, PRESENT_GATE_RS).is_err());
    // EN-clear mutant: deinit flag false.
    let en_mutant = reset.replace(
        "crate::vblank_chain::INTERRUPT_CRTC_VSYNC,\n            false,\n            true,\n        );",
        "crate::vblank_chain::INTERRUPT_CRTC_VSYNC,\n            false,\n            false,\n        );",
    );
    assert_ne!(en_mutant, reset);
    assert!(check_reset_order(&en_mutant, PRESENT_GATE_RS).is_err());
}
