//! WI-8 gamma/CSC store generation pipeline and FP ruling pins (C12).
//! `[A]`/`[V]` offline host pins only.

use super::common::*;

#[test]
fn wi8_gamma_lut_plan_pipeline() {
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
}

#[test]
fn wi8_gamma_store_source_and_fp_ruling_pins() {
    // Kernel store source pins: GammaPlan shape, fixed buffer no stack
    // locals, preset-only CSC, validate gate via plan helpers, PQ refused in
    // KMD (OPEN-Q7 ruling: no f32 in kernel path), clear transitions.
    let state = normalized_code(display_state_rs());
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
    let gamma_ddi = body_with_tags(dxgk_rs(), "fn dxgk_ddi_set_target_gamma(");
    assert!(gamma_ddi.contains("NtStatus::NOT_SUPPORTED.raw()"));
    assert!(!gamma_ddi.contains("NtStatus::SUCCESS"));
}
