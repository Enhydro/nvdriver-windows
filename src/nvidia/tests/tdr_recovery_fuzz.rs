//! Offline invariant fuzz for the pure TDR-recovery decisions
//! (`src/nvidia/src/tdr_recovery/`, spec `docs/TDR_RECOVERY_KERNEL_SPEC.md`
//! R2-R7). Evidence `[V]` only; no VM or hardware execution.
//!
//! Sources: public Microsoft Learn DDI contracts
//! (`DxgkDdiQueryEngineStatus`, `DxgkDdiResetEngine`,
//! `DxgkDdiResetFromTimeout`, `DxgkDdiRestartFromTimeout`,
//! `DxgkDdiCollectDbgInfo`, `DxgkDdiPreemptCommand`) and the
//! open-source `NVIDIA/open-gpu-kernel-modules` recovery mapping. No
//! proprietary NVIDIA code was consulted.

use nv_win_core::gpu::chip_arch::ArchFamily;
use nv_win_core::gpu::power_lifecycle_model::LifecycleState;
use nv_win_core::tdr_recovery::advertise::{
    per_engine_tdr_advertise_verdict, PerEngineTdrAdvertisePrereqs, PerEngineTdrAdvertiseVerdict,
};
use nv_win_core::tdr_recovery::collect_dbg_info::{
    collect_dbg_info_decision, encode_collect_dbg_info_payload, CollectDbgInfoVerdict,
    TdrDbgInfoRecord, DBGINFO_PAYLOAD_LEN,
};
use nv_win_core::tdr_recovery::preempt::{
    preempt_command_decision, PreemptAction, PreemptCommandDecision,
};
use nv_win_core::tdr_recovery::query_status::query_engine_status_decision;
use nv_win_core::tdr_recovery::reset_engine::{reset_engine_decision, reset_engine_verdict};
use nv_win_core::tdr_recovery::reset_order::{
    reset_from_timeout_decision, restart_from_timeout_decision, tdr_gsp_reset_action,
    tdr_reset_order_decision, TdrFenceDisposition, TdrResetOrderStep, TdrResetScope,
    TDR_RESET_ORDER, TDR_RESTART_ORDER,
};
use nv_win_core::tdr_recovery::TdrDdiOutcome;

/// Tiny deterministic xorshift64 PRNG (fixed seed; no external crates).
struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }

    fn u32v(&mut self) -> u32 {
        self.next_u64() as u32
    }

    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
}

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

const ALL_STATES: [LifecycleState; 10] = [
    LifecycleState::Uninitialized,
    LifecycleState::Starting,
    LifecycleState::RunningD0,
    LifecycleState::TransitioningD3,
    LifecycleState::SleepingD3,
    LifecycleState::ResumingD0,
    LifecycleState::Stopping,
    LifecycleState::Stopped,
    LifecycleState::SurpriseRemoved,
    LifecycleState::TdrResetting,
];

#[test]
fn fuzz_query_status_responsiveness_and_ordinal_validity() {
    let mut rng = XorShift::new(0x7d72_0002);
    for _ in 0..10_000 {
        let node = rng.boolean();
        let state = ALL_STATES[rng.below(ALL_STATES.len())];
        let engine = rng.u32v();
        let q = query_engine_status_decision(node, state, engine);
        let tdr = matches!(state, LifecycleState::TdrResetting);
        assert_eq!(q.tdr_resetting, tdr);
        assert_eq!(q.responsive, node && !tdr);
        assert_eq!(q.engine_status, if node && !tdr { 1 } else { 0 });
        assert_eq!(q.engine_ordinal_valid, node && engine == 0);
    }
}

#[test]
fn fuzz_reset_and_restart_order_never_flr() {
    let mut rng = XorShift::new(0x7d72_0003);
    for _ in 0..10_000 {
        let scope = if rng.boolean() {
            TdrResetScope::AdapterWide
        } else {
            TdrResetScope::PerEngine
        };
        let arch = ALL_ARCH[rng.below(ALL_ARCH.len())];
        let wired = rng.boolean();
        let order = tdr_reset_order_decision(scope, arch, wired);
        assert_eq!(order.steps, TDR_RESET_ORDER);
        assert_eq!(order.len, TDR_RESET_ORDER.len());
        assert!(order.flr_forbidden);
        assert_eq!(order.gsp_action, tdr_gsp_reset_action(arch, wired));
        assert_eq!(
            order.fence_disposition,
            match scope {
                TdrResetScope::AdapterWide => {
                    TdrFenceDisposition::AdvanceToSubmittedAdapterWide
                }
                TdrResetScope::PerEngine => TdrFenceDisposition::ClampAbortedFence,
            }
        );
        assert_eq!(order.steps[0], TdrResetOrderStep::LifecycleFlipFirst);
        assert_eq!(
            order.steps[order.len - 1],
            TdrResetOrderStep::MarkRestartReady
        );

        let state = ALL_STATES[rng.below(ALL_STATES.len())];
        let args = rng.boolean();
        let reset = reset_from_timeout_decision(args, state, scope, arch, wired);
        assert_eq!(
            reset.outcome,
            if args {
                TdrDdiOutcome::Success
            } else {
                TdrDdiOutcome::InvalidParameter
            }
        );
        assert_eq!(reset.order, order);
        let code = rng.next_u64();
        let restart = restart_from_timeout_decision(args, state, code);
        assert_eq!(restart.order, TDR_RESTART_ORDER);
        assert_eq!(restart.chain_restart_code, code);
        assert!(restart.must_return_success);
        assert_eq!(
            restart.lifecycle.ok,
            matches!(state, LifecycleState::TdrResetting)
        );
    }
}

