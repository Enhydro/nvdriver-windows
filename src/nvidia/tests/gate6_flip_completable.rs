//! Offline completable-flip proof: cross-model sequence + sim oracle (`[V]`
//! host/core only; no VM, no hardware).
//!
//! One deterministic scenario walks a token through the landed core
//! contracts with a fake publisher/executor:
//!
//! registration (`plan_registration_backing` + `register_buffer`) ->
//! `submit_with_head` (`became_head`) -> program-ahead (fake executor:
//! Core/Window ring append, adjacent Core-then-Window PUTs, bounded GET
//! sampling, both FINISHED records, `note_program_accepted`) -> simulated
//! hardware vblank + notifier snapshot (`Finished`, fresh `PRESENT_COUNT`)
//! -> `on_hardware_vblank` -> `NotifyVsync` + `Complete{Flipped}` exactly
//! once -> next-head `ProgramFlip` -> token fence advances in its own
//! space -> second flip completes in order.
//!
//! Negative legs live in the same suite: publish refusal at submit-ahead
//! (`Complete{Cancelled}`, never `Flipped`, B5-shaped mapping),
//! `PutUncertain`/`HoldForQuiescence` retain `PendingAck` (no ack, no
//! refusal, no completion), wrong proven address shed, equal-timestamp
//! duplicate shed, replayed `Finished` count shed (`StaleNotifier`),
//! accepted-at-drain `FailedHonest`, stop/TDR drains exactly once, stale
//! binding generation shed (`StaleBinding`), and gate deny at every core
//! seat (zero completions, frozen counters).
//!
//! Citations: `docs/STAGE_B_FLIP_WIRING_PLAN.md` §7 and §11.2-§11.6,
//! `docs/FLIP_CHAIN_MODEL.md` (CP-1/CP-2/CP-3, G5-2 integration, UNVERIFIED
//! list), `docs/C4_PROGRAMFLIP_SEAT.md` §5 failure table and §9 pins,
//! `docs/PROOF_READINESS_SEAM.md` §3-§4, `docs/G5_7_DESIGN_RULINGS.md`
//! Ruling 1 (PRESENT_COUNT proof comparison) and Ruling 4 (binding
//! generation), and `docs/ACTIVATION_FAILURE_AUDIT.md` B5.
//!
//! Assumptions under test (modeled, NOT hardware facts; the real rule stays
//! OPEN): `PRESENT_COUNT` advances on each modeled `Finished` snapshot; the
//! notifier records are modeled `Finished` records from
//! `finished_notifier_record`; Core-then-Window publication adjacency is the
//! orchestrator ruling under test. This suite does not claim any
//! `FLIP_CHAIN_MODEL.md` UNVERIFIED item 1-9 or C4 §10 probe-required item
//! resolved, and the final `[V]` claim for the completable chain requires
//! the orchestrator's Windows gate at the integration tip (E0152).

use nv_win_core::gpu::display::evo_notifier::{NotifierClass, NOTIFIER_DWORDS};
use nv_win_core::gpu::display::evo_publish_ack::{
    ack_action, AppendReceipt, EvoPublishAck, PublishAckAction, PublishAckError, PublishEvent,
    PublishOutcome, PublishReceipt, PublishTrace, PutOrder, PutReceipt,
    DEFAULT_GET_READ_CEILING_PER_CHANNEL,
};
use nv_win_core::gpu::display::flip_chain_model::{
    CompletionKind, DrainReason, FlipChain, FlipChainBatch, FlipChainCompletion, FlipChainError,
    FlipChainOutcome, FlipChainTokenState, FlipSubmit, FlipTiming, HardwareVblank, ProgramState,
    SubmitResult, SyncMode,
};
use nv_win_core::gpu::display::flip_completion_model::finished_notifier_record;
use nv_win_core::gpu::display::isr_handoff_model::{
    binding_is_current, isr_admit, HandoffEntry, HandoffKind, HandoffRing, IsrShed, IsrVerdict,
};
use nv_win_core::gpu::display::present_model::{InterruptKind, PresentFormat};
use nv_win_core::gpu::display::scanout_presenter::{
    accept_proven_vblank, AtomicVblankLatch, PresenterConfig, PresenterError, ScanoutPresenter,
    SubmitOutcome,
};
use nv_win_core::gpu::display::vblank_notify_model::{
    ChainError, ProofSnapshot, VblankNotifyChain, VIDPN_TARGET_ID_SOURCE0,
};
use nv_win_core::gpu::gmmu_ga10x::{
    EntryWrite, MapAttr, PageSize, PdeAperture, PteAperture, WalkLeaf,
};
use nv_win_core::gpu::sim_gpu_model::SimGpuDevice;
use nv_win_core::gpu::submit_model::{FenceWidth, RingConfig};
use nv_win_core::gpu::vram_vaspace_model::{
    AllocError, AllocationHandle, PhysicalSegmentKind, ScanoutAlloc, ScanoutArch, ScanoutGeometry,
    ScanoutLayout,
};
use nv_win_core::hw_gate::{DenyReason, GateDecision};

const VRAM_BYTES: usize = 20 * 1024 * 1024;
const SYS_BYTES: usize = 64 * 1024;
const PT_WORDS: usize = 8192;
const VRAM_BASE_PA: u64 = 0x10_0000;
const VA_BASE: u64 = 0x1_0000_0000;
const PITCH: u32 = 7680;
const FRAME: u64 = (PITCH as u64) * 1080;
const NBUF: usize = 2;
const CHID: u16 = 0x1001;
const CHANNEL_GPU_VA: u64 = 0x3000_0000;
const CLASS: NotifierClass = NotifierClass::C67dCore;

fn timing_1080p60() -> FlipTiming {
    FlipTiming {
        active_width: 1920,
        active_height: 1080,
        htotal: 2200,
        vtotal: 1125,
        vactive: 1080,
        pixel_clock_khz: 148_500,
    }
}

fn buf_va(i: usize) -> u64 {
    VA_BASE + FRAME * i as u64
}

fn buf_pa(i: usize) -> u64 {
    VRAM_BASE_PA + FRAME * i as u64
}

fn ring_cfg() -> RingConfig {
    RingConfig {
        chid: CHID,
        runlist_id: 0,
        node_ordinal: 0,
        engine_ordinal: 0,
        ring_entries: 16,
        gpfifo_gpu_va: CHANNEL_GPU_VA,
        pb_arena_gpu_va: 0x3100_0000,
        pb_arena_dwords: 1024,
        sem_gpu_va: 0x3200_0000,
        fence_width: FenceWidth::Bits64,
        host_subchannel: 0,
    }
}

fn new_proof_chain() -> VblankNotifyChain {
    let mut proof = VblankNotifyChain::new(VIDPN_TARGET_ID_SOURCE0, 2200, 1125, 1080);
    proof.arm_head(0).unwrap();
    proof.set_head_running(0, true).unwrap();
    proof.control_interrupt(InterruptKind::CrtcVsync, true);
    proof
}

fn map_sim_surface(sim: &mut SimGpuDevice<'_>, va: u64, pa: u64, size: u64) {
    let mut attr = MapAttr::default_vram(PageSize::K4);
    attr.aperture = PteAperture::Video;
    let mut off = 0u64;
    while off < size {
        let step = (size - off).min(32 * 4096);
        let mut chunk = [EntryWrite {
            offset: 0,
            value: 0,
        }; 64];
        sim.map_va(va + off, pa + off, step, attr, &mut chunk)
            .unwrap();
        off += step;
    }
}

fn batch_outcomes(batch: &FlipChainBatch) -> Vec<FlipChainOutcome> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < batch.len {
        if let Some(outcome) = batch.get(i) {
            out.push(outcome);
        }
        i += 1;
    }
    out
}

