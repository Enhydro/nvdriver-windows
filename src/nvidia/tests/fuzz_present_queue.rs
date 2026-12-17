//! Deterministic seeded fuzz for the pure flip-model present-queue
//! decision model (`nv_win_core::gpu::display::present_queue_model`).
//! Evidence `[V]` offline only: fixed seeds, public API, no hardware,
//! no external crates.
//!
//! Asserts:
//! - no panic on random queued windows and present requests;
//! - queue resolution preserves kept order, discards exactly the
//!   non-newest interval-0 tokens, keeps holds in `1..=4`/until-new,
//!   and only marks interval-clamped holds as truncated;
//! - `decide_present` matches an independent oracle for every branch
//!   (accept, tail interval-0 discard, RESTART, DO_NOT_WAIT,
//!   DO_NOT_SEQUENCE, invalid/capacity/non-canonical rejects);
//! - seeded replay is deterministic.

use nv_win_core::gpu::display::present_queue_model::{
    apply_decision, decide_present, modeled_present_flags, resolve_flip_queue, Hold,
    PresentDecision, PresentQueueContext, PresentReject, PresentToken, QueueError, QueueResolution,
    QueueWindow, ResolvedFrame, DXGI_PRESENT_DO_NOT_SEQUENCE, DXGI_PRESENT_DO_NOT_WAIT,
    DXGI_PRESENT_RESTART, MAX_FLIP_SYNC_INTERVAL, MAX_QUEUED_TOKENS,
};

struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, bound: u64) -> u64 {
        if bound == 0 {
            0
        } else {
            self.next() % bound
        }
    }
}

fn random_window(rng: &mut XorShift) -> QueueWindow {
    let len = rng.below(MAX_QUEUED_TOKENS as u64 + 1) as usize;
    let mut w = QueueWindow::new();
    for i in 0..len {
        let interval = rng.below(7) as u32; // includes invalid 5,6
        let flags = match rng.below(3) {
            0 => 0,
            1 => DXGI_PRESENT_DO_NOT_SEQUENCE,
            _ => 0x200,
        };
        w.push(PresentToken::new(i as u32 + 1, interval, flags))
            .unwrap();
    }
    w
}

fn oracle_precheck(
    window: &QueueWindow,
    request: PresentToken,
    ctx: &PresentQueueContext,
) -> Result<[u32; MAX_QUEUED_TOKENS], PresentDecision> {
    if request.sync_interval > MAX_FLIP_SYNC_INTERVAL {
        return Err(PresentDecision::Reject(PresentReject::InvalidSyncInterval));
    }
    if ctx.max_pending == 0 || ctx.max_pending > MAX_QUEUED_TOKENS {
        return Err(PresentDecision::Reject(PresentReject::InvalidCapacity));
    }
    let len = window.len();
    let mut intervals = [0u32; MAX_QUEUED_TOKENS];
    for (i, slot) in intervals.iter_mut().enumerate().take(len) {
        let interval = window.token(i).unwrap().sync_interval;
        if interval > MAX_FLIP_SYNC_INTERVAL {
            return Err(PresentDecision::Reject(PresentReject::InvalidQueueWindow));
        }
        *slot = interval;
    }
    if intervals
        .iter()
        .take(len.saturating_sub(1))
        .any(|&interval| interval == 0)
    {
        return Err(PresentDecision::Reject(PresentReject::NonCanonicalQueue));
    }
    Ok(intervals)
}

fn oracle_restart(len: usize, cancel: bool, full_screen: bool) -> PresentDecision {
    if !full_screen {
        return PresentDecision::Reject(PresentReject::RestartNotFullscreen);
    }
    if len > 0 {
        PresentDecision::DiscardQueued {
            start: 0,
            end: len,
            cancel_remaining: cancel,
        }
    } else {
        PresentDecision::Accept {
            cancel_remaining: cancel,
        }
    }
}

fn oracle_queued(
    len: usize,
    intervals: &[u32; MAX_QUEUED_TOKENS],
    request_flags: u32,
    cancel: bool,
    ctx: &PresentQueueContext,
) -> PresentDecision {
    let discard_tail = len > 0 && intervals[len - 1] == 0;
    let remaining = len - usize::from(discard_tail);
    if remaining + 1 > ctx.max_pending {
        return if request_flags & DXGI_PRESENT_DO_NOT_WAIT != 0 {
            PresentDecision::DoNotWaitWouldStillDrawing
        } else {
            PresentDecision::WouldBlock
        };
    }
    if discard_tail {
        PresentDecision::DiscardQueued {
            start: len - 1,
            end: len,
            cancel_remaining: cancel,
        }
    } else {
        PresentDecision::Accept {
            cancel_remaining: cancel,
        }
    }
}

