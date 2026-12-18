/// A7/A9 seat guards (G5-7 re-check on 9ddec11): the kernel flush
/// seat's two safety lines survived mutation because no host test
/// invokes the seat. Pin them as exact source needles (K5 style):
/// `now_ns` must clamp to >= 1 so a base-equal QPC read cannot stamp
/// ts_ns == 0, and the flush seat must `publish(state)` after
/// clearing the flip chain (flush_into -> retire count -> publish).
#[test]
fn seat_now_ns_clamps_nonzero() {
    let lines: Vec<&str> = vblank_rs().lines().collect();
    let idx = lines
        .iter()
        .position(|l| l.contains("fn now_ns("))
        .expect("now_ns seat clock missing");
    let body: String = lines[idx..(idx + 6).min(lines.len())].join("\n");
    assert!(
        body.contains(".max(1)"),
        "now_ns must clamp stamps to >= 1 (A9): {body}"
    );
}

#[test]
fn seat_flush_publishes_after_clear() {
    let start = vblank_rs()
        .find("pub fn flush_for_mode_change(")
        .expect("flush seat missing");
    // Slice to the closing brace at column 0 of the seat fn.
    let rest = &vblank_rs()[start..];
    let end = rest.find("\n}\n").expect("flush seat close missing");
    let body = &rest[..end];
    let into_at = body
        .find("flush_for_mode_change_into")
        .expect("flush seat must use the *_into variant");
    let count_at = body
        .find("count_batch_retired")
        .expect("flush seat must count retirements");
    let publish_at = body
        .find("publish(state)")
        .expect("flush seat must publish after clearing");
    assert!(
        into_at < count_at && count_at < publish_at,
        "flush order must be into ({into_at}) -> count ({count_at}) -> publish ({publish_at})"
    );
}

