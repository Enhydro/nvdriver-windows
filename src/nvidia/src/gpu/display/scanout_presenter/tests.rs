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
        pa: 0x10_0000 + id * 0x0100_0000,
        size_bytes: PITCH as u64 * 1080,
        pitch_bytes: PITCH,
        format: PresentFormat::B8G8R8A8,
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
        format: PresentFormat::B8G8R8A8,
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

fn ack_head(f: &mut ScanoutPresenter, p: ProgrammedFlip) {
    if p.became_head {
        f.note_program_accepted(p.token).unwrap();
    }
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
        f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8),
        SubmitOutcome::Denied(GateDecision::Deny(DenyReason::NoOptIn))
    );
    let r = f.consult_gate();
    assert_eq!(r.decision, GateDecision::Deny(DenyReason::NoOptIn));
    assert_eq!(
        f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8),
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
    match f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => {
            assert_eq!(p.token, 1);
            assert!(p.became_head);
            assert_eq!(p.buffer, 0);
            assert_eq!(p.iso.pitch_units, 120);
            assert_eq!(p.iso.format, 0xcf);
            assert_eq!(p.iso.offset_units, (VA0 >> 8) as u32);
            f.note_program_accepted(p.token).unwrap();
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
                let p = match f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8) {
                    SubmitOutcome::Programmed(p) => p,
                    other => panic!("expected Programmed, got {other:?}"),
                };
                ack_head(&mut f, p);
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
    let p = match f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => p,
        other => panic!("expected Programmed, got {other:?}"),
    };
    ack_head(&mut f, p);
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
        f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8),
        SubmitOutcome::Denied(_)
    ));
    f.restart_after_tdr().unwrap();
    assert!(!f.gate_allowed(), "restart does not reopen the gate");
    f.consult_gate();
    assert!(f.gate_allowed());
    match f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => {
            assert_eq!(p.token, 2);
            f.note_program_accepted(p.token).unwrap();
        }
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
        f.submit_present(VA1, PITCH, PresentFormat::B8G8R8A8),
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

    match f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => {
            assert_eq!(p.token, 1);
            f.supersede_present(p.token).unwrap();
        }
        other => panic!("expected Programmed, got {other:?}"),
    }
    match f.submit_present(VA1, PITCH, PresentFormat::B8G8R8A8) {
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
    let p = match f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => p,
        other => panic!("expected Programmed, got {other:?}"),
    };
    ack_head(&mut f, p);
    let batch = f.drain_for_stop(777).unwrap();
    assert_eq!(batch.len, 1);
    assert!(!f.gate_allowed());
}

#[test]
fn scanline_and_fence_consistency() {
    // [V] Fence == completed token; scanline anchored at the latch ts.
    let mut f = facade(true);
    f.consult_gate();
    let p = match f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => p,
        other => panic!("expected Programmed, got {other:?}"),
    };
    ack_head(&mut f, p);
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
        ScanoutPresenter::plan_registration_backing(
            &alloc,
            handle.base,
            0,
            PresentFormat::B8G8R8A8
        ),
        Err(PresenterError::Chain(FlipChainError::NullAddress))
    );
    let planned = ScanoutPresenter::plan_registration_backing(
        &alloc,
        handle.base,
        0x2000_0000,
        PresentFormat::B8G8R8A8,
    )
    .unwrap();
    assert_eq!(planned.gpu_va, 0x2000_0000);
    assert_eq!(planned.pa, handle.base);
    assert_eq!(planned.size_bytes, PITCH as u64 * 1080);
    assert_eq!(planned.alloc_id, handle.id as u64);

    let mut f = ScanoutPresenter::new(0, 0, 0x100, 2, timing(), config(true)).unwrap();
    f.consult_gate();
    f.register_buffer(1, backing(2, VA1)).unwrap();
    f.note_buffer_resident(1, true).unwrap();
    f.register_buffer(0, planned).unwrap();
    f.note_buffer_resident(0, false).unwrap();
    match f.submit_present(0x2000_0000, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Rejected(FlipChainError::NotResident) => {}
        other => panic!("expected NotResident rejection, got {other:?}"),
    }
    f.note_buffer_resident(0, true).unwrap();
    let p = match f.submit_present(0x2000_0000, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => p,
        other => panic!("expected Programmed, got {other:?}"),
    };
    ack_head(&mut f, p);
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
    let p1 = match f.submit_present(VA1, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => p,
        other => panic!("expected Programmed, got {other:?}"),
    };
    ack_head(&mut f, p1);
    assert!(latch.claim(&mint(200, VA1)));
    f.drain_latch(&latch).unwrap().unwrap();
    assert!(f.unregister_buffer(0).unwrap().is_some());
    // The retired VA is quarantined until the kernel proof clear:
    // submit is refused before any chain slot/address resolution.
    match f.submit_present(0x2000_0000, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Rejected(FlipChainError::ProofPending) => {}
        other => panic!("expected ProofPending, got {other:?}"),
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
    assert!(f.unregister_buffer(0).unwrap().is_some());
    assert!(f.session.is_resident(0));
    assert!(f.unregister_buffer(1).unwrap().is_some());
    assert!(!f.session.is_resident(0));
}

