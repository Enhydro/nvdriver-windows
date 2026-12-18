/// TDR R1/R4 kernel-seat pins (spec `docs/TDR_RECOVERY_KERNEL_SPEC.md`
/// §7): the discarded `restart_after_tdr` code is logged, `TdrRst`
/// carries the drain count, `ResetEngine` fails honestly instead of
/// returning fence 0 and clamps into the fence window, and slots
/// 73/74 carry `offset_of!` asserts. Whitespace-squashed matching so
/// rustfmt line splits cannot evade the pins.
#[test]
fn tdr_r1_r4_kernel_seats_pinned() {
    fn squash(s: &str) -> String {
        s.chars().filter(|c| !c.is_whitespace()).collect()
    }
    fn segment<'a>(src: &'a str, needle: &str) -> &'a str {
        let start = src.find(needle).expect("seat missing");
        let rest = &src[start..];
        let end = rest[1..]
            .find("\nunsafe extern")
            .map(|e| e + 1)
            .unwrap_or(rest.len());
        &rest[..end]
    }
    let dxgk = squash(DXGK_RS);
    // Slot asserts 73/74 (+0x248/+0x250).
    for pin in [
        "offset_of!(DriverInitializationData,dxgk_ddi_query_engine_status)==0x248",
        "offset_of!(DriverInitializationData,dxgk_ddi_reset_engine)==0x250",
    ] {
        assert!(dxgk.contains(pin), "missing slot assert: {pin}");
    }
    // R1: tdr_reset returns the retired count; ResetFromTimeout logs
    // it through the core record; the all-zero TdrRst is gone.
    assert!(
        squash(vblank_rs()).contains("pubfntdr_reset(state:&mutVblankChainState)->u64"),
        "vblank_chain::tdr_reset must return the retired count (R1)"
    );
    let reset_seg = squash(segment(DXGK_RS, "fn dxgk_ddi_reset_from_timeout("));
    assert!(
        reset_seg.contains("letretired=crate::vblank_chain::tdr_reset(&mutctx.vblank_chain);"),
        "ResetFromTimeout must capture the drain-retired count (R1)"
    );
    assert!(
        reset_seg.contains("klog::record(b\"TdrRst\",rec_a,rec_b,rec_c,rec_d);"),
        "ResetFromTimeout must log the populated TdrRst record (R1)"
    );
    assert!(
        !dxgk.contains("klog::record(b\"TdrRst\",0,0,0,0);"),
        "all-zero TdrRst record must stay gone (R1)"
    );
    // R1: restart code captured and logged in TdrPlan.d; no discard.
    let restart_seg = squash(segment(DXGK_RS, "fn dxgk_ddi_restart_from_timeout("));
    assert!(
        restart_seg.contains(
            "letrestart_code=crate::vblank_chain::restart_after_tdr(&mutctx.vblank_chain);"
        ),
        "RestartFromTimeout must capture restart_after_tdr's code (R1)"
    );
    assert!(
        restart_seg.contains("klog::record(b\"TdrPlan\",tdr_to,tdr_len,1,restart_code);"),
        "RestartFromTimeout must log restart_code in TdrPlan.d (R1)"
    );
    assert!(
        !dxgk.contains("let_=crate::vblank_chain::restart_after_tdr"),
        "restart_after_tdr result must not be discarded (R1)"
    );
    // R4: core verdict + honest failure + pre-clamp window logged;
    // the raw candidate write is gone.
    let engine_seg = squash(segment(DXGK_RS, "fn dxgk_ddi_reset_engine("));
    for pin in [
        "nv_win_core::tdr_recovery::reset_engine_verdict(",
        "NtStatus::UNSUCCESSFUL.raw()",
        "pack_fence_window(last_notified,last_submitted)",
        "ctx.state_lock.lock_raise_to_dpc()",
    ] {
        assert!(engine_seg.contains(pin), "ResetEngine missing: {pin}");
    }
    assert!(
        !engine_seg.contains("*w.add(2)=last_fence"),
        "ResetEngine must not write the raw unclamped candidate (R4)"
    );
}

