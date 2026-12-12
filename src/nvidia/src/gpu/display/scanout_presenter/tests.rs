//! Tests for `scanout_presenter` (`[A]` vectors + deterministic
//! ISR/DPC interleavings, no VM/H).
use super::*;
use crate::gpu::display::evo_notifier::NotifierClass;
use crate::gpu::display::flip_chain_model::{CompletionKind, FlipChainOutcome, FlipTiming};
use crate::gpu::display::present_model::{FlipRequest, InterruptKind};
use crate::hw_gate::{DenyReason, GateDecision};

const VA0: u64 = 0x1000_2000;
const VA1: u64 = 0x1008_2000;
const PITCH: u32 = 7680;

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

fn config(opt_in: bool) -> PresenterConfig {
    PresenterConfig {
        opt_in_present: opt_in,
        prev_boot_abrupt: false,
        ack_crash: false,
        ctx_dma: 0xbeef_0001,
        ctxdma_base: 0,
    }
}

fn facade(opt_in: bool) -> ScanoutPresenter {
    let mut f = ScanoutPresenter::new(0, 0, 0x100, 2, timing(), config(opt_in)).unwrap();
    f.register_buffer(0, backing(1, VA0)).unwrap();
    f.register_buffer(1, backing(2, VA1)).unwrap();
    f.note_buffer_resident(0, true).unwrap();
    f.note_buffer_resident(1, true).unwrap();
    f
}

const FINISHED: [u32; 4] = [0x8000_0301, 1, 0x1000, 0];

/// Mint a proven token the only legal way: queue a flip into a fresh
/// chain and run the proven accept path (A4).
fn mint(ts: u64, addr: u64) -> ProvenVblankToken {
    let mut ch = VblankNotifyChain::new(0x100, 2200, 1125, 1080);
    ch.arm_head(0).unwrap();
    ch.set_head_running(0, true).unwrap();
    ch.control_interrupt(InterruptKind::CrtcVsync, true);
    ch.queue_flip(FlipRequest {
        present_id: 1,
        address: addr,
        segment: 0,
        pitch_bytes: PITCH,
        format: PresentFormat::X8R8G8B8,
    })
    .unwrap();
    let token = accept_proven_vblank(
        &mut ch,
        0,
        addr,
        NotifierClass::C67dCore,
        &FINISHED,
        ts,
        true,
    )
    .unwrap();
    assert_eq!(token.ts_ns(), ts);
    assert!(token.vsync_boundary());
    assert_eq!(token.proven_address(), addr);
    token
}

fn flipped_in(batch: &FlipChainBatch) -> [(u64, u64); 4] {
    let mut out = [(0u64, 0u64); 4];
    let mut n = 0;
    let mut i = 0;
    while i < batch.len {
        if let Some(FlipChainOutcome::Complete(done)) = batch.get(i) {
            if done.kind == CompletionKind::Flipped && n < 4 {
                out[n] = (done.token, done.ts_ns);
                n += 1;
            }
        }
        i += 1;
    }
    out
}

#[test]
fn gate_closed_zero_completions() {
    // [V] Fresh facade + denied consult: submits denied, hardware
    // events dropped, fence/counters frozen — today's exact
    // no-vblank state.
    let mut f = facade(false);
    assert_eq!(
        f.submit_present(VA0, PITCH, PresentFormat::X8R8G8B8),
        SubmitOutcome::Denied(GateDecision::Deny(DenyReason::NoOptIn))
    );
    let r = f.consult_gate();
    assert_eq!(r.decision, GateDecision::Deny(DenyReason::NoOptIn));
    assert_eq!(
        f.submit_present(VA0, PITCH, PresentFormat::X8R8G8B8),
        SubmitOutcome::Denied(GateDecision::Deny(DenyReason::NoOptIn))
    );
    let latch = AtomicVblankLatch::new();
    assert!(latch.claim(&mint(1000, VA0)));
    let batch = f.drain_latch(&latch).unwrap().unwrap();
    assert_eq!(batch.len, 0);
    let batch = f.on_vblank(&mint(2000, VA0)).unwrap();
    assert_eq!(batch.len, 0);
    assert_eq!(f.current_fence(), 0);
    assert_eq!(f.chain().counters().hw_events, 0);
    assert_eq!(f.chain().pending_len(), 0);
}