#[test]
fn stageb_c1_arm_seat_pinned() {
    // Stage B C1 (S1a): DxgkDdiCommitVidPn arms head 0 — only after the
    // commit returned SUCCESS, only under the single gate-6 predicate at
    // 6a, running state from the CORE head-state readback. Read-only:
    // no EVO writes may appear in this handler body.
    let start = DXGK_RS
        .find("fn dxgk_ddi_commit_vid_pn(")
        .expect("commit handler missing");
    let rest = &DXGK_RS[start..];
    let end = rest
        .find("\nunsafe extern")
        .expect("commit handler close missing");
    let body = &rest[..end];
    let success_at = body
        .find("NtStatus::SUCCESS.raw()")
        .expect("arm seat must gate on commit SUCCESS");
    let consult_at = body
        .find("consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout)")
        .expect("arm seat must consult gate 6a");
    let affected_at = body
        .find("affected_vid_pn_source_id == 0")
        .expect("variant arms only single-head-0 commits");
    let arm_at = body
        .find("arm_head(&mut ctx.vblank_chain, 0)")
        .expect("arm seat must arm head 0");
    let awake_at = body
        .find("head_state_is_awake(")
        .expect("arm must be readback-sourced (B3)");
    assert!(
        !body.contains("return INVALID_VIDPN_TOPOLOGY"),
        "variant must never refuse CommitVidPn (B1/B2 held pending G5-7)"
    );
    assert!(
        success_at < consult_at && consult_at < affected_at && affected_at < awake_at && awake_at < arm_at,
        "variant arm order must be SUCCESS ({success_at}) -> consult ({consult_at}) -> affected ({affected_at}) -> readback ({awake_at}) -> arm ({arm_at})"
    );
    // Dominance (G5-7 (6)): the arm block must sit inside the Allow
    // comparison branch — replacing the condition with `true` while
    // keeping the consult call as a statement must fail here.
    let allow_at = body
        .find("== nv_win_core::hw_gate::GateDecision::Allow")
        .expect("arm must ride the Allow comparison, not a bare call");
    assert!(
        consult_at < allow_at && allow_at < arm_at,
        "Allow comparison ({allow_at}) must gate arm ({arm_at})"
    );
    assert!(
        body.contains("affected_vid_pn_source_id == u32::MAX"),
        "ID_ALL must arm like source 0 (F-a)"
    );
    assert!(
        body.contains("set_head_running(&mut ctx.vblank_chain, 0, true)")
            && body.contains("set_head_running(&mut ctx.vblank_chain, 0, false)"),
        "both running arms must exist (B3)"
    );
    assert!(
        body.contains("note_arm_failure(&ctx.vblank_chain)"),
        "arm failures must be counted (F-d)"
    );
    assert!(
        normalized_code(body).contains("klog::record(b,arm_failures,"),
        "arm_failures must be observable on the existing CommitVP record (F-d)"
    );
    assert!(
        body.contains("crate::vblank_chain::unwind_count(&ctx.vblank_chain)"),
        "unwind count must ride the CommitVP b field (existing site)"
    );
    // Control-flow dominance (G5-7 (6), F-A7 seat shape): the Allow
    // verdict must be bound by the exact `consult == Allow`
    // comparison in its let statement (never a bare consult call),
    // the affected predicate must be one if condition (head 0 /
    // ID_ALL, no other disjunction), and the arm must sit inside
    // `if gate_allows` after that header. Replacing the comparison
    // with `true` must fail here.
    let let_end = body[consult_at..]
        .find(';')
        .expect("gate_allows let statement missing")
        + consult_at;
    let let_stmt = &body[consult_at..let_end];
    assert!(
        let_stmt.contains("== nv_win_core::hw_gate::GateDecision::Allow"),
        "gate_allows must be bound by the Allow comparison: {let_stmt}"
    );
    // Exclusivity (Helper-5 O1): the RHS must be the bare comparison —
    // `== Allow || true` keeps the contains() needles above green.
    assert!(
        !let_stmt.contains("||")
            && !let_stmt.contains("&&")
            && !let_stmt.contains("true")
            && !let_stmt.contains("false"),
        "gate_allows RHS must be the bare Allow comparison (no operator/literal weakening): {let_stmt}"
    );
    // No shadow rebinding (Helper-5): a second `let gate_allows = true;`
    // between the comparison and `if gate_allows` would evade every
    // needle above while Rust shadowing gates the arm on a constant.
    // Count binding PATTERNS (text before the let's `=`), so `let mut`,
    // tuple destructures, and any position all count — literal-token
    // needles miss those shadow forms (Helper-5 S2/S3).
    let mut gate_bindings = 0usize;
    for (idx, _) in body.match_indices("let") {
        let pat = body[idx + 3..].split('=').next().unwrap_or("");
        if pat
            .split(|c: char| !(c.is_alphanumeric() || c == '_'))
            .any(|t| t == "gate_allows")
        {
            gate_bindings += 1;
        }
    }
    assert_eq!(
        gate_bindings, 1,
        "exactly one gate_allows binding in the commit handler (no shadow let)"
    );
    let if_at = body[..affected_at]
        .rfind("if parsed")
        .expect("affected if header missing");
    let cond_end = body[affected_at..]
        .find("{\n")
        .expect("affected if-header close missing")
        + affected_at;
    let cond = &body[if_at..cond_end];
    assert!(
        !cond.contains(';'),
        "affected predicate must be one if condition, not statements"
    );
    assert!(
        cond.matches("||").count() == 1
            && cond.contains("|| parsed.affected_vid_pn_source_id == u32::MAX"),
        "affected predicate's only disjunction must be the ID_ALL term (no || bypass)"
    );
    let gate_if_at = body.find("if gate_allows").expect("arm gate if missing");
    assert!(
        consult_at < gate_if_at && gate_if_at < arm_at,
        "Allow comparison ({consult_at}) must gate arm ({arm_at}) via if gate_allows ({gate_if_at})"
    );
    for needle in [
        "affected_vid_pn_source_id == 0",
        "affected_vid_pn_source_id == u32::MAX",
    ] {
        assert!(
            cond.contains(needle),
            "affected predicate term {needle} must be inside the if condition"
        );
    }
    assert!(
        !body.contains("note_flip("),
        "C1 arm seat must not submit flips (that is C2/S3)"
    );
}

