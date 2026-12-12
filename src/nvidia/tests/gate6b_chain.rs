//! Gate-6b end-to-end flip/vblank chain on the `SimGpuDevice` oracle.
//!
//! Chain under test: DDI payload (`flip_token`, `format`) →
//! `flip_completion_model` verdict → `flip_chain_model` (R-G61, landed on
//! main identical to authoritative `7d59564`) → `hardware_vblank_proven`
//! → `HardwareVblank{ts_ns}` → completion/notify ops. Evidence `[V]`
//! offline only; no VM, no hardware.
//!
//! The harness boots sim backing (GMMU-mapped scanout surfaces +
//! channel), registers the same surfaces with the flip chain, and
//! drives both models from one DDI script, asserting cross-model
//! consistency at every step: verdict `Progressing` ↔ chain `Queued`,
//! proof accepted ↔ `Complete(Flipped)` + `NotifyVsync`, shed proof ↔
//! chain untouched. Seven scenarios: happy flip pair, missed vblank,
//! storm shed, TDR drain mid-flight, Stop terminal, token reuse
//! refusal, wrong-format refusal.

use nv_win_core::gpu::display::evo_notifier::{NotifierClass, NOTIFIER_DWORDS};
use nv_win_core::gpu::display::flip_chain_model::{
    CompletionKind, DrainReason, FlipChain, FlipChainBatch, FlipChainCompletion, FlipChainError,
    FlipChainOutcome, FlipChainTokenState, FlipSubmit, FlipTiming, HardwareVblank, SyncMode,
};
use nv_win_core::gpu::display::flip_completion_model::{
    finished_notifier_record, DdiEvent, FlipCompletionModel, FlipOutcome, StepReport, WaitVerdict,
    VIDPN_SOURCE_ID,
};
use nv_win_core::gpu::display::present_model::PresentFormat;
use nv_win_core::gpu::display::scanout_backing::ScanoutBacking;
use nv_win_core::gpu::display::vblank_notify_model::STORM_LIMIT;
use nv_win_core::gpu::gmmu_ga10x::{
    EntryWrite, MapAttr, PageSize, PdeAperture, PteAperture, WalkLeaf,
};
use nv_win_core::gpu::sim_gpu_model::SimGpuDevice;
use nv_win_core::gpu::submit_model::{FenceWidth, RingConfig};

const VRAM_BYTES: usize = 20 * 1024 * 1024;
const VA_BASE: u64 = 0x1_0000_0000;
const PA_BASE: u64 = 0x10_0000;
const PITCH: u32 = 7680;
const FRAME: u64 = 8294400; // 7680 * 1080
const NBUF: usize = 2;
const SEGMENT: u32 = 1;
const TS_START_NS: u64 = 1_000_000_000;

fn timing_1080p60() -> FlipTiming {
    FlipTiming {
        active_width: 1920,
        active_height: 1080,
        htotal: 2200,
        vtotal: 1125,
        vactive: 1080,
        pixel_clock_khz: 148500,
    }
}

fn buf_va(i: usize) -> u64 {
    VA_BASE + FRAME * i as u64
}

fn buf_pa(i: usize) -> u64 {
    PA_BASE + FRAME * i as u64
}

fn ring_cfg() -> RingConfig {
    RingConfig {
        chid: 0x1001,
        runlist_id: 0,
        node_ordinal: 0,
        engine_ordinal: 0,
        ring_entries: 16,
        gpfifo_gpu_va: 0x3000_0000,
        pb_arena_gpu_va: 0x3100_0000,
        pb_arena_dwords: 1024,
        sem_gpu_va: 0x3200_0000,
        fence_width: FenceWidth::Bits64,
        host_subchannel: 0,
    }
}