#[test]
fn gate_open_program_latch_fence() {
    // [V] Consult allows -> submit returns programming payloads ->
    // ISR latch + DPC drain completes the token at the latch ts.
    let mut f = facade(true);
    let r = f.consult_gate();
    assert_eq!(r.decision, GateDecision::Allow);
    match f.submit_present(VA0, PITCH, PresentFormat::X8R8G8B8) {
        SubmitOutcome::Programmed(p) => {
            assert_eq!(p.token, 1);
            assert_eq!(p.buffer, 0);
            assert_eq!(p.iso.pitch_units, 120);
            assert_eq!(p.iso.format, 0xe6);
            assert_eq!(p.iso.offset_units, (VA0 >> 8) as u32);
        }
        other => panic!("expected Programmed, got {other:?}"),
    }
    assert_eq!(f.current_fence(), 0, "no completion before hardware latch");
    let latch = AtomicVblankLatch::new();
    assert!(latch.claim(&mint(1000, VA0)));
    let batch = f.drain_latch(&latch).unwrap().unwrap();
    assert_eq!(flipped_in(&batch)[0], (1, 1000));
    assert_eq!(f.current_fence(), 1);
    assert_eq!(f.get_scanline(1000), Some((0, false)));
}

#[test]
fn latch_ring_fifo_and_full_shed() {
    // [V] N2 ring semantics: FIFO drain, claim sheds (counted) only
    // when the 64-deep ring is full; drained slots reuse in order.
    let latch = AtomicVblankLatch::new();
    let mut i = 0u64;
    while i < 65 {
        let ok = latch.claim(&mint(100 + i, VA0));
        assert_eq!(ok, i < 64, "claim {i}");
        i += 1;
    }
    let stats = latch.stats();
    assert_eq!(stats.claimed, 64);
    assert_eq!(stats.dropped_ring_full, 1);
    assert_eq!(latch.len(), 64);
    let first = latch.drain_one().unwrap();
    assert_eq!(first.generation, 1);
    assert_eq!(first.ts_ns, 100);
    assert_eq!(first.proven_address, VA0);
    let second = latch.drain_one().unwrap();
    assert_eq!(second.ts_ns, 101);
    assert_eq!(latch.stats().drained, 2);
    assert_eq!(latch.len(), 62);
    assert!(latch.pending());
}

#[test]
fn isr_dpc_interleavings_exactly_once_no_loss() {
    // [V] All 12 interleavings of {set@100, set@300, drain, drain}
    // against a gate-open facade with one staged flip: the flip
    // completes at most once, only via a drain after a set, with that
    // set's ts; latch accounting always balances.
    let mut pa = 0usize;
    while pa < 4 {
        let mut pb = 0usize;
        while pb < 4 {
            if pb != pa {
                // ops: 0..4, A at pa, B at pb, D elsewhere.
                let mut f = facade(true);
                f.consult_gate();
                assert!(matches!(
                    f.submit_present(VA0, PITCH, PresentFormat::X8R8G8B8),
                    SubmitOutcome::Programmed(_)
                ));
                let latch = AtomicVblankLatch::new();
                let mut completions = [(0u64, 0u64); 4];
                let mut ncomp = 0usize;
                let mut successful_drains = 0u64;
                // FIFO of claimed ts values awaiting drain (ring order).
                let mut pending_ts = [0u64; 2];
                let mut pending_n = 0usize;
                let mut sets_done = 0u64;
                let mut step = 0usize;
                while step < 4 {
                    if step == pa || step == pb {
                        // Hardware timestamps increase with set order.
                        let ts = if sets_done == 0 { 100 } else { 300 };
                        assert!(latch.claim(&mint(ts, VA0)));
                        if pending_n < 2 {
                            pending_ts[pending_n] = ts;
                            pending_n += 1;
                        }
                        sets_done += 1;
                    } else {
                        let before = ncomp;
                        let batch = f.drain_latch(&latch).unwrap();
                        if let Some(b) = batch {
                            successful_drains += 1;
                            for (token, ts) in flipped_in(&b) {
                                if token != 0 && ncomp < 4 {
                                    completions[ncomp] = (token, ts);
                                    ncomp += 1;
                                }
                            }
                            if ncomp > before {
                                // Ring is FIFO: completion stamps the
                                // oldest undrained latch's ts.
                                assert_eq!(
                                    completions[before].1, pending_ts[0],
                                    "pa={pa} pb={pb}: completion ts must be the drained latch ts"
                                );
                                pending_ts[0] = pending_ts[1];
                                pending_n -= 1;
                            }
                        }
                    }
                    step += 1;
                }
                assert!(
                    ncomp <= 1,
                    "pa={pa} pb={pb}: exactly-once violated: {completions:?}"
                );
                if successful_drains > 0 {
                    assert_eq!(
                        ncomp, 1,
                        "pa={pa} pb={pb}: a drained latch with a staged flip must complete it"
                    );
                } else {
                    assert_eq!(ncomp, 0, "pa={pa} pb={pb}");
                }
                assert_eq!(
                    if ncomp == 0 { 0 } else { completions[0].0 },
                    f.current_fence()
                );
                let stats = latch.stats();
                assert_eq!(stats.claimed, 2);
                assert_eq!(
                    stats.claimed,
                    stats.drained + stats.dropped_ring_full + latch.len(),
                    "pa={pa} pb={pb}: latch accounting must balance"
                );
            }
            pb += 1;
        }
        pa += 1;
    }
}

