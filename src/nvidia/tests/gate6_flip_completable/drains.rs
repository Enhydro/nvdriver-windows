//! Accepted-at-drain `FailedHonest` and TDR/stop drain exactly-once +
//! terminal semantics (`[V]` host/core only).

use super::support::*;
use nv_win_core::gpu::display::flip_chain_model::{
    CompletionKind, DrainReason, FlipChainCompletion, FlipChainError, FlipChainOutcome,
    FlipCounters, ProgramState,
};

fn assert_tdr_drain_settles_failed_honest_then_cancelled(
    h: &mut CompletableHarness<'_>,
    t1: u64,
    t2: u64,
) -> FlipCounters {
    let batch = h.drain(500, DrainReason::TdrReset).unwrap();
    let outcomes = batch_outcomes(&batch);
    assert_eq!(outcomes.len(), 2);
    assert_eq!(
        outcomes[0],
        FlipChainOutcome::Complete(FlipChainCompletion {
            token: t1,
            buffer: 0,
            kind: CompletionKind::FailedHonest,
            ts_ns: 500,
            address: buf_va(0),
        })
    );
    assert_eq!(
        outcomes[1],
        FlipChainOutcome::Complete(FlipChainCompletion {
            token: t2,
            buffer: 1,
            kind: CompletionKind::Cancelled,
            ts_ns: 500,
            address: buf_va(1),
        })
    );
    assert!(
        outcomes.iter().all(|outcome| !matches!(
            outcome,
            FlipChainOutcome::NotifyVsync { .. } | FlipChainOutcome::ProgramFlip { .. }
        )),
        "drains emit no notify and no program"
    );
    let counters = h.chain.counters();
    assert_eq!(counters.flipped, 0);
    assert_eq!(counters.failed_honest, 1);
    assert_eq!(counters.cancelled, 1);
    assert_eq!(h.chain.pending_len(), 0);
    assert_eq!(h.chain.last_emitted_token(), t2);
    counters
}

fn assert_tdr_drain_idempotent(h: &mut CompletableHarness<'_>, t2: u64, counters: FlipCounters) {
    let again = h.drain(600, DrainReason::TdrReset).unwrap();
    assert_eq!(again.len, 0);
    assert_eq!(h.chain.counters(), counters);
    assert_eq!(h.chain.last_emitted_token(), t2);
}

fn assert_tdr_restart_completes_new_flip(h: &mut CompletableHarness<'_>, t2: u64) {
    h.restart_after_tdr();
    let t3 = h.submit(0);
    assert_eq!(t3.token, t2 + 1);
    assert!(t3.became_head);
    let r3 = h.program(t3.token, ProgramMode::Happy);
    assert_programmed_accepted(h, &r3);
    let done = h.deliver_fresh(buf_va(0), 2_000).unwrap();
    let completions = batch_completions(&done);
    assert_eq!(completions.len(), 1);
    assert_eq!(
        (completions[0].token, completions[0].kind),
        (t3.token, CompletionKind::Flipped)
    );
    assert_eq!(h.chain.last_emitted_token(), t3.token);
}

#[test]
fn accepted_at_drain_retires_failed_honest_never_flipped_and_tdr_restarts() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        let t2 = h.submit(1);
        assert_eq!(
            h.chain.program_state(t2.token),
            Some(ProgramState::Unprogrammed)
        );
        let counters = assert_tdr_drain_settles_failed_honest_then_cancelled(h, t1.token, t2.token);
        assert_tdr_drain_idempotent(h, t2.token, counters);
        assert_tdr_restart_completes_new_flip(h, t2.token);
    });
}

#[test]
fn stop_drain_settles_exactly_once_and_is_terminal() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        let t2 = h.submit(1);
        let batch = h.drain(500, DrainReason::Stop).unwrap();
        let completions = batch_completions(&batch);
        assert_eq!(completions.len(), 2);
        assert_eq!(
            (completions[0].token, completions[0].kind),
            (t1.token, CompletionKind::FailedHonest)
        );
        assert_eq!(
            (completions[1].token, completions[1].kind),
            (t2.token, CompletionKind::Cancelled)
        );
        assert_eq!(h.chain.counters().flipped, 0);
        assert_eq!(h.chain.last_emitted_token(), t2.token);
        let counters = h.chain.counters();

        assert_eq!(
            h.drain(600, DrainReason::Stop).unwrap_err(),
            FlipChainError::WrongState,
            "stop is terminal; no second settlement"
        );
        assert_eq!(h.chain.counters(), counters);
        assert_eq!(h.chain.last_emitted_token(), t2.token);
        assert_eq!(
            h.try_submit_present(0).unwrap_err(),
            FlipChainError::Stopped
        );
        assert_eq!(
            h.chain.restart_after_tdr().unwrap_err(),
            FlipChainError::WrongState
        );
        h.check_invariants();
    });
}
