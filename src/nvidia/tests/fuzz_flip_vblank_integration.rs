//! Integration sweep for the flip-chain <-> vblank-chain seam
//! (ticket C-23 part 2), against the G5-4 final shapes on
//! `a86dfd8`: the kernel `vblank_chain` owns proven-event
//! acceptance and feeds `FlipChain::on_hardware_vblank` single
//! `HardwareVblank { ts_ns, vsync_boundary, proven_address }`
//! events (M1). This suite drives a pure-model FlipChain with
//! event streams shaped exactly like that seam (monotonic /
//! duplicate / backwards timestamps, proven-address matches and
//! mismatches, mode-change flushes, TDR/stop drains) and checks
//! every batch against an independent oracle restating the
//! documented event rules, plus exactly-once FIFO completion and
//! counter conservation (`submitted == flipped + cancelled +
//! superseded` after a final stop drain).
//!
//! Evidence `[V]` offline only; seeded, no hardware.

use std::collections::VecDeque;

use nv_win_core::gpu::display::flip_chain_model::{
    CompletionKind, DrainReason, FlipChain, FlipChainCompletion, FlipChainError, FlipChainOutcome,
    FlipChainTokenState, FlipCounters, FlipSubmit, FlipTiming, HardwareVblank, SyncMode,
};
use nv_win_core::gpu::display::present_model::PresentFormat;
use nv_win_core::gpu::display::scanout_backing::ScanoutBacking;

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

fn timing720() -> FlipTiming {
    FlipTiming {
        active_width: 1280,
        active_height: 720,
        htotal: 1650,
        vtotal: 750,
        vactive: 720,
        pixel_clock_khz: 74_250,
    }
}

fn backing(id: u64, va: u64) -> ScanoutBacking {
    ScanoutBacking {
        alloc_id: id,
        gpu_va: va,
        pa: 0x10_0000 + id * 0x0100_0000,
        size_bytes: u64::from(PITCH) * 1080,
        pitch_bytes: PITCH,
        format: PresentFormat::X8R8G8B8,
    }
}

struct Rng(u64);
impl Rng {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum MState {
    Queued,
    CancelledPending,
    SupersededPending,
}

#[derive(Clone, Copy, Debug)]
struct Rec {
    token: u64,
    buffer: usize,
    address: u64,
    state: MState,
    program_accepted: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum ChainState {
    Active,
    DrainedByTdr,
    Stopped,
}

#[derive(Clone, Debug)]
struct Model {
    queue: VecDeque<Rec>,
    programmed: Option<(u64, usize, u64)>, // token, buffer, address
    last_ts: Option<u64>,
    state: ChainState,
    mode_pending: bool,
    timing: FlipTiming,
    next_token: u64,
    last_emitted: u64,
    counters: FlipCounters,
    // per-slot model: (backing_va, resident, on_screen, in_flight)
    slot_va: [u64; 4],
    slot_resident: [bool; 4],
    slot_on_screen: [bool; 4],
    slot_in_flight: [Option<u64>; 4],
    completions: Vec<u64>,
}

impl Model {
    fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            programmed: None,
            last_ts: None,
            state: ChainState::Active,
            mode_pending: false,
            timing: timing(),
            next_token: 1,
            last_emitted: 0,
            counters: FlipCounters::default(),
            slot_va: VAS,
            slot_resident: [true; 4],
            slot_on_screen: [false; 4],
            slot_in_flight: [None; 4],
            completions: Vec::new(),
        }
    }
    fn head_queued(&self) -> Option<&Rec> {
        self.queue.front().filter(|r| r.state == MState::Queued)
    }
    fn expected_addr(&self) -> u64 {
        self.head_queued()
            .map(|r| r.address)
            .unwrap_or_else(|| self.programmed.map(|(_, _, a)| a).unwrap_or(0))
    }
}

fn batch_vec(
    b: &nv_win_core::gpu::display::flip_chain_model::FlipChainBatch,
) -> Vec<FlipChainOutcome> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len {
        out.push(b.get(i).unwrap());
        i += 1;
    }
    out
}

fn complete(
    m: &mut Model,
    out: &mut Vec<FlipChainOutcome>,
    rec: Rec,
    kind: CompletionKind,
    ts: u64,
) {
    m.last_emitted = rec.token;
    m.completions.push(rec.token);
    match kind {
        CompletionKind::Cancelled => m.counters.cancelled += 1,
        CompletionKind::Superseded => m.counters.superseded += 1,
        CompletionKind::Flipped => m.counters.flipped += 1,
        CompletionKind::FailedHonest => m.counters.failed_honest += 1,
    }
    out.push(FlipChainOutcome::Complete(FlipChainCompletion {
        token: rec.token,
        buffer: rec.buffer,
        kind,
        ts_ns: ts,
        address: rec.address,
    }));
}

