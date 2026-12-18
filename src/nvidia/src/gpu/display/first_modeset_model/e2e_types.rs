use crate::gpu::display::dp_train_sequence::TrainConfig;
use crate::gpu::display::evo_core::Generation;
use crate::gpu::display::gate5_rollback_model;
use crate::gpu::display::gate5_rollback_model::ForwardFailure;
use crate::gpu::display::gate5_rollback_model::ForwardStep;
use crate::gpu::display::gate5_rollback_model::RollbackConfig;

/// E2E stage that failed (failure-injection points for the full ladder).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum E2eStage {
    Aux,
    RmTrain,
    MethodEncode,
    ScanoutBind,
    HwVblank,
    FlipLatch,
    /// hw_gate denied before any mutating stage (G5-6b step 0).
    HwGateDeny,
}

/// Terminal full-ladder outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum E2eOutcome {
    Complete,
    Failed { stage: E2eStage },
}

/// Full-ladder e2e report on the REAL G5 builders: AUX probe -> RM
/// source-side training sequence (G5-3) -> EVO method stream (G5-2) ->
/// scanout bind/session (G5-5) -> hardware vblank flip (G5-4), with
/// G5-6 rollback on any failure.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FullLadderReport {
    pub outcome: E2eOutcome,
    pub aux_probe_ok: bool,
    pub rm_plan_len: usize,
    pub rm_train_step_idx: Option<usize>,
    pub trained: Option<TrainConfig>,
    pub owner_dwords: usize,
    pub core_dwords: usize,
    pub window_dwords: usize,
    pub updates_finished: Option<bool>,
    pub notify_ops: usize,
    pub flip_completed: bool,
    /// DP_CONFIG_STREAM computed words (0 until the stream stage runs).
    pub stream_watermark: u32,
    pub stream_hblank_sym: u32,
    pub stream_vblank_sym: u32,
    /// G5-6 forward-step prefix completed at return (gate bit first).
    pub completed_mask: u16,
    pub rollback: Option<gate5_rollback_model::RollbackReport>,
    /// hw_gate is deny again after the run (never opened, or G5-6
    /// rollback ran ReturnGateDeny).
    pub gate_deny_after: bool,
}

pub(super) fn prefix_with(mask: u16, step: ForwardStep) -> u16 {
    mask | step.bit()
}

pub(super) struct E2ePartial {
    pub(super) aux_ok: bool,
    pub(super) rm_plan_len: usize,
    pub(super) rm_idx: Option<usize>,
    pub(super) trained: Option<TrainConfig>,
    pub(super) owner: usize,
    pub(super) core: usize,
    pub(super) window: usize,
    pub(super) finished: Option<bool>,
}

pub(super) fn e2e_fail(
    stage: E2eStage,
    failed_step: ForwardStep,
    prefix: u16,
    partial: E2ePartial,
) -> FullLadderReport {
    let E2ePartial {
        aux_ok,
        rm_plan_len,
        rm_idx,
        trained,
        owner,
        core,
        window,
        finished,
    } = partial;
    let rollback = gate5_rollback_model::simulate_rollback(
        prefix,
        Some(ForwardFailure::FailedAt(failed_step)),
        &RollbackConfig::clean(),
    );
    let gate_deny_after = if prefix & ForwardStep::HwGateAllow.bit() != 0 {
        rollback.gate_returns_deny
    } else {
        true // gate was never opened this run: still deny-by-default
    };
    FullLadderReport {
        outcome: E2eOutcome::Failed { stage },
        aux_probe_ok: aux_ok,
        rm_plan_len,
        rm_train_step_idx: rm_idx,
        trained,
        owner_dwords: owner,
        core_dwords: core,
        window_dwords: window,
        updates_finished: finished,
        notify_ops: 0,
        flip_completed: false,
        stream_watermark: 0,
        stream_hblank_sym: 0,
        stream_vblank_sym: 0,
        completed_mask: prefix,
        rollback: Some(rollback),
        gate_deny_after,
    }
}

pub(super) fn arch_for_bind(generation: Generation) -> crate::gpu::vram_vaspace_model::ScanoutArch {
    match generation {
        Generation::Ampere => crate::gpu::vram_vaspace_model::ScanoutArch::Ampere,
        Generation::Blackwell => crate::gpu::vram_vaspace_model::ScanoutArch::Blackwell,
    }
}