#[test]
fn modechange_flush_seat_pinned() {
    // F-A7 (S6): DxgkDdiCommitVidPn flushes queued old-mode tokens
    // BEFORE re-arming head 0 and confirms only after arm + sampler
    // succeed (core decision table in mode_change_model owns the
    // gating). Flips the pre-fix "zero callers" state to exactly one
    // flush and one confirm call site, in this handler only.
    // KNOWN LIMITS: text pins are best-effort — normalization strips
    // comments/strings so needles cannot hide there, but aliasing or
    // indirection could evade them, and source order proves call-site
    // placement, not runtime reachability (the core decision tests
    // own the branch table).
    let start = DXGK_RS
        .find("fn dxgk_ddi_commit_vid_pn(")
        .expect("commit handler missing");
    let rest = &DXGK_RS[start..];
    let end = rest
        .find("\nunsafe extern")
        .expect("commit handler close missing");
    let body = normalized_code(&rest[..end]);
    assert_eq!(
        body.matches("flush_for_mode_change(").count(),
        1,
        "exactly one flush call site in the commit handler"
    );
    assert_eq!(
        body.matches("confirm_mode_change(").count(),
        1,
        "exactly one confirm call site in the commit handler"
    );
    let flush_at = body.find("flush_for_mode_change(").unwrap();
    let arm_at = body.find("arm_head(&mutctx.vblank_chain,0)").unwrap();
    let sample_at = body.find("sample_notifier_snapshot(").unwrap();
    let confirm_at = body.find("confirm_mode_change(").unwrap();
    assert!(
        flush_at < arm_at && arm_at < sample_at && sample_at < confirm_at,
        "seat order must be flush ({flush_at}) -> arm ({arm_at}) -> sample ({sample_at}) -> confirm ({confirm_at})"
    );
    assert!(
        body.contains("should_flush(&inputs)") && body.contains("should_confirm(&inputs,&outcome)"),
        "seat must execute the core mode-change decision table"
    );
    assert_eq!(
        body.matches("note_mode_change_failure(").count(),
        3,
        "flush-fail, no-timing flush-skip and confirm-fail must each count (L3)"
    );
    let whole = normalized_code(DXGK_RS);
    assert_eq!(
        whole.matches("flush_for_mode_change(").count(),
        1,
        "zero flush callers anywhere else in dxgk.rs"
    );
    assert_eq!(
        whole.matches("confirm_mode_change(").count(),
        1,
        "zero confirm callers anywhere else in dxgk.rs"
    );
    // Normalized needle: CommitVP `d` field carries mode-change
    // rejects on the existing record (no klog growth). Windows
    // rustfmt wraps the record call, so match on normalized text.
    let rawn = normalized_code(&rest[..end]);
    assert!(
        rawn.contains("klog::record(b,arm_failures,unwind_count,s2_refusals,mode_change_failures"),
        "CommitVP d field must carry mode_change_failures"
    );
    assert!(
        rawn.contains("mode_change_failure_count(&ctx.vblank_chain)"),
        "CommitVP d source must be the sticky mode-change counter"
    );
}