fn batch_completions(batch: &FlipChainBatch) -> Vec<FlipChainCompletion> {
    batch_outcomes(batch)
        .into_iter()
        .filter_map(|outcome| match outcome {
            FlipChainOutcome::Complete(completion) => Some(completion),
            _ => None,
        })
        .collect()
}

fn trace_events(trace: &PublishTrace) -> Vec<PublishEvent> {
    trace.events[..trace.len]
        .iter()
        .map(|event| event.expect("recorded publish event"))
        .collect()
}

/// Fake publisher/executor: writes only to test-owned ring buffers, models
/// the G5-2 ordering with `EvoPublishAck`, and applies the seat's hold /
/// refusal / ack action to the real `FlipChain`. No MMIO, PUT, GET, DMA, or
/// hardware access exists here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ProgramMode {
    Happy,
    NotPublished,
    PutUncertain,
    HoldPartialAppend,
    HoldGetBudgetExhausted,
}

// Fixed fake streams written into test buffers only (even-length method
// dword pairs); the real encoder is not part of this pure-core proof.
const CORE_STREAM: [u32; 6] = [0xC67D_0001, 0xA1, 0xC67D_0002, 0xA2, 0xC67D_0003, 0xA3];
const WINDOW_STREAM: [u32; 8] = [
    0xC67E_0001,
    0xB1,
    0xC67E_0002,
    0xB2,
    0xC67E_0003,
    0xB3,
    0xC67E_0004,
    0xB4,
];

struct ProgramResult {
    outcome: PublishOutcome,
    action: PublishAckAction,
    trace: PublishTrace,
    refusal_batch: Option<FlipChainBatch>,
    core_get_reads: u16,
    window_get_reads: u16,
}

struct FakeExecutor {
    core_ring: Vec<u32>,
    window_ring: Vec<u32>,
    core_put: u32,
    window_put: u32,
    core_get: u32,
    window_get: u32,
}

impl FakeExecutor {
    fn new() -> Self {
        Self {
            core_ring: Vec::new(),
            window_ring: Vec::new(),
            core_put: 0,
            window_put: 0,
            core_get: 0,
            window_get: 0,
        }
    }

    fn append_core_all(&mut self) -> AppendReceipt {
        self.core_ring.extend_from_slice(&CORE_STREAM);
        AppendReceipt::Complete
    }

    fn append_window_all(&mut self) -> AppendReceipt {
        self.window_ring.extend_from_slice(&WINDOW_STREAM);
        AppendReceipt::Complete
    }

    fn put_core(&mut self) -> PutReceipt {
        self.core_put = self.core_ring.len() as u32;
        PutReceipt::Issued
    }

    fn put_window(&mut self) -> PutReceipt {
        self.window_put = self.window_ring.len() as u32;
        PutReceipt::Issued
    }

    fn append_and_put_pair(&mut self) -> PublishReceipt {
        let core_append = self.append_core_all();
        let window_append = self.append_window_all();
        let core_put = self.put_core();
        let window_put = self.put_window();
        PublishReceipt {
            core_append,
            window_append,
            core_put,
            window_put,
            put_order: PutOrder::CoreThenWindowAdjacent,
        }
    }

    fn append_pair_core_put_only(&mut self) -> PublishReceipt {
        let core_append = self.append_core_all();
        let window_append = self.append_window_all();
        let core_put = self.put_core();
        PublishReceipt {
            core_append,
            window_append,
            core_put,
            window_put: PutReceipt::NotAttempted,
            put_order: PutOrder::CoreOnly,
        }
    }

    fn append_partial_core(&mut self, dwords: &[u32]) -> AppendReceipt {
        self.core_ring.extend_from_slice(dwords);
        AppendReceipt::Partial(dwords.len())
    }

    fn program(
        &mut self,
        chain: &mut FlipChain,
        token: u64,
        mode: ProgramMode,
        words: &[u32; NOTIFIER_DWORDS],
        ts_ns: u64,
    ) -> ProgramResult {
        let ceiling = DEFAULT_GET_READ_CEILING_PER_CHANNEL;
        let mut seq = EvoPublishAck::new(ceiling).unwrap();
        seq.note_rearmed().unwrap();
        let mut core_get_reads = 0u16;
        let mut window_get_reads = 0u16;
        let outcome = match mode {
            ProgramMode::Happy => {
                let receipt = self.append_and_put_pair();
                assert_eq!(
                    seq.publish_pair_with_receipt(&CORE_STREAM, &WINDOW_STREAM, receipt),
                    Ok(PublishOutcome::InProgress)
                );
                let (core_reads, core_caught) =
                    poll_get(&mut self.core_get, self.core_put, ceiling);
                let (window_reads, window_caught) =
                    poll_get(&mut self.window_get, self.window_put, ceiling);
                core_get_reads = core_reads;
                window_get_reads = window_reads;
                assert_eq!(
                    seq.sample_gets(core_reads, window_reads, core_caught, window_caught),
                    Ok(PublishOutcome::InProgress)
                );
                assert_eq!(
                    seq.observe_finished_records(words, words),
                    Ok(PublishOutcome::InProgress)
                );
                assert_eq!(
                    seq.note_program_accepted(chain, token),
                    Ok(PublishOutcome::Accepted)
                );
                PublishOutcome::Accepted
            }
            ProgramMode::NotPublished => {
                let outcome = seq.publish_pair(&[], &[]).unwrap();
                assert_eq!(outcome, PublishOutcome::NotPublished);
                outcome
            }
            ProgramMode::PutUncertain => {
                let receipt = self.append_pair_core_put_only();
                let outcome = seq
                    .publish_pair_with_receipt(&CORE_STREAM, &WINDOW_STREAM, receipt)
                    .unwrap();
                assert_eq!(outcome, PublishOutcome::PutUncertain);
                outcome
            }
            ProgramMode::HoldPartialAppend => {
                let core_append = self.append_partial_core(&CORE_STREAM[..2]);
                assert_eq!(core_append, AppendReceipt::Partial(2));
                let receipt = PublishReceipt {
                    core_append,
                    window_append: AppendReceipt::NotAttempted,
                    core_put: PutReceipt::NotAttempted,
                    window_put: PutReceipt::NotAttempted,
                    put_order: PutOrder::NotAttempted,
                };
                let outcome = seq
                    .publish_pair_with_receipt(&CORE_STREAM, &WINDOW_STREAM, receipt)
                    .unwrap();
                assert_eq!(outcome, PublishOutcome::HoldForQuiescence);
                outcome
            }
            ProgramMode::HoldGetBudgetExhausted => {
                let receipt = self.append_and_put_pair();
                assert_eq!(
                    seq.publish_pair_with_receipt(&CORE_STREAM, &WINDOW_STREAM, receipt),
                    Ok(PublishOutcome::InProgress)
                );
                let outcome = seq.sample_gets(ceiling + 1, 0, false, true).unwrap();
                assert_eq!(outcome, PublishOutcome::HoldForQuiescence);
                outcome
            }
        };
        let action = ack_action(outcome);
        let refusal_batch = match action {
            PublishAckAction::ConsumeRefusal => Some(
                chain
                    .note_program_refused(token, ts_ns)
                    .expect("the seat consumes a legal program-pending refusal"),
            ),
            PublishAckAction::SampleAndAck | PublishAckAction::HoldRetainPendingAck => None,
        };
        ProgramResult {
            outcome,
            action,
            trace: seq.trace(),
            refusal_batch,
            core_get_reads,
            window_get_reads,
        }
    }
}

