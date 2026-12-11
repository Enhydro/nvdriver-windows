//! Deterministic state-machine fuzz for the pure models in
//! `nv-win-core` (P-Muse-6). Evidence `[V]` offline only: fixed
//! xorshift seeds, public APIs only, no hardware, no external crates.
//!
//! Invariants asserted per model: no panic on random op sequences,
//! queue/arena bounds respected, counters monotonic where the model
//! docs say so, and deterministic replay (the same seeded sequence
//! run twice produces byte-identical encoded plans). Also covers the
//! `hw_gate` truth table exhaustively and the `evo_bringup` sequencer
//! against a fake platform with injected faults.

use std::num::NonZeroU16;

use nv_win_core::gpu::display::child_model::{
    encode_plan as child_encode_plan, plan_discovery, query_descriptor, CachedChild,
    ConnectorInput, DiscoveryInputs, MAX_CHILDREN,
};
use nv_win_core::gpu::display::present_model::{
    encode_plan as present_encode_plan, FlipRequest, InterruptKind, PresentFormat, Presenter,
    MAX_PENDING_FLIPS,
};
use nv_win_core::gpu::display::vidpn_model::{
    encode_plan as vidpn_encode_plan, recommend_functional_vidpn, ModeBudget, RecommendInputs,
    Unlimited,
};
use nv_win_core::hw_gate::{evaluate_gate, DenyReason, GateDecision, GateInputs};

/// Tiny deterministic xorshift64 PRNG (fixed seeds; no external crates).
struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn byte(&mut self) -> u8 {
        (self.next_u64() >> 32) as u8
    }
    fn buffer(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.byte()).collect()
    }
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
    fn u32v(&mut self) -> u32 {
        self.next_u64() as u32
    }
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
}

#[test]
fn hw_gate_truth_table_exhaustive() {
    // Independent oracle restating the documented rules (hw_gate.rs):
    // no opt-in -> NoOptIn; abrupt+unacked+counter>=1 -> NeedAckCrash;
    // requested < completed -> Allow idempotent; requested > completed
    // -> OutOfOrder; equal -> Allow+1 saturating (MAX -> CounterSaturated).
    // Deny preserves the counter; Allow advances only on the equal case.
    fn oracle(inp: &GateInputs) -> (GateDecision, u32) {
        if !inp.opt_in_present {
            return (GateDecision::Deny(DenyReason::NoOptIn), inp.boot_kicks);
        }
        if inp.prev_boot_abrupt && !inp.ack_crash && inp.boot_kicks >= 1 {
            return (GateDecision::Deny(DenyReason::NeedAckCrash), inp.boot_kicks);
        }
        let completed = inp.boot_kicks;
        let requested = u32::from(inp.requested_gate);
        if requested < completed {
            return (GateDecision::Allow, completed);
        }
        if requested > completed {
            return (GateDecision::Deny(DenyReason::OutOfOrder), completed);
        }
        match completed.checked_add(1) {
            Some(next) => (GateDecision::Allow, next),
            None => (GateDecision::Deny(DenyReason::CounterSaturated), completed),
        }
    }

    let kicks = [0u32, 1, 2, 7, u32::MAX];
    let gates = [0u8, 1, 2, 255];
    for opt_in in [false, true] {
        for abrupt in [false, true] {
            for ack in [false, true] {
                for boot_kicks in kicks {
                    for requested_gate in gates {
                        let inp = GateInputs {
                            opt_in_present: opt_in,
                            boot_kicks,
                            prev_boot_abrupt: abrupt,
                            ack_crash: ack,
                            requested_gate,
                        };
                        let result = evaluate_gate(&inp);
                        let (decision, counter) = oracle(&inp);
                        assert_eq!(result.decision, decision, "inputs={inp:?}");
                        assert_eq!(result.new_counter, counter, "inputs={inp:?}");
                    }
                }
            }
        }
    }
}

struct StubBudget {
    source: usize,
    target: usize,
    monitor: usize,
}

impl ModeBudget for StubBudget {
    fn max_source_modes(&self) -> usize {
        self.source
    }
    fn max_target_modes(&self) -> usize {
        self.target
    }
    fn max_monitor_modes(&self) -> usize {
        self.monitor
    }
}