/// Gate-6b harness: sim oracle + verdict model + real flip chain.
///
/// Proven-event bridge (G6-11 seat, finalized against `08c9c74` §10):
/// the kernel completion path is PDISP claim → ring →
/// `hardware_vblank_proven_ts` on the owned chain → accepted plan →
/// `HardwareVblank` built (only site) → `FlipChain::on_hardware_vblank`
/// → `NotifyInterrupt` collected for post-unlock DIRQL emit. Until
/// `kernel-wddm/src/vblank_chain.rs` lands, the harness plays the
/// ISR/ring/DPC roles offline in the same order — ONLY proofs that
/// produced a notify become `HardwareVblank{ts_ns}` values for the
/// chain; `Err` sheds and storm-shed empty accepts are dropped and
/// counted. The G6-11 `hardware_vblank_proven_ts` monotonic-ts gate
/// strengthens the proof without changing this rule (forward iff the
/// plan notified). Constructing a `HardwareVblank` anywhere except
/// `prove_vblank` is a bug. (The `ScanoutPresenter` DDI facade,
/// `461fd35`, will own these consults when G6-13 lands; the harness
/// drives the models directly until then.)
struct Chain6b<'a> {
    sim: SimGpuDevice<'a>,
    verdict: FlipCompletionModel,
    chain: FlipChain,
    now_ts_ns: u64,
    frame_ns: u64,
    forwarded: u32,
    /// Next notifier present_count to mint (A1 binding: every
    /// retrace carries a fresh count; replays shed as stale).
    next_count: u8,
}

impl<'a> Chain6b<'a> {
    fn boot(sim: SimGpuDevice<'a>) -> Self {
        let timing = timing_1080p60();
        assert!(timing.valid());
        let mut h = Self {
            sim,
            verdict: FlipCompletionModel::new(2200, 1125, 1080),
            chain: FlipChain::new(0, NBUF, timing).unwrap(),
            now_ts_ns: TS_START_NS,
            frame_ns: timing.frame_period_ns(),
            forwarded: 0,
            next_count: 1,
        };
        assert!(h.frame_ns > 0);
        // Oracle backing: map every scanout surface on the sim GMMU and
        // prove the mapping before the chain may reference it.
        for i in 0..NBUF {
            h.map_surface(buf_va(i), buf_pa(i), FRAME);
            assert!(matches!(
                h.sim.walk_va(buf_va(i)).unwrap().leaf,
                WalkLeaf::Mapped(_)
            ));
            assert!(matches!(
                h.sim.walk_va(buf_va(i) + FRAME - 4096).unwrap().leaf,
                WalkLeaf::Mapped(_)
            ));
        }
        h.sim.register_channel(&ring_cfg()).unwrap();
        // Chain registration against the same backing + residency.
        for i in 0..NBUF {
            h.chain
                .register_buffer(
                    i,
                    ScanoutBacking {
                        alloc_id: 1 + i as u64,
                        gpu_va: buf_va(i),
                        pa: buf_pa(i),
                        size_bytes: FRAME,
                        pitch_bytes: PITCH,
                        format: PresentFormat::B8G8R8A8,
                    },
                )
                .unwrap();
            h.chain.note_buffer_resident(i, true).unwrap();
        }
        // Verdict model: armed + running + CRTC_VSYNC enabled.
        h.verdict.arm_head(0);
        h.verdict.set_head_running(0, true);
        h.verdict.step(DdiEvent::ControlInterrupt {
            source: VIDPN_SOURCE_ID,
            enable: true,
        });
        h
    }

    fn map_surface(&mut self, va: u64, pa: u64, size: u64) {
        let mut attr = MapAttr::default_vram(PageSize::K4);
        attr.aperture = PteAperture::Video;
        let mut off = 0u64;
        while off < size {
            let step = (size - off).min(32 * 4096);
            let mut chunk = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            self.sim
                .map_va(va + off, pa + off, step, attr, &mut chunk)
                .unwrap();
            off += step;
        }
    }

    /// One DDI flip program through BOTH models. The chain mints the
    /// token (M5 single allocator); the same token rides the DDI event
    /// into the verdict model.
    fn submit_ddi(&mut self, buffer: usize, format: PresentFormat) -> (u64, StepReport) {
        let submitted = self
            .chain
            .submit_with_head(FlipSubmit {
                buffer,
                address: buf_va(buffer),
                segment: SEGMENT,
                pitch_bytes: PITCH,
                format,
                sync: SyncMode::VsyncLocked,
            })
            .unwrap();
        if submitted.became_head {
            self.chain.note_program_accepted(submitted.token).unwrap();
        }
        let token = submitted.token;
        let report = self.verdict.step(DdiEvent::SetVidPnSourceAddress {
            source: VIDPN_SOURCE_ID,
            segment: SEGMENT,
            address: buf_va(buffer),
            pitch_bytes: PITCH,
            mode_change: false,
            flip_immediate: false,
            flip_token: token,
            format,
        });
        assert_eq!(report.error, None);
        assert_eq!(
            self.verdict.flip_outcome(token),
            Some(FlipOutcome::Completable)
        );
        (token, report)
    }

