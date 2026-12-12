//! Adversarial counterexamples for the gate-6 flip chain, LANDED as
//! regression tests (G5-7 review `docs/FLIP_CHAIN_ADVERSARIAL_REVIEW.md`,
//! commit 61bfc71; cherry-picked and adapted to the fixed APIs).
//!
//! - ADV-3 (A3): equal-`ts_ns` duplicate events must not latch a
//!   second flip at one vblank.
//! - ADV-4 (A4): a synthetic latch must not complete a flip — claims
//!   require a `ProvenVblankToken` minted only by an accepted
//!   `hardware_vblank_proven` (type-level, N2 ring model).
//!
//! ADV-1 (stale notifier reuse, Pi-K2/vblank_notify seat), ADV-2/ADV-5
//! (kernel `tracked_address` head-proof seat, G6-11) remain tracked in
//! the review doc and are intentionally not in this file.
//! Evidence: `[V]` offline only; no VM/GPU.

use nv_win_core::gpu::display::evo_notifier::NotifierClass;
use nv_win_core::gpu::display::flip_chain_model::{
    CompletionKind, FlipChain, FlipChainBatch, FlipChainOutcome, FlipSubmit, FlipTiming,
    HardwareVblank, SyncMode,
};
use nv_win_core::gpu::display::present_model::{FlipRequest, InterruptKind, PresentFormat};
use nv_win_core::gpu::display::scanout_backing::ScanoutBacking;
use nv_win_core::gpu::display::scanout_presenter::{
    accept_proven_vblank, AtomicVblankLatch, PresenterConfig, ScanoutPresenter, SubmitOutcome,
};
use nv_win_core::gpu::display::vblank_notify_model::VblankNotifyChain;

const VA0: u64 = 0x1000_2000;
const VA1: u64 = 0x1008_2000;
const PITCH: u32 = 7680;
const FINISHED: [u32; 4] = [0x8000_0301, 1, 0x1000, 0];

fn timing() -> FlipTiming {
    FlipTiming {
        active_width: 1920,
        active_height: 1080,
        htotal: 2200,
        vtotal: 1125,
        vactive: 1080,
        pixel_clock_khz: 148_500,
    }
}

fn backing(id: u64, va: u64) -> ScanoutBacking {
    ScanoutBacking {
        alloc_id: id,
        gpu_va: va,
        pa: va,
        size_bytes: PITCH as u64 * 1080,
        pitch_bytes: PITCH,
    }
}

fn chain3() -> FlipChain {
    let mut c = FlipChain::new(0, 3, timing()).unwrap();
    for (i, va) in [VA0, VA1].iter().enumerate() {
        c.register_buffer(i, backing(i as u64 + 1, *va)).unwrap();
        c.note_buffer_resident(i, true).unwrap();
    }
    c
}

fn submit(c: &mut FlipChain, buffer: usize, va: u64) -> u64 {
    c.submit(FlipSubmit {
        buffer,
        address: va,
        segment: 1,
        pitch_bytes: PITCH,
        format: PresentFormat::X8R8G8B8,
        sync: SyncMode::VsyncLocked,
    })
    .unwrap()
}

fn hw(ts: u64, boundary: bool, proven_address: u64) -> HardwareVblank {
    HardwareVblank {
        ts_ns: ts,
        vsync_boundary: boundary,
        proven_address,
    }
}

fn completions(batch: &FlipChainBatch) -> [(u64, CompletionKind); 8] {
    let mut out = [(0u64, CompletionKind::Cancelled); 8];
    let mut n = 0;
    let mut i = 0;
    while i < batch.len {
        if let Some(FlipChainOutcome::Complete(done)) = batch.get(i) {
            if n < 8 {
                out[n] = (done.token, done.kind);
                n += 1;
            }
        }
        i += 1;
    }
    out
}

