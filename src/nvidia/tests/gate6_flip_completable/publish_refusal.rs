//! Submit-ahead publish refusal: `Complete{Cancelled}`, never `Flipped`,
//! no synthetic NotifyVsync, and B5 push-unavailable mapping (`[V]`).

use super::b5_mapping::{b5_program_refusal_status, B5Status};
use super::support::*;
use nv_win_core::gpu::display::evo_publish_ack::{PublishAckAction, PublishOutcome};
use nv_win_core::gpu::display::flip_chain_model::{
    CompletionKind, FlipChainCompletion, FlipChainOutcome, ProgramState,
};
use nv_win_core::gpu::display::present_model::PresentFormat;

#[test]
fn program_refusal_at_submit_ahead_retires_cancelled_never_flipped() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        assert!(t1.became_head);
        let result = h.program(t1.token, ProgramMode::NotPublished);
        assert_eq!(result.outcome, PublishOutcome::NotPublished);
        assert_eq!(result.action, PublishAckAction::ConsumeRefusal);
        let batch = result.refusal_batch.expect("refusal batch consumed");
        let outcomes = batch_outcomes(&batch);
        assert_eq!(outcomes.len(), 1, "no NotifyVsync on a refusal batch");
        assert_eq!(
            outcomes[0],
            FlipChainOutcome::Complete(FlipChainCompletion {
                token: t1.token,
                buffer: 0,
                kind: CompletionKind::Cancelled,
                ts_ns: h.clock_ns,
                address: buf_va(0),
            })
        );
        assert!(
            batch_completions(&batch)
                .iter()
                .all(|completion| completion.kind != CompletionKind::Flipped),
            "a refused program never retires Flipped"
        );
        assert_eq!(h.chain.program_state(t1.token), None);
        assert_eq!(h.chain.token_state(t1.token), None);
        assert_eq!(h.chain.pending_len(), 0);
        assert_eq!(h.chain.last_emitted_token(), t1.token);
        let counters = h.chain.counters();
        assert_eq!(counters.submitted, 1);
        assert_eq!(counters.cancelled, 1);
        assert_eq!(counters.program_refused, 1);
        assert_eq!(counters.flipped, 0);
        assert_eq!(b5_program_refusal_status(), B5Status::InsufficientResources);
    });
}

#[test]
fn refusal_with_queued_next_head_emits_cancelled_then_program_flip_without_notify() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let t2 = h.submit(1);
        assert!(t1.became_head);
        assert!(!t2.became_head);
        let result = h.program(t1.token, ProgramMode::NotPublished);
        let batch = result.refusal_batch.expect("refusal batch consumed");
        let outcomes = batch_outcomes(&batch);
        assert_eq!(outcomes.len(), 2);
        assert_eq!(
            outcomes[0],
            FlipChainOutcome::Complete(FlipChainCompletion {
                token: t1.token,
                buffer: 0,
                kind: CompletionKind::Cancelled,
                ts_ns: h.clock_ns,
                address: buf_va(0),
            })
        );
        assert_eq!(
            outcomes[1],
            FlipChainOutcome::ProgramFlip {
                token: t2.token,
                buffer: 1,
                address: buf_va(1),
                segment: 1,
                pitch_bytes: PITCH,
                format: PresentFormat::B8G8R8A8,
            }
        );
        assert!(
            outcomes
                .iter()
                .all(|outcome| !matches!(outcome, FlipChainOutcome::NotifyVsync { .. })),
            "refusal emits no synthetic NotifyVsync"
        );
        assert_eq!(
            h.chain.program_state(t2.token),
            Some(ProgramState::PendingAck)
        );
        assert_eq!(h.chain.last_emitted_token(), t1.token);

        // Next head still completes after its own accepted program.
        let r2 = h.program(t2.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r2);
        let done = h.deliver_fresh(buf_va(1), 2_000).unwrap();
        let completions = batch_completions(&done);
        assert_eq!(completions.len(), 1);
        assert_eq!(
            (completions[0].token, completions[0].kind),
            (t2.token, CompletionKind::Flipped)
        );
    });
}