#[test]
fn tdr_and_stop_drains_close_gate() {
    // [V] TDR drain retires staged flips as cancellations and closes
    // the gate; restart + re-consult reopens with continuing tokens.
    // Dx-disable is a terminal stop drain.
    let mut f = facade(true);
    f.consult_gate();
    assert!(matches!(
        f.submit_present(VA0, PITCH, PresentFormat::X8R8G8B8),
        SubmitOutcome::Programmed(_)
    ));
    let batch = f.drain_for_tdr(5000).unwrap();
    let mut kinds = [CompletionKind::Flipped; 2];
    let mut n = 0;
    let mut i = 0;
    while i < batch.len {
        if let Some(FlipChainOutcome::Complete(done)) = batch.get(i) {
            if n < 2 {
                kinds[n] = done.kind;
                n += 1;
            }
        }
        i += 1;
    }
    assert_eq!(kinds[0], CompletionKind::FailedHonest);
    assert_eq!(f.current_fence(), 1);
    assert!(!f.gate_allowed());
    assert!(matches!(
        f.submit_present(VA0, PITCH, PresentFormat::X8R8G8B8),
        SubmitOutcome::Denied(_)
    ));
    f.restart_after_tdr().unwrap();
    assert!(!f.gate_allowed(), "restart does not reopen the gate");
    f.consult_gate();
    assert!(f.gate_allowed());
    match f.submit_present(VA0, PITCH, PresentFormat::X8R8G8B8) {
        SubmitOutcome::Programmed(p) => assert_eq!(p.token, 2),
        other => panic!("expected Programmed token 2, got {other:?}"),
    }
    // Token 2 is still staged: dx-disable retires it as a cancellation.
    let batch = f.dx_disable(9000).unwrap();
    assert_eq!(batch.len, 1);
    assert_eq!(
        flipped_in(&batch)[0],
        (0, 0),
        "no successful flip at disable"
    );
    assert!(matches!(
        f.submit_present(VA1, PITCH, PresentFormat::X8R8G8B8),
        SubmitOutcome::Denied(_)
    ));
}

#[test]
fn set_primary_address_mirrors_into_session() {
    // [V] Session address latch requires a resident matching buffer.
    let mut f = facade(false);
    f.set_primary_address(1, VA0).unwrap();
    assert_eq!(f.session().presenter.sources[0].programmed_address, VA0);
    f.note_buffer_resident(0, false).unwrap();
    f.note_buffer_resident(1, false).unwrap();
    assert_eq!(
        f.set_primary_address(1, VA0),
        Err(PresenterError::Session(ScanoutError::NotResident))
    );
    assert_eq!(
        f.set_primary_address(1, 0xDEAD_0000),
        Err(PresenterError::Session(ScanoutError::NotResident))
    );
}

