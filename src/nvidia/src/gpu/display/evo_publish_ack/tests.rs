//! Focused behavioral tests for the EVO publish/ack ordering model (`[A]`/`[V]` offline).

use super::super::flip_chain_model::{FlipChain, FlipSubmit, FlipTiming, ProgramState, SyncMode};
use super::super::present_model::PresentFormat;
use super::super::scanout_backing::ScanoutBacking;
use super::*;

const ADDRESS: u64 = 0x1_0000_0000;
const PITCH: u32 = 7680;
const FINISHED: [u32; NOTIFIER_DWORDS] = [0x8000_0001, 0, 1, 1];
const NOT_FINISHED: [u32; NOTIFIER_DWORDS] = [0, 0, 0, 0];

fn staged_chain() -> (FlipChain, u64) {
    let timing = FlipTiming {
        active_width: 1920,
        active_height: 1080,
        htotal: 2200,
        vtotal: 1125,
        vactive: 1080,
        pixel_clock_khz: 148_500,
    };
    let mut chain = FlipChain::new(0, 2, timing).unwrap();
    chain
        .register_buffer(
            0,
            ScanoutBacking {
                alloc_id: 1,
                gpu_va: ADDRESS,
                pa: 0x20_0000,
                size_bytes: 8_294_400,
                pitch_bytes: PITCH,
                format: PresentFormat::B8G8R8A8,
            },
        )
        .unwrap();
    chain.note_buffer_resident(0, true).unwrap();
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
    (chain, staged.token)
}

