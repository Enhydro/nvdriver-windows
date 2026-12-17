//! Uncertain publisher receipts (`PutUncertain` / `HoldForQuiescence`) retain
//! `PendingAck`: no ack, no refusal, no completion, until a later clean pass
//! (`[V]`).

use super::support::*;
use nv_win_core::gpu::display::evo_publish_ack::{PublishAckAction, PublishOutcome};
use nv_win_core::gpu::display::flip_chain_model::{
    CompletionKind, FlipChainTokenState, ProgramState,
};

fn assert_uncertain_mode_retains_pending_ack(
    h: &mut CompletableHarness<'_>,
    t1: u64,
    t2: u64,
    mode: ProgramMode,
    expected: PublishOutcome,
) {
    let result = h.program(t2, mode);
    assert_eq!(result.outcome, expected);
    assert_eq!(result.action, PublishAckAction::HoldRetainPendingAck);
    assert!(
        result.refusal_batch.is_none(),
        "uncertain receipt is not converted into a refusal"
    );
    assert_eq!(
        h.chain.program_state(t2),
        Some(ProgramState::PendingAck),
        "no ack and no refusal on {mode:?}"
    );
    assert_eq!(h.chain.token_state(t2), Some(FlipChainTokenState::Queued));
    assert_eq!(h.chain.last_emitted_token(), t1);
    let counters = h.chain.counters();
    assert_eq!(counters.flipped, 1);
    assert_eq!(counters.cancelled, 0);
    assert_eq!(counters.program_refused, 0);
    assert_eq!(h.chain.pending_len(), 1);
    h.check_invariants();
}

#[test]
fn uncertain_receipts_retain_pending_ack_without_ack_refusal_or_completion() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        let t2 = h.submit(1);
        let batch = h.deliver_fresh(buf_va(0), 1_000).unwrap();
        assert_eq!(
            h.chain.program_state(t2.token),
            Some(ProgramState::PendingAck)
        );
        assert_eq!(batch_completions(&batch).len(), 1);

        for (mode, expected) in [
            (ProgramMode::PutUncertain, PublishOutcome::PutUncertain),
            (
                ProgramMode::HoldPartialAppend,
                PublishOutcome::HoldForQuiescence,
            ),
            (
                ProgramMode::HoldGetBudgetExhausted,
                PublishOutcome::HoldForQuiescence,
            ),
        ] {
            assert_uncertain_mode_retains_pending_ack(h, t1.token, t2.token, mode, expected);
        }

        // A later clean pass classifies and completes the retained head.
        let retry = h.program(t2.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &retry);
        let done = h.deliver_fresh(buf_va(1), 2_000).unwrap();
        let completions = batch_completions(&done);
        assert_eq!(completions.len(), 1);
        assert_eq!(
            (completions[0].token, completions[0].kind),
            (t2.token, CompletionKind::Flipped)
        );
        assert_eq!(h.chain.last_emitted_token(), t2.token);
    });
}
