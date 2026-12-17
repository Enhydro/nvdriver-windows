//! Tests for `scaler_model` (`[A]` geometry vectors, `[V]` offline only).
use super::*;

fn size(width: u32, height: u32) -> Size {
    Size { width, height }
}

#[test]
fn stretched_full_bleed() {
    let vp = stretched(size(640, 480), size(1920, 1080)).unwrap();
    assert_eq!(
        vp,
        Viewport {
            x: 0,
            y: 0,
            width: 1920,
            height: 1080
        }
    );
    assert!(vp.fits_within(size(1920, 1080)));
}

#[test]
fn centered_no_scale_and_rejects_oversize_source() {
    // 1024x768 centered in 1920x1080: (1920-1024)/2=448, (1080-768)/2=156.
    let vp = centered(size(1024, 768), size(1920, 1080)).unwrap();
    assert_eq!(
        vp,
        Viewport {
            x: 448,
            y: 156,
            width: 1024,
            height: 768
        }
    );
    assert!(vp.fits_within(size(1920, 1080)));
    assert_eq!(centered(size(1920, 1080), size(1920, 1080)).unwrap().x, 0);
    assert_eq!(
        centered(size(1920, 1081), size(1920, 1080)),
        Err(ScaleError::SourceExceedsTarget)
    );
    assert_eq!(
        centered(size(1921, 1080), size(1920, 1080)),
        Err(ScaleError::SourceExceedsTarget)
    );
}

#[test]
fn aspect_fit_oracles_and_rounding() {
    // 4:3 source into 16:9 target -> height-limited 1440x1080 at x=240.
    let vp = aspect_fit(size(1024, 768), size(1920, 1080)).unwrap();
    assert_eq!(
        vp,
        Viewport {
            x: 240,
            y: 0,
            width: 1440,
            height: 1080
        }
    );
    // 16:9 source into 4:3 target -> width-limited 1024x576 at y=96.
    let vp = aspect_fit(size(1920, 1080), size(1024, 768)).unwrap();
    assert_eq!(
        vp,
        Viewport {
            x: 0,
            y: 96,
            width: 1024,
            height: 576
        }
    );
    // Exact ratio identity fills target.
    let vp = aspect_fit(size(1920, 1080), size(3840, 2160)).unwrap();
    assert_eq!(
        vp,
        Viewport {
            x: 0,
            y: 0,
            width: 3840,
            height: 2160
        }
    );
    // Degenerate extreme aspect rounds a dimension to zero -> fail closed.
    assert_eq!(
        aspect_fit(size(10_000, 1), size(10, 10)),
        Err(ScaleError::DegenerateViewport)
    );
}

#[test]
fn integer_scaled_oracles() {
    // 320x240 into 1920x1080: factor min(6, 4) = 4 -> 1280x960 at (320,60).
    let (vp, factor) = integer_scaled(size(320, 240), size(1920, 1080)).unwrap();
    assert_eq!(factor, 4);
    assert_eq!(
        vp,
        Viewport {
            x: 320,
            y: 60,
            width: 1280,
            height: 960
        }
    );
    // factor 1 is centered 1:1.
    let (vp, factor) = integer_scaled(size(1920, 1080), size(1920, 1200)).unwrap();
    assert_eq!(factor, 1);
    assert_eq!(
        vp,
        Viewport {
            x: 0,
            y: 60,
            width: 1920,
            height: 1080
        }
    );
    // Exact 2x identity fills target.
    let (vp, factor) = integer_scaled(size(1920, 1080), size(3840, 2160)).unwrap();
    assert_eq!(factor, 2);
    assert_eq!((vp.x, vp.y, vp.width, vp.height), (0, 0, 3840, 2160));
    // Target smaller than source -> factor 0 refused.
    assert_eq!(
        integer_scaled(size(1920, 1080), size(1600, 900)),
        Err(ScaleError::IntegerFactorBelowOne)
    );
}

#[test]
fn plan_viewport_dispatches_and_rejects_bad_sizes() {
    let src = size(320, 240);
    let dst = size(1920, 1080);
    assert!(matches!(
        plan_viewport(ScaleMode::Stretched, src, dst).unwrap().mode,
        ScaleMode::Stretched
    ));
    assert_eq!(
        plan_viewport(ScaleMode::Centered, src, dst).unwrap(),
        ViewportPlan {
            mode: ScaleMode::Centered,
            viewport: Viewport {
                x: 800,
                y: 420,
                width: 320,
                height: 240
            },
            integer_factor: None
        }
    );
    let fit = plan_viewport(ScaleMode::AspectFit, src, dst).unwrap();
    assert_eq!(fit.integer_factor, None);
    assert!(fit.viewport.fits_within(dst));
    let int = plan_viewport(ScaleMode::Integer, src, dst).unwrap();
    assert_eq!(int.integer_factor, Some(4));
    assert_eq!(int.viewport, integer_scaled(src, dst).unwrap().0);

    for bad_src in [size(0, 240), size(320, 0)] {
        for mode in [
            ScaleMode::Stretched,
            ScaleMode::Centered,
            ScaleMode::AspectFit,
            ScaleMode::Integer,
        ] {
            assert_eq!(
                plan_viewport(mode, bad_src, dst),
                Err(ScaleError::InvalidSource)
            );
        }
        assert_eq!(stretched(bad_src, dst), Err(ScaleError::InvalidSource));
        assert_eq!(centered(bad_src, dst), Err(ScaleError::InvalidSource));
        assert_eq!(aspect_fit(bad_src, dst), Err(ScaleError::InvalidSource));
        assert_eq!(integer_scaled(bad_src, dst), Err(ScaleError::InvalidSource));
    }
    for bad_dst in [size(0, 1080), size(1920, 0)] {
        assert_eq!(
            plan_viewport(ScaleMode::Integer, src, bad_dst),
            Err(ScaleError::InvalidTarget)
        );
        assert_eq!(stretched(src, bad_dst), Err(ScaleError::InvalidTarget));
        assert_eq!(centered(src, bad_dst), Err(ScaleError::InvalidTarget));
        assert_eq!(aspect_fit(src, bad_dst), Err(ScaleError::InvalidTarget));
        assert_eq!(integer_scaled(src, bad_dst), Err(ScaleError::InvalidTarget));
    }
}