#[test]
fn ack_action_maps_every_outcome() {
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
fn constructor_and_phase_ordering_fail_closed() {
    assert_eq!(
        EvoPublishAck::new(0),
        Err(PublishAckError::InvalidGetCeiling)
    );
    let mut seq = EvoPublishAck::new(1).unwrap();
    assert_eq!(
        seq.publish_pair(&[1], &[2]),
        Err(PublishAckError::WrongPhase)
    );
    assert_eq!(
        seq.sample_gets(0, 0, true, true),
        Err(PublishAckError::WrongPhase)
    );
    assert_eq!(
        seq.observe_finished_records(&FINISHED, &FINISHED),
        Err(PublishAckError::WrongPhase)
    );
    assert_eq!(seq.outcome(), None);
    assert_eq!(seq.note_rearmed(), Ok(()));
    assert_eq!(seq.note_rearmed(), Err(PublishAckError::WrongPhase));
    assert_eq!(seq.trace().len, 1);
}

#[test]
fn empty_stream_is_refused_and_retires_chain_token_without_writes() {
    let (mut chain, token) = staged_chain();
    let mut seq = EvoPublishAck::new(4).unwrap();
    seq.note_rearmed().unwrap();
    assert_eq!(seq.publish_pair(&[], &[]), Ok(PublishOutcome::NotPublished));
    assert_eq!(seq.appended_dwords(), (0, 0));
    assert_eq!(seq.trace().len, 1);
    assert_eq!(seq.outcome(), Some(PublishOutcome::NotPublished));
    assert_eq!(seq.note_program_refused(&mut chain, token, 123), Ok(()));
    assert_eq!(chain.program_state(token), None);
}

#[test]
fn receipt_classification_holds_partial_and_uncertain_put_states() {
    let mut partial = EvoPublishAck::new(2).unwrap();
    partial.note_rearmed().unwrap();
    let receipt = PublishReceipt {
        core_append: AppendReceipt::Partial(2),
        window_append: AppendReceipt::NotAttempted,
        core_put: PutReceipt::NotAttempted,
        window_put: PutReceipt::NotAttempted,
        put_order: PutOrder::NotAttempted,
    };
    assert_eq!(
        partial.publish_pair_with_receipt(&[1, 2, 3], &[4], receipt),
        Ok(PublishOutcome::HoldForQuiescence)
    );
    assert_eq!(partial.appended_dwords(), (2, 0));
    assert_eq!(partial.outcome(), Some(PublishOutcome::HoldForQuiescence));
    let trace = partial.trace();
    assert_eq!(trace.len, 2);
    assert_eq!(trace.events[0], Some(PublishEvent::Rearm));
    assert_eq!(trace.events[1], Some(PublishEvent::AppendCore));

    let mut ambiguous = EvoPublishAck::new(2).unwrap();
    ambiguous.note_rearmed().unwrap();
    let receipt = PublishReceipt {
        core_append: AppendReceipt::Ambiguous,
        ..PublishReceipt::NO_WRITES
    };
    assert_eq!(
        ambiguous.publish_pair_with_receipt(&[1], &[2], receipt),
        Ok(PublishOutcome::HoldForQuiescence)
    );
    assert_eq!(ambiguous.appended_dwords(), (0, 0));

    let mut wrong_order = EvoPublishAck::new(2).unwrap();
    wrong_order.note_rearmed().unwrap();
    let receipt = PublishReceipt {
        core_append: AppendReceipt::Complete,
        window_append: AppendReceipt::Complete,
        core_put: PutReceipt::Issued,
        window_put: PutReceipt::Issued,
        put_order: PutOrder::WindowThenCore,
    };
    assert_eq!(
        wrong_order.publish_pair_with_receipt(&[1], &[2], receipt),
        Ok(PublishOutcome::PutUncertain)
    );
    assert_eq!(wrong_order.appended_dwords(), (1, 1));
    assert_eq!(wrong_order.outcome(), Some(PublishOutcome::PutUncertain));
    assert_eq!(wrong_order.trace().len, 5);

    let mut put_after_partial = EvoPublishAck::new(2).unwrap();
    put_after_partial.note_rearmed().unwrap();
    let receipt = PublishReceipt {
        core_append: AppendReceipt::Partial(1),
        window_append: AppendReceipt::Complete,
        core_put: PutReceipt::Issued,
        window_put: PutReceipt::Issued,
        put_order: PutOrder::CoreThenWindowAdjacent,
    };
    assert_eq!(
        put_after_partial.publish_pair_with_receipt(&[1, 2], &[3], receipt),
        Ok(PublishOutcome::PutUncertain)
    );
    assert_eq!(put_after_partial.appended_dwords(), (1, 1));

    let mut complete_without_puts = EvoPublishAck::new(2).unwrap();
    complete_without_puts.note_rearmed().unwrap();
    let receipt = PublishReceipt {
        core_append: AppendReceipt::Complete,
        window_append: AppendReceipt::Complete,
        core_put: PutReceipt::NotAttempted,
        window_put: PutReceipt::NotAttempted,
        put_order: PutOrder::NotAttempted,
    };
    assert_eq!(
        complete_without_puts.publish_pair_with_receipt(&[1], &[2], receipt),
        Ok(PublishOutcome::NotPublished)
    );
    assert_eq!(complete_without_puts.appended_dwords(), (1, 1));
}

#[test]
fn sample_gets_ceiling_exhaustion_and_uncertain_catch_up_are_final() {
    let mut over_ceiling = EvoPublishAck::new(2).unwrap();
    over_ceiling.note_rearmed().unwrap();
    assert_eq!(
        over_ceiling.publish_pair(&[1], &[2]),
        Ok(PublishOutcome::InProgress)
    );
    assert_eq!(
        over_ceiling.sample_gets(3, 0, true, true),
        Ok(PublishOutcome::HoldForQuiescence)
    );
    assert_eq!(
        over_ceiling.outcome(),
        Some(PublishOutcome::HoldForQuiescence)
    );
    assert_eq!(over_ceiling.trace().len, 5);

    let mut not_caught_up = EvoPublishAck::new(2).unwrap();
    not_caught_up.note_rearmed().unwrap();
    assert_eq!(
        not_caught_up.publish_pair(&[1], &[2]),
        Ok(PublishOutcome::InProgress)
    );
    assert_eq!(
        not_caught_up.sample_gets(2, 2, true, false),
        Ok(PublishOutcome::PutUncertain)
    );
    assert_eq!(not_caught_up.outcome(), Some(PublishOutcome::PutUncertain));
    assert_eq!(not_caught_up.trace().len, 7);
}

#[test]
fn observe_finished_records_and_accept_require_both_finished() {
    let mut pending = EvoPublishAck::new(2).unwrap();
    pending.note_rearmed().unwrap();
    pending.publish_pair(&[1], &[2]).unwrap();
    pending.sample_gets(0, 0, true, true).unwrap();
    assert_eq!(
        pending.observe_finished_records(&FINISHED, &NOT_FINISHED),
        Ok(PublishOutcome::HoldForQuiescence)
    );
    assert_eq!(pending.outcome(), Some(PublishOutcome::HoldForQuiescence));

    let mut malformed = EvoPublishAck::new(2).unwrap();
    malformed.note_rearmed().unwrap();
    malformed.publish_pair(&[1], &[2]).unwrap();
    malformed.sample_gets(0, 0, true, true).unwrap();
    let garbage = [0xffff_ffffu32; NOTIFIER_DWORDS];
    assert_eq!(
        malformed.observe_finished_records(&garbage, &FINISHED),
        Ok(PublishOutcome::HoldForQuiescence)
    );

    let (mut chain, token) = staged_chain();
    let mut accepted = EvoPublishAck::new(2).unwrap();
    accepted.note_rearmed().unwrap();
    accepted.publish_pair(&[1], &[2]).unwrap();
    accepted.sample_gets(0, 0, true, true).unwrap();
    assert_eq!(
        accepted.observe_finished_records(&FINISHED, &FINISHED),
        Ok(PublishOutcome::InProgress)
    );
    assert_eq!(
        accepted.note_program_accepted(&mut chain, token),
        Ok(PublishOutcome::Accepted)
    );
    assert_eq!(chain.program_state(token), Some(ProgramState::Accepted));
    assert_eq!(accepted.outcome(), Some(PublishOutcome::Accepted));
    assert_eq!(
        accepted.note_program_accepted(&mut chain, token),
        Err(PublishAckError::WrongPhase)
    );
    assert_eq!(accepted.trace().len, MAX_PUBLISH_TRACE);
}