    /// Feed one retrace with latch evidence through the proof. Returns
    /// the chain batch iff the proof produced a notify (in which case
    /// exactly one `HardwareVblank{ts_ns}` was built and forwarded).
    /// Both shed kinds stay local: `Err` sheds (mismatch /
    /// not-complete) AND storm-shed accepts (chain-level empty plan,
    /// `storm_dropped`), since the guard shed them precisely to avoid
    /// over-delivery. NOTE (G6-11 seam): all scenarios here run with
    /// CRTC_VSYNC reporting enabled; the reporting-disabled path needs
    /// the kernel's enabled gate before any forward, because the chain
    /// emits `NotifyVsync` unconditionally per event.
    fn fresh_words(&mut self) -> [u32; NOTIFIER_DWORDS] {
        let words = finished_notifier_record(self.next_count);
        self.next_count = self.next_count.wrapping_add(1);
        words
    }

    fn prove_vblank(&mut self, va: u64) -> Option<FlipChainBatch> {
        let words = self.fresh_words();
        let report = self.verdict.step(DdiEvent::HardwareVblank {
            head: 0,
            hw_address: va,
            notifier_class: NotifierClass::Ca7eWindow,
            notifier_words: words,
        });
        if report.notified == 0 {
            // Shed or storm-shed: the chain must never hear about it.
            assert_eq!(report, StepReport::NONE);
            return None;
        }
        self.now_ts_ns += self.frame_ns;
        let batch = self
            .chain
            .on_hardware_vblank(HardwareVblank {
                ts_ns: self.now_ts_ns,
                vsync_boundary: true,
                proven_address: va,
            })
            .unwrap();
        // CP-2: the seat programs the next head named by ProgramFlip.
        let mut i = 0;
        while i < batch.len {
            if let Some(FlipChainOutcome::ProgramFlip { token, .. }) = batch.get(i) {
                self.chain.note_program_accepted(token).unwrap();
            }
            i += 1;
        }
        self.forwarded += 1;
        // The KMD DPC drains every vblank; mirror it so the storm
        // guard only trips when a scenario deliberately skips drains.
        self.verdict.step(DdiEvent::DpcDrained);
        Some(batch)
    }

    fn unmap_surface(&mut self, va: u64, size: u64) {
        // One write entry per cleared page: unmap in chunks.
        let mut off = 0u64;
        while off < size {
            let step = (size - off).min(32 * 4096);
            let mut chunk = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            self.sim
                .unmap_va(va + off, step, PageSize::K4, &mut chunk)
                .unwrap();
            off += step;
        }
    }

    fn teardown(mut self) {
        for i in 0..NBUF {
            self.unmap_surface(buf_va(i), FRAME);
            assert!(matches!(
                self.sim.walk_va(buf_va(i)).unwrap().leaf,
                WalkLeaf::Unmapped { .. }
            ));
        }
        self.sim.unregister_channel(0x1001).unwrap();
    }
}

fn new_sim<'a>(
    vram: &'a mut [u8],
    sysmem: &'a mut [u8],
    pt_arena: &'a mut [u64],
) -> SimGpuDevice<'a> {
    SimGpuDevice::new(
        vram,
        PA_BASE,
        sysmem,
        0x2000_0000,
        pt_arena,
        0x3000_0000,
        PdeAperture::SystemCoherent,
    )
    .unwrap()
}

/// Collect one batch's outcomes into plain vectors for assertions.
fn split_batch(batch: &FlipChainBatch) -> (Vec<u64>, Vec<FlipChainCompletion>, Vec<u64>) {
    let mut programs = Vec::new();
    let mut completes = Vec::new();
    let mut notifies = Vec::new();
    let mut i = 0;
    while i < batch.len {
        match batch.get(i) {
            Some(FlipChainOutcome::ProgramFlip { token, .. }) => programs.push(token),
            Some(FlipChainOutcome::Complete(c)) => completes.push(c),
            Some(FlipChainOutcome::NotifyVsync { ts_ns }) => notifies.push(ts_ns),
            None => {}
        }
        i += 1;
    }
    (programs, completes, notifies)
}

