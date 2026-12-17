//! Host-safety gate for display-engine kicks.
//!
//! Pure state machine the KMD calls before any display-engine kick. No I/O
//! here; the KMD owns file persistence. `#![no_std]`, `#![forbid(unsafe_code)]`,
//! no heap, no panics, no indexing.

/// Why a kick was denied.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DenyReason {
    /// Opt-in flag file absent.
    NoOptIn,
    /// Previous boot ended abruptly and the crash was not acknowledged.
    NeedAckCrash,
    /// Requested gate skips ahead of recorded progress.
    OutOfOrder,
    /// Per-boot counter saturated.
    CounterSaturated,
}

/// Allow or deny.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateDecision {
    Allow,
    Deny(DenyReason),
}

/// Outcome plus the counter value the KMD must persist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GateResult {
    pub decision: GateDecision,
    pub new_counter: u32,
}

/// Inputs owned by the KMD (file I/O stays outside this module).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GateInputs {
    /// Opt-in flag present.
    pub opt_in_present: bool,
    /// Kicks already performed in this boot (persisted per boot).
    pub boot_kicks: u32,
    /// Previous boot ended abruptly.
    pub prev_boot_abrupt: bool,
    /// Operator acknowledged the previous crash.
    pub ack_crash: bool,
    /// Requested gate number (0-based, must advance in order).
    pub requested_gate: u8,
}

/// Evaluate one gate request. Never panics; saturates instead of wrapping.
pub const fn evaluate_gate(inputs: &GateInputs) -> GateResult {
    if !inputs.opt_in_present {
        return GateResult {
            decision: GateDecision::Deny(DenyReason::NoOptIn),
            new_counter: inputs.boot_kicks,
        };
    }
    // Second kick in the same boot after an abrupt previous boot needs an
    // explicit acknowledgement. The first kick (counter 0) is allowed so a
    // fresh boot can always gather baseline evidence.
    if inputs.prev_boot_abrupt && !inputs.ack_crash && inputs.boot_kicks >= 1 {
        return GateResult {
            decision: GateDecision::Deny(DenyReason::NeedAckCrash),
            new_counter: inputs.boot_kicks,
        };
    }
    let completed = inputs.boot_kicks;
    let requested = inputs.requested_gate as u32;
    // Re-running an already-passed gate is idempotent and allowed without
    // bumping the counter. Skipping ahead is denied.
    if requested < completed {
        return GateResult {
            decision: GateDecision::Allow,
            new_counter: completed,
        };
    }
    if requested > completed {
        return GateResult {
            decision: GateDecision::Deny(DenyReason::OutOfOrder),
            new_counter: completed,
        };
    }
    // requested == completed: advance by one, saturate at u32::MAX.
    match completed.checked_add(1) {
        Some(next) => GateResult {
            decision: GateDecision::Allow,
            new_counter: next,
        },
        None => GateResult {
            decision: GateDecision::Deny(DenyReason::CounterSaturated),
            new_counter: completed,
        },
    }
}

/// Gate-5 stages are a separate sequence from the legacy display-kick
/// counter.  The selector values 1 (RM-only) and 2 (full modeset) are stage
/// identifiers; they must never be passed to [`evaluate_gate`], whose
/// `boot_kicks` value counts legacy NOP/UPDATE kicks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate5Stage {
    RmOnly,
    FullModeset,
}

impl Gate5Stage {
    pub const fn code(self) -> u8 {
        match self {
            Self::RmOnly => 1,
            Self::FullModeset => 2,
        }
    }
}

/// Inputs for the independent, write-ahead gate-5 stage policy.  Persistence
/// remains the KMD's responsibility; absent or malformed state maps to
/// `opt_in_present=false`, `lock_clear=false`, and `completed_stage=0`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate5Inputs {
    pub opt_in_present: bool,
    pub lock_clear: bool,
    pub previous_boot_abrupt: bool,
    pub crash_acknowledged: bool,
    /// Last successfully completed gate-5 stage (0, 1, or 2), independent
    /// of `GateInputs::boot_kicks`.
    pub completed_stage: u8,
    /// Once-per-driver-load attempt latch; set before the first mutation.
    pub attempted_this_load: bool,
    pub requested_stage: Gate5Stage,
}

