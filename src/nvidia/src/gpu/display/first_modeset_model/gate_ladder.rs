use super::config::{AbortReason, ModesetConfig, Outcome};
use super::report::{rate_code, step, ModesetReport};
use super::run_modeset::run_inner;
use super::sink::{canonical_panel_edid, ScriptedSink};
use super::trace::Trace;
use super::types::{Stage, StepTag, TraceAction, GATE4A_SLOT, GATE_SLOT};
use crate::gpu::display::dp_train_sequence::TrainConfig;
use crate::gpu::display::present_model::FlipRequest;
use crate::gpu::display::present_model::InterruptKind;
use crate::gpu::display::present_model::PresentFormat;
use crate::gpu::display::vblank_notify_model::NotifyOp;
use crate::gpu::display::vblank_notify_model::VblankNotifyChain;
use crate::hw_gate;
use crate::hw_gate::GateDecision;
use crate::hw_gate::GateInputs;

/// Deny-by-default proof for one gate slot: with no opt-in supplied,
/// `hw_gate::evaluate_gate` denies every requested gate and kick count
/// (the KMD opt-in flag is the only way out, and it is absent here).
pub const fn gate_default_denies(requested_gate: u8, boot_kicks: u32) -> bool {
    let result = hw_gate::evaluate_gate(&GateInputs {
        opt_in_present: false,
        boot_kicks,
        prev_boot_abrupt: false,
        ack_crash: false,
        requested_gate,
    });
    matches!(result.decision, GateDecision::Deny(_))
}

/// Terminal gate-ladder outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LadderOutcome {
    Complete,
    Gate4aFailed { reason: AbortReason },
    Gate5Failed { stage: Stage, reason: AbortReason },
}

/// Explicit gate-ladder report: gate 4a (AUX training only) then gate 5
/// (full EVO modeset), plus the hardware-vsync source proof. `trace`
/// holds only ladder rows; each gate's own report carries its trace.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GateLadderReport {
    pub outcome: LadderOutcome,
    pub trace: Trace,
    pub gate4a_default_deny: bool,
    pub gate5_default_deny: bool,
    pub gate4a: ModesetReport,
    pub gate5: Option<ModesetReport>,
    pub trained: Option<TrainConfig>,
    /// True when the gate-4a trace contains no EVO action at all
    /// (display state untouched by a training-only run).
    pub gate4a_display_untouched: bool,
    /// NotifyInterrupt ops emitted before any head was armed (must be 0:
    /// the hardware chain is the only CRTC_VSYNC source after gate 5).
    pub vsync_before_head_ops: usize,
    /// NotifyInterrupt ops from the first hardware vblank after arming.
    pub vsync_after_head_ops: usize,
}

fn trace_has_evo(trace: &Trace) -> bool {
    let evo_actions = [
        TraceAction::EvoValidateClasses,
        TraceAction::EvoAllocRootCaps,
        TraceAction::EvoRegisterPushBuffers,
        TraceAction::EvoAllocChannels,
        TraceAction::EvoArmNotifiers,
        TraceAction::EvoPlanScanout,
        TraceAction::EvoPublishCoreInterlocked,
        TraceAction::EvoPublishWindowInterlocked,
    ];
    let mut found = false;
    let mut i = 0;
    while i < evo_actions.len() {
        if let Some(a) = evo_actions.get(i) {
            if trace.contains(*a) {
                found = true;
            }
        }
        i += 1;
    }
    found
}

/// Run the explicit ladder: deny-by-default gate proofs, gate 4a
/// training-only (fails closed, display untouched, zero EVO), then —
/// only when training read back trained+aligned with payload fit —
/// gate 5, then the hardware-vblank notify chain proof (software ticks
/// ignored, no notify before the head is armed).
pub fn run_gate_ladder(cfg: &ModesetConfig, sink: &ScriptedSink) -> GateLadderReport {
    let mut edid = [0u8; 128];
    canonical_panel_edid(&mut edid);
    run_gate_ladder_with_edid(cfg, sink, &edid)
}