#[test]
fn gate6b_happy_flip_pair() {
    let mut vram = vec![0u8; VRAM_BYTES];
    let mut sysmem = vec![0u8; 64 * 1024];
    let mut pt_arena = vec![0u64; 8192];
    let mut h = Chain6b::boot(new_sim(&mut vram, &mut sysmem, &mut pt_arena));

    let (t1, _) = h.submit_ddi(0, PresentFormat::B8G8R8A8);
    let (t2, _) = h.submit_ddi(1, PresentFormat::B8G8R8A8);
    assert!(t1 < t2, "single allocator mints in order");
    assert_eq!(h.verdict.wait_verdict(), WaitVerdict::Progressing);

    // First retrace latches buffer 0: program + exactly-once
    // completion + vsync notify, all stamped with the event ts.
    let b1 = h.prove_vblank(buf_va(0)).expect("proof accepts");
    let (programs, completes, notifies) = split_batch(&b1);
    // CP-2: the completion batch programs the NEXT head (t2), not the
    // completing token.
    assert_eq!(programs, vec![t2]);
    assert_eq!(completes.len(), 1);
    assert_eq!(completes[0].token, t1);
    assert_eq!(completes[0].kind, CompletionKind::Flipped);
    assert_eq!(completes[0].address, buf_va(0));
    assert_eq!(notifies, vec![completes[0].ts_ns]);
    let ts1 = completes[0].ts_ns;
    assert_eq!(
        h.verdict.flip_outcome(t1),
        Some(FlipOutcome::CompletedNotified)
    );
    assert_eq!(h.chain.last_emitted_token(), t1);

    // Second retrace retires the pair; the OS wait closes.
    let b2 = h.prove_vblank(buf_va(1)).expect("proof accepts");
    let (programs, completes, notifies) = split_batch(&b2);
    assert!(programs.is_empty(), "no next head to program");
    assert_eq!(completes.len(), 1);
    assert_eq!(completes[0].token, t2);
    assert_eq!(completes[0].kind, CompletionKind::Flipped);
    assert_eq!(notifies, vec![completes[0].ts_ns]);
    assert!(
        completes[0].ts_ns > ts1,
        "event timestamps advance monotonically"
    );
    assert_eq!(h.verdict.wait_verdict(), WaitVerdict::NoWaitOpen);
    assert_eq!(h.chain.last_emitted_token(), t2);
    assert_eq!(h.forwarded, 2);
    h.teardown();
}

#[test]
fn gate6b_missed_vblank_no_completion_no_synthetic() {
    let mut vram = vec![0u8; VRAM_BYTES];
    let mut sysmem = vec![0u8; 64 * 1024];
    let mut pt_arena = vec![0u64; 8192];
    let mut h = Chain6b::boot(new_sim(&mut vram, &mut sysmem, &mut pt_arena));

    let (t1, _) = h.submit_ddi(0, PresentFormat::B8G8R8A8);
    // A retrace naming an address nothing latched: the proof sheds
    // (AddressMismatch) and the chain is never invoked.
    assert_eq!(h.prove_vblank(buf_va(1)), None);
    assert_eq!(h.forwarded, 0);
    assert_eq!(h.chain.last_emitted_token(), 0);
    assert_eq!(h.chain.token_state(t1), Some(FlipChainTokenState::Queued));
    assert_eq!(h.verdict.flip_outcome(t1), Some(FlipOutcome::Completable));
    assert_eq!(h.verdict.wait_verdict(), WaitVerdict::Progressing);
    assert_eq!(h.verdict.notify_emitted(), 0);

    // The chain independently refuses an unproven event aimed at it.
    h.now_ts_ns += h.frame_ns;
    let err = h
        .chain
        .on_hardware_vblank(HardwareVblank {
            ts_ns: h.now_ts_ns,
            vsync_boundary: true,
            proven_address: buf_va(1),
        })
        .unwrap_err();
    assert_eq!(err, FlipChainError::NotHardwareVblank);
    assert_eq!(h.chain.token_state(t1), Some(FlipChainTokenState::Queued));
    assert_eq!(h.chain.last_emitted_token(), 0);

    // Recovery: the true latch completes exactly once, no residue.
    let b = h.prove_vblank(buf_va(0)).expect("proof accepts");
    let (_, completes, _) = split_batch(&b);
    assert_eq!(completes.len(), 1);
    assert_eq!(completes[0].token, t1);
    assert_eq!(completes[0].kind, CompletionKind::Flipped);
    assert_eq!(h.forwarded, 1);
    h.teardown();
}

