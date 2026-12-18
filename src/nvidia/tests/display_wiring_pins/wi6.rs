//! WI-6 scaler viewport store and mapping pins (C10).
//! `[A]`/`[V]` offline host pins only.

use super::common::*;
use nv_win_core::gpu::display::scaler_model::{ScaleError, ScaleMode, Size};
use nv_win_core::gpu::display::vidpn_model::{plan_scaling_viewport, Scaling};

#[test]
fn wi6_stretched_fills_target() {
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
}

#[test]
fn wi6_centered_offsets_and_source_larger_fails_closed() {
    let src = Size {
        width: 1280,
        height: 720,
    };
    let dst = Size {
        width: 1920,
        height: 1080,
    };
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
}

#[test]
fn wi6_identity_and_aspect_fit_fallbacks() {
    let src = Size {
        width: 1280,
        height: 720,
    };
    let dst = Size {
        width: 1920,
        height: 1080,
    };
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
}

#[test]
fn wi6_invalid_target_error() {
    let src = Size {
        width: 1280,
        height: 720,
    };
    // Invalid sizes propagate ScaleError.
    let zero = Size {
        width: 0,
        height: 0,
    };
    assert_eq!(
        plan_scaling_viewport(Scaling::Stretched, src, zero),
        Err(ScaleError::InvalidTarget)
    );
}

#[test]
fn wi6_viewport_store_source_pins() {
    // Store + source pins: field exists, plan cleared on start/gen bump,
    // planner call is pure integer math, no scaler tap/register constants.
    let state = normalized_code(display_state_rs());
    assert!(state.contains("pubviewport_plan:Option<ViewportPlan>"));
    assert!(state.contains("plan_scaling_viewport(scaling,source,target)"));
    assert!(state.contains("self.viewport_plan=None;"));
    let scaler = normalized_code(crate::source_pins::source(
        "src/nvidia/src/gpu/display/scaler_model.rs",
    ));
    assert!(scaler.contains("ScaleMode::Integer=>"));
    // Existing scaler model math untouched; no new tap/MMIO constants in KMD.
    assert!(!state.contains("MMIO"));
    assert!(!state.contains("0x11") && !state.contains("0x44"));
}
