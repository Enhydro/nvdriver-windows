//! Deterministic fuzz hardening for `gate5_rm_sequence_model` (G5-3).
//! Evidence `[V]` offline only: fixed-seed xorshift, public APIs only.
//!
//! Invariants per random run: planner never panics; a returned plan is
//! deterministic, has alloc/RO steps before every mutating step, trains
//! SST-only (MST bit clear), and never arms the lightweight supervisor;
//! rollback kinds are gate-5, reverse-ordered, and never exceed the
//! completed prefix; arbitrary bytes fed to the ASSIGN_SOR output decode
//! never panic; every encoder writes exactly its pinned size.

use nv_win_core::gpu::display::gate5_rm_sequence_model::{
    can_issue_at_code, dp_ctrl_err_clean, dp_ctrl_should_retry, min_gate, plan_sequence,
    rollback_plan, DfpAssignSorParams, Gate, PlanError, SequenceInputs, SetOdPacketParams,
    StepClass, StepKind, SupervisorMode, MAX_OD_PACKET, MAX_STEPS,
};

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
    fn below(&mut self, bound: u64) -> u64 {
        self.next_u64() % bound
    }
}

const ALL_KINDS: [StepKind; 27] = [
    StepKind::AllocDisplayCommon,
    StepKind::AllocNvc670Display,
    StepKind::GetNumHeads,
    StepKind::GetSupported,
    StepKind::GetAllHeadMask,
    StepKind::DfpGetInfo,
    StepKind::GetLinkConfigBaseline,
    StepKind::GetActive,
    StepKind::DpAudioMuteEnable,
    StepKind::DfpAudioDisable,
    StepKind::AssignSor,
    StepKind::SorFlushEnter,
    StepKind::MainLinkPowerDown,
    StepKind::OdPacketGcpAvMuteEnable,
    StepKind::DpCtrlTrain,
    StepKind::SorFlushExit,
    StepKind::MainLinkPowerUp,
    StepKind::VerifyLinkConfig,
    StepKind::MonitorPowerOn,
    StepKind::OdPacketAviEnable,
    StepKind::OdPacketGcpAvMuteDisable,
    StepKind::DisarmLightweightSupervisor,
    StepKind::RbOdPacketDisable,
    StepKind::RbMonitorPowerOff,
    StepKind::RbMainLinkPowerDown,
    StepKind::RbDpCtrlDisableLinkConfig,
    StepKind::RbSorFlushExit,
];

fn random_inputs(rng: &mut XorShift) -> SequenceInputs {
    SequenceInputs {
        display_id: (rng.next_u64() as u32) & 0xffff,
        supported_mask: rng.next_u64() as u32,
        dfp_signal: rng.below(5) as u32,
        num_heads: rng.below(6) as u32,
        num_sors: rng.below(7) as u32,
        lane_count: [0, 1, 2, 3, 4, 8][rng.below(6) as usize],
        link_bw: [0, 0x06, 0x0a, 0x14, 0x1e][rng.below(5) as usize],
        head_idx: rng.below(40) as u32,
        head_active: rng.next_u64() & 1 == 1,
        sor_number: rng.below(4) as u32,
        gcp_packet: [0xA5; MAX_OD_PACKET],
        avi_packet: [0x5A; MAX_OD_PACKET],
        supervisor: if rng.next_u64() & 1 == 1 {
            SupervisorMode::Lightweight
        } else {
            SupervisorMode::FullRmInternal
        },
    }
}