/// Bounded GET sampling model: reaches the published PUT in at most one
/// bounded read; zero budget without catch-up is not caught up.
fn poll_get(get: &mut u32, put: u32, budget: u16) -> (u16, bool) {
    if *get == put {
        return (0, true);
    }
    if budget == 0 {
        return (0, false);
    }
    *get = put;
    (1, true)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DeliverError {
    Proof(ChainError),
    Chain(FlipChainError),
}

/// Cross-model harness: SimGpuDevice oracle (GMMU-mapped scanout backings +
/// registered channel, DMA fence baseline), FlipChain token lifecycle,
/// VblankNotifyChain proof authority, AtomicVblankLatch ISR->DPC ring, and
/// the fake Core/Window publisher/executor.
struct CompletableHarness<'a> {
    sim: SimGpuDevice<'a>,
    chain: FlipChain,
    proof: VblankNotifyChain,
    latch: AtomicVblankLatch,
    executor: FakeExecutor,
    next_count: u8,
    clock_ns: u64,
    emitted_tokens: Vec<u64>,
    dma_completed_baseline: u64,
}

impl<'a> CompletableHarness<'a> {
    fn boot(vram: &'a mut [u8], sysmem: &'a mut [u8], pt_arena: &'a mut [u64]) -> Self {
        let mut sim = SimGpuDevice::new(
            vram,
            VRAM_BASE_PA,
            sysmem,
            0x2000_0000,
            pt_arena,
            CHANNEL_GPU_VA,
            PdeAperture::SystemCoherent,
        )
        .unwrap();
        let mut chain = FlipChain::new(0, NBUF, timing_1080p60()).unwrap();
        for i in 0..NBUF {
            map_sim_surface(&mut sim, buf_va(i), buf_pa(i), FRAME);
            assert!(matches!(
                sim.walk_va(buf_va(i)).unwrap().leaf,
                WalkLeaf::Mapped(_)
            ));
            assert!(matches!(
                sim.walk_va(buf_va(i) + FRAME - 4096).unwrap().leaf,
                WalkLeaf::Mapped(_)
            ));
            let geometry = ScanoutGeometry {
                width: 1920,
                height: 1080,
                bytes_per_pixel: 4,
                pitch_bytes: PITCH,
                layout: ScanoutLayout::Pitch,
            };
            let handle = AllocationHandle {
                id: 1 + i as u32,
                kind: PhysicalSegmentKind::VramInvisible,
                base: buf_pa(i),
                size: FRAME,
                pinned: true,
                evictable: false,
            };
            let alloc = ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, geometry).unwrap();
            let backing = ScanoutPresenter::plan_registration_backing(
                &alloc,
                buf_pa(i),
                buf_va(i),
                PresentFormat::B8G8R8A8,
            )
            .unwrap();
            assert_eq!(backing.alloc_id, handle.id as u64);
            assert_eq!(backing.gpu_va, buf_va(i));
            assert_eq!(backing.pa, buf_pa(i));
            assert_eq!(backing.size_bytes, FRAME);
            assert_eq!(backing.pitch_bytes, PITCH);
            chain.register_buffer(i, backing).unwrap();
            chain.note_buffer_resident(i, true).unwrap();
        }
        sim.register_channel(&ring_cfg()).unwrap();
        let dma = sim.engine_snapshot(CHID, 0).unwrap();
        let mut proof = new_proof_chain();
        assert_eq!(proof.note_notifier_bound(), 1);
        let mut harness = Self {
            sim,
            chain,
            proof,
            latch: AtomicVblankLatch::new(),
            executor: FakeExecutor::new(),
            next_count: 1,
            clock_ns: 1_000_000,
            emitted_tokens: Vec::new(),
            dma_completed_baseline: dma.completed_fence,
        };
        harness.sync_proof();
        harness.check_invariants();
        harness
    }

    /// Mirror the A2 head-address source and OQ-W1 pending feed from the
    /// flip chain into the proof chain (`docs/FLIP_CHAIN_MODEL.md`).
    fn sync_proof(&mut self) {
        let pending = self.chain.head_queued();
        let address = self.chain.next_latch_address();
        self.proof.set_head_latch_address(Some(address));
        self.proof.set_flip_retire_pending(pending);
    }

    fn fresh_words(&mut self) -> [u32; NOTIFIER_DWORDS] {
        let words = finished_notifier_record(self.next_count);
        self.next_count = self.next_count.wrapping_add(1);
        words
    }

    fn record_batch(&mut self, batch: &FlipChainBatch) {
        for completion in batch_completions(batch) {
            assert!(
                !self.emitted_tokens.contains(&completion.token),
                "token {} emitted twice (exactly-once violation)",
                completion.token
            );
            self.emitted_tokens.push(completion.token);
        }
        self.check_invariants();
    }

    /// Invariants asserted after every step: exactly-once
    /// (`submitted == emitted + pending`), token-order FIFO, fence
    /// monotonic in the flip-token space, DMA fence space untouched.
    fn check_invariants(&self) {
        let counters = self.chain.counters();
        assert_eq!(
            counters.submitted,
            self.emitted_tokens.len() as u64 + self.chain.pending_len() as u64,
            "submitted == emitted + pending"
        );
        let mut last = 0u64;
        for token in &self.emitted_tokens {
            assert!(*token > last, "completions strictly ordered FIFO");
            last = *token;
        }
        assert_eq!(
            self.chain.last_emitted_token(),
            last,
            "fence matches last emitted token"
        );
        assert_eq!(
            self.chain.query_current_fence(),
            self.chain.last_emitted_token()
        );
        assert!(last < self.chain.next_token_id());
        let dma = self.sim.engine_snapshot(CHID, 0).unwrap();
        assert_eq!(dma.submitted_fence, 0);
        assert_eq!(
            dma.completed_fence, self.dma_completed_baseline,
            "DMA fence space stays untouched by flip-token fences"
        );
        assert_eq!(
            self.latch.len(),
            0,
            "proof tokens are claimed and drained in the same step"
        );
    }

    fn try_submit(&mut self, req: FlipSubmit) -> Result<SubmitResult, FlipChainError> {
        let result = self.chain.submit_with_head(req);
        if result.is_ok() {
            self.sync_proof();
        }
        self.check_invariants();
        result
    }

    fn submit(&mut self, buffer: usize) -> SubmitResult {
        self.try_submit(FlipSubmit {
            buffer,
            address: buf_va(buffer),
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
            sync: SyncMode::VsyncLocked,
        })
        .unwrap()
    }

    fn try_submit_present(&mut self, buffer: usize) -> Result<SubmitResult, FlipChainError> {
        self.try_submit(FlipSubmit {
            buffer,
            address: buf_va(buffer),
            segment: 1,
            pitch_bytes: PITCH,
            format: PresentFormat::B8G8R8A8,
            sync: SyncMode::VsyncLocked,
        })
    }

    fn program(&mut self, token: u64, mode: ProgramMode) -> ProgramResult {
        let words = self.fresh_words();
        let result = self
            .executor
            .program(&mut self.chain, token, mode, &words, self.clock_ns);
        if let Some(batch) = result.refusal_batch {
            self.record_batch(&batch);
        }
        self.sync_proof();
        self.check_invariants();
        result
    }

    fn deliver_with_words(
        &mut self,
        address: u64,
        words: &[u32; NOTIFIER_DWORDS],
        ts_ns: u64,
    ) -> Result<FlipChainBatch, DeliverError> {
        self.sync_proof();
        let token =
            match accept_proven_vblank(&mut self.proof, 0, address, CLASS, words, ts_ns, true) {
                Ok(token) => token,
                Err(err) => {
                    self.check_invariants();
                    return Err(DeliverError::Proof(err));
                }
            };
        assert!(self.latch.claim(&token), "proof token claims latch slot");
        let latched = self.latch.drain_one().expect("claimed latch drains");
        let event = HardwareVblank {
            ts_ns: latched.ts_ns,
            vsync_boundary: latched.vsync_boundary,
            proven_address: latched.proven_address,
        };
        let result = self.chain.on_hardware_vblank(event);
        self.proof.note_dpc_drained();
        match result {
            Ok(batch) => {
                self.record_batch(&batch);
                self.sync_proof();
                self.check_invariants();
                Ok(batch)
            }
            Err(err) => {
                self.check_invariants();
                Err(DeliverError::Chain(err))
            }
        }
    }

    fn deliver_fresh(&mut self, address: u64, ts_ns: u64) -> Result<FlipChainBatch, DeliverError> {
        let words = self.fresh_words();
        self.deliver_with_words(address, &words, ts_ns)
    }

    fn drain(&mut self, ts_ns: u64, reason: DrainReason) -> Result<FlipChainBatch, FlipChainError> {
        let result = self.chain.drain(ts_ns, reason);
        match result {
            Ok(batch) => {
                self.record_batch(&batch);
                self.sync_proof();
                self.check_invariants();
                Ok(batch)
            }
            Err(err) => {
                self.check_invariants();
                Err(err)
            }
        }
    }

    fn restart_after_tdr(&mut self) {
        self.chain.restart_after_tdr().unwrap();
        self.sync_proof();
        self.check_invariants();
    }
}

