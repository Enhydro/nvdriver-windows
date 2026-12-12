//! CommitVidPn mode-change seat decision (F-A7, stage-B S6).
//!
//! Pure `#![no_std]` decision for the `DxgkDdiCommitVidPn` seat: when
//! a commit succeeds for this miniport's single source (head 0 or
//! `D3DDDI_ID_ALL`), every already-queued flip token belongs to the
//! old topology/timing and must retire deterministically
//! (`FlipChain::flush_for_mode_change`, A7) *before* the seat re-arms
//! the head for the new mode; submits then stay refused
//! (`ModeChangePending`) until the seat confirms the mode change
//! after a fully successful arm. The kernel seat executes these
//! decisions in order under one `state_lock` hold; this module owns
//! the table so mutants (flush-on-failed-commit,
//! confirm-before-arm-success, confirm-on-arm-failure,
//! confirm-while-powered-off, flush-after-arm) fail host tests.
//!
//! Contract (public Microsoft Learn `[D]`): `DxgkDdiCommitVidPn`
//! makes a functional VidPN active and returns `STATUS_SUCCESS` on
//! success (IRQL PASSIVE_LEVEL); for `D3DDDI_ID_ALL` the entire new
//! VidPN must be made active or the entire current VidPN must remain
//! active as a single transaction; per-source commits need not touch
//! paths from other sources. `DXGKARG_COMMITVIDPN_FLAGS` bit 1 is
//! `PathPoweredOff`. Evidence: `[A]`/`[D]`/`[V]` host tests only.

/// Facts the CommitVidPn seat gathers before it may flush or confirm.
///
/// `commit_success` is the `kmdod::vidpn::commit_vidpn` status check;
/// `affected_is_head0_or_all` folds source 0 and `D3DDDI_ID_ALL`;
/// `gate_allows` is the single gate-6a consult verdict; `head_awake`
/// is the core PDISP head-state readback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommitSeatInputs {
    pub commit_success: bool,
    pub affected_is_head0_or_all: bool,
    pub gate_allows: bool,
    pub path_powered_off: bool,
    pub head_awake: bool,
}

/// Outcomes of the seat steps that already ran, as zero/nonzero seat
/// codes folded to booleans by the kernel glue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlushArmOutcome {
    /// `flush_for_mode_change` ran and returned code 0.
    pub flush_ok: bool,
    /// `arm_head` returned code 0.
    pub arm_ok: bool,
    /// `set_head_running(true)` returned code 0.
    pub run_ok: bool,
}

/// Flush decision: a successful commit for the head-0/ALL source
/// supersedes queued tokens even when the gate denies arming or the
/// path is powered off (the new topology is active per dxgkrnl
/// regardless; pending then fail-closes submits). A failed commit
/// leaves the current VidPN active, so old tokens remain valid and
/// nothing flushes; other-source commits do not touch this head.
pub const fn should_flush(inputs: &CommitSeatInputs) -> bool {
    inputs.commit_success && inputs.affected_is_head0_or_all
}

/// Confirm decision: submits reopen only after the full seat
/// succeeded — flush ok, gate allowed, path powered, head awake, and
/// arm + running both ok. Every other combination leaves
/// `mode_change_pending` set (fail-closed; the next successful
/// commit re-flushes idempotently and retries). Flush itself is
/// irreversible (A7 deterministic retirement), so there is no token
/// rollback; pending is the safe state.
pub const fn should_confirm(inputs: &CommitSeatInputs, outcome: &FlushArmOutcome) -> bool {
    inputs.commit_success
        && inputs.affected_is_head0_or_all
        && inputs.gate_allows
        && !inputs.path_powered_off
        && inputs.head_awake
        && outcome.flush_ok
        && outcome.arm_ok
        && outcome.run_ok
}

#[cfg(test)]
#[path = "mode_change_model/tests.rs"]
mod tests;