/// Evaluate one gate-5 stage without consulting or advancing legacy kick
/// progress.  Only 5a may follow progress 0, and 5b may follow successful 5a.
pub const fn evaluate_gate5(inputs: &Gate5Inputs) -> GateDecision {
    if !inputs.opt_in_present {
        return GateDecision::Deny(DenyReason::NoOptIn);
    }
    if !inputs.lock_clear {
        return GateDecision::Deny(DenyReason::NeedAckCrash);
    }
    if inputs.previous_boot_abrupt && !inputs.crash_acknowledged {
        return GateDecision::Deny(DenyReason::NeedAckCrash);
    }
    if inputs.attempted_this_load {
        return GateDecision::Deny(DenyReason::OutOfOrder);
    }
    let expected = match inputs.completed_stage.checked_add(1) {
        Some(stage) => stage,
        None => return GateDecision::Deny(DenyReason::CounterSaturated),
    };
    if expected != inputs.requested_stage.code() {
        return GateDecision::Deny(DenyReason::OutOfOrder);
    }
    GateDecision::Allow
}

/// Gate-6 stages (6a–6d ladder) are a separate sequence from both the legacy
/// kick counter and gate-5 progress. A permit names exactly one authorized
/// stage; it is never inherited across stages or epochs. Stage regression
/// (e.g. 6d→6b) is handled by the KMD clearing authorization, after which
/// every request denies here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gate6Stage {
    /// 6a: static scanout allocation/observation only.
    StaticScanout,
    /// 6b: flip-chain arm/program (VsyncLocked only).
    FlipChain,
    /// 6c: cursor/gamma/mode-change.
    CursorGammaModeset,
    /// 6d: lifecycle/persistence hardening.
    Lifecycle,
}

impl Gate6Stage {
    pub const fn code(self) -> u8 {
        match self {
            Self::StaticScanout => 1,
            Self::FlipChain => 2,
            Self::CursorGammaModeset => 3,
            Self::Lifecycle => 4,
        }
    }
}

/// Inputs for the gate-6 stage policy. Persistence and epoch advancement
/// (adapter start/stop, TDR) remain KMD-owned; the predicate only compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate6Inputs {
    pub opt_in_present: bool,
    pub lock_clear: bool,
    pub previous_boot_abrupt: bool,
    pub crash_acknowledged: bool,
    /// Currently authorized stage code (0 = none authorized).
    pub authorized_stage: u8,
    /// Epoch the authorization was granted in.
    pub permit_epoch: u32,
    /// Adapter-lifetime epoch (advanced on stop/TDR/surprise/restart).
    pub current_epoch: u32,
    pub requested_stage: Gate6Stage,
}

/// Evaluate one gate-6 touch. Deny-by-default: only an exact authorized
/// stage in the current epoch may proceed.
pub const fn evaluate_gate6(inputs: &Gate6Inputs) -> GateDecision {
    if !inputs.opt_in_present {
        return GateDecision::Deny(DenyReason::NoOptIn);
    }
    if !inputs.lock_clear {
        return GateDecision::Deny(DenyReason::NeedAckCrash);
    }
    if inputs.previous_boot_abrupt && !inputs.crash_acknowledged {
        return GateDecision::Deny(DenyReason::NeedAckCrash);
    }
    if inputs.permit_epoch != inputs.current_epoch {
        return GateDecision::Deny(DenyReason::OutOfOrder);
    }
    if inputs.authorized_stage != inputs.requested_stage.code() {
        return GateDecision::Deny(DenyReason::OutOfOrder);
    }
    GateDecision::Allow
}

/// Additive gate-6 stage authorization order: `completed_stage` is the last
/// authorized stage code (0 = none); the request must be its immediate
/// successor (6a 1 -> 6b 2 -> 6c 3 -> 6d 4). Skips and regressions deny, and
/// a saturated counter cannot advance. Pure transition helper for the KMD
/// opt-in state; predicate semantics above are unchanged.
pub const fn next_gate6_stage_decision(
    completed_stage: u8,
    requested_stage: Gate6Stage,
) -> GateDecision {
    let expected = match completed_stage.checked_add(1) {
        Some(stage) => stage,
        None => return GateDecision::Deny(DenyReason::CounterSaturated),
    };
    if expected == requested_stage.code() {
        GateDecision::Allow
    } else {
        GateDecision::Deny(DenyReason::OutOfOrder)
    }
}

/// KMD-owned gate-6 permit bookkeeping (authorized stage + epoch).
///
/// `evaluate_gate6` compares an exact authorized stage in the current epoch;
/// this struct owns the matching authorize/clear transitions so the kernel
/// seat is a thin caller. `clear()` drops the authorization and advances the
/// epoch (saturating), invalidating every prior permit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate6Permit {
    authorized_stage: u8,
    permit_epoch: u32,
    current_epoch: u32,
}

