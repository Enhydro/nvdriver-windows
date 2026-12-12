//! G6-1 fuzz/differential suite for `flip_chain_model`.
//!
//! Evidence `[V]` offline only (no VM, no GPU): seeded pseudo-random
//! operation streams (submit/cancel/supersede/hardware events/mode
//! flush/TDR drain/stop) assert the chain invariants after every step:
//! - completions are emitted ONLY by hardware/drain event calls
//!   (submit/cancel/supersede return tokens/errors, never batches);
//! - successful (`Flipped`) completions only ever come from hardware
//!   vblank batches, never from drains;
//! - emission is strictly token-ordered and exactly-once;
//! - `submitted == emitted + pending` (nothing lost, incl. at TDR/stop);
//! - fence/counters agree with the emitted history;
//! - identical seeds replay byte-identical logs (determinism).
//!
//! A differential leg drives the same flip sequence through
//! `present_model::ScanoutSession` and compares latch order/addresses.

use nv_win_core::gpu::display::flip_chain_model::{
    CompletionKind, DrainReason, FlipChain, FlipChainBatch, FlipChainCompletion, FlipChainOutcome,
    FlipSubmit, FlipTiming, HardwareVblank, SyncMode,
};
use nv_win_core::gpu::display::present_model::{
    FlipRequest, PresentFormat, PresentOp, ScanoutSession,
};
use nv_win_core::gpu::display::scanout_backing::ScanoutBacking;
use std::collections::HashSet;

const VAS: [u64; 4] = [0x1000_2000, 0x1008_2000, 0x1010_2000, 0x1018_2000];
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

fn chain4() -> FlipChain {
    let mut c = FlipChain::new(0, 4, timing()).unwrap();
    for (i, va) in VAS.iter().enumerate() {
        c.register_buffer(i, backing(i as u64 + 1, *va)).unwrap();
        c.note_buffer_resident(i, true).unwrap();
    }
    c
}

struct Lcg(u64);