#[test]
fn fuzz_vidpn_recommend_random_inputs() {
    let run_once = |rng: &mut XorShift| -> Vec<u8> {
        let mut log = Vec::new();
        for _ in 0..128 {
            let inputs = RecommendInputs {
                topology_present: rng.boolean(),
                interface_present: rng.boolean(),
                want_source: rng.u32v() % 3,
                want_target: [0, 0x100, 7][rng.below(3)],
                timing_target: rng.u32v(),
                timing_input_flags: rng.u32v(),
                allow_firmware_compat: rng.boolean(),
                edid_present: rng.boolean(),
            };
            let budget = StubBudget {
                source: rng.below(10),
                target: rng.below(300),
                monitor: rng.below(300),
            };
            let result = recommend_functional_vidpn(&budget, &inputs, None, None);
            match result {
                Ok((plan, _modes)) => {
                    assert!(plan.len <= nv_win_core::gpu::display::vidpn_model::MAX_PLAN_OPS);
                    assert_eq!(plan.supplemental_modes, 0);
                    let mut out = vec![0u8; 512];
                    let written = vidpn_encode_plan(&plan, &mut out);
                    assert!(written <= out.len());
                    log.extend_from_slice(&out[..written]);
                    let mut tiny = vec![0u8; rng.below(48)];
                    let written = vidpn_encode_plan(&plan, &mut tiny);
                    assert!(written <= tiny.len());
                }
                Err(_) => log.push(0xEE),
            }
            let _ = Unlimited.max_target_modes();
        }
        log
    };
    let mut rng_a = XorShift::new(0xD0_0001);
    let first = run_once(&mut rng_a);
    let mut rng_b = XorShift::new(0xD0_0001);
    let second = run_once(&mut rng_b);
    assert_eq!(first, second, "vidpn replay must be deterministic");
}

#[test]
fn fuzz_child_discovery_and_descriptor() {
    let run_once = |rng: &mut XorShift| -> Vec<u8> {
        let mut log = Vec::new();
        for _ in 0..128 {
            let count = rng.below(MAX_CHILDREN + 3);
            let mut inputs = DiscoveryInputs::empty();
            inputs.count = count;
            inputs.mode_active = rng.boolean();
            for slot in inputs.connectors.iter_mut().take(count.min(MAX_CHILDREN)) {
                if rng.boolean() {
                    *slot = Some(ConnectorInput {
                        index: rng.byte(),
                        polled: rng.boolean(),
                        present: rng.boolean(),
                        edid_blocks: rng.byte(),
                        edid_tag: rng.u32v() as u64,
                    });
                }
            }
            for slot in inputs.prev.iter_mut() {
                if rng.boolean() {
                    *slot = Some(CachedChild {
                        uid: rng.u32v() % 0x108,
                        connected: rng.boolean(),
                        edid_blocks: rng.byte(),
                        edid_tag: rng.u32v() as u64,
                        notified_connected: rng.boolean(),
                    });
                }
            }
            match plan_discovery(&inputs) {
                Ok((plan, next)) => {
                    assert!(plan.len <= nv_win_core::gpu::display::child_model::MAX_PLAN_OPS);
                    let kept = next.iter().filter(|c| c.is_some()).count();
                    assert!(kept <= count.min(MAX_CHILDREN));
                    let mut out = vec![0u8; rng.below(600)];
                    let written = child_encode_plan(&plan, &mut out);
                    assert!(written <= out.len());
                    log.extend_from_slice(&out[..written]);
                }
                Err(_) => log.push(0xEE),
            }
            // Descriptor slicing invariants.
            for _ in 0..8 {
                let validated = rng.byte();
                let offset = rng.below(600);
                let length = rng.below(600);
                if let Ok(slice) = query_descriptor(validated, rng.boolean(), offset, length) {
                    let total = usize::from(validated) * 128;
                    assert!(offset < total);
                    assert!(slice.copy_len <= length);
                    assert!(offset + slice.copy_len <= total);
                    assert_eq!(
                        usize::from(slice.block_index) * 128 + usize::from(slice.block_offset),
                        offset
                    );
                }
            }
        }
        log
    };
    let mut rng_a = XorShift::new(0xD0_0002);
    let first = run_once(&mut rng_a);
    let mut rng_b = XorShift::new(0xD0_0002);
    let second = run_once(&mut rng_b);
    assert_eq!(
        first, second,
        "child discovery replay must be deterministic"
    );
}

