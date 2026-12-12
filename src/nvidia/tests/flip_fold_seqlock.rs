//! Host coherence test for the ISR proof seqlock (G5-4 fold, hardening point 4).
//!
//! A single-threaded test cannot observe a torn publish. This one runs a
//! writer and a reader on two std threads. Every snapshot the reader accepts
//! must be one whole publish: the fields are derived from one sequence number
//! `n`, so a mix of two publishes would break the invariant.

use nv_win_core::gpu::display::isr_handoff_model::ProofSeqlock;
use nv_win_core::gpu::display::vblank_notify_model::ProofSnapshot;
use std::sync::atomic::{AtomicBool, Ordering};

const PUBLISHES: u64 = 200_000;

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
        notifier_binding_epoch: (n as u32).wrapping_add(1),
    }
}

/// Whether `s` is exactly one whole `snap(n)` for the `n` its address encodes.
fn is_whole_publish(s: &ProofSnapshot) -> bool {
    let n = s.expected_address - 0x1000_0000;
    *s == snap(n)
}

#[test]
fn seqlock_reader_never_observes_a_torn_publish() {
    let seq = ProofSeqlock::new();
    seq.publish(&snap(0));
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            for n in 1..PUBLISHES {
                seq.publish(&snap(n));
            }
            done.store(true, Ordering::Release);
        });
        let reader = scope.spawn(|| {
            let mut accepted = 0u64;
            while !done.load(Ordering::Acquire) {
                if let Some(s) = seq.read() {
                    assert!(is_whole_publish(&s), "torn snapshot: {s:?}");
                    accepted += 1;
                }
            }
            accepted
        });
        writer.join().expect("writer panicked");
        let accepted = reader.join().expect("reader saw a torn snapshot");
        // Liveness: the reader was not starved into shedding every read.
        assert!(accepted > 0, "reader never accepted a snapshot");
    });
    // The final publish is what a quiesced reader sees.
    let last = seq.read().expect("quiesced reader must read");
    assert_eq!(last, snap(PUBLISHES - 1));
}