#[test]
fn stageb_s1b_sampler_pinned() {
    // S1b sampler seat (plan s10/OQ-W1): bounded read-only BAR1
    // snapshot. Bound-gate first (default no-op), exactly four
    // volatile reads at dword offsets 0..4, validity from decode,
    // no writes through the mapping, pre-mapped VA only (F-A2).
    let s = vblank_rs()
        .find("pub fn sample_notifier_snapshot(")
        .expect("S1b sampler seat missing");
    let r = &vblank_rs()[s..];
    let e = r.find("\n}\n").expect("S1b sampler close missing");
    let body = &r[..e];
    let mapped_at = body
        .find("notifier_mapped_va != 0")
        .expect("sampler must branch on the pre-mapped VA");
    let first_read_at = body
        .find("read_volatile")
        .expect("sampler must perform volatile reads on the mapped path");
    assert!(
        mapped_at < first_read_at,
        "mapped branch ({mapped_at}) must precede the reads ({first_read_at})"
    );
    assert!(
        !body.contains("MmMapIoSpaceEx") && !body.contains("MmUnmapIoSpace"),
        "sampler must never map on demand in lock-held slices (F-A2/s11.4)"
    );
    assert_eq!(
        body.matches("read_volatile").count(),
        4,
        "sampler must perform exactly four bounded reads on the mapped path"
    );
    for off in ["add(1)", "add(2)", "add(3)"] {
        assert!(body.contains(off), "sampler must read dword offset {off}");
    }
    assert!(
        body.contains("decode_notifier(NotifierClass::C67dCore, &words).is_ok()"),
        "snapshot validity must come from decode (stale-FINISHED guard)"
    );
    assert!(
        body.contains("note_notifier_snapshot(state, NotifierClass::C67dCore, words, valid)"),
        "sampler must publish via the snapshot seat"
    );
    assert!(
        vblank_rs().contains("IRQL: DISPATCH_LEVEL under `state_lock` (C1 arm seat and"),
        "sampler IRQL doc must state the DISPATCH-under-lock contract (F1)"
    );
    assert!(
        !body.contains("write_volatile")
            && !body.contains(".write32(")
            && !body.contains(".write64("),
        "sampler must never write through the mapping"
    );
    // Call site: inside the C1 arm block, after arm_head.
    let arm_at = DXGK_RS
        .find("arm_head(&mut ctx.vblank_chain, 0)")
        .expect("arm seat missing");
    let sample_at = DXGK_RS
        .find("sample_notifier_snapshot(&mut ctx.vblank_chain)")
        .expect("S1b call site missing");
    assert!(
        arm_at < sample_at,
        "sampler must run inside the arm block after arm_head"
    );
    // Containment (F5): the call must sit INSIDE the Allow+affected
    // arm block, after the awake/running handling — the block must
    // not have closed (8-space close) before the sampler call.
    let consult_at = DXGK_RS
        .find("consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout)")
        .expect("arm consult missing");
    let cond_end = DXGK_RS[consult_at..]
        .find("{\n")
        .expect("arm block open missing")
        + consult_at;
    let segment = &DXGK_RS[cond_end..sample_at];
    assert!(
        segment.contains("set_head_running(&mut ctx.vblank_chain, 0, false)"),
        "sampler must run after the awake/running handling"
    );
    assert!(
        !segment.contains("\n        }\n"),
        "sampler must be inside the arm block (block must not close before it)"
    );
    // Default state: binding starts unbound; readiness clears it.
    let init_at = vblank_rs()
        .find("notifier_record_pa), 0")
        .expect("binding must init unbound (default no-op)");
    assert!(init_at > 0);
    let clear_at = vblank_rs()
        .find("fn clear_readiness(")
        .expect("clear_readiness missing");
    let clear_body = &vblank_rs()[clear_at..];
    let clear_end = clear_body.find("\n}\n").expect("clear close missing");
    assert!(
        clear_body[..clear_end].contains("notifier_record_pa = 0"),
        "readiness clear must unbind the sampler"
    );
    assert!(
        clear_body[..clear_end].contains("state.readiness.clear(reason)"),
        "readiness clear must delegate to the core clear (F4)"
    );
    assert!(
        clear_body[..clear_end].contains("state.chain.note_notifier_unbound()"),
        "readiness clear must unbind the chain epoch when requested (seam)"
    );
    // Setter unbind must invalidate too (F4), not just zero the PA.
    let set_at = vblank_rs()
        .find("pub(crate) fn note_notifier_binding(")
        .expect("binding setter missing");
    let set_rest = &vblank_rs()[set_at..];
    let set_end = set_rest.find("\n}\n").expect("setter close missing");
    let set_body = &set_rest[..set_end];
    assert!(
        set_body.contains("state.chain.note_notifier_bound()")
            && set_body.contains(".note_bound(NotifierClass::C67dCore, generation)"),
        "bind must bridge the chain epoch into readiness (seam adoption)"
    );
    assert!(
        set_body.contains("state.chain.note_notifier_unbound()")
            && set_body.contains("ClearReason::Unbind"),
        "unbind via setter must unbind the chain and clear readiness (F4)"
    );
    let bound_at = set_body
        .find("note_notifier_bound()")
        .expect("setter must bump the chain epoch on bind");
    let publish_at = set_body
        .find("publish(state)")
        .expect("setter must publish after bridging");
    assert!(
        bound_at < publish_at,
        "epoch bridge ({bound_at}) must precede publish ({publish_at})"
    );
}