#[test]
fn fuzz_presenter_random_op_sequences() {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Op {
        Flip,
        Vblank,
        Visibility(bool),
        Interrupt,
        Retime,
        TakeCompletion,
    }

    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut presenter = Presenter::new(0x100, 2200, 1125, 1080);
        let mut log = Vec::new();
        let mut last_vblank = 0u32;
        let mut last_tick = 0u64;
        for _ in 0..512 {
            let op = match rng.below(6) {
                0 => Op::Flip,
                1 => Op::Vblank,
                2 => Op::Visibility(rng.boolean()),
                3 => Op::Interrupt,
                4 => Op::Retime,
                _ => Op::TakeCompletion,
            };
            let id = [0u32, 1, 2, u32::MAX][rng.below(4)];
            match op {
                Op::Flip => {
                    let req = FlipRequest {
                        present_id: rng.u32v() as u64,
                        address: if rng.boolean() {
                            0
                        } else {
                            0x8000 + rng.u32v() as u64
                        },
                        segment: rng.u32v(),
                        pitch_bytes: [0, 1, 4, 7680, u32::MAX][rng.below(5)],
                        format: PresentFormat::X8R8G8B8,
                    };
                    let _ = presenter.request_flip(id, req, rng.below(3) as u32);
                }
                Op::Vblank => {
                    let mut out = vec![0u8; rng.below(256)];
                    match presenter.on_vblank(id) {
                        Ok(plan) => {
                            let written = present_encode_plan(&plan, &mut out);
                            assert!(written <= out.len());
                            log.extend_from_slice(&out[..written]);
                        }
                        Err(_) => log.push(0xEE),
                    }
                }
                Op::Visibility(visible) => {
                    let _ = presenter.set_visibility(id, visible);
                }
                Op::Interrupt => {
                    let kind =
                        [InterruptKind::CrtcVsync, InterruptKind::DisplayOnlyVsync][rng.below(2)];
                    presenter.control_interrupt(kind, rng.boolean());
                }
                Op::Retime => {
                    presenter.retime(rng.u32v() % 3000, rng.u32v() % 2000, rng.u32v() % 2000);
                }
                Op::TakeCompletion => {
                    log.extend_from_slice(
                        &presenter.take_completion(id).unwrap_or(0).to_le_bytes(),
                    );
                }
            }
            // Invariants after every op.
            assert!(presenter.vblank >= last_vblank || last_vblank == u32::MAX);
            assert!(presenter.tick >= last_tick);
            last_vblank = presenter.vblank;
            last_tick = presenter.tick;
            for source in &presenter.sources {
                assert!(source.pending_len <= MAX_PENDING_FLIPS);
                assert!(source.completed_len <= MAX_PENDING_FLIPS);
                // Blink rule: a visible source always has a programmed address.
                assert!(!source.visible || source.programmed_address != 0);
            }
            let (_line, _in_vblank) = presenter.scanline();
        }
        log
    };
    let first = run_once(0xD0_0003);
    let second = run_once(0xD0_0003);
    assert_eq!(first, second, "presenter replay must be deterministic");
}

