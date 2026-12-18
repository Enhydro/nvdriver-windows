/// Strip comments + string/char contents and all whitespace so
/// source pins match code tokens only: comments/strings cannot
/// smuggle needles, and alias spellings (`(*state).field`,
/// spaced macro calls, casts) survive normalization.
fn normalized_code(src: &str) -> String {
    let bytes: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    let mut depth = 0usize;
    while i < bytes.len() {
        let c = bytes[i];
        let n = bytes.get(i + 1).copied();
        if depth > 0 {
            if c == '/' && n == Some('*') {
                depth += 1;
                i += 2;
            } else if c == '*' && n == Some('/') {
                depth -= 1;
                i += 2;
            } else {
                i += 1;
            }
            continue;
        }
        if c == '/' && n == Some('/') {
            while i < bytes.len() && bytes[i] != '\n' {
                i += 1;
            }
            continue;
        }
        if c == '/' && n == Some('*') {
            depth = 1;
            i += 2;
            continue;
        }
        if c == '"' {
            i += 1;
            while i < bytes.len() {
                if bytes[i] == '\\' {
                    i += 2;
                } else if bytes[i] == '"' {
                    i += 1;
                    break;
                } else {
                    i += 1;
                }
            }
            continue;
        }
        if c == '\'' {
            // Char literal (incl. escapes) only when it really
            // looks like one; lifetimes pass through untouched.
            let looks_char = matches!((n, bytes.get(i + 2)), (Some('\\'), _) | (_, Some('\'')));
            if looks_char {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == '\\' {
                        i += 2;
                    } else if bytes[i] == '\'' {
                        i += 1;
                        break;
                    } else {
                        i += 1;
                    }
                }
                continue;
            }
            out.push(c);
            i += 1;
            continue;
        }
        if !c.is_whitespace() {
            out.push(c);
        }
        i += 1;
    }
    out
}

#[test]
fn stageb_scratch_no_alias_pinned() {
    // P2/P3 (G5-7 delta, Orch A/B tickets): feed_flip_chain
    // iterates the vblank batch held in the feed scratch across
    // program_and_ack_head; the refusal path must NEVER directly
    // reference that scratch in its own body (clobber => double-counted retires,
    // duplicate pushes). Distinct wrapper newtypes per field +
    // comment-stripped normalized needles (exact-substring pins
    // were evadable via `(*state).field` + a needle comment).
    // Kernel lib tests are E0152-blocked on host: this pin +
    // mutant is the executable evidence; core refusal semantics
    // are behaviorally covered by flip_chain_model tests.
    assert!(
        vblank_rs().contains("flip_batch_scratch: FlipBatchScratch"),
        "feed scratch field must use the FlipBatchScratch newtype"
    );
    assert!(
        vblank_rs().contains("flip_refusal_scratch: FlipRefusalScratch"),
        "refusal scratch field must use the FlipRefusalScratch newtype"
    );
    let whole = normalized_code(vblank_rs());
    assert!(
        whole.contains("addr_of_mut!((*dst).flip_batch_scratch)"),
        "init_in_place must initialize the feed scratch field"
    );
    assert!(
        whole.contains("addr_of_mut!((*dst).flip_refusal_scratch)"),
        "init_in_place must initialize the refusal scratch field"
    );
    // P3 helper scan (whole file): owner-site counts are exact, so
    // an out-of-body helper returning either scratch goes RED.
    assert_eq!(
        whole.matches("flip_batch_scratch.0").count(),
        3,
        "feed scratch .0 borrows must be exactly feed/drain/flush (P3)"
    );
    assert_eq!(
        whole.matches("flip_refusal_scratch.0").count(),
        1,
        "refusal scratch .0 borrow must be exactly the consume site (P3)"
    );
    // Accessor-split scan (P3 residual): total field-token counts
    // are exact too, so a helper that splits field from `.0`
    // (addr_of_mut!(state.flip_batch_scratch) then .0 via a temp)
    // still adds a token and goes RED. Claim scope: helpers that
    // add an owner site — not a runtime aliasing proof.
    assert_eq!(
        whole.matches("flip_batch_scratch").count(),
        5,
        "feed scratch token owner sites must be exactly: field decl, init_in_place, feed_flip_chain, drain_flip_count, flush_for_mode_change (P3)"
    );
    assert_eq!(
        whole.matches("flip_refusal_scratch").count(),
        3,
        "refusal scratch token owner sites must be exactly: field decl, init_in_place, consume_refusal_batch (P3)"
    );
    let feed_at = vblank_rs()
        .find("fn feed_flip_chain(")
        .expect("feed_flip_chain missing");
    let feed = &vblank_rs()[feed_at..];
    let feed_end = feed
        .find("\n/// Post-unlock emit phase")
        .expect("feed end missing");
    let feed_norm = normalized_code(&feed[..feed_end]);
    assert!(
        feed_norm.contains("state.flip_batch_scratch.0"),
        "feed must read the vblank batch from the feed scratch"
    );
    assert!(
        !feed_norm.contains("flip_refusal_scratch"),
        "feed must not directly reference the refusal scratch in this body"
    );
    let cons_at = vblank_rs()
        .find("fn consume_refusal_batch(")
        .expect("consume_refusal_batch missing");
    let cons = &vblank_rs()[cons_at..];
    let cons_end = cons
        .find("\n///")
        .expect("consume_refusal_batch end missing");
    let cons_norm = normalized_code(&cons[..cons_end]);
    assert!(
        cons_norm.contains("state.flip_refusal_scratch.0"),
        "refusal consumption must write the dedicated refusal scratch"
    );
    assert_eq!(
        cons_norm.matches("flip_refusal_scratch").count(),
        1,
        "refusal scratch token must appear exactly once (the borrow)"
    );
    assert!(
        !cons_norm.contains("flip_batch_scratch"),
        "refusal consumption must never directly reference the feed scratch in this body (P2/P3)"
    );
}

