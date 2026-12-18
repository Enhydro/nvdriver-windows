//! Source pins for the TDR kernel seats (spec
//! `docs/TDR_RECOVERY_KERNEL_SPEC.md` §7 R2/R3/R5/R6/R7).
//!
//! Evidence `[V]` offline only: these are static source checks, not a
//! runtime/VM/GPU claim. Sources: public Microsoft Learn WDK DDI
//! contracts and the in-repo TDR specification.

#[path = "support/source_pins.rs"]
mod source_pins;

fn dxgk_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk.rs")
}

fn squash(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

fn segment(needle: &str) -> &'static str {
    let start = dxgk_rs().find(needle).expect("seat missing");
    let rest = &dxgk_rs()[start..];
    let end = ["\nunsafe extern", "\npub(in crate::dxgk) unsafe extern"]
        .iter()
        .filter_map(|delim| rest[1..].find(delim))
        .min()
        .map(|e| e + 1)
        .unwrap_or(rest.len());
    &rest[..end]
}

#[test]
fn tdr_r2_reset_from_timeout_order_pinned() {
    let seg = squash(segment("fn dxgk_ddi_reset_from_timeout("));
    let note_at = seg
        .find("ctx.present_gate.note_tdr(true)")
        .expect("R2 note_tdr seat missing");
    let en_at = seg
        .find("crate::vblank_chain::control_vblank(")
        .expect("R2 EN-clear seat missing");
    let drain_at = seg
        .find("crate::vblank_chain::tdr_reset(")
        .expect("R2 drain seat missing");
    let core_at = seg
        .find("ctx.wddm_state.reset_from_timeout()")
        .expect("R2 core state seat missing");
    let hw_at = seg.find("ctx.hw_exec").expect("R2 fence loop seat missing");
    assert!(note_at < en_at, "R2: lifecycle flip must precede EN clear");
    assert!(en_at < drain_at, "R2: EN clear must precede flip drain");
    assert!(
        drain_at < core_at,
        "R2: flip drain must precede core state flip"
    );
    assert!(core_at < hw_at, "R2: mode flip must precede fence loop");
    assert_eq!(
        seg.matches("state_lock.lock_raise_to_dpc()").count(),
        1,
        "R2: steps 1-4+7 must run in one lock hold"
    );
}

#[test]
fn tdr_r3_query_engine_status_pinned() {
    let seg = squash(segment("fn dxgk_ddi_query_engine_status("));
    for pin in [
        "query_engine_status_decision(",
        "ctx.present_gate.lifecycle_state()",
        "u64::from(decision.engine_ordinal_valid)",
    ] {
        assert!(seg.contains(pin), "QueryEngineStatus missing R3 pin: {pin}");
    }
}

#[test]
fn tdr_r4_reset_engine_pinned() {
    let seg = squash(segment("fn dxgk_ddi_reset_engine("));
    assert!(seg.contains("reset_engine_verdict("));
}

#[test]
fn tdr_preempt_mandatory_success_pinned() {
    let seg = squash(segment("fn dxgk_ddi_preempt_command("));
    for pin in [
        "preempt_command_decision(",
        "tdr_outcome_status(decision.outcome)",
        "publish_tdr_dbg_mirrors(ctx)",
    ] {
        assert!(seg.contains(pin), "PreemptCommand missing pin: {pin}");
    }
    assert!(
        !seg.contains("INVALID_PARAMETER"),
        "PreemptCommand must never return the 0x119/0x2 error shape"
    );
}

#[test]
fn tdr_r5_collect_dbg_info_seat_pinned() {
    let seg = squash(segment("fn dxgk_ddi_collect_dbg_info("));
    for pin in [
        "collect_dbg_info_decision(",
        "encode_collect_dbg_info_payload(",
        "copy_nonoverlapping(",
        "NtStatus::UNSUCCESSFUL",
    ] {
        assert!(seg.contains(pin), "CollectDbgInfo missing R5 pin: {pin}");
    }
    assert!(
        !seg.contains("INVALID_PARAMETER"),
        "CollectDbgInfo null args must use a Learn-documented status (R5)"
    );
    let dxgk = squash(dxgk_rs());
    let reset = squash(segment("fn dxgk_ddi_reset_from_timeout("));
    let restart = squash(segment("fn dxgk_ddi_restart_from_timeout("));
    assert!(reset.contains("publish_tdr_dbg_mirrors(ctx)"));
    assert!(restart.contains("publish_tdr_dbg_mirrors(ctx)"));
    assert!(dxgk.matches("publish_tdr_dbg_mirrors(ctx)").count() >= 3);
}

#[test]
fn tdr_r6_poller_pause_gate_pinned() {
    let reset = squash(segment("fn dxgk_ddi_reset_from_timeout("));
    let restart = squash(segment("fn dxgk_ddi_restart_from_timeout("));
    let stop = squash(segment("fn dxgk_ddi_stop_device("));
    let remove = squash(segment("fn dxgk_ddi_remove_device("));
    let poller = squash(segment("fn hw_completion_poller("));
    let hw_at = reset.find("ctx.hw_exec").expect("R6 fence loop missing");
    let active_set = reset
        .find("ctx.tdr_active.store(1,Ordering::Release)")
        .expect("R6 tdr_active set missing");
    assert!(active_set < hw_at, "R6: gate must be set before fence loop");
    let check = poller
        .find("ctx.tdr_active.load(Ordering::Acquire)!=0")
        .expect("R6 poller gate check missing");
    let notify = poller
        .find("notify_dma_completed_sync(")
        .expect("R6 poller notify missing");
    assert!(
        check < notify,
        "R6: poller must check gate before notifying"
    );
    assert!(restart.contains("ctx.tdr_active.store(0,Ordering::Release)"));
    assert!(stop.contains("ctx.tdr_active.store(0,Ordering::Release)"));
    assert!(remove.contains("ctx.tdr_active.store(0,Ordering::Release)"));
}

#[test]
fn tdr_r7_caps_and_flr_exclusion_pinned() {
    // R7: per-engine TDR stays unadvertised (O1/O2 open).
    assert!(
        !dxgk_rs().contains("SupportPerEngineTDR"),
        "R7: SupportPerEngineTDR must stay unadvertised"
    );
    // §5: no TDR seat reaches FLR or GSP reset hardware.
    for (name, needle) in [
        ("QueryEngineStatus", "fn dxgk_ddi_query_engine_status("),
        ("ResetEngine", "fn dxgk_ddi_reset_engine("),
        ("PreemptCommand", "fn dxgk_ddi_preempt_command("),
        ("ResetFromTimeout", "fn dxgk_ddi_reset_from_timeout("),
        ("RestartFromTimeout", "fn dxgk_ddi_restart_from_timeout("),
        ("CollectDbgInfo", "fn dxgk_ddi_collect_dbg_info("),
    ] {
        let seg = squash(segment(needle));
        assert!(
            !seg.contains("try_function_level_reset")
                && !seg.contains("SecondaryBusReset")
                && !seg.contains("ResetGspRm"),
            "{name} must never reach FLR/GSP reset hardware (§5)"
        );
    }
}