#[test]
fn stageb_c2_submit_seat_pinned() {
    // Stage B C2 (S3): SetVidPnSourceAddress submits to the flip chain —
    // only under the single gate-6 predicate at 6b, only on an exact
    // registered-buffer hit (never the latest tracked address, A2),
    // format pinned B8G8R8A8 by the C3 contract. Pure queue: no EVO
    // programming (C4) may appear in this handler.
    let start = DXGK_RS
        .find("fn dxgk_ddi_set_vid_pn_source_address(")
        .expect("address handler missing");
    let rest = &DXGK_RS[start..];
    let end = rest
        .find("\nunsafe extern")
        .expect("address handler close missing");
    let body = &rest[..end];
    let latch_at = body
        .find("note_source_address(")
        .expect("latch seat missing");
    let consult_at = body
        .find("consult_gate6(nv_win_core::hw_gate::Gate6Stage::FlipChain)")
        .expect("submit seat must consult gate 6b");
    let allow_at = body
        .find("== nv_win_core::hw_gate::GateDecision::Allow")
        .expect("submit must ride the Allow comparison (dominance pin)");
    let armed_at = body
        .find("head_armed(&ctx.vblank_chain, 0)")
        .expect("submit-or-fail must predicate on armed head (B5)");
    let running_at = body
        .find("head_running(&ctx.vblank_chain, 0)")
        .expect("predicate must include running head (F-b)");
    let lookup_at = body
        .find("registered_buffer_at(")
        .expect("submit seat must do exact registration lookup");
    let flip_at = body
        .find("submit_flip(")
        .expect("submit seat must call submit_flip (CP-1 queue-first)");
    let became_at = body
        .find("0 if out.became_head")
        .expect("program-ahead must gate on became_head");
    let program_at = body
        .find("program_and_ack_head(")
        .expect("became-head path must program ahead");
    assert!(
        consult_at < allow_at
            && allow_at < armed_at
            && armed_at < running_at
            && running_at < lookup_at
            && lookup_at < flip_at
            && flip_at < became_at
            && became_at < program_at
            && program_at < latch_at,
        "submit order must be consult ({consult_at}) -> Allow ({allow_at}) -> armed ({armed_at}) -> running ({running_at}) -> lookup ({lookup_at}) -> submit_flip ({flip_at}) -> became_head ({became_at}) -> program ({program_at}) -> latch ({latch_at})"
    );
    // Wrapper ordering (s11.4): push -> sample -> ack; refusal
    // consumes the chain's synchronous batch at the seat.
    let ws = vblank_rs()
        .find("pub fn program_and_ack_head(")
        .expect("program_and_ack_head wrapper missing");
    let wrest = &vblank_rs()[ws..];
    let we = wrest.find("\n}\n").expect("wrapper close missing");
    let wbody = &wrest[..we];
    let push_at = wbody
        .find("call_program_seat(")
        .expect("wrapper must push via the outlined C4 seat shim");
    let sample_at = wbody
        .find("sample_notifier_snapshot(state)")
        .expect("wrapper must sample after push");
    let ack_at = wbody
        .find("note_program_accepted(cur.0)")
        .expect("wrapper must ack after sample");
    assert!(
        push_at < sample_at && sample_at < ack_at,
        "wrapper order must be push ({push_at}) -> sample ({sample_at}) -> ack ({ack_at})"
    );
    assert!(
        wbody.contains("consume_refusal_batch(state, out, cur.0)"),
        "wrapper must refuse via the outlined batch consumer"
    );
    let cs = vblank_rs()
        .find("fn consume_refusal_batch(")
        .expect("refusal consumer missing");
    let crest = &vblank_rs()[cs..];
    let ce = crest.find("\n}\n").expect("consumer close missing");
    assert!(
        crest[..ce].contains("note_program_refused_into(token, ts, scratch)"),
        "consumer must use the scratch-batch _into refusal API"
    );
    let shim_at = vblank_rs()
        .find("fn call_program_seat(")
        .expect("outlined C4 seat shim missing");
    let shim_rest = &vblank_rs()[shim_at..];
    let shim_end = shim_rest.find("\n}\n").expect("shim close missing");
    assert!(
        shim_rest[..shim_end].contains("on_program_flip("),
        "shim must call the C4 seat"
    );
    // Control-flow dominance (G5-7 (6)): every conjunct must sit
    // INSIDE the `if` header slice — a mutant keeping the calls as
    // statements behind `if true` must fail here. Anchored at the
    // `if` keyword; any statement terminator inside fails the pin.
    let if_at = body[..consult_at]
        .rfind("if ctx")
        .expect("submit if header missing");
    let cond_end = body[consult_at..]
        .find("{\n")
        .expect("submit if-header close missing")
        + consult_at;
    let cond = &body[if_at..cond_end];
    assert!(
        !cond.contains(';'),
        "submit predicate must be one if condition, not statements"
    );
    assert!(
        !cond.contains("||") && !cond.contains("!crate::vblank_chain::"),
        "submit predicate must be a pure && chain (no || bypass, no negated conjunct)"
    );
    // Positive form (recheck #3): the WHOLE normalized condition must
    // equal the expected conjunct chain — equality-negation, dropped
    // conjuncts, or operator swaps all change the normalized text.
    let normalized: String = cond.split_whitespace().collect::<Vec<_>>().join(" ");
    let expected = "if ctx .present_gate .consult_gate6(nv_win_core::hw_gate::Gate6Stage::FlipChain) == nv_win_core::hw_gate::GateDecision::Allow && crate::vblank_chain::head_armed(&ctx.vblank_chain, 0) && crate::vblank_chain::head_running(&ctx.vblank_chain, 0)";
    assert_eq!(
        normalized, expected,
        "submit condition must be exactly the 3-conjunct && chain (head bypasses ready via became_head program path)"
    );
    for needle in ["GateDecision::Allow", "head_armed(", "head_running("] {
        assert!(
            cond.contains(needle),
            "submit predicate conjunct {needle} must be inside the if condition"
        );
    }
    assert!(
        body.contains("ret.raw()") && !body.contains("st.raw()"),
        "handler must return the submit-seat status (ret), not st (F-b)"
    );
    assert!(
        body.contains("NtStatus::INSUFFICIENT_RESOURCES")
            && body.contains("NtStatus::INVALID_PARAMETER"),
        "submit-or-fail must map errors (B5), never SUCCESS-without-submit"
    );
    assert!(
        body.contains("PresentFormat::B8G8R8A8"),
        "C2 format must stay pinned B8G8R8A8 until C3 desc decode"
    );
    assert!(
        !body.contains("iso_program_for("),
        "C2 submit seat must not program EVO (that is C4)"
    );
    // Lookup + publish discipline in the chain module.
    assert!(
        vblank_rs().contains("pub fn registered_buffer_at("),
        "registered_buffer_at seat missing"
    );
    assert!(
        vblank_rs().contains("pub fn head_armed("),
        "head_armed seat missing (B5 predicate)"
    );
    assert!(
        vblank_rs().contains("FlipChainError::BufferInUse"),
        "note_flip must map busy/queue-full to code 4 (B5; BatchFull is unreachable in submit)"
    );
    for seat in [
        "pub fn head_running(",
        "pub fn completion_ready(",
        "pub fn registration_ready(",
        "pub fn program_flip_ready(",
    ] {
        assert!(vblank_rs().contains(seat), "{seat} predicate seat missing");
    }
    for seat in ["pub fn register_buffer(", "pub fn note_buffer_resident("] {
        let s = vblank_rs().find(seat).expect("registration seat missing");
        let r = &vblank_rs()[s..];
        let e = r.find("\n}\n").expect("registration seat close missing");
        assert!(
            r[..e].contains("publish(state)"),
            "{seat} must publish so the ISR proof snapshot refreshes"
        );
    }
}

