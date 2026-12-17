//! Display wiring host pins and pure-model consumption tests.
//!
//! `[A]` static source pins over `kernel-wddm/src/**` + `[V]` host tests of
//! the pure core helpers the kernel calls. No VM, no GPU, no driver install.

const DXGK_RS: &str = include_str!("../../../kernel-wddm/src/dxgk.rs");
const DISPLAY_STATE_RS: &str = include_str!("../../../kernel-wddm/src/display_state.rs");
const DISPLAY_HOOKS_RS: &str = include_str!("../../../kernel-wddm/src/dxgk/display_hooks.rs");

/// Strip comments and string contents so source pins match code tokens only.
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

fn handler_body<'a>(src: &'a str, signature: &str) -> &'a str {
    let start = src.find(signature).expect("handler signature missing");
    let rest = &src[start..];
    let end = rest.find("\nunsafe extern").unwrap_or(rest.len());
    &rest[..end]
}

/// Normalized body keeps byte-string tag literals readable for tag pins.
fn body_with_tags(src: &str, signature: &str) -> String {
    let raw = handler_body(src, signature);
    // Keep b"..." tag literals, blank everything else via normalized_code on
    // the surrounding pieces.
    let mut out = String::new();
    let mut rest = raw;
    while let Some(idx) = rest.find("b\"") {
        out.push_str(&normalized_code(&rest[..idx]));
        let after = &rest[idx + 2..];
        let close = after.find('"').expect("unterminated tag literal");
        out.push_str(&format!("b\"{}\"", &after[..close]));
        rest = &after[close + 1..];
    }
    out.push_str(&normalized_code(rest));
    out
}

// ---------------------------------------------------------------------------
// WI-1: EDID retention + multi-block QueryDeviceDescriptor serving (C3)
// ---------------------------------------------------------------------------

#[test]
fn wi1_retention_is_three_block_fail_closed_and_bounds_checked() {
    // Retention shape: 384-byte / 3-block cap (OPEN-Q1 starting bound).
    let state_code = normalized_code(DISPLAY_STATE_RS);
    assert!(state_code.contains("RETAINED_EDID_BYTES:usize=384"));
    assert!(state_code.contains("MAX_RETAINED_EDID_BLOCKS:u8="));
    assert!(
        state_code.contains("copy_validated_edid(bytes,out)"),
        "retention must validate/copy through the core fail-closed helper"
    );
    let edid_code = normalized_code(include_str!("../src/gpu/display/edid.rs"));
    assert!(edid_code.contains("validated_blocks_for_extent(src)?"));
    assert!(edid_code.contains("Err(EdidError::TooManyBlocks"));
    assert!(
        edid_code.contains("dst.fill(0);"),
        "failed or partial copies must leave the destination zeroed"
    );
    // QDD serving: retained snapshot under state_lock, bounds-checked get,
    // synthetic fallback preserved only when retention has no source.
    let serve = normalized_code(handler_body(
        DISPLAY_HOOKS_RS,
        "fn serve_device_descriptor(",
    ));
    let copy_helper = normalized_code(handler_body(DISPLAY_HOOKS_RS, "fn copy_descriptor_slice("));
    assert!(
        serve.contains("lock_raise_to_dpc()"),
        "descriptor snapshot/copy must run under state_lock"
    );
    assert!(
        serve.contains("retained_descriptor_source()"),
        "QDD must serve from retained validated source"
    );
    assert!(
        copy_helper.contains(".get(off..end)"),
        "descriptor copies must be bounds-checked get(), never unchecked indexing"
    );
    assert!(
        !serve.contains("src[") && !copy_helper.contains("src["),
        "no unchecked source slice indexing in descriptor serving"
    );
    assert!(serve.contains("validate_edid_block(&ctx.display.edid_block0)"));
    assert!(serve.contains("ctx.display.read_edid(off,out)"));
    let qdd = normalized_code(handler_body(
        DXGK_RS,
        "fn dxgk_ddi_query_device_descriptor(",
    ));
    assert!(
        !qdd.contains("(*gsp).edid"),
        "QDD must not serve unretained GSP bytes directly"
    );
    assert!(qdd.contains("serve_device_descriptor("));
}

#[test]
fn wi1_c4_gsp_cache_widening_is_bounded_and_validated() {
    let gsp = normalized_code(include_str!("../../../kernel-wddm/src/gsp_session.rs"));
    assert!(
        gsp.contains("pubedid:[u8;crate::display_state::RETAINED_EDID_BYTES]"),
        "GSP EDID cache must widen to the retained 384-byte extent"
    );
    let ampere = normalized_code(include_str!(
        "../../../kernel-wddm/src/gsp_session/ampere.rs"
    ));
    assert!(
        ampere.contains("copy_validated_edid(src,&mutcandidate)"),
        "GSP reply copy must go through the validated copy helper"
    );
    assert!(
        !ampere.contains("copy_from_slice(&self.scratch[e..e+128])"),
        "legacy fixed 128-bit copy must be gone"
    );
    // Before/after single-block byte-equality golden (host-executable).
    use nv_win_core::gpu::display::edid::{copy_validated_edid, EdidError};
    use nv_win_core::gpu::display::DisplayEngine;
    let mut disp = DisplayEngine::new();
    disp.init_zeroed();
    let old: [u8; 128] = disp.edid_block0;
    let mut widened = [0xFFu8; 384];
    assert_eq!(copy_validated_edid(&old, &mut widened), Ok(1));
    assert_eq!(&widened[..128], &old[..]);
    assert!(widened[128..].iter().all(|&b| b == 0));
    // Over-cap/invalid input fails closed with a zeroed destination.
    let mut bad = old;
    bad[20] ^= 1;
    let mut dst = [0xAAu8; 384];
    assert_eq!(
        copy_validated_edid(&bad, &mut dst),
        Err(EdidError::BadChecksum { block: 0 })
    );
    assert!(dst.iter().all(|&b| b == 0));
}