#[test]
fn plan_rejects_non_b8_and_bad_phys_base() {
    // [V] F3/F5: the C3 registration plan pins B8G8R8A8 and derives
    // the backing only from a valid physical base inside the bound
    // allocation (range + 1024-byte alignment both ends).
    use crate::gpu::vram_vaspace_model::{
        AllocAlign, AllocError, PhysicalMemory, PhysicalSegmentKind, ScanoutAlloc, ScanoutArch,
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
    let plan = |pa: u64, va: u64, format: PresentFormat| {
        ScanoutPresenter::plan_registration_backing(&alloc, pa, va, format)
    };
    assert_eq!(
        plan(handle.base, 0x2000_0000, PresentFormat::X8R8G8B8),
        Err(PresenterError::Chain(FlipChainError::UnsupportedFormat))
    );
    assert_eq!(
        plan(handle.base - 0x1000, 0x2000_0000, PresentFormat::B8G8R8A8),
        Err(PresenterError::Alloc(AllocError::OutOfRange))
    );
    assert_eq!(
        plan(
            handle.base + alloc.size,
            0x2000_0000,
            PresentFormat::B8G8R8A8
        ),
        Err(PresenterError::Alloc(AllocError::OutOfRange))
    );
    assert_eq!(
        plan(handle.base + 0x200, 0x2000_0000, PresentFormat::B8G8R8A8),
        Err(PresenterError::Alloc(AllocError::InvalidAlignment))
    );
    assert_eq!(
        plan(handle.base, 0x2000_0200, PresentFormat::B8G8R8A8),
        Err(PresenterError::Alloc(AllocError::InvalidAlignment))
    );
    let backing = plan(handle.base, 0x2000_0000, PresentFormat::B8G8R8A8).unwrap();
    assert_eq!(backing.format, PresentFormat::B8G8R8A8);
    assert_eq!(backing.pa, handle.base);
    assert_eq!(backing.alloc_id, handle.id as u64);
}

#[test]
fn register_rejects_alias_and_non_b8_format() {
    // [V] F2/F3: registration uniqueness (VA, alloc id, phys range)
    // keeps core resolution identical to the kernel's first match;
    // non-B8 backings are refused at the facade.
    let mut f = ScanoutPresenter::new(0, 0, 0x100, 2, timing(), config(true)).unwrap();
    f.consult_gate();
    f.register_buffer(0, backing(1, VA0)).unwrap();
    assert_eq!(
        f.register_buffer(1, backing(2, VA0)),
        Err(PresenterError::Chain(FlipChainError::AliasedBuffer))
    );
    assert_eq!(
        f.register_buffer(1, backing(1, VA1)),
        Err(PresenterError::Chain(FlipChainError::AliasedBuffer))
    );
    let mut overlap = backing(9, VA1);
    overlap.pa = 0x10_0000 + 0x0100_0000;
    assert_eq!(
        f.register_buffer(1, overlap),
        Err(PresenterError::Chain(FlipChainError::AliasedBuffer))
    );
    let mut x8 = backing(9, VA1);
    x8.format = PresentFormat::X8R8G8B8;
    assert_eq!(
        f.register_buffer(1, x8),
        Err(PresenterError::Chain(FlipChainError::UnsupportedFormat))
    );
    f.register_buffer(1, backing(2, VA1)).unwrap();
}

#[test]
fn submit_rejects_format_mismatch() {
    // [V] F3: a submit may not diverge from the registered format.
    let mut f = facade(true);
    f.consult_gate();
    match f.submit_present(VA0, PITCH, PresentFormat::X8R8G8B8) {
        SubmitOutcome::Rejected(FlipChainError::FormatMismatch) => {}
        other => panic!("expected FormatMismatch, got {other:?}"),
    }
    assert!(matches!(
        f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8),
        SubmitOutcome::Programmed(_)
    ));
}