#[test]
fn stageb_rearm_site_pinned() {
    // Re-arm single-call-site rule (Orch A ruling): exactly ONE
    // `note_notifier_rearmed(` call site in kernel-wddm, in the
    // publish/ack path. FLIP-4 lands it in `program_and_ack_head`
    // BEFORE the C4 seat push (order re-arm -> push -> sample -> ack;
    // unreachable today behind the deny gates/SEAT_OK never returned).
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
    let mut sites = 0usize;
    for file in files {
        let src = fs::read_to_string(&file).unwrap_or_default();
        sites += src.matches("note_notifier_rearmed(").count();
    }
    assert_eq!(
        sites, 1,
        "re-arm call site must be exactly one kernel site (publish/ack path)"
    );
    let seat_fn_at = vblank_rs()
        .find("pub fn program_and_ack_head(")
        .expect("program_and_ack_head missing");
    let rearm_at = vblank_rs()
        .find("state.chain.note_notifier_rearmed();")
        .expect("re-arm call site missing from vblank_chain");
    let push_at = vblank_rs()[seat_fn_at..]
        .find("call_program_seat(")
        .map(|o| o + seat_fn_at)
        .expect("seat push call missing from program_and_ack_head");
    let ok_at = vblank_rs()[seat_fn_at..]
        .find("verdict == crate::flip_program::SEAT_OK")
        .map(|o| o + seat_fn_at)
        .expect("SEAT_OK arm missing");
    let sample_at = vblank_rs()[seat_fn_at..]
        .find("sample_notifier_snapshot(state);")
        .map(|o| o + seat_fn_at)
        .expect("sampler call missing");
    let ack_at = vblank_rs()[seat_fn_at..]
        .find("note_program_accepted(cur.0)")
        .map(|o| o + seat_fn_at)
        .expect("ack call missing");
    assert!(
        seat_fn_at < rearm_at
            && rearm_at < push_at
            && push_at < ok_at
            && ok_at < sample_at
            && sample_at < ack_at,
        "publish/ack order must be re-arm -> seat push -> SEAT_OK -> sampler -> ack"
    );
}