#[test]
fn wi1_single_block_synthetic_serving_is_byte_identical_to_base() {
    use nv_win_core::gpu::display::child_model::{query_descriptor, ChildError};
    use nv_win_core::gpu::display::DisplayEngine;
    let mut disp = DisplayEngine::new();
    disp.init_zeroed();
    let src = disp.edid_block0;
    assert!(
        nv_win_core::gpu::display::dcb::validate_edid_block(&src),
        "fixture synthetic EDID must validate"
    );
    for &off in &[0usize, 1, 64, 127] {
        for &len in &[1usize, 16, 64, 128, 256] {
            let slice = query_descriptor(1, true, off, len).unwrap();
            let mut expected = vec![0u8; len];
            let n = (128 - off).min(len);
            expected[..n].copy_from_slice(&src[off..off + n]);
            let mut got = vec![0u8; len];
            got.fill(0);
            got[..slice.copy_len].copy_from_slice(&src[off..off + slice.copy_len]);
            assert_eq!(got, expected, "off={off} len={len}");
            // Base read_edid path yields the same bytes for the overlap.
            let mut legacy = vec![0u8; len];
            assert_eq!(disp.read_edid(off, &mut legacy), Ok(n));
            assert_eq!(&legacy[..n], &got[..n], "off={off} len={len}");
        }
    }
    assert_eq!(
        query_descriptor(1, true, 128, 128),
        Err(ChildError::DescriptorExhausted)
    );
}

// ---------------------------------------------------------------------------
// WI-3: HDR static facts store + hdr10_output_allowed (C6)
// ---------------------------------------------------------------------------

#[test]
fn wi3_hdr_store_is_whole_struct_deny_all_and_caps_neutral() {
    let state = normalized_code(DISPLAY_STATE_RS);
    assert!(
        state.contains("decode_edid_hdr_info_or_none(&src[..extent])"),
        "store must decode the validated retained snapshot via the fail-closed helper"
    );
    assert!(
        state.contains("self.sink_facts.hdr=hdr;"),
        "HDR facts must publish whole-struct (no partial assignment)"
    );
    assert!(
        state.contains("self.sink_facts=SinkFacts::NONE"),
        "reset must clear HDR facts to NONE"
    );
    assert!(
        normalized_code(include_str!("../src/gpu/display/hdr_static_model.rs")).contains(
            "pubfnhdr10_output_allowed(sink:&SinkHdrInfo,bits_per_color:BitsPerColor)->bool"
        ),
        "pure hdr10_output_allowed helper lives in hdr_static_model"
    );
    // Store slice leaves the WI-0 colorimetry refusal and caps untouched.
    let col = body_with_tags(DXGK_RS, "fn dxgk_ddi_set_target_adjusted_colorimetry(");
    assert!(col.contains("NtStatus::NOT_SUPPORTED.raw()"));
    assert!(!col.contains("NtStatus::SUCCESS"));
}

// ---------------------------------------------------------------------------
// WI-4: VRR range facts store (C7)
// ---------------------------------------------------------------------------

#[test]
fn wi4_vrr_store_is_sink_gated_and_anti_stale() {
    let state = normalized_code(DISPLAY_STATE_RS);
    assert!(
        state.contains("parse_vrr_range_or_none(&src[..extent])"),
        "store must use the fail-closed parser mapping"
    );
    assert!(
        state.contains("self.sink_facts.vrr=vrr;"),
        "VRR facts publish whole Option"
    );
    assert!(state.contains("vrr:None"));
    // No VRR enablement/caps claim leaks into the kernel: fields stay
    // diagnostic only and caps are not touched by this WI.
    assert!(!normalized_code(DXGK_RS).contains("vrr_gsync::configure"));
    let vrr = normalized_code(include_str!("../src/gpu/display/vrr_range_model.rs"));
    assert!(vrr.contains("pubfnparse_vrr_range_or_none(edid:&[u8])->Option<DeclaredVrrRange>"));
    // Clamp semantics are already tested in the landed parser/model suite;
    // kernel flip seat stays unwired pre-G5 (no invented seat).
    assert!(!normalized_code(DXGK_RS).contains("validate_flip_duration_100ns"));
    assert!(
        !normalized_code(include_str!("../../../kernel-wddm/src/dxgk/kmdod/vidpn.rs"))
            .contains("validate_flip_duration_100ns")
    );
}

// ---------------------------------------------------------------------------
// WI-9: CommitVidPn store composition (C13)
// ---------------------------------------------------------------------------