#[test]
fn gate6b_storm_shed() {
    let mut vram = vec![0u8; VRAM_BYTES];
    let mut sysmem = vec![0u8; 64 * 1024];
    let mut pt_arena = vec![0u64; 8192];
    let mut h = Chain6b::boot(new_sim(&mut vram, &mut sysmem, &mut pt_arena));

    let (t1, _) = h.submit_ddi(0, PresentFormat::B8G8R8A8);
    // Flood matching retraces with NO DPC drain: STORM_LIMIT produce
    // notifies (first retires the flip, rest notify-only), then the
    // guard sheds whole (chain-level empty accepts, `storm_dropped`).
    // (`prove_vblank` drains, so drive the DDI layer directly here,
    // forwarding exactly like the bridge: notify iff notified > 0.)
    for _ in 0..STORM_LIMIT + 2 {
        // Fresh count per retrace (A1 binding); the storm guard (not
        // the freshness gate) must be what sheds the tail.
        let words = h.fresh_words();
        let report = h.verdict.step(DdiEvent::HardwareVblank {
            head: 0,
            hw_address: buf_va(0),
            notifier_class: NotifierClass::Ca7eWindow,
            notifier_words: words,
        });
        if report.notified == 0 {
            assert_eq!(report, StepReport::NONE);
            continue;
        }
        assert_eq!(report.notified, 1);
        h.now_ts_ns += h.frame_ns;
        h.chain
            .on_hardware_vblank(HardwareVblank {
                ts_ns: h.now_ts_ns,
                vsync_boundary: true,
                proven_address: buf_va(0),
            })
            .unwrap();
        h.forwarded += 1;
    }
    assert_eq!(h.forwarded, STORM_LIMIT);
    assert_eq!(h.verdict.chain().storm_dropped(), 2);
    // No `Err` sheds happened: storm sheds are chain-level empty
    // accepts, all counted above; nothing bypassed the bridge.
    assert_eq!(h.verdict.hw_vblank_shed(), 0);
    assert_eq!(h.verdict.stale_proof_shed(), 0);
    // The flip retired exactly once (first accepted retrace); the
    // storm added notifies, never a second completion.
    assert_eq!(h.chain.last_emitted_token(), t1);
    assert_eq!(
        h.verdict.flip_outcome(t1),
        Some(FlipOutcome::CompletedNotified)
    );
    assert_eq!(h.chain.token_state(t1), None);

    // Recovery: one DPC drain reopens the proof path.
    h.verdict.step(DdiEvent::DpcDrained);
    assert!(h.prove_vblank(buf_va(0)).is_some());
    h.teardown();
}