#[test]
fn fuzz_collect_dbg_info_decision_and_payload() {
    let mut rng = XorShift::new(0x7d72_0004);
    for _ in 0..10_000 {
        let args = rng.boolean();
        let has_buf = rng.boolean();
        let size = rng.next_u64();
        match collect_dbg_info_decision(args, has_buf, size) {
            CollectDbgInfoVerdict::Unsuccessful => assert!(!args),
            CollectDbgInfoVerdict::Success { written } => {
                assert!(args);
                assert!(written <= DBGINFO_PAYLOAD_LEN as u32);
                if has_buf {
                    assert_eq!(written, size.min(DBGINFO_PAYLOAD_LEN as u64) as u32);
                } else {
                    assert_eq!(written, 0);
                }
            }
        }
        let rec = TdrDbgInfoRecord {
            reason: rng.u32v(),
            reset_count: rng.u32v(),
            rc_triggers: rng.u32v(),
            node0_last_completed: rng.u32v(),
            node0_last_notified: rng.u32v(),
            node0_last_submitted: rng.u32v(),
        };
        let mut out = [0u8; DBGINFO_PAYLOAD_LEN];
        encode_collect_dbg_info_payload(rec, &mut out);
        assert_eq!(&out[8..12], &rec.reason.to_le_bytes()[..]);
        assert_eq!(&out[12..16], &rec.reset_count.to_le_bytes()[..]);
        assert_eq!(&out[16..20], &rec.rc_triggers.to_le_bytes()[..]);
        assert_eq!(&out[20..24], &rec.node0_last_completed.to_le_bytes()[..]);
        assert_eq!(&out[24..28], &rec.node0_last_notified.to_le_bytes()[..]);
        assert_eq!(&out[28..32], &rec.node0_last_submitted.to_le_bytes()[..]);
        let mut out2 = [0u8; DBGINFO_PAYLOAD_LEN];
        encode_collect_dbg_info_payload(rec, &mut out2);
        assert_eq!(out, out2);
    }
}

#[test]
fn fuzz_preempt_command_always_succeeds() {
    let mut rng = XorShift::new(0x7d72_0005);
    for _ in 0..10_000 {
        let args = rng.boolean();
        let ctx = rng.boolean();
        let pending = rng.boolean();
        let fence = rng.u32v();
        let completed = rng.u32v();
        let p: PreemptCommandDecision =
            preempt_command_decision(args, ctx, fence, pending, completed);
        assert_eq!(p.outcome, TdrDdiOutcome::Success);
        match p.action {
            PreemptAction::MissingArguments => {
                assert!(!args || !ctx);
                assert!(!p.notify_dma_preempted);
            }
            PreemptAction::ReportCompletedOnly {
                last_completed_fence,
            } => {
                assert!(args && ctx && !pending);
                assert_eq!(last_completed_fence, completed);
                assert!(p.notify_dma_preempted);
            }
            PreemptAction::SubmitPreempt {
                preemption_fence_id,
            } => {
                assert!(args && ctx && pending);
                assert_eq!(preemption_fence_id, fence);
                assert!(p.notify_dma_preempted);
            }
        }
    }
}

#[test]
fn fuzz_reset_engine_decision_and_advertise_gate() {
    let mut rng = XorShift::new(0x7d72_0006);
    for _ in 0..10_000 {
        let hw = rng.boolean();
        let node = rng.boolean();
        let candidate = rng.u32v();
        let notified = rng.u32v();
        let submitted = rng.u32v();
        let arch = ALL_ARCH[rng.below(ALL_ARCH.len())];
        let wired = rng.boolean();
        let d = reset_engine_decision(hw, node, candidate, notified, submitted, arch, wired);
        assert_eq!(
            d.verdict,
            reset_engine_verdict(hw, node, candidate, notified, submitted)
        );
        assert_eq!(
            d.order,
            tdr_reset_order_decision(TdrResetScope::PerEngine, arch, wired)
        );
        assert!(d.order.flr_forbidden);

        let prereqs = PerEngineTdrAdvertisePrereqs {
            caps_offset_confirmed: rng.boolean(),
            vm_call_pattern_confirmed: rng.boolean(),
            query_status_r3_landed: rng.boolean(),
            reset_engine_r4_landed: rng.boolean(),
            qdeg_dependencies_audited: rng.boolean(),
            node_count_reconciled: rng.boolean(),
        };
        let all_confirmed = prereqs.caps_offset_confirmed
            && prereqs.vm_call_pattern_confirmed
            && prereqs.query_status_r3_landed
            && prereqs.reset_engine_r4_landed
            && prereqs.qdeg_dependencies_audited
            && prereqs.node_count_reconciled;
        assert_eq!(
            per_engine_tdr_advertise_verdict(prereqs),
            if all_confirmed {
                PerEngineTdrAdvertiseVerdict::Allow
            } else {
                PerEngineTdrAdvertiseVerdict::DenyFailClosed
            }
        );
    }
}