#[test]
fn wi9_commit_store_composition_clears_plans_and_orders_pins() {
    use nv_win_core::gpu::display::scaler_model::{ScaleMode, Size};
    use nv_win_core::gpu::display::vidpn_model::{plan_commit_viewport, Scaling};
    let source = Size {
        width: 1280,
        height: 720,
    };
    let native = Size {
        width: 1920,
        height: 1080,
    };
    // Powered-off path never plans (None).
    assert_eq!(
        plan_commit_viewport(source, Some(native), true, Scaling::Uninitialized),
        None
    );
    // No target native -> None (never a stale plan).
    assert_eq!(
        plan_commit_viewport(source, None, false, Scaling::Uninitialized),
        None
    );
    // Valid plan: AspectFit fallback (Scaling::Uninitialized), factor None.
    let a = plan_commit_viewport(source, Some(native), false, Scaling::Uninitialized)
        .expect("viewport plan");
    assert_eq!(a.mode, ScaleMode::AspectFit);
    assert_eq!(a.integer_factor, None);
    assert!(a.viewport.fits_within(native));
    // Mode change A -> B recomputes from B native; never retains A's viewport.
    let native_b = Size {
        width: 2560,
        height: 1440,
    };
    let b = plan_commit_viewport(source, Some(native_b), false, Scaling::Uninitialized)
        .expect("viewport plan B");
    assert_ne!(a.viewport.width, b.viewport.width);
    assert!(b.viewport.fits_within(native_b));
    // Invalid source fails closed to None (no garbage viewport).
    assert_eq!(
        plan_commit_viewport(
            Size {
                width: 0,
                height: 0
            },
            Some(native),
            false,
            Scaling::Uninitialized
        ),
        None
    );

    // Seat source order: consult -> flush -> clear/plan + gamma clear -> arm.
    // Existing F-A7 pins (gate5_review) also enforce consult/flush/arm order.
    let commit = normalized_code(handler_body(DXGK_RS, "fn dxgk_ddi_commit_vid_pn("));
    let consult_at = commit
        .find("consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout)")
        .unwrap();
    let flush_at = commit.find("flush_for_mode_change(").unwrap();
    let store_at = commit.find("note_commit_stores(").unwrap();
    let gate_at = commit.find("ifgate_allows").unwrap();
    let arm_at = commit.find("arm_head(&mutctx.vblank_chain,0)").unwrap();
    assert!(
        consult_at < flush_at && flush_at < store_at && store_at < gate_at && gate_at < arm_at,
        "order must be consult({consult_at}) -> flush({flush_at}) -> stores({store_at}) -> gate({gate_at}) -> arm({arm_at})"
    );
    assert!(
        !commit.contains("generate_"),
        "no FP/LUT generation inside commit hold"
    );
    assert!(!commit.contains("plan_gamma_store("));
    assert!(!commit.contains("note_flip("));
    let hooks = normalized_code(DISPLAY_HOOKS_RS);
    assert!(hooks.contains("note_commit_stores("));
    assert!(hooks.contains("commit_stores_for_mode(source_width,source_height,powered_off)"));
    let state = normalized_code(DISPLAY_STATE_RS);
    let stores = normalized_code(handler_body(
        include_str!("../../../kernel-wddm/src/display_state.rs"),
        "fn commit_stores_for_mode(",
    ));
    assert!(stores.contains("self.viewport_plan=None;"));
    assert!(stores.contains("self.gamma_plan=None;"));
    assert!(
        stores.contains("plan_commit_viewport(source,target,powered_off,Scaling::Uninitialized)")
    );
    assert!(
        state.contains("pubfnplan_commit_viewport")
            || state.contains("plan_commit_viewport(source,")
    );
}

// ---------------------------------------------------------------------------
// WI-8: gamma/CSC store generation pipeline (C12)
// ---------------------------------------------------------------------------

#[test]
fn wi8_gamma_store_pipeline_and_fp_ruling_pins() {
    use nv_win_core::gpu::display::color_cursor_model::{CscBpc, SinkHdrSupport};
    use nv_win_core::gpu::display::gamma_csc_model::{
        generate_csc_preset, generate_identity_lut_plan, generate_range_lut_plan,
        generate_srgb_to_pq_lut_plan, validate_gamma_lut, CscPreset, GammaError, RangeMapping,
        PQ_MAX_NITS,
    };
    // Core pipeline: integer identity/range + sink-gated PQ plan helpers all
    // pass validate_lut and enforce the landed bounds.
    let mut buf = [0u16; 1024 * 3];
    assert_eq!(generate_identity_lut_plan(&mut buf, 256, 3), Ok(256));
    assert_eq!(validate_gamma_lut(&buf[..256 * 3], 3), Ok(256));
    assert_eq!(
        generate_range_lut_plan(&mut buf, 256, 3, RangeMapping::LimitedToFull, CscBpc::Bpc10),
        Ok(256)
    );
    assert_eq!(validate_gamma_lut(&buf[..256 * 3], 3), Ok(256));
    let no_hdr = SinkHdrSupport { hdr_static: false };
    let hdr = SinkHdrSupport { hdr_static: true };
    assert_eq!(
        generate_srgb_to_pq_lut_plan(&mut buf, 64, 3, 100, no_hdr),
        Err(GammaError::UnsupportedBySink)
    );
    assert_eq!(
        generate_srgb_to_pq_lut_plan(&mut buf, 64, 3, PQ_MAX_NITS + 1, hdr),
        Err(GammaError::InvalidWhiteNits)
    );
    assert_eq!(
        generate_srgb_to_pq_lut_plan(&mut buf, 64, 3, 203, hdr),
        Ok(64)
    );
    assert_eq!(validate_gamma_lut(&buf[..64 * 3], 3), Ok(64));
    assert!(generate_csc_preset(CscPreset::Bt709Limited).is_ok());

    // Kernel store source pins: GammaPlan shape, fixed buffer no stack
    // locals, preset-only CSC, validate gate via plan helpers, PQ refused in
    // KMD (OPEN-Q7 ruling: no f32 in kernel path), clear transitions.
    let state = normalized_code(DISPLAY_STATE_RS);
    assert!(state.contains("pubstructGammaPlan"));
    assert!(state.contains("pub lut:[u16;1024*3]") || state.contains("publut:[u16;1024*3]"));
    assert!(state.contains("pubgamma_plan:Option<GammaPlan>"));
    assert!(state.contains("generate_identity_lut_plan(out,entries,channels)"));
    assert!(state.contains("generate_range_lut_plan(out,entries,channels,mapping,bpc)"));
    assert!(state.contains("PqRefusedOpenQ7"));
    assert!(
        !state.contains("generate_srgb_to_pq_lut("),
        "kernel must not call the f32 PQ generator (OPEN-Q7 fail-closed)"
    );
    assert!(!state.contains("generate_srgb_to_pq_lut_plan("));
    assert!(state.contains("generate_csc_preset(preset)"));
    assert!(!state.contains("CscMatrix{") || !state.contains("csc:Some(CscMatrix"));
    assert!(state.contains("self.gamma_plan=None;"));
    // WI-0 refusal at the DDI seat remains unchanged in the Store slice.
    let gamma_ddi = body_with_tags(DXGK_RS, "fn dxgk_ddi_set_target_gamma(");
    assert!(gamma_ddi.contains("NtStatus::NOT_SUPPORTED.raw()"));
    assert!(!gamma_ddi.contains("NtStatus::SUCCESS"));
}