#[test]
fn stageb_readiness_lifecycle_pinned() {
    // Audit F-b durable invariant: registration/program-flip readiness
    // must not survive Stop/TDR/restart. Each lifecycle seat body must
    // call the shared clear; the setters must have no call sites yet
    // (sole-writer discipline until the C3/C4 seats land, which must
    // update this pin to their own file).
    for (seat, call) in [
        (
            "pub fn stop_vblank(",
            "\n    clear_readiness(state, ClearReason::Stop, true);\n",
        ),
        (
            "pub fn tdr_reset(",
            "\n    clear_readiness(state, ClearReason::TdrReset, true);\n",
        ),
        (
            "pub fn restart_after_tdr(",
            "\n    clear_readiness(state, ClearReason::Restart, false);\n",
        ),
    ] {
        let s = vblank_rs().find(seat).expect("lifecycle seat missing");
        let r = &vblank_rs()[s..];
        let e = r.find("\n}\n").expect("lifecycle seat close missing");
        assert!(
            r[..e].contains(call),
            "{seat} must clear executor readiness as a top-level statement (F-b invariant; dead-branch wraps fail)"
        );
    }
    assert!(
        vblank_rs().contains("fn clear_readiness("),
        "shared readiness-clear helper missing"
    );
    assert!(
        !DXGK_RS.contains("note_program_flip_ready(")
            && !ampere_rs().contains("note_program_flip_ready(")
            && !notifier_bind_rs().contains("note_program_flip_ready("),
        "note_program_flip_ready( must stay out of DDI/S2/binding modules"
    );
    // FLIP-5 C4 seat: exactly one true caller, inside the Allow path,
    // ordered AFTER the executor push call (F-A9 push-success only).
    let fln = normalized_code(flip_program_rs());
    assert_eq!(
        fln.matches("note_program_flip_ready(state,true)").count(),
        1,
        "C4 seat must have exactly one readiness true caller"
    );
    let push_at = fln
        .find("publish_interlocked_pair(")
        .expect("C4 executor push call missing");
    let ready_at = fln
        .find("note_program_flip_ready(state,true)")
        .expect("C4 readiness call missing");
    assert!(
        push_at < ready_at,
        "F-A9: readiness true call must sit after the executor push"
    );
    // FLIP-4 S1b binding executor seat: the two notifier binding setters
    // and the registration-ready bit now have exactly one caller module
    // (`dxgk/notifier_bind.rs`), never the DDI root or the S2 executor.
    assert!(
        !DXGK_RS.contains("note_registration_ready(")
            && !ampere_rs().contains("note_registration_ready(")
            && !DXGK_RS.contains("note_notifier_binding(")
            && !ampere_rs().contains("note_notifier_binding("),
        "binding/registration setters stay out of dxgk.rs/ampere.rs (seat module only)"
    );
    assert_eq!(
        notifier_bind_rs()
            .matches("note_registration_ready(")
            .count(),
        1,
        "registration-ready has exactly one seat caller"
    );
    assert_eq!(
        notifier_bind_rs().matches("note_notifier_binding(").count(),
        3,
        "binding seat calls the binding setter for withdraw, publish and refusal clear"
    );
    assert_eq!(
        notifier_bind_rs().matches("note_notifier_mapped(").count(),
        1,
        "mapped VA publish has exactly one seat caller"
    );
}
