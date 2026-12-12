//! Deterministic randomized differential for the scratch-batch
//! refusal seam: `FlipChain::note_program_refused` (by-value wrapper)
//! vs `note_program_refused_into` (caller-provided scratch batch),
//! driven over identical random op sequences on twin chains.
//!
//! `[V]` CONSISTENCY differential only: wrapper and `_into` share the
//! emission core by design, so byte-equality here proves the scratch
//! discipline (reset-on-entry, untouched-on-validation-error, no
//! stale-op leakage), not refusal legality — legality (WrongState
//! taxonomy, Accepted counted no-op) is pinned by the lib unit tests
//! and `fuzz_flip_chain`/`flip_adversarial`. Fixed-seed xorshift, no
//! external crates, bounded runtime; no VM/GPU/kernel.

use nv_win_core::gpu::display::flip_chain_model::{
    FlipChain, FlipChainBatch, FlipSubmit, FlipTiming, HardwareVblank, SyncMode,
};
use nv_win_core::gpu::display::present_model::PresentFormat;
use nv_win_core::gpu::display::scanout_backing::ScanoutBacking;

const VAS: [u64; 4] = [0x1000_2000, 0x1008_2000, 0x1010_2000, 0x1018_2000];
const PITCH: u32 = 7680;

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

fn submit(c: &mut FlipChain, buffer: usize) -> Result<(u64, bool), String> {
    match c.submit_with_head(FlipSubmit {
        buffer,
        address: VAS[buffer],
        segment: 1,
        pitch_bytes: PITCH,
        format: PresentFormat::X8R8G8B8,
        sync: SyncMode::VsyncLocked,
    }) {
        Ok(r) => Ok((r.token, r.became_head)),
        Err(e) => Err(format!("{e:?}")),
    }
}

/// A non-empty stale batch (ProgramFlip + Complete from a donor
/// chain) used to poison the `_into` scratch before each refusal.
fn stale_batch() -> FlipChainBatch {
    let mut donor = chain4();
    let (tok, head) = submit(&mut donor, 0).unwrap();
    assert!(head);
    donor.note_program_accepted(tok).unwrap();
    let (tok2, _) = submit(&mut donor, 1).unwrap();
    let _ = tok2;
    donor
        .on_hardware_vblank(HardwareVblank {
            ts_ns: 50,
            vsync_boundary: true,
            proven_address: VAS[0],
        })
        .unwrap()
}

fn err_str<T>(
    r: &Result<T, nv_win_core::gpu::display::flip_chain_model::FlipChainError>,
) -> String {
    match r {
        Ok(_) => "Ok".to_string(),
        Err(e) => format!("Err({e:?})"),
    }
}