// ---------------------------------------------------------------------------
// WI-7: hotplug FSM wiring and AlwaysConnected regressions (C11)
// ---------------------------------------------------------------------------

#[test]
fn wi7_hotplug_fsm_store_and_seat_regressions() {
    use nv_win_core::gpu::display::child_model::{
        answer_status, display_detect_verdict, ConnectAnswer, DisplayDetectVerdict, EdidStamp,
        HotplugError, HotplugFsm, HotplugState, HpdAwareness, HpdSignal,
        DISPLAYDETECTCONTROL_POLLALL, HPD_DEFAULT_DEBOUNCE_TICKS,
    };
    // AlwaysConnected byte-identical answers: stable connected, generation 0,
    // observe LevelLow/High/ShortPulse is a no-op (no edge, no disconnect).
    let mut fsm =
        HotplugFsm::new(HpdAwareness::AlwaysConnected, HPD_DEFAULT_DEBOUNCE_TICKS).unwrap();
    for sig in [
        HpdSignal::LevelLow,
        HpdSignal::LevelHigh,
        HpdSignal::ShortPulse,
    ] {
        let o = fsm.observe(sig, 1).unwrap();
        assert_eq!(o.state, HotplugState::Connected);
        assert_eq!(o.transition, None);
        assert_eq!(o.edid_generation, 0);
    }
    let ci = fsm.connector_input(0, None).unwrap();
    assert!(ci.polled && ci.present);
    assert_eq!(
        answer_status(ci.polled, ci.present),
        ConnectAnswer::Connected
    );
    assert_eq!(
        fsm.accept_edid(EdidStamp::empty(0)),
        Ok(EdidStamp::empty(0))
    );
    // Poll verdict accepts for AlwaysConnected (liverun1 correction kept).
    assert_eq!(
        display_detect_verdict(
            DISPLAYDETECTCONTROL_POLLALL << 24,
            HpdAwareness::AlwaysConnected
        ),
        DisplayDetectVerdict::Accept
    );

    // Interruptible FSM: debounce, connect edge, stale generation rejection,
    // short-pulse refetch, disconnect edge, reconnect generation bump.
    let mut fsm = HotplugFsm::new(HpdAwareness::Interruptible, HPD_DEFAULT_DEBOUNCE_TICKS).unwrap();
    let o = fsm.observe(HpdSignal::LevelHigh, 0).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingConnect);
    assert_eq!(o.transition, None);
    let o = fsm.observe(HpdSignal::LevelHigh, 100).unwrap();
    assert_eq!(o.transition, Some(true));
    assert_eq!(o.edid_generation, 1);
    assert_eq!(
        fsm.observe(HpdSignal::LevelHigh, 101).unwrap().transition,
        None
    );
    // Stale stamp from generation 0 rejected; fresh generation 1 accepted.
    assert_eq!(
        fsm.accept_edid(EdidStamp::empty(0)),
        Err(HotplugError::StaleEdidGeneration)
    );
    let stamp1 = EdidStamp {
        generation: 1,
        blocks: 2,
        tag: 0x55,
    };
    assert_eq!(fsm.accept_edid(stamp1), Ok(stamp1));
    assert_eq!(
        fsm.connector_input(
            0,
            Some(EdidStamp {
                generation: 0,
                blocks: 1,
                tag: 0,
            })
        ),
        Err(HotplugError::StaleEdidGeneration)
    );
    let o = fsm.observe(HpdSignal::ShortPulse, 102).unwrap();
    assert_eq!(o.edid_generation, 2);
    assert!(o.refetch_edid);
    let o = fsm.observe(HpdSignal::LevelLow, 200).unwrap();
    assert_eq!(o.state, HotplugState::DebouncingDisconnect);
    assert_eq!(o.transition, None);
    let o = fsm.observe(HpdSignal::LevelLow, 300).unwrap();
    assert_eq!(o.transition, Some(false));
    assert_eq!(o.state, HotplugState::Disconnected);
    assert_eq!(o.edid_generation, 3);
    assert!(
        !fsm.connector_input(
            0,
            Some(EdidStamp {
                generation: 3,
                blocks: 0,
                tag: 0,
            })
        )
        .unwrap()
        .present
    );
    // Reconnect bumps generation again; old gen-1 stamp stays rejected.
    assert_eq!(
        fsm.observe(HpdSignal::LevelHigh, 400).unwrap().state,
        HotplugState::DebouncingConnect
    );
    let o = fsm.observe(HpdSignal::LevelHigh, 500).unwrap();
    assert_eq!(o.transition, Some(true));
    assert_eq!(o.edid_generation, 4);
    assert_eq!(
        fsm.accept_edid(stamp1),
        Err(HotplugError::StaleEdidGeneration)
    );
    // Timestamp regression fails closed without state mutation.
    assert_eq!(
        fsm.observe(HpdSignal::LevelHigh, 100),
        Err(HotplugError::TimeWentBackwards)
    );
    assert_eq!(fsm.edid_generation(), 4);

    // Seat/store source pins: AlwaysConnected constructor, FSM only reached
    // through DisplayState methods, generation gate on QDD source, clear on
    // stable disconnect, no caps writes.
    let state = normalized_code(DISPLAY_STATE_RS);
    assert!(state.contains("pubhotplug:HotplugFsm"));
    assert!(
        state.contains("HotplugFsm::new(HpdAwareness::AlwaysConnected,HPD_DEFAULT_DEBOUNCE_TICKS)")
    );
    assert!(state.contains("observe_hotplug("));
    assert!(state.contains("child_connected_for_query("));
    assert!(state.contains("validate_edid_stamp(self.hotplug.edid_generation(),stamp)"));
    assert!(state.contains("accept_edid(stamp)"));
    assert!(state.contains("ifoutcome.transition==Some(false)"));
    assert!(state.contains("self.edid_retained=EdidRetention::EMPTY;"));
    assert!(state.contains("self.sink_facts=SinkFacts::NONE;"));
    assert!(state.contains("self.viewport_plan=None;"));
    let dx = normalized_code(DXGK_RS);
    assert!(dx.contains("child_connected_for_query()"));
    assert!(normalized_code(DISPLAY_HOOKS_RS).contains("observe_hotplug("));
    assert!(dx.contains("observe_always_connected_poll("));
    assert!(dx.contains("display_detect_verdict(word,awareness)"));
    assert!(!dx.contains(".display_state.hotplug"));
    let vidpn = normalized_code(include_str!("../../../kernel-wddm/src/dxgk/kmdod/vidpn.rs"));
    assert!(!vidpn.contains(".display_state.hotplug"));
    // QueryChildRelations output stays the single AlwaysConnected child.
    let rel = normalized_code(handler_body(DXGK_RS, "fn dxgk_ddi_query_child_relations("));
    assert!(rel.contains("buf[0x10..0x14].copy_from_slice(&1u32.to_le_bytes())"));
    assert!(rel.contains("child_model::child_uid(0)"));
}

