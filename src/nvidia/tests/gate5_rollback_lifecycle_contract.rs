use nv_win_core::gpu::display::evo_notifier::NotifierClass;
use nv_win_core::gpu::display::flip_completion_model::{
    finished_notifier_record, DdiEvent, FlipCompletionModel, FlipModelError, FlipOutcome,
    WaitVerdict, MAX_TRACKED_FLIPS, VIDPN_SOURCE_ID,
};
use nv_win_core::gpu::display::gate5_rollback_model::{
    plan_for_event, prefix_mask, simulate_rollback, ExternalEvent, ForwardStep, RollbackConfig,
    Terminal, UndoStep,
};
use nv_win_core::gpu::display::present_model::PresentFormat;
use nv_win_core::gpu::display::vblank_notify_model::ChainError;
use nv_win_core::gpu::power_lifecycle_model::LifecycleState;

const ADDR_A: u64 = 0x0050_0000;
const ADDR_B: u64 = 0x0060_0000;

fn accepted_flip_model() -> FlipCompletionModel {
    let mut model = FlipCompletionModel::new(2200, 1125, 1080);
    model.arm_head(0);
    model.set_head_running(0, true);
    model.step(DdiEvent::ControlInterrupt {
        source: VIDPN_SOURCE_ID,
        enable: true,
    });
    model
}

fn flip_event(source: u32, token: u64) -> DdiEvent {
    flip_event_at(source, token, ADDR_A)
}

fn flip_event_at(source: u32, token: u64, address: u64) -> DdiEvent {
    DdiEvent::SetVidPnSourceAddress {
        source,
        segment: 1,
        address,
        pitch_bytes: 7680,
        mode_change: false,
        flip_immediate: false,
        flip_token: token,
        format: PresentFormat::B8G8R8A8,
    }
}

/// Decode the documented `encode_state` last-seen PRESENT_COUNT field.
/// Each occupied flip record emits five u32s; each empty slot emits one,
/// then vsync/accepted/shed/stale-shed counters precede the observed
/// count (`u32::MAX` means None).
fn observed_proof_count(model: &FlipCompletionModel) -> Option<u8> {
    let mut bytes = [0u8; 128];
    let len = model.encode_state(&mut bytes);
    let occupied = model.flips().iter().flatten().count();
    let slot_words = MAX_TRACKED_FLIPS + occupied * 4;
    let offset = (slot_words + 4) * core::mem::size_of::<u32>();
    assert!(len >= offset + core::mem::size_of::<u32>());
    let field = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
    (field != u32::MAX).then_some(field as u8)
}