fn with_scenario<F: for<'a> FnOnce(&mut CompletableHarness<'a>)>(body: F) {
    let mut vram = vec![0u8; VRAM_BYTES];
    let mut sysmem = vec![0u8; SYS_BYTES];
    let mut pt_arena = vec![0u64; PT_WORDS];
    let mut harness = CompletableHarness::boot(&mut vram, &mut sysmem, &mut pt_arena);
    body(&mut harness);
}

fn assert_full_publish_trace(trace: &PublishTrace) {
    let events = trace_events(trace);
    assert_eq!(
        events,
        vec![
            PublishEvent::Rearm,
            PublishEvent::AppendCore,
            PublishEvent::AppendWindow,
            PublishEvent::PutCore,
            PublishEvent::PutWindow,
            PublishEvent::SampleCoreGets,
            PublishEvent::SampleWindowGets,
            PublishEvent::CoreFinished,
            PublishEvent::WindowFinished,
            PublishEvent::Ack,
        ]
    );
    let core_put = events
        .iter()
        .position(|event| *event == PublishEvent::PutCore)
        .unwrap();
    let window_put = events
        .iter()
        .position(|event| *event == PublishEvent::PutWindow)
        .unwrap();
    assert_eq!(window_put, core_put + 1, "PUTs adjacent, no GET between");
}

fn assert_programmed_accepted(harness: &CompletableHarness<'_>, result: &ProgramResult) {
    assert_eq!(result.outcome, PublishOutcome::Accepted);
    assert_eq!(result.action, PublishAckAction::SampleAndAck);
    assert!(result.refusal_batch.is_none());
    assert_full_publish_trace(&result.trace);
    let ceiling = DEFAULT_GET_READ_CEILING_PER_CHANNEL;
    assert!(result.core_get_reads <= ceiling);
    assert!(result.window_get_reads <= ceiling);
    assert_eq!(
        harness.executor.core_get, harness.executor.core_put,
        "bounded GET sampling reached Core PUT"
    );
    assert_eq!(
        harness.executor.window_get, harness.executor.window_put,
        "bounded GET sampling reached Window PUT"
    );
}

// ---------------------------------------------------------------------------
// Main deterministic end-to-end scenario
// ---------------------------------------------------------------------------

#[test]
fn offline_completable_flip_chain_with_fake_executor_and_sim_oracle() {
    with_scenario(|h| {
        // Registration is already proved in boot: two SIM-mapped backings
        // planned by `plan_registration_backing` and registered/resident.
        assert_eq!(h.chain.num_buffers(), NBUF);
        assert_eq!(h.chain.pending_len(), 0);
        assert_eq!(h.chain.last_emitted_token(), 0);

        // CP-1: submit t1 on an empty queue => became_head.
        let t1 = h.submit(0);
        assert_eq!((t1.token, t1.became_head), (1, true));
        assert_eq!(
            h.chain.program_state(t1.token),
            Some(ProgramState::Unprogrammed)
        );
        assert_eq!(h.chain.pending_len(), 1);

        // Program-ahead t1: rearm, append Core/Window, adjacent PUTs,
        // bounded GET sampling, both FINISHED, then CP-3 ack.
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        assert_eq!(
            h.chain.program_state(t1.token),
            Some(ProgramState::Accepted)
        );
        assert_eq!(
            h.executor.core_ring.len(),
            CORE_STREAM.len(),
            "Core stream appended"
        );
        assert_eq!(
            h.executor.window_ring.len(),
            WINDOW_STREAM.len(),
            "Window stream appended"
        );
        assert_eq!(h.chain.last_emitted_token(), 0);

        // CP-1: second submit is non-head; the seat must not program it yet.
        let t2 = h.submit(1);
        assert_eq!((t2.token, t2.became_head), (2, false));
        assert_eq!(
            h.chain.program_state(t2.token),
            Some(ProgramState::Unprogrammed)
        );

        // Hardware vblank #1 with a modeled fresh Finished snapshot.
        let batch1 = h.deliver_fresh(buf_va(0), 1_000).unwrap();
        let outcomes1 = batch_outcomes(&batch1);
        assert_eq!(outcomes1.len(), 3, "notify + complete + next-head program");
        assert_eq!(outcomes1[0], FlipChainOutcome::NotifyVsync { ts_ns: 1_000 });
        assert_eq!(
            outcomes1[1],
            FlipChainOutcome::Complete(FlipChainCompletion {
                token: t1.token,
                buffer: 0,
                kind: CompletionKind::Flipped,
                ts_ns: 1_000,
                address: buf_va(0),
            })
        );
        assert_eq!(
            outcomes1[2],
            FlipChainOutcome::ProgramFlip {
                token: t2.token,
                buffer: 1,
                address: buf_va(1),
                segment: 1,
                pitch_bytes: PITCH,
                format: PresentFormat::B8G8R8A8,
            },
            "CP-2 programs the next head, never the completing token"
        );
        assert_eq!(h.chain.last_emitted_token(), t1.token);
        assert_eq!(
            h.chain.program_state(t2.token),
            Some(ProgramState::PendingAck)
        );
        assert_eq!(
            h.chain.token_state(t2.token),
            Some(FlipChainTokenState::Queued)
        );
        assert_eq!(h.chain.counters().flipped, 1);

        // Next-head program-ahead t2.
        let r2 = h.program(t2.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r2);
        assert_eq!(
            h.chain.program_state(t2.token),
            Some(ProgramState::Accepted)
        );
        assert_eq!(h.chain.last_emitted_token(), t1.token);
        assert_eq!(h.chain.pending_len(), 1);

        // Hardware vblank #2 completes t2 in order.
        let batch2 = h.deliver_fresh(buf_va(1), 2_000).unwrap();
        let outcomes2 = batch_outcomes(&batch2);
        assert_eq!(outcomes2.len(), 2, "notify + Complete(t2), no next head");
        assert_eq!(outcomes2[0], FlipChainOutcome::NotifyVsync { ts_ns: 2_000 });
        assert_eq!(
            outcomes2[1],
            FlipChainOutcome::Complete(FlipChainCompletion {
                token: t2.token,
                buffer: 1,
                kind: CompletionKind::Flipped,
                ts_ns: 2_000,
                address: buf_va(1),
            })
        );
        assert_eq!(h.chain.last_emitted_token(), t2.token);
        assert_eq!(h.chain.pending_len(), 0);
        assert_eq!(h.chain.counters().flipped, 2);

        // Idle retrace notifies only: completion remains exactly-once.
        let idle = h.deliver_fresh(buf_va(1), 3_000).unwrap();
        let idle_outcomes = batch_outcomes(&idle);
        assert_eq!(idle_outcomes.len(), 1);
        assert_eq!(
            idle_outcomes[0],
            FlipChainOutcome::NotifyVsync { ts_ns: 3_000 }
        );
        assert_eq!(h.chain.last_emitted_token(), t2.token);
        assert_eq!(h.chain.counters().flipped, 2);
    });
}

