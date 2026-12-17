//! Notifier/proof staleness legs: wrong proven address, equal-timestamp
//! duplicate, and replayed `Finished` count (`StaleNotifier`) (`[V]`).

use super::support::*;
use nv_win_core::gpu::display::flip_chain_model::{
    CompletionKind, FlipChainTokenState, ProgramState,
};
use nv_win_core::gpu::display::vblank_notify_model::ChainError;

#[test]
fn wrong_proven_address_sheds_without_state_change_and_record_retries() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        let record = h.fresh_words();
        assert_eq!(
            h.deliver_with_words(buf_va(1), &record, 1_000).unwrap_err(),
            DeliverError::Proof(ChainError::AddressMismatch)
        );
        assert_eq!(h.latch.len(), 0);
        assert_eq!(h.chain.last_emitted_token(), 0);
        assert_eq!(h.chain.counters().flipped, 0);
        assert_eq!(h.chain.counters().hw_events, 0);
        assert_eq!(h.chain.pending_len(), 1);
        assert_eq!(
            h.chain.token_state(t1.token),
            Some(FlipChainTokenState::Queued)
        );
        assert_eq!(
            h.chain.program_state(t1.token),
            Some(ProgramState::Accepted)
        );
        h.check_invariants();

        // R2: the shed record was observed, not accepted, so retrying the
        // same fresh record at the correct head address succeeds.
        let batch = h.deliver_with_words(buf_va(0), &record, 1_000).unwrap();
        let completions = batch_completions(&batch);
        assert_eq!(completions.len(), 1);
        assert_eq!(
            (completions[0].token, completions[0].kind),
            (t1.token, CompletionKind::Flipped)
        );
        assert_eq!(h.chain.last_emitted_token(), t1.token);
    });
}

#[test]
fn equal_timestamp_duplicate_sheds_and_strictly_newer_completes() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let t2 = h.submit(1);
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        let batch1 = h.deliver_fresh(buf_va(0), 1_000).unwrap();
        assert_eq!(batch_completions(&batch1).len(), 1);
        let r2 = h.program(t2.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r2);

        let duplicate = h.deliver_fresh(buf_va(1), 1_000).unwrap();
        assert_eq!(duplicate.len, 0, "equal-timestamp duplicate sheds empty");
        assert_eq!(h.chain.counters().duplicate_events, 1);
        assert_eq!(h.chain.counters().flipped, 1);
        assert_eq!(h.chain.last_emitted_token(), t1.token);
        assert_eq!(
            h.chain.token_state(t2.token),
            Some(FlipChainTokenState::Queued)
        );
        h.check_invariants();

        let newer = h.deliver_fresh(buf_va(1), 2_000).unwrap();
        let completions = batch_completions(&newer);
        assert_eq!(completions.len(), 1);
        assert_eq!(
            (completions[0].token, completions[0].kind),
            (t2.token, CompletionKind::Flipped)
        );
        assert_eq!(h.chain.last_emitted_token(), t2.token);
        assert_eq!(h.chain.counters().duplicate_events, 1);
    });
}

#[test]
fn replayed_finished_record_sheds_stale_notifier_until_fresh_count() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let t2 = h.submit(1);
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        let record = h.fresh_words();
        let batch1 = h.deliver_with_words(buf_va(0), &record, 1_000).unwrap();
        assert_eq!(batch_completions(&batch1)[0].token, t1.token);
        let r2 = h.program(t2.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r2);

        // Ruling 1: replayed PRESENT_COUNT for the next pending flip sheds
        // StaleNotifier before the token can complete.
        assert_eq!(
            h.deliver_with_words(buf_va(1), &record, 2_000).unwrap_err(),
            DeliverError::Proof(ChainError::StaleNotifier)
        );
        assert_eq!(h.latch.len(), 0);
        assert_eq!(h.chain.last_emitted_token(), t1.token);
        assert_eq!(h.chain.counters().flipped, 1);
        assert_eq!(h.chain.pending_len(), 1);
        assert_eq!(
            h.chain.token_state(t2.token),
            Some(FlipChainTokenState::Queued)
        );
        assert_eq!(
            h.chain.program_state(t2.token),
            Some(ProgramState::Accepted)
        );
        h.check_invariants();

        let fresh = h.deliver_fresh(buf_va(1), 3_000).unwrap();
        let completions = batch_completions(&fresh);
        assert_eq!(completions.len(), 1);
        assert_eq!(
            (completions[0].token, completions[0].kind),
            (t2.token, CompletionKind::Flipped)
        );
        assert_eq!(h.chain.last_emitted_token(), t2.token);
    });
}