#[test]
fn accepted_head_proof_shed_then_tdr_closes_failed_honest_after_quiesce() {
    let mut model = accepted_flip_model();

    // A request refusal before acceptance creates no tracked token.
    let refused = model.step(flip_event(VIDPN_SOURCE_ID + 1, 1));
    assert_eq!(refused.error, Some(FlipModelError::BadSource));
    assert_eq!(model.flip_outcome(1), None);

    // The valid request is accepted by the DDI model and becomes
    // completable. A later failed proof is a shed, not a refusal.
    let accepted = model.step(flip_event(VIDPN_SOURCE_ID, 1));
    assert_eq!(accepted.error, None);
    assert_eq!(model.flip_outcome(1), Some(FlipOutcome::Completable));
    let shed = model.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: ADDR_A + 0x1000,
        notifier_class: NotifierClass::C67eWindow,
        notifier_words: finished_notifier_record(1),
    });
    assert_eq!(shed.error, None);
    assert_eq!(model.last_shed(), Some(ChainError::AddressMismatch));
    assert_eq!(model.flip_outcome(1), Some(FlipOutcome::Completable));
    // R2 shed-retry (landed a8e962d): the shed advances the observed
    // baseline to Some(1), but does NOT consume the accepted baseline.
    assert_eq!(observed_proof_count(&model), Some(1));
    assert_eq!(model.chain().last_flip_proof_count(), None);

    // Retry the newest observed record successfully for token 1, while
    // token 2 remains pending so TDR still exercises FailedHonest.
    let second = model.step(flip_event_at(VIDPN_SOURCE_ID, 2, ADDR_B));
    assert_eq!(second.error, None);
    assert_eq!(model.flip_outcome(2), Some(FlipOutcome::Completable));
    let retried = model.step(DdiEvent::HardwareVblank {
        head: 0,
        hw_address: ADDR_A,
        notifier_class: NotifierClass::C67eWindow,
        notifier_words: finished_notifier_record(1),
    });
    assert_eq!(retried.error, None);
    assert_eq!(model.flip_outcome(1), Some(FlipOutcome::CompletedNotified));
    assert_eq!(model.flip_outcome(2), Some(FlipOutcome::Completable));
    assert_eq!(observed_proof_count(&model), Some(1));
    assert_eq!(model.chain().last_flip_proof_count(), Some(1));

    let mask = prefix_mask(ForwardStep::COUNT);
    let plan = plan_for_event(
        ExternalEvent::TdrReset,
        mask,
        LifecycleState::RunningD0,
        false,
    );
    assert!(!plan.bad_transition);
    assert_eq!(plan.lifecycle_after, LifecycleState::TdrResetting);
    assert_eq!(plan.undo.get(0), Some(UndoStep::DisarmVblankChain));
    assert!(
        plan.undo.index_of(UndoStep::DisarmVblankChain).unwrap()
            < plan.undo.index_of(UndoStep::MaskInterrupts).unwrap()
    );
    assert!(
        plan.undo.index_of(UndoStep::BlankHead).unwrap()
            < plan.undo.index_of(UndoStep::ProveQuiesce).unwrap()
    );
    assert!(
        plan.undo.index_of(UndoStep::ProveQuiesce).unwrap()
            < plan.undo.index_of(UndoStep::TeardownEvoChannels).unwrap()
    );
    assert!(
        plan.undo.index_of(UndoStep::ProveQuiesce).unwrap()
            < plan.undo.index_of(UndoStep::SorDpPowerDown).unwrap(),
        "the trained SOR link is retained until scanout quiescence is proven"
    );
    assert!(plan.undo.contains(UndoStep::ClearLinkConfig));

    // CP-3 accepted-head failure closes through the TDR/proof-shed path,
    // never a post-acceptance refusal. Disarm fails the accepted wait
    // honestly, and re-arm starts a fresh notifier proof epoch.
    model.disarm();
    assert_eq!(model.flip_outcome(1), Some(FlipOutcome::CompletedNotified));
    assert_eq!(model.flip_outcome(2), Some(FlipOutcome::FailedHonest));
    assert_eq!(
        model.wait_verdict(),
        WaitVerdict::AbandonedOnReset { failed: 1 }
    );
    assert_eq!(observed_proof_count(&model), Some(1));
    assert_eq!(model.chain().last_flip_proof_count(), Some(1));
    model.arm_head(0);
    assert_eq!(observed_proof_count(&model), None);
    assert_eq!(model.chain().last_flip_proof_count(), None);
    assert_eq!(model.flip_outcome(2), Some(FlipOutcome::FailedHonest));

    // The rollback simulator confirms no vblank survives the complete
    // TDR unwind. The publisher-ack type itself is integrated after the
    // corrected G5-5 submit_with_head contract lands.
    let report = simulate_rollback(mask, None, &RollbackConfig::clean());
    assert_eq!(report.terminal, Terminal::Clean);
    assert_eq!(report.vblank_at_seal, 0);
}

#[test]
fn tdr_plan_prefix_rules_cover_every_forward_step() {
    let full = prefix_mask(ForwardStep::COUNT);
    let d3 = plan_for_event(
        ExternalEvent::PowerD3,
        full,
        LifecycleState::RunningD0,
        true,
    );
    assert_eq!(d3.lifecycle_after, LifecycleState::TransitioningD3);
    assert!(d3.head_saved_for_resume);
    assert!(d3.undo.contains(UndoStep::BlankHead));
    assert!(!d3.undo.contains(UndoStep::SorDpPowerDown));
    assert!(!d3.undo.contains(UndoStep::ClearLinkConfig));
    assert!(!d3.undo.contains(UndoStep::TeardownEvoChannels));

    for (event, lifecycle) in [
        (ExternalEvent::StopDevice, LifecycleState::Stopping),
        (ExternalEvent::RemoveDevice, LifecycleState::Stopping),
    ] {
        let stop = plan_for_event(event, full, LifecycleState::RunningD0, false);
        assert_eq!(stop.lifecycle_after, lifecycle);
        assert!(stop.undo.contains(UndoStep::DisarmVblankChain));
        assert!(stop.undo.contains(UndoStep::SorDpPowerDown));
        assert!(stop.undo.contains(UndoStep::SealJournal));
    }

    for completed in 0..=ForwardStep::COUNT {
        let mask = prefix_mask(completed);
        let plan = plan_for_event(
            ExternalEvent::TdrReset,
            mask,
            LifecycleState::RunningD0,
            false,
        );
        assert!(!plan.bad_transition, "completed forward steps={completed}");
        assert_eq!(
            plan.undo.contains(UndoStep::DisarmVblankChain),
            completed > ForwardStep::ArmHead.index(),
            "completed forward steps={completed}"
        );
        assert_eq!(
            plan.undo.contains(UndoStep::ProveQuiesce),
            completed > ForwardStep::PublishCore.index(),
            "completed forward steps={completed}"
        );
        if completed > ForwardStep::PublishCore.index() {
            assert!(
                plan.undo.index_of(UndoStep::ProveQuiesce).unwrap()
                    < plan.undo.index_of(UndoStep::TeardownEvoChannels).unwrap(),
                "completed forward steps={completed}"
            );
        }
    }
}