#[test]
fn registration_planner_enforces_format_alignment_and_range() {
    let geometry = ScanoutGeometry {
        width: 1920,
        height: 1080,
        bytes_per_pixel: 4,
        pitch_bytes: PITCH,
        layout: ScanoutLayout::Pitch,
    };
    let handle = AllocationHandle {
        id: 1,
        kind: PhysicalSegmentKind::VramInvisible,
        base: buf_pa(0),
        size: FRAME,
        pinned: true,
        evictable: false,
    };
    let alloc = ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, geometry).unwrap();

    assert_eq!(
        ScanoutPresenter::plan_registration_backing(
            &alloc,
            buf_pa(0),
            buf_va(0),
            PresentFormat::X8R8G8B8,
        )
        .unwrap_err(),
        PresenterError::Chain(FlipChainError::UnsupportedFormat)
    );
    assert_eq!(
        ScanoutPresenter::plan_registration_backing(
            &alloc,
            buf_pa(0),
            buf_va(0) + 512,
            PresentFormat::B8G8R8A8,
        )
        .unwrap_err(),
        PresenterError::Alloc(AllocError::InvalidAlignment)
    );
    assert_eq!(
        ScanoutPresenter::plan_registration_backing(&alloc, buf_pa(0), 0, PresentFormat::B8G8R8A8,)
            .unwrap_err(),
        PresenterError::Chain(FlipChainError::NullAddress)
    );
    assert_eq!(
        ScanoutPresenter::plan_registration_backing(
            &alloc,
            buf_pa(0) + 1024,
            buf_va(0),
            PresentFormat::B8G8R8A8,
        )
        .unwrap_err(),
        PresenterError::Alloc(AllocError::OutOfRange)
    );
    assert!(ScanoutPresenter::plan_registration_backing(
        &alloc,
        buf_pa(0),
        buf_va(0),
        PresentFormat::B8G8R8A8,
    )
    .is_ok());
}

#[test]
fn non_head_program_ahead_is_refused_and_leaves_head_pending() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let t2 = h.submit(1);
        assert!(t1.became_head);
        assert!(!t2.became_head);
        assert_eq!(
            h.chain.note_program_accepted(t2.token),
            Err(FlipChainError::WrongState),
            "a non-head token cannot be acked ahead of the head"
        );
        assert_eq!(
            h.chain.program_state(t2.token),
            Some(ProgramState::Unprogrammed)
        );
        assert_eq!(
            h.chain.program_state(t1.token),
            Some(ProgramState::Unprogrammed)
        );
        h.check_invariants();

        // The head itself still acks normally; the non-head stays pending.
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        assert_eq!(
            h.chain.program_state(t1.token),
            Some(ProgramState::Accepted)
        );
        assert_eq!(
            h.chain.program_state(t2.token),
            Some(ProgramState::Unprogrammed)
        );
    });
}

// ---------------------------------------------------------------------------
// Publisher refusal / uncertainty retention
// ---------------------------------------------------------------------------

#[test]
fn program_refusal_at_submit_ahead_retires_cancelled_never_flipped() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        assert!(t1.became_head);
        let result = h.program(t1.token, ProgramMode::NotPublished);
        assert_eq!(result.outcome, PublishOutcome::NotPublished);
        assert_eq!(result.action, PublishAckAction::ConsumeRefusal);
        let batch = result.refusal_batch.expect("refusal batch consumed");
        let outcomes = batch_outcomes(&batch);
        assert_eq!(outcomes.len(), 1, "no NotifyVsync on a refusal batch");
        assert_eq!(
            outcomes[0],
            FlipChainOutcome::Complete(FlipChainCompletion {
                token: t1.token,
                buffer: 0,
                kind: CompletionKind::Cancelled,
                ts_ns: h.clock_ns,
                address: buf_va(0),
            })
        );
        assert!(
            batch_completions(&batch)
                .iter()
                .all(|completion| completion.kind != CompletionKind::Flipped),
            "a refused program never retires Flipped"
        );
        assert_eq!(h.chain.program_state(t1.token), None);
        assert_eq!(h.chain.token_state(t1.token), None);
        assert_eq!(h.chain.pending_len(), 0);
        assert_eq!(h.chain.last_emitted_token(), t1.token);
        let counters = h.chain.counters();
        assert_eq!(counters.submitted, 1);
        assert_eq!(counters.cancelled, 1);
        assert_eq!(counters.program_refused, 1);
        assert_eq!(counters.flipped, 0);
        assert_eq!(b5_program_refusal_status(), B5Status::InsufficientResources);
    });
}

#[test]
fn refusal_with_queued_next_head_emits_cancelled_then_program_flip_without_notify() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let t2 = h.submit(1);
        assert!(t1.became_head);
        assert!(!t2.became_head);
        let result = h.program(t1.token, ProgramMode::NotPublished);
        let batch = result.refusal_batch.expect("refusal batch consumed");
        let outcomes = batch_outcomes(&batch);
        assert_eq!(outcomes.len(), 2);
        assert_eq!(
            outcomes[0],
            FlipChainOutcome::Complete(FlipChainCompletion {
                token: t1.token,
                buffer: 0,
                kind: CompletionKind::Cancelled,
                ts_ns: h.clock_ns,
                address: buf_va(0),
            })
        );
        assert_eq!(
            outcomes[1],
            FlipChainOutcome::ProgramFlip {
                token: t2.token,
                buffer: 1,
                address: buf_va(1),
                segment: 1,
                pitch_bytes: PITCH,
                format: PresentFormat::B8G8R8A8,
            }
        );
        assert!(
            outcomes
                .iter()
                .all(|outcome| !matches!(outcome, FlipChainOutcome::NotifyVsync { .. })),
            "refusal emits no synthetic NotifyVsync"
        );
        assert_eq!(
            h.chain.program_state(t2.token),
            Some(ProgramState::PendingAck)
        );
        assert_eq!(h.chain.last_emitted_token(), t1.token);

        // Next head still completes after its own accepted program.
        let r2 = h.program(t2.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r2);
        let done = h.deliver_fresh(buf_va(1), 2_000).unwrap();
        let completions = batch_completions(&done);
        assert_eq!(completions.len(), 1);
        assert_eq!(
            (completions[0].token, completions[0].kind),
            (t2.token, CompletionKind::Flipped)
        );
    });
}

