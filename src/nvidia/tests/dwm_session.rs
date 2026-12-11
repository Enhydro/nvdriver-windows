//! Integration tests for `dwm_session_model` (fuzz suite: `fuzz_dwm_session.rs`)
//! (P-Pi-04). Evidence `[V]` offline only: fixed xorshift seeds, public
//! APIs only, no hardware, no external crates.

use nv_win_core::gpu::display::dwm_session_model::{
    minimal_fixes, ranked_causes, run_session, Fix, SessionInputs, SessionOutcome, WaitKind,
    WaitOutcomeKind,
};

#[test]
fn guest_evidence_signature_is_silent_hang_at_flip_vblank() {
    let rep = run_session(&SessionInputs::guest_evidence());
    assert_eq!(
        rep.outcome,
        SessionOutcome::SilentHang {
            wait: WaitKind::FlipVblank
        }
    );
    // No TDR row anywhere: DMA passed, nothing outstanding to time out.
    let mut i = 0;
    while i < rep.rows_len {
        let row = rep.rows[i].unwrap();
        assert_ne!(row.outcome, WaitOutcomeKind::Tdr);
        i += 1;
    }
    let (mask, fixed) = minimal_fixes(&SessionInputs::guest_evidence());
    assert!(fixed.progress());
    assert_ne!(mask & (1u32 << Fix::VsyncDelivery.code()), 0);
    assert_ne!(mask & (1u32 << Fix::ScanoutProgrammed.code()), 0);
    assert_ne!(mask & (1u32 << Fix::FenceQuery.code()), 0);
    assert_eq!(mask & (1u32 << Fix::MonitoredFence.code()), 0);
}

#[test]
fn ranked_table_matches_model() {
    let rows = ranked_causes();
    assert_eq!(rows[0].0, Fix::VsyncDelivery);
    assert_eq!(rows[0].1, Some(WaitKind::SourceVisibility));
    assert!(!rows[0].2);
    for row in rows.iter().skip(1) {
        assert_eq!(row.1, Some(WaitKind::FlipVblank));
        assert!(!row.2);
    }
}
