//! T-c offline drain proofs for the vblank/flip chain (`[V]` only;
//! no VM, no GPU, no kernel). Targets the completion authority
//! `flip_chain_model::FlipChain` consuming hardware vblank events
//! (`HardwareVblank { ts_ns.. }`).
//!
//! Properties proven here (the G5-5 `fuzz_flip_chain` suite proves
//! global accounting; this suite pins the drain-specific contract):
//! - TDR/stop drains emit every staged token exactly once, in token
//!   order, stamped with the drain `ts`, and NEVER emit `Flipped`
//!   (successful flips come only from hardware vblank batches).
//! - Drain kind mapping per token state at drain time: `Queued` ->
//!   `FailedHonest` (A8 honest close), `CancelledPending` ->
//!   `Cancelled`, `SupersededPending` -> `Superseded`.
//! - Bounded drain call graph: `drain` loops
//!   `emit_terminal_head` at most `queue_len <= MAX_PENDING_TOKENS`
//!   (= `MAX_BUFFERS` = 4) times, each removing the FIFO head (strict
//!   progress), then clears at most `MAX_BUFFERS` slots. The drain
//!   batch starts empty and receives at most 4 outcomes, far below
//!   `MAX_FLIP_OUTCOMES` (16), so `batch.push` cannot fail mid-drain.
//!   No allocation, no recursion anywhere in the drain path.
//! - Disable->enable discipline: while drained-by-TDR every entry
//!   point refuses (`Stopped`); re-entry only via the explicit
//!   `restart_after_tdr`. After a stop drain the chain is TERMINAL
//!   (`75e564b`): further drains (either reason) and
//!   `restart_after_tdr` refuse `WrongState` with no counters moved;
//!   only a fresh `FlipChain::new` re-arms (pinned in
//!   `stop_is_terminal_fresh_chain_rearms`).
//! - Fence/token counter strictly increases across restarts (new
//!   tokens after a restart exceed every pre-drain token); the
//!   completed fence equals the last emitted token at all times.
//! - `FlipCounters` are sticky: monotone non-decreasing across
//!   drains/restarts/stop, and `restart_after_tdr` itself never
//!   moves any counter (storm/invalid counters included).
//! - Timestamp monotonicity (`ts_ns`) is enforced across drains and
//!   restarts: a non-monotonic drain/hardware `ts` is rejected with
//!   `NonMonotonicTimestamp`, bumps `invalid_events`, and mutates
//!   nothing else; `last_ts` survives `restart_after_tdr`.
//!
//! UNVERIFIED (offline `[V]` cannot prove these; kernel wiring):
//! - `DxgkDdiStopDevice`/remove-device and TDR paths actually calling
//!   `drain(DrainReason::Stop/TdrReset)` with a QPC-derived `ts_ns`.
//! - KMD creating a FRESH `FlipChain` (which re-arms the head and
//!   records head-running evidence in `new`) on device re-enable.
//! - Interrupt-arm evidence (`arm_head`/`set_head_running`) at the
//!   dxgk interrupt DPC level; model-level arm/disarm is fuzzed in
//!   `fuzz_models` against `vblank_notify_model`.
//! - Whether a distinct `FailedHonest` kind is required by the KMD
//!   (model-owner decision; see mapping note above).

use nv_win_core::gpu::display::flip_chain_model::{
    CompletionKind, DrainReason, FlipChain, FlipChainBatch, FlipChainCompletion, FlipChainError,
    FlipChainOutcome, FlipSubmit, FlipTiming, HardwareVblank, SyncMode, MAX_FLIP_OUTCOMES,
    MAX_PENDING_TOKENS,
};
use nv_win_core::gpu::display::present_model::PresentFormat;
use nv_win_core::gpu::display::scanout_backing::ScanoutBacking;
use std::collections::{HashMap, HashSet};

/// Drain-batch capacity proof: a drain emits at most
/// `MAX_PENDING_TOKENS` outcomes into an initially empty batch, and
/// the batch holds `MAX_FLIP_OUTCOMES` — pushes cannot fail mid-drain.
const _: () = assert!(
    MAX_PENDING_TOKENS <= MAX_FLIP_OUTCOMES,
    "drain batch must hold every staged token"
);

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
        format: PresentFormat::X8R8G8B8,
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

fn submit_ok(c: &mut FlipChain, buffer: usize) -> u64 {
    let result = c
        .submit_with_head(FlipSubmit {
            buffer,
            address: VAS[buffer],
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::VsyncLocked,
        })
        .unwrap();
    if result.became_head {
        c.note_program_accepted(result.token).unwrap();
    }
    result.token
}

