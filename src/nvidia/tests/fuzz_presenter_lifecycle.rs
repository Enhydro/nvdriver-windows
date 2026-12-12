//! Deterministic randomized sequence fuzz for the S2 presenter
//! lifecycle (`ScanoutPresenter` register / resident / submit /
//! ack / refuse / unregister / proof-clear), checked against an
//! independent mirror model written from the FLIP_CHAIN_MODEL /
//! SCANOUT_SURFACE_MODEL contract order:
//! register ->submit->complete->unregister->quarantine(proof
//! pending)->proof-clear->re-register.
//!
//! `[V]` consistency/spec-model differential: the mirror encodes the
//! documented contract (error ordering, quarantine, exactly-once
//! retirement, no stale residency, no stale proof), so divergences
//! flag either model or mirror bugs for triage — it is not a stock
//! oracle. Fixed-seed xorshift, bounded steps, no external crates;
//! no VM/GPU/kernel.

use nv_win_core::gpu::display::evo_notifier::NotifierClass;
use nv_win_core::gpu::display::flip_chain_model::{
    CompletionKind, FlipChainBatch, FlipChainError, FlipChainOutcome, FlipTiming, MAX_BUFFERS,
};
use nv_win_core::gpu::display::present_model::{FlipRequest, InterruptKind, PresentFormat};
use nv_win_core::gpu::display::scanout_backing::ScanoutBacking;
use nv_win_core::gpu::display::scanout_presenter::{
    accept_proven_vblank, AtomicVblankLatch, PresenterConfig, PresenterError, ProofInvalidation,
    ProvenVblankToken, ScanoutPresenter, SubmitOutcome,
};
use nv_win_core::gpu::display::vblank_notify_model::VblankNotifyChain;
use std::collections::{HashSet, VecDeque};

const VA0: u64 = 0x1000_2000;
const VA1: u64 = 0x1008_2000;
const VA_NEW: u64 = 0x2000_0000;
const VA_NEW2: u64 = 0x2008_0000;
const PITCH: u32 = 7680;
const FINISHED: [u32; 4] = [0x8000_0301, 1, 0x1000, 0];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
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
    accept_proven_vblank(
        &mut ch,
        0,
        addr,
        NotifierClass::C67dCore,
        &FINISHED,
        ts,
        true,
    )
    .unwrap()
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct MBacking {
    va: u64,
    alloc: u64,
    pa: u64,
    size: u64,
}

fn overlaps(a_pa: u64, a_sz: u64, b_pa: u64, b_sz: u64) -> bool {
    a_pa < b_pa.saturating_add(b_sz) && b_pa < a_pa.saturating_add(a_sz)
}

/// Backing pool: (va, alloc, pa, format). Variants exercise fresh,
/// alias-by-VA, alias-by-PA-range, bad-format, and null-VA paths.
fn pool() -> [(u64, u64, u64, PresentFormat); 7] {
    [
        (VA0, 101, 0x10_0000, PresentFormat::B8G8R8A8),
        (VA1, 102, 0x20_0000, PresentFormat::B8G8R8A8),
        (VA_NEW, 103, 0x30_0000, PresentFormat::B8G8R8A8),
        (VA_NEW2, 104, 0x40_0000, PresentFormat::B8G8R8A8),
        (VA_NEW, 999, 0x90_0000, PresentFormat::B8G8R8A8),
        (VA_NEW2, 105, 0x10_0000, PresentFormat::X8R8G8B8),
        (0, 106, 0x50_0000, PresentFormat::B8G8R8A8),
    ]
}