#[test]
fn unregister_clears_session_and_quarantines_until_proof_clear() {
    // [V] F1/F4: unregister clears the latched session address and
    // hides the source, quarantines the VA (same-VA reuse refused),
    // and fences stale retraces; only after the kernel proof clear
    // can the VA be reused, and only post-fence vblanks complete.
    let mut f = facade(true);
    f.consult_gate();
    f.set_primary_address(1, VA0).unwrap();
    f.session.set_visibility(0, true).unwrap();
    assert_eq!(f.session.latched_address(0), Some(VA0));
    assert!(f.session.is_visible(0));

    let invalidation = f.unregister_buffer(0).unwrap().unwrap();
    assert_eq!(invalidation.gpu_va, VA0);
    assert_eq!(invalidation.source_id, 0);
    assert_eq!(invalidation.pa, backing(1, VA0).pa);
    assert_eq!(invalidation.size_bytes, backing(1, VA0).size_bytes);
    assert_eq!(f.pending_proof_invalidations(), 1);
    assert_eq!(f.session.latched_address(0), None);
    assert!(!f.session.is_visible(0));
    assert!(f.session.check_invariants(0));

    // Same-VA registration and submit are refused until the clear.
    assert_eq!(
        f.register_buffer(0, backing(3, VA0)),
        Err(PresenterError::Chain(FlipChainError::ProofPending))
    );
    match f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Rejected(FlipChainError::ProofPending) => {}
        other => panic!("expected ProofPending, got {other:?}"),
    }
    // Wrong generation and ts=0 do not unlock the VA.
    let mut wrong = invalidation;
    wrong.generation = wrong.generation.saturating_add(1);
    assert_eq!(
        f.note_proof_cleared(wrong, 900),
        Err(PresenterError::Chain(
            FlipChainError::StaleProofInvalidation
        ))
    );
    assert_eq!(
        f.note_proof_cleared(invalidation, 0),
        Err(PresenterError::Chain(FlipChainError::InvalidTimestamp))
    );

    f.note_proof_cleared(invalidation, 1000).unwrap();
    assert_eq!(f.pending_proof_invalidations(), 0);
    assert_eq!(f.proof_clear_fence_ts(), 1000);
    assert_eq!(
        f.note_proof_cleared(invalidation, 1000),
        Err(PresenterError::Chain(
            FlipChainError::StaleProofInvalidation
        ))
    );

    f.register_buffer(0, backing(3, VA0)).unwrap();
    f.note_buffer_resident(0, true).unwrap();

    // A retrace minted before the clear cannot complete the new
    // same-VA token (ABA guard).
    let p = match f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => p,
        other => panic!("expected Programmed, got {other:?}"),
    };
    ack_head(&mut f, p);
    let stale = mint(900, VA0);
    assert_eq!(
        f.on_vblank(&stale),
        Err(PresenterError::Chain(FlipChainError::StaleProof))
    );
    assert_eq!(f.current_fence(), 0);
    // A genuine post-clear retrace completes exactly once.
    let good = mint(1100, VA0);
    let batch = f.on_vblank(&good).unwrap();
    assert_eq!(flipped_in(&batch)[0], (1, 1100));
    assert_eq!(f.current_fence(), 1);
}