#[test]
fn fits_within_checks_bounds_and_empty() {
    let target = size(100, 50);
    assert!(Viewport {
        x: 90,
        y: 49,
        width: 10,
        height: 1
    }
    .fits_within(target));
    assert!(!Viewport {
        x: 91,
        y: 0,
        width: 10,
        height: 1
    }
    .fits_within(target));
    assert!(!Viewport {
        x: 0,
        y: 0,
        width: 0,
        height: 1
    }
    .fits_within(target));
    assert!(!Viewport {
        x: u32::MAX,
        y: 0,
        width: 2,
        height: 1
    }
    .fits_within(size(u32::MAX, u32::MAX)));
}

#[test]
fn property_integer_subset_centered_symmetry_factor_one() {
    // Deterministic sweep over source/target sizes.
    let mut idx: u64 = 0;
    for sw in [1u32, 2, 3, 16, 160, 320, 640, 1024, 1920] {
        for sh in [1u32, 2, 3, 9, 120, 240, 480, 768, 1080] {
            for tw in [sw, sw + 1, sw * 2, sw * 3 + 5, 3840] {
                for th in [sh, sh + 1, sh * 2, sh * 3 + 5, 2160] {
                    idx += 1;
                    let s = size(sw, sh);
                    let t = size(tw, th);
                    // Integer viewport is subset of target and centered.
                    if let Ok((vp, factor)) = integer_scaled(s, t) {
                        assert!(vp.fits_within(t), "iter {idx}: {s:?}->{t:?} {vp:?}");
                        assert!(vp.width == sw.checked_mul(factor).unwrap());
                        assert!(vp.height == sh.checked_mul(factor).unwrap());
                        assert_eq!(vp.x, (tw - vp.width) / 2);
                        assert_eq!(vp.y, (th - vp.height) / 2);
                        let right = vp.x + vp.width;
                        let bottom = vp.y + vp.height;
                        assert!((tw - right).abs_diff(vp.x) <= 1);
                        assert!((th - bottom).abs_diff(vp.y) <= 1);
                        if tw >= sw * 2 && th >= sh * 2 {
                            assert!(factor >= 2);
                        }
                    } else {
                        assert!(tw < sw || th < sh);
                    }
                    // Aspect fit fits and stays within one pixel of ratio.
                    let vp = aspect_fit(s, t).unwrap();
                    assert!(vp.fits_within(t), "iter {idx}: {s:?}->{t:?} {vp:?}");
                    let lhs = u64::from(vp.width) * u64::from(sh);
                    let rhs = u64::from(vp.height) * u64::from(sw);
                    assert!(lhs.abs_diff(rhs) <= u64::from(vp.width.max(vp.height)));
                    assert_eq!(vp.x, (tw - vp.width) / 2);
                    assert_eq!(vp.y, (th - vp.height) / 2);
                    // Factor-1 integer case: viewport equals source.
                    if tw >= sw && th >= sh && (tw < sw * 2 || th < sh * 2) {
                        let (vp, factor) = integer_scaled(s, t).unwrap();
                        assert_eq!(factor, 1);
                        assert_eq!((vp.width, vp.height), (sw, sh));
                    }
                }
            }
        }
    }
}

#[test]
fn fuzz_no_panic_and_invariants() {
    let mut state: u64 = 0x5CA1_E001;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..500 {
        let s = size((next() % 5000) as u32, (next() % 5000) as u32);
        let t = size((next() % 5000) as u32, (next() % 5000) as u32);
        for mode in [
            ScaleMode::Stretched,
            ScaleMode::Centered,
            ScaleMode::AspectFit,
            ScaleMode::Integer,
        ] {
            let a = plan_viewport(mode, s, t);
            let b = plan_viewport(mode, s, t);
            assert_eq!(a, b);
            if let Ok(plan) = a {
                assert!(plan.viewport.fits_within(t));
                assert_eq!(plan.mode, mode);
                assert_eq!(plan.integer_factor.is_some(), mode == ScaleMode::Integer);
            }
        }
    }
    // Large u32 inputs must not overflow/panic.
    let max = size(u32::MAX, u32::MAX);
    let _ = plan_viewport(ScaleMode::AspectFit, max, max);
    let _ = plan_viewport(ScaleMode::Integer, size(1, 1), max);
    let _ = plan_viewport(ScaleMode::Centered, max, max);
}