fn oracle(
    window: &QueueWindow,
    request: PresentToken,
    ctx: PresentQueueContext,
) -> PresentDecision {
    let intervals = match oracle_precheck(window, request, &ctx) {
        Ok(intervals) => intervals,
        Err(decision) => return decision,
    };
    if request.flags & DXGI_PRESENT_DO_NOT_SEQUENCE != 0 && !ctx.has_current_buffer {
        return PresentDecision::DoNotSequenceIgnored;
    }
    let cancel = request.sync_interval == 0;
    if request.flags & DXGI_PRESENT_RESTART != 0 {
        return oracle_restart(window.len(), cancel, ctx.full_screen);
    }
    oracle_queued(window.len(), &intervals, request.flags, cancel, &ctx)
}

fn check_kept_frame(tok: PresentToken, frame: ResolvedFrame) {
    assert_eq!(frame.token, tok.token);
    assert_eq!(frame.sync_interval, tok.sync_interval);
    assert_eq!(frame.flags, tok.flags);
    if tok.sync_interval == 0 {
        assert_eq!(frame.hold, Hold::UntilNewPresent);
        assert!(!frame.truncated);
        return;
    }
    match frame.hold {
        Hold::AtLeastVblanks(n) => {
            assert!((1..=4).contains(&n));
            if frame.truncated {
                assert_eq!(n, 1);
                assert!(tok.sync_interval > 1);
                assert_eq!(frame.hold, Hold::AtLeastVblanks(1));
            } else {
                assert_eq!(u32::from(n), tok.sync_interval);
            }
        }
        Hold::UntilNewPresent => panic!("non-zero interval became until-new"),
    }
}

fn check_kept_frames(window: &QueueWindow, r: &QueueResolution) -> usize {
    let len = window.len();
    let mut expected_kept = 0usize;
    for i in 0..len {
        let tok = window.token(i).unwrap();
        let discarded = i + 1 < len && tok.sync_interval == 0;
        assert_eq!(
            (r.discarded_mask >> i) & 1 == 1,
            discarded,
            "discard bit {i}"
        );
        if !discarded {
            check_kept_frame(tok, r.frames[expected_kept].unwrap());
            expected_kept += 1;
        }
    }
    expected_kept
}

fn check_resolution(window: &QueueWindow) {
    let len = window.len();
    let invalid = (0..len).any(|i| window.token(i).unwrap().sync_interval > MAX_FLIP_SYNC_INTERVAL);
    let res = resolve_flip_queue(window);
    if invalid {
        assert_eq!(res, Err(QueueError::InvalidSyncInterval));
        return;
    }
    let r = res.unwrap();
    assert_eq!(r.len + r.discarded_count, len);
    assert_eq!(
        r.discarded_count,
        r.discarded_mask.count_ones() as usize,
        "mask/count agree"
    );
    assert_eq!(r.discarded_mask >> len, 0, "no bits beyond input");
    assert_eq!(check_kept_frames(window, &r), r.len);
    for (i, frame) in r.frames.iter().enumerate().skip(r.len) {
        assert_eq!(*frame, None, "tail slot {i} empty");
    }
}

fn run(seed: u64, steps: usize) -> Vec<PresentDecision> {
    let mut rng = XorShift::new(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(1));
    let mut out = Vec::with_capacity(steps);
    for _ in 0..steps {
        let w = random_window(&mut rng);
        check_resolution(&w);
        let interval = rng.below(7) as u32;
        let mut flags = 0u32;
        if rng.below(4) == 0 {
            flags |= DXGI_PRESENT_RESTART;
        }
        if rng.below(4) == 0 {
            flags |= DXGI_PRESENT_DO_NOT_WAIT;
        }
        if rng.below(4) == 0 {
            flags |= DXGI_PRESENT_DO_NOT_SEQUENCE;
        }
        if rng.below(4) == 0 {
            flags |= 0x200;
        }
        let request = PresentToken::new(rng.next() as u32, interval, flags);
        let ctx = PresentQueueContext {
            max_pending: rng.below(MAX_QUEUED_TOKENS as u64 + 3) as usize,
            full_screen: rng.below(2) == 0,
            has_current_buffer: rng.below(2) == 0,
        };
        let got = decide_present(&w, request, ctx);
        let want = oracle(&w, request, ctx);
        assert_eq!(
            got, want,
            "seed={seed} window={w:?} req={request:?} ctx={ctx:?}"
        );
        out.push(got);
    }
    out
}

