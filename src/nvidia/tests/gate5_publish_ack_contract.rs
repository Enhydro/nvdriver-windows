//! [V] G5-2 publisher/CP-3 contract composed with the corrected G5-5 API.
//! The publisher model is pure; it performs no BAR, ring, DMA, WDDM, VM,
//! or hardware operations.

use nv_win_core::gpu::display::evo_notifier::NOTIFIER_DWORDS;
use nv_win_core::gpu::display::evo_publish_ack::{
    ack_action, AppendReceipt, EvoPublishAck, PublishAckAction, PublishAckError, PublishEvent,
    PublishOutcome, PublishReceipt, PutOrder, PutReceipt, DEFAULT_GET_READ_CEILING_PER_CHANNEL,
};
use nv_win_core::gpu::display::flip_chain_model::{
    CompletionKind, FlipChain, FlipChainOutcome, FlipSubmit, FlipTiming, HardwareVblank,
    ProgramState, SyncMode,
};
use nv_win_core::gpu::display::present_model::PresentFormat;
use nv_win_core::gpu::display::scanout_backing::ScanoutBacking;
use nv_win_core::gpu::display::vblank_notify_model::{PresentCountEpoch, VblankNotifyChain};

const ADDRESS: u64 = 0x1_0000_0000;
const PITCH: u32 = 7680;
const FINISHED: [u32; NOTIFIER_DWORDS] = [0x8000_0001, 0, 1, 1];

fn setup_chain() -> (FlipChain, u64) {
    let timing = FlipTiming {
        active_width: 1920,
        active_height: 1080,
        htotal: 2200,
        vtotal: 1125,
        vactive: 1080,
        pixel_clock_khz: 148_500,
    };
    let mut chain = FlipChain::new(0, 2, timing).unwrap();
    for buffer in 0..2 {
        chain
            .register_buffer(
                buffer,
                ScanoutBacking {
                    alloc_id: 1 + buffer as u64,
                    gpu_va: ADDRESS + buffer as u64 * 0x0100_0000,
                    pa: 0x20_0000 + buffer as u64 * 0x0100_0000,
                    size_bytes: 8_294_400,
                    pitch_bytes: PITCH,
                    format: PresentFormat::B8G8R8A8,
                },
            )
            .unwrap();
        chain.note_buffer_resident(buffer, true).unwrap();
    }
    let staged = chain
        .submit_with_head(FlipSubmit {
            buffer: 0,
            address: ADDRESS,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
            sync: SyncMode::VsyncLocked,
        })
        .unwrap();
    assert!(staged.became_head);
    (chain, staged.token)
}

fn arm() -> VblankNotifyChain {
    let mut chain = VblankNotifyChain::new(0, 2200, 1125, 1080);
    chain.note_notifier_rearmed();
    chain
}

fn publish_finish_and_ack(chain: &mut FlipChain, token: u64, seq: &mut EvoPublishAck) {
    seq.note_rearmed().unwrap();
    assert_eq!(
        seq.publish_pair(&[1, 2], &[3, 4]),
        Ok(PublishOutcome::InProgress)
    );
    assert_eq!(
        seq.note_program_accepted(chain, token),
        Err(PublishAckError::WrongPhase),
        "published PUT pair is not ackable until GET sampling and both FINISHED records"
    );
    assert_eq!(chain.program_state(token), Some(ProgramState::Unprogrammed));
    assert_eq!(seq.appended_dwords(), (2, 2));
    assert_eq!(
        seq.sample_gets(4, 4, true, true),
        Ok(PublishOutcome::InProgress)
    );
    assert_eq!(
        seq.note_program_accepted(chain, token),
        Err(PublishAckError::WrongPhase),
        "GET catch-up alone cannot ack before both FINISHED records"
    );
    let mut epoch = PresentCountEpoch::new();
    assert_eq!(
        seq.observe_finished_records(&FINISHED, &FINISHED, &mut epoch),
        Ok(PublishOutcome::InProgress)
    );
    assert_eq!(
        seq.note_program_accepted(chain, token),
        Ok(PublishOutcome::Accepted)
    );
}

#[test]
fn accepted_ack_follows_rearm_append_put_pair_bounded_gets_and_both_finished_records() {
    let (mut chain, token) = setup_chain();
    let _notifier_chain = arm();
    let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
    publish_finish_and_ack(&mut chain, token, &mut seq);

    assert_eq!(chain.program_state(token), Some(ProgramState::Accepted));
    let trace = seq.trace();
    let events: Vec<_> = trace.events[..trace.len]
        .iter()
        .map(|event| event.unwrap())
        .collect();
    assert_eq!(
        events,
        [
            PublishEvent::Rearm,
            PublishEvent::AppendCore,
            PublishEvent::AppendWindow,
            PublishEvent::PutCore,
            PublishEvent::PutWindow,
            PublishEvent::SampleCoreGets,
            PublishEvent::SampleWindowGets,
            PublishEvent::CoreFinished,
            PublishEvent::WindowFinished,
            PublishEvent::Ack,
        ]
    );
    let core_put = events
        .iter()
        .position(|event| *event == PublishEvent::PutCore)
        .unwrap();
    let window_put = events
        .iter()
        .position(|event| *event == PublishEvent::PutWindow)
        .unwrap();
    assert_eq!(window_put, core_put + 1, "no GET/wait between PUTs");
}