#[test]
fn c3_s2_symbols_survive_core_merges() {
    // S2-only source needle on the L1 layer: the guard logic for the
    // certificate/alias/format/occupied-slot must survive merges.
    for needle in [
        "pub fn unregister_buffer",
        "pub struct ProofInvalidation",
        "pub source_id: u32",
        "pub pa: u64",
        "pub size_bytes: u64",
        "AliasedBuffer",
        "UnsupportedFormat",
        "FormatMismatch",
        "slot.backing.is_some()",
        "ranges_overlap",
    ] {
        assert!(
            flip_chain_rs().contains(needle) || scanout_presenter_rs().contains(needle),
            "S2 needle missing after merge: {needle}"
        );
    }
}

#[test]
fn stageb_s2_skeleton_pinned() {
    // S2 skeleton (plan s10.2): permit-first executor; steps 1-3
    // deny-stubbed (sole `2` return), step 4 non-mutating
    // validation shell, step 5 real chain registration
    // (impl/s2-register-seat) — unreachable while steps 2-3 deny
    // and the StaticScanout consult denies. NOTHING reachable
    // may touch hardware; real steps land per-stage with their
    // own pins and replace the stubs one at a time.
    let s = ampere_rs()
        .find("fn ampere_s2_register_scanout(")
        .expect("S2 skeleton executor missing");
    let r = &ampere_rs()[s..];
    let e = r.find("\n    }\n").expect("S2 skeleton close missing");
    let body = &r[..e];
    let consult_at = body
        .find("consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout)")
        .expect("skeleton must consult gate 6a first");
    assert!(
        body.contains("GateDecision::Allow"),
        "skeleton must ride the Allow comparison"
    );
    // Consult must be the FIRST executable statement (comments and
    // blank lines only may precede it) — statement-prefix mutants
    // that pre-run logic before the permit check must fail (P1).
    let open_at = body.find("{\n").expect("executor body open missing");
    let consult_line_at = body[..consult_at].rfind('\n').map(|i| i + 1).unwrap_or(0);
    for line in body[open_at + 2..consult_line_at].lines() {
        let t = line.trim();
        assert!(
            t.is_empty() || t.starts_with("//"),
            "consult must be the first executable statement, found: {t}"
        );
    }
    let mut prev = consult_at;
    for step in [
        "ampere_s2_step1_alloc_pin(state, request)",
        "ampere_s2_step2_gmmu_map(cap, request)",
        "ampere_s2_step3_ctxdma_bind(cap, request)",
        "ampere_s2_step4_plan_shell(request)",
        "ampere_s2_step5_register(state, request)",
    ] {
        let at = body
            .find(step)
            .unwrap_or_else(|| panic!("executor must call {step} in order"));
        assert!(
            at > prev,
            "step order violated at {step} ({at} after {prev})"
        );
        prev = at;
    }
    for (step, needle) in [
        (
            "fn ampere_s2_step2_gmmu_map(",
            "ampere_s2_step2_impl(cap,request)",
        ),
        (
            "fn ampere_s2_step3_ctxdma_bind(",
            "ampere_s2_step3_impl(cap,request)",
        ),
    ] {
        let ss = ampere_rs().find(step).expect("step delegate missing");
        let sr = &ampere_rs()[ss..];
        let se = sr.find("\n    }\n").expect("delegate close missing");
        let srn = normalized_code(&sr[..se]);
        assert!(
            srn.contains(needle),
            "{step} must delegate to the impl in ampere_s2_steps.rs"
        );
    }
    let steps_src = ampere_s2_steps_rs();
    let stepsn = normalized_code(steps_src);
    assert!(
        stepsn.contains("fninstall_gmmu_root"),
        "capability must define install_gmmu_root"
    );
    assert!(
        stepsn.contains("CapabilityRefused"),
        "capability must refuse fail-closed at this stage"
    );
    assert!(
        stepsn.contains("step2_gmmu_map("),
        "step2 impl must call core step2_gmmu_map"
    );
    assert!(
        stepsn.contains("step3_ctxdma_bind("),
        "step3 impl must call core step3_ctxdma_bind"
    );
    assert!(
        stepsn.contains("clear_gmmu_map("),
        "arena zeroing must walk plan leaves via core clear_gmmu_map (P2)"
    );
    assert!(
        stepsn.contains("cleared==plan.pages"),
        "clear success must require cleared == plan.pages (P2 count check)"
    );
    // Per-function normalized pins replace the whole-skeleton denylist
    // (plan s10.2 pin redesign).
    let step2_fn = source_fn_body(steps_src, "ampere_s2_step2_impl");
    let step2n = normalized_code(step2_fn);
    let arch_at = step2n
        .find("ampere_s2_scanout_arch()")
        .expect("step2 body must derive arch from the session");
    let plan_at = step2n
        .find("step2_gmmu_map(")
        .expect("step2 body must call core step2_gmmu_map");
    assert!(
        arch_at < plan_at,
        "step2 arch must be session-derived before the core plan call"
    );
    for forbidden in [
        "register_buffer(",
        "note_buffer_resident(",
        "note_notifier_binding(",
        "MmMapLockedPages",
        ".write32(",
        "ptr::write",
        ".fill(",
        "write_bytes",
        "zero_arena",
        "copy_nonoverlapping",
        "arena[",
        "arena_bytes[",
    ] {
        assert!(
            !step2n.contains(forbidden),
            "step2 body must never reach {forbidden}"
        );
    }
    let step3_start = steps_src
        .find("fn alloc_surface_ctxdma(")
        .expect("step3 capability alloc missing");
    let step3_end = steps_src
        .find("fn ampere_s2_clear_arena(")
        .expect("step3 capability slice close missing");
    assert!(
        step3_start < step3_end,
        "step3 capability slice order malformed"
    );
    let step3n = normalized_code(&steps_src[step3_start..step3_end]);
    for needle in [
        "NV01_CONTEXT_DMA",
        "NV0002_CTRL_CMD_BIND_CONTEXTDMA",
        "CtxDmaAllocParams",
        "encode_ctxdma_bind",
        "ampere_rm_alloc_r570",
        "ampere_rm_ctrl_r570",
        "ampere_rm_free_r570",
        "step3_ctxdma_bind(",
    ] {
        assert!(
            step3n.contains(needle),
            "step3 slice must carry {needle} via the landed encoders/session seams"
        );
    }
    for forbidden in [
        "register_buffer(",
        "note_buffer_resident(",
        "note_notifier_binding(",
        "MmMapLockedPages",
        ".write32(",
        "ptr::write",
        "zero_arena",
    ] {
        assert!(
            !step3n.contains(forbidden),
            "step3 slice must never reach {forbidden}"
        );
    }
    assert!(
        normalized_code(gsp_session_rs()).contains("pubwindow_channel:"),
        "session must retain the window channel handle"
    );
    assert!(
        normalized_code(gsp_session_rs()).contains("pubsteps:"),
        "slot must carry S2SlotSteps state"
    );
    // Step-1: occupied guard, then pure layout validation, then
    // ensure-planner — in that order, before any allocator
    // contact. Code needles run on normalized source (comments/
    // strings stripped) so smuggled text cannot satisfy them
    // (G5-7 P2); the placement comment needle stays raw by
    // design (it pins the documented contract text itself).
    let s1 = ampere_rs()
        .find("fn ampere_s2_step1_alloc_pin(")
        .expect("step-1 body missing");
    let s1r = &ampere_rs()[s1..];
    let s1e = s1r.find("\n    }\n").expect("step-1 close missing");
    let s1body = &s1r[..s1e];
    let s1n = normalized_code(s1body);
    let occ_at = s1n
        .find("s2_slots[request.slot].is_some()")
        .expect("step-1 must guard occupied slots");
    let val_at = s1n
        .find("validate_scanout_layout(")
        .expect("step-1 must validate layout before reserving");
    let seam_at = s1n
        .find("ampere_s2_ensure_planner(request)")
        .expect("step-1 must pass through the planner ensure seam");
    assert!(
        occ_at < val_at && val_at < seam_at,
        "step-1 order must be occupied ({occ_at}) -> validate ({val_at}) -> ensure planner ({seam_at})"
    );
    assert!(
        s1n.contains("planner.alloc("),
        "step-1 must allocate from the session planner"
    );
    assert!(
        !s1n.contains("apply_reserve_set("),
        "caller reserves are session-once (applied in ensure), never per-request (F-A10)"
    );
    let alloc_at = s1n
        .find("planner.alloc(")
        .expect("step-1 must allocate from the session planner");
    assert!(
        seam_at < alloc_at,
        "planner ensure (with reserve sets) must precede alloc ({seam_at} < {alloc_at}) (P1)"
    );
    let att_at = s1n
        .find("if!request.caller_reserves_complete||request.caller_reserve_count>4{")
        .expect("attestation gate missing");
    assert!(
        att_at < seam_at,
        "attestation must gate before planner ensure ({att_at} < {seam_at}) (F-A11)"
    );
    assert!(
        !s1n.contains("release_reserve_set("),
        "step-1 failure paths must not release session caller reserves (F-A10)"
    );
    assert!(
        s1n.contains("ScanoutAlloc::bind("),
        "step-1 must bind the allocation as scanout before storing"
    );
    assert!(
        s1n.contains("s2_slots[request.slot]=Some("),
        "step-1 must store the bound slot on success"
    );
    assert!(
        s1n.contains("planner.free(handle)"),
        "bind failure must free the just-allocated tile (undo ladder)"
    );
    assert!(
        s1n.contains("PhysicalSegmentKind::VramInvisible"),
        "step-1 must prefer VramInvisible placement"
    );
    assert!(
        s1body.contains("no CPU write"),
        "placement contract must state no CPU write is assumed (CE-DMA path)"
    );
    assert!(
        s1n.contains("caller_reserves_complete"),
        "step-1 must gate on the caller completeness attestation (P1)"
    );
    assert!(
        s1n.contains("if!request.caller_reserves_complete||request.caller_reserve_count>4{"),
        "attestation gate condition must be exact on normalized code (P1)"
    );
    assert!(
        s1n.contains("note_s2_refusal"),
        "incomplete attestation must count on the CommitVP c field"
    );
    assert!(
        s1n.contains("s2_caller_live"),
        "step-1 must match requests against the live session caller set (F-A10)"
    );
    assert!(
        s1n.contains("s2_caller_specs[..self.s2_caller_count]"),
        "session-match must compare the full spec slice, not just count (R3)"
    );
    assert_eq!(
        s1n.matches(
            "ifself.s2_caller_live&&(request.caller_reserve_count!=self.s2_caller_count||request.caller_reserves[..request.caller_reserve_count]!=self.s2_caller_specs[..self.s2_caller_count]){"
        )
        .count(),
        1,
        "session-match guard must be the exact condition (neutralization kills it)"
    );
    assert!(
        s1n.contains("ampere_s2_scanout_arch()"),
        "step-1 must bind with the session-detected arch, never a hardcoded constant"
    );
    assert!(
        !s1n.contains("ScanoutArch::Blackwell"),
        "step-1 body must not hardcode Blackwell (session arch only)"
    );
    let ens_at = ampere_rs()
        .find("fn ampere_s2_ensure_planner(")
        .expect("ensure_planner missing");
    let ens = &ampere_rs()[ens_at..];
    let ens_end = ens.find("\n    }").expect("ensure_planner close missing");
    let ensn = normalized_code(&ens[..ens_end]);
    assert!(
        ensn.contains("PhysicalMemory::new("),
        "ensure_planner must construct the session planner"
    );
    assert_eq!(
        ensn.matches("apply_reserve_set(").count(),
        2,
        "ensure_planner must apply cited + caller reserve sets at creation (P1/F-A10)"
    );
    assert!(
        ensn.contains("wm::PRAMIN_SIZE"),
        "Ampere VGA reserve must use the cited PRAMIN envelope size"
    );
    assert!(
        ensn.contains("gsp_boot::GH100_VGA_WORKSPACE_SIZE"),
        "Blackwell VGA reserve must use the cited GH100 workspace size"
    );
    assert_eq!(
        ensn.matches("self.s2_planner=Some(planner)").count(),
        1,
        "planner must be stored exactly once, after all reserves succeed"
    );
    let arch_at = ampere_rs()
        .find("fn ampere_s2_scanout_arch(")
        .expect("scanout arch mapping missing");
    let arch = &ampere_rs()[arch_at..];
    let arch_end = arch.find("\n    }").expect("scanout arch close missing");
    let archn = normalized_code(&arch[..arch_end]);
    assert!(
        archn.contains("ArchFamily::Ampere"),
        "arch mapping must key on the session ArchFamily"
    );
    assert!(
        archn.contains("ScanoutArch::Ampere"),
        "GA10x (Ampere) session must bind the Ampere layout"
    );
    assert!(
        archn.contains("_=>None"),
        "unknown/unsupported ArchFamily must refuse (no scanout arch)"
    );
    let undo_at = ampere_rs()
        .find("fn ampere_s2_step1_undo(")
        .expect("undo missing");
    let undo = &ampere_rs()[undo_at..];
    let undo_end = undo.find("\n    }\n").expect("undo close missing");
    let undon = normalized_code(&undo[..undo_end]);
    assert!(
        !undon.contains("release_reserve_set("),
        "undo must not release session caller reserves (F-A10)"
    );
    assert!(
        undon.contains("ampere_s2_teardown_slot(self,cap,state,slot)"),
        "undo must route through the M1 execute-then-apply teardown seat"
    );
    assert!(
        !undon.contains("zero_arena"),
        "undo must never zero the whole shared arena (P2)"
    );
    let teardownn = normalized_code(ampere_s2_teardown_rs());
    assert!(
        teardownn.contains("next_teardown_action(")
            && teardownn.contains("execute_teardown_action(")
            && teardownn.contains("apply_teardown_action("),
        "teardown seat must compose the core walker execute-then-apply"
    );
    let exec_at = teardownn
        .find("if!execute_teardown_action(session,cap,chain,action){returnfalse;}")
        .expect("teardown must fail closed when execute fails");
    let apply_at = teardownn
        .find("ifapply_teardown_action(model,event,action).is_err(){returnfalse;}")
        .expect("teardown must apply the walker action");
    assert!(
        exec_at < apply_at,
        "teardown must execute hardware before applying walker state (R12)"
    );
    assert!(
        teardownn.contains("cap.free_ctxdma("),
        "teardown must execute FreeCtxdma actions via the capability (Q5)"
    );
    assert!(
        teardownn.contains("ampere_s2_clear_arena("),
        "teardown must execute UnmapGmmu via plan-scoped clearing (Q5)"
    );
    assert!(
        teardownn.contains("planner.free(handle).is_ok()"),
        "teardown must check the slot free result (truthful counting)"
    );
    assert!(
        !teardownn.contains("zero_arena"),
        "teardown must never zero the whole shared arena (P2)"
    );
    assert!(
        ampere_rs().contains("pub caller_reserves:"),
        "request must carry the caller-supplied reserve list (P1)"
    );
    assert!(
        vblank_rs().contains("pub fn note_s2_refusal"),
        "vblank chain must expose the S2 refusal counter"
    );
    assert!(
        DXGK_RS.contains("s2_refusal_count(&ctx.vblank_chain)"),
        "CommitVP c field must carry the S2 refusal count (existing site)"
    );
    assert!(
        normalized_code(gsp_session_rs()).contains("pubs2_caller_set:"),
        "session must hold the caller reserve set (F-A10)"
    );
    assert!(
        normalized_code(gsp_session_rs()).contains("s2_caller_live=false"),
        "teardown must clear the live caller-set flag (R3)"
    );
    assert!(
        !normalized_code(gsp_session_rs()).contains("pubcaller_set:"),
        "slot must not hold per-slot caller reserves (session-once)"
    );
    assert_eq!(
        ampere_rs().matches("const S2_INST_VRAM_BASE").count(),
        1,
        "InstVram base must have exactly one cited definition (P3 dedupe)"
    );
    assert!(
        gsp_session_rs().contains("self.s2_planner = None"),
        "stop/restart teardown must drop the planner (fresh alloc ids)"
    );
    assert!(
        ampere_rs().contains("pub geometry: Option<"),
        "request must carry optional geometry for step-1"
    );
    assert_eq!(
        body.matches("ampere_s2_step1_undo(cap, state, request.slot)")
            .count(),
        4,
        "every downstream failure branch must run the step-1 undo ladder"
    );
    assert!(
        gsp_session_rs().contains("pub s2_planner: Option<")
            && gsp_session_rs().contains("pub s2_slots: [Option<S2SlotState>; 4]")
            && gsp_session_rs().contains("pub bar1_size: u64")
            && gsp_session_rs().contains("self.bar1_size = bar1_info.size")
            && gsp_session_rs().contains("pub arch_family: ArchFamily")
            && gsp_session_rs().contains("self.arch_family = identity.arch_family"),
        "session must own the step-1 planner + slots + runtime bar1_size + arch"
    );
    assert!(
        ampere_rs().contains("self.arch_family = ArchFamily::Ampere"),
        "GA10x boot path must record the Ampere session arch"
    );
    let s4 = ampere_rs()
        .find("fn ampere_s2_step4_plan_shell(")
        .expect("step-4 shell missing");
    let s4r = &ampere_rs()[s4..];
    let s4e = s4r.find("\n    }\n").expect("step-4 close missing");
    let s4n = normalized_code(&s4r[..s4e]);
    assert!(
        s4n.contains("plan_registration_backing("),
        "step-4 shell must validate via core planning"
    );
    assert!(
        s4n.contains("s2_slots"),
        "step-4 must consume the step-1 bound slot alloc (authoritative)"
    );
    assert!(
        !s4n.contains("request.alloc"),
        "step-4 must not validate the caller-carried alloc"
    );
    let s5 = ampere_rs()
        .find("fn ampere_s2_step5_register(")
        .expect("step-5 register missing");
    let s5r = &ampere_rs()[s5..];
    let s5e = s5r.find("\n    }\n").expect("step-5 close missing");
    let s5n = normalized_code(&s5r[..s5e]);
    assert!(
        s5n.contains("plan_registration_backing(&slot.alloc"),
        "step-5 must build backing from the step-1 bound slot alloc"
    );
    assert!(
        s5n.contains("registration_alloc_id(slot.dxgk_handle"),
        "step-5 must require the bound validated DXGK handle (UnboundDxgkHandle deny, no planner fallback)"
    );
    assert!(
        !s5n.contains("backing.alloc_id="),
        "step-5 must keep the presenter planner alloc_id on the backing (never overwrite with the DXGK handle)"
    );
    assert!(
        s5n.contains("vblank_chain::register_buffer(state,request.slot,dxgk_handle,backing"),
        "step-5 must register the presenter backing with its DXGK-handle identity binding"
    );
    assert!(
        s5n.contains("note_buffer_resident(state,request.slot,true)"),
        "step-5 must mark the registered buffer resident"
    );
    assert!(
        s5n.contains("unregister_buffer(state,request.slot)"),
        "step-5 resident failure must unregister (rollback)"
    );
    let bind_at = vblank_rs()
        .find("pub(crate) fn note_notifier_binding(")
        .expect("binding setter missing");
    let bind_r = &vblank_rs()[bind_at..];
    let bind_e = bind_r.find("\n}\n").expect("binding close missing");
    let bindn = normalized_code(&bind_r[..bind_e]);
    assert_eq!(
        bindn.matches("notifier_mapped_va=0").count(),
        2,
        "every binding branch must clear the mapped VA (F-A3 false-proof)"
    );
    let set_at = vblank_rs()
        .find("pub(crate) fn note_notifier_mapped(")
        .expect("mapped setter missing");
    let set_r = &vblank_rs()[set_at..];
    let set_e = set_r.find("\n}\n").expect("mapped setter close missing");
    let setn = normalized_code(&set_r[..set_e]);
    assert!(
        setn.contains("[0;NOTIFIER_DWORDS],false"),
        "VA clear must publish an invalid snapshot immediately (R1 timing)"
    );
    let samp_at = vblank_rs()
        .find("pub fn sample_notifier_snapshot(")
        .expect("sampler missing");
    let samp_r = &vblank_rs()[samp_at..];
    let samp_e = samp_r.find("\n}\n").expect("sampler close missing");
    let sampn = normalized_code(&samp_r[..samp_e]);
    assert!(
        !sampn.contains("MmMapIoSpaceEx"),
        "sampler must never map on demand in lock-held slices (F-A2/s11.4)"
    );
    assert!(
        sampn.contains("[0;NOTIFIER_DWORDS],false"),
        "unmapped sampler must publish an invalid snapshot, never stale-valid (R1)"
    );
    let paa_at = vblank_rs()
        .find("pub fn program_and_ack_head(")
        .expect("program_and_ack_head missing");
    let paa_r = &vblank_rs()[paa_at..];
    let paa_e = paa_r
        .find("\n}\n")
        .expect("program_and_ack_head close missing");
    let paan = normalized_code(&paa_r[..paa_e]);
    assert_eq!(
        paan.matches("consume_refusal_batch(").count(),
        2,
        "seat-refusal and ack-failure must both consume the refusal batch (F-A5)"
    );
    assert!(
        paan.contains("flip_refused.fetch_add"),
        "ack-failure path must count flip_refused (F-A5 diagnostics)"
    );
    let seat_at = DXGK_RS
        .find("0 if out.became_head")
        .expect("dxgk became_head seat missing");
    let seat_r = &DXGK_RS[seat_at..];
    let seat_w = &seat_r[..1600.min(seat_r.len())];
    let seatn = normalized_code(seat_w);
    let paa_dx = seatn
        .find("program_and_ack_head(")
        .expect("dxgk seat must call program_and_ack_head");
    let pub_dx = seatn
        .find("publish(")
        .expect("dxgk seat must publish after program_and_ack_head");
    assert!(
        paa_dx < pub_dx,
        "submit-seat refusal path must publish fresh proof after ack handling (F-A6)"
    );
    // Forbidden scan covers the WHOLE skeleton (executor + all
    // step bodies to EOF of the appended impl block), not just the
    // executor body — tokens hidden in step bodies must fail (P2).
    // register/resident are pinned positively in step 5 above
    // (unreachable while steps 2-3 deny); hardware-touching
    // calls stay forbidden skeleton-wide.
    let whole = &ampere_rs()[s..];
    for forbidden in [
        "note_registration_ready(",
        "note_notifier_binding(",
        "sample_notifier_snapshot(",
        "MmMapIoSpaceEx",
        "MmMapLockedPages",
        ".write32(",
        ".write64(",
        "ptr::write",
        "write_volatile",
        "read_volatile",
    ] {
        assert!(
            !whole.contains(forbidden),
            "skeleton must never reach {forbidden} (deny-stubbed steps 1-3, shell-only step 4)"
        );
    }
}
