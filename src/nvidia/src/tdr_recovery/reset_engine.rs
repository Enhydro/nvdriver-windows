//! `DxgkDdiResetEngine` pure clamp/verdict (R4, spec §1.3/§2.3/§6.2).
//!
//! Public contract (Microsoft Learn "DxgkDdiResetEngine"): PASSIVE_LEVEL
//! with level-1 synchronization; the returned `LastAbortedFenceId` is
//! validated in `[last-completed, last-submitted]`, and out-of-range is
//! bugcheck `0x119` parameter `0xA`.

use crate::fence_tracker::is_stale;
use crate::gpu::chip_arch::ArchFamily;

use super::reset_order::{tdr_reset_order_decision, TdrResetOrderDecision, TdrResetScope};

/// Clamps a candidate `LastAbortedFenceId` into the serial fence
/// window `[last_notified, last_submitted]` (RFC 1982 order, as in
/// `fence_tracker`): a candidate at or before last-notified returns
/// last-notified (never a stale `0` once any fence completed), a
/// candidate ahead of last-submitted returns last-submitted, and an
/// in-window candidate passes through.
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
/// adapter-wide reset [D].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ResetEngineVerdict {
    /// Caller returns failure; OS performs the adapter-wide reset.
    Fail,
    /// Caller returns success with this `LastAbortedFenceId`.
    Reset {
        /// Clamped `LastAbortedFenceId` returned to `dxgkrnl`.
        last_aborted: u32,
    },
}

/// Pure `DxgkDdiResetEngine` decision (R4). Failure cases: the hardware
/// executor is absent (returning `LastAbortedFenceId = 0` then would be
/// below last-completed once any fence ever completed) or the node
/// ordinal is outside the tracked fence table.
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

/// Combined per-engine reset decision (R4 verdict + per-engine order).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResetEngineDecision {
    /// Clamped verdict / honest failure.
    pub verdict: ResetEngineVerdict,
    /// Per-engine §4 order and GSP/FLR exclusion result.
    pub order: TdrResetOrderDecision,
}

/// Pure `DxgkDdiResetEngine` decision with the per-engine order.
pub fn reset_engine_decision(
    hw_exec_present: bool,
    node_in_range: bool,
    candidate: u32,
    last_notified: u32,
    last_submitted: u32,
    arch: ArchFamily,
    gsp_rpc_wired: bool,
) -> ResetEngineDecision {
    ResetEngineDecision {
        verdict: reset_engine_verdict(
            hw_exec_present,
            node_in_range,
            candidate,
            last_notified,
            last_submitted,
        ),
        order: tdr_reset_order_decision(TdrResetScope::PerEngine, arch, gsp_rpc_wired),
    }
}

#[cfg(test)]
#[path = "reset_engine/tests.rs"]
mod tests;
