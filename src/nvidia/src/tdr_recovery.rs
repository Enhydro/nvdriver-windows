//! Pure TDR-recovery decisions shared by the WDDM kernel seats
//! (`docs/TDR_RECOVERY_KERNEL_SPEC.md` R1/R4): the fence-window clamp
//! and honest-failure verdict behind `DxgkDdiResetEngine`, and the
//! `TdrRst` klog record encoding behind `DxgkDdiResetFromTimeout`.
//! Offline-tested only (`[V]`); the kernel wiring is verified
//! separately. No hardware touch, no OS calls.

use crate::fence_tracker::is_stale;

/// Clamps a candidate `LastAbortedFenceId` into the serial fence
/// window `[last_notified, last_submitted]` (RFC 1982 order, as in
/// `fence_tracker`): a candidate at or before last-notified returns
/// last-notified (never a stale `0` once any fence completed), a
/// candidate ahead of last-submitted returns last-submitted, and an
/// in-window candidate passes through. This is the range the OS
/// validates after `DxgkDdiResetEngine`; out-of-range is bugcheck
/// `0x119` parameter `0xA` [D].
pub const fn clamp_last_aborted_fence(
    candidate: u32,
    last_notified: u32,
    last_submitted: u32,
) -> u32 {
    if is_stale(last_notified, candidate) {
        last_notified
    } else if !is_stale(last_submitted, candidate) {
        last_submitted
    } else {
        candidate
    }
}

/// Verdict for `DxgkDdiResetEngine`: reset the engine and report the
/// clamped aborted fence, or fail honestly so the OS promotes to an
/// adapter-wide reset [D]. Failure cases: the hardware executor is
/// absent (returning `LastAbortedFenceId = 0` then would be below
/// last-completed once any fence ever completed) or the node ordinal
/// is outside the tracked fence table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetEngineVerdict {
    /// Caller returns failure; OS performs the adapter-wide reset.
    Fail,
    /// Caller returns success with this `LastAbortedFenceId`.
    Reset { last_aborted: u32 },
}

/// Pure `DxgkDdiResetEngine` decision (R4).
pub const fn reset_engine_verdict(
    hw_exec_present: bool,
    node_in_range: bool,
    candidate: u32,
    last_notified: u32,
    last_submitted: u32,
) -> ResetEngineVerdict {
    if !hw_exec_present || !node_in_range {
        ResetEngineVerdict::Fail
    } else {
        ResetEngineVerdict::Reset {
            last_aborted: clamp_last_aborted_fence(candidate, last_notified, last_submitted),
        }
    }
}

/// Packs the pre-clamp fence window into one klog field:
/// `last_submitted` in the high dword, `last_notified` in the low
/// dword, so a would-be `0x119`/`0xA` violation is visible in the
/// `ResetEng` record before it happens (spec §6.2).
pub const fn pack_fence_window(last_notified: u32, last_submitted: u32) -> u64 {
    ((last_submitted as u64) << 32) | last_notified as u64
}

/// `TdrRst` klog fields for `DxgkDdiResetFromTimeout` (R1, spec
/// §6.2): every field carried the old all-zero record before; now
/// `a` = last `CollectDbgInfo` reason, `b` = flips retired by the
/// TDR drain, `c` = adapter reset sequence number (1-based), `d` =
/// watchdog TDR-reset count captured before this reset increments
/// it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TdrResetRecord {
    pub collect_reason: u64,
    pub flip_retired: u64,
    pub reset_seq: u64,
    pub watchdog_count_before: u64,
}

impl TdrResetRecord {
    pub const fn fields(self) -> (u64, u64, u64, u64) {
        (
            self.collect_reason,
            self.flip_retired,
            self.reset_seq,
            self.watchdog_count_before,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn verdict_fails_without_hw_exec() {
        assert_eq!(
            reset_engine_verdict(false, true, 0, 7, 9),
            ResetEngineVerdict::Fail
        );
    }

    #[test]
    fn verdict_fails_for_out_of_range_node() {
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
    fn tdr_reset_record_fields_are_reason_retired_seq_watchdog() {
        let r = TdrResetRecord {
            collect_reason: 0x117,
            flip_retired: 3,
            reset_seq: 2,
            watchdog_count_before: 1,
        };
        assert_eq!(r.fields(), (0x117, 3, 2, 1));
    }
}