#[test]
fn gate6b_tdr_drain_mid_flight() {
    let mut vram = vec![0u8; VRAM_BYTES];
    let mut sysmem = vec![0u8; 64 * 1024];
    let mut pt_arena = vec![0u64; 8192];
    let mut h = Chain6b::boot(new_sim(&mut vram, &mut sysmem, &mut pt_arena));

    let (t1, _) = h.submit_ddi(0, PresentFormat::B8G8R8A8);
    let (t2, _) = h.submit_ddi(1, PresentFormat::B8G8R8A8);
    // TDR reset: every staged token completes exactly once as
    // FailedHonest (A8 honest close for queued flips; never
    // Flipped), stamped with the drain ts, in token order.
    h.now_ts_ns += h.frame_ns;
    let drain_ts = h.now_ts_ns;
    let batch = h.chain.drain(drain_ts, DrainReason::TdrReset).unwrap();
    let (programs, completes, _) = split_batch(&batch);
    assert!(programs.is_empty());
    assert_eq!(completes.len(), 2);
    assert_eq!([completes[0].token, completes[1].token], [t1, t2]);
    // CP-3 drain split: t1 was the accepted head (FailedHonest); t2
    // never became head, so its program was never accepted and it
    // retires Cancelled. Both are terminal OS-wait failures.
    assert_eq!(completes[0].kind, CompletionKind::FailedHonest);
    assert_eq!(completes[1].kind, CompletionKind::Cancelled);
    assert!(completes.iter().all(|c| c.ts_ns == drain_ts));
    assert_eq!(h.chain.last_emitted_token(), t2);

    // The verdict side mirrors the KMD source teardown on TDR: the
    // orphaned flips fail honestly, then the source re-arms. Cross-model
    // agreement (A8): chain terminal completions pair with an abandoned
    // (closed, counted) verdict — never a silent hang. (Kinds converge
    // when G5-5's `CompletionKind::FailedHonest` lands; main still
    // emits `Cancelled` here.)
    h.verdict.disarm();
    assert_eq!(h.verdict.flip_outcome(t1), Some(FlipOutcome::FailedHonest));
    assert_eq!(
        h.verdict.wait_verdict(),
        WaitVerdict::AbandonedOnReset { failed: 2 }
    );
    h.chain.restart_after_tdr().unwrap();
    h.verdict.arm_head(0);
    h.verdict.set_head_running(0, true);
    h.verdict.step(DdiEvent::ControlInterrupt {
        source: VIDPN_SOURCE_ID,
        enable: true,
    });

    // Post-restart chain is fully usable with fresh tokens.
    let (t3, _) = h.submit_ddi(0, PresentFormat::B8G8R8A8);
    assert!(t3 > t2);
    let b = h.prove_vblank(buf_va(0)).expect("proof accepts");
    let (_, completes, _) = split_batch(&b);
    assert_eq!(completes.len(), 1);
    assert_eq!(completes[0].token, t3);
    assert_eq!(completes[0].kind, CompletionKind::Flipped);
    h.teardown();
}

#[test]
fn gate6b_stop_terminal() {
    let mut vram = vec![0u8; VRAM_BYTES];
    let mut sysmem = vec![0u8; 64 * 1024];
    let mut pt_arena = vec![0u64; 8192];
    let mut h = Chain6b::boot(new_sim(&mut vram, &mut sysmem, &mut pt_arena));

    let (t1, _) = h.submit_ddi(0, PresentFormat::B8G8R8A8);
    h.now_ts_ns += h.frame_ns;
    let batch = h.chain.drain(h.now_ts_ns, DrainReason::Stop).unwrap();
    let (_, completes, _) = split_batch(&batch);
    assert_eq!(completes.len(), 1);
    assert_eq!(completes[0].token, t1);
    assert_eq!(completes[0].kind, CompletionKind::FailedHonest);

    // Terminal: submit, vblank, and TDR-restart are all refused.
    let err = h
        .chain
        .submit(FlipSubmit {
            buffer: 1,
            address: buf_va(1),
            segment: SEGMENT,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
            sync: SyncMode::VsyncLocked,
        })
        .unwrap_err();
    assert_eq!(err, FlipChainError::Stopped);
    h.now_ts_ns += h.frame_ns;
    let err = h
        .chain
        .on_hardware_vblank(HardwareVblank {
            ts_ns: h.now_ts_ns,
            vsync_boundary: true,
            proven_address: buf_va(0),
        })
        .unwrap_err();
    assert_eq!(err, FlipChainError::Stopped);
    assert_eq!(
        h.chain.restart_after_tdr().unwrap_err(),
        FlipChainError::WrongState
    );
    assert_eq!(h.chain.last_emitted_token(), t1);
    // Verdict side mirrors the teardown: abandoned, closed, counted.
    h.verdict.disarm();
    assert_eq!(
        h.verdict.wait_verdict(),
        WaitVerdict::AbandonedOnReset { failed: 1 }
    );
    // `75e564b` (Stop gate, lands via G5-5) additionally refuses a
    // second drain after Stop with WrongState; that stricter refusal
    // is pinned by that lane's own unit tests. Stable across both:
    // only a fresh `FlipChain::new` re-arms (the KMD rebuilds the
    // chain on device re-enable).
    let mut fresh = FlipChain::new(0, NBUF, timing_1080p60()).unwrap();
    fresh
        .register_buffer(
            0,
            ScanoutBacking {
                alloc_id: 101,
                gpu_va: buf_va(0),
                pa: buf_pa(0),
                size_bytes: FRAME,
                pitch_bytes: PITCH,
                format: PresentFormat::B8G8R8A8,
            },
        )
        .unwrap();
    fresh.note_buffer_resident(0, true).unwrap();
    assert!(fresh
        .submit(FlipSubmit {
            buffer: 0,
            address: buf_va(0),
            segment: SEGMENT,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
            sync: SyncMode::VsyncLocked,
        })
        .is_ok());
    h.teardown();
}

