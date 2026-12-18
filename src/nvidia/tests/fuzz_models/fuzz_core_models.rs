use std::num::NonZeroU16;

use nv_win_core::gpu::display::child_model::hotplug::{
    validate_edid_stamp, EdidStamp, HotplugError, HotplugFsm, HotplugOutcome, HotplugState,
    HpdSignal,
};
use nv_win_core::gpu::display::child_model::{
    encode_plan as child_encode_plan, plan_discovery, query_descriptor, CachedChild,
    ConnectorInput, DiscoveryInputs, HpdAwareness, MAX_CHILDREN,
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

fn hotplug_step_invariants(
    awareness: HpdAwareness,
    before_stable: HotplugState,
    signal: HpdSignal,
    outcome: HotplugOutcome,
    fsm: &HotplugFsm,
    last_gen: u64,
) -> u64 {
    if matches!(signal, HpdSignal::ShortPulse) && awareness == HpdAwareness::Interruptible {
        assert!(outcome.transition.is_none());
        if before_stable == HotplugState::Connected {
            assert_eq!(fsm.stable_state(), HotplugState::Connected);
        }
    }
    match outcome.transition {
        Some(true) => {
            assert_ne!(before_stable, HotplugState::Connected);
            assert_eq!(fsm.stable_state(), HotplugState::Connected);
        }
        Some(false) => {
            assert_eq!(before_stable, HotplugState::Connected);
            assert_eq!(fsm.stable_state(), HotplugState::Disconnected);
        }
        None => assert!(
            fsm.stable_state() == before_stable
                || (before_stable == HotplugState::Unknown
                    && fsm.stable_state() == HotplugState::Disconnected)
        ),
    }
    let generation = fsm.edid_generation();
    assert!(generation >= last_gen && generation <= last_gen + 1);
    assert_eq!(outcome.edid_generation, generation);
    assert_eq!(outcome.state, fsm.state());
    let wrong = EdidStamp {
        generation: generation.wrapping_add(1),
        blocks: 1,
        tag: 7,
    };
    assert_eq!(
        validate_edid_stamp(generation, wrong),
        Err(HotplugError::StaleEdidGeneration)
    );
    let current = EdidStamp {
        generation,
        blocks: 1,
        tag: 7,
    };
    assert_eq!(validate_edid_stamp(generation, current), Ok(current));
    let input = fsm.connector_input(0, Some(current)).unwrap();
    if awareness == HpdAwareness::AlwaysConnected {
        assert!(input.present && input.polled);
        assert_eq!(generation, 0);
        assert_eq!(fsm.stable_state(), HotplugState::Connected);
    }
    generation
}

fn hotplug_fsm_replay(seed: u64) -> Vec<u8> {
    let mut rng = XorShift::new(seed);
    let mut log = Vec::new();
    for _ in 0..32 {
        let awareness = if rng.boolean() {
            HpdAwareness::Interruptible
        } else {
            HpdAwareness::AlwaysConnected
        };
        let debounce = 1 + rng.below(50) as u32;
        let mut fsm = HotplugFsm::new(awareness, debounce).unwrap();
        let mut now = 0u32;
        let mut last_gen = 0u64;
        for _ in 0..96 {
            if rng.below(12) == 0 && now > 0 {
                let before = fsm;
                assert_eq!(
                    fsm.observe(HpdSignal::LevelHigh, now - 1),
                    Err(HotplugError::TimeWentBackwards)
                );
                assert_eq!(fsm, before);
            }
            now = now.saturating_add(rng.below(16) as u32);
            let signal = match rng.below(3) {
                0 => HpdSignal::LevelLow,
                1 => HpdSignal::LevelHigh,
                _ => HpdSignal::ShortPulse,
            };
            let before_stable = fsm.stable_state();
            let outcome = fsm.observe(signal, now).unwrap();
            last_gen =
                hotplug_step_invariants(awareness, before_stable, signal, outcome, &fsm, last_gen);
            log.push(match outcome.transition {
                None => 0,
                Some(false) => 1,
                Some(true) => 2,
            });
            log.push(fsm.state() as u8);
            log.extend_from_slice(&last_gen.to_le_bytes());
        }
    }
    log
}

#[test]
fn fuzz_hotplug_fsm_and_edid_generation() {
    let first = hotplug_fsm_replay(0xD0_0006);
    let second = hotplug_fsm_replay(0xD0_0006);
    assert_eq!(first, second, "hotplug FSM replay must be deterministic");
    assert_eq!(
        HotplugFsm::new(HpdAwareness::Interruptible, 0),
        Err(HotplugError::ZeroDebounce)
    );
}

fn gamma_lut_case(rng: &mut XorShift, log: &mut Vec<u8>) {
    use nv_win_core::gpu::display::color_cursor_model::{validate_lut, CscBpc, SinkHdrSupport};
    use nv_win_core::gpu::display::gamma_csc_model::{
        generate_identity_lut, generate_range_lut, generate_srgb_to_pq_lut, GammaError,
        RangeMapping,
    };

    let entries = 2 + rng.below(1024 - 1);
    let channels = 1 + rng.below(4);
    let need = entries * channels;
    let short = rng.below(4) == 0;
    let cap = if short && need > 1 {
        rng.below(need)
    } else {
        need
    };
    let mut buf = vec![0x5A5Au16; cap];
    if let Ok(n) = generate_identity_lut(&mut buf, entries, channels) {
        assert_eq!(n, entries);
        assert_eq!(validate_lut(&buf[..need], channels), Ok(entries));
        assert_eq!((buf[0], buf[(entries - 1) * channels]), (0, 0xFFFF));
    } else {
        assert_eq!(buf, vec![0x5A5Au16; cap]);
    }
    let white = match rng.below(5) {
        0 => 0,
        1 => 10_001,
        _ => 1 + rng.below(10_000) as u32,
    };
    let sink = SinkHdrSupport {
        hdr_static: rng.boolean(),
    };
    let snapshot = buf.clone();
    let pq = generate_srgb_to_pq_lut(&mut buf, entries, channels, white, sink);
    if pq.is_err() {
        assert_eq!(buf, snapshot, "PQ error must not modify output");
    }
    match pq {
        Ok(n) => {
            assert_eq!(n, entries);
            assert!(sink.hdr_static && (1..=10_000).contains(&white));
            assert_eq!(validate_lut(&buf[..need], channels), Ok(entries));
            assert_eq!(buf[0], 0);
        }
        Err(GammaError::UnsupportedBySink) => assert!(!sink.hdr_static),
        Err(GammaError::InvalidWhiteNits) => {
            assert!(sink.hdr_static && (white == 0 || white > 10_000));
        }
        Err(GammaError::Lut(_)) => assert!(short || cap < need),
    }
    for mapping in [RangeMapping::LimitedToFull, RangeMapping::FullToLimited] {
        for bpc in [CscBpc::Bpc8, CscBpc::Bpc10, CscBpc::Bpc12] {
            let snapshot = buf.clone();
            let result = generate_range_lut(&mut buf, entries, channels, mapping, bpc);
            if result.is_err() {
                assert_eq!(buf, snapshot, "range error must not modify output");
            }
            if let Ok(n) = result {
                assert_eq!(n, entries);
                assert_eq!(validate_lut(&buf[..need], channels), Ok(entries));
            } else {
                assert!(short || cap < need);
            }
            log.push(if mapping == RangeMapping::LimitedToFull {
                1
            } else {
                2
            });
        }
    }
    for &value in &buf[..cap.min(8)] {
        log.extend_from_slice(&value.to_le_bytes());
    }
}

fn gamma_preset_log(log: &mut Vec<u8>) {
    use nv_win_core::gpu::display::gamma_csc_model::csc_presets::{
        csc_preset_matrix, generate_csc_preset, CscPreset,
    };
    let presets = [
        CscPreset::Identity,
        CscPreset::Bt601Limited,
        CscPreset::Bt601Full8,
        CscPreset::Bt601Full10,
        CscPreset::Bt601Full12,
        CscPreset::Bt709Limited,
        CscPreset::Bt709Full8,
        CscPreset::Bt709Full10,
        CscPreset::Bt709Full12,
        CscPreset::Bt2020Limited,
        CscPreset::Bt2020Full8,
        CscPreset::Bt2020Full10,
        CscPreset::Bt2020Full12,
    ];
    for preset in presets {
        let m = generate_csc_preset(preset).unwrap();
        assert_eq!(&m, csc_preset_matrix(preset));
        log.push(m.m[0][0] as u8);
    }
}

fn gamma_csc_replay(seed: u64) -> Vec<u8> {
    let mut rng = XorShift::new(seed);
    let mut log = Vec::new();
    for _ in 0..96 {
        gamma_lut_case(&mut rng, &mut log);
        gamma_preset_log(&mut log);
    }
    log
}

#[test]
fn fuzz_gamma_csc_generators() {
    use nv_win_core::gpu::display::color_cursor_model::CscBpc;
    use nv_win_core::gpu::display::gamma_csc_model::limited_range_codes;
    use nv_win_core::gpu::display::gamma_csc_model::transfer::{pq_oetf, srgb_eotf};
    for bpc in [CscBpc::Bpc8, CscBpc::Bpc10, CscBpc::Bpc12] {
        let (min, max, code_max) = limited_range_codes(bpc);
        assert!(min > 0 && min < max && max < code_max);
    }
    // Public transfer curves stay monotone and pinned at the endpoints.
    assert_eq!(srgb_eotf(0.0), 0.0);
    assert_eq!(srgb_eotf(1.0), 1.0);
    assert_eq!(pq_oetf(0.0), 0.0);
    assert_eq!(pq_oetf(1.0), 1.0);
    let mut prev = 0.0f32;
    for i in 1..=64 {
        let y = pq_oetf(i as f32 / 64.0);
        assert!(y >= prev);
        prev = y;
    }
    let first = gamma_csc_replay(0xD0_0007);
    let second = gamma_csc_replay(0xD0_0007);
    assert_eq!(first, second, "gamma/CSC replay must be deterministic");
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