#[test]
fn stageb_pik2_feed_pinned() {
    // OQ-W1 adoption (same-stack rule): the kernel feeds
    // flip-retire-pending from FlipChain::head_queued() truth —
    // in publish() BEFORE proof_snapshot(), and per-entry in
    // drain_one BEFORE the replay. Dropping either feed, or
    // feeding after the snapshot, must fail here.
    let ps = vblank_rs()
        .find("\npub(crate) fn publish(state: &mut VblankChainState)")
        .expect("publish seat missing");
    let prest = &vblank_rs()[ps..];
    let pe = prest.find("\n}\n").expect("publish close missing");
    let pbody = &prest[..pe];
    let feed_at = pbody
        .find("set_flip_retire_pending(fc.head_queued())")
        .expect("publish must feed flip-retire-pending");
    assert!(
        pbody.contains("if let Some(fc) = state.flip_chain.as_ref()"),
        "publish must feed only when the flip chain exists (Hardening minor)"
    );
    let snap_at = pbody
        .find(".proof_snapshot(")
        .expect("proof snapshot construction missing");
    assert!(
        feed_at < snap_at,
        "feed ({feed_at}) must precede proof_snapshot ({snap_at})"
    );
    assert!(
        pbody.contains("fc.head_queued()"),
        "publish feed must derive from FlipChain::head_queued()"
    );
    let ds = vblank_rs()
        .find("fn drain_one(")
        .expect("drain_one seat missing");
    let drest = &vblank_rs()[ds..];
    let de = drest.find("\n}\n").expect("drain_one close missing");
    let dbody = &drest[..de];
    let dfeed_at = dbody
        .find("set_flip_retire_pending(fc.head_queued())")
        .expect("drain_one must refresh flip-retire-pending per entry");
    assert!(
        dbody.contains("if let Some(fc) = state.flip_chain.as_ref()"),
        "drain feed must apply only when the flip chain exists (Hardening minor)"
    );
    let replay_at = dbody
        .find("hardware_vblank_proven_ts(")
        .expect("drain replay missing");
    assert!(
        dfeed_at < replay_at,
        "per-entry feed ({dfeed_at}) must precede replay ({replay_at})"
    );
    assert!(
        dbody.contains("fc.head_queued()"),
        "drain feed must derive from FlipChain::head_queued()"
    );
    // Generation-aware ring (seam adoption + G5-7 Ruling 4): ISR
    // pushes carry the chain u64 binding generation and the drain
    // pops with generation + currency check.
    assert!(
        vblank_rs()
            .contains("try_push_with_binding(entry, state.chain.current_binding_generation())"),
        "ISR push must carry the binding generation"
    );
    assert!(
        vblank_rs().contains("pop_with_binding()")
            && vblank_rs().contains(
                "binding_is_current(generation, state.chain.current_binding_generation())"
            ),
        "drain pop must be generation-aware with currency check"
    );
}

/// G5-7 Ruling 4 kernel pin: the kernel seats must carry the full u64
/// binding generation (never-reset counter + current-generation view),
/// not the legacy u32 epoch alias (E1 kernel adaptation landed with
/// the core widening; this pin guards against regressing to the alias).
#[test]
fn vblank_chain_binding_generation_needles() {
    assert!(
        vblank_rs()
            .contains("try_push_with_binding(entry, state.chain.current_binding_generation())"),
        "ISR push must carry the full u64 binding generation"
    );
    assert!(
        vblank_rs().contains("binding_is_current(epoch, state.chain.current_binding_generation())")
            || vblank_rs().contains(
                "binding_is_current(generation, state.chain.current_binding_generation())"
            ),
        "DPC pop must check the full u64 generation"
    );
    assert!(
        vblank_rs().contains(
            "state.readiness.binding_generation() == state.chain.current_binding_generation()"
        ),
        "sampler gate must compare full u64 generations"
    );
    assert!(
        !vblank_rs().contains("state.chain.notifier_binding_epoch()"),
        "no legacy u32 epoch alias remains in the kernel seats"
    );
    assert!(
        vblank_rs().contains("state.chain.current_binding_generation() != 0"),
        "sampler gate must refuse the zero generation (0 == 0 is not current)"
    );
}

