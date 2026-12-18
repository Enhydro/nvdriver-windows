//! WI-5 DSC advisory matrix column and caps latch pins (C8).
//! `[A]`/`[V]` offline host pins only.

use super::common::*;

#[test]
fn wi5_dsc_column_is_advisory_and_caps_latch_defaults_fail_closed() {
    let state = normalized_code(display_state_rs());
    assert!(
        state.contains("pubdsc_caps_invalid_or_absent:bool"),
        "SinkFacts must carry the WI-5 fail-closed DSC caps latch"
    );
    assert!(
        state.contains("dsc_caps_invalid_or_absent:true"),
        "absent/zero DSC caps latch must default to true (fail-closed)"
    );
    let matrix = normalized_code(crate::source_pins::source(
        "src/nvidia/src/gpu/display/modeset_matrix_model.rs",
    ));
    assert!(
        matrix.contains("dsc_verdict_for_mode("),
        "matrix must compute the DSC column via plan_dsc"
    );
    assert!(
        matrix.contains("UNSUPPORTED_DSC_CAPS"),
        "default matrix column uses unsupported caps (zero feasibility change)"
    );
    // Capability remains untouched by C8: no HDR/VRR/DSC/MPO caps writes.
    let rmapi = crate::source_pins::source("src/nvidia/src/rmapi/mod.rs");
    assert!(
        !rmapi.contains("DSCSupported") && !rmapi.contains("dsc_supported"),
        "no DSC caps bit may be advertised pre-G5"
    );
}