#[test]
fn uncertain_receipts_retain_pending_ack_without_ack_refusal_or_completion() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        let t2 = h.submit(1);
        let batch = h.deliver_fresh(buf_va(0), 1_000).unwrap();
        assert_eq!(
            h.chain.program_state(t2.token),
            Some(ProgramState::PendingAck)
        );
        assert_eq!(batch_completions(&batch).len(), 1);

        for (mode, expected) in [
            (ProgramMode::PutUncertain, PublishOutcome::PutUncertain),
            (
                ProgramMode::HoldPartialAppend,
                PublishOutcome::HoldForQuiescence,
            ),
            (
                ProgramMode::HoldGetBudgetExhausted,
                PublishOutcome::HoldForQuiescence,
            ),
        ] {
            let result = h.program(t2.token, mode);
            assert_eq!(result.outcome, expected);
            assert_eq!(result.action, PublishAckAction::HoldRetainPendingAck);
            assert!(
                result.refusal_batch.is_none(),
                "uncertain receipt is not converted into a refusal"
            );
            assert_eq!(
                h.chain.program_state(t2.token),
                Some(ProgramState::PendingAck),
                "no ack and no refusal on {mode:?}"
            );
            assert_eq!(
                h.chain.token_state(t2.token),
                Some(FlipChainTokenState::Queued)
            );
            assert_eq!(h.chain.last_emitted_token(), t1.token);
            let counters = h.chain.counters();
            assert_eq!(counters.flipped, 1);
            assert_eq!(counters.cancelled, 0);
            assert_eq!(counters.program_refused, 0);
            assert_eq!(h.chain.pending_len(), 1);
            h.check_invariants();
        }

        // A later clean pass classifies and completes the retained head.
        let retry = h.program(t2.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &retry);
        let done = h.deliver_fresh(buf_va(1), 2_000).unwrap();
        let completions = batch_completions(&done);
        assert_eq!(completions.len(), 1);
        assert_eq!(
            (completions[0].token, completions[0].kind),
            (t2.token, CompletionKind::Flipped)
        );
        assert_eq!(h.chain.last_emitted_token(), t2.token);
    });
}

// ---------------------------------------------------------------------------
// Proof gates: wrong address, equal timestamp, replayed count, stale binding
// ---------------------------------------------------------------------------

#[test]
fn wrong_proven_address_sheds_without_state_change_and_record_retries() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        let record = h.fresh_words();
        assert_eq!(
            h.deliver_with_words(buf_va(1), &record, 1_000).unwrap_err(),
            DeliverError::Proof(ChainError::AddressMismatch)
        );
        assert_eq!(h.latch.len(), 0);
        assert_eq!(h.chain.last_emitted_token(), 0);
        assert_eq!(h.chain.counters().flipped, 0);
        assert_eq!(h.chain.counters().hw_events, 0);
        assert_eq!(h.chain.pending_len(), 1);
        assert_eq!(
            h.chain.token_state(t1.token),
            Some(FlipChainTokenState::Queued)
        );
        assert_eq!(
            h.chain.program_state(t1.token),
            Some(ProgramState::Accepted)
        );
        h.check_invariants();

        // R2: the shed record was observed, not accepted, so retrying the
        // same fresh record at the correct head address succeeds.
        let batch = h.deliver_with_words(buf_va(0), &record, 1_000).unwrap();
        let completions = batch_completions(&batch);
        assert_eq!(completions.len(), 1);
        assert_eq!(
            (completions[0].token, completions[0].kind),
            (t1.token, CompletionKind::Flipped)
        );
        assert_eq!(h.chain.last_emitted_token(), t1.token);
    });
}

#[test]
fn equal_timestamp_duplicate_sheds_and_strictly_newer_completes() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let t2 = h.submit(1);
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        let batch1 = h.deliver_fresh(buf_va(0), 1_000).unwrap();
        assert_eq!(batch_completions(&batch1).len(), 1);
        let r2 = h.program(t2.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r2);

        let duplicate = h.deliver_fresh(buf_va(1), 1_000).unwrap();
        assert_eq!(duplicate.len, 0, "equal-timestamp duplicate sheds empty");
        assert_eq!(h.chain.counters().duplicate_events, 1);
        assert_eq!(h.chain.counters().flipped, 1);
        assert_eq!(h.chain.last_emitted_token(), t1.token);
        assert_eq!(
            h.chain.token_state(t2.token),
            Some(FlipChainTokenState::Queued)
        );
        h.check_invariants();

        let newer = h.deliver_fresh(buf_va(1), 2_000).unwrap();
        let completions = batch_completions(&newer);
        assert_eq!(completions.len(), 1);
        assert_eq!(
            (completions[0].token, completions[0].kind),
            (t2.token, CompletionKind::Flipped)
        );
        assert_eq!(h.chain.last_emitted_token(), t2.token);
        assert_eq!(h.chain.counters().duplicate_events, 1);
    });
}

#[test]
fn replayed_finished_record_sheds_stale_notifier_until_fresh_count() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let t2 = h.submit(1);
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        let record = h.fresh_words();
        let batch1 = h.deliver_with_words(buf_va(0), &record, 1_000).unwrap();
        assert_eq!(batch_completions(&batch1)[0].token, t1.token);
        let r2 = h.program(t2.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r2);

        // Ruling 1: replayed PRESENT_COUNT for the next pending flip sheds
        // StaleNotifier before the token can complete.
        assert_eq!(
            h.deliver_with_words(buf_va(1), &record, 2_000).unwrap_err(),
            DeliverError::Proof(ChainError::StaleNotifier)
        );
        assert_eq!(h.latch.len(), 0);
        assert_eq!(h.chain.last_emitted_token(), t1.token);
        assert_eq!(h.chain.counters().flipped, 1);
        assert_eq!(h.chain.pending_len(), 1);
        assert_eq!(
            h.chain.token_state(t2.token),
            Some(FlipChainTokenState::Queued)
        );
        assert_eq!(
            h.chain.program_state(t2.token),
            Some(ProgramState::Accepted)
        );
        h.check_invariants();

        let fresh = h.deliver_fresh(buf_va(1), 3_000).unwrap();
        let completions = batch_completions(&fresh);
        assert_eq!(completions.len(), 1);
        assert_eq!(
            (completions[0].token, completions[0].kind),
            (t2.token, CompletionKind::Flipped)
        );
        assert_eq!(h.chain.last_emitted_token(), t2.token);
    });
}

#[test]
fn stale_binding_generation_sheds_isr_entry_without_completing_flip() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        let gen_before = h.proof.current_binding_generation();
        assert_eq!(gen_before, 1);
        let words = h.fresh_words();
        let snapshot = h.proof.proof_snapshot(CLASS, &words);
        assert_eq!(
            isr_admit(&snapshot, 0, 1_000, None, 0),
            IsrVerdict::Admit {
                notify: true,
                ts_ns: 1_000,
                address: buf_va(0),
            }
        );
        let ring = HandoffRing::new();
        ring.try_push_with_binding(
            HandoffEntry {
                head: 0,
                kind: HandoffKind::NotifiedInIsr,
                ts_ns: 1_000,
                address: buf_va(0),
            },
            gen_before,
        )
        .unwrap();

        // Same-PA rebind issues a fresh generation; the in-flight entry
        // captured under the old binding must shed without feeding the flip.
        let gen_after = h.proof.note_notifier_bound();
        assert_eq!(gen_after, gen_before + 1);
        let (entry, entry_generation) = ring.pop_with_binding().unwrap();
        assert_eq!(entry.head, 0);
        assert_eq!(entry_generation, gen_before);
        assert!(!binding_is_current(
            entry_generation,
            h.proof.current_binding_generation()
        ));
        assert_eq!(h.chain.last_emitted_token(), 0);
        assert_eq!(h.chain.counters().flipped, 0);
        assert_eq!(h.chain.pending_len(), 1);
        assert_eq!(
            h.chain.token_state(t1.token),
            Some(FlipChainTokenState::Queued)
        );
        h.check_invariants();

        // Unbound snapshot (generation 0) sheds StaleBinding at the ISR.
        h.proof.note_notifier_unbound();
        assert_eq!(h.proof.current_binding_generation(), 0);
        let unbound_words = h.fresh_words();
        let unbound_snapshot = h.proof.proof_snapshot(CLASS, &unbound_words);
        assert_eq!(
            isr_admit(&unbound_snapshot, 0, 1_000, None, 0),
            IsrVerdict::Shed(IsrShed::StaleBinding)
        );

        // Stale notifier freshness at the ISR layer.
        let stale_snapshot = ProofSnapshot {
            armed_head: Some(0),
            head_running: true,
            vsync_enabled: true,
            expected_address: buf_va(0),
            notifier_finished: true,
            notifier_count_fresh: false,
            flip_retire_pending: true,
            binding_generation: gen_after,
        };
        assert_eq!(
            isr_admit(&stale_snapshot, 0, 1_000, None, 0),
            IsrVerdict::Shed(IsrShed::StaleNotifier)
        );

        // Fresh bind recovers: the still-queued accepted token completes.
        assert_eq!(h.proof.note_notifier_bound(), gen_after + 1);
        let recovery = h.deliver_fresh(buf_va(0), 1_000).unwrap();
        let completions = batch_completions(&recovery);
        assert_eq!(completions.len(), 1);
        assert_eq!(
            (completions[0].token, completions[0].kind),
            (t1.token, CompletionKind::Flipped)
        );
        assert_eq!(h.chain.last_emitted_token(), t1.token);
    });
}

