//! Publisher ordering pin: CP-3 ack is refused before push, bounded GET
//! sampling, and both FINISHED records (`[V]` host/core only).

use super::support::*;
use nv_win_core::gpu::display::evo_publish_ack::{
    EvoPublishAck, PublishAckError, PublishOutcome, DEFAULT_GET_READ_CEILING_PER_CHANNEL,
};
use nv_win_core::gpu::display::flip_chain_model::ProgramState;
use nv_win_core::gpu::display::vblank_notify_model::PresentCountEpoch;

#[test]
fn publisher_ack_is_refused_before_push_get_and_finished_records() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
        seq.note_rearmed().unwrap();
        assert_eq!(
            seq.note_program_accepted(&mut h.chain, t1.token),
            Err(PublishAckError::WrongPhase),
            "ack before any push is refused"
        );
        assert_eq!(
            h.chain.program_state(t1.token),
            Some(ProgramState::Unprogrammed)
        );
        seq.publish_pair(&CORE_STREAM, &WINDOW_STREAM).unwrap();
        assert_eq!(
            seq.note_program_accepted(&mut h.chain, t1.token),
            Err(PublishAckError::WrongPhase),
            "ack before bounded GET sampling is refused"
        );
        seq.sample_gets(1, 1, true, true).unwrap();
        assert_eq!(
            seq.note_program_accepted(&mut h.chain, t1.token),
            Err(PublishAckError::WrongPhase),
            "ack before both FINISHED records is refused"
        );
        assert_eq!(
            h.chain.program_state(t1.token),
            Some(ProgramState::Unprogrammed)
        );
        let words = h.fresh_words();
        let mut epoch = PresentCountEpoch::new();
        seq.observe_finished_records(&words, &words, &mut epoch)
            .unwrap();
        assert_eq!(
            seq.note_program_accepted(&mut h.chain, t1.token),
            Ok(PublishOutcome::Accepted)
        );
        h.sync_proof();
        h.check_invariants();
    });
}