fn run_trial(seed: u64, ops: usize) -> Vec<String> {
    let period = timing().frame_period_ns();
    let mut rng = Rng(seed | 1);
    let mut c = FlipChain::new(0, 4, timing()).unwrap();
    for (i, va) in VAS.iter().enumerate() {
        c.register_buffer(i, backing(i as u64 + 1, *va)).unwrap();
        c.note_buffer_resident(i, true).unwrap();
    }
    let mut m = Model::new();
    let mut log: Vec<String> = Vec::new();
    let mut issued: Vec<u64> = Vec::new();

    for _ in 0..ops {
        match rng.below(100) {
            0..=29 => {
                // submit (mostly valid, sometimes faulty fields)
                let buffer = rng.below(6) as usize;
                let address = match rng.below(5) {
                    0 => 0,
                    1 => VAS[buffer.min(3)] + 0x1000,
                    _ => {
                        if buffer < 4 {
                            m.slot_va[buffer]
                        } else {
                            VAS[0]
                        }
                    }
                };
                let pitch = match rng.below(6) {
                    0 => 0,
                    1 => PITCH + 4,
                    _ => PITCH,
                };
                let sync = if rng.below(10) == 0 {
                    SyncMode::Immediate
                } else {
                    SyncMode::VsyncLocked
                };
                let req = FlipSubmit {
                    buffer,
                    address,
                    segment: 1,
                    pitch_bytes: pitch,
                    format: PresentFormat::X8R8G8B8,
                    sync,
                };
                // Oracle (documented submit precedence).
                let want: Result<u64, FlipChainError> = if m.state != ChainState::Active {
                    Err(FlipChainError::Stopped)
                } else if m.mode_pending {
                    Err(FlipChainError::ModeChangePending)
                } else if sync == SyncMode::Immediate {
                    Err(FlipChainError::ImmediateNotAdvertised)
                } else if buffer >= 4 {
                    Err(FlipChainError::BadBuffer)
                } else if m.slot_in_flight[buffer].is_some() {
                    Err(FlipChainError::BufferInUse)
                } else if m.slot_on_screen[buffer] {
                    Err(FlipChainError::BufferOnScreen)
                } else if !m.slot_resident[buffer] {
                    Err(FlipChainError::NotResident)
                } else if address == 0 {
                    Err(FlipChainError::NullAddress)
                } else if address != m.slot_va[buffer] {
                    Err(FlipChainError::AddressMismatch)
                } else if pitch != PITCH {
                    Err(FlipChainError::BadPitch)
                } else if m.queue.len() >= 4 {
                    Err(FlipChainError::BufferInUse)
                } else {
                    Ok(m.next_token)
                };
                let became_head = m.queue.is_empty();
                let got = c.submit_with_head(req);
                match (got, want) {
                    (Ok(result), Ok(tok)) => {
                        assert_eq!(result.token, tok, "submit token");
                        assert_eq!(result.became_head, became_head, "became_head");
                        if became_head {
                            c.note_program_accepted(tok).unwrap();
                        }
                    }
                    (Err(g), Err(w)) => assert_eq!(g, w, "submit error"),
                    (g, w) => panic!("submit mismatch got={g:?} want={w:?}"),
                }
                if let Ok(tok) = want {
                    m.next_token += 1;
                    m.counters.submitted += 1;
                    m.slot_in_flight[buffer] = Some(tok);
                    m.queue.push_back(Rec {
                        token: tok,
                        buffer,
                        address,
                        state: MState::Queued,
                        program_accepted: became_head,
                    });
                    issued.push(tok);
                    log.push(format!("submit tok={tok} buf={buffer}"));
                }
            }
            30..=39 => {
                // cancel / supersede a random token (incl. bogus ones)
                let token = match rng.below(4) {
                    0 => 0,
                    1 => 9999,
                    _ => {
                        if issued.is_empty() {
                            1
                        } else {
                            issued[rng.below(issued.len() as u64) as usize]
                        }
                    }
                };
                let do_cancel = rng.boolean();
                let pos = m.queue.iter().position(|r| r.token == token);
                let want: Result<(), FlipChainError> = match pos {
                    None => Err(FlipChainError::BadToken),
                    Some(p) if m.queue[p].state != MState::Queued => {
                        Err(FlipChainError::TokenNotQueued)
                    }
                    Some(_) => Ok(()),
                };
                let got = if do_cancel {
                    c.cancel(token)
                } else {
                    c.supersede(token)
                };
                assert_eq!(got, want, "mark token={token} cancel={do_cancel}");
                if want.is_ok() {
                    let p = pos.unwrap();
                    let buf = m.queue[p].buffer;
                    m.queue[p].state = if do_cancel {
                        MState::CancelledPending
                    } else {
                        MState::SupersededPending
                    };
                    m.slot_in_flight[buf] = None;
                    log.push(format!("mark tok={token} cancel={do_cancel}"));
                }
            }
            40..=69 => {
                // hardware vblank event from the proven seam
                let ts = match rng.below(6) {
                    0 => 0,
                    1 => m.last_ts.unwrap_or(0), // duplicate (or 0 when unset)
                    2 => m.last_ts.map(|l| l.saturating_sub(1)).unwrap_or(0),
                    _ => m
                        .last_ts
                        .unwrap_or(0)
                        .saturating_add(period * (1 + rng.below(3))),
                };
                let boundary = rng.below(5) != 0;
                let proven = match rng.below(4) {
                    0 => m.expected_addr(),
                    1 => m.expected_addr() + 0x1000,
                    2 => 0,
                    _ => m.programmed.map(|(_, _, a)| a).unwrap_or(0),
                };
                let ev = HardwareVblank {
                    ts_ns: ts,
                    vsync_boundary: boundary,
                    proven_address: proven,
                };
                // Oracle (documented on_hardware_vblank order).
                let mut want_batch: Vec<FlipChainOutcome> = Vec::new();
                let want_res: Result<Vec<FlipChainOutcome>, FlipChainError> =
                    if m.state != ChainState::Active {
                        Err(FlipChainError::Stopped)
                    } else if ts == 0 {
                        m.counters.invalid_events += 1;
                        Err(FlipChainError::InvalidTimestamp)
                    } else if let Some(last) = m.last_ts {
                        if ts < last {
                            m.counters.invalid_events += 1;
                            Err(FlipChainError::NonMonotonicTimestamp)
                        } else if ts == last {
                            m.counters.duplicate_events += 1;
                            Ok(Vec::new())
                        } else if boundary
                            && m.head_queued().is_some()
                            && proven != m.head_queued().unwrap().address
                        {
                            m.counters.invalid_events += 1;
                            Err(FlipChainError::NotHardwareVblank)
                        } else {
                            Ok(vec![])
                        }
                    } else if boundary
                        && m.head_queued().is_some()
                        && proven != m.head_queued().unwrap().address
                    {
                        m.counters.invalid_events += 1;
                        Err(FlipChainError::NotHardwareVblank)
                    } else {
                        Ok(vec![])
                    };
                let got = c.on_hardware_vblank(ev);
                match (got, want_res) {
                    (Err(g), Err(w)) => {
                        assert_eq!(g, w, "vblank ts={ts} bnd={boundary} prov={proven:#x}")
                    }
                    (Ok(batch), Ok(_)) => {
                        // Advance model through the accepted event.
                        if !(ts == m.last_ts.unwrap_or(0) && m.last_ts.is_some()) {
                            m.last_ts = Some(ts);
                            m.counters.hw_events += 1;
                            want_batch.push(FlipChainOutcome::NotifyVsync { ts_ns: ts });
                            let mut latched = false;
                            let mut head_retired = false;
                            while let Some(head) = m.queue.front().copied() {
                                match head.state {
                                    MState::CancelledPending | MState::SupersededPending => {
                                        let rec = m.queue.pop_front().unwrap();
                                        let kind = if rec.state == MState::SupersededPending {
                                            CompletionKind::Superseded
                                        } else {
                                            CompletionKind::Cancelled
                                        };
                                        complete(&mut m, &mut want_batch, rec, kind, ts);
                                        head_retired = true;
                                    }
                                    MState::Queued => {
                                        if latched || !boundary {
                                            break;
                                        }
                                        if !head.program_accepted {
                                            m.counters.unacked_program_shed += 1;
                                            break;
                                        }
                                        let rec = m.queue.pop_front().unwrap();
                                        if let Some((_, prev_buf, _)) = m.programmed {
                                            m.slot_on_screen[prev_buf] = false;
                                        }
                                        m.slot_on_screen[rec.buffer] = true;
                                        m.slot_in_flight[rec.buffer] = None;
                                        m.programmed = Some((rec.token, rec.buffer, rec.address));
                                        complete(
                                            &mut m,
                                            &mut want_batch,
                                            rec,
                                            CompletionKind::Flipped,
                                            ts,
                                        );
                                        latched = true;
                                        head_retired = true;
                                    }
                                }
                            }
                            // CP-2: program the NEXT queued head, never the
                            // completing token; the seat acks it below.
                            if head_retired {
                                if let Some(next) = m.queue.front_mut() {
                                    if next.state == MState::Queued {
                                        next.program_accepted = true;
                                        want_batch.push(FlipChainOutcome::ProgramFlip {
                                            token: next.token,
                                            buffer: next.buffer,
                                            address: next.address,
                                            segment: 1,
                                            pitch_bytes: PITCH,
                                            format: PresentFormat::X8R8G8B8,
                                        });
                                    }
                                }
                            }
                        }
                        assert_eq!(batch_vec(&batch), want_batch, "batch ts={ts}");
                        for o in &want_batch {
                            if let FlipChainOutcome::ProgramFlip { token, .. } = o {
                                c.note_program_accepted(*token).unwrap();
                            }
                        }
                        for o in &want_batch {
                            log.push(format!("{o:?}"));
                        }
                    }
                    (g, w) => panic!("vblank result mismatch got={g:?} want={w:?} ts={ts}"),
                }
            }
            70..=79 => {
                // drain (TDR or Stop)
                let ts = match rng.below(4) {
                    0 => m.last_ts.map(|l| l.saturating_sub(1)).unwrap_or(0),
                    1 => 0,
                    _ => m.last_ts.unwrap_or(0).saturating_add(period),
                };
                let stop = rng.below(4) == 0;
                let reason = if stop {
                    DrainReason::Stop
                } else {
                    DrainReason::TdrReset
                };
                let mut want_batch: Vec<FlipChainOutcome> = Vec::new();
                let want: Result<(), FlipChainError> = if m.state == ChainState::Stopped {
                    Err(FlipChainError::WrongState)
                } else if let Some(last) = m.last_ts {
                    if ts < last {
                        m.counters.invalid_events += 1;
                        Err(FlipChainError::NonMonotonicTimestamp)
                    } else {
                        Ok(())
                    }
                } else {
                    Ok(())
                };
                let got = c.drain(ts, reason);
                match (got, want) {
                    (Err(g), Err(w)) => assert_eq!(g, w, "drain ts={ts}"),
                    (Ok(batch), Ok(())) => {
                        while let Some(rec) = m.queue.pop_front() {
                            let kind = match rec.state {
                                MState::SupersededPending => CompletionKind::Superseded,
                                MState::CancelledPending => CompletionKind::Cancelled,
                                MState::Queued => {
                                    if rec.program_accepted {
                                        CompletionKind::FailedHonest
                                    } else {
                                        CompletionKind::Cancelled
                                    }
                                }
                            };
                            complete(&mut m, &mut want_batch, rec, kind, ts);
                        }
                        m.slot_on_screen = [false; 4];
                        m.slot_in_flight = [None; 4];
                        m.programmed = None;
                        m.last_ts = Some(ts);
                        m.state = if stop {
                            ChainState::Stopped
                        } else {
                            ChainState::DrainedByTdr
                        };
                        assert_eq!(batch_vec(&batch), want_batch, "drain batch ts={ts}");
                        for o in &want_batch {
                            log.push(format!("{o:?}"));
                        }
                    }
                    (g, w) => panic!("drain mismatch got={g:?} want={w:?}"),
                }
            }
            80..=84 => {
                // restart_after_tdr
                let want = if m.state == ChainState::DrainedByTdr {
                    m.state = ChainState::Active;
                    m.mode_pending = false;
                    Ok(())
                } else {
                    Err(FlipChainError::WrongState)
                };
                assert_eq!(c.restart_after_tdr(), want);
            }
            85..=89 => {
                // flush_for_mode_change (valid or invalid timing)
                let (tim, valid) = match rng.below(3) {
                    0 => (timing720(), true),
                    1 => (timing(), true),
                    _ => (
                        FlipTiming {
                            htotal: 100,
                            ..timing()
                        },
                        false,
                    ),
                };
                // A7: flush stamps completions at the flush ts
                // (model clock = last HW ts, equal allowed; 0 invalid).
                let fts = m.last_ts.unwrap_or(0);
                let want: Result<(), FlipChainError> = if m.state != ChainState::Active {
                    Err(FlipChainError::Stopped)
                } else if !valid {
                    Err(FlipChainError::BadTiming)
                } else if fts == 0 {
                    m.counters.invalid_events += 1;
                    Err(FlipChainError::InvalidTimestamp)
                } else {
                    Ok(())
                };
                let mut flush_want: Vec<FlipChainOutcome> = Vec::new();
                match (c.flush_for_mode_change(tim, fts), &want) {
                    (Ok(batch), Ok(())) => {
                        // Deterministic: retire every staged token now.
                        let mut bi = 0;
                        while bi < batch.len {
                            if let Some(FlipChainOutcome::Complete(done)) = batch.get(bi) {
                                if let Some(pos) =
                                    m.queue.iter().position(|r| r.token == done.token)
                                {
                                    let rec = m.queue.remove(pos).unwrap();
                                    complete(&mut m, &mut flush_want, rec, done.kind, fts);
                                }
                            }
                            bi += 1;
                        }
                    }
                    (Err(g), Err(w)) => assert_eq!(&g, w),
                    (g, w) => panic!("flush mismatch got {g:?} want {w:?}"),
                }
                if want.is_ok() {
                    m.timing = tim;
                    m.last_ts = Some(fts);
                    m.slot_on_screen = [false; 4];
                    m.slot_in_flight = [None; 4];
                    m.programmed = None;
                    m.mode_pending = true;
                }
            }
            90..=94 => {
                // confirm_mode_change
                let want = if m.state != ChainState::Active {
                    Err(FlipChainError::Stopped)
                } else {
                    m.mode_pending = false;
                    Ok(())
                };
                assert_eq!(c.confirm_mode_change(), want);
            }
            _ => {
                // residency toggle / estimated scanline probe
                if rng.boolean() {
                    let idx = rng.below(6) as usize;
                    let resident = rng.boolean();
                    let want = if idx >= 4 {
                        Err(FlipChainError::BadBuffer)
                    } else {
                        m.slot_resident[idx] = resident;
                        Ok(())
                    };
                    assert_eq!(c.note_buffer_resident(idx, resident), want);
                } else {
                    let now = match rng.below(3) {
                        0 => 0,
                        1 => m.last_ts.unwrap_or(0),
                        _ => m.last_ts.unwrap_or(0).saturating_add(period / 2),
                    };
                    let want = match m.last_ts {
                        None => None,
                        Some(last) => {
                            let p = m.timing.frame_period_ns();
                            if p == 0 || m.timing.vtotal == 0 {
                                None
                            } else {
                                now.checked_sub(last).map(|elapsed| {
                                    let line = ((elapsed as u128 * m.timing.vtotal as u128)
                                        / p as u128
                                        % m.timing.vtotal as u128)
                                        as u32;
                                    (line, line >= m.timing.vactive)
                                })
                            }
                        }
                    };
                    assert_eq!(c.estimated_scanline_ns(now), want, "scanline now={now}");
                }
            }
        }
        // Cross-cutting invariants after every operation.
        assert_eq!(c.counters(), m.counters, "counter drift");
        assert_eq!(c.pending_len(), m.queue.len(), "pending drift");
        assert_eq!(c.last_emitted_token(), m.last_emitted, "fence drift");
        assert_eq!(c.query_current_fence(), m.last_emitted);
        assert_eq!(c.next_token_id(), m.next_token);
        assert_eq!(c.mode_change_pending(), m.mode_pending);
        assert_eq!(
            c.programmed_address(),
            m.programmed.map(|(_, _, a)| a).unwrap_or(0)
        );
        assert_eq!(c.programmed_buffer(), m.programmed.map(|(_, b, _)| b));
        assert_eq!(c.head_queued(), m.head_queued().is_some());
        assert_eq!(c.next_latch_address(), m.expected_addr());
        // Exactly-once so far: no token completed twice, FIFO order.
        assert!(
            m.completions.windows(2).all(|w| w[0] < w[1]),
            "completions out of order"
        );
    }

    // Final stop drain (monotonic ts) flushes everything exactly once.
    if m.state != ChainState::Stopped {
        let ts = m.last_ts.unwrap_or(0).saturating_add(period);
        let batch = c.drain(ts, DrainReason::Stop).unwrap();
        while let Some(rec) = m.queue.pop_front() {
            let kind = if rec.state == MState::SupersededPending {
                CompletionKind::Superseded
            } else {
                CompletionKind::Cancelled
            };
            let mut sink = Vec::new();
            complete(&mut m, &mut sink, rec, kind, ts);
        }
        for o in batch_vec(&batch) {
            log.push(format!("{o:?}"));
        }
    }
    assert_eq!(c.counters(), m.counters);
    assert_eq!(c.pending_len(), 0, "stop drain must leave nothing staged");
    // Conservation: every issued token completed exactly once.
    let mut sorted = m.completions.clone();
    sorted.sort_unstable();
    assert_eq!(sorted.len(), m.completions.len(), "token completed twice");
    assert_eq!(m.counters.submitted, m.next_token - 1);
    assert_eq!(
        m.counters.submitted,
        m.counters.flipped
            + m.counters.cancelled
            + m.counters.superseded
            + m.counters.failed_honest,
        "submitted != terminal outcomes after final drain (leak or loss)"
    );
    log
}