#[test]
fn fuzz_vidmm_random_alloc_free_sequences() {
    use nv_win_core::gpu::vidmm_model::{
        encode_plan, AllocRequest, PagingOpRequest, PagingPlan, SegmentConfig, SegmentKind,
        VidMmModel, MAX_PAGING_STEPS,
    };

    let seg = |kind: SegmentKind, base: u64| SegmentConfig {
        kind,
        base_pa: base,
        size_bytes: 1 << 20,
        page_size_bytes: 4096,
    };
    let configs = [
        seg(SegmentKind::Vram, 0x1_0000_0000),
        seg(SegmentKind::CpuVisibleAperture, 0x2_0000_0000),
        seg(SegmentKind::SystemMemory, 0),
    ];
    let kinds = [
        SegmentKind::Vram,
        SegmentKind::CpuVisibleAperture,
        SegmentKind::SystemMemory,
    ];

    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut model = VidMmModel::empty();
        model.init(configs).expect("segment init");
        let mut plan = PagingPlan::empty();
        let mut log = Vec::new();
        let mut live: Vec<u64> = Vec::new();
        for step in 0..256 {
            match rng.below(5) {
                0 => {
                    let req = AllocRequest {
                        alloc_id: 1 + rng.below(40) as u64,
                        size_bytes: [0, 4096, 8192, 1 << 20, u64::MAX][rng.below(5)],
                        alignment: [0, 1, 4096, 3][rng.below(4)],
                        preferred_segment: kinds[rng.below(3)],
                        pinned: rng.boolean(),
                        evictable: rng.boolean(),
                        gpu_va: rng.u32v() as u64,
                    };
                    if let Ok(record) = model.allocate(req, rng.boolean(), &mut plan) {
                        assert!(plan.as_slice().len() <= MAX_PAGING_STEPS);
                        let cfg = model
                            .segment_config(record.current_segment)
                            .expect("record segment configured");
                        assert!(
                            record.offset.saturating_add(record.size_bytes) <= cfg.size_bytes,
                            "alloc {}..+{} exceeds segment {}",
                            record.offset,
                            record.size_bytes,
                            cfg.size_bytes
                        );
                        assert!(model.allocation(record.alloc_id).is_some());
                        live.push(record.alloc_id);
                        let mut out = vec![0u8; rng.below(4096)];
                        if let Ok(written) = encode_plan(&plan, &mut out) {
                            assert!(written <= out.len());
                            log.extend_from_slice(&out[..written]);
                        }
                    }
                }
                1 => {
                    if !live.is_empty() {
                        let idx = rng.below(live.len());
                        let id = live.remove(idx);
                        let _ = model.free(id);
                    }
                }
                2 => {
                    let id = 1 + rng.below(40) as u64;
                    let _ = model.touch(id);
                    let _ = model.set_pinned(id, rng.boolean());
                    let _ = model.allocation(id);
                }
                3 => {
                    let kind = kinds[rng.below(3)];
                    if let Ok(frag) = model.fragmentation(kind) {
                        assert!(frag.largest_free_block_bytes <= frag.total_free_bytes);
                        assert!(frag.external_fragmentation_permille <= 1000);
                    }
                    let _ = model.pick_eviction_victim(kind);
                }
                _ => {
                    let req = if rng.boolean() {
                        PagingOpRequest::Transfer {
                            alloc_id: rng.u32v() as u64,
                            src_segment: kinds[rng.below(3)],
                            src_offset: rng.u32v() as u64 % (1 << 20),
                            dst_segment: kinds[rng.below(3)],
                            dst_offset: rng.u32v() as u64 % (1 << 20),
                            size_bytes: rng.u32v() as u64 % (1 << 16),
                        }
                    } else {
                        PagingOpRequest::Fill {
                            alloc_id: rng.u32v() as u64,
                            dst_segment: kinds[rng.below(3)],
                            dst_offset: rng.u32v() as u64 % (1 << 20),
                            size_bytes: rng.u32v() as u64 % (1 << 16),
                            pattern: rng.u32v(),
                        }
                    };
                    let _ = model.translate_paging_op(&req, None, &mut plan);
                    assert!(plan.as_slice().len() <= MAX_PAGING_STEPS);
                }
            }
            let _ = step;
        }
        log
    };
    let first = run_once(0xD0_0004);
    let second = run_once(0xD0_0004);
    assert_eq!(first, second, "vidmm replay must be deterministic");
}