#[test]
fn gate6b_token_reuse_refused() {
    let mut vram = vec![0u8; VRAM_BYTES];
    let mut sysmem = vec![0u8; 64 * 1024];
    let mut pt_arena = vec![0u64; 8192];
    let mut h = Chain6b::boot(new_sim(&mut vram, &mut sysmem, &mut pt_arena));

    // Retire a token, then reuse it: BadToken (also for token 0,
    // which the allocator never mints).
    let (t1, _) = h.submit_ddi(0, PresentFormat::B8G8R8A8);
    let b = h.prove_vblank(buf_va(0)).expect("proof accepts");
    let (_, completes, _) = split_batch(&b);
    assert_eq!(completes.len(), 1);
    assert_eq!(h.chain.token_state(t1), None);
    assert_eq!(h.chain.cancel(t1).unwrap_err(), FlipChainError::BadToken);
    assert_eq!(h.chain.cancel(0).unwrap_err(), FlipChainError::BadToken);
    // The verdict history still names the retired flip.
    assert_eq!(
        h.verdict.flip_outcome(t1),
        Some(FlipOutcome::CompletedNotified)
    );

    // Double-cancel of a queued token: TokenNotQueued the second time.
    let (t2, _) = h.submit_ddi(1, PresentFormat::B8G8R8A8);
    h.chain.cancel(t2).unwrap();
    assert_eq!(
        h.chain.cancel(t2).unwrap_err(),
        FlipChainError::TokenNotQueued
    );
    h.teardown();
}

#[test]
fn gate6b_wrong_format_refused() {
    let mut vram = vec![0u8; VRAM_BYTES];
    let mut sysmem = vec![0u8; 64 * 1024];
    let mut pt_arena = vec![0u64; 8192];
    let mut h = Chain6b::boot(new_sim(&mut vram, &mut sysmem, &mut pt_arena));

    // Submit the good flip FIRST so the queue head latches cleanly.
    let (t_ok, _) = h.submit_ddi(1, PresentFormat::B8G8R8A8);
    // The S2 format pin refuses a divergent submit at the chain, so a
    // wrong-format token can never be staged or programmed at all.
    let err = h
        .chain
        .submit(FlipSubmit {
            buffer: 0,
            address: buf_va(0),
            segment: SEGMENT,
            pitch_bytes: PITCH,
            format: PresentFormat::Fp16,
            sync: SyncMode::VsyncLocked,
        })
        .unwrap_err();
    assert!(
        matches!(err, FlipChainError::FormatMismatch),
        "divergent format must refuse at submit, got {err:?}"
    );
    // Positive control: the matching 32-bit format programs fine and
    // the ProgramFlip outcome carries the registered format.
    assert!(h.chain.iso_program_for(t_ok, 1, 0).is_ok());
    let b = h.prove_vblank(buf_va(1)).expect("proof accepts");
    let (programs, completes, _) = split_batch(&b);
    // CP-2: no next head, so the completion batch carries no ProgramFlip.
    assert!(programs.is_empty());
    assert_eq!(completes.len(), 1);
    assert_eq!(completes[0].token, t_ok);
    assert_eq!(completes[0].kind, CompletionKind::Flipped);
    // The wrong-format submit was refused before staging: no token
    // exists and the chain queues nothing extra.
    assert_eq!(h.chain.pending_len(), 0);
    h.teardown();
}
