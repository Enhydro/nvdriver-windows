//! WI-9 CommitVidPn store composition pins (C13).
//! `[A]`/`[V]` offline host pins only.

use super::common::*;
use nv_win_core::gpu::display::scaler_model::{ScaleMode, Size};
use nv_win_core::gpu::display::vidpn_model::{plan_commit_viewport, Scaling};

fn source_and_native() -> (Size, Size) {
    (
        Size {
            width: 1280,
            height: 720,
        },
        Size {
            width: 1920,
            height: 1080,
        },
    )
}

#[test]
fn wi9_commit_viewport_powered_off_and_missing_target_never_plan() {
    let (source, native) = source_and_native();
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
}

#[test]
fn wi9_commit_viewport_aspect_fit_fallback_and_mode_change() {
    let (source, native) = source_and_native();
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
}

#[test]
fn wi9_commit_viewport_invalid_source_fails_closed() {
    let (_, native) = source_and_native();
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
}

#[test]
fn wi9_commit_seat_order_and_store_source_pins() {
    // Seat source order: consult -> flush -> clear/plan + gamma clear -> arm.
    // Existing F-A7 pins (gate5_review) also enforce consult/flush/arm order.
    let commit = normalized_code(handler_body(dxgk_rs(), "fn dxgk_ddi_commit_vid_pn("));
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
    let hooks = normalized_code(display_hooks_rs());
    assert!(hooks.contains("note_commit_stores("));
    assert!(hooks.contains("commit_stores_for_mode(source_width,source_height,powered_off)"));
    let state = normalized_code(display_state_rs());
    let stores = normalized_code(handler_body(
        crate::source_pins::source("kernel-wddm/src/display_state.rs"),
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