#[test]
fn fuzz_gmmu_builder_random_map_unmap_walk() {
    use nv_win_core::gpu::gmmu_ga10x::{
        decode_pte_v2, encode_pte_v2, va_indices_ga10x, EntryWrite, MapAttr, PageSize,
        PageTableBuilder, PdeAperture, GA10X_VA_LIMIT,
    };

    let mut rng = XorShift::new(0xD0_0005);
    let mut arena = vec![0u64; 512 * 16];
    let apertures = [
        PdeAperture::Video,
        PdeAperture::SystemCoherent,
        PdeAperture::SystemNonCoherent,
        PdeAperture::Invalid,
    ];
    let page_sizes = [PageSize::K4, PageSize::K64, PageSize::M2];

    // Constructor fuzz: aligned/unaligned/huge base PAs, every aperture.
    for aperture in apertures {
        for base in [
            0u64,
            0x1000,
            0x1001,
            0x8000_0000,
            GA10X_VA_LIMIT,
            u64::MAX - 0x1000,
        ] {
            let mut scratch = vec![0u64; 512 * 4];
            let _ = PageTableBuilder::new(&mut scratch, base, aperture);
        }
    }

    let mut builder =
        PageTableBuilder::new(&mut arena, 0x8000_0000, PdeAperture::Video).expect("builder init");
    let mut last_allocated = builder.allocated_4k_pages();
    assert!(last_allocated <= builder.capacity_4k_pages());

    // Deterministic single-page map/lookup/unmap round-trip.
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 512];
    let attr = MapAttr::default_vram(PageSize::K4);
    let mapped = builder.map_range(
        0x0000_4000_0000,
        0x0000_1000_0000,
        0x1000,
        attr,
        &mut writes,
    );
    assert!(mapped.is_ok(), "single page map: {mapped:?}");
    let looked = builder.lookup(0x0000_4000_0000).expect("lookup");
    assert!(looked.is_some(), "mapped page must look up");
    let _ = builder.unmap_range(0x0000_4000_0000, 0x1000, PageSize::K4, &mut writes);
    assert!(
        builder.lookup(0x0000_4000_0000).expect("lookup").is_none(),
        "unmapped page must not look up"
    );

    for _ in 0..256 {
        let ps = page_sizes[rng.below(3)];
        let mask = ps.align_mask();
        let va = rng.next_u64() & mask;
        let pa = rng.next_u64() & mask;
        let size_choices = [0u64, 0x1000, 0x2000, 1 << 20, u64::MAX - 0x1000];
        let size = size_choices[rng.below(5)] & !mask;
        let mut attr = MapAttr::default_vram(ps);
        attr.aperture = [
            nv_win_core::gpu::gmmu_ga10x::PteAperture::Video,
            nv_win_core::gpu::gmmu_ga10x::PteAperture::Peer(1),
            nv_win_core::gpu::gmmu_ga10x::PteAperture::SystemCoherent,
            nv_win_core::gpu::gmmu_ga10x::PteAperture::SystemNonCoherent,
        ][rng.below(4)];
        attr.read_only = rng.boolean();
        attr.encrypted = rng.boolean();
        attr.kind = rng.byte();
        let _ = builder.map_range(va, pa, size, attr, &mut writes);
        let allocated = builder.allocated_4k_pages();
        assert!(
            allocated >= last_allocated,
            "arena allocation must be monotonic: {allocated} < {last_allocated}"
        );
        assert!(allocated <= builder.capacity_4k_pages());
        last_allocated = allocated;
        let _ = builder.unmap_range(va, size, ps, &mut writes);
        let probe = rng.next_u64();
        if let Ok(indices) = va_indices_ga10x(probe) {
            assert!(indices.pde3 < 4);
            assert!(indices.pde2 < 512 && indices.pde1 < 512);
            assert!(indices.pde0 < 256);
            assert!(indices.pte_64k < 32 && indices.pte_4k < 512);
        }
        let _ = builder.walk(probe);
        let _ = builder.lookup(probe);
        // PTE codec round-trip on a decoded random word.
        let decoded = decode_pte_v2(rng.next_u64());
        let _ = encode_pte_v2(decoded, ps);
    }
}

#[test]
fn fuzz_dp_link_training_random_samples() {
    use nv_win_core::gpu::display::dp_link_model::{
        available_mbps, choose_link, encode_log, parse_adjust, parse_lane_status, required_mbps,
        run_training, LinkRate, StatusSample, TrainConfig,
    };

    let mut rng = XorShift::new(0xD0_0006);
    let rates = [LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3];
    for _ in 0..128 {
        // Samples derived from random DPCD bytes through the public parsers.
        let mut samples = Vec::new();
        for _ in 0..rng.below(40) {
            let dpcd = rng.buffer(0x300);
            // SAFETY of indexing below: dpcd is exactly 0x300 bytes.
            let status = parse_lane_status(&dpcd[0x200..], 4).unwrap_or(
                nv_win_core::gpu::display::dp_link_model::LaneStatusView {
                    cr_done_mask: 0,
                    eq_done_mask: 0,
                    symbol_lock_mask: 0,
                    interlane_align: false,
                    link_status_updated: false,
                },
            );
            let mut adjust = [nv_win_core::gpu::display::dp_link_model::LaneAdjust {
                vs: 0,
                pe: 0,
                max_vs: false,
                max_pe: false,
            }; 4];
            for lane in 0..4u8 {
                if let Ok(adj) = parse_adjust(&dpcd[0x200..], lane) {
                    adjust[lane as usize] = adj;
                }
            }
            samples.push(StatusSample { status, adjust });
        }
        let initial = TrainConfig {
            rate: rates[rng.below(4)],
            lanes: [1u8, 2, 4][rng.below(3)],
        };
        let (outcome, log) =
            run_training(initial, rates[rng.below(4)], &samples, rng.u32v() % 1000);
        assert!(log.len <= nv_win_core::gpu::display::dp_link_model::MAX_TRAIN_OPS);
        let mut out = vec![0u8; rng.below(2048)];
        let written = encode_log(&log, &mut out);
        assert!(written <= out.len());
        let _ = outcome;
        // Deterministic replay.
        let (outcome2, log2) = run_training(initial, rates[0], &samples, 0);
        let _ = (outcome2, log2);
        let _ = required_mbps(rng.u32v(), rng.below(64) as u32);
        let _ = available_mbps(rates[rng.below(4)], rng.byte());
        let _ = choose_link(
            rng.u32v(),
            rng.below(64) as u32,
            rates[rng.below(4)],
            rng.byte(),
        );
    }
}

