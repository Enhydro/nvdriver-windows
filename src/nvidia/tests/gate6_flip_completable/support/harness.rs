//! Cross-model harness: SimGpuDevice oracle (GMMU-mapped scanout backings +
//! registered channel, DMA fence baseline), FlipChain token lifecycle,
//! VblankNotifyChain proof authority, AtomicVblankLatch ISR->DPC ring, and
//! the fake Core/Window publisher/executor.

use super::executor::FakeExecutor;
use super::fixtures::*;
use nv_win_core::gpu::display::evo_notifier::NOTIFIER_DWORDS;
use nv_win_core::gpu::display::flip_chain_model::{FlipChain, FlipChainBatch, FlipChainError};
use nv_win_core::gpu::display::flip_completion_model::finished_notifier_record;
use nv_win_core::gpu::display::present_model::PresentFormat;
use nv_win_core::gpu::display::scanout_presenter::AtomicVblankLatch;
use nv_win_core::gpu::display::vblank_notify_model::{ChainError, VblankNotifyChain};
use nv_win_core::gpu::gmmu_ga10x::{PdeAperture, WalkLeaf};
use nv_win_core::gpu::sim_gpu_model::SimGpuDevice;
use nv_win_core::gpu::vram_vaspace_model::{
    AllocationHandle, PhysicalSegmentKind, ScanoutAlloc, ScanoutArch, ScanoutGeometry,
    ScanoutLayout,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeliverError {
    Proof(ChainError),
    Chain(FlipChainError),
}

pub(crate) struct CompletableHarness<'a> {
    pub(crate) sim: SimGpuDevice<'a>,
    pub(crate) chain: FlipChain,
    pub(crate) proof: VblankNotifyChain,
    pub(crate) latch: AtomicVblankLatch,
    pub(crate) executor: FakeExecutor,
    pub(crate) next_count: u8,
    pub(crate) clock_ns: u64,
    pub(crate) emitted_tokens: Vec<u64>,
    pub(crate) dma_completed_baseline: u64,
}

impl<'a> CompletableHarness<'a> {
    pub(crate) fn boot(vram: &'a mut [u8], sysmem: &'a mut [u8], pt_arena: &'a mut [u64]) -> Self {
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
            map_and_register(&mut sim, &mut chain, i);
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
    pub(crate) fn sync_proof(&mut self) {
        let pending = self.chain.head_queued();
        let address = self.chain.next_latch_address();
        self.proof.set_head_latch_address(Some(address));
        self.proof.set_flip_retire_pending(pending);
    }

    pub(crate) fn fresh_words(&mut self) -> [u32; NOTIFIER_DWORDS] {
        let words = finished_notifier_record(self.next_count);
        self.next_count = self.next_count.wrapping_add(1);
        words
    }

    pub(crate) fn record_batch(&mut self, batch: &FlipChainBatch) {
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
    pub(crate) fn check_invariants(&self) {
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
}

fn map_and_register(sim: &mut SimGpuDevice<'_>, chain: &mut FlipChain, i: usize) {
    map_sim_surface(sim, buf_va(i), buf_pa(i), FRAME);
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
    let backing =
        nv_win_core::gpu::display::scanout_presenter::ScanoutPresenter::plan_registration_backing(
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

pub(crate) fn with_scenario<F: for<'a> FnOnce(&mut CompletableHarness<'a>)>(body: F) {
    let mut vram = vec![0u8; VRAM_BYTES];
    let mut sysmem = vec![0u8; SYS_BYTES];
    let mut pt_arena = vec![0u64; PT_WORDS];
    let mut harness = CompletableHarness::boot(&mut vram, &mut sysmem, &mut pt_arena);
    body(&mut harness);
}
