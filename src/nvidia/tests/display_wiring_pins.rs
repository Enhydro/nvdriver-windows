//! Display wiring host pins and pure-model consumption tests.
//!
//! `[A]` static source pins over `kernel-wddm/src/**` + `[V]` host tests of
//! the pure core helpers the kernel calls. No VM, no GPU, no driver install.

const DXGK_RS: &str = include_str!("../../../kernel-wddm/src/dxgk.rs");
const DISPLAY_STATE_RS: &str = include_str!("../../../kernel-wddm/src/display_state.rs");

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
    let serve = normalized_code(handler_body(DXGK_RS, "fn serve_device_descriptor("));
    let copy_helper = normalized_code(handler_body(DXGK_RS, "fn copy_descriptor_slice("));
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
        state.contains("sink_facts:SinkFacts::NONE"),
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