#[test]
fn present_queue_random_sequences_match_oracle() {
    for seed in 0..120u64 {
        let _ = run(seed, 150);
    }
}

#[test]
fn present_queue_replay_is_deterministic() {
    for seed in [1u64, 9, 77, 0xfeed_beef] {
        assert_eq!(run(seed, 120), run(seed, 120));
    }
}

/// Seeded fuzz for `apply_decision` sequences (WI-3 §5.3): start from
/// an empty window and repeatedly decide + apply random present
/// requests. Asserts no panic, window stays canonical (only the newest
/// token may be interval 0) after every successful apply, bounded
/// length, and deterministic replay.
#[test]
fn present_queue_apply_decision_keeps_window_canonical() {
    fn run(seed: u64, steps: usize) -> Vec<PresentDecision> {
        let mut rng = XorShift::new(seed | 1);
        let mut w = QueueWindow::new();
        let mut log = Vec::with_capacity(steps);
        for step in 0..steps {
            let interval = rng.below(7) as u32;
            let mut flags = 0u32;
            if rng.below(4) == 0 {
                flags |= DXGI_PRESENT_RESTART;
            }
            if rng.below(4) == 0 {
                flags |= DXGI_PRESENT_DO_NOT_WAIT;
            }
            if rng.below(4) == 0 {
                flags |= DXGI_PRESENT_DO_NOT_SEQUENCE;
            }
            if rng.below(4) == 0 {
                flags |= 0x200;
            }
            let raw_token = rng.next() as u32;
            let req = PresentToken::new(raw_token, interval, modeled_present_flags(flags));
            let ctx = PresentQueueContext {
                max_pending: 1 + rng.below(MAX_QUEUED_TOKENS as u64) as usize,
                full_screen: rng.below(2) == 0,
                has_current_buffer: rng.below(2) == 0,
            };
            let d = decide_present(&w, req, ctx);
            let before = w;
            let res = apply_decision(&mut w, req, d);
            if res.is_ok() && before != w {
                assert!(w.len() <= MAX_QUEUED_TOKENS);
                for i in 0..w.len().saturating_sub(1) {
                    assert_ne!(
                        w.token(i).unwrap().sync_interval,
                        0,
                        "seed={seed} step={step} noncanonical window after {d:?}"
                    );
                }
            }
            if res.is_err() {
                assert_eq!(res, Err(QueueError::Full));
                assert_eq!(w, before);
            }
            log.push(d);
        }
        log
    }

    for seed in 0..80u64 {
        let a = run(seed, 120);
        let b = run(seed, 120);
        assert_eq!(a, b, "apply_decision replay deterministic");
        assert!(!a.is_empty());
    }
}

#[test]
fn present_queue_documented_example_through_public_api() {
    let mut w = QueueWindow::new();
    for (token, interval) in [
        (0xAu32, 3u32),
        (0xBu32, 0u32),
        (0xCu32, 0u32),
        (0xDu32, 1u32),
        (0xEu32, 0u32),
    ] {
        w.push(PresentToken::new(token, interval, 0)).unwrap();
    }
    let r = resolve_flip_queue(&w).unwrap();
    assert_eq!(r.discarded_count, 2);
    assert_eq!(r.len, 3);
    assert_eq!(r.frames[0].unwrap().token, 0xA);
    assert_eq!(r.frames[0].unwrap().hold, Hold::AtLeastVblanks(1));
    assert!(r.frames[0].unwrap().truncated);
    assert_eq!(r.frames[1].unwrap().token, 0xD);
    assert_eq!(r.frames[1].unwrap().hold, Hold::AtLeastVblanks(1));
    assert_eq!(r.frames[2].unwrap().token, 0xE);
    assert_eq!(r.frames[2].unwrap().hold, Hold::UntilNewPresent);
}
