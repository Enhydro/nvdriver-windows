//! WI-4 VRR range facts store pins (C7).
//! `[A]`/`[V]` offline host pins only.

use super::common::*;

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
    let vrr = normalized_code(include_str!("../../src/gpu/display/vrr_range_model.rs"));
    assert!(vrr.contains("pubfnparse_vrr_range_or_none(edid:&[u8])->Option<DeclaredVrrRange>"));
    // Clamp semantics are already tested in the landed parser/model suite;
    // kernel flip seat stays unwired pre-G5 (no invented seat).
    assert!(!normalized_code(DXGK_RS).contains("validate_flip_duration_100ns"));
    assert!(!normalized_code(include_str!(
        "../../../../kernel-wddm/src/dxgk/kmdod/vidpn.rs"
    ))
    .contains("validate_flip_duration_100ns"));
}