impl Lcg {
    fn next(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn collect(
    batch: &FlipChainBatch,
    from_hardware: bool,
    emitted: &mut Vec<FlipChainCompletion>,
    log: &mut Vec<String>,
) {
    let mut i = 0;
    while i < batch.len {
        match batch.get(i) {
            Some(FlipChainOutcome::Complete(done)) => {
                if !from_hardware {
                    assert_ne!(
                        done.kind,
                        CompletionKind::Flipped,
                        "drain must never emit a successful flip"
                    );
                }
                log.push(format!(
                    "complete t={} b={} k={:?} ts={} a={:#x}",
                    done.token, done.buffer, done.kind, done.ts_ns, done.address
                ));
                emitted.push(done);
            }
            Some(FlipChainOutcome::ProgramFlip {
                token,
                buffer,
                address,
                ..
            }) => {
                log.push(format!("program t={token} b={buffer} a={address:#x}"));
            }
            Some(FlipChainOutcome::NotifyVsync { ts_ns: ts }) => {
                log.push(format!("vsync ts={ts}"));
            }
            None => {}
        }
        i += 1;
    }
}

fn run_seed(seed: u64, ops: usize) -> Vec<String> {
    let mut rng = Lcg(seed | 1);
    let mut c = chain4();
    let mut log: Vec<String> = Vec::new();
    let mut issued: HashSet<u64> = HashSet::new();
    let mut emitted: Vec<FlipChainCompletion> = Vec::new();
    let mut submitted_ok: u64 = 0;
    let mut ok_hw: u64 = 0;
    let mut ts: u64 = 0;
    let mut max_token_seen: u64 = 0;

    for _ in 0..ops {
        let op = rng.below(100);
        match op {
            0..=39 => {
                let buffer = rng.below(4) as usize;
                let sync = if rng.below(2) == 0 {
                    SyncMode::VsyncLocked
                } else {
                    SyncMode::Immediate
                };
                let r = c.submit(FlipSubmit {
                    buffer,
                    address: VAS[buffer],
                    segment: 1,
                    pitch_bytes: PITCH,
                    format: PresentFormat::B8G8R8A8,
                    sync,
                });
                match r {
                    Ok(token) => {
                        assert!(issued.insert(token), "token ids never reuse");
                        max_token_seen = max_token_seen.max(token);
                        submitted_ok += 1;
                        log.push(format!("submit b={buffer} -> {token}"));
                    }
                    Err(e) => log.push(format!("submit b={buffer} err {e:?}")),
                }
            }
            40..=49 => {
                let token = 1 + rng.below(max_token_seen.max(1));
                log.push(format!("cancel {token} -> {:?}", c.cancel(token)));
            }
            50..=59 => {
                let token = 1 + rng.below(max_token_seen.max(1));
                log.push(format!("supersede {token} -> {:?}", c.supersede(token)));
            }
            60..=84 => {
                ts += 1 + rng.below(1000);
                let boundary = rng.below(3) != 0;
                // Proven address: usually the head flip's address
                // (accepted proven event), sometimes a wrong one
                // (rejected, no state change).
                let proven_address = if rng.below(10) == 0 {
                    c.next_latch_address().wrapping_add(0x1000)
                } else {
                    c.next_latch_address()
                };
                match c.on_hardware_vblank(HardwareVblank {
                    ts_ns: ts,
                    vsync_boundary: boundary,
                    proven_address,
                }) {
                    Ok(batch) => {
                        ok_hw += 1;
                        collect(&batch, true, &mut emitted, &mut log);
                    }
                    Err(e) => log.push(format!("hw err {e:?}")),
                }
            }
            85..=89 => {
                ts += 1;
                match c.flush_for_mode_change(timing(), ts) {
                    Ok(batch) => collect(&batch, false, &mut emitted, &mut log),
                    Err(e) => log.push(format!("flush err {e:?}")),
                }
            }
            90..=93 => {
                log.push(format!("confirm -> {:?}", c.confirm_mode_change()));
            }
            94..=96 => {
                ts += 1;
                match c.drain(ts, DrainReason::TdrReset) {
                    Ok(batch) => collect(&batch, false, &mut emitted, &mut log),
                    Err(e) => log.push(format!("tdr-drain err {e:?}")),
                }
                log.push(format!(
                    "restart -> {:?}",
                    c.restart_after_tdr().map_err(|e| format!("{e:?}"))
                ));
            }
            97..=98 => {
                let token = 1 + rng.below(max_token_seen.max(1));
                log.push(format!("cancel2 {token} -> {:?}", c.cancel(token)));
            }
            _ => {
                ts += 1;
                match c.drain(ts, DrainReason::Stop) {
                    Ok(batch) => collect(&batch, false, &mut emitted, &mut log),
                    Err(e) => log.push(format!("stop-drain err {e:?}")),
                }
            }
        }

        // Invariants after every operation.
        let mut seen: HashSet<u64> = HashSet::new();
        let mut prev: u64 = 0;
        let mut flipped = 0u64;
        let mut cancelled = 0u64;
        let mut superseded = 0u64;
        let mut failed_honest = 0u64;
        for done in &emitted {
            assert!(issued.contains(&done.token), "emission of unissued token");
            assert!(done.token > prev, "emissions strictly token-ordered");
            assert!(seen.insert(done.token), "exactly-once emission");
            prev = done.token;
            match done.kind {
                CompletionKind::Flipped => flipped += 1,
                CompletionKind::Cancelled => cancelled += 1,
                CompletionKind::Superseded => superseded += 1,
                CompletionKind::FailedHonest => failed_honest += 1,
            }
        }
        assert_eq!(
            submitted_ok,
            emitted.len() as u64 + c.pending_len() as u64,
            "nothing lost: submitted == emitted + pending"
        );
        assert_eq!(c.last_emitted_token(), prev, "fence == last emitted token");
        assert_eq!(c.query_current_fence(), prev);
        let counters = c.counters();
        assert_eq!(counters.submitted, submitted_ok);
        assert_eq!(counters.flipped, flipped);
        assert_eq!(counters.cancelled, cancelled);
        assert_eq!(counters.superseded, superseded);
        assert_eq!(counters.failed_honest, failed_honest);
        assert_eq!(counters.hw_events, ok_hw);
        assert_eq!(c.counters().hw_events, ok_hw);
    }
    log
}

#[test]
fn seeded_streams_preserve_invariants_and_replay() {
    // [V] Six seeds x 500 ops: invariants hold after every op (asserted
    // inside run_seed) and replays are byte-identical.
    for seed in [1u64, 2, 3, 42, 1337, 0xDEAD_BEEF] {
        let a = run_seed(seed, 500);
        let b = run_seed(seed, 500);
        assert_eq!(a, b, "seed {seed} must replay deterministically");
        assert!(!a.is_empty());
    }
}

#[test]
fn differential_vs_scanout_session_latch_order() {
    // [V] The same two-flip sequence through the consumed
    // present_model session latches in the same order with the same
    // addresses as the flip chain's ProgramFlip outcomes.
    let mut session = ScanoutSession::new(0x100, 2200, 1125, 1080);
    session.commit(0).unwrap();
    session.note_resident(0, true).unwrap();
    session.set_address(0, 1, VAS[0]).unwrap();
    for (id, va) in [(1u64, VAS[0]), (2u64, VAS[1])] {
        session
            .queue_flip(
                0,
                FlipRequest {
                    present_id: id,
                    address: va,
                    segment: 1,
                    pitch_bytes: PITCH,
                    format: PresentFormat::B8G8R8A8,
                },
                1,
            )
            .unwrap();
    }
    let mut session_addrs: Vec<u64> = Vec::new();
    for _ in 0..2 {
        let plan = session.vblank(0).unwrap();
        let mut i = 0;
        while i < plan.len {
            if let Some(PresentOp::ProgramScanout { address, .. }) = plan.ops[i] {
                session_addrs.push(address);
            }
            i += 1;
        }
    }

    let mut c = chain4();
    let first = c
        .submit_with_head(FlipSubmit {
            buffer: 0,
            address: VAS[0],
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
            sync: SyncMode::VsyncLocked,
        })
        .unwrap();
    c.note_program_accepted(first.token).unwrap();
    // CP-1/CP-2: the first head is programmed at submit-ahead, the next
    // head at the previous completion; together they match the session's
    // per-vblank ProgramScanout order.
    let mut chain_addrs: Vec<u64> = vec![VAS[0]];
    c.submit_with_head(FlipSubmit {
        buffer: 1,
        address: VAS[1],
        segment: 1,
        pitch_bytes: PITCH,
        format: PresentFormat::B8G8R8A8,
        sync: SyncMode::VsyncLocked,
    })
    .unwrap();
    for ts in [100u64, 200] {
        let batch = c
            .on_hardware_vblank(HardwareVblank {
                ts_ns: ts,
                vsync_boundary: true,
                proven_address: c.next_latch_address(),
            })
            .unwrap();
        let mut i = 0;
        while i < batch.len {
            if let Some(FlipChainOutcome::ProgramFlip { token, address, .. }) = batch.get(i) {
                chain_addrs.push(address);
                c.note_program_accepted(token).unwrap();
            }
            i += 1;
        }
    }
    assert_eq!(chain_addrs, vec![VAS[0], VAS[1]]);
    assert_eq!(session_addrs, chain_addrs);
}

#[test]
fn differential_facade_gate_and_latch() {
    // [V] G6-13 seam leg: ScanoutPresenter over the same chain —
    // gate-closed submits are Denied with zero completions; gate-open
    // submit programs, ISR latch + DPC drain completes exactly once.
    use nv_win_core::gpu::display::evo_notifier::NotifierClass;
    use nv_win_core::gpu::display::flip_chain_model::FlipTiming;
    use nv_win_core::gpu::display::present_model::PresentFormat;
    use nv_win_core::gpu::display::present_model::{FlipRequest, InterruptKind};
    use nv_win_core::gpu::display::scanout_presenter::{
        accept_proven_vblank, AtomicVblankLatch, PresenterConfig, ScanoutPresenter, SubmitOutcome,
    };
    use nv_win_core::gpu::display::vblank_notify_model::VblankNotifyChain;

    fn mint(ts: u64, addr: u64) -> nv_win_core::gpu::display::scanout_presenter::ProvenVblankToken {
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
        accept_proven_vblank(
            &mut ch,
            0,
            addr,
            NotifierClass::C67dCore,
            &[0x8000_0301, 1, 0x1000, 0],
            ts,
            true,
        )
        .unwrap()
    }
    use nv_win_core::hw_gate::GateDecision;

    let timing = FlipTiming {
        active_width: 1920,
        active_height: 1080,
        htotal: 2200,
        vtotal: 1125,
        vactive: 1080,
        pixel_clock_khz: 148_500,
    };
    let config = PresenterConfig {
        opt_in_present: false,
        prev_boot_abrupt: false,
        ack_crash: false,
        ctx_dma: 0xbeef_0001,
        ctxdma_base: 0,
    };
    let mut f = ScanoutPresenter::new(0, 0, 0x100, 2, timing, config).unwrap();
    for (i, va) in VAS.iter().take(2).enumerate() {
        f.register_buffer(i, backing(i as u64 + 1, *va)).unwrap();
        f.note_buffer_resident(i, true).unwrap();
    }
    // Gate closed: denied, nothing staged, latch drain completes none.
    assert!(matches!(
        f.submit_present(VAS[0], PITCH, PresentFormat::B8G8R8A8),
        SubmitOutcome::Denied(GateDecision::Deny(_))
    ));
    let latch = AtomicVblankLatch::new();
    assert!(latch.claim(&mint(1000, VAS[0])));
    let batch = f.drain_latch(&latch).unwrap().unwrap();
    assert_eq!(batch.len, 0);
    assert_eq!(f.current_fence(), 0);

    // Gate open: submit programs, latch completes exactly once.
    f.set_gate_opt_in(true);
    assert_eq!(f.consult_gate().decision, GateDecision::Allow);
    match f.submit_present(VAS[0], PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => {
            assert_eq!(p.token, 1);
            assert_eq!(p.iso.pitch_units, 120);
            if p.became_head {
                f.note_program_accepted(p.token).unwrap();
            }
        }
        other => panic!("expected Programmed, got {other:?}"),
    }
    assert!(latch.claim(&mint(2000, VAS[0])));
    let batch = f.drain_latch(&latch).unwrap().unwrap();
    let mut flipped = 0;
    let mut i = 0;
    while i < batch.len {
        if let Some(FlipChainOutcome::Complete(done)) = batch.get(i) {
            if done.kind == CompletionKind::Flipped && done.ts_ns == 2000 {
                flipped += 1;
            }
        }
        i += 1;
    }
    assert_eq!(flipped, 1);
    assert_eq!(f.current_fence(), 1);
    assert_eq!(f.get_scanline(2000), Some((0, false)));
}
