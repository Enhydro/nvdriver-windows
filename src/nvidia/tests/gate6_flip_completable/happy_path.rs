//! Deterministic happy-path completable-flip scenario and CP-1 head-gate
//! refusal (`[V]` host/core only).

use super::support::*;
use nv_win_core::gpu::display::flip_chain_model::{
    CompletionKind, FlipChainCompletion, FlipChainError, FlipChainOutcome, FlipChainTokenState,
    ProgramState,
};
use nv_win_core::gpu::display::present_model::PresentFormat;

fn submit_and_program_first_head(h: &mut CompletableHarness<'_>) -> u64 {
    // Registration is already proved in boot: two SIM-mapped backings
    // planned by `plan_registration_backing` and registered/resident.
    assert_eq!(h.chain.num_buffers(), NBUF);
    assert_eq!(h.chain.pending_len(), 0);
    assert_eq!(h.chain.last_emitted_token(), 0);

    // CP-1: submit t1 on an empty queue => became_head.
    let t1 = h.submit(0);
    assert_eq!((t1.token, t1.became_head), (1, true));
    assert_eq!(
        h.chain.program_state(t1.token),
        Some(ProgramState::Unprogrammed)
    );
    assert_eq!(h.chain.pending_len(), 1);

    // Program-ahead t1: rearm, append Core/Window, adjacent PUTs,
    // bounded GET sampling, both FINISHED, then CP-3 ack.
    let r1 = h.program(t1.token, ProgramMode::Happy);
    assert_programmed_accepted(h, &r1);
    assert_eq!(
        h.chain.program_state(t1.token),
        Some(ProgramState::Accepted)
    );
    assert_eq!(
        h.executor.core_ring.len(),
        CORE_STREAM.len(),
        "Core stream appended"
    );
    assert_eq!(
        h.executor.window_ring.len(),
        WINDOW_STREAM.len(),
        "Window stream appended"
    );
    assert_eq!(h.chain.last_emitted_token(), 0);
    t1.token
}

fn submit_second_non_head(h: &mut CompletableHarness<'_>) -> u64 {
    // CP-1: second submit is non-head; the seat must not program it yet.
    let t2 = h.submit(1);
    assert_eq!((t2.token, t2.became_head), (2, false));
    assert_eq!(
        h.chain.program_state(t2.token),
        Some(ProgramState::Unprogrammed)
    );
    t2.token
}

fn assert_first_vblank_completes_head_and_programs_next(
    h: &mut CompletableHarness<'_>,
    t1: u64,
    t2: u64,
) {
    // Hardware vblank #1 with a modeled fresh Finished snapshot.
    let batch1 = h.deliver_fresh(buf_va(0), 1_000).unwrap();
    let outcomes1 = batch_outcomes(&batch1);
    assert_eq!(outcomes1.len(), 3, "notify + complete + next-head program");
    assert_eq!(outcomes1[0], FlipChainOutcome::NotifyVsync { ts_ns: 1_000 });
    assert_eq!(
        outcomes1[1],
        FlipChainOutcome::Complete(FlipChainCompletion {
            token: t1,
            buffer: 0,
            kind: CompletionKind::Flipped,
            ts_ns: 1_000,
            address: buf_va(0),
        })
    );
    assert_eq!(
        outcomes1[2],
        FlipChainOutcome::ProgramFlip {
            token: t2,
            buffer: 1,
            address: buf_va(1),
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
        },
        "CP-2 programs the next head, never the completing token"
    );
    assert_eq!(h.chain.last_emitted_token(), t1);
    assert_eq!(h.chain.program_state(t2), Some(ProgramState::PendingAck));
    assert_eq!(h.chain.token_state(t2), Some(FlipChainTokenState::Queued));
    assert_eq!(h.chain.counters().flipped, 1);
}

fn program_and_complete_second_head(h: &mut CompletableHarness<'_>, t1: u64, t2: u64) {
    // Next-head program-ahead t2.
    let r2 = h.program(t2, ProgramMode::Happy);
    assert_programmed_accepted(h, &r2);
    assert_eq!(h.chain.program_state(t2), Some(ProgramState::Accepted));
    assert_eq!(h.chain.last_emitted_token(), t1);
    assert_eq!(h.chain.pending_len(), 1);

    // Hardware vblank #2 completes t2 in order.
    let batch2 = h.deliver_fresh(buf_va(1), 2_000).unwrap();
    let outcomes2 = batch_outcomes(&batch2);
    assert_eq!(outcomes2.len(), 2, "notify + Complete(t2), no next head");
    assert_eq!(outcomes2[0], FlipChainOutcome::NotifyVsync { ts_ns: 2_000 });
    assert_eq!(
        outcomes2[1],
        FlipChainOutcome::Complete(FlipChainCompletion {
            token: t2,
            buffer: 1,
            kind: CompletionKind::Flipped,
            ts_ns: 2_000,
            address: buf_va(1),
        })
    );
    assert_eq!(h.chain.last_emitted_token(), t2);
    assert_eq!(h.chain.pending_len(), 0);
    assert_eq!(h.chain.counters().flipped, 2);
}

fn assert_idle_retrace_notifies_only(h: &mut CompletableHarness<'_>, t2: u64) {
    // Idle retrace notifies only: completion remains exactly-once.
    let idle = h.deliver_fresh(buf_va(1), 3_000).unwrap();
    let idle_outcomes = batch_outcomes(&idle);
    assert_eq!(idle_outcomes.len(), 1);
    assert_eq!(
        idle_outcomes[0],
        FlipChainOutcome::NotifyVsync { ts_ns: 3_000 }
    );
    assert_eq!(h.chain.last_emitted_token(), t2);
    assert_eq!(h.chain.counters().flipped, 2);
}

#[test]
fn offline_completable_flip_chain_with_fake_executor_and_sim_oracle() {
    with_scenario(|h| {
        let t1 = submit_and_program_first_head(h);
        let t2 = submit_second_non_head(h);
        assert_first_vblank_completes_head_and_programs_next(h, t1, t2);
        program_and_complete_second_head(h, t1, t2);
        assert_idle_retrace_notifies_only(h, t2);
    });
}

#[test]
fn non_head_program_ahead_is_refused_and_leaves_head_pending() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let t2 = h.submit(1);
        assert!(t1.became_head);
        assert!(!t2.became_head);
        assert_eq!(
            h.chain.note_program_accepted(t2.token),
            Err(FlipChainError::WrongState),
            "a non-head token cannot be acked ahead of the head"
        );
        assert_eq!(
            h.chain.program_state(t2.token),
            Some(ProgramState::Unprogrammed)
        );
        assert_eq!(
            h.chain.program_state(t1.token),
            Some(ProgramState::Unprogrammed)
        );
        h.check_invariants();

        // The head itself still acks normally; the non-head stays pending.
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        assert_eq!(
            h.chain.program_state(t1.token),
            Some(ProgramState::Accepted)
        );
        assert_eq!(
            h.chain.program_state(t2.token),
            Some(ProgramState::Unprogrammed)
        );
    });
}