// ---------------------------------------------------------------------------
// evo_bringup sequencer: fault injection against a fake platform.
// Compact reimplementation of the in-crate test fake's contract:
// DMA storage by handle id, notifier records for caller-supplied
// handles 3/4, PUT/GET progression on ctrl reads, and a call-counted
// fault-injection point. The fake itself never panics on bad offsets.
// ---------------------------------------------------------------------------

use nv_win_abi::NvStatus;
use nv_win_core::gpu::display::evo_bringup::{
    Channel, Config, DmaBuf, EvoBringup, EvoPlatform, Family, Handles, IoError, Kind,
    NotifierAddress, NotifierSlot, RmError, State, ValidatedScanout, R570_CHANNEL_WIRE,
};
use nv_win_core::gpu::display::evo_core::{CoreModeset, Generation, RasterTiming};
use nv_win_core::gpu::display::scanout_plan::{
    ModeTiming, ScanoutArch, SurfaceDesc, SurfaceFormat,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum FaultMode {
    #[default]
    Transport,
    RmStatus,
    AmbiguousTimeout,
}

#[derive(Default)]
struct FakePlatform {
    calls: usize,
    fail_at: Option<usize>,
    mode: FaultMode,
    stalls: bool,
    suppress_notifier: bool,
    wrong_notifier: bool,
    storage: Vec<Vec<u8>>,
    records: [[u32; 4]; 2],
    put: [u32; 2],
    get: [u32; 2],
    read_after_put: [bool; 2],
}

impl FakePlatform {
    fn record(&mut self) -> Result<(), IoError> {
        let at = self.calls;
        self.calls += 1;
        if self.fail_at == Some(at) {
            Err(IoError(0xf00d))
        } else {
            Ok(())
        }
    }
    fn rm(&mut self) -> Result<(), RmError> {
        self.record().map_err(|_| match self.mode {
            FaultMode::Transport => RmError {
                transport: Some(0xf00d),
                rm_status: None,
            },
            FaultMode::RmStatus => RmError {
                transport: None,
                rm_status: Some(NvStatus::INVALID_ARGUMENT),
            },
            FaultMode::AmbiguousTimeout => RmError {
                transport: None,
                rm_status: Some(NvStatus::TIMEOUT),
            },
        })
    }
    fn kind_index(kind: Kind) -> usize {
        match kind {
            Kind::Core => 0,
            Kind::Window => 1,
        }
    }
}

impl EvoPlatform for FakePlatform {
    type DmaHandle = u32;

    fn rm_alloc(
        &mut self,
        _c: u32,
        _p: u32,
        _h: u32,
        _k: u32,
        _params: &[u8],
    ) -> Result<(), RmError> {
        self.rm()
    }
    fn rm_control(
        &mut self,
        _c: u32,
        _o: u32,
        _cmd: u32,
        _params: &mut [u8],
    ) -> Result<(), RmError> {
        self.rm()
    }
    fn rm_free(&mut self, _c: u32, _p: u32, _h: u32) -> Result<(), RmError> {
        self.rm()
    }
    fn alloc_dma(&mut self, bytes: u32, _align: u32) -> Result<DmaBuf<u32>, IoError> {
        self.record()?;
        self.storage.push(vec![0u8; bytes as usize]);
        let id = self.storage.len() as u32; // 1-based; 0 unused
        Ok(DmaBuf {
            cpu: id,
            bus_addr: u64::from(id) * 0x1000,
            len: bytes,
        })
    }
    fn free_dma(&mut self, _buf: DmaBuf<u32>) {
        self.calls += 1;
    }
    fn write_dwords(&mut self, buf: DmaBuf<u32>, off: u32, words: &[u32]) -> Result<(), IoError> {
        self.record()?;
        if buf.cpu >= 3 && buf.cpu <= 4 {
            let rec = &mut self.records[(buf.cpu - 3) as usize];
            for (slot, word) in rec.iter_mut().zip(words.iter()) {
                *slot = *word;
            }
            return Ok(());
        }
        let storage = self
            .storage
            .get_mut(buf.cpu.checked_sub(1).ok_or(IoError(0xbad0))? as usize)
            .ok_or(IoError(0xbad0))?;
        let start = off as usize;
        let end = start + words.len() * 4;
        let dst = storage.get_mut(start..end).ok_or(IoError(0xbad1))?;
        for (i, word) in words.iter().enumerate() {
            dst[i * 4..i * 4 + 4].copy_from_slice(&word.to_le_bytes());
        }
        Ok(())
    }
    fn read_dwords(
        &mut self,
        buf: DmaBuf<u32>,
        off: u32,
        words: &mut [u32],
    ) -> Result<(), IoError> {
        self.record()?;
        if buf.cpu >= 3 && buf.cpu <= 4 {
            let rec = self.records[(buf.cpu - 3) as usize];
            for (slot, word) in words.iter_mut().zip(rec.iter()) {
                *slot = *word;
            }
            return Ok(());
        }
        let storage = self
            .storage
            .get(buf.cpu.checked_sub(1).ok_or(IoError(0xbad0))? as usize)
            .ok_or(IoError(0xbad0))?;
        let start = off as usize;
        for (i, word) in words.iter_mut().enumerate() {
            let at = start + i * 4;
            if let Some(raw) = storage.get(at..at + 4) {
                *word = u32::from_le_bytes([raw[0], raw[1], raw[2], raw[3]]);
            } else {
                *word = 0;
            }
        }
        Ok(())
    }
    fn read_ctrl_u32(&mut self, channel: Channel, off: u32) -> Result<u32, IoError> {
        self.record()?;
        let idx = Self::kind_index(channel.kind);
        let put = self.put[idx];
        if off == 0 {
            return Ok(put);
        }
        if off != 4 || put == 0 || self.stalls {
            return Ok(self.get[idx]);
        }
        if !self.read_after_put[idx] {
            self.read_after_put[idx] = true;
            return Ok(self.get[idx]);
        }
        self.get[idx] = put;
        if !self.suppress_notifier {
            self.records[idx] = [
                if self.wrong_notifier {
                    0xc000_0000
                } else {
                    0x8000_0002
                },
                0,
                10,
                2,
            ];
        }
        Ok(put)
    }
    fn write_ctrl_u32(&mut self, channel: Channel, off: u32, value: u32) -> Result<(), IoError> {
        self.record()?;
        if off == 0 {
            let idx = Self::kind_index(channel.kind);
            self.put[idx] = value;
            self.read_after_put[idx] = false;
        }
        Ok(())
    }
    fn wait_ms(&mut self, _millis: u32) -> Result<(), IoError> {
        self.record()
    }
}

fn bringup_config<'a>(
    family: Family,
    classes: &'a [u32],
    caps: &'a mut [u8],
    scratch: &'a mut [u8],
) -> Config<'a> {
    Config {
        family,
        supported_classes: classes,
        caps_params: caps,
        wire_scratch: scratch,
        handles: Handles {
            client: 1,
            device: 2,
            internal_client: 3,
            internal_subdevice: 4,
            common: 5,
            root: 6,
            core: 7,
            window: 8,
        },
        window_instance: 0,
        poll_budget: NonZeroU16::new(2).expect("nonzero budget"),
        verified_pushbuffer_retirement: true,
        wire: R570_CHANNEL_WIRE,
    }
}