fn backing_of(v: (u64, u64, u64, PresentFormat)) -> ScanoutBacking {
    ScanoutBacking {
        alloc_id: v.1,
        gpu_va: v.0,
        pa: v.2,
        size_bytes: PITCH as u64 * 1080,
        pitch_bytes: PITCH,
        format: v.3,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QState {
    PendingAck,
    Accepted,
}

struct Mirror {
    slots: [Option<MBacking>; 2],
    resident: [bool; 2],
    on_screen: Option<usize>,
    queue: VecDeque<(u64, usize, QState)>,
    pending: Vec<ProofInvalidation>,
    consumed: Vec<ProofInvalidation>,
    fence_ts: u64,
    generation: u64,
    completed: HashSet<u64>,
    last_token: u64,
    last_fence: u64,
}

impl Mirror {
    fn new() -> Self {
        Self {
            slots: [None, None],
            resident: [false; 2],
            on_screen: None,
            queue: VecDeque::new(),
            pending: Vec::new(),
            consumed: Vec::new(),
            fence_ts: 0,
            generation: 0,
            completed: HashSet::new(),
            last_token: 0,
            last_fence: 0,
        }
    }

    fn in_queue(&self, buf: usize) -> bool {
        self.queue.iter().any(|&(_, b, _)| b == buf)
    }

    fn scan_batch(&mut self, batch: &FlipChainBatch) {
        let mut i = 0;
        while i < batch.len {
            if let Some(FlipChainOutcome::Complete(done)) = batch.get(i) {
                assert!(
                    self.completed.insert(done.token),
                    "token {} completed twice",
                    done.token
                );
                // Fence = last emitted completion token (any kind).
                self.last_fence = self.last_fence.max(done.token);
            }
            i += 1;
        }
    }
}

fn facade() -> ScanoutPresenter {
    let f = ScanoutPresenter::new(
        0,
        0,
        0x100,
        2,
        timing(),
        PresenterConfig {
            opt_in_present: true,
            prev_boot_abrupt: false,
            ack_crash: false,
            ctx_dma: 0xbeef_0001,
            ctxdma_base: 0,
        },
    )
    .unwrap();
    let mut f = f;
    f.consult_gate();
    assert!(f.gate_allowed());
    f
}

const SIZE: u64 = PITCH as u64 * 1080;

fn expect_register(
    m: &Mirror,
    idx: usize,
    v: (u64, u64, u64, PresentFormat),
) -> Result<(), PresenterError> {
    let (va, alloc, pa, fmt) = v;
    let occupied = m.slots[idx].is_some() || m.on_screen == Some(idx) || m.in_queue(idx);
    if occupied {
        return Err(PresenterError::Chain(FlipChainError::BufferInUse));
    }
    if fmt != PresentFormat::B8G8R8A8 {
        return Err(PresenterError::Chain(FlipChainError::UnsupportedFormat));
    }
    for c in &m.pending {
        if c.gpu_va == va || c.alloc_id == alloc || overlaps(c.pa, c.size_bytes, pa, SIZE) {
            return Err(PresenterError::Chain(FlipChainError::ProofPending));
        }
    }
    if va == 0 {
        return Err(PresenterError::Chain(FlipChainError::NullAddress));
    }
    for (j, s) in m.slots.iter().enumerate() {
        if j != idx {
            if let Some(b) = s {
                if b.va == va || b.alloc == alloc || overlaps(b.pa, b.size, pa, SIZE) {
                    return Err(PresenterError::Chain(FlipChainError::AliasedBuffer));
                }
            }
        }
    }
    Ok(())
}

fn run_seed(seed: u64) {
    let mut rng = Rng(seed | 1);
    let mut f = facade();
    let mut m = Mirror::new();
    let mut ts: u64 = 1000;
    let next_ts = |rng: &mut Rng, ts: &mut u64| {
        *ts += 1 + rng.below(8);
        *ts
    };

    for _step in 0..120 {
        match rng.below(100) {
            0..=14 => {
                let idx = rng.below(2) as usize;
                let v = pool()[rng.below(pool().len() as u64) as usize];
                let exp = expect_register(&m, idx, v);
                let got = f.register_buffer(idx, backing_of(v));
                assert_eq!(got, exp, "register idx={idx} v={v:?} seed={seed}");
                if exp.is_ok() {
                    m.slots[idx] = Some(MBacking {
                        va: v.0,
                        alloc: v.1,
                        pa: v.2,
                        size: SIZE,
                    });
                    m.resident[idx] = false; // MR1b: register clears residency
                }
            }
            15..=24 => {
                let idx = rng.below(2) as usize;
                let val = rng.below(2) == 0;
                let got = f.note_buffer_resident(idx, val);
                assert!(got.is_ok(), "note_resident seed={seed}: {got:?}");
                m.resident[idx] = val;
            }
            25..=49 => {
                // Submit against a pool VA (sometimes wrong pitch/format).
                let va = [VA0, VA1, VA_NEW, VA_NEW2][rng.below(4) as usize];
                let pitch = if rng.below(6) == 0 { PITCH / 2 } else { PITCH };
                let fmt = if rng.below(6) == 0 {
                    PresentFormat::X8R8G8B8
                } else {
                    PresentFormat::B8G8R8A8
                };
                // Mirror expectation in facade+chain order.
                enum Exp {
                    Prog(usize),
                    Rej(&'static str),
                }
                let exp = 'exp: {
                    if m.pending.iter().any(|c| c.gpu_va == va) {
                        break 'exp Exp::Rej("ProofPending");
                    }
                    let found = m
                        .slots
                        .iter()
                        .enumerate()
                        .find(|(_, s)| matches!(s, Some(b) if b.va == va));
                    match found {
                        None => Exp::Rej("AddressMismatch"),
                        Some((idx, _)) => {
                            if pitch != PITCH {
                                Exp::Rej("BadPitch")
                            } else if fmt != PresentFormat::B8G8R8A8 {
                                Exp::Rej("FormatMismatch")
                            } else if m.in_queue(idx) {
                                Exp::Rej("BufferInUse")
                            } else if m.on_screen == Some(idx) {
                                Exp::Rej("BufferOnScreen")
                            } else if !m.resident[idx] {
                                Exp::Rej("NotResident")
                            } else if m.queue.len() >= 4 {
                                Exp::Rej("BufferInUse")
                            } else {
                                Exp::Prog(idx)
                            }
                        }
                    }
                };
                match (f.submit_present(va, pitch, fmt), &exp) {
                    (SubmitOutcome::Programmed(p), Exp::Prog(idx)) => {
                        assert_eq!(p.became_head, m.queue.is_empty(), "became_head seed={seed}");
                        assert!(p.token > m.last_token, "token monotonicity seed={seed}");
                        m.last_token = p.token;
                        let mut state = QState::PendingAck;
                        if p.became_head && rng.below(2) == 0 {
                            f.note_program_accepted(p.token).unwrap();
                            state = QState::Accepted;
                        }
                        m.queue.push_back((p.token, *idx, state));
                    }
                    (SubmitOutcome::Rejected(e), Exp::Rej(want)) => {
                        assert_eq!(
                            format!("{e:?}"),
                            *want,
                            "submit reject seed={seed} va={va:#x}"
                        );
                    }
                    (got, _) => {
                        panic!("submit vas={va:#x} pitch={pitch} fmt={fmt:?} seed={seed}: {got:?}")
                    }
                }
            }
            50..=59 => match m.queue.front().copied() {
                None => {
                    let got = f.note_program_accepted(999_999);
                    assert!(got.is_err(), "bogus ack must refuse seed={seed}");
                }
                Some((tok, _, st)) => {
                    let got = f.note_program_accepted(tok);
                    if st == QState::PendingAck {
                        assert!(got.is_ok(), "head ack must succeed seed={seed}: {got:?}");
                        if let Some(front) = m.queue.front_mut() {
                            front.2 = QState::Accepted;
                        }
                    } else {
                        assert!(got.is_err(), "double ack must refuse seed={seed}");
                    }
                }
            },
            60..=69 => {
                let rts = next_ts(&mut rng, &mut ts);
                match m.queue.front().copied() {
                    None => {
                        let got = f.note_program_refused(999_999, rts);
                        assert!(got.is_err(), "empty-queue refusal must refuse seed={seed}");
                    }
                    Some((tok, _, st)) => {
                        let got = f.note_program_refused(tok, rts);
                        if st == QState::Accepted {
                            assert_eq!(
                                got,
                                Err(PresenterError::Chain(FlipChainError::WrongState)),
                                "refusal after accept seed={seed}"
                            );
                        } else {
                            let batch = got.unwrap_or_else(|e| {
                                panic!("legal refusal refused seed={seed}: {e:?}")
                            });
                            let mut cancelled = Vec::new();
                            let mut i = 0;
                            while i < batch.len {
                                if let Some(FlipChainOutcome::Complete(d)) = batch.get(i) {
                                    cancelled.push((d.token, d.kind));
                                }
                                i += 1;
                            }
                            assert_eq!(
                                cancelled,
                                vec![(tok, CompletionKind::Cancelled)],
                                "refusal batch seed={seed}"
                            );
                            m.scan_batch(&batch);
                            m.queue.pop_front();
                        }
                    }
                }
            }
            70..=79 => {
                if let Some((tok, buf, st)) = m.queue.front().copied() {
                    let addr = m.slots[buf].expect("queued buffer registered").va;
                    let vts = next_ts(&mut rng, &mut ts);
                    let token = mint(vts, addr);
                    let latch = AtomicVblankLatch::new();
                    assert!(latch.claim(&token));
                    let got = f.drain_latch(&latch);
                    match st {
                        QState::Accepted => {
                            let batch = got
                                .expect("drain_latch must not error")
                                .expect("accepted head must complete on proven vblank");
                            let mut flipped = false;
                            let mut prog_next = false;
                            let mut i = 0;
                            while i < batch.len {
                                match batch.get(i) {
                                    Some(FlipChainOutcome::Complete(d))
                                        if d.token == tok
                                            && d.kind == CompletionKind::Flipped
                                            && d.ts_ns == vts =>
                                    {
                                        flipped = true;
                                    }
                                    Some(FlipChainOutcome::ProgramFlip { token: t2, .. })
                                        if m.queue.get(1).map(|q| q.0) == Some(t2) =>
                                    {
                                        prog_next = true;
                                    }
                                    _ => {}
                                }
                                i += 1;
                            }
                            assert!(flipped, "head must flip seed={seed}");
                            if m.queue.len() > 1 {
                                assert!(prog_next, "next-head ProgramFlip missing seed={seed}");
                            }
                            m.scan_batch(&batch);
                            m.on_screen = Some(buf);
                            m.queue.pop_front();
                        }
                        QState::PendingAck => {
                            if let Ok(Some(batch)) = &got {
                                let mut i = 0;
                                while i < batch.len {
                                    assert!(
                                        !matches!(
                                            batch.get(i),
                                            Some(FlipChainOutcome::Complete(_))
                                        ),
                                        "unacked head must not complete seed={seed}"
                                    );
                                    i += 1;
                                }
                            }
                        }
                    }
                }
            }
            80..=89 => {
                let idx = rng.below(2) as usize;
                let exp: Result<Option<ProofInvalidation>, PresenterError> = 'u: {
                    if m.slots[idx].is_some() && m.pending.len() >= MAX_BUFFERS {
                        break 'u Err(PresenterError::Chain(FlipChainError::ProofPending));
                    }
                    if m.on_screen == Some(idx) || m.in_queue(idx) {
                        break 'u Err(PresenterError::Chain(FlipChainError::BufferInUse));
                    }
                    match m.slots[idx] {
                        None => Ok(None),
                        Some(b) => Ok(Some(ProofInvalidation {
                            source_id: 0,
                            gpu_va: b.va,
                            alloc_id: b.alloc,
                            pa: b.pa,
                            size_bytes: b.size,
                            generation: m.generation + 1,
                        })),
                    }
                };
                let got = f.unregister_buffer(idx);
                assert_eq!(got, exp, "unregister idx={idx} seed={seed}");
                if let Ok(Some(cert)) = got {
                    m.generation += 1;
                    m.pending.push(cert);
                }
                if exp.is_ok() {
                    m.slots[idx] = None;
                    m.resident[idx] = false;
                }
            }
            _ => {
                // 90..=99: proof-clear (valid / consumed / fabricated / ts=0).
                let mode = rng.below(4);
                let synth = ProofInvalidation {
                    source_id: 0,
                    gpu_va: VA0,
                    alloc_id: 4242,
                    pa: 0x77_0000,
                    size_bytes: SIZE,
                    generation: 999,
                };
                let (cert, cts, mode_expect_ok) = match mode {
                    0 if !m.pending.is_empty() => {
                        let c = m.pending[rng.below(m.pending.len() as u64) as usize];
                        (c, next_ts(&mut rng, &mut ts), true)
                    }
                    1 if !m.consumed.is_empty() => {
                        let c = m.consumed[rng.below(m.consumed.len() as u64) as usize];
                        (c, next_ts(&mut rng, &mut ts), false)
                    }
                    3 => {
                        let c = m.pending.first().copied().unwrap_or(synth);
                        (c, 0, false)
                    }
                    _ => {
                        let base = m
                            .pending
                            .first()
                            .copied()
                            .or_else(|| m.consumed.first().copied())
                            .unwrap_or(synth);
                        let mut feb = base;
                        feb.generation = base.generation.saturating_add(7);
                        (feb, next_ts(&mut rng, &mut ts), false)
                    }
                };
                let exp = if cts == 0 {
                    Err(PresenterError::Chain(FlipChainError::InvalidTimestamp))
                } else if mode_expect_ok {
                    Ok(())
                } else {
                    Err(PresenterError::Chain(
                        FlipChainError::StaleProofInvalidation,
                    ))
                };
                let got = f.note_proof_cleared(cert, cts);
                assert_eq!(got, exp, "proof-clear mode={mode} seed={seed}");
                if mode_expect_ok && cts > 0 {
                    if let Some(pos) = m.pending.iter().position(|c| *c == cert) {
                        m.pending.remove(pos);
                    }
                    m.consumed.push(cert);
                    m.fence_ts = m.fence_ts.max(cts);
                }
                assert_eq!(f.proof_clear_fence_ts(), m.fence_ts, "fence_ts seed={seed}");
            }
        }
        assert_eq!(f.current_fence(), m.last_fence, "fence seed={seed}");
    }
}

/// Directed CM1 pin: `became_head` is true exactly for the submit
/// that fills an empty queue (the twin/mirror differentials in other
/// suites cannot see a constant-true mutant). Also walks the
/// caller-owned ack order across the ProgramFlip handoff.
#[test]
fn became_head_only_when_queue_empty() {
    let mut f = facade();
    let disj = |alloc: u64, va: u64, pa: u64| ScanoutBacking {
        alloc_id: alloc,
        gpu_va: va,
        pa,
        size_bytes: SIZE,
        pitch_bytes: PITCH,
        format: PresentFormat::B8G8R8A8,
    };
    f.register_buffer(0, disj(101, VA0, 0x10_0000)).unwrap();
    f.register_buffer(1, disj(102, VA1, 0x100_0000)).unwrap();
    f.note_buffer_resident(0, true).unwrap();
    f.note_buffer_resident(1, true).unwrap();
    let a = match f.submit_present(VA0, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => p,
        other => panic!("expected Programmed, got {other:?}"),
    };
    assert!(a.became_head, "first submit fills the empty queue");
    let b = match f.submit_present(VA1, PITCH, PresentFormat::B8G8R8A8) {
        SubmitOutcome::Programmed(p) => p,
        other => panic!("expected Programmed, got {other:?}"),
    };
    assert!(!b.became_head, "second submit queues behind the head");
    assert!(
        f.note_program_accepted(b.token).is_err(),
        "non-head ack before its ProgramFlip must refuse"
    );
    f.note_program_accepted(a.token).unwrap();
    let latch = AtomicVblankLatch::new();
    assert!(latch.claim(&mint(5000, VA0)));
    let batch = f.drain_latch(&latch).unwrap().expect("head completes");
    let mut i = 0;
    let mut named_b = false;
    while i < batch.len {
        if let Some(FlipChainOutcome::ProgramFlip { token: t, .. }) = batch.get(i) {
            named_b |= t == b.token;
        }
        i += 1;
    }
    assert!(
        named_b,
        "completion batch must name the next head ProgramFlip"
    );
    f.note_program_accepted(b.token).unwrap();
}

#[test]
fn presenter_lifecycle_random_sequences() {
    for i in 0..120u64 {
        run_seed(0x11fe_0001u64.wrapping_add(i.wrapping_mul(0x9E37_79B9_7F4A_7C15)));
    }
}