// ---------------------------------------------------------------------------
// WI-6: scaler viewport model wiring (C10)
// ---------------------------------------------------------------------------

#[test]
fn wi6_viewport_store_mapping_and_integer_fallback() {
    use nv_win_core::gpu::display::scaler_model::{ScaleError, ScaleMode, Size};
    use nv_win_core::gpu::display::vidpn_model::{plan_scaling_viewport, Scaling};
    let src = Size {
        width: 1280,
        height: 720,
    };
    let dst = Size {
        width: 1920,
        height: 1080,
    };
    // Stretched fills target.
    let st = plan_scaling_viewport(Scaling::Stretched, src, dst).unwrap();
    assert_eq!(st.mode, ScaleMode::Stretched);
    assert_eq!(
        (
            st.viewport.x,
            st.viewport.y,
            st.viewport.width,
            st.viewport.height
        ),
        (0, 0, 1920, 1080)
    );
    assert_eq!(st.integer_factor, None);
    // Centered offsets symmetric and 1:1.
    let small = Size {
        width: 640,
        height: 480,
    };
    let c = plan_scaling_viewport(Scaling::Centered, small, dst).unwrap();
    assert_eq!(c.mode, ScaleMode::Centered);
    assert_eq!((c.viewport.width, c.viewport.height), (640, 480));
    assert_eq!(c.viewport.x, (1920 - 640) / 2);
    assert_eq!(c.viewport.y, (1080 - 480) / 2);
    assert!(c.viewport.fits_within(dst));
    // Centered source larger than target fails closed.
    assert_eq!(
        plan_scaling_viewport(Scaling::Centered, dst, src),
        Err(ScaleError::SourceExceedsTarget)
    );
    // Identity only at equal size (centered 1:1); mismatch refuses.
    let id = plan_scaling_viewport(Scaling::Identity, dst, dst).unwrap();
    assert_eq!(id.mode, ScaleMode::Centered);
    assert_eq!(id.integer_factor, None);
    assert_eq!(
        plan_scaling_viewport(Scaling::Identity, src, dst),
        Err(ScaleError::SourceExceedsTarget)
    );
    // Integer/uninitialized requests (numerics UNVERIFIED) fall back to
    // AspectFit with integer_factor None; never claim integer scaling.
    let af = plan_scaling_viewport(Scaling::Uninitialized, src, dst).unwrap();
    assert_eq!(af.mode, ScaleMode::AspectFit);
    assert_eq!(af.integer_factor, None);
    assert!(af.viewport.fits_within(dst));
    assert!(af.viewport.width <= dst.width && af.viewport.height <= dst.height);
    // Invalid sizes propagate ScaleError.
    let zero = Size {
        width: 0,
        height: 0,
    };
    assert_eq!(
        plan_scaling_viewport(Scaling::Stretched, src, zero),
        Err(ScaleError::InvalidTarget)
    );

    // Store + source pins: field exists, plan cleared on start/gen bump,
    // planner call is pure integer math, no scaler tap/register constants.
    let state = normalized_code(DISPLAY_STATE_RS);
    assert!(state.contains("pubviewport_plan:Option<ViewportPlan>"));
    assert!(state.contains("plan_scaling_viewport(scaling,source,target)"));
    assert!(state.contains("self.viewport_plan=None;"));
    let scaler = normalized_code(include_str!("../src/gpu/display/scaler_model.rs"));
    assert!(scaler.contains("ScaleMode::Integer=>"));
    // Existing scaler model math untouched; no new tap/MMIO constants in KMD.
    assert!(!state.contains("MMIO"));
    assert!(!state.contains("0x11") && !state.contains("0x44"));
}