#[test]
fn get_budget_exhaustion_and_get_lag_never_ack_or_refuse() {
    for (core_reads, caught_up, expected) in [
        (4, false, PublishOutcome::PutUncertain),
        (
            DEFAULT_GET_READ_CEILING_PER_CHANNEL + 1,
            false,
            PublishOutcome::HoldForQuiescence,
        ),
    ] {
        let (mut chain, token) = setup_chain();
        let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
        seq.note_rearmed().unwrap();
        seq.publish_pair(&[1], &[2]).unwrap();
        assert_eq!(
            seq.sample_gets(core_reads, 0, caught_up, true),
            Ok(expected)
        );
        assert_eq!(seq.outcome(), Some(expected));
        assert_eq!(
            seq.note_program_accepted(&mut chain, token),
            Err(PublishAckError::WrongPhase)
        );
        assert_eq!(
            seq.note_program_refused(&mut chain, token, 1),
            Err(PublishAckError::WrongPhase)
        );
        assert_eq!(chain.program_state(token), Some(ProgramState::Unprogrammed));
    }
}

#[test]
fn missing_or_malformed_finished_records_hold_without_ack() {
    for (core, window) in [
        ([0; NOTIFIER_DWORDS], FINISHED),
        (FINISHED, [0xc000_0000; NOTIFIER_DWORDS]),
    ] {
        let (mut chain, token) = setup_chain();
        let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
        seq.note_rearmed().unwrap();
        seq.publish_pair(&[1], &[2]).unwrap();
        seq.sample_gets(1, 1, true, true).unwrap();
        let mut epoch = PresentCountEpoch::new();
        assert_eq!(
            seq.observe_finished_records(&core, &window, &mut epoch),
            Ok(PublishOutcome::HoldForQuiescence)
        );
        assert_eq!(
            seq.note_program_accepted(&mut chain, token),
            Err(PublishAckError::WrongPhase)
        );
        assert_eq!(chain.program_state(token), Some(ProgramState::Unprogrammed));
    }
}

#[test]
fn finished_records_cannot_be_observed_before_get_sampling() {
    let (chain, token) = setup_chain();
    let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
    seq.note_rearmed().unwrap();
    seq.publish_pair(&[1], &[2]).unwrap();

    let mut epoch = PresentCountEpoch::new();
    assert_eq!(
        seq.observe_finished_records(&FINISHED, &FINISHED, &mut epoch),
        Err(PublishAckError::WrongPhase)
    );
    assert_eq!(chain.program_state(token), Some(ProgramState::Unprogrammed));
}

#[test]
fn not_published_may_refuse_but_put_uncertainty_cannot() {
    let (mut chain, token) = setup_chain();
    let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
    seq.note_rearmed().unwrap();
    assert_eq!(
        seq.publish_pair(&[], &[1]),
        Ok(PublishOutcome::NotPublished)
    );
    seq.note_program_refused(&mut chain, token, 1).unwrap();
    assert_eq!(chain.program_state(token), None);

    let (mut chain, token) = setup_chain();
    let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
    seq.note_rearmed().unwrap();
    seq.publish_pair(&[1], &[2]).unwrap();
    seq.sample_gets(1, 1, false, true).unwrap();
    assert_eq!(
        seq.note_program_refused(&mut chain, token, 1),
        Err(PublishAckError::WrongPhase)
    );
    assert_eq!(chain.program_state(token), Some(ProgramState::Unprogrammed));
}

#[test]
fn zero_get_ceiling_is_rejected() {
    assert_eq!(
        EvoPublishAck::new(0),
        Err(PublishAckError::InvalidGetCeiling)
    );
}

#[test]
fn ack_action_classifies_every_outcome() {
    // [V] Hold-branch groundwork: Accepted (both FINISHED sampled)
    // -> sample+ack; NotPublished -> refusal consumed; uncertain /
    // quiescence / in-progress -> retain PendingAck (no ack, no
    // refusal) until a later pass classifies them.
    assert_eq!(
        ack_action(PublishOutcome::Accepted),
        PublishAckAction::SampleAndAck
    );
    assert_eq!(
        ack_action(PublishOutcome::NotPublished),
        PublishAckAction::ConsumeRefusal
    );
    assert_eq!(
        ack_action(PublishOutcome::PutUncertain),
        PublishAckAction::HoldRetainPendingAck
    );
    assert_eq!(
        ack_action(PublishOutcome::HoldForQuiescence),
        PublishAckAction::HoldRetainPendingAck
    );
    assert_eq!(
        ack_action(PublishOutcome::InProgress),
        PublishAckAction::HoldRetainPendingAck
    );
}

