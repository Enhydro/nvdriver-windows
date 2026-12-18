//! [V] Pure receipt classification for the eventual bounded G5b publisher.
//! These tests model outcomes only; they perform no ring, BAR, DMA, or MMIO IO.

use nv_win_core::gpu::display::evo_notifier::NOTIFIER_DWORDS;
use nv_win_core::gpu::display::evo_publish_ack::{
    AppendReceipt, EvoPublishAck, PublishAckError, PublishEvent, PublishOutcome, PublishReceipt,
    PutOrder, PutReceipt, DEFAULT_GET_READ_CEILING_PER_CHANNEL,
};
use nv_win_core::gpu::display::flip_chain_model::{
    FlipChain, FlipSubmit, FlipTiming, ProgramState, SyncMode,
};
use nv_win_core::gpu::display::present_model::PresentFormat;
use nv_win_core::gpu::display::scanout_backing::ScanoutBacking;
use nv_win_core::gpu::display::vblank_notify_model::PresentCountEpoch;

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
    let submitted = chain
        .submit_with_head(FlipSubmit {
            buffer: 0,
            address: ADDRESS,
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
            sync: SyncMode::VsyncLocked,
        })
        .unwrap();
    (chain, submitted.token)
}

#[test]
fn partial_ring_append_holds_and_cannot_cp_refuse() {
    let (mut chain, token) = setup_chain();
    let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
    seq.note_rearmed().unwrap();

    let receipt = PublishReceipt {
        core_append: AppendReceipt::Partial(1),
        window_append: AppendReceipt::NotAttempted,
        core_put: PutReceipt::NotAttempted,
        window_put: PutReceipt::NotAttempted,
        put_order: PutOrder::NotAttempted,
    };
    assert_eq!(
        seq.publish_pair_with_receipt(&[1, 2], &[3, 4], receipt),
        Ok(PublishOutcome::HoldForQuiescence)
    );
    assert_eq!(seq.appended_dwords(), (1, 0));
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

#[test]
fn ambiguous_append_without_put_remains_held() {
    let (mut chain, token) = setup_chain();
    let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
    seq.note_rearmed().unwrap();
    let receipt = PublishReceipt {
        core_append: AppendReceipt::Ambiguous,
        window_append: AppendReceipt::NotAttempted,
        core_put: PutReceipt::NotAttempted,
        window_put: PutReceipt::NotAttempted,
        put_order: PutOrder::NotAttempted,
    };

    assert_eq!(
        seq.publish_pair_with_receipt(&[1, 2], &[3, 4], receipt),
        Ok(PublishOutcome::HoldForQuiescence)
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
}

#[test]
fn first_put_without_window_put_is_uncertain_and_never_ackable() {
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
        seq.publish_pair_with_receipt(&[1], &[2], receipt),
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
}

#[test]
fn window_put_without_core_put_is_uncertain_and_never_ackable() {
    let (mut chain, token) = setup_chain();
    let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
    seq.note_rearmed().unwrap();

    let receipt = PublishReceipt {
        core_append: AppendReceipt::Complete,
        window_append: AppendReceipt::Complete,
        core_put: PutReceipt::NotAttempted,
        window_put: PutReceipt::Issued,
        put_order: PutOrder::WindowOnly,
    };
    assert_eq!(
        seq.publish_pair_with_receipt(&[1], &[2], receipt),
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
}

#[test]
fn no_put_after_complete_pair_append_is_refusable() {
    let (mut chain, token) = setup_chain();
    let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
    seq.note_rearmed().unwrap();

    let receipt = PublishReceipt {
        core_append: AppendReceipt::Complete,
        window_append: AppendReceipt::Complete,
        core_put: PutReceipt::NotAttempted,
        window_put: PutReceipt::NotAttempted,
        put_order: PutOrder::NotAttempted,
    };
    assert_eq!(
        seq.publish_pair_with_receipt(&[1], &[2], receipt),
        Ok(PublishOutcome::NotPublished)
    );
    seq.note_program_refused(&mut chain, token, 1).unwrap();
    assert_eq!(chain.program_state(token), None);
}

#[test]
fn paired_put_receipt_preserves_adjacent_core_then_window_order() {
    let (mut chain, token) = setup_chain();
    let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
    seq.note_rearmed().unwrap();

    let receipt = PublishReceipt {
        core_append: AppendReceipt::Complete,
        window_append: AppendReceipt::Complete,
        core_put: PutReceipt::Issued,
        window_put: PutReceipt::Issued,
        put_order: PutOrder::CoreThenWindowAdjacent,
    };
    assert_eq!(
        seq.publish_pair_with_receipt(&[1], &[2], receipt),
        Ok(PublishOutcome::InProgress)
    );
    assert_eq!(
        &seq.trace().events[..5],
        &[
            Some(PublishEvent::Rearm),
            Some(PublishEvent::AppendCore),
            Some(PublishEvent::AppendWindow),
            Some(PublishEvent::PutCore),
            Some(PublishEvent::PutWindow),
        ]
    );
    seq.sample_gets(1, 1, true, true).unwrap();
    let mut epoch = PresentCountEpoch::new();
    seq.observe_finished_records(&FINISHED, &FINISHED, &mut epoch)
        .unwrap();
    assert_eq!(
        seq.note_program_accepted(&mut chain, token),
        Ok(PublishOutcome::Accepted)
    );
    assert_eq!(chain.program_state(token), Some(ProgramState::Accepted));
}

#[test]
fn reversed_or_interleaved_puts_are_uncertain() {
    for put_order in [
        PutOrder::WindowThenCore,
        PutOrder::CoreThenWindowInterleaved,
    ] {
        let (mut chain, token) = setup_chain();
        let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
        seq.note_rearmed().unwrap();
        let receipt = PublishReceipt {
            core_append: AppendReceipt::Complete,
            window_append: AppendReceipt::Complete,
            core_put: PutReceipt::Issued,
            window_put: PutReceipt::Issued,
            put_order,
        };

        assert_eq!(
            seq.publish_pair_with_receipt(&[1], &[2], receipt),
            Ok(PublishOutcome::PutUncertain),
            "unsafe PUT order {put_order:?} must not reach the sample/ack phase"
        );
        assert_eq!(
            seq.sample_gets(1, 1, true, true),
            Err(PublishAckError::WrongPhase)
        );
        assert_eq!(
            seq.note_program_accepted(&mut chain, token),
            Err(PublishAckError::WrongPhase)
        );
        assert_eq!(
            seq.note_program_refused(&mut chain, token, 1),
            Err(PublishAckError::WrongPhase)
        );
    }
}