#[test]
fn facade_register_over_occupied_slot_refused() {
    // [V] R1 probe: a live slot is BufferInUse (no certificate issued,
    // no replacement), and a later replacement starts non-resident —
    // residency can never be inherited across registrations.
    let mut f = facade(true);
    f.consult_gate();
    let replacement = ScanoutBacking {
        alloc_id: 5,
        gpu_va: 0x2000_0000,
        pa: 0x10_0000 + 5 * 0x0100_0000,
        size_bytes: PITCH as u64 * 1080,
        pitch_bytes: PITCH,
        format: PresentFormat::B8G8R8A8,
    };
    assert_eq!(
        f.register_buffer(0, replacement),
        Err(PresenterError::Chain(FlipChainError::BufferInUse))
    );
    assert_eq!(f.pending_proof_invalidations(), 0);
    assert_eq!(f.chain().slot(0).unwrap().backing.unwrap().gpu_va, VA0);
    assert!(f.chain().slot(0).unwrap().resident);

    // Unregister first (certificate path), then the replacement is
    // accepted but starts non-resident.
    let invalidation = f.unregister_buffer(0).unwrap().unwrap();
    assert_eq!(invalidation.gpu_va, VA0);
    f.register_buffer(0, replacement).unwrap();
    assert!(!f.chain().slot(0).unwrap().resident);
    match f.submit_present(0x2000_0000, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Rejected(FlipChainError::NotResident) => {}
        other => panic!("expected NotResident, got {other:?}"),
    }
    f.note_buffer_resident(0, true).unwrap();
    assert!(matches!(
        f.submit_present(0x2000_0000, PITCH, PresentFormat::B8G8R8A8),
        SubmitOutcome::Programmed(_)
    ));
}

#[test]
fn pending_proof_rejects_overlapping_pa_across_va() {
    // [V] R2: the certificate carries the retired physical range; a new
    // VA/alloc overlapping that PA stays quarantined until the clear.
    let mut f = facade(true);
    f.consult_gate();
    let invalidation = f.unregister_buffer(0).unwrap().unwrap();
    let overlapping = ScanoutBacking {
        alloc_id: 9,
        gpu_va: 0x2000_0000,
        pa: invalidation.pa + 0x1000,
        size_bytes: PITCH as u64 * 1080,
        pitch_bytes: PITCH,
        format: PresentFormat::B8G8R8A8,
    };
    assert_eq!(
        f.register_buffer(0, overlapping),
        Err(PresenterError::Chain(FlipChainError::ProofPending))
    );
    f.note_proof_cleared(invalidation, 1000).unwrap();
    f.register_buffer(0, overlapping).unwrap();
}

#[test]
fn proof_certificate_is_source_scoped() {
    // [V] R3: equal VA/alloc/PA/range/generation certificates from two
    // presenters are distinct; another source's clear cannot consume.
    let mut a = ScanoutPresenter::new(0, 0, 0x100, 2, timing(), config(true)).unwrap();
    let mut b = ScanoutPresenter::new(1, 0, 0x100, 2, timing(), config(true)).unwrap();
    a.register_buffer(0, backing(1, VA0)).unwrap();
    b.register_buffer(0, backing(1, VA0)).unwrap();
    let ca = a.unregister_buffer(0).unwrap().unwrap();
    let cb = b.unregister_buffer(0).unwrap().unwrap();
    assert_eq!(ca.generation, cb.generation);
    assert_eq!(ca.gpu_va, cb.gpu_va);
    assert_eq!(ca.pa, cb.pa);
    assert_eq!(ca.size_bytes, cb.size_bytes);
    assert_ne!(ca.source_id, cb.source_id);
    assert_eq!(
        b.note_proof_cleared(ca, 1000),
        Err(PresenterError::Chain(
            FlipChainError::StaleProofInvalidation
        ))
    );
    b.note_proof_cleared(cb, 1000).unwrap();
    assert_eq!(b.pending_proof_invalidations(), 0);
    assert_eq!(a.pending_proof_invalidations(), 1);
}