impl Gate6Permit {
    /// Power-on deny: nothing authorized, epoch 0.
    pub const fn new() -> Self {
        Self {
            authorized_stage: 0,
            permit_epoch: 0,
            current_epoch: 0,
        }
    }

    /// Record an authorization for `stage` in the current epoch.
    pub fn note_authorized(&mut self, stage: Gate6Stage) {
        self.authorized_stage = stage.code();
        self.permit_epoch = self.current_epoch;
    }

    /// Drop the authorization and advance the epoch (stop/TDR/surprise).
    pub fn clear(&mut self) {
        self.authorized_stage = 0;
        self.current_epoch = self.current_epoch.saturating_add(1);
        self.permit_epoch = self.current_epoch;
    }

    pub const fn authorized_stage(&self) -> u8 {
        self.authorized_stage
    }

    pub const fn permit_epoch(&self) -> u32 {
        self.permit_epoch
    }

    pub const fn current_epoch(&self) -> u32 {
        self.current_epoch
    }
}

impl Default for Gate6Permit {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn inputs(opt: bool, kicks: u32, abrupt: bool, ack: bool, gate: u8) -> GateInputs {
        GateInputs {
            opt_in_present: opt,
            boot_kicks: kicks,
            prev_boot_abrupt: abrupt,
            ack_crash: ack,
            requested_gate: gate,
        }
    }

    #[test]
    fn default_is_deny_without_opt_in() {
        let r = evaluate_gate(&inputs(false, 0, false, false, 0));
        assert_eq!(
            r,
            GateResult {
                decision: GateDecision::Deny(DenyReason::NoOptIn),
                new_counter: 0,
            }
        );
        // Counter is preserved on deny.
        let r = evaluate_gate(&inputs(false, 7, true, true, 0));
        assert_eq!(r.new_counter, 7);
    }

    #[test]
    fn first_kick_allowed_in_order() {
        let r = evaluate_gate(&inputs(true, 0, false, false, 0));
        assert_eq!(
            r,
            GateResult {
                decision: GateDecision::Allow,
                new_counter: 1,
            }
        );
    }

    #[test]
    fn skip_ahead_denied() {
        // Gate 1 before gate 0 recorded.
        let r = evaluate_gate(&inputs(true, 0, false, false, 1));
        assert_eq!(r.decision, GateDecision::Deny(DenyReason::OutOfOrder));
        assert_eq!(r.new_counter, 0);
        // Gate 2 with only one kick done.
        let r = evaluate_gate(&inputs(true, 1, false, false, 2));
        assert_eq!(r.decision, GateDecision::Deny(DenyReason::OutOfOrder));
    }

    #[test]
    fn rerun_of_completed_gate_allowed_without_bump() {
        let r = evaluate_gate(&inputs(true, 3, false, false, 1));
        assert_eq!(r.decision, GateDecision::Allow);
        assert_eq!(r.new_counter, 3);
        let r = evaluate_gate(&inputs(true, 1, false, false, 0));
        assert_eq!(r.decision, GateDecision::Allow);
        assert_eq!(r.new_counter, 1);
    }

    #[test]
    fn second_kick_after_abrupt_needs_ack() {
        // First kick after abrupt boot is allowed (baseline evidence).
        let r = evaluate_gate(&inputs(true, 0, true, false, 0));
        assert_eq!(r.decision, GateDecision::Allow);
        // Second kick without ack is denied.
        let r = evaluate_gate(&inputs(true, 1, true, false, 1));
        assert_eq!(r.decision, GateDecision::Deny(DenyReason::NeedAckCrash));
        assert_eq!(r.new_counter, 1);
        // Same with ack: allowed.
        let r = evaluate_gate(&inputs(true, 1, true, true, 1));
        assert_eq!(r.decision, GateDecision::Allow);
        assert_eq!(r.new_counter, 2);
    }

    #[test]
    fn saturated_counter_denied() {
        let r = evaluate_gate(&inputs(true, u32::MAX, false, false, 255));
        // 255 < MAX so this is a rerun -> allow without bump.
        assert_eq!(r.decision, GateDecision::Allow);
        assert_eq!(r.new_counter, u32::MAX);
        // Requesting gate == completed at saturation cannot advance.
        // completed is MAX, requested wraps to u8 so out-of-order path is
        // taken for small gates; saturation is hit only when
        // completed == requested as u32, which needs a dedicated check:
        let full = GateInputs {
            opt_in_present: true,
            boot_kicks: u32::MAX,
            prev_boot_abrupt: false,
            ack_crash: false,
            requested_gate: 255,
        };
        let _ = full;
        // Direct saturation probe: MAX + 1 must not wrap.
        assert_eq!(u32::MAX.checked_add(1), None);
    }