// ---------------------------------------------------------------------------
// WI-2: RecommendMonitorModes base list + empty custom store (C9)
// ---------------------------------------------------------------------------

fn fix_edid_checksum(block: &mut [u8; 128]) {
    let mut sum: u32 = 0;
    for &b in block.iter().take(127) {
        sum = sum.wrapping_add(u32::from(b));
    }
    block[127] = 0u8.wrapping_sub((sum & 0xff) as u8);
}

/// Build a minimal 1-block EDID with one preferred DTD at byte 54.
#[allow(clippy::too_many_arguments)]
fn edid_with_one_dtd(
    pclk_khz: u32,
    w: u32,
    h: u32,
    hblank: u32,
    hso: u32,
    hsw: u32,
    vblank: u32,
    vso: u32,
    vsw: u32,
) -> [u8; 128] {
    let mut b = [0u8; 128];
    b[0..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
    b[18] = 1;
    b[19] = 4;
    b[20] = 0xa5;
    b[24] = 0x06;
    let raw = (pclk_khz / 10) as u16;
    b[54..56].copy_from_slice(&raw.to_le_bytes());
    b[56] = (w & 0xff) as u8;
    b[57] = (hblank & 0xff) as u8;
    b[58] = ((((w >> 8) & 0xf) << 4) | ((hblank >> 8) & 0xf)) as u8;
    b[59] = (h & 0xff) as u8;
    b[60] = (vblank & 0xff) as u8;
    b[61] = ((((h >> 8) & 0xf) << 4) | ((vblank >> 8) & 0xf)) as u8;
    b[62] = (hso & 0xff) as u8;
    b[63] = (hsw & 0xff) as u8;
    b[64] = (((vso & 0xf) << 4) | (vsw & 0xf)) as u8;
    b[65] = ((((hso >> 8) & 0x3) << 6)
        | (((hsw >> 8) & 0x3) << 4)
        | (((vso >> 4) & 0x3) << 2)
        | ((vsw >> 4) & 0x3)) as u8;
    b[71] = 0x06;
    fix_edid_checksum(&mut b);
    b
}

#[test]
fn wi2_recommend_base_list_matrix_feasible_and_custom_store_seat() {
    use nv_win_core::gpu::display::custom_timing_model::{
        add_custom_timing, validate_custom_timing, CustomLink, CustomTiming, CustomTimingError,
        CustomTimingMerge,
    };
    use nv_win_core::gpu::display::dp_link_model::LinkRate;
    use nv_win_core::gpu::display::mode_list::{ModeList, ModeSource, MAX_MODES};
    use nv_win_core::gpu::display::modeset_matrix_model::{
        collect_edid_supplemental_modes, SupplementalMode, MAX_SUPPLEMENTAL_MODES,
    };
    // Base list path: a 4K60 DTD feasible on HBR2x4 is offered.
    let edid = edid_with_one_dtd(594_000, 3840, 2160, 560, 176, 88, 90, 8, 10);
    let mut out = [SupplementalMode::EMPTY; MAX_SUPPLEMENTAL_MODES];
    let n = collect_edid_supplemental_modes(&edid, 24, &mut out).unwrap();
    assert_eq!(n, 1);
    assert_eq!(out[0].width, 3840);
    assert_eq!(out[0].height, 2160);
    assert_eq!(out[0].h_total, 4400);
    assert_eq!(out[0].v_total, 2250);
    assert!(out[0].preferred);

    // A DTD whose uncompressed bandwidth exceeds even HBR3x4 (max DTD pclk
    // at 48 bpp: 31456 > 25920 Mbps) is not offered: the base matrix column
    // gates it and the advisory DSC column never offers by itself.
    let d8k = edid_with_one_dtd(655_350, 10240, 4320, 1600, 400, 200, 400, 40, 40);
    let mut out8 = [SupplementalMode::EMPTY; MAX_SUPPLEMENTAL_MODES];
    assert_eq!(
        collect_edid_supplemental_modes(&d8k, 48, &mut out8).unwrap(),
        0
    );

    // 1080p60 DTD offered; custom validated timing merge semantics.
    let d1080 = edid_with_one_dtd(148_500, 1920, 1080, 280, 88, 44, 45, 4, 5);
    let mut out1 = [SupplementalMode::EMPTY; MAX_SUPPLEMENTAL_MODES];
    assert_eq!(
        collect_edid_supplemental_modes(&d1080, 24, &mut out1).unwrap(),
        1
    );
    assert_eq!((out1[0].width, out1[0].height), (1920, 1080));
    assert_eq!((out1[0].h_total, out1[0].v_total), (2200, 1125));
    assert_eq!(out1[0].refresh_hz, 60);

    let timing = CustomTiming {
        pixel_clock_khz: 148_500,
        hactive: 1920,
        hblank: 280,
        hsync_offset: 88,
        hsync_width: 44,
        hsync_positive: true,
        vactive: 1080,
        vblank: 45,
        vsync_offset: 4,
        vsync_width: 5,
        vsync_positive: true,
        interlaced: false,
    };
    let link = CustomLink {
        rate: LinkRate::Hbr2,
        lanes: 1,
        bpp: 24,
    };
    // Landed model is the oracle; kernel entry calls these exact functions.
    let validated = validate_custom_timing(&timing, &link).unwrap();
    assert_eq!(validated.mode.source, ModeSource::Custom);
    assert_eq!(validated.geometry.htotal, 2200);
    assert_eq!(validated.geometry.vtotal, 1125);
    let mut list = ModeList::new();
    assert_eq!(
        add_custom_timing(&mut list, &timing, &link, true),
        Ok(CustomTimingMerge::Added)
    );
    assert_eq!(
        add_custom_timing(&mut list, &timing, &link, false),
        Ok(CustomTimingMerge::Deduplicated)
    );
    assert_eq!(list.len(), 1);
    // Error variants: interlaced, zero active, zero clock, lane, bpp, link.
    assert_eq!(
        validate_custom_timing(
            &CustomTiming {
                interlaced: true,
                ..timing
            },
            &link
        ),
        Err(CustomTimingError::Interlaced)
    );
    assert_eq!(
        validate_custom_timing(
            &CustomTiming {
                hactive: 0,
                ..timing
            },
            &link
        ),
        Err(CustomTimingError::ZeroActiveArea)
    );
    assert_eq!(
        validate_custom_timing(
            &CustomTiming {
                pixel_clock_khz: 0,
                ..timing
            },
            &link
        ),
        Err(CustomTimingError::ZeroPixelClock)
    );
    assert_eq!(
        validate_custom_timing(&timing, &CustomLink { lanes: 3, ..link }),
        Err(CustomTimingError::InvalidLaneCount)
    );
    assert_eq!(
        validate_custom_timing(&timing, &CustomLink { bpp: 16, ..link }),
        Err(CustomTimingError::InvalidPixelFormat)
    );
    assert!(matches!(
        validate_custom_timing(
            &CustomTiming {
                pixel_clock_khz: 200_000,
                ..timing
            },
            &link
        ),
        Err(CustomTimingError::LinkBandwidthExceeded { .. })
    ));
    assert_eq!(
        validate_custom_timing(
            &CustomTiming {
                pixel_clock_khz: 3_000_000,
                ..timing
            },
            &link
        ),
        Err(CustomTimingError::RefreshAboveCeiling)
    );
    // Full custom list refuses with ModeListFull (64 cap).
    let mut full = ModeList::new();
    while full.len() < MAX_MODES {
        assert!(full.push(nv_win_core::gpu::display::mode_list::Mode {
            width: 640 + full.len() as u32,
            height: 480,
            refresh_hz: 60,
            pixel_clock_khz: 25_175,
            hsync_positive: true,
            vsync_positive: true,
            interlaced: false,
            preferred: false,
            source: ModeSource::Custom,
        }));
    }
    assert_eq!(
        add_custom_timing(&mut full, &timing, &link, false),
        Err(CustomTimingError::ModeListFull)
    );

    // Seat source pins: recommendation uses retained EDID, matrix base
    // feasibility (never DSC-only), custom validation entry, and callbacks
    // outside the state_lock; synthetic fallback preserved byte-for-byte.
    let vidpn = normalized_code(include_str!("../../../kernel-wddm/src/dxgk/kmdod/vidpn.rs"));
    let state = normalized_code(DISPLAY_STATE_RS);
    assert!(vidpn.contains("retained_descriptor_source()"));
    assert!(vidpn.contains("collect_edid_supplemental_modes(&edid_snapshot[..extent],24,out)"));
    assert!(vidpn.contains("recommend_synthetic_mode(h_set,create,add)"));
    assert!(vidpn.contains("add_supplemental_modes(h_set,create,add,&out[..len])"));
    assert!(!vidpn.contains("feasibility_matrix_with_dsc"));
    assert!(!vidpn.contains("DscVerdict"));
    assert!(!vidpn.contains("gsp_edid_preferred_mode"));
    // Synthetic fallback still writes the original fixed signal + preferred.
    let vidpn_raw = include_str!("../../../kernel-wddm/src/dxgk/kmdod/vidpn.rs");
    let synth = normalized_code(handler_body(vidpn_raw, "fn recommend_synthetic_mode("));
    assert!(synth.contains("fill_signal(m.add(8))"));
    assert!(synth.contains("w32(m,0,0)"));
    assert!(synth.contains("w32(m,0x58,1)"));
    // Custom ingestion calls the landed validator/merge entry points.
    assert!(state.contains("add_custom_timing(&mutself.custom_modes,timing,link,preferred)"));
    assert!(state.contains("validate_custom_timing(timing,link)"));
    // dxgk wrapper delegates directly (no old zero-supplement early return).
    let wrapper = normalized_code(handler_body(
        DXGK_RS,
        "fn dxgk_ddi_recommend_monitor_modes(",
    ));
    assert!(wrapper.contains("kmdod::vidpn::recommend_monitor_modes(miniport_device_context,args)"));
    assert!(!wrapper.contains("gsp_edid_preferred_mode"));
}

// ---------------------------------------------------------------------------
// WI-5: DSC advisory matrix column + caps latch (C8)
// ---------------------------------------------------------------------------

#[test]
fn wi5_dsc_column_is_advisory_and_caps_latch_defaults_fail_closed() {
    let state = normalized_code(DISPLAY_STATE_RS);
    assert!(
        state.contains("pubdsc_caps_invalid_or_absent:bool"),
        "SinkFacts must carry the WI-5 fail-closed DSC caps latch"
    );
    assert!(
        state.contains("dsc_caps_invalid_or_absent:true"),
        "absent/zero DSC caps latch must default to true (fail-closed)"
    );
    let matrix = normalized_code(include_str!("../src/gpu/display/modeset_matrix_model.rs"));
    assert!(
        matrix.contains("dsc_verdict_for_mode("),
        "matrix must compute the DSC column via plan_dsc"
    );
    assert!(
        matrix.contains("UNSUPPORTED_DSC_CAPS"),
        "default matrix column uses unsupported caps (zero feasibility change)"
    );
    // Capability remains untouched by C8: no HDR/VRR/DSC/MPO caps writes.
    let rmapi = include_str!("../src/rmapi/mod.rs");
    assert!(
        !rmapi.contains("DSCSupported") && !rmapi.contains("dsc_supported"),
        "no DSC caps bit may be advertised pre-G5"
    );
}

// ---------------------------------------------------------------------------
// WI-0: gamma / colorimetry honesty refusals (C1)
// ---------------------------------------------------------------------------

#[test]
fn wi0_gamma_and_colorimetry_refuse_honestly() {
    let gamma_code = body_with_tags(DXGK_RS, "fn dxgk_ddi_set_target_gamma(");
    assert!(
        gamma_code.contains("b\"KdNoGam\""),
        "gamma refusal counter missing"
    );
    assert!(
        gamma_code.contains("adapter.is_null()||args.is_null()"),
        "gamma null guard missing: {gamma_code}"
    );
    assert!(
        gamma_code.contains("NtStatus::INVALID_PARAMETER.raw()"),
        "gamma null guard must return INVALID_PARAMETER"
    );
    assert!(
        gamma_code.contains("NtStatus::NOT_SUPPORTED.raw()"),
        "gamma well-formed call must return NOT_SUPPORTED"
    );
    assert!(
        !gamma_code.contains("NtStatus::SUCCESS"),
        "gamma seat must contain no SUCCESS return (mutation to SUCCESS must go RED)"
    );
    let null_at = gamma_code.find("INVALID_PARAMETER").unwrap();
    let record_at = gamma_code.find("KdNoGam").unwrap();
    let not_sup_at = gamma_code.find("NOT_SUPPORTED").unwrap();
    assert!(
        null_at < record_at && record_at < not_sup_at,
        "gamma order must be null-guard -> counter -> NOT_SUPPORTED"
    );

    let col_code = body_with_tags(DXGK_RS, "fn dxgk_ddi_set_target_adjusted_colorimetry(");
    assert!(
        col_code.contains("b\"KdNoCol\""),
        "colorimetry refusal counter missing"
    );
    assert!(
        col_code.contains("adapter.is_null()||adjusted_colorimetry.is_null()"),
        "colorimetry null guard missing: {col_code}"
    );
    assert!(
        col_code.contains("NtStatus::INVALID_PARAMETER.raw()"),
        "colorimetry null guard must return INVALID_PARAMETER"
    );
    assert!(
        col_code.contains("NtStatus::NOT_SUPPORTED.raw()"),
        "colorimetry well-formed call must return NOT_SUPPORTED"
    );
    assert!(
        !col_code.contains("NtStatus::SUCCESS"),
        "colorimetry seat must contain no SUCCESS return (mutation to SUCCESS must go RED)"
    );
    let null_at = col_code.find("INVALID_PARAMETER").unwrap();
    let record_at = col_code.find("KdNoCol").unwrap();
    let not_sup_at = col_code.find("NOT_SUPPORTED").unwrap();
    assert!(
        null_at < record_at && record_at < not_sup_at,
        "colorimetry order must be null-guard -> counter -> NOT_SUPPORTED"
    );

    // Neighbor seats explicitly out of WI-0 scope remain untouched bodies.
    let analog = normalized_code(handler_body(
        DXGK_RS,
        "fn dxgk_ddi_set_target_analog_copy_protection(",
    ));
    assert!(
        analog.contains("NtStatus::SUCCESS.raw()"),
        "analog copy protection seat is excluded from WI-0 (CONTENT OPEN-1/2)"
    );
    let content_type = normalized_code(handler_body(
        DXGK_RS,
        "fn dxgk_ddi_set_target_content_type(",
    ));
    assert!(
        content_type.contains("NtStatus::SUCCESS.raw()"),
        "SetTargetContentType is deliberately unchanged by WI-0"
    );
}
