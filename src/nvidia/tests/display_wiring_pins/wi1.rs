//! WI-1 EDID retention, QDD multi-block serving and GSP cache widening pins (C2-C4).
//! `[A]`/`[V]` offline host pins only.

use super::common::*;

#[test]
fn wi1_retention_is_three_block_fail_closed() {
    // Retention shape: 384-byte / 3-block cap (OPEN-Q1 starting bound).
    let state_code = normalized_code(display_state_rs());
    assert!(state_code.contains("RETAINED_EDID_BYTES:usize=384"));
    assert!(state_code.contains("MAX_RETAINED_EDID_BLOCKS:u8="));
    assert!(
        state_code.contains("copy_validated_edid(bytes,out)"),
        "retention must validate/copy through the core fail-closed helper"
    );
    let edid_code = normalized_code(crate::source_pins::source(
        "src/nvidia/src/gpu/display/edid.rs",
    ));
    assert!(edid_code.contains("validated_blocks_for_extent(src)?"));
    assert!(edid_code.contains("Err(EdidError::TooManyBlocks"));
    assert!(
        edid_code.contains("dst.fill(0);"),
        "failed or partial copies must leave the destination zeroed"
    );
}

#[test]
fn wi1_qdd_serves_retained_edid_bounds_checked() {
    // QDD serving: retained snapshot under state_lock, bounds-checked get,
    // synthetic fallback preserved only when retention has no source.
    let serve = normalized_code(handler_body(
        display_hooks_rs(),
        "fn serve_device_descriptor(",
    ));
    let copy_helper = normalized_code(handler_body(
        display_hooks_rs(),
        "fn copy_descriptor_slice(",
    ));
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
        dxgk_rs(),
        "fn dxgk_ddi_query_device_descriptor(",
    ));
    assert!(
        !qdd.contains("(*gsp).edid"),
        "QDD must not serve unretained GSP bytes directly"
    );
    assert!(qdd.contains("serve_device_descriptor("));
}

#[test]
fn wi1_c4_gsp_cache_source_pins() {
    let gsp = normalized_code(crate::source_pins::source("kernel-wddm/src/gsp_session.rs"));
    assert!(
        gsp.contains("pubedid:[u8;crate::display_state::RETAINED_EDID_BYTES]"),
        "GSP EDID cache must widen to the retained 384-byte extent"
    );
    let ampere = normalized_code(crate::source_pins::source(
        "kernel-wddm/src/gsp_session/ampere.rs",
    ));
    assert!(
        ampere.contains("copy_validated_edid(src,&mutcandidate)"),
        "GSP reply copy must go through the validated copy helper"
    );
    assert!(
        !ampere.contains("copy_from_slice(&self.scratch[e..e+128])"),
        "legacy fixed 128-bit copy must be gone"
    );
}

#[test]
fn wi1_c4_single_block_copy_byte_identical_golden() {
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