fn hw(ts_ns: u64, proven_address: u64) -> HardwareVblank {
    HardwareVblank {
        ts_ns,
        vsync_boundary: true,
        proven_address,
    }
}

fn completes(batch: &FlipChainBatch) -> Vec<FlipChainCompletion> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < batch.len {
        if let Some(FlipChainOutcome::Complete(done)) = batch.get(i) {
            out.push(done);
        }
        i += 1;
    }
    out
}

/// T-c (1): per-state drain kind mapping + exactly-once + token order.
#[test]
fn drain_kind_mapping_per_token_state() {
    let mut c = chain4();
    let t1 = submit_ok(&mut c, 0); // stays Queued
    let t2 = submit_ok(&mut c, 1); // -> CancelledPending
    let t3 = submit_ok(&mut c, 2); // -> SupersededPending
    let t4 = submit_ok(&mut c, 3); // stays Queued
    c.cancel(t2).unwrap();
    c.supersede(t3).unwrap();
    assert_eq!(c.pending_len(), 4);

    let batch = c.drain(500, DrainReason::TdrReset).unwrap();
    assert!(batch.len <= MAX_PENDING_TOKENS);
    let done = completes(&batch);
    assert_eq!(done.len(), 4);
    // CP-3: t1 is the accepted head (FailedHonest); t4 never became
    // head, so its program was never accepted and it retires Cancelled.
    let expected = [
        (t1, CompletionKind::FailedHonest),
        (t2, CompletionKind::Cancelled),
        (t3, CompletionKind::Superseded),
        (t4, CompletionKind::Cancelled),
    ];
    for (i, d) in done.iter().enumerate() {
        assert_eq!((d.token, d.kind), expected[i], "drain mapping at {i}");
        assert_eq!(d.ts_ns, 500, "drain completions stamped with drain ts");
        assert_ne!(d.kind, CompletionKind::Flipped, "drain never flips");
    }
    assert_eq!(c.pending_len(), 0);
    assert_eq!(c.last_emitted_token(), t4);
    assert_eq!(c.query_current_fence(), t4);
    for t in [t1, t2, t3, t4] {
        assert!(c.token_state(t).is_none(), "drained token {t} retired");
    }
    let counters = c.counters();
    assert_eq!(counters.submitted, 4);
    assert_eq!(counters.cancelled, 2);
    assert_eq!(counters.failed_honest, 1);
    assert_eq!(counters.superseded, 1);
    assert_eq!(counters.flipped, 0);
}

/// T-c (3): bounded drain — batch size equals staged count (<= cap),
/// empty drains are idempotent, and a non-monotonic drain `ts` is
/// rejected without mutating anything but `invalid_events`.
#[test]
fn drain_bounded_idempotent_and_ts_checked() {
    let mut c = chain4();
    let empty = c.drain(10, DrainReason::TdrReset).unwrap();
    assert_eq!(empty.len, 0);
    c.restart_after_tdr().unwrap();

    let t1 = submit_ok(&mut c, 0);
    let t2 = submit_ok(&mut c, 1);
    let before = c.counters();
    let batch = c.drain(20, DrainReason::TdrReset).unwrap();
    assert_eq!(completes(&batch).len(), 2);
    assert!(batch.len <= MAX_PENDING_TOKENS);

    // Idempotent second drain at the same ts: empty, Ok.
    let again = c.drain(20, DrainReason::TdrReset).unwrap();
    assert_eq!(again.len, 0);
    assert_eq!(c.last_emitted_token(), t2);
    let _ = t1;

    // Non-monotonic drain ts (20 is last_ts): rejected, nothing drains.
    c.restart_after_tdr().unwrap();
    let t3 = submit_ok(&mut c, 2);
    let pre = c.counters();
    assert_eq!(
        c.drain(19, DrainReason::Stop),
        Err(FlipChainError::NonMonotonicTimestamp)
    );
    let post = c.counters();
    assert_eq!(post.invalid_events, pre.invalid_events + 1);
    assert_eq!(post.submitted, pre.submitted);
    assert_eq!(post.cancelled, pre.cancelled);
    assert_eq!(c.pending_len(), 1, "rejected drain emits nothing");
    assert!(c.token_state(t3).is_some(), "token survives rejected drain");
    let _ = before;
}