#[test]
fn accessor_and_cancel_paths() {
    // [V] Gate opt-in flip + decision readback, latch peek (no
    // consume), cancel/supersede facades, stop drain.
    let closed = PresenterConfig::closed();
    assert!(!closed.opt_in_present);
    assert_eq!(closed.ctx_dma, 0);
    let mut f = facade(false);
    f.set_gate_opt_in(true);
    let r = f.consult_gate();
    assert_eq!(r.decision, GateDecision::Allow);
    assert_eq!(f.last_gate_decision(), Some(GateDecision::Allow));
    assert!(f.gate_allowed());

    let latch = AtomicVblankLatch::new();
    assert!(latch.claim(&mint(100, VA0)));
    assert!(latch.pending());
    assert_eq!(latch.len(), 1);

    match f.submit_present(VA0, PITCH, PresentFormat::X8R8G8B8) {
        SubmitOutcome::Programmed(p) => {
            assert_eq!(p.token, 1);
            f.supersede_present(p.token).unwrap();
        }
        other => panic!("expected Programmed, got {other:?}"),
    }
    match f.submit_present(VA1, PITCH, PresentFormat::X8R8G8B8) {
        SubmitOutcome::Programmed(p) => {
            assert_eq!(p.token, 2);
            f.cancel_present(p.token).unwrap();
        }
        other => panic!("expected Programmed, got {other:?}"),
    }
    let batch = f.drain_latch(&latch).unwrap().unwrap();
    let mut kinds = [CompletionKind::Flipped; 2];
    let mut n = 0;
    let mut i = 0;
    while i < batch.len {
        if let Some(FlipChainOutcome::Complete(done)) = batch.get(i) {
            if n < 2 {
                kinds[n] = done.kind;
                n += 1;
            }
        }
        i += 1;
    }
    assert_eq!(kinds[0], CompletionKind::Superseded);
    assert_eq!(kinds[1], CompletionKind::Cancelled);

    // Stop drain path on a fresh staged flip.
    let mut f = facade(true);
    f.consult_gate();
    assert!(matches!(
        f.submit_present(VA0, PITCH, PresentFormat::X8R8G8B8),
        SubmitOutcome::Programmed(_)
    ));
    let batch = f.drain_for_stop(777).unwrap();
    assert_eq!(batch.len, 1);
    assert!(!f.gate_allowed());
}

#[test]
fn scanline_and_fence_consistency() {
    // [V] Fence == completed token; scanline anchored at the latch ts.
    let mut f = facade(true);
    f.consult_gate();
    assert!(matches!(
        f.submit_present(VA0, PITCH, PresentFormat::X8R8G8B8),
        SubmitOutcome::Programmed(_)
    ));
    assert_eq!(f.get_scanline(1000), None);
    f.on_vblank(&mint(1000, VA0)).unwrap();
    let period = timing().frame_period_ns();
    assert_eq!(f.get_scanline(999), None);
    assert_eq!(f.get_scanline(1000), Some((0, false)));
    let blank = f.get_scanline(1000 + period * 1100 / 1125).unwrap();
    assert!(blank.1);
    assert_eq!(f.current_fence(), 1);
    assert_eq!(f.chain().last_emitted_token(), 1);
}

