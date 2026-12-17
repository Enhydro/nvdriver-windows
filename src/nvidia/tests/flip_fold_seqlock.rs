//! Host coherence test for the ISR proof seqlock (G5-4 fold, hardening point 4).
//!
//! A single-threaded test cannot observe a torn publish. This one runs a
//! writer and a reader on two std threads. Every snapshot the reader accepts
//! must be one whole publish: the fields are derived from one sequence number
//! `n`, so a mix of two publishes would break the invariant.
//!
//! Determinism under load: the reader's `ProofSeqlock::read` is intentionally
//! fail-closed (`None` after `PROOF_READ_RETRIES` if a publish is in flight
//! every attempt), so a tight writer loop can legitimately starve a reader
//! that is scheduled late. The writer therefore pauses after its first
//! written publish until the reader has accepted a writer-published snapshot
//! (bounded spin + explicit yield/sleep backoff on `None` in the reader),
//! then finishes the remaining publishes while the reader keeps checking
//! every accepted snapshot. This preserves the torn-read assertion and
//! strengthens it with an explicit snapshot-index range and monotonicity
//! check; it does not change the seqlock model.

use nv_win_core::gpu::display::isr_handoff_model::ProofSeqlock;
use nv_win_core::gpu::display::vblank_notify_model::ProofSnapshot;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

const PUBLISHES: u64 = 200_000;
/// Consecutive `read() == None` attempts before yielding to the scheduler.
const MAX_SPIN_RETRIES_BEFORE_YIELD: u32 = 16;
/// Consecutive `None` attempts before the longer sleep backoff.
const MAX_YIELD_RETRIES_BEFORE_SLEEP: u32 = 64;
/// Longer backoff when the writer is preempted mid-publish under load.
const SLEEP_BACKOFF: Duration = Duration::from_micros(50);

/// Snapshot `n`: every field is a function of `n` only.
fn snap(n: u64) -> ProofSnapshot {
    let odd = n & 1 == 1;
    ProofSnapshot {
        armed_head: Some(u8::from(odd)),
        head_running: true,
        vsync_enabled: odd,
        expected_address: 0x1000_0000 + n,
        notifier_finished: true,
        notifier_count_fresh: odd,
        flip_retire_pending: !odd,
        binding_generation: n.wrapping_add(1),
    }
}

/// If `s` is exactly one whole `snap(n)` for its encoded address, return `n`.
/// Checked arithmetic rejects an out-of-range torn address instead of
/// panicking in the helper.
fn snapshot_index(s: &ProofSnapshot) -> Option<u64> {
    let n = s.expected_address.checked_sub(0x1000_0000)?;
    if n >= PUBLISHES {
        return None;
    }
    if *s == snap(n) {
        Some(n)
    } else {
        None
    }
}

#[test]
fn seqlock_reader_never_observes_a_torn_publish() {
    let seq = ProofSeqlock::new();
    seq.publish(&snap(0));
    let done = AtomicBool::new(false);
    let (first_writer_snapshot_tx, first_writer_snapshot_rx) = mpsc::channel::<u64>();
    std::thread::scope(|scope| {
        let seq_writer = &seq;
        let done_writer = &done;
        let writer = scope.spawn(move || {
            // Publish one writer-owned value, then wait for the reader to
            // observe it before running the full loop. recv() blocks (rather
            // than spinning the CPU) so even a single-CPU scheduler runs the
            // reader; if the reader panics, the channel closes and the writer
            // still terminates cleanly.
            seq_writer.publish(&snap(1));
            let _ = first_writer_snapshot_rx.recv();
            for n in 2..PUBLISHES {
                seq_writer.publish(&snap(n));
            }
            done_writer.store(true, Ordering::Release);
        });
        let seq_reader = &seq;
        let done_reader = &done;
        let reader = scope.spawn(move || {
            let mut accepted = 0u64;
            let mut acked_first_writer_snapshot = false;
            let mut last_index = 0u64;
            let mut idle_retries: u32 = 0;
            while !done_reader.load(Ordering::Acquire) {
                if let Some(s) = seq_reader.read() {
                    let index =
                        snapshot_index(&s).unwrap_or_else(|| panic!("torn snapshot: {s:?}"));
                    assert!(
                        index >= last_index,
                        "snapshot regressed from {last_index} to {index}: {s:?}"
                    );
                    last_index = index;
                    accepted = accepted.saturating_add(1);
                    idle_retries = 0;
                    if !acked_first_writer_snapshot && index >= 1 {
                        acked_first_writer_snapshot = true;
                        let _ = first_writer_snapshot_tx.send(index);
                    }
                } else {
                    idle_retries = idle_retries.saturating_add(1);
                    if idle_retries >= MAX_YIELD_RETRIES_BEFORE_SLEEP {
                        std::thread::sleep(SLEEP_BACKOFF);
                        idle_retries = 0;
                    } else if idle_retries >= MAX_SPIN_RETRIES_BEFORE_YIELD {
                        std::thread::yield_now();
                    } else {
                        std::hint::spin_loop();
                    }
                }
            }
            assert!(
                acked_first_writer_snapshot,
                "reader never accepted a writer-published snapshot"
            );
            accepted
        });
        writer.join().expect("writer panicked");
        let accepted = reader.join().expect("reader saw a torn snapshot");
        // Liveness: the handshake guarantees at least one accepted
        // writer-published snapshot before the writer runs to completion.
        assert!(accepted > 0, "reader never accepted a snapshot");
    });
    // The final publish is what a quiesced reader sees.
    let last = seq.read().expect("quiesced reader must read");
    assert_eq!(last, snap(PUBLISHES - 1));
}