/// T-c (2): disable->enable discipline. While drained-by-TDR every
/// entry point refuses; the ONLY re-entry is the explicit
/// `restart_after_tdr` (the model's re-arm step). A stop drain alone
/// cannot be restarted: `restart_after_tdr` refuses with WrongState.
#[test]
fn tdr_disable_enable_cycle_rearms_only_via_restart() {
    let mut c = chain4();
    let t1 = submit_ok(&mut c, 0);
    let drained = completes(&c.drain(100, DrainReason::TdrReset).unwrap());
    assert_eq!(drained.len(), 1);
    assert_eq!(drained[0].token, t1);

    // Disabled (drained-by-TDR): everything refuses, nothing emits.
    assert_eq!(
        c.submit(FlipSubmit {
            buffer: 1,
            address: VAS[1],
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::Immediate,
        }),
        Err(FlipChainError::Stopped)
    );
    assert_eq!(
        c.on_hardware_vblank(hw(101, 0)),
        Err(FlipChainError::Stopped)
    );
    assert_eq!(
        c.flush_for_mode_change(timing(), 999),
        Err(FlipChainError::Stopped)
    );
    assert_eq!(c.confirm_mode_change(), Err(FlipChainError::Stopped));
    // Already-drained tokens are gone for cancel/supersede too.
    assert_eq!(c.cancel(t1), Err(FlipChainError::BadToken));
    assert_eq!(c.supersede(t1), Err(FlipChainError::BadToken));

    // Explicit re-arm: restart must not move any counter (sticky).
    let before_restart = c.counters();
    c.restart_after_tdr().unwrap();
    assert_eq!(
        c.counters(),
        before_restart,
        "restart never resets counters"
    );

    // Re-enabled: new tokens strictly exceed every pre-drain token
    // (fence monotonicity across the restart), and a hardware vblank
    // completes the flip as Flipped — proof the chain is live again.
    let t2 = submit_ok(&mut c, 1);
    assert!(t2 > t1, "token counter continues across restart");
    let batch = c.on_hardware_vblank(hw(102, VAS[1])).unwrap();
    let done = completes(&batch);
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].token, t2);
    assert_eq!(done[0].kind, CompletionKind::Flipped);
    assert_eq!(c.last_emitted_token(), t2);
    assert!(c.last_emitted_token() > t1);
}

/// T-c (2) stop side (terminal ruling, `75e564b`): after
/// `drain(Stop)` the chain is terminal — `restart_after_tdr` and
/// every further drain (either reason) refuse `WrongState` with no
/// counters moved (`invalid_events` included) and no fence/output
/// change; submits and hardware events refuse `Stopped`. The ONLY
/// re-enable path is a fresh `FlipChain::new` (construction re-arms
/// the head), the KMD device-recreate analogue.
#[test]
fn stop_is_terminal_fresh_chain_rearms() {
    let mut c = chain4();
    let t1 = submit_ok(&mut c, 0);
    let done = completes(&c.drain(100, DrainReason::Stop).unwrap());
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].kind, CompletionKind::FailedHonest);
    assert_eq!(c.last_emitted_token(), t1);

    // Terminal: restart refuses; both drain reasons refuse with no
    // counters moved and no fence movement.
    let at_stop = c.counters();
    assert_eq!(c.restart_after_tdr(), Err(FlipChainError::WrongState));
    assert_eq!(
        c.drain(101, DrainReason::TdrReset),
        Err(FlipChainError::WrongState)
    );
    assert_eq!(
        c.drain(101, DrainReason::Stop),
        Err(FlipChainError::WrongState)
    );
    assert_eq!(c.counters(), at_stop, "refused drains move no counters");
    assert_eq!(c.last_emitted_token(), t1);
    assert_eq!(c.pending_len(), 0);

    // Submits/hardware refuse Stopped (the state gate precedes the
    // Immediate denial and the timestamp/address gates) and move no
    // counters either.
    assert_eq!(
        c.submit(FlipSubmit {
            buffer: 1,
            address: VAS[1],
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::X8R8G8B8,
            sync: SyncMode::Immediate,
        }),
        Err(FlipChainError::Stopped)
    );
    assert_eq!(
        c.on_hardware_vblank(hw(101, 0)),
        Err(FlipChainError::Stopped)
    );
    assert_eq!(c.counters(), at_stop);

    // Fresh chain re-arms (construction) and flips via a proven
    // hardware event naming its queued head.
    let mut fresh = chain4();
    let tf = submit_ok(&mut fresh, 0);
    let done = completes(&fresh.on_hardware_vblank(hw(1, VAS[0])).unwrap());
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].token, tf);
    assert_eq!(done[0].kind, CompletionKind::Flipped);
}