#[test]
fn registration_lifecycle_plan_register_resident_teardown() {
    // [V] S2 core contract: plan backing from a bound allocation ->
    // register (not resident) -> resident -> submit/latch ->
    // unregister refused while on screen -> frees after next latch.
    use crate::gpu::vram_vaspace_model::{
        AllocAlign, PhysicalMemory, PhysicalSegmentKind, ScanoutAlloc, ScanoutArch,
        ScanoutGeometry, ScanoutLayout,
    };
    let mut mem = PhysicalMemory::new(
        0x1_0000_0000,
        1u64 << 30,
        256u64 << 20,
        0x2_0000_0000,
        1u64 << 30,
    )
    .unwrap();
    let handle = mem
        .alloc(
            PhysicalSegmentKind::VramInvisible,
            9u64 << 20,
            AllocAlign::Page4k,
            true,
            false,
        )
        .unwrap();
    let alloc = ScanoutAlloc::bind(
        ScanoutArch::Ampere,
        &handle,
        ScanoutGeometry {
            width: 1920,
            height: 1080,
            bytes_per_pixel: 4,
            pitch_bytes: PITCH,
            layout: ScanoutLayout::Pitch,
        },
    )
    .unwrap();
    assert_eq!(
        ScanoutPresenter::plan_registration_backing(&alloc, handle.base, 0),
        Err(PresenterError::Chain(FlipChainError::NullAddress))
    );
    let backing =
        ScanoutPresenter::plan_registration_backing(&alloc, handle.base, 0x2000_0000).unwrap();
    assert_eq!(backing.gpu_va, 0x2000_0000);
    assert_eq!(backing.pa, handle.base);
    assert_eq!(backing.size_bytes, PITCH as u64 * 1080);
    assert_eq!(backing.alloc_id, handle.id as u64);

    let mut f = facade(true);
    f.consult_gate();
    f.register_buffer(0, backing).unwrap();
    f.note_buffer_resident(0, false).unwrap();
    match f.submit_present(0x2000_0000, PITCH, PresentFormat::X8R8G8B8) {
        SubmitOutcome::Rejected(FlipChainError::NotResident) => {}
        other => panic!("expected NotResident rejection, got {other:?}"),
    }
    f.note_buffer_resident(0, true).unwrap();
    assert!(matches!(
        f.submit_present(0x2000_0000, PITCH, PresentFormat::X8R8G8B8),
        SubmitOutcome::Programmed(_)
    ));
    // In flight: unregister refuses.
    assert_eq!(
        f.unregister_buffer(0),
        Err(PresenterError::Chain(FlipChainError::BufferInUse))
    );
    let latch = AtomicVblankLatch::new();
    assert!(latch.claim(&mint(100, 0x2000_0000)));
    let batch = f.drain_latch(&latch).unwrap().unwrap();
    assert_eq!(flipped_in(&batch)[0], (1, 100));
    // On screen: still refuses.
    assert_eq!(
        f.unregister_buffer(0),
        Err(PresenterError::Chain(FlipChainError::BufferInUse))
    );
    // Next flip on buffer 1 frees buffer 0 for teardown.
    assert!(matches!(
        f.submit_present(VA1, PITCH, PresentFormat::X8R8G8B8),
        SubmitOutcome::Programmed(_)
    ));
    assert!(latch.claim(&mint(200, VA1)));
    f.drain_latch(&latch).unwrap().unwrap();
    assert_eq!(f.unregister_buffer(0), Ok(()));
    // Facade resolution precedes the chain: unregistered address
    // rejects AddressMismatch before any chain slot check.
    match f.submit_present(0x2000_0000, PITCH, PresentFormat::X8R8G8B8) {
        SubmitOutcome::Rejected(FlipChainError::AddressMismatch) => {}
        other => panic!("expected AddressMismatch, got {other:?}"),
    }
}

#[test]
fn unregister_last_buffer_drops_session_residency() {
    // [V] S2 teardown: the session gate is the OR over chain slots,
    // so dropping the last resident registration must recompute it
    // to non-resident (no stale programmable session after teardown).
    // FlipChain requires 2..=4 buffers, so register/unregister both.
    let mut f = ScanoutPresenter::new(0, 0, 0x100, 2, timing(), config(true)).unwrap();
    f.consult_gate();
    f.register_buffer(0, backing(1, VA0)).unwrap();
    f.register_buffer(1, backing(2, VA1)).unwrap();
    f.note_buffer_resident(0, true).unwrap();
    f.note_buffer_resident(1, true).unwrap();
    assert!(f.session.is_resident(0));
    assert_eq!(f.unregister_buffer(0), Ok(()));
    assert!(f.session.is_resident(0));
    assert_eq!(f.unregister_buffer(1), Ok(()));
    assert!(!f.session.is_resident(0));
}
