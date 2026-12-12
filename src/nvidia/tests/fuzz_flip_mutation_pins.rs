//! Mutation-round pins for the flip-chain side (hardening lane).
//!
//! Origin: the main-subset mutation round (F1/F1b/F4/F4b/F5/F5b/F7
//! against current main) killed 6/7 mutants through the existing
//! suites. The sole survivor was F7 — `disarm()` rewinding
//! `completed_present_id` to 0 — which no existing test observed
//! because none asserted fence stickiness across a disarm with a
//! retired flip. This pin drives one flip to retirement, then
//! asserts the fence never goes backwards across disarm/re-arm
//! (contrast: the ts anchor deliberately clears on disarm).

use nv_win_core::gpu::display::evo_notifier::NotifierClass;
use nv_win_core::gpu::display::present_model::{FlipRequest, InterruptKind, PresentFormat};
use nv_win_core::gpu::display::vblank_notify_model::{NotifyOp, VblankNotifyChain};

#[test]
fn completed_fence_never_rewinds_across_disarm() {
    const ADDR: u64 = 0x6000;
    const FINISHED: [u32; 4] = [0x8000_0000, 0, 9, 2];

    let mut c = VblankNotifyChain::new(0x100, 2200, 1125, 1080);
    c.arm_head(0).unwrap();
    c.set_head_running(0, true).unwrap();
    c.control_interrupt(InterruptKind::CrtcVsync, true);
    c.queue_flip(FlipRequest {
        present_id: 41,
        address: ADDR,
        segment: 1,
        pitch_bytes: 7680,
        format: PresentFormat::X8R8G8B8,
    })
    .unwrap();

    // Drive proven retraces until the flip retires (fence == 41).
    let mut ts: u64 = 1_000_000;
    let mut retired = false;
    for _ in 0..4 {
        let plan = c
            .hardware_vblank_proven_ts(0, ADDR, NotifierClass::C67eWindow, &FINISHED, ts)
            .unwrap();
        let mut i = 0;
        while i < plan.len {
            if let Some(Some(NotifyOp::CompleteFlip { present_id, .. })) = plan.ops.get(i) {
                assert_eq!(*present_id, 41);
                retired = true;
            }
            i += 1;
        }
        ts += 1_000_000;
        if retired {
            break;
        }
    }
    assert!(retired, "flip 41 must retire via proven events");
    assert_eq!(c.last_retired_present_id(), 41);
    assert!(c.last_hw_ts_ns().is_some());

    // F7 pin: disarm clears the ts anchor but NEVER the fence.
    c.disarm();
    assert_eq!(
        c.last_hw_ts_ns(),
        None,
        "anchor clears on disarm (by design)"
    );
    assert_eq!(
        c.last_retired_present_id(),
        41,
        "completed fence is sticky across disarm (never backwards)"
    );

    // Re-arm does not rewind either; the fence waits for the next retire.
    c.arm_head(0).unwrap();
    c.set_head_running(0, true).unwrap();
    assert_eq!(c.last_retired_present_id(), 41);
}

/// F6b pin attempt (survivor on `a86dfd8` round): the latch claim
/// publish store downgraded `Release`→`Relaxed` survived every
/// single-threaded suite. This pin drives the token-gated latch
/// concurrently — producer mints only via `accept_proven_vblank`
/// (A4) and claims; consumer drains and asserts every latched entry
/// is coherent (generation, ts, boundary, proven address all name
/// the same accepted event). Honest limit, same class as H9: on
/// x86-64 (TSO) the relaxed publish may remain unobservable —
/// Release retention by inspection, litmus tooling unavailable offline.
#[test]
fn latch_claim_drain_coherence_under_concurrency() {
    use nv_win_core::gpu::display::scanout_presenter::{accept_proven_vblank, AtomicVblankLatch};
    use std::sync::Arc;
    use std::thread;

    const ADDR: u64 = 0x6000;
    const FINISHED: [u32; 4] = [0x8000_0000, 0, 9, 2];
    const N: u64 = 50_000;

    let latch = Arc::new(AtomicVblankLatch::new());
    let producer = {
        let latch = Arc::clone(&latch);
        thread::spawn(move || {
            let mut c = VblankNotifyChain::new(0x100, 2200, 1125, 1080);
            c.arm_head(0).unwrap();
            c.set_head_running(0, true).unwrap();
            c.control_interrupt(InterruptKind::CrtcVsync, true);
            c.queue_flip(FlipRequest {
                present_id: 7,
                address: ADDR,
                segment: 1,
                pitch_bytes: 7680,
                format: PresentFormat::X8R8G8B8,
            })
            .unwrap();
            let mut i: u64 = 0;
            while i < N {
                let ts = 1_000_000 + i * 1000;
                // OQ-W1: the first accept retires the one queued flip;
                // later accepts are idle reuse of the same record (the
                // chain's unset default is fail-closed, so claim idle).
                c.set_flip_retire_pending(i == 0);
                let token = accept_proven_vblank(
                    &mut c,
                    0,
                    ADDR,
                    NotifierClass::C67eWindow,
                    &FINISHED,
                    ts,
                    true,
                )
                .unwrap_or_else(|e| panic!("accept failed at {i}: {e:?}"));
                c.note_dpc_drained();
                let mut spins: u64 = 0;
                while !latch.claim(&token) {
                    thread::yield_now();
                    spins += 1;
                    assert!(spins < 50_000_000, "claim starved at {i}");
                }
                i += 1;
            }
        })
    };

    let mut got: u64 = 0;
    let mut empty_spins: u64 = 0;
    while got < N {
        match latch.drain_one() {
            Some(entry) => {
                let idx = entry.generation - 1;
                assert_eq!(idx, got, "latch drains in strict generation order");
                assert_eq!(
                    entry.ts_ns,
                    1_000_000 + idx * 1000,
                    "ts paired with generation"
                );
                assert_eq!(entry.proven_address, ADDR);
                assert!(entry.vsync_boundary);
                got += 1;
                empty_spins = 0;
            }
            None => {
                thread::yield_now();
                empty_spins += 1;
                assert!(
                    empty_spins < 50_000_000,
                    "producer starved at {got}/{N} (claim visibility broken?)"
                );
            }
        }
    }
    producer.join().unwrap();
}