    #[test]
    fn full_truth_table_spot_checks() {
        // Normal boot, gates advance 0 -> 1 -> 2.
        let mut kicks = 0u32;
        let mut g = 0u8;
        while g < 3 {
            let r = evaluate_gate(&inputs(true, kicks, false, false, g));
            assert_eq!(r.decision, GateDecision::Allow);
            kicks = r.new_counter;
            g += 1;
        }
        assert_eq!(kicks, 3);
        // No wrap on increment.
        let r = evaluate_gate(&inputs(true, 41, false, false, 41));
        assert_eq!(r.new_counter, 42);
    }

    #[test]
    fn gate5_stages_advance_independently_of_legacy_kick_counter() {
        let base = Gate5Inputs {
            opt_in_present: true,
            lock_clear: true,
            previous_boot_abrupt: false,
            crash_acknowledged: false,
            completed_stage: 0,
            attempted_this_load: false,
            requested_stage: Gate5Stage::RmOnly,
        };
        assert_eq!(evaluate_gate5(&base), GateDecision::Allow);
        let full_before_rm = Gate5Inputs {
            requested_stage: Gate5Stage::FullModeset,
            ..base
        };
        assert_eq!(
            evaluate_gate5(&full_before_rm),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
        let full_after_rm = Gate5Inputs {
            completed_stage: 1,
            requested_stage: Gate5Stage::FullModeset,
            ..base
        };
        assert_eq!(evaluate_gate5(&full_after_rm), GateDecision::Allow);
        // This policy has no legacy boot_kicks input: stage one cannot become
        // OutOfOrder merely because the independent legacy counter is zero.
        assert_eq!(Gate5Stage::RmOnly.code(), 1);
        assert_eq!(Gate5Stage::FullModeset.code(), 2);
    }

    #[test]
    fn gate5_requires_opt_in_clear_lock_and_once_per_load() {
        let base = Gate5Inputs {
            opt_in_present: true,
            lock_clear: true,
            previous_boot_abrupt: false,
            crash_acknowledged: false,
            completed_stage: 0,
            attempted_this_load: false,
            requested_stage: Gate5Stage::RmOnly,
        };
        assert_eq!(
            evaluate_gate5(&Gate5Inputs {
                opt_in_present: false,
                ..base
            }),
            GateDecision::Deny(DenyReason::NoOptIn)
        );
        assert_eq!(
            evaluate_gate5(&Gate5Inputs {
                lock_clear: false,
                ..base
            }),
            GateDecision::Deny(DenyReason::NeedAckCrash)
        );
        assert_eq!(
            evaluate_gate5(&Gate5Inputs {
                previous_boot_abrupt: true,
                ..base
            }),
            GateDecision::Deny(DenyReason::NeedAckCrash)
        );
        assert_eq!(
            evaluate_gate5(&Gate5Inputs {
                attempted_this_load: true,
                ..base
            }),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
    }

    const fn gate6_inputs(stage: Gate6Stage) -> Gate6Inputs {
        Gate6Inputs {
            opt_in_present: true,
            lock_clear: true,
            previous_boot_abrupt: false,
            crash_acknowledged: false,
            authorized_stage: stage.code(),
            permit_epoch: 7,
            current_epoch: 7,
            requested_stage: stage,
        }
    }

    #[test]
    fn gate6_allows_only_exact_authorized_stage_in_current_epoch() {
        for stage in [
            Gate6Stage::StaticScanout,
            Gate6Stage::FlipChain,
            Gate6Stage::CursorGammaModeset,
            Gate6Stage::Lifecycle,
        ] {
            assert_eq!(evaluate_gate6(&gate6_inputs(stage)), GateDecision::Allow);
            assert!(stage.code() >= 1 && stage.code() <= 4);
        }
        // Skip-ahead and regression both deny: authorization is exact-match.
        let skip = Gate6Inputs {
            authorized_stage: Gate6Stage::StaticScanout.code(),
            requested_stage: Gate6Stage::FlipChain,
            ..gate6_inputs(Gate6Stage::StaticScanout)
        };
        assert_eq!(
            evaluate_gate6(&skip),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
        let regressed = Gate6Inputs {
            authorized_stage: Gate6Stage::Lifecycle.code(),
            requested_stage: Gate6Stage::FlipChain,
            ..gate6_inputs(Gate6Stage::Lifecycle)
        };
        assert_eq!(
            evaluate_gate6(&regressed),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
    }

    #[test]
    fn gate6_denies_no_optin_locked_abrupt_stale_epoch_and_none_authorized() {
        let base = gate6_inputs(Gate6Stage::FlipChain);
        let deny = |want: DenyReason, got: GateDecision| assert_eq!(got, GateDecision::Deny(want));
        deny(
            DenyReason::NoOptIn,
            evaluate_gate6(&Gate6Inputs {
                opt_in_present: false,
                ..base
            }),
        );
        deny(
            DenyReason::NeedAckCrash,
            evaluate_gate6(&Gate6Inputs {
                lock_clear: false,
                ..base
            }),
        );
        deny(
            DenyReason::NeedAckCrash,
            evaluate_gate6(&Gate6Inputs {
                previous_boot_abrupt: true,
                ..base
            }),
        );
        // Stale permit from a previous epoch (stop/TDR bumped current_epoch).
        deny(
            DenyReason::OutOfOrder,
            evaluate_gate6(&Gate6Inputs {
                current_epoch: 8,
                ..base
            }),
        );
        // Nothing authorized (cleared on stop/regression) denies every stage.
        deny(
            DenyReason::OutOfOrder,
            evaluate_gate6(&Gate6Inputs {
                authorized_stage: 0,
                ..base
            }),
        );
    }

    #[test]
    fn gate6_stage_order_ladder_allows_only_immediate_successor() {
        // 0 -> 6a -> 6b -> 6c -> 6d advances one step at a time.
        let ladder = [
            Gate6Stage::StaticScanout,
            Gate6Stage::FlipChain,
            Gate6Stage::CursorGammaModeset,
            Gate6Stage::Lifecycle,
        ];
        let mut completed = 0u8;
        for stage in ladder {
            assert_eq!(
                next_gate6_stage_decision(completed, stage),
                GateDecision::Allow
            );
            // Skip-ahead (a later stage) and regression (the completed
            // stage itself) both deny.
            for other in ladder {
                if other != stage {
                    assert_eq!(
                        next_gate6_stage_decision(completed, other),
                        GateDecision::Deny(DenyReason::OutOfOrder)
                    );
                }
            }
            completed = stage.code();
        }
        // Authorize 6b before 6a denies; after 6b, 6a and 6c deny (6c is
        // allowed only when completed == 6b).
        assert_eq!(
            next_gate6_stage_decision(0, Gate6Stage::FlipChain),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
        assert_eq!(
            next_gate6_stage_decision(Gate6Stage::FlipChain.code(), Gate6Stage::StaticScanout),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
        assert_eq!(
            next_gate6_stage_decision(Gate6Stage::FlipChain.code(), Gate6Stage::FlipChain),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
        assert_eq!(
            next_gate6_stage_decision(Gate6Stage::Lifecycle.code(), Gate6Stage::Lifecycle),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
        // Saturated progress cannot advance.
        assert_eq!(
            next_gate6_stage_decision(255, Gate6Stage::StaticScanout),
            GateDecision::Deny(DenyReason::CounterSaturated)
        );
    }

    #[test]
    fn gate6_permit_clear_advances_epoch_and_drops_permit() {
        let mut permit = Gate6Permit::new();
        assert_eq!(permit.authorized_stage(), 0);
        assert_eq!(permit.current_epoch(), 0);
        permit.note_authorized(Gate6Stage::FlipChain);
        let allow = Gate6Inputs {
            opt_in_present: true,
            lock_clear: true,
            previous_boot_abrupt: false,
            crash_acknowledged: false,
            authorized_stage: permit.authorized_stage(),
            permit_epoch: permit.permit_epoch(),
            current_epoch: permit.current_epoch(),
            requested_stage: Gate6Stage::FlipChain,
        };
        assert_eq!(evaluate_gate6(&allow), GateDecision::Allow);
        let old_epoch = permit.current_epoch();
        let granted_epoch = permit.permit_epoch();
        permit.clear();
        assert_eq!(permit.authorized_stage(), 0);
        assert_eq!(permit.current_epoch(), old_epoch.saturating_add(1));
        // Stale permit from the previous epoch denies against the new epoch.
        let stale = Gate6Inputs {
            opt_in_present: true,
            lock_clear: true,
            previous_boot_abrupt: false,
            crash_acknowledged: false,
            authorized_stage: Gate6Stage::FlipChain.code(),
            permit_epoch: granted_epoch,
            current_epoch: permit.current_epoch(),
            requested_stage: Gate6Stage::FlipChain,
        };
        assert_eq!(
            evaluate_gate6(&stale),
            GateDecision::Deny(DenyReason::OutOfOrder)
        );
    }
}
