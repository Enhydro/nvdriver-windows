//! WI-3 HDR static facts store pins (C6).
//! `[A]`/`[V]` offline host pins only.

use super::common::*;

#[test]
fn wi3_hdr_store_is_whole_struct_deny_all_and_caps_neutral() {
    let state = normalized_code(display_state_rs());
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
        normalized_code(crate::source_pins::source(
            "src/nvidia/src/gpu/display/hdr_static_model.rs"
        ))
        .contains("pubfnhdr10_output_allowed(sink:&SinkHdrInfo,bits_per_color:BitsPerColor)->bool"),
        "pure hdr10_output_allowed helper lives in hdr_static_model"
    );
    // Store slice leaves the WI-0 colorimetry refusal and caps untouched.
    let col = body_with_tags(dxgk_rs(), "fn dxgk_ddi_set_target_adjusted_colorimetry(");
    assert!(col.contains("NtStatus::NOT_SUPPORTED.raw()"));
    assert!(!col.contains("NtStatus::SUCCESS"));
}