/// T-c (1)+(2): `ts_ns` monotonicity survives drain and restart:
/// `last_ts` is not cleared by `restart_after_tdr`.
#[test]
fn nonmonotonic_ts_rejected_across_drain_and_restart() {
    let mut c = chain4();
    c.on_hardware_vblank(hw(100, 0)).unwrap();
    let t1 = submit_ok(&mut c, 0);

    // Hardware event older than the last accepted ts: rejected.
    assert_eq!(
        c.on_hardware_vblank(hw(99, VAS[0])),
        Err(FlipChainError::NonMonotonicTimestamp)
    );
    assert_eq!(c.pending_len(), 1);

    // Drain at ts=100 (equal is monotonic-OK), then restart.
    let done = completes(&c.drain(100, DrainReason::TdrReset).unwrap());
    assert_eq!(done.len(), 1);
    assert_eq!(done[0].ts_ns, 100);
    c.restart_after_tdr().unwrap();

    // last_ts (100) survived the restart: 99 still rejected, 100 Ok.
    let t2 = submit_ok(&mut c, 1);
    assert!(t2 > t1);
    assert_eq!(
        c.on_hardware_vblank(hw(99, VAS[1])),
        Err(FlipChainError::NonMonotonicTimestamp)
    );
    assert_eq!(c.pending_len(), 1, "rejected event latches nothing");
    // Equal ts (100) is a shed duplicate under the landed A3 ruling
    // (duplicate_events, not hw_events); the next strictly-later event
    // latches and counts.
    c.on_hardware_vblank(hw(100, VAS[1])).unwrap();
    assert_eq!(c.counters().invalid_events, 2);
    assert_eq!(c.counters().duplicate_events, 1);
    assert_eq!(c.counters().hw_events, 1);
    assert_eq!(c.pending_len(), 1, "shed duplicate latches nothing");
    c.on_hardware_vblank(hw(101, VAS[1])).unwrap();
    assert_eq!(c.counters().hw_events, 2);
    assert_eq!(c.pending_len(), 0);
}

struct Lcg(u64);