#[test]
fn flip_vblank_integration_seeded_streams() {
    for seed in [1u64, 2, 3, 42, 0xdead, 0x1234_5678] {
        let a = run_trial(seed, 400);
        let b = run_trial(seed, 400);
        assert_eq!(a, b, "seed {seed} must replay deterministically");
    }
    for seed in 100..140u64 {
        let _ = run_trial(seed, 300);
    }
}

#[test]
fn flip_vblank_integration_proven_event_contract() {
    // Deterministic seam walk: kernel-style proven events only.
    let mut c = FlipChain::new(0, 4, timing()).unwrap();
    for (i, va) in VAS.iter().enumerate() {
        c.register_buffer(i, backing(i as u64 + 1, *va)).unwrap();
        c.note_buffer_resident(i, true).unwrap();
    }
    let period = timing().frame_period_ns();
    let submitted = c
        .submit_with_head(FlipSubmit {
            buffer: 0,
            address: VAS[0],
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        })
        .unwrap();
    assert!(submitted.became_head);
    c.note_program_accepted(submitted.token).unwrap();
    let tok = submitted.token;
    assert_eq!(tok, 1);
    // Non-boundary event: notify only, no latch.
    let b = c
        .on_hardware_vblank(HardwareVblank {
            ts_ns: period,
            vsync_boundary: false,
            proven_address: VAS[0],
        })
        .unwrap();
    assert_eq!(batch_vec(&b).len(), 1);
    assert_eq!(c.token_state(tok), Some(FlipChainTokenState::Queued));
    // Duplicate timestamp: shed as duplicate, still queued.
    let b = c
        .on_hardware_vblank(HardwareVblank {
            ts_ns: period,
            vsync_boundary: true,
            proven_address: VAS[0],
        })
        .unwrap();
    assert_eq!(b.len, 0);
    assert_eq!(c.counters().duplicate_events, 1);
    assert_eq!(c.token_state(tok), Some(FlipChainTokenState::Queued));
    // Backwards timestamp: rejected, counted invalid, still queued.
    assert_eq!(
        c.on_hardware_vblank(HardwareVblank {
            ts_ns: period - 1,
            vsync_boundary: true,
            proven_address: VAS[0],
        }),
        Err(FlipChainError::NonMonotonicTimestamp)
    );
    assert_eq!(c.counters().invalid_events, 1);
    // Wrong proven address at a boundary: NotHardwareVblank.
    assert_eq!(
        c.on_hardware_vblank(HardwareVblank {
            ts_ns: period * 2,
            vsync_boundary: true,
            proven_address: VAS[1],
        }),
        Err(FlipChainError::NotHardwareVblank)
    );
    assert_eq!(c.counters().invalid_events, 2);
    assert_eq!(c.token_state(tok), Some(FlipChainTokenState::Queued));
    // Correct proven event latches exactly once.
    let b = c
        .on_hardware_vblank(HardwareVblank {
            ts_ns: period * 2,
            vsync_boundary: true,
            proven_address: VAS[0],
        })
        .unwrap();
    let kinds: Vec<FlipChainOutcome> = batch_vec(&b);
    assert_eq!(
        kinds.len(),
        2,
        "notify + complete (no completing ProgramFlip)"
    );
    assert_eq!(c.query_current_fence(), tok);
    assert_eq!(c.programmed_address(), VAS[0]);
    assert_eq!(c.counters().flipped, 1);
    // Timestamp 0 is never valid evidence (A9), even after activity.
    assert_eq!(
        c.on_hardware_vblank(HardwareVblank {
            ts_ns: 0,
            vsync_boundary: true,
            proven_address: VAS[0],
        }),
        Err(FlipChainError::InvalidTimestamp)
    );
}
