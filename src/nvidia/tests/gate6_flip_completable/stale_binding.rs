//! Stale notifier binding generation shed at the ISR and DPC replay
//! (`StaleBinding`), stale notifier freshness (`StaleNotifier`), and fresh
//! bind recovery (`[V]`).

use super::support::*;
use nv_win_core::gpu::display::flip_chain_model::{CompletionKind, FlipChainTokenState};
use nv_win_core::gpu::display::isr_handoff_model::{
    binding_is_current, isr_admit, HandoffEntry, HandoffKind, HandoffRing, IsrShed, IsrVerdict,
};
use nv_win_core::gpu::display::vblank_notify_model::ProofSnapshot;

fn assert_admitted_entry_pushed(
    h: &mut CompletableHarness<'_>,
    gen_before: u64,
    ring: &HandoffRing,
) {
    let words = h.fresh_words();
    let snapshot = h.proof.proof_snapshot(CLASS, &words);
    assert_eq!(
        isr_admit(&snapshot, 0, 1_000, None, 0),
        IsrVerdict::Admit {
            notify: true,
            ts_ns: 1_000,
            address: buf_va(0),
        }
    );
    ring.try_push_with_binding(
        HandoffEntry {
            head: 0,
            kind: HandoffKind::NotifiedInIsr,
            ts_ns: 1_000,
            address: buf_va(0),
        },
        gen_before,
    )
    .unwrap();
}

fn assert_rebind_sheds_in_flight_entry(
    h: &mut CompletableHarness<'_>,
    t1: u64,
    gen_before: u64,
    ring: &HandoffRing,
) -> u64 {
    // Same-PA rebind issues a fresh generation; the in-flight entry
    // captured under the old binding must shed without feeding the flip.
    let gen_after = h.proof.note_notifier_bound();
    assert_eq!(gen_after, gen_before + 1);
    let (entry, entry_generation) = ring.pop_with_binding().unwrap();
    assert_eq!(entry.head, 0);
    assert_eq!(entry_generation, gen_before);
    assert!(!binding_is_current(
        entry_generation,
        h.proof.current_binding_generation()
    ));
    assert_eq!(h.chain.last_emitted_token(), 0);
    assert_eq!(h.chain.counters().flipped, 0);
    assert_eq!(h.chain.pending_len(), 1);
    assert_eq!(h.chain.token_state(t1), Some(FlipChainTokenState::Queued));
    h.check_invariants();
    gen_after
}

fn assert_unbound_and_stale_notifier_shed(h: &mut CompletableHarness<'_>, gen_after: u64) {
    // Unbound snapshot (generation 0) sheds StaleBinding at the ISR.
    h.proof.note_notifier_unbound();
    assert_eq!(h.proof.current_binding_generation(), 0);
    let unbound_words = h.fresh_words();
    let unbound_snapshot = h.proof.proof_snapshot(CLASS, &unbound_words);
    assert_eq!(
        isr_admit(&unbound_snapshot, 0, 1_000, None, 0),
        IsrVerdict::Shed(IsrShed::StaleBinding)
    );

    // Stale notifier freshness at the ISR layer.
    let stale_snapshot = ProofSnapshot {
        armed_head: Some(0),
        head_running: true,
        vsync_enabled: true,
        expected_address: buf_va(0),
        notifier_finished: true,
        notifier_count_fresh: false,
        flip_retire_pending: true,
        binding_generation: gen_after,
    };
    assert_eq!(
        isr_admit(&stale_snapshot, 0, 1_000, None, 0),
        IsrVerdict::Shed(IsrShed::StaleNotifier)
    );
}

fn assert_fresh_bind_completes(h: &mut CompletableHarness<'_>, t1: u64, gen_after: u64) {
    // Fresh bind recovers: the still-queued accepted token completes.
    assert_eq!(h.proof.note_notifier_bound(), gen_after + 1);
    let recovery = h.deliver_fresh(buf_va(0), 1_000).unwrap();
    let completions = batch_completions(&recovery);
    assert_eq!(completions.len(), 1);
    assert_eq!(
        (completions[0].token, completions[0].kind),
        (t1, CompletionKind::Flipped)
    );
    assert_eq!(h.chain.last_emitted_token(), t1);
}

#[test]
fn stale_binding_generation_sheds_isr_entry_without_completing_flip() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        let gen_before = h.proof.current_binding_generation();
        assert_eq!(gen_before, 1);
        let ring = HandoffRing::new();
        assert_admitted_entry_pushed(h, gen_before, &ring);
        let gen_after = assert_rebind_sheds_in_flight_entry(h, t1.token, gen_before, &ring);
        assert_unbound_and_stale_notifier_shed(h, gen_after);
        assert_fresh_bind_completes(h, t1.token, gen_after);
    });
}