#[test]
fn proof_pending_full_fails_closed() {
    // [V] R5: the pending array is MAX_BUFFERS and fails closed; a lost
    // clear blocks further unregister/registration at overlapping
    // identities until a certificate is consumed (sole-consumer duty).
    let mut f = ScanoutPresenter::new(0, 0, 0x100, 4, timing(), config(true)).unwrap();
    let mut i = 0;
    while i < 4 {
        f.register_buffer(
            i,
            ScanoutBacking {
                alloc_id: (i + 1) as u64,
                gpu_va: 0x1000_0000 + i as u64 * 0x0100_0000,
                pa: 0x1000_0000 + i as u64 * 0x0100_0000,
                size_bytes: PITCH as u64 * 1080,
                pitch_bytes: PITCH,
                format: PresentFormat::B8G8R8A8,
            },
        )
        .unwrap();
        i += 1;
    }
    i = 0;
    while i < 4 {
        assert!(f.unregister_buffer(i).unwrap().is_some());
        i += 1;
    }
    assert_eq!(f.pending_proof_invalidations(), 4);
    f.register_buffer(
        0,
        ScanoutBacking {
            alloc_id: 9,
            gpu_va: 0x2000_0000,
            pa: 0x9000_0000,
            size_bytes: PITCH as u64 * 1080,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
        },
    )
    .unwrap();
    assert_eq!(f.pending_proof_invalidations(), 4);
    assert!(
        f.chain().slot(0).unwrap().backing.is_some(),
        "post-register slot backing"
    );
    assert_eq!(
        f.unregister_buffer(0),
        Err(PresenterError::Chain(FlipChainError::ProofPending))
    );
    assert!(f.chain().slot(0).unwrap().backing.is_some());
    assert_eq!(f.pending_proof_invalidations(), 4);
}

#[test]
fn presenter_accepted_flips_exactly_once() {
    // [V] Caller-owned ack: accepted head -> one Flipped completion.
    let mut f = facade(true);
    f.consult_gate();
    let p = match f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => p,
        other => panic!("expected Programmed, got {other:?}"),
    };
    assert!(p.became_head);
    f.note_program_accepted(p.token).unwrap();
    let batch = f.on_vblank(&mint(1000, VA0)).unwrap();
    assert_eq!(flipped_in(&batch)[0], (p.token, 1000));
    assert_eq!(f.current_fence(), p.token);
    let again = f.on_vblank(&mint(2000, VA0)).unwrap();
    assert_eq!(flipped_in(&again)[0].0, 0, "no second flip");
    assert_eq!(f.current_fence(), p.token);
}

#[test]
fn presenter_refused_cancels_without_flip() {
    // [V] Caller-owned refusal: Complete{Cancelled}, no NotifyVsync,
    // never Flipped, no wedge.
    let mut f = facade(true);
    f.consult_gate();
    let p = match f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => p,
        other => panic!("expected Programmed, got {other:?}"),
    };
    let batch = f.note_program_refused(p.token, 100).unwrap();
    let mut notifies = 0;
    let mut cancels = 0;
    let mut flips = 0;
    let mut i = 0;
    while i < batch.len {
        match batch.get(i) {
            Some(FlipChainOutcome::NotifyVsync { .. }) => notifies += 1,
            Some(FlipChainOutcome::Complete(done)) if done.kind == CompletionKind::Cancelled => {
                cancels += 1
            }
            Some(FlipChainOutcome::Complete(done)) if done.kind == CompletionKind::Flipped => {
                flips += 1
            }
            _ => {}
        }
        i += 1;
    }
    assert_eq!(notifies, 0);
    assert_eq!(cancels, 1);
    assert_eq!(flips, 0);
    assert_eq!(f.current_fence(), p.token);
    let later = f.on_vblank(&mint(1000, VA0)).unwrap();
    assert_eq!(flipped_in(&later)[0].0, 0);
}