fn run_seed(seed: u64) -> u32 {
    let mut rng = Rng(seed | 1);
    let mut a = chain4();
    let mut b = chain4();
    let stale = stale_batch();
    assert!(stale.len > 1, "stale template must be multi-op");
    let mut ts: u64 = 100;
    let mut last_token: u64 = 0;
    let mut outstanding: std::collections::VecDeque<u64> = std::collections::VecDeque::new();
    let mut refusals = 0u32;
    let mut legal_refusals = 0u32;

    for _step in 0..80 {
        ts += 1 + rng.below(9);
        match rng.below(10) {
            0..=2 => {
                let buf = rng.below(4) as usize;
                let expect_head = a.pending_len() == 0;
                let ra = submit(&mut a, buf);
                let rb = submit(&mut b, buf);
                assert_eq!(ra, rb, "submit divergence seed={seed}");
                if let Ok((tok, became_head)) = ra {
                    assert_eq!(became_head, expect_head, "became_head mismatch seed={seed}");
                    last_token = tok;
                    outstanding.push_back(tok);
                    if became_head && rng.below(4) == 0 {
                        a.note_program_accepted(tok).unwrap();
                        b.note_program_accepted(tok).unwrap();
                    }
                }
            }
            3..=4 => {
                let ev = HardwareVblank {
                    ts_ns: ts,
                    vsync_boundary: true,
                    proven_address: VAS[rng.below(4) as usize],
                };
                let ra = a.on_hardware_vblank(ev);
                let rb = b.on_hardware_vblank(ev);
                assert_eq!(err_str(&ra), err_str(&rb), "vblank divergence seed={seed}");
                if let (Ok(ba), Ok(bb)) = (&ra, &rb) {
                    assert_eq!(ba, bb, "vblank batch divergence seed={seed}");
                    let mut i = 0;
                    while i < ba.len {
                        if let Some(
                            nv_win_core::gpu::display::flip_chain_model::FlipChainOutcome::Complete(
                                d,
                            ),
                        ) = ba.get(i)
                        {
                            outstanding.retain(|t| *t != d.token);
                        }
                        i += 1;
                    }
                }
            }
            5 => {
                if last_token != 0 {
                    let ra = a.note_program_accepted(last_token);
                    let rb = b.note_program_accepted(last_token);
                    assert_eq!(err_str(&ra), err_str(&rb), "ack divergence seed={seed}");
                }
            }
            _ => {
                // Refusal differential point (weighted heaviest).
                refusals += 1;
                let target = match rng.below(3) {
                    0 => outstanding.front().copied().unwrap_or(last_token),
                    1 => last_token.wrapping_add(1),
                    _ => 0,
                };
                let rts = if rng.below(8) == 0 { 0 } else { ts };
                let ra = a.note_program_refused(target, rts);
                let mut scratch = stale;
                let rb = b.note_program_refused_into(target, rts, &mut scratch);
                assert_eq!(
                    err_str(&ra),
                    err_str(&rb),
                    "refusal outcome divergence seed={seed} target={target} ts={rts}"
                );
                match (&ra, &rb) {
                    (Ok(ba), Ok(())) => {
                        legal_refusals += 1;
                        assert_eq!(*ba, scratch, "_into scratch != wrapper batch seed={seed}");
                        // Spec shape of the refusal batch (twin-blind
                        // mutations like a skipped settle must die
                        // here, not on twin equality): exactly the
                        // target Cancelled at rts, plus a ProgramFlip
                        // naming the next outstanding token if any.
                        let expected_next = outstanding.iter().copied().find(|t| *t != target);
                        let (mut n_complete, mut has_cancel, mut prog_next) = (0u32, false, false);
                        let mut i = 0;
                        while i < ba.len {
                            match ba.get(i) {
                                Some(nv_win_core::gpu::display::flip_chain_model::FlipChainOutcome::Complete(d)) => {
                                    n_complete += 1;
                                    if d.token == target
                                        && d.kind == nv_win_core::gpu::display::flip_chain_model::CompletionKind::Cancelled
                                        && d.ts_ns == rts
                                    {
                                        has_cancel = true;
                                    }
                                }
                                Some(nv_win_core::gpu::display::flip_chain_model::FlipChainOutcome::ProgramFlip { token: t2, .. })
                                    if Some(t2) == expected_next =>
                                {
                                    prog_next = true;
                                }
                                _ => {}
                            }
                            i += 1;
                        }
                        assert!(
                            has_cancel && n_complete == 1,
                            "refusal batch shape seed={seed}"
                        );
                        if let Some(nx) = expected_next {
                            assert!(prog_next, "next-head ProgramFlip({nx}) missing seed={seed}");
                        }
                        outstanding.retain(|t| *t != target);
                    }
                    (Err(_), Err(_)) => {
                        assert_eq!(
                            scratch, stale,
                            "_into error path mutated scratch seed={seed}"
                        );
                    }
                    _ => unreachable!("outcome kinds already asserted equal"),
                }
            }
        }
        assert_eq!(
            format!("{:?}", a.counters()),
            format!("{:?}", b.counters()),
            "counter divergence seed={seed}"
        );
        assert_eq!(
            a.pending_len(),
            b.pending_len(),
            "pending divergence seed={seed}"
        );
    }
    assert!(refusals > 0);
    legal_refusals
}

#[test]
fn refused_into_matches_wrapper_random_sequences() {
    let mut legal_total = 0u32;
    for i in 0..300u64 {
        legal_total += run_seed(0x5eed_0001u64.wrapping_add(i.wrapping_mul(0x9E37_79B9_7F4A_7C15)));
    }
    assert!(legal_total > 500, "legal refusals exercised: {legal_total}");
}