/// Gate-9 allowlist needle (Hardening minor, S2/C4 source-pin style):
/// `ampere_evo_gates` must fail closed on the action domain BEFORE
/// any work — the allowlist `matches!` sits before the first
/// `ampere_evo_classes` call in the function body, and
/// LegacyExperimentDenied is NOT in it. Mutants: M1 (delete early
/// return) and M3 (add LegacyExperimentDenied to allowlist) both
/// break these needles.
#[test]
fn gate9_allowlist_early_return_before_any_work() {
    let body_start = ampere_rs()
        .find("fn ampere_evo_gates(")
        .expect("ampere_evo_gates present");
    let body = &ampere_rs()[body_start..];
    let allowlist_at = body
        .find("EvoGateAction::Probe")
        .expect("allowlist present");
    let classes_at = body
        .find("self.ampere_evo_classes(")
        .expect("classes call present");
    assert!(
        allowlist_at < classes_at,
        "allowlist guard must precede ampere_evo_classes (placement pin)"
    );
    let guard = &body[..classes_at];
    for allowed in [
        "EvoGateAction::Probe",
        "EvoGateAction::AllocateChannels",
        "EvoGateAction::NopKick",
        "EvoGateAction::LegacyBareUpdate",
    ] {
        assert!(guard.contains(allowed), "allowlist missing {allowed}");
    }
    assert!(
        !guard.contains("EvoGateAction::LegacyExperimentDenied"),
        "LegacyExperimentDenied must NOT be allowlisted (M3 mutant)"
    );
    assert!(
        guard.contains("return;"),
        "early return present (M1 mutant)"
    );
    // Kick/word choices keyed on action, not raw gate thresholds.
    assert!(body.contains("action == EvoGateAction::LegacyBareUpdate"));
    assert!(body.contains("EvoGateAction::NopKick | EvoGateAction::LegacyBareUpdate"));
}

#[test]
fn kernel_cp_adoption_present() {
    // CP adoption landed (S3): the kernel seat now calls the
    // program-ahead ack APIs (submit_with_head in vblank_chain,
    // ack/refusal in the wrapper) instead of the legacy path.
    assert!(
        vblank_rs().contains("submit_with_head"),
        "kernel adoption must call submit_with_head"
    );
    assert!(
        vblank_rs().contains("note_program_accepted")
            && vblank_rs().contains("note_program_refused"),
        "kernel adoption must call ack/refusal"
    );
    assert!(
        DXGK_RS.contains("program_and_ack_head("),
        "dxgk submit seat must drive program-ahead"
    );
}

#[test]
fn kernel_cp_adoption_wired() {
    // Adoption landed (S3): kernel-wddm sources now call the ack
    // APIs (the pre-adoption absence gate inverts here).
    fn walk(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kernel-wddm/src");
    let mut files = Vec::new();
    walk(&root, &mut files);
    assert!(
        !files.is_empty(),
        "kernel-wddm/src not found: {}",
        root.display()
    );
    let mut found = 0usize;
    let mut legacy_calls = 0usize;
    for file in files {
        let src = fs::read_to_string(&file).unwrap_or_default();
        for needle in [
            "submit_with_head",
            "note_program_accepted",
            "note_program_refused",
        ] {
            if src.contains(needle) {
                found += 1;
            }
        }
        legacy_calls += src.matches(".submit(").count();
    }
    assert_eq!(
        legacy_calls, 0,
        "kernel must not call legacy FlipChain::submit() (adoption uses submit_with_head only)"
    );
    assert!(
        found >= 3,
        "kernel adoption callers missing (submit_with_head + ack + refused)"
    );
}

#[test]
fn cp_symbols_survive_seam_merges() {
    // CP-only source needle (no S2 symbols): the program-ahead API and
    // the legacy/option-(a) path must survive seam rebases.
    for needle in [
        "pub fn submit_with_head",
        "pub struct SubmitResult",
        "pub enum ProgramState",
        "pub fn note_program_accepted",
        "pub fn note_program_refused",
        "pub fn note_program_refused_into",
        "program_state_invalid",
    ] {
        assert!(
            flip_chain_rs().contains(needle),
            "CP needle missing after seam merge: {needle}"
        );
    }
}
