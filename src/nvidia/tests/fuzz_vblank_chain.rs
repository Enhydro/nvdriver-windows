//! Mutation-round pins for the G6-11 vblank chain (hardening lane).
//!
//! Origin: the `a86dfd8` mutation round killed 13/14 core mutants in
//! `isr_handoff_model` / `vblank_notify_model` through the existing
//! suites. The sole survivor was H9 — downgrading the SPSC produce
//! publish store from `Release` to `Relaxed` — which single-threaded
//! tests cannot observe. This suite pins entry coherence under real
//! producer/consumer concurrency: slot fields (head/kind/ts/address)
//! must be visible as one coherent entry once the produced count
//! advances. A torn publish breaks the field pairing asserted here.
//!
//! Honest limitation (recorded 2026-12-11): on x86-64 (TSO) a
//! relaxed store is rarely reordered observably, and LLVM may or may
//! not reorder the slot stores around it; this pin is deterministic
//! on correct code and is the strongest host-side statement
//! available. Orchestrator ruling: Release retention by inspection,
//! litmus tooling unavailable offline.

use nv_win_core::gpu::display::isr_handoff_model::{HandoffEntry, HandoffKind, HandoffRing};
use std::sync::Arc;
use std::thread;

#[test]
fn handoff_ring_spsc_entry_coherence_under_concurrency() {
    const N: u64 = 200_000;
    let ring = Arc::new(HandoffRing::new());
    let producer = {
        let ring = Arc::clone(&ring);
        thread::spawn(move || {
            let mut i: u64 = 0;
            while i < N {
                let entry = HandoffEntry {
                    head: (i % 4) as u8,
                    kind: HandoffKind::NotifiedInIsr,
                    ts_ns: i + 1,
                    address: 0x1000 + i,
                };
                match ring.try_push(entry) {
                    Ok(()) => i += 1,
                    Err(_) => thread::yield_now(),
                }
            }
        })
    };

    let mut got: u64 = 0;
    let mut empty_spins: u64 = 0;
    while got < N {
        match ring.pop() {
            Some(entry) => {
                let idx = entry.ts_ns - 1;
                assert_eq!(idx, got, "entries retire in strict sequence order");
                assert_eq!(entry.address, 0x1000 + idx, "address paired with ts");
                assert_eq!(entry.head, (idx % 4) as u8, "head paired with ts");
                assert_eq!(entry.kind, HandoffKind::NotifiedInIsr);
                got += 1;
                empty_spins = 0;
            }
            None => {
                thread::yield_now();
                empty_spins += 1;
                assert!(
                    empty_spins < 50_000_000,
                    "producer starved at {got}/{N} (publish visibility broken?)"
                );
            }
        }
    }
    producer.join().unwrap();
    assert!(ring.is_empty(), "ring drained");
    assert_eq!(ring.pending(), 0, "storm counter settled after full drain");
}
