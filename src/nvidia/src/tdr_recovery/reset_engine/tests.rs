//! Sibling tests for the `ResetEngine` pure decision (R4).

use super::*;
use crate::gpu::chip_arch::ArchFamily;
use crate::tdr_recovery::reset_order::{
    tdr_reset_order_decision, TdrFenceDisposition, TdrResetScope,
};

const ALL_ARCH: [ArchFamily; 11] = [
    ArchFamily::Maxwell1,
    ArchFamily::Maxwell2,
    ArchFamily::Pascal,
    ArchFamily::Volta,
    ArchFamily::Turing,
    ArchFamily::Ampere,
    ArchFamily::Hopper,
    ArchFamily::Ada,
    ArchFamily::Blackwell1,
    ArchFamily::Blackwell2,
    ArchFamily::Rubin,
];

#[test]
fn clamp_passes_in_window_candidate_through() {
    assert_eq!(clamp_last_aborted_fence(8, 7, 9), 8);
    assert_eq!(clamp_last_aborted_fence(7, 7, 9), 7);
    assert_eq!(clamp_last_aborted_fence(9, 7, 9), 9);
}

#[test]
fn clamp_never_returns_zero_when_completions_exist() {
    // The 0x119/0xA hazard: no channel matched (candidate 0)
    // while fences 7..9 already completed/submitted.
    assert_eq!(clamp_last_aborted_fence(0, 7, 9), 7);
    assert_eq!(clamp_last_aborted_fence(3, 7, 9), 7);
}

#[test]
fn clamp_caps_candidate_above_last_submitted() {
    assert_eq!(clamp_last_aborted_fence(99, 7, 9), 9);
}

#[test]
fn clamp_is_serial_across_the_wrap() {
    let notified = 0xffff_fffe;
    let submitted = 1; // two fences ahead, across the wrap
    assert_eq!(clamp_last_aborted_fence(0, notified, submitted), 0);
    assert_eq!(
        clamp_last_aborted_fence(0xffff_ffff, notified, submitted),
        0xffff_ffff
    );
    assert_eq!(clamp_last_aborted_fence(5, notified, submitted), submitted);
    assert_eq!(
        clamp_last_aborted_fence(0xffff_fffd, notified, submitted),
        notified
    );
}

#[test]
fn clamp_empty_window_is_zero() {
    assert_eq!(clamp_last_aborted_fence(0, 0, 0), 0);
}

#[test]
fn verdict_fails_without_hw_exec_or_tracked_node() {
    assert_eq!(
        reset_engine_verdict(false, true, 0, 7, 9),
        ResetEngineVerdict::Fail
    );
    assert_eq!(
        reset_engine_verdict(true, false, 9, 7, 9),
        ResetEngineVerdict::Fail
    );
}

#[test]
fn verdict_resets_with_clamped_fence() {
    assert_eq!(
        reset_engine_verdict(true, true, 0, 7, 9),
        ResetEngineVerdict::Reset { last_aborted: 7 }
    );
    assert_eq!(
        reset_engine_verdict(true, true, 8, 7, 9),
        ResetEngineVerdict::Reset { last_aborted: 8 }
    );
    assert_eq!(
        reset_engine_verdict(true, true, 99, 7, 9),
        ResetEngineVerdict::Reset { last_aborted: 9 }
    );
}

#[test]
fn window_packing_puts_submitted_high() {
    assert_eq!(pack_fence_window(7, 9), (9u64 << 32) | 7);
    assert_eq!(pack_fence_window(0, 0), 0);
}

#[test]
fn reset_engine_decision_combines_verdict_with_engine_order() {
    for hw in [false, true] {
        for node in [false, true] {
            for (candidate, notified, submitted) in [
                (0u32, 0u32, 0u32),
                (0, 7, 9),
                (8, 7, 9),
                (9, 7, 9),
                (99, 7, 9),
                (0xffff_ffff, 0xffff_fffe, 1),
            ] {
                for arch in ALL_ARCH {
                    for wired in [false, true] {
                        let d = reset_engine_decision(
                            hw, node, candidate, notified, submitted, arch, wired,
                        );
                        assert_eq!(
                            d.verdict,
                            reset_engine_verdict(hw, node, candidate, notified, submitted)
                        );
                        assert_eq!(
                            d.order,
                            tdr_reset_order_decision(TdrResetScope::PerEngine, arch, wired)
                        );
                        assert!(d.order.flr_forbidden);
                        assert_eq!(
                            d.order.fence_disposition,
                            TdrFenceDisposition::ClampAbortedFence
                        );
                    }
                }
            }
        }
    }
}