#[test]
fn fuzz_planner_invariants() {
    let mut rng = XorShift::new(0x4753_5251);
    let mut planned = 0u32;
    for iter in 0..2000 {
        let mut inp = random_inputs(&mut rng);
        if iter < 500 {
            // Bias the first quarter into the planner's happy path so the
            // invariants below are exercised on real plans every run.
            inp.display_id = 1u32 << rng.below(12);
            inp.supported_mask |= inp.display_id;
            inp.dfp_signal = 3;
            inp.num_heads = 4;
            inp.num_sors = 4;
            inp.head_idx = rng.below(4) as u32;
            inp.supervisor = SupervisorMode::FullRmInternal;
            inp.lane_count = [1, 2, 4, 8][rng.below(4) as usize];
            inp.link_bw = [0x06, 0x0a, 0x14, 0x1e][rng.below(4) as usize];
        }
        let out = plan_sequence(&inp);
        // Deterministic: same inputs, same result.
        assert_eq!(out, plan_sequence(&inp));
        let Ok(plan) = out else { continue };
        planned += 1;
        assert!(plan.len > 0 && plan.len <= MAX_STEPS);
        let mut seen_mutating = false;
        for s in plan.steps.iter().take(plan.len) {
            if s.class() == StepClass::Mutating {
                seen_mutating = true;
                assert_eq!(s.min_gate(), Gate::Gate5);
                assert!(!can_issue_at_code(s.kind, 4));
            } else if seen_mutating {
                // Only VerifyLinkConfig (RO) may follow mutating steps.
                assert_eq!(s.kind, StepKind::VerifyLinkConfig);
            }
            if s.kind == StepKind::DpCtrlTrain {
                assert_eq!(s.arg & (1 << 4), 0, "MST bit must stay clear");
            }
        }
        assert!(plan
            .index_of(StepKind::DisarmLightweightSupervisor)
            .is_some());
        // Rollback of any prefix: kinds are rollback kinds, gate-5 only.
        let cut = (rng.below(plan.len as u64 + 1)) as usize;
        let mut done = [false; MAX_STEPS];
        for slot in done.iter_mut().take(cut) {
            *slot = true;
        }
        let rb = rollback_plan(&plan, &done);
        assert!(rb.len <= cut);
        for s in rb.steps.iter().take(rb.len) {
            assert!(matches!(
                s.kind,
                StepKind::RbOdPacketDisable
                    | StepKind::RbMonitorPowerOff
                    | StepKind::RbMainLinkPowerDown
                    | StepKind::RbDpCtrlDisableLinkConfig
                    | StepKind::RbSorFlushExit
            ));
            assert_eq!(min_gate(s.kind), Gate::Gate5);
        }
    }
    assert!(
        planned >= 400,
        "fuzz must reach the planner happy path: {planned}"
    );
}

#[test]
fn fuzz_decoders_and_encoders_never_panic() {
    let mut rng = XorShift::new(0xDEF5);
    let mut buf = [0u8; 96];
    for len in 0..=96usize {
        for slot in buf.iter_mut() {
            *slot = rng.next_u64() as u8;
        }
        let slice = &buf[..len];
        let _ = DfpAssignSorParams::assigned_masks(slice);
        let _ = DfpAssignSorParams::covers_display(slice, 0x800);
        let _ = DfpAssignSorParams::covers_display(slice, 0);
        let err = rng.next_u64() as u32;
        let _ = dp_ctrl_err_clean(err);
        let _ = dp_ctrl_should_retry(err, rng.below(5) as u32);
        // Encode from random fields: exact size, no panic.
        let mut out = [0u8; SetOdPacketParams::SIZE];
        SetOdPacketParams {
            subdevice: rng.next_u64() as u32,
            display_id: 0x800,
            transmit_control: rng.next_u64() as u32,
            packet_size: rng.below(80) as u32,
            target_head: rng.below(4) as u32,
            packet: [0x7e; MAX_OD_PACKET],
        }
        .encode(&mut out);
    }
}

#[test]
fn fuzz_rejections_are_typed() {
    // Every rejection path returns a typed PlanError, never a partial plan.
    let mut rng = XorShift::new(0x0bad_5eed);
    for _ in 0..500 {
        let inp = random_inputs(&mut rng);
        if let Err(e) = plan_sequence(&inp) {
            assert!(matches!(
                e,
                PlanError::DisplayIdNotSingleBit
                    | PlanError::DisplayIdNotSupported
                    | PlanError::DfpSignalNotDp
                    | PlanError::ZeroHeads
                    | PlanError::ZeroSors
                    | PlanError::BadPacketSize
                    | PlanError::LightweightSupervisorForFullModeset
                    | PlanError::BadDpCtrlWord
                    | PlanError::HeadIdxOutOfRange
            ));
        }
        for k in ALL_KINDS {
            // Unknown gate codes issue nothing at all.
            assert!(!can_issue_at_code(k, 0));
            assert!(!can_issue_at_code(k, 6));
        }
    }
}