// ---------------------------------------------------------------------------
// Drains (accepted-at-drain FailedHonest; stop/TDR exactly-once)
// ---------------------------------------------------------------------------

#[test]
fn accepted_at_drain_retires_failed_honest_never_flipped_and_tdr_restarts() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        let t2 = h.submit(1);
        assert_eq!(
            h.chain.program_state(t2.token),
            Some(ProgramState::Unprogrammed)
        );

        let batch = h.drain(500, DrainReason::TdrReset).unwrap();
        let outcomes = batch_outcomes(&batch);
        assert_eq!(outcomes.len(), 2);
        assert_eq!(
            outcomes[0],
            FlipChainOutcome::Complete(FlipChainCompletion {
                token: t1.token,
                buffer: 0,
                kind: CompletionKind::FailedHonest,
                ts_ns: 500,
                address: buf_va(0),
            })
        );
        assert_eq!(
            outcomes[1],
            FlipChainOutcome::Complete(FlipChainCompletion {
                token: t2.token,
                buffer: 1,
                kind: CompletionKind::Cancelled,
                ts_ns: 500,
                address: buf_va(1),
            })
        );
        assert!(
            outcomes.iter().all(|outcome| !matches!(
                outcome,
                FlipChainOutcome::NotifyVsync { .. } | FlipChainOutcome::ProgramFlip { .. }
            )),
            "drains emit no notify and no program"
        );
        let counters = h.chain.counters();
        assert_eq!(counters.flipped, 0);
        assert_eq!(counters.failed_honest, 1);
        assert_eq!(counters.cancelled, 1);
        assert_eq!(h.chain.pending_len(), 0);
        assert_eq!(h.chain.last_emitted_token(), t2.token);

        // TDR drain is idempotent on an empty queue.
        let again = h.drain(600, DrainReason::TdrReset).unwrap();
        assert_eq!(again.len, 0);
        assert_eq!(h.chain.counters(), counters);
        assert_eq!(h.chain.last_emitted_token(), t2.token);

        // Restart keeps token ids/fence monotonic and completes a new flip.
        h.restart_after_tdr();
        let t3 = h.submit(0);
        assert_eq!(t3.token, t2.token + 1);
        assert!(t3.became_head);
        let r3 = h.program(t3.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r3);
        let done = h.deliver_fresh(buf_va(0), 2_000).unwrap();
        let completions = batch_completions(&done);
        assert_eq!(completions.len(), 1);
        assert_eq!(
            (completions[0].token, completions[0].kind),
            (t3.token, CompletionKind::Flipped)
        );
        assert_eq!(h.chain.last_emitted_token(), t3.token);
    });
}

#[test]
fn stop_drain_settles_exactly_once_and_is_terminal() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let r1 = h.program(t1.token, ProgramMode::Happy);
        assert_programmed_accepted(h, &r1);
        let t2 = h.submit(1);
        let batch = h.drain(500, DrainReason::Stop).unwrap();
        let completions = batch_completions(&batch);
        assert_eq!(completions.len(), 2);
        assert_eq!(
            (completions[0].token, completions[0].kind),
            (t1.token, CompletionKind::FailedHonest)
        );
        assert_eq!(
            (completions[1].token, completions[1].kind),
            (t2.token, CompletionKind::Cancelled)
        );
        assert_eq!(h.chain.counters().flipped, 0);
        assert_eq!(h.chain.last_emitted_token(), t2.token);
        let counters = h.chain.counters();

        assert_eq!(
            h.drain(600, DrainReason::Stop).unwrap_err(),
            FlipChainError::WrongState,
            "stop is terminal; no second settlement"
        );
        assert_eq!(h.chain.counters(), counters);
        assert_eq!(h.chain.last_emitted_token(), t2.token);
        assert_eq!(
            h.try_submit_present(0).unwrap_err(),
            FlipChainError::Stopped
        );
        assert_eq!(
            h.chain.restart_after_tdr().unwrap_err(),
            FlipChainError::WrongState
        );
        h.check_invariants();
    });
}

// ---------------------------------------------------------------------------
// Deny-by-default gate invariant (FLIP-6 preserves it)
// ---------------------------------------------------------------------------

fn standalone_proof_token(
    address: u64,
    ts_ns: u64,
    count: u8,
    proof: &mut VblankNotifyChain,
) -> nv_win_core::gpu::display::scanout_presenter::ProvenVblankToken {
    let _ = proof.note_notifier_bound();
    proof.set_head_latch_address(Some(address));
    proof.set_flip_retire_pending(false);
    accept_proven_vblank(
        proof,
        0,
        address,
        CLASS,
        &finished_notifier_record(count),
        ts_ns,
        true,
    )
    .expect("standalone proof mints a token for its configured address")
}

fn gate_denied_facade() -> ScanoutPresenter {
    let cfg = PresenterConfig {
        opt_in_present: false,
        prev_boot_abrupt: false,
        ack_crash: false,
        ctx_dma: 0x1234,
        ctxdma_base: 0,
    };
    let mut facade =
        ScanoutPresenter::new(0, 0, VIDPN_TARGET_ID_SOURCE0, NBUF, timing_1080p60(), cfg).unwrap();
    let geometry = ScanoutGeometry {
        width: 1920,
        height: 1080,
        bytes_per_pixel: 4,
        pitch_bytes: PITCH,
        layout: ScanoutLayout::Pitch,
    };
    for i in 0..NBUF {
        let handle = AllocationHandle {
            id: 1 + i as u32,
            kind: PhysicalSegmentKind::VramInvisible,
            base: buf_pa(i),
            size: FRAME,
            pinned: true,
            evictable: false,
        };
        let alloc = ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, geometry).unwrap();
        let backing = ScanoutPresenter::plan_registration_backing(
            &alloc,
            buf_pa(i),
            buf_va(i),
            PresentFormat::B8G8R8A8,
        )
        .unwrap();
        facade.register_buffer(i, backing).unwrap();
        facade.note_buffer_resident(i, true).unwrap();
    }
    facade
}