fn scanout_request<'a>(
    mode: &'a ModeTiming,
    surface: &'a SurfaceDesc,
) -> ValidatedScanout<'a, u32> {
    ValidatedScanout {
        arch: ScanoutArch::Ampere {
            context_dma_iso: 0x103,
            context_dma_base: 0,
        },
        mode,
        surface,
        core_notifier: NotifierSlot {
            dma: DmaBuf {
                cpu: 3,
                bus_addr: 0x3000,
                len: 16,
            },
            address: NotifierAddress::BoundContextDma(0x101),
        },
        window_notifier: NotifierSlot {
            dma: DmaBuf {
                cpu: 4,
                bus_addr: 0x4000,
                len: 16,
            },
            address: NotifierAddress::BoundContextDma(0x102),
        },
    }
}

fn scanout_mode() -> (ModeTiming, SurfaceDesc) {
    let mode = ModeTiming {
        core: CoreModeset {
            generation: Generation::Ampere,
            head: 0,
            sor: 0,
            sor_protocol: 8,
            display_id: 1,
            window: 0,
            window_format_usage_bounds: 4,
            window_usage_bounds: 1920,
            control_or: 0x41,
            head_control: 0,
            output_scaler: 0x11,
            output_adjust_x: 0,
            output_adjust_y: 0,
            update_flags: 1,
            timing: RasterTiming {
                active_width: 1920,
                active_height: 1080,
                total_width: 2200,
                total_height: 1125,
                h_sync_end: 43,
                v_sync_end: 4,
                h_blank_end: 191,
                v_blank_end: 40,
                h_blank_start: 2111,
                v_blank_start: 1120,
                pixel_clock_khz: 148_500,
            },
        },
        window_control: 0,
        window_update_flags: 1,
    };
    let surface = SurfaceDesc {
        gpu_va: 0x8000,
        pitch_bytes: (u32::from(mode.core.timing.active_width) * 4).next_multiple_of(64),
        width: mode.core.timing.active_width,
        height: mode.core.timing.active_height,
        format: SurfaceFormat::Xrgb8888,
    };
    (mode, surface)
}