/// ADV-3 (A3, FIXED): the second same-ts event completes nothing.
#[test]
fn equal_timestamp_duplicate_events_must_not_flip_twice() {
    let mut c = chain3();
    let _t1 = submit(&mut c, 0, VA0);
    let _t2 = submit(&mut c, 1, VA1);
    let b1 = c.on_hardware_vblank(hw(100, true, VA0)).unwrap();
    assert_eq!(completions(&b1)[0].0, 1);
    let b2 = c.on_hardware_vblank(hw(100, true, VA1)).unwrap();
    assert_eq!(
        completions(&b2)[0].0,
        0,
        "same vblank timestamp must not latch a second flip"
    );
    assert_eq!(c.counters().invalid_events, 1);
    // A strictly later retrace still completes flip 2.
    let b3 = c.on_hardware_vblank(hw(101, true, VA1)).unwrap();
    assert_eq!(completions(&b3)[0], (2, CompletionKind::Flipped));
}

/// ADV-4 (A4, FIXED): no token, no latch, no completion. The only
/// mint path is an accepted `hardware_vblank_proven`; a wrong-address
/// proof attempt mints nothing and the facade drain stays empty. A
/// genuine accept mints a token that completes exactly once.
#[test]
fn synthetic_latch_must_not_complete_a_flip() {
    let cfg = PresenterConfig {
        opt_in_present: true,
        prev_boot_abrupt: false,
        ack_crash: false,
        ctx_dma: 0x1234,
        ctxdma_base: 0,
    };
    let mut p = ScanoutPresenter::new(0, 0, 0x100, 3, timing(), cfg).unwrap();
    p.register_buffer(0, backing(1, VA0)).unwrap();
    p.note_buffer_resident(0, true).unwrap();
    p.set_primary_address(1, VA0).unwrap();
    let g = p.consult_gate();
    assert_eq!(
        g.decision,
        nv_win_core::hw_gate::GateDecision::Allow,
        "test setup: opt-in gate must open"
    );
    assert!(matches!(
        p.submit_present(VA0, PITCH, PresentFormat::X8R8G8B8),
        SubmitOutcome::Programmed(_)
    ));

    let latch = AtomicVblankLatch::new();
    // Empty latch: nothing to drain, nothing completes.
    assert_eq!(p.drain_latch(&latch).unwrap(), None);

    // Unproven attempts mint no token: wrong proven address, and a
    // notifier that never finished, both reject.
    let mut chain = VblankNotifyChain::new(0x100, 2200, 1125, 1080);
    chain.arm_head(0).unwrap();
    chain.set_head_running(0, true).unwrap();
    chain.control_interrupt(InterruptKind::CrtcVsync, true);
    chain
        .queue_flip(FlipRequest {
            present_id: 1,
            address: VA0,
            segment: 0,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
        })
        .unwrap();
    assert!(accept_proven_vblank(
        &mut chain,
        0,
        VA1,
        NotifierClass::C67dCore,
        &FINISHED,
        100,
        true
    )
    .is_err());
    let begun = [0x4000_0301u32, 1, 0x1000, 0];
    assert!(accept_proven_vblank(
        &mut chain,
        0,
        VA0,
        NotifierClass::C67dCore,
        &begun,
        100,
        true
    )
    .is_err());
    assert_eq!(p.drain_latch(&latch).unwrap(), None);
    assert_eq!(p.current_fence(), 0, "no proven token, no completion");

    // Genuine accept mints; claim + drain completes the flip once.
    let token = accept_proven_vblank(
        &mut chain,
        0,
        VA0,
        NotifierClass::C67dCore,
        &FINISHED,
        100,
        true,
    )
    .unwrap();
    assert_eq!(token.proven_address(), VA0);
    assert!(latch.claim(&token));
    let batch = p.drain_latch(&latch).unwrap().expect("proven latch");
    assert_eq!(completions(&batch)[0], (1, CompletionKind::Flipped));
    assert_eq!(p.current_fence(), 1);
    assert_eq!(p.drain_latch(&latch).unwrap(), None, "exactly once");
}