/// Gate ladder against a caller-supplied EDID buffer.
pub fn run_gate_ladder_with_edid(
    cfg: &ModesetConfig,
    sink: &ScriptedSink,
    edid_bytes: &[u8],
) -> GateLadderReport {
    let mut trace = Trace::empty();
    let gate4a_default_deny = gate_default_denies(GATE4A_SLOT, cfg.boot_kicks);
    let gate5_default_deny = gate_default_denies(GATE_SLOT, cfg.boot_kicks);
    step(
        &mut trace,
        Stage::GateLadder,
        TraceAction::HwGateEvaluate,
        StepTag::Decision,
        u32::from(GATE4A_SLOT),
        u32::from(gate4a_default_deny),
    );
    step(
        &mut trace,
        Stage::GateLadder,
        TraceAction::HwGateEvaluate,
        StepTag::Decision,
        u32::from(GATE_SLOT),
        u32::from(gate5_default_deny),
    );
    step(
        &mut trace,
        Stage::GateLadder,
        TraceAction::Gate4aBegin,
        StepTag::Decision,
        u32::from(GATE4A_SLOT),
        0,
    );

    // Hardware-vsync chain, unarmed: a software tick is frozen and a
    // hardware vblank fails closed — zero notifies before the head runs.
    let head8 = u8::try_from(cfg.head).unwrap_or(0);
    let mut chain = VblankNotifyChain::new(cfg.display_id, 2200, 1125, 1080);
    let frozen = chain.software_tick();
    step(
        &mut trace,
        Stage::GateLadder,
        TraceAction::SoftwareTickIgnored,
        StepTag::ReadOnly,
        frozen.0,
        0,
    );
    let vsync_before_head_ops = match chain.hardware_vblank(head8) {
        Ok(plan) => count_notify_ops(&plan),
        Err(_) => 0,
    };

    let gate4a = run_inner(cfg, sink, edid_bytes, true);
    let untouched = !trace_has_evo(&gate4a.trace);
    let trained_ok = gate4a.complete() && gate4a.stopped_after_training && gate4a.trained.is_some();
    if !trained_ok {
        let reason = match gate4a.outcome {
            Outcome::Aborted { reason, .. } => reason,
            Outcome::Complete => AbortReason::TrainingExhausted,
        };
        return GateLadderReport {
            outcome: LadderOutcome::Gate4aFailed { reason },
            trace,
            gate4a_default_deny,
            gate5_default_deny,
            gate4a,
            gate5: None,
            trained: None,
            gate4a_display_untouched: untouched,
            vsync_before_head_ops,
            vsync_after_head_ops: 0,
        };
    }
    let trained = gate4a.trained;
    step(
        &mut trace,
        Stage::GateLadder,
        TraceAction::Gate4aTrained,
        StepTag::Decision,
        match trained {
            Some(c) => (rate_code(c.rate) << 8) | u32::from(c.lanes),
            None => 0,
        },
        1,
    );
    step(
        &mut trace,
        Stage::GateLadder,
        TraceAction::Gate5Begin,
        StepTag::Decision,
        u32::from(GATE_SLOT),
        0,
    );
    let gate5 = run_inner(cfg, sink, edid_bytes, false);

    // Only a completed gate 5 arms the head; the rehearsal then
    // observes the head AWAKE (running) so the first real hardware
    // vblank is the sole CRTC_VSYNC source.
    let mut vsync_after_head_ops = 0usize;
    if gate5.complete()
        && chain.arm_head(head8).is_ok()
        && chain.set_head_running(head8, true).is_ok()
    {
        step(
            &mut trace,
            Stage::GateLadder,
            TraceAction::HeadArm,
            StepTag::Mutating,
            u32::from(head8),
            1,
        );
        chain.control_interrupt(InterruptKind::CrtcVsync, true);
        let queued = chain
            .queue_flip(FlipRequest {
                present_id: cfg.present_id,
                address: cfg.surface_gpu_va,
                segment: 0,
                pitch_bytes: cfg.surface_pitch_bytes,
                format: PresentFormat::X8R8G8B8,
            })
            .is_ok();
        if queued {
            if let Ok(plan) = chain.hardware_vblank(head8) {
                vsync_after_head_ops = count_notify_ops(&plan);
                step(
                    &mut trace,
                    Stage::GateLadder,
                    TraceAction::HardwareVblankNotify,
                    StepTag::Mutating,
                    vsync_after_head_ops as u32,
                    1,
                );
            }
        }
    }

    let outcome = if gate5.complete() {
        LadderOutcome::Complete
    } else {
        match gate5.outcome {
            Outcome::Aborted { stage, reason } => LadderOutcome::Gate5Failed { stage, reason },
            Outcome::Complete => LadderOutcome::Gate5Failed {
                stage: Stage::GateLadder,
                reason: AbortReason::TrainingExhausted,
            },
        }
    };
    GateLadderReport {
        outcome,
        trace,
        gate4a_default_deny,
        gate5_default_deny,
        gate4a,
        gate5: Some(gate5),
        trained,
        gate4a_display_untouched: untouched,
        vsync_before_head_ops,
        vsync_after_head_ops,
    }
}

pub(super) fn count_notify_ops(
    plan: &crate::gpu::display::vblank_notify_model::NotifyPlan,
) -> usize {
    let mut n = 0usize;
    let mut i = 0;
    while i < plan.len {
        if let Some(Some(NotifyOp::NotifyInterrupt { .. })) = plan.ops.get(i) {
            n += 1;
        }
        i += 1;
    }
    n
}