#[test]
fn gate_deny_at_every_core_seat_gives_zero_completions_with_frozen_counters() {
    let mut facade = gate_denied_facade();
    let result = facade.consult_gate();
    assert_eq!(result.decision, GateDecision::Deny(DenyReason::NoOptIn));
    assert!(!facade.gate_allowed());
    assert_eq!(
        facade.submit_present(buf_va(0), PITCH, PresentFormat::B8G8R8A8),
        SubmitOutcome::Denied(GateDecision::Deny(DenyReason::NoOptIn))
    );
    assert_eq!(facade.chain().pending_len(), 0);
    assert_eq!(facade.chain().counters().submitted, 0);

    // A proof-minted hardware token drains through the closed gate as an
    // empty batch: zero completions, frozen counters, frozen fence.
    let mut proof = new_proof_chain();
    let latch = AtomicVblankLatch::new();
    let token0 = standalone_proof_token(buf_va(0), 1_000, 1, &mut proof);
    assert!(latch.claim(&token0));
    let drained = facade.drain_latch(&latch).unwrap().expect("latched");
    assert_eq!(drained.len, 0);
    let token1 = standalone_proof_token(buf_va(0), 2_000, 2, &mut proof);
    let direct = facade.on_vblank(&token1).unwrap();
    assert_eq!(direct.len, 0);

    assert_eq!(facade.chain().pending_len(), 0);
    assert_eq!(facade.chain().last_emitted_token(), 0);
    assert_eq!(facade.chain().counters().submitted, 0);
    assert_eq!(facade.chain().counters().flipped, 0);
    assert_eq!(facade.chain().counters().hw_events, 0);
    assert_eq!(facade.chain().counters().invalid_events, 0);
    assert_eq!(facade.chain().counters().duplicate_events, 0);
    assert_eq!(facade.chain().counters().cancelled, 0);
    assert_eq!(facade.chain().counters().failed_honest, 0);
    assert_eq!(
        facade.note_program_accepted(1).unwrap_err(),
        PresenterError::Chain(FlipChainError::WrongState)
    );
    assert_eq!(
        facade.note_program_refused(1, 1_000).unwrap_err(),
        PresenterError::Chain(FlipChainError::WrongState)
    );
    assert_eq!(
        facade.submit_present(buf_va(1), PITCH, PresentFormat::B8G8R8A8),
        SubmitOutcome::Denied(GateDecision::Deny(DenyReason::NoOptIn))
    );

    // Drains settle nothing and leave every counter frozen at zero.
    let stop = facade.drain_for_stop(2_000).unwrap();
    assert_eq!(stop.len, 0);
    assert_eq!(facade.chain().last_emitted_token(), 0);
    assert_eq!(facade.chain().counters().submitted, 0);
    assert_eq!(facade.chain().counters().flipped, 0);
    assert_eq!(facade.chain().counters().failed_honest, 0);
    assert_eq!(facade.chain().counters().cancelled, 0);
    assert_eq!(
        facade.submit_present(buf_va(0), PITCH, PresentFormat::B8G8R8A8),
        SubmitOutcome::Denied(GateDecision::Deny(DenyReason::NoOptIn))
    );
}

// ---------------------------------------------------------------------------
// Publisher ordering (ack-before-push refusal) and B5 mapping
// ---------------------------------------------------------------------------

#[test]
fn publisher_ack_is_refused_before_push_get_and_finished_records() {
    with_scenario(|h| {
        let t1 = h.submit(0);
        let mut seq = EvoPublishAck::new(DEFAULT_GET_READ_CEILING_PER_CHANNEL).unwrap();
        seq.note_rearmed().unwrap();
        assert_eq!(
            seq.note_program_accepted(&mut h.chain, t1.token),
            Err(PublishAckError::WrongPhase),
            "ack before any push is refused"
        );
        assert_eq!(
            h.chain.program_state(t1.token),
            Some(ProgramState::Unprogrammed)
        );
        seq.publish_pair(&CORE_STREAM, &WINDOW_STREAM).unwrap();
        assert_eq!(
            seq.note_program_accepted(&mut h.chain, t1.token),
            Err(PublishAckError::WrongPhase),
            "ack before bounded GET sampling is refused"
        );
        seq.sample_gets(1, 1, true, true).unwrap();
        assert_eq!(
            seq.note_program_accepted(&mut h.chain, t1.token),
            Err(PublishAckError::WrongPhase),
            "ack before both FINISHED records is refused"
        );
        assert_eq!(
            h.chain.program_state(t1.token),
            Some(ProgramState::Unprogrammed)
        );
        let words = h.fresh_words();
        seq.observe_finished_records(&words, &words).unwrap();
        assert_eq!(
            seq.note_program_accepted(&mut h.chain, t1.token),
            Ok(PublishOutcome::Accepted)
        );
        h.sync_proof();
        h.check_invariants();
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum B5Status {
    InvalidParameter,
    InsufficientResources,
}

/// B5 mapping mirror for the core `FlipChainError` surface
/// (`docs/ACTIVATION_FAILURE_AUDIT.md` B5; plan §11.2/§11.3): model
/// validation refuses map to `INVALID_PARAMETER`; busy/queue-full maps to
/// retryable `INSUFFICIENT_RESOURCES`. Exhaustive `match` keeps the enum and
/// mapping from drifting.
fn b5_submit_status(err: FlipChainError) -> B5Status {
    match err {
        FlipChainError::BufferInUse => B5Status::InsufficientResources,
        FlipChainError::BadBufferCount
        | FlipChainError::BadTiming
        | FlipChainError::BadBuffer
        | FlipChainError::BufferNotRegistered
        | FlipChainError::BufferOnScreen
        | FlipChainError::NotResident
        | FlipChainError::NullAddress
        | FlipChainError::AddressMismatch
        | FlipChainError::BadPitch
        | FlipChainError::BadToken
        | FlipChainError::TokenNotQueued
        | FlipChainError::NonMonotonicTimestamp
        | FlipChainError::InvalidTimestamp
        | FlipChainError::NotHardwareVblank
        | FlipChainError::ModeChangePending
        | FlipChainError::Stopped
        | FlipChainError::BatchFull
        | FlipChainError::WrongState
        | FlipChainError::ImmediateNotAdvertised
        | FlipChainError::AliasedBuffer
        | FlipChainError::ProofPending
        | FlipChainError::StaleProof
        | FlipChainError::StaleProofInvalidation
        | FlipChainError::UnsupportedFormat
        | FlipChainError::FormatMismatch
        | FlipChainError::Layout(_)
        | FlipChainError::Iso(_) => B5Status::InvalidParameter,
    }
}

/// Submit-ahead publisher refusal is push-unavailable => retryable
/// `INSUFFICIENT_RESOURCES` (plan §11.3).
fn b5_program_refusal_status() -> B5Status {
    B5Status::InsufficientResources
}

#[test]
fn b5_error_mapping_classifies_validation_and_resource_refusals() {
    assert_eq!(
        b5_submit_status(FlipChainError::AddressMismatch),
        B5Status::InvalidParameter
    );
    assert_eq!(
        b5_submit_status(FlipChainError::NullAddress),
        B5Status::InvalidParameter
    );
    assert_eq!(
        b5_submit_status(FlipChainError::ImmediateNotAdvertised),
        B5Status::InvalidParameter
    );
    assert_eq!(
        b5_submit_status(FlipChainError::BufferInUse),
        B5Status::InsufficientResources
    );
    // The new suite's submit-side validation refusal uses the same map.
    with_scenario(|h| {
        let err = h
            .try_submit(FlipSubmit {
                buffer: 0,
                address: buf_va(1),
                segment: 1,
                pitch_bytes: PITCH,
                format: PresentFormat::B8G8R8A8,
                sync: SyncMode::VsyncLocked,
            })
            .unwrap_err();
        assert_eq!(err, FlipChainError::AddressMismatch);
        assert_eq!(b5_submit_status(err), B5Status::InvalidParameter);
        h.check_invariants();
    });
}