#[test]
fn presenter_unacked_sheds_notify_only() {
    // [V] Fail-closed: an unaccepted head sheds NotifyVsync-only and
    // stays queued; the ack then lets the next proof complete it once.
    let mut f = facade(true);
    f.consult_gate();
    let p = match f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => p,
        other => panic!("expected Programmed, got {other:?}"),
    };
    let shed = f.on_vblank(&mint(1000, VA0)).unwrap();
    assert_eq!(flipped_in(&shed)[0].0, 0);
    assert_eq!(f.current_fence(), 0);
    assert_eq!(f.chain().pending_len(), 1);
    f.note_program_accepted(p.token).unwrap();
    let batch = f.on_vblank(&mint(2000, VA0)).unwrap();
    assert_eq!(flipped_in(&batch)[0], (p.token, 2000));
    assert_eq!(f.current_fence(), p.token);
}

#[test]
fn presenter_flip_waits_for_surface_write_fence() {
    // [V] Presenter lifecycle ordering: no flip is submitted before the
    // surface write sequence reaches fence retirement; a failed sequence
    // can never release a flip; after the fence the presenter accepts.
    use crate::gpu::present_blit_model::{
        plan_blit, BlitBudget, BlitEndpoints, BlitPlan, BlitSurface, DirtyRect, ScanTiling,
        WriteSequence, WriteSequenceError, WriteStep,
    };

    let mut f = facade(true);
    assert_eq!(f.consult_gate().decision, GateDecision::Allow);
    let surface = BlitSurface {
        width_px: 1920,
        height_px: 1080,
        pitch_bytes: PITCH,
        bytes_per_pixel: 4,
    };
    let endpoints = BlitEndpoints {
        src_sysmem_va: 0x1000_0000,
        src_sysmem_pa: 0x2000_0000,
        dst_scanout_va: VA0,
        dst_scanout_pa: 0x10_0000,
    };
    let dirty = [DirtyRect {
        x: 0,
        y: 0,
        w: 64,
        h: 16,
    }];
    let mut plan = BlitPlan::empty();
    plan_blit(
        &surface,
        ScanTiling::PitchLinear,
        PITCH as u64,
        &endpoints,
        &dirty,
        &BlitBudget::default_1080p60(),
        false,
        0x501,
        &mut plan,
    )
    .unwrap();
    let mut seq = WriteSequence::begin(&plan).unwrap();
    assert!(!seq.flip_allowed());
    assert_eq!(
        f.chain().pending_len(),
        0,
        "no flip submitted before the fence"
    );

    let mut failed = seq;
    failed.abort(WriteStep::Copy);
    assert!(!failed.flip_allowed());
    assert_eq!(
        failed.program_flip(),
        Err(WriteSequenceError::Failed(WriteStep::Copy))
    );

    seq.note_copy_complete().unwrap();
    seq.flush_dirty().unwrap();
    seq.submit_fence().unwrap();
    assert!(!seq.flip_allowed(), "fence submitted but not retired");
    seq.note_fence_complete().unwrap();
    assert!(seq.flip_allowed());
    seq.program_flip().unwrap();

    match f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => {
            assert!(p.became_head);
            f.note_program_accepted(p.token).unwrap();
        }
        other => panic!("expected Programmed after fence, got {other:?}"),
    }
}