#[test]
fn hold_receipts_retain_pending_and_never_ack_or_refuse() {
    // [V] FLIP-5 receipt classification extension: partial/ambiguous append
    // and first-PUT-only receipts hold or are uncertain; none can ack or
    // CP-3 refuse, and the chain token stays Unprogrammed.
    let cases = [
        (
            PublishReceipt {
                core_append: AppendReceipt::Partial(1),
                window_append: AppendReceipt::NotAttempted,
                core_put: PutReceipt::NotAttempted,
                window_put: PutReceipt::NotAttempted,
                put_order: PutOrder::NotAttempted,
            },
            PublishOutcome::HoldForQuiescence,
        ),
        (
            PublishReceipt {
                core_append: AppendReceipt::Ambiguous,
                window_append: AppendReceipt::NotAttempted,
                core_put: PutReceipt::NotAttempted,
                window_put: PutReceipt::NotAttempted,
                put_order: PutOrder::NotAttempted,
            },
            PublishOutcome::HoldForQuiescence,
        ),
        (
            PublishReceipt {
                core_append: AppendReceipt::Complete,
                window_append: AppendReceipt::Complete,
                core_put: PutReceipt::Issued,
                window_put: PutReceipt::NotAttempted,
                put_order: PutOrder::CoreOnly,
            },
            PublishOutcome::PutUncertain,
        ),
    ];
    for (receipt, expected) in cases {
        let (mut chain, token) = setup_chain();
        let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
        seq.note_rearmed().unwrap();
        assert_eq!(
            seq.publish_pair_with_receipt(&[1, 2], &[3, 4], receipt),
            Ok(expected)
        );
        assert_eq!(ack_action(expected), PublishAckAction::HoldRetainPendingAck);
        assert_eq!(
            seq.note_program_accepted(&mut chain, token),
            Err(PublishAckError::WrongPhase)
        );
        assert_eq!(
            seq.note_program_refused(&mut chain, token, 1),
            Err(PublishAckError::WrongPhase)
        );
        assert_eq!(chain.program_state(token), Some(ProgramState::Unprogrammed));
        assert_eq!(chain.counters().flipped, 0);
        assert_eq!(chain.counters().cancelled, 0);
    }
}

fn count_flipped(batch: &nv_win_core::gpu::display::flip_chain_model::FlipChainBatch) -> usize {
    let mut count = 0usize;
    let mut i = 0usize;
    while i < batch.len {
        if let Some(FlipChainOutcome::Complete(c)) = batch.get(i) {
            if c.kind == CompletionKind::Flipped {
                count += 1;
            }
        }
        i += 1;
    }
    count
}

#[test]
fn fake_executor_accepted_flips_once_refusal_cancels_and_uncertain_retains() {
    // Accepted fake publication -> sample/ack -> one Flipped completion.
    let (mut chain, token) = setup_chain();
    let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
    publish_finish_and_ack(&mut chain, token, &mut seq);
    let batch = chain
        .on_hardware_vblank(HardwareVblank {
            ts_ns: 1_000_000,
            vsync_boundary: true,
            proven_address: ADDRESS,
        })
        .unwrap();
    assert_eq!(
        count_flipped(&batch),
        1,
        "accepted token flips exactly once"
    );
    assert_eq!(chain.counters().flipped, 1);
    let next = chain
        .on_hardware_vblank(HardwareVblank {
            ts_ns: 2_000_000,
            vsync_boundary: true,
            proven_address: ADDRESS,
        })
        .unwrap();
    assert_eq!(count_flipped(&next), 0, "no second Flipped emission");

    // NotPublished refusal -> token retires Cancelled, never Flipped.
    let (mut chain, token) = setup_chain();
    let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
    seq.note_rearmed().unwrap();
    assert_eq!(
        seq.publish_pair(&[], &[1]),
        Ok(PublishOutcome::NotPublished)
    );
    seq.note_program_refused(&mut chain, token, 1).unwrap();
    assert_eq!(chain.program_state(token), None);
    assert_eq!(chain.counters().cancelled, 1);
    assert_eq!(chain.counters().flipped, 0);

    // PutUncertain -> retained Unprogrammed, no ack/refusal, proof sheds.
    let (mut chain, token) = setup_chain();
    let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
    seq.note_rearmed().unwrap();
    let receipt = PublishReceipt {
        core_append: AppendReceipt::Complete,
        window_append: AppendReceipt::Complete,
        core_put: PutReceipt::Issued,
        window_put: PutReceipt::NotAttempted,
        put_order: PutOrder::CoreOnly,
    };
    assert_eq!(
        seq.publish_pair_with_receipt(&[1, 2], &[3, 4], receipt),
        Ok(PublishOutcome::PutUncertain)
    );
    assert_eq!(
        seq.note_program_accepted(&mut chain, token),
        Err(PublishAckError::WrongPhase)
    );
    assert_eq!(
        seq.note_program_refused(&mut chain, token, 1),
        Err(PublishAckError::WrongPhase)
    );
    assert_eq!(chain.program_state(token), Some(ProgramState::Unprogrammed));
    let batch = chain
        .on_hardware_vblank(HardwareVblank {
            ts_ns: 1_000_000,
            vsync_boundary: true,
            proven_address: ADDRESS,
        })
        .unwrap();
    assert_eq!(count_flipped(&batch), 0, "uncertain program never flips");
    assert_eq!(chain.counters().unacked_program_shed, 1);
}