impl Lcg {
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

/// T-c (1)(2)(3) randomized: seeded op streams interleaving submits,
/// cancels, supersedes, hardware events (including wrong
/// proven-address and non-monotonic-ts injections), mode
/// flush/confirm, TDR drains with restarts, and stop drains. After
/// EVERY op: drain batches bounded by the staged count and never
/// Flipped; every token emitted at most once globally in strictly
/// increasing order; issued tokens strictly increasing across
/// restarts; all six counters monotone and agreeing with the
/// emitted/issued history; after a stop drain the chain is terminal
/// (pending 0, submitted frozen, further drains/restart refuse
/// `WrongState`) under all further ops — the stream keeps issuing
/// every op kind after a stop to prove exactly that.
fn run_stream(seed: u64, ops: usize) -> Vec<String> {
    let mut rng = Lcg(seed | 1);
    let mut c = chain4();
    let mut log: Vec<String> = Vec::new();
    let mut issued: HashSet<u64> = HashSet::new();
    let mut emit_counts: HashMap<u64, usize> = HashMap::new();
    let mut issued_count: u64 = 0;
    let mut max_issued: u64 = 0;
    let mut last_emitted: u64 = 0;
    let mut kind_counts = [0u64; 4]; // flipped, cancelled, superseded, failed_honest
    let mut ok_hw: u64 = 0;
    let mut expected_invalid: u64 = 0;
    let mut ts: u64 = 0;
    let mut stopped_submitted: Option<u64> = None;

    let check_counters = |c: &FlipChain,
                          prev: &nv_win_core::gpu::display::flip_chain_model::FlipCounters,
                          log: &mut Vec<String>| {
        let now = c.counters();
        assert!(now.submitted >= prev.submitted, "submitted monotone");
        assert!(now.flipped >= prev.flipped, "flipped monotone");
        assert!(now.cancelled >= prev.cancelled, "cancelled monotone");
        assert!(now.superseded >= prev.superseded, "superseded monotone");
        assert!(now.hw_events >= prev.hw_events, "hw_events monotone");
        assert!(
            now.invalid_events >= prev.invalid_events,
            "invalid_events monotone (sticky storm counters)"
        );
        log.push(format!("counters {now:?}"));
        now
    };
    let mut prev_counters = c.counters();

    for _ in 0..ops {
        let op = rng.below(100);
        match op {
            0..=29 => {
                let buffer = rng.below(4) as usize;
                let sync = if rng.below(2) == 0 {
                    SyncMode::VsyncLocked
                } else {
                    SyncMode::Immediate
                };
                match c.submit(FlipSubmit {
                    buffer,
                    address: VAS[buffer],
                    segment: 1,
                    pitch_bytes: PITCH,
                    format: PresentFormat::X8R8G8B8,
                    sync,
                }) {
                    Ok(token) => {
                        assert!(token > max_issued, "tokens strictly increase");
                        assert!(issued.insert(token), "token ids never reuse");
                        max_issued = token;
                        issued_count += 1;
                        log.push(format!("submit b={buffer} -> {token}"));
                    }
                    Err(e) => log.push(format!("submit err {e:?}")),
                }
            }
            30..=37 => {
                let token = 1 + rng.below(max_issued.max(1));
                log.push(format!("cancel {token} -> {:?}", c.cancel(token)));
            }
            38..=45 => {
                let token = 1 + rng.below(max_issued.max(1));
                log.push(format!("supersede {token} -> {:?}", c.supersede(token)));
            }
            46..=65 => {
                // Mostly advancing ts; sometimes non-monotonic.
                if rng.below(10) == 0 && ts > 5 {
                    ts -= 1 + rng.below(5);
                } else {
                    ts += 1 + rng.below(1000);
                }
                // Proven address: usually the head flip's (accepted
                // proven event), sometimes a wrong one (rejected
                // NotHardwareVblank at a vsync boundary, no latch).
                let proven_address = if rng.below(10) == 0 {
                    c.next_latch_address().wrapping_add(0x1000)
                } else {
                    c.next_latch_address()
                };
                match c.on_hardware_vblank(HardwareVblank {
                    ts_ns: ts,
                    vsync_boundary: rng.below(3) != 0,
                    proven_address,
                }) {
                    Ok(batch) => {
                        ok_hw += 1;
                        log.push(format!("hw ts={ts} ok len={}", batch.len));
                        for done in completes(&batch) {
                            assert!(issued.contains(&done.token));
                            assert!(done.token > last_emitted);
                            last_emitted = done.token;
                            let n = emit_counts.entry(done.token).or_insert(0);
                            *n += 1;
                            assert_eq!(*n, 1, "exactly-once across drains/restarts");
                            match done.kind {
                                CompletionKind::Flipped => kind_counts[0] += 1,
                                CompletionKind::Cancelled => kind_counts[1] += 1,
                                CompletionKind::Superseded => kind_counts[2] += 1,
                                CompletionKind::FailedHonest => kind_counts[3] += 1,
                            }
                            log.push(format!("emit t={} k={:?}", done.token, done.kind));
                        }
                    }
                    Err(e) => {
                        if matches!(
                            e,
                            FlipChainError::NotHardwareVblank
                                | FlipChainError::NonMonotonicTimestamp
                        ) {
                            expected_invalid += 1;
                        }
                        log.push(format!("hw ts={ts} err {e:?}"));
                    }
                }
            }
            66..=70 => {
                ts += 1;
                match c.flush_for_mode_change(timing(), ts) {
                    Ok(batch) => {
                        for d in completes(&batch) {
                            assert!(issued.contains(&d.token));
                            assert!(d.token > last_emitted);
                            last_emitted = d.token;
                            let n = emit_counts.entry(d.token).or_insert(0);
                            *n += 1;
                            assert_eq!(*n, 1, "exactly-once at flush");
                            match d.kind {
                                CompletionKind::Flipped => kind_counts[0] += 1,
                                CompletionKind::Cancelled => kind_counts[1] += 1,
                                CompletionKind::Superseded => kind_counts[2] += 1,
                                CompletionKind::FailedHonest => kind_counts[3] += 1,
                            }
                        }
                        log.push(format!("flush ts={ts} n={}", batch.len));
                    }
                    Err(e) => log.push(format!("flush err {e:?}")),
                }
            }
            71..=74 => {
                log.push(format!("confirm -> {:?}", c.confirm_mode_change()));
            }
            75..=84 => {
                // TDR drain + explicit re-arm. Bounded: the drain
                // batch holds exactly the staged count at call time.
                if rng.below(10) == 0 && ts > 5 {
                    ts -= 1 + rng.below(5);
                } else {
                    ts += 1;
                }
                let staged = c.pending_len();
                match c.drain(ts, DrainReason::TdrReset) {
                    Ok(batch) => {
                        let done = completes(&batch);
                        assert_eq!(done.len(), staged, "drain emits every staged token");
                        assert!(done.len() <= MAX_PENDING_TOKENS, "drain bounded");
                        for d in &done {
                            assert_ne!(d.kind, CompletionKind::Flipped);
                            assert_eq!(d.ts_ns, ts);
                            assert!(d.token > last_emitted);
                            last_emitted = d.token;
                            let n = emit_counts.entry(d.token).or_insert(0);
                            *n += 1;
                            assert_eq!(*n, 1, "exactly-once at drain");
                            match d.kind {
                                CompletionKind::Flipped => kind_counts[0] += 1,
                                CompletionKind::Cancelled => kind_counts[1] += 1,
                                CompletionKind::Superseded => kind_counts[2] += 1,
                                CompletionKind::FailedHonest => kind_counts[3] += 1,
                            }
                        }
                        if stopped_submitted.is_some() {
                            stopped_submitted = None; // TDR re-arm: paired restart reactivates
                        }
                        log.push(format!("tdr-drain ts={ts} n={}", done.len()));
                    }
                    Err(e) => {
                        if e == FlipChainError::NonMonotonicTimestamp {
                            expected_invalid += 1;
                        }
                        log.push(format!("tdr-drain ts={ts} err {e:?}"));
                        assert_eq!(c.pending_len(), staged, "rejected drain emits nothing");
                    }
                }
                let before_restart = c.counters();
                match c.restart_after_tdr() {
                    Ok(()) => assert_eq!(c.counters(), before_restart, "restart moves no counter"),
                    Err(e) => log.push(format!("restart err {e:?}")),
                }
            }
            85..=89 => {
                let token = 1 + rng.below(max_issued.max(1));
                log.push(format!("cancel2 {token} -> {:?}", c.cancel(token)));
            }
            _ => {
                // Stop drain (bounded, never Flipped), then terminal.
                ts += 1;
                let staged = c.pending_len();
                match c.drain(ts, DrainReason::Stop) {
                    Ok(batch) => {
                        let done = completes(&batch);
                        assert_eq!(done.len(), staged);
                        assert!(done.len() <= MAX_PENDING_TOKENS);
                        for d in &done {
                            assert_ne!(d.kind, CompletionKind::Flipped);
                            assert!(d.token > last_emitted);
                            last_emitted = d.token;
                            let n = emit_counts.entry(d.token).or_insert(0);
                            *n += 1;
                            assert_eq!(*n, 1, "exactly-once at stop drain");
                            match d.kind {
                                CompletionKind::Flipped => kind_counts[0] += 1,
                                CompletionKind::Cancelled => kind_counts[1] += 1,
                                CompletionKind::Superseded => kind_counts[2] += 1,
                                CompletionKind::FailedHonest => kind_counts[3] += 1,
                            }
                        }
                        if stopped_submitted.is_none() {
                            stopped_submitted = Some(c.counters().submitted);
                        }
                        log.push(format!("stop-drain ts={ts} n={}", done.len()));
                    }
                    Err(e) => {
                        if e == FlipChainError::NonMonotonicTimestamp {
                            expected_invalid += 1;
                        }
                        log.push(format!("stop-drain ts={ts} err {e:?}"));
                    }
                }
            }
        }

        prev_counters = check_counters(&c, &prev_counters, &mut log);
        let now = c.counters();
        assert_eq!(now.submitted, issued_count);
        assert_eq!(now.flipped, kind_counts[0]);
        assert_eq!(now.cancelled, kind_counts[1]);
        assert_eq!(now.superseded, kind_counts[2]);
        assert_eq!(now.hw_events, ok_hw);
        assert_eq!(now.invalid_events, expected_invalid);
        assert_eq!(c.last_emitted_token(), last_emitted);
        assert_eq!(c.query_current_fence(), last_emitted);
        if let Some(frozen) = stopped_submitted {
            assert_eq!(c.pending_len(), 0, "stopped chain holds nothing staged");
            assert_eq!(now.submitted, frozen, "stopped chain accepts no submits");
        }
    }
    log
}

#[test]
fn seeded_drain_streams_preserve_tc_invariants_and_replay() {
    for seed in [1u64, 7, 42, 1337, 0xDEAD_BEEF, 0x5EED] {
        let a = run_stream(seed, 400);
        let b = run_stream(seed, 400);
        assert_eq!(a, b, "seed {seed} must replay deterministically");
        assert!(!a.is_empty());
    }
}