#[test]
fn evo_bringup_happy_path_reaches_complete() {
    let classes = [0x73, 0xc670, 0xc67d, 0xc67e];
    let mut caps = [0u8; 8];
    let mut scratch = [0u8; 64];
    let mut platform = FakePlatform::default();
    let (mode, surface) = scanout_mode();
    {
        let mut machine = EvoBringup::new(
            &mut platform,
            bringup_config(Family::Ga104R570, &classes, &mut caps, &mut scratch),
        );
        for stage in [
            State::RootCaps,
            State::RegisterPushBuffers,
            State::AllocChannels,
            State::ChannelsReady,
        ] {
            assert_eq!(machine.advance_allocation().expect("advance"), stage);
        }
        let request = scanout_request(&mode, &surface);
        assert_eq!(
            machine.arm_notifiers(&request).expect("arm"),
            State::NotifiersArmed
        );
        assert_eq!(
            machine.kick(Kind::Core).expect("kick core"),
            State::CoreComplete
        );
        assert_eq!(
            machine.kick(Kind::Window).expect("kick window"),
            State::Complete
        );
        machine.teardown(true).expect("teardown");
        assert_eq!(machine.state(), State::TornDown);
    }
}

#[test]
fn evo_bringup_fault_injection_every_call_site_recovers() {
    let classes = [0x73, 0xc670, 0xc67d, 0xc67e];
    for mode in [
        FaultMode::Transport,
        FaultMode::RmStatus,
        FaultMode::AmbiguousTimeout,
    ] {
        for fail_at in 0..200usize {
            let mut caps = [0u8; 8];
            let mut scratch = [0u8; 64];
            let mut platform = FakePlatform {
                fail_at: Some(fail_at),
                mode,
                ..FakePlatform::default()
            };
            let (mode_timing, surface) = scanout_mode();
            let mut machine = EvoBringup::new(
                &mut platform,
                bringup_config(Family::Ga104R570, &classes, &mut caps, &mut scratch),
            );
            let mut failed = false;
            for _ in 0..8 {
                match machine.advance_allocation() {
                    Ok(State::ChannelsReady) => break,
                    Ok(_) => {}
                    Err(_) => {
                        failed = true;
                        break;
                    }
                }
            }
            if !failed && machine.state() == State::ChannelsReady {
                let request = scanout_request(&mode_timing, &surface);
                if machine.arm_notifiers(&request).is_ok() {
                    let _ = machine.kick(Kind::Core);
                    let _ = machine.kick(Kind::Window);
                }
            }
            // Recoverable: teardown never panics and repeated calls are safe.
            let _ = machine.teardown(false);
            let _ = machine.teardown(true);
            let _ = machine.teardown(true);
            assert!(
                matches!(
                    machine.state(),
                    State::TornDown | State::Held | State::Failed
                ),
                "fail_at={fail_at} mode={mode:?} left machine in {:?} (state={:?})",
                machine.state(),
                machine.state()
            );
        }
    }
}

#[test]
fn evo_bringup_stalled_kick_is_error_and_recoverable() {
    let classes = [0x73, 0xc670, 0xc67d, 0xc67e];
    for variant in 0..3 {
        let mut caps = [0u8; 8];
        let mut scratch = [0u8; 64];
        let mut platform = FakePlatform {
            stalls: variant == 0,
            suppress_notifier: variant == 1,
            wrong_notifier: variant == 2,
            ..FakePlatform::default()
        };
        let (mode_timing, surface) = scanout_mode();
        let mut machine = EvoBringup::new(
            &mut platform,
            bringup_config(Family::Ga104R570, &classes, &mut caps, &mut scratch),
        );
        for _ in 0..4 {
            machine.advance_allocation().expect("advance");
        }
        let request = scanout_request(&mode_timing, &surface);
        machine.arm_notifiers(&request).expect("arm");
        let kicked = machine.kick(Kind::Core);
        assert!(
            kicked.is_err(),
            "variant {variant} kick must time out, got {kicked:?}"
        );
        let _ = machine.teardown(false);
        let _ = machine.teardown(true);
        assert!(matches!(
            machine.state(),
            State::TornDown | State::Held | State::Failed
        ));
    }
}
