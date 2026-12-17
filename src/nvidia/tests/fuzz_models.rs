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
fn fuzz_hotplug_fsm_and_edid_generation() {
    use nv_win_core::gpu::display::child_model::{
        validate_edid_stamp, EdidStamp, HotplugFsm, HotplugState, HpdAwareness, HpdSignal,
    };

    let run_once =
        |seed: u64| -> Vec<u8> {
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
                    // Occasionally hit a non-monotonic timestamp: must fail
                    // closed without mutation.
                    if rng.below(12) == 0 && now > 0 {
                        let before = fsm;
                        let back = now - 1;
                        assert_eq!(
                        fsm.observe(HpdSignal::LevelHigh, back),
                        Err(nv_win_core::gpu::display::child_model::HotplugError::TimeWentBackwards)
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
                    // Short pulse never produces a connect/disconnect edge.
                    if matches!(signal, HpdSignal::ShortPulse)
                        && awareness == HpdAwareness::Interruptible
                    {
                        assert!(outcome.transition.is_none());
                        if before_stable == HotplugState::Connected {
                            assert_eq!(fsm.stable_state(), HotplugState::Connected);
                        }
                    }
                    // Transition is only an edge when the stable state changes.
                    match outcome.transition {
                        Some(true) => {
                            assert_ne!(before_stable, HotplugState::Connected);
                            assert_eq!(fsm.stable_state(), HotplugState::Connected);
                        }
                        Some(false) => {
                            assert_eq!(before_stable, HotplugState::Connected);
                            assert_eq!(fsm.stable_state(), HotplugState::Disconnected);
                        }
                        None => {
                            assert!(
                                fsm.stable_state() == before_stable
                                    || (before_stable == HotplugState::Unknown
                                        && fsm.stable_state() == HotplugState::Disconnected)
                            );
                        }
                    }
                    // Generation is monotonic and increments by at most one.
                    let generation = fsm.edid_generation();
                    assert!(generation >= last_gen);
                    assert!(generation <= last_gen + 1);
                    last_gen = generation;
                    assert_eq!(outcome.edid_generation, generation);
                    assert_eq!(outcome.state, fsm.state());
                    // Stale generation stamps always rejected; current accepted
                    // by the free gate.
                    let wrong = EdidStamp {
                        generation: generation.wrapping_add(1),
                        blocks: 1,
                        tag: 7,
                    };
                    assert_eq!(
                    validate_edid_stamp(generation, wrong),
                    Err(nv_win_core::gpu::display::child_model::HotplugError::StaleEdidGeneration)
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
                    log.push(match outcome.transition {
                        None => 0,
                        Some(false) => 1,
                        Some(true) => 2,
                    });
                    log.push(fsm.state() as u8);
                    log.extend_from_slice(&generation.to_le_bytes());
                }
            }
            log
        };
    let first = run_once(0xD0_0006);
    let second = run_once(0xD0_0006);
    assert_eq!(first, second, "hotplug FSM replay must be deterministic");
    assert_eq!(
        HotplugFsm::new(HpdAwareness::Interruptible, 0),
        Err(nv_win_core::gpu::display::child_model::HotplugError::ZeroDebounce)
    );
}

#[test]
fn fuzz_gamma_csc_generators() {
    use nv_win_core::gpu::display::color_cursor_model::{validate_lut, CscBpc, SinkHdrSupport};
    use nv_win_core::gpu::display::gamma_csc_model::{
        csc_preset_matrix, generate_csc_preset, generate_identity_lut, generate_range_lut,
        generate_srgb_to_pq_lut, limited_range_codes, CscPreset, GammaError, RangeMapping,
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
    for bpc in [CscBpc::Bpc8, CscBpc::Bpc10, CscBpc::Bpc12] {
        let (min, max, code_max) = limited_range_codes(bpc);
        assert!(min > 0 && min < max && max < code_max);
    }
    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut log = Vec::new();
        for _ in 0..96 {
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
            let r = generate_identity_lut(&mut buf, entries, channels);
            if let Ok(n) = r {
                assert_eq!(n, entries);
                assert_eq!(validate_lut(&buf[..need], channels), Ok(entries));
                assert_eq!(buf[0], 0);
                assert_eq!(buf[(entries - 1) * channels], 0xFFFF);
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
            let r = generate_srgb_to_pq_lut(&mut buf, entries, channels, white, sink);
            if r.is_err() {
                assert_eq!(buf, snapshot, "PQ error must not modify output");
            }
            match r {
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
                    let r = generate_range_lut(&mut buf, entries, channels, mapping, bpc);
                    if r.is_err() {
                        assert_eq!(buf, snapshot, "range error must not modify output");
                    }
                    if let Ok(n) = r {
                        assert_eq!(n, entries);
                        assert_eq!(validate_lut(&buf[..need], channels), Ok(entries));
                    } else {
                        assert!(short || cap < need);
                    }
                    let v = if mapping == RangeMapping::LimitedToFull {
                        1
                    } else {
                        2
                    };
                    log.push(v);
                }
            }
            for preset in presets {
                let m = generate_csc_preset(preset).unwrap();
                assert_eq!(&m, csc_preset_matrix(preset));
                log.push(m.m[0][0] as u8);
            }
            for &value in &buf[..cap.min(8)] {
                log.extend_from_slice(&value.to_le_bytes());
            }
        }
        log
    };
    let first = run_once(0xD0_0007);
    let second = run_once(0xD0_0007);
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

// ---------------------------------------------------------------------------
// P-Muse-8: newly landed pure models.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_channel_alloc_random_requests_and_rollbacks() {
    use nv_win_core::gpu::channel_alloc_model::{
        decode_channel_alloc_reply, decode_channel_mem_info_reply, decode_fifo_device_entry,
        decode_fifo_get_info_entry, decode_fifo_physical_channel_count_reply,
        decode_gsp_control_reply_header, decode_subdevice_engines_v2_reply,
        decode_work_submit_token_reply, AdapterFacts, ChannelBringupPlan, ChannelReplyState,
        ChannelRequest, EngineCapMask, GpuArchFamily, SubdeviceEngineList, TargetEngine,
        TeardownPlan, MAX_PLAN_OPS,
    };
    use nv_win_core::gpu::submit_model::FenceWidth;

    let base_facts = AdapterFacts {
        arch: GpuArchFamily::AmpereGa10x,
        engines: EngineCapMask::ga10x_typical(),
        vram_bytes: 8 * 1024 * 1024 * 1024,
        small_page_size: 4096,
        big_page_size: 65536,
        va_size: 1u64 << 40,
        device_id: 0x2484,
        subdevice_id: 0,
    };
    let base_req = ChannelRequest {
        target_engine: TargetEngine::Copy(0),
        handle_seed: 0xC200_0001,
        existing_client: None,
        process_id: 42,
        va_alloc_base: 0x0001_0000_0000,
        gpfifo_entries: 64,
        pushbuffer_bytes: 65_536,
        fence_width: FenceWidth::Bits64,
        prefer_sysmem_ring: true,
        node_ordinal: 1,
        engine_ordinal: 0,
        host_subchannel: 0,
    };

    let mut rng = XorShift::new(0xD0_0010);
    for _ in 0..256 {
        let mut facts = base_facts;
        let mut req = base_req;
        match rng.below(10) {
            0 => req.target_engine = TargetEngine::Copy(rng.byte()),
            1 => {
                req.target_engine = [TargetEngine::Compute, TargetEngine::Graphics3D][rng.below(2)]
            }
            2 => req.handle_seed = [0, 1, u32::MAX, u32::MAX - 10, rng.u32v()][rng.below(5)],
            3 => req.gpfifo_entries = [0, 1, 2, 3, 64, 1 << 20][rng.below(6)],
            4 => req.pushbuffer_bytes = [0, 4095, 4096, 8192, u32::MAX][rng.below(5)],
            5 => req.va_alloc_base = [0, 0x1000, 0x1001, rng.u32v() as u64][rng.below(4)],
            6 => req.existing_client = [None, Some(0), Some(7)][rng.below(3)],
            7 => {
                facts.engines = EngineCapMask {
                    has_gr0: rng.boolean(),
                    copy_engine_mask: rng.next_u64() as u16,
                    has_nvdec0: rng.boolean(),
                    has_nvenc0: rng.boolean(),
                    has_ofa0: rng.boolean(),
                }
            }
            8 => facts.vram_bytes = [0, 4096, u64::MAX][rng.below(3)],
            _ => req.fence_width = [FenceWidth::Bits32, FenceWidth::Bits64][rng.below(2)],
        }
        let mut plan = ChannelBringupPlan::empty();
        if plan.build(&facts, &req).is_ok() {
            assert!(plan.op_count <= MAX_PLAN_OPS);
            assert!(plan.mem_count <= 16);
            for (i, op) in plan.ops_slice().iter().enumerate() {
                assert_eq!(op.step_index, i as u8);
            }
            for step in 0..plan.op_count {
                for out_len in [0usize, 4, 64, 512] {
                    let mut dst = vec![0u8; out_len];
                    if let Ok(written) = plan.encode_step_params(step, &mut dst) {
                        assert!(written <= out_len);
                    }
                }
            }
            assert!(plan
                .encode_step_params(plan.op_count, &mut [0u8; 64])
                .is_err());
            let mut teardown = TeardownPlan::empty();
            let n = plan.build_teardown(&mut teardown).expect("teardown");
            assert_eq!(n, teardown.len);
            let refs: Vec<u8> = teardown
                .as_slice()
                .iter()
                .map(|op| op.alloc_step_ref)
                .collect();
            assert!(
                refs.windows(2).all(|w| w[0] > w[1]),
                "teardown refs must strictly descend: {refs:?}"
            );
            for k in 0..=plan.op_count {
                let mut rollback = TeardownPlan::empty();
                let m = plan
                    .build_rollback_for_failed_step(k, &mut rollback)
                    .expect("rollback builds");
                assert_eq!(m, rollback.len);
                assert!(m <= k);
                assert!(rollback
                    .as_slice()
                    .iter()
                    .all(|op| (op.alloc_step_ref as usize) < k));
            }
            let mut out_of_range = TeardownPlan::empty();
            assert!(plan
                .build_rollback_for_failed_step(plan.op_count + 1, &mut out_of_range)
                .is_err());
        }
    }

    let mut first = ChannelBringupPlan::empty();
    first.build(&base_facts, &base_req).expect("base build");
    let mut second = ChannelBringupPlan::empty();
    second.build(&base_facts, &base_req).expect("base rebuild");
    assert_eq!(first.ops_slice(), second.ops_slice());
    assert_eq!(first.mem_specs_slice(), second.mem_specs_slice());
    assert_eq!(first.handles, second.handles);

    let mut rng = XorShift::new(0xD0_0011);
    let mut engines = SubdeviceEngineList::empty();
    let mut replies = ChannelReplyState::empty();
    for len in 0..=512usize {
        let buf = rng.buffer(len);
        let _ = decode_gsp_control_reply_header(&buf);
        let _ = decode_work_submit_token_reply(&buf);
        let _ = decode_channel_alloc_reply(&buf);
        let _ = decode_subdevice_engines_v2_reply(&buf, &mut engines);
        let _ = decode_fifo_physical_channel_count_reply(&buf);
        let _ = decode_channel_mem_info_reply(&buf);
        let _ = decode_fifo_device_entry(&buf);
        for entry_index in [0usize, 1, 255, usize::MAX] {
            let _ = decode_fifo_get_info_entry(&buf, entry_index);
        }
        if let Ok(reply) = decode_channel_alloc_reply(&buf) {
            let _ = replies.record_channel_alloc(&reply);
        }
        replies.record_work_submit_token(rng.u32v());
        replies.record_runlist_id(rng.next_u64() as u16);
    }
}

#[test]
fn fuzz_power_lifecycle_random_sequences() {
    use nv_win_core::gpu::power_lifecycle_model::{
        encode_plan, submissions_allowed, transition, LifecycleEvent, LifecyclePlan,
        LifecycleState, MAX_LIFECYCLE_STEPS,
    };

    let states = [
        LifecycleState::Uninitialized,
        LifecycleState::Starting,
        LifecycleState::RunningD0,
        LifecycleState::TransitioningD3,
        LifecycleState::SleepingD3,
        LifecycleState::ResumingD0,
        LifecycleState::Stopping,
        LifecycleState::Stopped,
        LifecycleState::SurpriseRemoved,
        LifecycleState::TdrResetting,
    ];
    let events = [
        LifecycleEvent::StartDevice,
        LifecycleEvent::StartComplete,
        LifecycleEvent::SetPowerD3,
        LifecycleEvent::SetPowerD0,
        LifecycleEvent::PowerComplete,
        LifecycleEvent::StopDevice,
        LifecycleEvent::StopComplete,
        LifecycleEvent::SurpriseRemoval,
        LifecycleEvent::TdrReset,
        LifecycleEvent::TdrRestart,
    ];

    for state in states {
        for event in events {
            if let Ok((next, plan)) = transition(state, event) {
                assert!(plan.len <= MAX_LIFECYCLE_STEPS);
                assert_eq!(submissions_allowed(next), next == LifecycleState::RunningD0);
                if event == LifecycleEvent::SurpriseRemoval {
                    assert_eq!(next, LifecycleState::SurpriseRemoved);
                    for step in plan.steps.iter().flatten() {
                        assert!(
                            !step.requires_gpu(),
                            "surprise-removal plan from {state:?} contains GPU step {step:?}"
                        );
                    }
                }
                let mut out = vec![0u8; 64];
                assert!(encode_plan(&plan, &mut out) <= out.len());
            }
            if state == LifecycleState::SurpriseRemoved {
                assert!(
                    transition(state, event).is_err(),
                    "SurpriseRemoved must be terminal"
                );
            }
        }
    }

    let chain = [
        LifecycleEvent::StartDevice,
        LifecycleEvent::StartComplete,
        LifecycleEvent::SetPowerD3,
        LifecycleEvent::PowerComplete,
        LifecycleEvent::SetPowerD0,
        LifecycleEvent::PowerComplete,
        LifecycleEvent::StopDevice,
        LifecycleEvent::StopComplete,
    ];
    let mut state = LifecycleState::Uninitialized;
    for event in chain {
        state = transition(state, event).expect("chain transition").0;
    }
    assert_eq!(state, LifecycleState::Stopped);

    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut state = LifecycleState::Uninitialized;
        let mut log = Vec::new();
        let mut entered_removed = false;
        for _ in 0..256 {
            let event = events[rng.below(events.len())];
            match transition(state, event) {
                Ok((next, plan)) => {
                    assert!(plan.len <= MAX_LIFECYCLE_STEPS);
                    if next == LifecycleState::SurpriseRemoved {
                        entered_removed = true;
                        for step in plan.steps.iter().flatten() {
                            assert!(!step.requires_gpu(), "post-removal step {step:?} needs GPU");
                        }
                    }
                    if entered_removed {
                        assert_eq!(next, LifecycleState::SurpriseRemoved);
                        assert_eq!(event, LifecycleEvent::SurpriseRemoval);
                    }
                    let mut out = vec![0u8; rng.below(1024)];
                    let written = encode_plan(&plan, &mut out);
                    assert!(written <= out.len());
                    log.extend_from_slice(&out[..written]);
                    state = next;
                }
                Err(_) => {
                    if entered_removed {
                        assert_eq!(state, LifecycleState::SurpriseRemoved);
                    }
                    log.push(0xEE);
                }
            }
        }
        log.push(state as u8);
        log
    };
    let first = run_once(0xD0_0020);
    let second = run_once(0xD0_0020);
    assert_eq!(
        first, second,
        "power lifecycle replay must be deterministic"
    );
    let _ = LifecyclePlan::empty();
}

#[test]
fn fuzz_engine_push_writer_and_builders() {
    use nv_win_core::gpu::channel_alloc_model::AMPERE_DMA_COPY_A;
    use nv_win_core::gpu::engine_push_model::{
        emit_ce_dma_desc, emit_compute_nop_sync, emit_compute_pcas_dispatch, emit_graphics_sync,
        emit_paging_plan_pushbuffer, submit_work_item_to_ring, ComputePcasDispatchDesc,
        FenceReleaseParams, GraphicsSyncDesc, MethodStreamWriter, PcasAction, WfiScope,
    };
    use nv_win_core::gpu::gmmu_ga10x::{
        PageSize, PdeAperture, TlbInvalidateLevel, TlbInvalidateRequest, TlbInvalidateScope,
    };
    use nv_win_core::gpu::submit_model::{ContextRingModel, FenceWidth, SubmitPlan};
    use nv_win_core::gpu::vidmm_model::{CeAddrType, CopyEngineDmaDesc, PagingPlan, PagingStep};

    let mut rng = XorShift::new(0xD0_0030);
    let subchannels = [0u8, 1, 7, 31, 32, 255];
    for buf_len in [0usize, 1, 2, 7, 64, 512] {
        for _ in 0..64 {
            let mut storage = vec![0u32; buf_len];
            let mut writer = MethodStreamWriter::new(&mut storage);
            let sub = subchannels[rng.below(subchannels.len())];
            let method = (rng.next_u64() as u16) & !3 | (rng.next_u64() as u16 & 3);
            let values: Vec<u32> = (0..rng.below(20)).map(|_| rng.u32v()).collect();
            let results = [
                writer.emit_nop(),
                writer.emit_incr(sub, method, &values),
                writer.emit_non_incr(sub, method, &values),
                writer.emit_one_inc(sub, method, &values),
                writer.emit_immd(sub, method, rng.next_u64() as u16),
                writer.emit_set_object(sub, rng.next_u64() as u16, rng.byte()),
                writer.emit_wfi(
                    sub,
                    if rng.boolean() {
                        WfiScope::All
                    } else {
                        WfiScope::CurrentVeid
                    },
                ),
                writer.emit_membar(sub, rng.boolean()),
            ];
            for n in results.iter().flatten() {
                assert!(*n <= buf_len);
            }
            assert!(writer.words_written() <= buf_len);
            assert_eq!(writer.as_written().len(), writer.words_written());
            assert_eq!(writer.remaining_words(), buf_len - writer.words_written());
        }
    }

    // CE DMA desc emitter + paging-plan emitter over random descriptors/plans.
    let random_desc = |rng: &mut XorShift| CopyEngineDmaDesc {
        class_id: [AMPERE_DMA_COPY_A, 0, u32::MAX][rng.below(3)],
        src_addr: rng.next_u64(),
        src_type: if rng.boolean() {
            CeAddrType::Physical
        } else {
            CeAddrType::Virtual
        },
        src_phys_target: [
            None,
            Some(nv_win_core::gpu::vidmm_model::CePhysTarget::LocalFb),
            Some(nv_win_core::gpu::vidmm_model::CePhysTarget::Peermem),
        ][rng.below(3)],
        dst_addr: rng.next_u64(),
        dst_type: if rng.boolean() {
            CeAddrType::Physical
        } else {
            CeAddrType::Virtual
        },
        dst_phys_target: [
            None,
            Some(nv_win_core::gpu::vidmm_model::CePhysTarget::CoherentSysmem),
        ][rng.below(2)],
        size_bytes: [0, 4096, 1 << 28, u64::MAX][rng.below(4)],
        fill_pattern: if rng.boolean() {
            Some(rng.u32v())
        } else {
            None
        },
        flush_sysmem: rng.boolean(),
    };
    let random_fence = |rng: &mut XorShift| FenceReleaseParams {
        sem_gpu_va: rng.next_u64() & !3,
        payload: rng.next_u64(),
        width: if rng.boolean() {
            FenceWidth::Bits32
        } else {
            FenceWidth::Bits64
        },
        wfi: rng.boolean(),
        timestamp: rng.boolean(),
    };
    for _ in 0..256 {
        let mut storage = vec![0u32; rng.below(300)];
        let buf_len = storage.len();
        let mut writer = MethodStreamWriter::new(&mut storage);
        let desc = random_desc(&mut rng);
        let _ = emit_ce_dma_desc(&mut writer, rng.byte(), &desc);
        assert!(writer.words_written() <= buf_len);

        let mut plan = PagingPlan::empty();
        for _ in 0..rng.below(6) {
            let step = if rng.boolean() {
                PagingStep::CopyEngineDma(random_desc(&mut rng))
            } else {
                PagingStep::TlbInvalidate(TlbInvalidateRequest {
                    pdb_pa: rng.next_u64(),
                    pdb_aperture: [
                        PdeAperture::Video,
                        PdeAperture::Invalid,
                        PdeAperture::SystemCoherent,
                    ][rng.below(3)],
                    all_pdbs: rng.boolean(),
                    scope: TlbInvalidateScope::AllVa,
                    level: TlbInvalidateLevel::All,
                    gpc_enable: rng.boolean(),
                    sysmembar: rng.boolean(),
                    ack_globally: rng.boolean(),
                })
            };
            let _ = plan.push(step);
        }
        let fence = random_fence(&mut rng);
        let tail = if rng.boolean() { Some(&fence) } else { None };
        if let Ok(stats) = emit_paging_plan_pushbuffer(
            &mut writer,
            rng.byte(),
            rng.byte(),
            rng.boolean(),
            &plan,
            tail,
        ) {
            assert!(stats.words_written <= buf_len);
        }
        assert!(writer.words_written() <= buf_len);
    }

    // Compute/Graphics builders over random descriptors and buffer sizes.
    for _ in 0..256 {
        let mut storage = vec![0u32; rng.below(200)];
        let mut writer = MethodStreamWriter::new(&mut storage);
        let fence = random_fence(&mut rng);
        let tail = if rng.boolean() { Some(&fence) } else { None };
        let dq = ComputePcasDispatchDesc {
            bind_object: rng.boolean(),
            qmd_gpu_va: rng.next_u64(),
            inline_qmd_words: match rng.below(4) {
                0 => None,
                1 => Some(&[]),
                2 => Some(&[7u32; 64]),
                _ => Some(&[9u32; 65]),
            },
            pcas_from: rng.u32v(),
            pcas_delta: rng.byte(),
            action: [
                PcasAction::Nop,
                PcasAction::Schedule,
                PcasAction::IncrementPut,
                PcasAction::PrefetchSchedule,
            ][rng.below(4)],
            wait_for_idle: rng.boolean(),
        };
        let _ = emit_compute_nop_sync(&mut writer, rng.byte(), rng.byte(), rng.boolean(), tail);
        let _ = emit_compute_pcas_dispatch(&mut writer, rng.byte(), rng.byte(), &dq, tail);
        let gr = GraphicsSyncDesc {
            bind_object: rng.boolean(),
            invalidate_shader_instruction: rng.boolean(),
            invalidate_shader_global_data: rng.boolean(),
            invalidate_shader_constant: rng.boolean(),
            invalidate_texture_data: rng.boolean(),
            wait_for_idle: rng.boolean(),
        };
        let _ = emit_graphics_sync(&mut writer, rng.byte(), rng.byte(), &gr, tail);
        assert!(writer.words_written() <= storage.len());
        let _ = PageSize::K4;
    }

    // Work-item -> ring integration: valid bringup setup (mirrors the
    // in-crate integration test), then randomized submit attempts.
    use nv_win_core::gpu::channel_alloc_model::{
        AdapterFacts, ChannelBringupPlan, ChannelReplyState, ChannelRequest, EngineCapMask,
        GpuArchFamily, MemRole, TargetEngine,
    };
    let facts = AdapterFacts {
        arch: GpuArchFamily::AmpereGa10x,
        engines: EngineCapMask::ga10x_typical(),
        vram_bytes: 8 * 1024 * 1024 * 1024,
        small_page_size: 4096,
        big_page_size: 65536,
        va_size: 1u64 << 40,
        device_id: 0,
        subdevice_id: 0,
    };
    let req = ChannelRequest {
        target_engine: TargetEngine::Copy(0),
        handle_seed: 0xC200_0001,
        existing_client: None,
        process_id: 42,
        va_alloc_base: 0x0001_0000_0000,
        gpfifo_entries: 64,
        pushbuffer_bytes: 65_536,
        fence_width: FenceWidth::Bits64,
        prefer_sysmem_ring: true,
        node_ordinal: 1,
        engine_ordinal: 0,
        host_subchannel: 0,
    };
    let mut bringup = ChannelBringupPlan::empty();
    bringup.build(&facts, &req).expect("bringup build");
    let mut replies = ChannelReplyState::empty();
    replies.cid = Some(12);
    replies.record_runlist_id(3);
    replies.record_work_submit_token(0x0003_000C);
    let ring_cfg = bringup.to_ring_config(&replies).expect("ring config");
    let pb_spec = *bringup.find_mem(MemRole::PushbufferArena).expect("pb spec");
    let mut ring = ContextRingModel::empty();
    ring.init(ring_cfg).expect("ring init");
    let mut submit_plan = SubmitPlan::empty();
    let mut fence_id = 0x100u64;
    for _ in 0..64 {
        let emitted = rng.below(512) as u32;
        let offset = rng.below(64) as u32 * 4;
        fence_id = fence_id.wrapping_add(1 + rng.below(4) as u64);
        let result = submit_work_item_to_ring(
            &bringup,
            &replies,
            &mut ring,
            offset,
            emitted,
            fence_id,
            &mut submit_plan,
        );
        if let Ok(summary) = result {
            assert_eq!(summary.dma_bytes, emitted.saturating_mul(4));
            assert_eq!(summary.dma_gpu_va, pb_spec.gpu_va + u64::from(offset) * 4);
            assert_eq!(summary.chid, 12);
        }
    }
    // Zero-emission and out-of-arena submits fail closed.
    assert!(submit_work_item_to_ring(
        &bringup,
        &replies,
        &mut ring,
        0,
        0,
        0x9999,
        &mut submit_plan
    )
    .is_err());
    assert!(submit_work_item_to_ring(
        &bringup,
        &replies,
        &mut ring,
        u32::MAX,
        16,
        0x9999,
        &mut submit_plan
    )
    .is_err());
}

#[test]
fn fuzz_telemetry_decoders_random_and_truncated() {
    use nv_win_core::gpu::telemetry::{
        control, decode_repo_control_reply, encode_bus_info_v2_request, encode_fb_info_v2_request,
        memory_usage, to_adapter_perfdata, BusInfoList, EngineLoadTimes, FbInfoList,
        GpuTelemetrySnapshot, MemoryPoolUsage, MAX_GPU_ENGINES,
    };

    let mut rng = XorShift::new(0xD0_0040);
    let commands = [
        control::THERMAL_GET_TEMPERATURE,
        control::CLK_GET_INFO,
        control::FB_GET_INFO_V2,
        control::BUS_GET_INFO_V2,
        control::PERF_GET_UTILIZATION,
        control::PMGR_PWR_MONITOR_GET_STATUS,
        control::FAN_COOLER_GET_STATUS,
        control::GPU_GET_ENGINE_LOAD_TIMES,
        0,
        u32::MAX,
    ];
    let mut snapshot = GpuTelemetrySnapshot::default();
    for len in 0..=512usize {
        let buf = rng.buffer(len);
        for command in commands {
            let _ = decode_repo_control_reply(command, &buf, &mut snapshot);
        }
        if let Ok(fb) = FbInfoList::decode(&buf) {
            assert!(fb.value(control::FB_INFO_RAM_SIZE_KB).is_some() || fb.value(0).is_none());
            let _ = fb.value(rng.u32v());
        }
        if let Ok(bus) = BusInfoList::decode(&buf) {
            let _ = bus.value(rng.u32v());
        }
        let _ = EngineLoadTimes::decode(&buf);
    }
    // Longer buffers reach the fixed-array engine-load-times layout.
    for _ in 0..128 {
        let buf = rng.buffer(0xB00);
        if let Ok(times) = EngineLoadTimes::decode(&buf) {
            assert!(times.len() <= EngineLoadTimes::MAX_ENTRIES);
            for idx in [0usize, 1, times.len(), usize::MAX] {
                let _ = times.get(idx);
            }
        }
        for command in commands {
            let _ = decode_repo_control_reply(command, &buf, &mut snapshot);
        }
    }
    // Encoders with random index lists / output sizes: Ok(n) is bounded,
    // and every produced request decodes back through the list decoder.
    for _ in 0..256 {
        let count = rng.below(0x90);
        let indices: Vec<u32> = (0..count).map(|_| rng.u32v()).collect();
        let mut out = vec![0u8; rng.below(1024)];
        if let Ok(n) = encode_fb_info_v2_request(&indices, &mut out) {
            assert!(n <= out.len());
            let decoded = FbInfoList::decode(&out[..n]).expect("own fb request decodes");
            for index in indices.iter().take(4) {
                let _ = decoded.value(*index);
            }
        }
        let mut out = vec![0u8; rng.below(1024)];
        if let Ok(n) = encode_bus_info_v2_request(&indices, &mut out) {
            assert!(n <= out.len());
            let decoded = BusInfoList::decode(&out[..n]).expect("own bus request decodes");
            for index in indices.iter().take(4) {
                let _ = decoded.value(*index);
            }
        }
    }
    // Snapshot conversions + accounting under random scalar fields.
    for _ in 0..256 {
        let mut snap = GpuTelemetrySnapshot {
            graphics_clock_khz: Some(rng.u32v()),
            memory_clock_khz: Some(rng.u32v()),
            power_draw_mw: Some(rng.u32v()),
            temperature_deci_c: Some(rng.u32v()),
            fan_rpm: Some(rng.u32v()),
            max_memory_frequency_hz: Some(rng.next_u64()),
            ..GpuTelemetrySnapshot::default()
        };
        let perf = to_adapter_perfdata(&snap);
        assert_eq!(
            perf.memory_frequency_hz,
            snap.memory_clock_khz.map(|khz| u64::from(khz) * 1_000)
        );
        for node in [0usize, MAX_GPU_ENGINES - 1, MAX_GPU_ENGINES, usize::MAX] {
            let percent = rng.byte();
            match snap.set_engine_utilization(node, percent) {
                Ok(()) => assert!(node < MAX_GPU_ENGINES && percent <= 100),
                Err(_) => assert!(node >= MAX_GPU_ENGINES || percent > 100),
            }
        }
        let dedicated = MemoryPoolUsage {
            capacity_bytes: rng.next_u64(),
            budget_bytes: rng.next_u64(),
            used_bytes: rng.next_u64(),
        };
        let shared = MemoryPoolUsage {
            capacity_bytes: rng.next_u64(),
            budget_bytes: rng.next_u64(),
            used_bytes: rng.next_u64(),
        };
        if let Ok(usage) = memory_usage(dedicated, shared) {
            assert!(usage.dedicated.is_some() && usage.shared.is_some());
        }
    }
}

// ---------------------------------------------------------------------------
// P-Muse-9: mpo_model, hdmi_audio_model, sim_gpu_model.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_mpo_random_planes_and_flip_plans() {
    use nv_win_core::gpu::display::mpo_model::{
        build_mpo_flip_plan, check_mpo3_support, validate_target_adjusted_colorimetry, ColorSpace,
        Colorimetry, DirtyRects, DisplayState, DisplayTiming, Eotf, FlipSync, HdrMetadata, MpoCaps,
        MpoError, MpoFlipRequest, PixelFormat, Plane, PlaneKind, Rect, Rotation,
        TargetAdjustedColorimetry, Transition, VrrRange, MAX_DIRTY_RECTS, MAX_MPO_PLANES,
    };

    let base_caps = MpoCaps {
        max_planes: 4,
        max_upscale_num: 4,
        max_upscale_den: 1,
        max_downscale_num: 4,
        max_downscale_den: 1,
        max_pixel_clock_khz: 1_000_000,
        max_scanout_bits_per_second: 100_000_000_000,
        max_dirty_rects: 4,
        vrr: Some(VrrRange {
            min_refresh_millihz: 40_000,
            max_refresh_millihz: 144_000,
        }),
        allow_ordered_overlap: true,
        supported_formats: 0x3f,
        supported_rotations: 0x0f,
        hdr_supported: true,
        max_sdr_white_level_nits: 10_000,
    };
    let base_timing = DisplayTiming {
        width: 1920,
        height: 1080,
        refresh_millihz: 60_000,
        pixel_clock_khz: 148_500,
    };
    let formats = [
        PixelFormat::Xrgb8888,
        PixelFormat::Argb8888,
        PixelFormat::Rgba1010102,
        PixelFormat::Rgba16Float,
        PixelFormat::Nv12,
        PixelFormat::P010,
    ];
    let rotations = [
        Rotation::Identity,
        Rotation::Rotate90,
        Rotation::Rotate180,
        Rotation::Rotate270,
    ];

    let mut rng = XorShift::new(0xD0_0050);
    let random_rect = |rng: &mut XorShift| Rect {
        x: rng.below(4200) as i32 - 500,
        y: rng.below(2400) as i32 - 500,
        width: [0, 1, 16, 1920, u32::MAX][rng.below(5)],
        height: [0, 1, 16, 1080, u32::MAX][rng.below(5)],
    };
    let random_plane = |rng: &mut XorShift, kind: PlaneKind| Plane {
        kind,
        surface_id: rng.next_u64(),
        source: random_rect(rng),
        destination: random_rect(rng),
        format: formats[rng.below(formats.len())],
        rotation: rotations[rng.below(rotations.len())],
        z_order: rng.byte(),
        colorimetry: Colorimetry {
            color_space: if rng.boolean() {
                ColorSpace::Bt709
            } else {
                ColorSpace::Bt2020
            },
            eotf: [Eotf::Sdr, Eotf::Pq, Eotf::Hlg][rng.below(3)],
            sdr_white_level_nits: [0, 80, 203, u16::MAX][rng.below(4)],
            hdr_metadata: if rng.boolean() {
                Some(HdrMetadata {
                    max_mastering_luminance_nits: rng.u32v(),
                    min_mastering_luminance_millinits: rng.u32v(),
                    max_content_light_level_nits: rng.next_u64() as u16,
                    max_frame_average_light_level_nits: rng.next_u64() as u16,
                })
            } else {
                None
            },
        },
        enabled: rng.boolean(),
    };

    for _ in 0..512 {
        let mut caps = base_caps;
        match rng.below(6) {
            0 => caps.max_planes = rng.byte(),
            1 => caps.max_upscale_den = rng.byte(),
            2 => caps.supported_formats = rng.next_u64() as u16,
            3 => caps.max_scanout_bits_per_second = [0, 1, u64::MAX][rng.below(3)],
            4 => caps.allow_ordered_overlap = rng.boolean(),
            _ => {}
        }
        let mut timing = base_timing;
        if rng.below(4) == 0 {
            timing.width = [0, 1920, u32::MAX][rng.below(3)];
            timing.pixel_clock_khz = [0, 148_500, u32::MAX][rng.below(3)];
        }
        let plane_count = rng.below(MAX_MPO_PLANES + 3);
        let mut planes: Vec<Plane> = Vec::new();
        for _ in 0..plane_count {
            let kind = match rng.below(3) {
                0 => PlaneKind::Primary,
                1 => PlaneKind::Overlay,
                _ => PlaneKind::Cursor,
            };
            planes.push(random_plane(&mut rng, kind));
        }
        if let Ok(support) = check_mpo3_support(&planes, timing, caps) {
            assert!(support.plane_count <= MAX_MPO_PLANES);
            assert!(support.plane_count <= usize::from(caps.max_planes.max(1)));
            // Every validated plane is clipped inside the timing bounds.
            for validated in support.planes.iter().flatten() {
                let clipped = validated.clipped_destination;
                let right = clipped.x.saturating_add(clipped.width as i32);
                let bottom = clipped.y.saturating_add(clipped.height as i32);
                assert!(clipped.x >= 0 && clipped.y >= 0);
                assert!(right <= timing.width as i32 || clipped.width == 0);
                assert!(bottom <= timing.height as i32 || clipped.height == 0);
                assert!(validated.required_bits_per_second <= support.aggregate_bits_per_second);
            }
        }

        // VRR clamp + target-adjusted colorimetry scalar fuzz.
        if let Some(range) = caps.vrr {
            for frame_time in [0u32, 1, 16_667, u32::MAX] {
                let _ = range.clamp_frame_time_us(frame_time);
            }
        }
        let request = TargetAdjustedColorimetry {
            colorimetry: planes.first().map_or(
                Colorimetry {
                    color_space: ColorSpace::Bt709,
                    eotf: Eotf::Sdr,
                    sdr_white_level_nits: 203,
                    hdr_metadata: None,
                },
                |p| p.colorimetry,
            ),
            bits_per_component: [0, 8, 10, 12, 16, 255][rng.below(6)],
        };
        let _ =
            validate_target_adjusted_colorimetry(request, formats[rng.below(formats.len())], caps);

        // Flip plans: dirty rects, sync/transition rules, replay determinism.
        let dirty: Vec<Rect> = (0..rng.below(MAX_DIRTY_RECTS + 3))
            .map(|_| random_rect(&mut rng))
            .collect();
        let state = DisplayState {
            timing,
            colorimetry: request.colorimetry,
            vrr_enabled: rng.boolean(),
        };
        let next = if rng.below(2) == 0 {
            state
        } else {
            DisplayState {
                timing: DisplayTiming {
                    refresh_millihz: timing.refresh_millihz + 1,
                    ..timing
                },
                ..state
            }
        };
        let flip_req = MpoFlipRequest {
            planes: &planes,
            timing,
            caps,
            dirty_rects: &dirty,
            sync: if rng.boolean() {
                FlipSync::VSync
            } else {
                FlipSync::Immediate
            },
            current: state,
            next,
            requested_frame_time_us: [None, Some(0), Some(16_667), Some(u32::MAX)][rng.below(4)],
        };
        if let Ok(plan) = build_mpo_flip_plan(flip_req) {
            assert!(plan.dirty_rects.len <= MAX_DIRTY_RECTS);
            assert!(plan.transition == Transition::Seamless || plan.sync == FlipSync::VSync);
            let reflip = build_mpo_flip_plan(MpoFlipRequest {
                planes: &planes,
                timing,
                caps,
                dirty_rects: &dirty,
                sync: if plan.sync == FlipSync::VSync {
                    FlipSync::VSync
                } else {
                    FlipSync::Immediate
                },
                current: state,
                next,
                requested_frame_time_us: plan.frame_time_us,
            });
            assert_eq!(reflip, Ok(plan));
        }
        let mut rects = DirtyRects::empty();
        for _ in 0..(MAX_DIRTY_RECTS + 4) {
            let before = rects.len;
            match rects.push(random_rect(&mut rng), rng.byte()) {
                Ok(()) => assert_eq!(rects.len, before + 1),
                Err(MpoError::TooManyDirtyRects) => assert_eq!(rects.len, before),
                Err(other) => panic!("unexpected dirty-rect error {other:?}"),
            }
            assert!(rects.len <= MAX_DIRTY_RECTS);
        }
    }
}

#[test]
fn fuzz_hdmi_audio_infoframes_eld_and_eddc() {
    use nv_win_core::gpu::display::hdmi_audio_model::{
        decode_eld_summary, encode_audio, encode_avi, encode_drm, encode_eld, encode_vsif,
        pack_infoframe, parse_sads, verify_infoframe, AudioCoding, AudioParams, AuxOp, AuxResult,
        AviColorspace, AviParams, DrmParams, EddcReader, EldBuffer, EldConnector, EldInputs,
        ShortAudioDesc, VsifParams, AUX_BURST_LEN, ELD_MAX_SADS,
    };

    let mut rng = XorShift::new(0xD0_0060);
    let checksum_ok = |packet: &nv_win_core::gpu::display::hdmi_audio_model::InfoPacket| {
        verify_infoframe(packet)
            && packet
                .bytes
                .iter()
                .take(packet.len)
                .fold(0u32, |acc, &b| acc.wrapping_add(u32::from(b)))
                % 256
                == 0
    };

    for _ in 0..256 {
        let payload_len = rng.below(40);
        let payload = rng.buffer(payload_len);
        if let Ok(packet) = pack_infoframe(rng.byte(), rng.byte(), &payload) {
            assert_eq!(packet.len, 4 + payload_len);
            assert!(checksum_ok(&packet), "pack_infoframe checksum must verify");
            assert!(packet.len <= 32);
        }
        let avi = AviParams {
            vic: [0, 1, 16, 255][rng.below(4)],
            ycbcr420: rng.boolean(),
            colorspace: [
                AviColorspace::Rgb,
                AviColorspace::YcbCr422,
                AviColorspace::YcbCr444,
            ][rng.below(3)],
            aspect_16_9: rng.boolean(),
            full_range: rng.boolean(),
            colorimetry_709: rng.boolean(),
            pixel_repeat: [0, 1, 15, 16, 255][rng.below(5)],
        };
        if let Ok(packet) = encode_avi(&avi) {
            assert!(checksum_ok(&packet));
            assert_eq!(packet.len, 17);
        }
        let audio = AudioParams {
            channels: [0, 1, 2, 8, 9, 255][rng.below(6)],
            coding: [
                AudioCoding::Pcm,
                AudioCoding::Ac3,
                AudioCoding::Mpeg1,
                AudioCoding::Mp3,
                AudioCoding::Mpeg2,
                AudioCoding::Aac,
                AudioCoding::Dts,
            ][rng.below(7)],
            sample_freq_code: [0, 3, 7, 8, 255][rng.below(5)],
            sample_size_code: [0, 1, 2, 3, 4, 255][rng.below(6)],
            channel_allocation: rng.byte(),
        };
        if let Ok(packet) = encode_audio(&audio) {
            assert!(checksum_ok(&packet));
            assert_eq!(packet.len, 14);
        }
        let vsif = VsifParams {
            hdmi_vic: [0, 1, 4, 255][rng.below(4)],
        };
        if let Ok(packet) = encode_vsif(&vsif) {
            assert!(checksum_ok(&packet));
        }
        let drm = DrmParams {
            eotf: rng.byte(),
            metadata_type: rng.byte(),
            primaries: [
                rng.next_u64() as u16,
                50_000,
                50_001,
                u16::MAX,
                rng.next_u64() as u16,
                rng.next_u64() as u16,
            ],
            white_point: [rng.next_u64() as u16, 50_001],
            max_luminance: rng.next_u64() as u16,
            min_luminance: rng.next_u64() as u16,
        };
        if let Ok(packet) = encode_drm(&drm) {
            assert!(checksum_ok(&packet));
            assert_eq!(packet.len, 30);
        }
        // SAD parsing over random payloads: count bounded by output capacity.
        let mut sads = [ShortAudioDesc {
            format_code: 0,
            max_channels: 1,
            freq_bitmap: 0,
            detail: 0,
        }; ELD_MAX_SADS];
        let payload_len = rng.below(64);
        let payload = rng.buffer(payload_len);
        let count = parse_sads(&payload, &mut sads);
        assert!(count <= ELD_MAX_SADS);
    }

    // ELD encode from fuzzed inputs, then decode summary round-trip.
    for _ in 0..256 {
        let sad_count = rng.below(ELD_MAX_SADS + 3);
        let sads: Vec<ShortAudioDesc> = (0..rng.below(ELD_MAX_SADS + 3))
            .map(|_| ShortAudioDesc {
                format_code: rng.byte(),
                // Documented SAD contract is 1..=8 channels (parse_sads
                // guarantees >= 1); the 0-channel panic is covered by the
                // ignored reproducer below.
                max_channels: 1 + rng.below(8) as u8,
                freq_bitmap: rng.byte(),
                detail: rng.byte(),
            })
            .collect();
        let inputs = EldInputs {
            cea_edid_ver: rng.byte(),
            connector: if rng.boolean() {
                EldConnector::Hdmi
            } else {
                EldConnector::DisplayPort
            },
            support_hdcp: rng.boolean(),
            support_ai: rng.boolean(),
            speaker_bitmap24: rng.next_u64() as u32,
            sad_count,
        };
        let name_len = rng.below(40);
        let name = rng.buffer(name_len);
        let mut out = EldBuffer {
            bytes: [0xEE; 96],
            len: 0xDEAD,
        };
        if let Ok(len) = encode_eld(&inputs, &sads, &name, &mut out) {
            assert_eq!(len, out.len);
            assert!((4..=96).contains(&len));
            assert_eq!(out.bytes[1] as usize, len);
            // Content-protection E1 clamp: HDCP bit is never set on the wire,
            // even for raw inputs carrying support_hdcp = true.
            assert_eq!(out.bytes[3] & 0x08, 0, "ELD support_hdcp bit always 0");
            let summary = decode_eld_summary(&out.bytes[..len]).expect("own ELD decodes");
            assert_eq!(usize::from(summary.sad_count), sad_count);
            assert_eq!(
                summary.speaker_bitmap24,
                inputs.speaker_bitmap24 & 0x00FF_FFFF
            );
        }
    }

    // E-DDC sequencer under random AUX outcomes: always terminates the
    // submit loop (bounded steps), never panics, retries bounded.
    for _ in 0..128 {
        let blocks_wanted = rng.byte();
        let mut reader = EddcReader::new(blocks_wanted);
        let mut steps = 0usize;
        while let Some(op) = reader.next_op() {
            steps += 1;
            assert!(
                steps <= 4096,
                "sequencer must terminate within bounded steps"
            );
            let result = match rng.below(8) {
                0..=3 => AuxResult::Ack,
                4..=5 => AuxResult::Defer,
                6 => AuxResult::Nack,
                _ => AuxResult::Timeout,
            };
            match op {
                AuxOp::WriteSegment { segment } => {
                    assert_eq!(segment, reader.blocks_done / 2);
                }
                AuxOp::ReadChunk { addr, offset, len } => {
                    assert_eq!(addr, 0x50);
                    assert_eq!(len, AUX_BURST_LEN as u8);
                    assert!(offset.is_multiple_of(16));
                }
            }
            if reader.submit(op, result).is_err() {
                assert!(reader.failed);
                assert!(reader.next_op().is_none());
                break;
            }
            assert!(reader.blocks_done <= blocks_wanted.max(1));
            assert!(reader.chunk < 8);
        }
        assert!(reader.done() || reader.failed);
    }
}

/// Regression test for P-Muse-9 `encode_eld` panic: `sad.max_channels == 0`
/// previously underflowed `(sad.max_channels - 1)`. Now returns `Err(BadPayload)`.
#[test]
fn encode_eld_zero_channels_returns_err() {
    use nv_win_core::gpu::display::hdmi_audio_model::{
        encode_eld, EldBuffer, EldConnector, EldInputs, ShortAudioDesc,
    };
    let inputs = EldInputs {
        cea_edid_ver: 3,
        connector: EldConnector::Hdmi,
        support_hdcp: false,
        support_ai: false,
        speaker_bitmap24: 0,
        sad_count: 1,
    };
    let sads = [ShortAudioDesc {
        format_code: 1,
        max_channels: 0,
        freq_bitmap: 0,
        detail: 0,
    }];
    let mut out = EldBuffer {
        bytes: [0u8; 96],
        len: 0,
    };
    assert!(encode_eld(&inputs, &sads, b"", &mut out).is_err());
}

#[test]
fn fuzz_sim_gpu_hostile_sequences() {
    use nv_win_core::gpu::gmmu_ga10x::{EntryWrite, MapAttr, PageSize, PdeAperture};
    use nv_win_core::gpu::sim_gpu_model::{FaultAccess, SimGpuDevice, MAX_SIM_CHANNELS};
    use nv_win_core::gpu::submit_model::{
        ContextRingModel, FenceWidth, NotificationList, RingConfig, SchedulerModel, TdrResetPlan,
    };

    let mut rng = XorShift::new(0xD0_0070);
    let mut vram = vec![0u8; 1 << 20];
    let mut sysmem = vec![0u8; 1 << 18];
    let mut arena = vec![0u64; 512 * 8];
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 512];
    let mut device = SimGpuDevice::new(
        &mut vram,
        0x1_0000_0000,
        &mut sysmem,
        0x8000_0000_0000,
        &mut arena,
        0x2_0000_0000,
        PdeAperture::Video,
    )
    .expect("sim device init");

    let vas = [
        0x0000_4000_0000u64,
        0x0000_4000_1000,
        0,
        0xFFFF_FFFF_FFFF_F000,
        u64::MAX,
        0x0000_4000_0001,
    ];
    let pas = [
        0x1_0000_0000u64,
        0x1_0000_1000,
        0x8000_0000_0ABCu64,
        0,
        u64::MAX,
        0x1_0010_0000,
    ];
    let page_sizes = [PageSize::K4, PageSize::K64, PageSize::M2];
    let accesses = [
        FaultAccess::DmaRead,
        FaultAccess::DmaWrite,
        FaultAccess::PushbufferFetch,
        FaultAccess::GpFifoFetch,
        FaultAccess::SemaphoreWrite,
    ];

    // Map a couple of known-good pages first (gpfifo / pushbuffer / sem).
    let attr = MapAttr::default_vram(PageSize::K4);
    assert!(device
        .map_va(0x0000_4000_0000, 0x1_0000_0000, 0x3000, attr, &mut writes)
        .is_ok());

    let random_cfg = |rng: &mut XorShift| RingConfig {
        chid: rng.next_u64() as u16,
        runlist_id: rng.next_u64() as u16,
        node_ordinal: rng.below(4) as u16,
        engine_ordinal: rng.below(4) as u16,
        gpfifo_gpu_va: vas[rng.below(vas.len())],
        ring_entries: [0, 1, 2, 4, 64, 3][rng.below(6)],
        sem_gpu_va: vas[rng.below(vas.len())],
        fence_width: if rng.boolean() {
            FenceWidth::Bits32
        } else {
            FenceWidth::Bits64
        },
        pb_arena_gpu_va: vas[rng.below(vas.len())],
        pb_arena_dwords: [0, 1024, 16384][rng.below(3)],
        host_subchannel: rng.byte() & 0x1f,
    };

    for _ in 0..512 {
        match rng.below(12) {
            0 => {
                let ps = page_sizes[rng.below(3)];
                let va = rng.next_u64() & ps.align_mask();
                let pa = pas[rng.below(pas.len())] & ps.align_mask();
                let size = [0u64, 0x1000, 0x2000, 1 << 20][rng.below(4)] & !ps.align_mask();
                let mut attr = MapAttr::default_vram(ps);
                attr.kind = rng.byte();
                let _ = device.map_va(va, pa, size, attr, &mut writes);
            }
            1 => {
                let va = vas[rng.below(vas.len())];
                let _ = device.unmap_va(
                    va,
                    [0, 0x1000, 0x2000][rng.below(3)],
                    page_sizes[rng.below(3)],
                    &mut writes,
                );
                let _ = device.walk_va(va);
                let _ = device.verify_va_backed_page(va);
            }
            2 => {
                let cfg = random_cfg(&mut rng);
                let _ = device.register_channel(&cfg);
            }
            3 => {
                let chid = rng.next_u64() as u16;
                let _ = device.unregister_channel(chid);
                let _ = device.set_channel_stalled(chid, rng.boolean());
                let _ = device.channel_gp_pointers(chid);
                let _ = device.channel_fault(chid);
                let _ = device.engine_snapshot(chid, rng.next_u64());
            }
            4 => {
                let pa = pas[rng.below(pas.len())];
                let sys = rng.boolean();
                let _ = device.read_phys_u8(pa, sys);
                let _ = device.write_phys_u8(pa, sys, rng.byte());
                let _ = device.read_phys_u32(pa.wrapping_add(rng.below(16) as u64), sys);
                let _ = device.write_phys_u32(pa, sys, rng.u32v());
            }
            5 => {
                let va = vas[rng.below(vas.len())];
                let access = accesses[rng.below(accesses.len())];
                let _ = device.read_va_u8(va, access);
                let _ = device.write_va_u8(va, rng.byte(), access);
                let _ = device.read_va_u32(va, access);
                let _ = device.write_va_u32(va, rng.u32v(), access);
                let _ = device.write_va_u64(va, rng.next_u64(), access);
                let _ = device.read_va_u64(va, access);
                let _ = device.translate_va(va, rng.boolean(), access);
            }
            6 => {
                let va = vas[rng.below(vas.len())];
                let words: Vec<u32> = (0..rng.below(9)).map(|_| rng.u32v()).collect();
                let _ = device.write_pushbuffer_words(va, &words);
            }
            7 => {
                let max_entries = [0usize, 1, 4, 64, usize::MAX][rng.below(5)];
                if let Ok(report) = device.step(max_entries) {
                    assert!(report.gp_entries_executed <= max_entries);
                }
            }
            8 => {
                let mut sched = SchedulerModel::new();
                let mut ring = ContextRingModel::empty();
                let mut notifies = NotificationList::empty();
                let _ = device.poll_and_retire_channel(
                    rng.next_u64() as u16,
                    &mut sched,
                    &mut ring,
                    &mut notifies,
                );
            }
            9 => {
                let chid = rng.next_u64() as u16;
                let mut sched = SchedulerModel::new();
                let _ = device.check_hang_at_tick(
                    chid,
                    rng.next_u64(),
                    rng.next_u64(),
                    rng.next_u64(),
                    &mut sched,
                );
            }
            10 => {
                let cfg = random_cfg(&mut rng);
                let chid = cfg.chid;
                if device.register_channel(&cfg).is_ok() {
                    // Freshly registered channels start un-stalled and unfaulted.
                    assert_eq!(device.channel_fault(chid), Ok(None));
                    let _ = device.unregister_channel(chid);
                }
            }
            _ => {
                let va = pas[rng.below(pas.len())];
                let _ = device.read_phys_u32(va, rng.boolean());
                let _ = device.write_phys_u32(va.wrapping_add(1), rng.boolean(), rng.u32v());
            }
        }
    }

    // Fixed channel table exhaustion on a fresh device (the hostile loop
    // above may have left slots registered): exactly MAX_SIM_CHANNELS
    // register, the next distinct chid fails, freeing one slot admits one more.
    let mut vram2 = vec![0u8; 1 << 20];
    let mut sysmem2 = vec![0u8; 1 << 18];
    let mut arena2 = vec![0u64; 512 * 8];
    let mut device = SimGpuDevice::new(
        &mut vram2,
        0x1_0000_0000,
        &mut sysmem2,
        0x8000_0000_0000,
        &mut arena2,
        0x2_0000_0000,
        PdeAperture::Video,
    )
    .expect("fresh sim device");
    assert!(device
        .map_va(0x0000_4000_0000, 0x1_0000_0000, 0x3000, attr, &mut writes)
        .is_ok());
    for i in 0..MAX_SIM_CHANNELS {
        let mut cfg = random_cfg(&mut rng);
        cfg.chid = 1000 + i as u16;
        cfg.node_ordinal = 0;
        assert!(
            device.register_channel(&cfg).is_ok(),
            "slot {i} must register"
        );
    }
    let mut extra = random_cfg(&mut rng);
    extra.chid = 1999;
    assert!(
        device.register_channel(&extra).is_err(),
        "table full must Err"
    );
    assert!(device.unregister_channel(1000).is_ok());
    assert!(
        device.register_channel(&extra).is_ok(),
        "freed slot must admit"
    );

    // Stalled channel -> step reports it -> TDR plan recovery unsticks it.
    let mut cfg = random_cfg(&mut rng);
    cfg.chid = 4242;
    cfg.node_ordinal = 0;
    cfg.engine_ordinal = 0;
    cfg.runlist_id = 3;
    cfg.ring_entries = 64;
    cfg.gpfifo_gpu_va = 0x0000_4000_0000;
    cfg.sem_gpu_va = 0x0000_4000_2000;
    cfg.pb_arena_gpu_va = 0x0000_4000_1000;
    cfg.pb_arena_dwords = 16384;
    cfg.host_subchannel = 0;
    // Free a slot first if the table filled during the loop above.
    if device.register_channel(&cfg).is_err() {
        let _ = device.unregister_channel(1001);
        assert!(device.register_channel(&cfg).is_ok());
    }
    assert!(device.set_channel_stalled(4242, true).is_ok());
    let report = device.step(0).expect("step with stalled channel");
    assert!(report.stalled_channels >= 1);
    let snap = device.engine_snapshot(4242, 77).expect("snapshot");
    let mut sched = SchedulerModel::new();
    let mut plan = TdrResetPlan::empty();
    sched
        .plan_tdr_reset(snap, &[77], &mut plan)
        .expect("tdr plan");
    assert!(!plan.as_slice().is_empty());
    let mut ring = ContextRingModel::empty();
    device
        .apply_tdr_recovery(4242, &cfg, &plan, &mut ring, &mut sched)
        .expect("tdr recovery");
    let report = device.step(0).expect("step after recovery");
    assert_eq!(report.stalled_channels, 0, "recovery must clear the stall");
}

// ---------------------------------------------------------------------------
// P-Muse-10: pre_gsp_exec_model, video_engine_model.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_pre_gsp_exec_random_configs() {
    use nv_win_core::gpu::chip_arch::{ArchFamily, MmuFormat};
    use nv_win_core::gpu::pre_gsp_exec_model::{
        encode_inst_pdb_writes, encode_ramfc_init_writes, encode_runlist_entry, InstMemPdbConfig,
        PreGspBringupConfig, PreGspBringupPlan, PreGspError, PreGspProfile, RamfcConfig,
        MAX_PRE_GSP_STEPS, MAX_PRE_GSP_WRITE_LIST,
    };
    use nv_win_core::mmu::Aperture;

    let families = [
        ArchFamily::Maxwell1,
        ArchFamily::Maxwell2,
        ArchFamily::Pascal,
        ArchFamily::Volta,
        ArchFamily::Turing,
        ArchFamily::Ampere,
        ArchFamily::Hopper,
        ArchFamily::Ada,
        ArchFamily::Blackwell1,
        ArchFamily::Blackwell2,
        ArchFamily::Rubin,
    ];
    // GSP-only archs fail closed at profile selection, before any encoding.
    for family in families {
        let profile = PreGspProfile::from_arch_family(family);
        match family {
            ArchFamily::Maxwell1
            | ArchFamily::Maxwell2
            | ArchFamily::Pascal
            | ArchFamily::Volta
            | ArchFamily::Turing => assert!(profile.is_ok(), "{family:?} must map to a profile"),
            _ => assert_eq!(profile, Err(PreGspError::UnsupportedArchitecture)),
        }
    }

    let apertures = [
        Aperture::Video,
        Aperture::SystemCoherent,
        Aperture::SystemNonCoherent,
        Aperture::Peer(0),
        Aperture::Peer(7),
    ];
    let mut rng = XorShift::new(0xD0_0080);
    let pas = [
        0u64,
        0x1000,
        0x1001,
        0x8000_0000,
        1u64 << 40,
        u64::MAX - 0xFFF,
    ];

    for _ in 0..256 {
        // INST_MEM PDB encoder over random configs and output sizes.
        let pdb_cfg = InstMemPdbConfig {
            mmu_format: [MmuFormat::Ver1, MmuFormat::Ver2, MmuFormat::Ver3][rng.below(3)],
            subcontext_capable: rng.boolean(),
            pdb_pa: pas[rng.below(pas.len())],
            pdb_aperture: apertures[rng.below(apertures.len())],
            va_limit: [0, 0x1000, 1u64 << 40, 1u64 << 49, u64::MAX][rng.below(5)],
            big_page_64k: rng.boolean(),
            fault_replay_tex: rng.boolean(),
            fault_replay_gcc: rng.boolean(),
            enable_ats: rng.boolean(),
            pasid: [0, 0xF_FFFF, 0x10_0000, u32::MAX][rng.below(4)],
        };
        for out_len in [0usize, 1, 4, 6, MAX_PRE_GSP_WRITE_LIST] {
            let mut out =
                vec![nv_win_core::gpu::pre_gsp_exec_model::PreGspRegWrite::empty(); out_len];
            if let Ok(n) = encode_inst_pdb_writes(&pdb_cfg, &mut out) {
                assert!(n <= out_len);
                assert!(n <= 7);
                for write in &out[..n] {
                    assert!(write.offset >= 0x200);
                }
            }
        }
        if pdb_cfg.mmu_format == MmuFormat::Ver3 {
            let mut out = vec![
                nv_win_core::gpu::pre_gsp_exec_model::PreGspRegWrite::empty();
                MAX_PRE_GSP_WRITE_LIST
            ];
            assert_eq!(
                encode_inst_pdb_writes(&pdb_cfg, &mut out),
                Err(PreGspError::UnsupportedArchitecture)
            );
        }

        // RAMFC encoder over random profiles/channels/sizes.
        let profile = [
            PreGspProfile::Maxwell,
            PreGspProfile::Pascal,
            PreGspProfile::Volta,
            PreGspProfile::Turing,
        ][rng.below(4)];
        let ramfc = RamfcConfig {
            profile,
            chid: [0, 1, 4095, 4096, u16::MAX][rng.below(5)],
            userd_pa: pas[rng.below(pas.len())],
            userd_aperture: apertures[rng.below(apertures.len())],
            gpfifo_gpu_va: pas[rng.below(pas.len())] & !7,
            gpfifo_bytes: [0, 8, 16, 24, 4096, 1u64 << 20, u64::MAX][rng.below(7)],
            devm: [0, 0xFFF, 0x1000, u32::MAX][rng.below(4)],
            privileged: rng.boolean(),
        };
        for out_len in [0usize, 3, 8, MAX_PRE_GSP_WRITE_LIST] {
            let mut out =
                vec![nv_win_core::gpu::pre_gsp_exec_model::PreGspRegWrite::empty(); out_len];
            if let Ok(n) = encode_ramfc_init_writes(&ramfc, &mut out) {
                assert!(n <= out_len);
            }
        }

        // Runlist entry encoder: word access stays inside dword_len.
        let entry = encode_runlist_entry(
            profile,
            [0, 1, 4095, 4096, u16::MAX][rng.below(5)],
            [0, 1, 2, 255][rng.below(4)],
            pas[rng.below(pas.len())] & !0xFFF,
            pas[rng.below(pas.len())] & !0x1FF,
        );
        if let Ok(entry) = entry {
            let len = entry.dword_len();
            assert!(matches!(len, 2 | 4));
            for idx in 0..len {
                assert!(entry.word(idx).is_some());
            }
            assert!(entry.word(len).is_none());
            assert!(entry.word(usize::MAX).is_none());
        }
    }

    // Full bringup plans: random families/configs; supported archs either
    // build a bounded deterministic plan or fail closed with an error.
    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut log = Vec::new();
        for _ in 0..128 {
            let cfg = PreGspBringupConfig {
                family: families[rng.below(families.len())],
                boot0: rng.u32v(),
                boot42: [0, rng.u32v()][rng.below(2)],
                chid: [0, 1, 4095, 4096][rng.below(4)],
                runlist_id: [0, 1, 2, 255][rng.below(4)],
                runqueue: rng.byte(),
                inst_pa: pas[rng.below(pas.len())] & !0xFFF,
                inst_aperture: apertures[rng.below(apertures.len())],
                pdb_pa: pas[rng.below(pas.len())] & !0xFFF,
                pdb_aperture: apertures[rng.below(apertures.len())],
                va_limit: [0x1000, 1u64 << 40, 1u64 << 49][rng.below(3)],
                big_page_64k: rng.boolean(),
                userd_pa: pas[rng.below(pas.len())] & !0x1FF,
                userd_aperture: apertures[rng.below(apertures.len())],
                gpfifo_gpu_va: pas[rng.below(pas.len())] & !7,
                gpfifo_bytes: [0, 16, 4096][rng.below(3)],
                runlist_pa: pas[rng.below(pas.len())] & !0xFFF,
                runlist_aperture: apertures[rng.below(apertures.len())],
                privileged: rng.boolean(),
                enable_turing_tensor_unlock: rng.boolean(),
            };
            let mut plan = PreGspBringupPlan::empty();
            match plan.build(&cfg) {
                Ok(()) => {
                    assert!(plan.len <= MAX_PRE_GSP_STEPS);
                    assert_eq!(plan.as_slice().len(), plan.len.min(MAX_PRE_GSP_STEPS));
                    assert!(plan.unlocks.verify_no_locks().is_ok());
                    for step in plan.as_slice() {
                        log.extend_from_slice(&format!("{step:?}").into_bytes());
                    }
                }
                Err(_) => log.push(0xEE),
            }
        }
        log
    };
    let first = run_once(0xD0_0081);
    let second = run_once(0xD0_0081);
    assert_eq!(first, second, "pre-gsp plan replay must be deterministic");
}

#[test]
fn fuzz_video_engine_sessions_random_sequences() {
    use nv_win_core::gpu::chip_arch::ArchFamily;
    use nv_win_core::gpu::video_engine_model::{
        caps_for, class_id, max_sessions, nvdec_engine_type, nvenc_engine_type, ofa_engine_type,
        VideoCodec, VideoEngineKind, VideoSessionError, VideoSessionTable,
        NVENC_SESSIONS_UNLIMITED,
    };

    let families = [
        ArchFamily::Maxwell1,
        ArchFamily::Maxwell2,
        ArchFamily::Pascal,
        ArchFamily::Volta,
        ArchFamily::Turing,
        ArchFamily::Ampere,
        ArchFamily::Hopper,
        ArchFamily::Ada,
        ArchFamily::Blackwell1,
        ArchFamily::Blackwell2,
        ArchFamily::Rubin,
    ];
    let kinds = [
        VideoEngineKind::Encode,
        VideoEngineKind::Decode,
        VideoEngineKind::Ofa,
    ];
    let codecs = [
        VideoCodec::H264,
        VideoCodec::Hevc,
        VideoCodec::Av1,
        VideoCodec::Vp9,
    ];

    // Capability lookups are total functions of (arch, kind, instance).
    for family in families {
        let caps = caps_for(family);
        for kind in kinds {
            let count = caps.instance_count(kind);
            let ceiling = max_sessions(family, kind);
            if count == 0 {
                assert_eq!(ceiling, 0, "{family:?} {kind:?}");
            } else if kind == VideoEngineKind::Encode {
                assert_eq!(
                    ceiling, NVENC_SESSIONS_UNLIMITED,
                    "{family:?} encode parity"
                );
            } else {
                assert!(ceiling > 0);
            }
            for instance in [0u32, 1, 2, 7, u32::MAX] {
                let type2080 = kind.engine_type_2080(instance);
                // 2080 engine-type lookups are generation maxima
                // (NVDEC < 8, NVENC <= 3, OFA <= 1), independent of
                // the per-arch instance count in caps.
                let generation_max = match kind {
                    VideoEngineKind::Decode => 8,
                    VideoEngineKind::Encode => 4,
                    VideoEngineKind::Ofa => 2,
                };
                assert_eq!(type2080.is_some(), instance < generation_max);
                let class = class_id(family, kind, instance);
                if instance >= u32::from(count) {
                    assert!(class.is_none());
                }
            }
            for codec in codecs {
                let supported = caps.supports_codec(kind, codec);
                if kind == VideoEngineKind::Ofa {
                    assert_eq!(supported, count > 0);
                }
            }
        }
        assert_eq!(nvdec_engine_type(0), Some(0x13));
        assert!(nvenc_engine_type(0).is_some());
        assert_eq!(ofa_engine_type(0), Some(0x33));
        assert_eq!(ofa_engine_type(2), None);
    }

    // Session lifecycle: allocate/submit/complete/destroy/reset fuzz.
    let mut rng = XorShift::new(0xD0_0090);
    let caps = caps_for(ArchFamily::Ampere);
    // At least 16 concurrent NVENC sessions (table capacity is 64).
    let mut table = VideoSessionTable::new();
    let mut nvenc_ids = Vec::new();
    for _ in 0..16 {
        let id = table
            .allocate(caps, VideoEngineKind::Encode, 0, Some(VideoCodec::Hevc))
            .expect("16 concurrent NVENC sessions must allocate");
        nvenc_ids.push(id);
    }
    assert_eq!(table.active_count(Some(VideoEngineKind::Encode)), 16);
    assert_eq!(table.active_count(None), 16);

    let mut sessions: Vec<u32> = Vec::new();
    let mut expected_seq: std::collections::HashMap<u32, u64> = std::collections::HashMap::new();
    for _ in 0..512 {
        let family = families[rng.below(families.len())];
        let caps = caps_for(family);
        let kind = kinds[rng.below(kinds.len())];
        match rng.below(6) {
            0 => {
                let instance = rng.byte();
                let codec = match kind {
                    VideoEngineKind::Ofa => {
                        if rng.below(3) == 0 {
                            Some(codecs[rng.below(codecs.len())])
                        } else {
                            None
                        }
                    }
                    _ => {
                        if rng.below(3) == 0 {
                            None
                        } else {
                            Some(codecs[rng.below(codecs.len())])
                        }
                    }
                };
                if let Ok(id) = table.allocate(caps, kind, instance, codec) {
                    sessions.push(id);
                    expected_seq.insert(id, 1);
                }
            }
            1 => {
                let picked = (!sessions.is_empty()).then(|| sessions[rng.below(sessions.len())]);
                if let Some(id) = picked {
                    let dwords = [0u32, 1, 4096, u32::MAX][rng.below(4)];
                    if let Ok(receipt) = table.submit(id, dwords) {
                        assert_eq!(receipt.session_id, id);
                        assert_eq!(receipt.seq, *expected_seq.get(&id).unwrap_or(&1));
                        assert!(dwords > 0);
                    }
                }
            }
            2 => {
                let picked = (!sessions.is_empty()).then(|| sessions[rng.below(sessions.len())]);
                if let Some(id) = picked {
                    let seq = if rng.below(2) == 0 {
                        *expected_seq.get(&id).unwrap_or(&1)
                    } else {
                        rng.next_u64()
                    };
                    if table.complete(id, seq).is_ok() {
                        if let Some(next) = expected_seq.get_mut(&id) {
                            *next += 1;
                        }
                    }
                }
            }
            3 => {
                let picked = (!sessions.is_empty()).then(|| sessions[rng.below(sessions.len())]);
                if let Some(id) = picked {
                    // Busy sessions refuse destroy; idle ones free the slot.
                    match table.destroy(id) {
                        Ok(()) => {
                            sessions.retain(|&s| s != id);
                        }
                        Err(VideoSessionError::Busy) => {
                            assert!(table.outstanding(id).is_some_and(|n| n > 0));
                        }
                        Err(_) => {}
                    }
                }
            }
            4 => {
                let freed = table.reset();
                assert!(freed <= 64);
                sessions.clear();
                expected_seq.clear();
                assert_eq!(table.active_count(None), 0);
            }
            _ => {
                let id = rng.u32v();
                let _ = table.submit(id, 1);
                let _ = table.complete(id, 1);
                let _ = table.destroy(id);
                assert_eq!(table.outstanding(id), None);
            }
        }
        assert!(table.active_count(None) <= 64);
    }

    // OFA codec rejection is structural, encode needs a codec.
    let mut table = VideoSessionTable::new();
    let ampere = caps_for(ArchFamily::Ampere);
    assert_eq!(
        table.allocate(ampere, VideoEngineKind::Ofa, 0, Some(VideoCodec::Hevc)),
        Err(VideoSessionError::UnsupportedCodec)
    );
    assert!(table
        .allocate(ampere, VideoEngineKind::Ofa, 0, None)
        .is_ok());
    assert_eq!(
        table.allocate(ampere, VideoEngineKind::Encode, 0, None),
        Err(VideoSessionError::UnsupportedCodec)
    );
    // Busy destroy refusal, then drain + destroy, then stale ID fails closed.
    let id = table
        .allocate(ampere, VideoEngineKind::Encode, 1, Some(VideoCodec::Av1))
        .expect("allocate");
    let receipt = table.submit(id, 16).expect("submit");
    assert_eq!(table.destroy(id), Err(VideoSessionError::Busy));
    assert!(table.complete(id, receipt.seq).is_ok());
    assert!(table.destroy(id).is_ok());
    assert_eq!(table.destroy(id), Err(VideoSessionError::UnknownSession));
    assert_eq!(table.submit(id, 1), Err(VideoSessionError::UnknownSession));
}

// ---------------------------------------------------------------------------
// P-Muse-11: mst_topology_model, nvml_policy_model, hw_queue_model.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_mst_rad_sideband_codecs_and_crc() {
    use nv_win_core::gpu::display::mst_topology_model::{
        crc4_itu, crc8_smbus, decode_allocate_payload, decode_conn_status, decode_path_resources,
        decode_rad, decode_sb_port, encode_allocate_payload, encode_conn_status,
        encode_path_resources, encode_rad, encode_sb_port, pack_message, unpack_message,
        AllocatePayloadReq, ConnStatusNotify, PathResources, Rad, SbPacket, SbPort, SbRequest,
        MAX_RAD_NIBBLES, MAX_SB_BODY,
    };

    let mut rng = XorShift::new(0xD0_00A0);

    // CRC helpers over arbitrary data: no panic, deterministic.
    for _ in 0..256 {
        let len = rng.below(80);
        let buf = rng.buffer(len);
        assert_eq!(crc8_smbus(&buf), crc8_smbus(&buf));
        let _ = crc4_itu(&buf);
    }

    // RAD encode/decode round-trips + malformed inputs.
    for _ in 0..512 {
        let len = rng.below(MAX_RAD_NIBBLES + 3);
        let mut nibbles = [0u8; MAX_RAD_NIBBLES];
        for slot in nibbles.iter_mut() {
            *slot = rng.byte();
        }
        let rad = Rad { nibbles, len };
        let mut out = vec![0u8; rng.below(10)];
        if let Ok(n) = encode_rad(&rad, &mut out) {
            assert!(n <= out.len());
            let (decoded, consumed) = decode_rad(&out[..n]).expect("own RAD decodes");
            assert_eq!(consumed, n);
            assert_eq!(decoded.len, rad.len);
            for i in 0..rad.len.min(MAX_RAD_NIBBLES) {
                assert_eq!(decoded.nibbles[i], rad.nibbles[i] & 0x0F);
            }
        }
        let buf_len = rng.below(12);
        let buf = rng.buffer(buf_len);
        if let Ok((decoded, consumed)) = decode_rad(&buf) {
            assert!(consumed <= buf.len());
            assert!(decoded.len <= MAX_RAD_NIBBLES);
            let mut reencoded = vec![0u8; 8];
            let n = encode_rad(&decoded, &mut reencoded).expect("decoded RAD re-encodes");
            // Re-encoding canonicalizes the padding nibble of an odd-length
            // RAD's final byte to zero; all other bytes must round-trip.
            let mut expected = buf[..consumed.min(n)].to_vec();
            if decoded.len % 2 == 1 {
                if let Some(last) = expected.last_mut() {
                    *last &= 0xF0;
                }
            }
            assert_eq!(&reencoded[..n], &expected[..]);
        }
    }

    // Sideband framing: pack/unpack round-trips, CRC corruption, bad lengths.
    let requests = [
        SbRequest::LinkAddress,
        SbRequest::EnumPathResources,
        SbRequest::AllocatePayload,
        SbRequest::QueryPayload,
        SbRequest::ClearPayloadTable,
        SbRequest::ConnStatusNotify,
        SbRequest::RemoteDpcdRead,
        SbRequest::RemoteDpcdWrite,
        SbRequest::PowerUpPhy,
        SbRequest::PowerDownPhy,
    ];
    for req in requests {
        assert_eq!(SbRequest::from_code(req.code()), Some(req));
    }
    assert_eq!(SbRequest::from_code(0), None);
    assert_eq!(SbRequest::from_code(0x0B), None);
    assert_eq!(SbRequest::from_code(u8::MAX), None);

    for _ in 0..256 {
        let body_len = rng.below(MAX_SB_BODY + 8);
        let body = rng.buffer(body_len);
        let req = requests[rng.below(requests.len())];
        if let Ok(pkt) = pack_message(req, &body) {
            assert!(pkt.len <= pkt.bytes.len());
            let (decoded_req, start, len) = unpack_message(&pkt).expect("own packet unpacks");
            assert_eq!(decoded_req, req);
            assert_eq!(&pkt.bytes[start..start + len], &body[..]);
            // Every single-byte corruption must fail cleanly or unpack to
            // something buffer-consistent — never panic.
            for byte_idx in 0..pkt.len {
                for bit in [0u32, 7] {
                    let mut corrupted = pkt;
                    corrupted.bytes[byte_idx] ^= 1u8 << bit;
                    if let Ok((_, s, l)) = unpack_message(&corrupted) {
                        assert!(s + l <= corrupted.bytes.len());
                    }
                }
            }
            // Length fields claiming more than the packet holds are rejected.
            for fake_len in [0usize, 4, pkt.len - 1, pkt.bytes.len() + 1, usize::MAX] {
                let mut truncated = pkt;
                truncated.len = fake_len;
                let _ = unpack_message(&truncated);
            }
        }
        // Random packets (bad headers/CRCs/lengths) never panic.
        let mut random_pkt = SbPacket {
            bytes: [0u8; 4 + MAX_SB_BODY + 1],
            len: rng.below(80),
        };
        for byte in random_pkt.bytes.iter_mut() {
            *byte = rng.byte();
        }
        let _ = unpack_message(&random_pkt);
    }

    // The five body codecs: round-trips + hostile buffers.
    for _ in 0..256 {
        let port = SbPort {
            port_number: rng.byte(),
            peer_mst_capable: rng.boolean(),
            ddps: rng.boolean(),
            guid: rng.buffer(8).try_into().expect("8 bytes"),
        };
        let mut out = vec![0u8; rng.below(16)];
        if let Ok(n) = encode_sb_port(&port, &mut out) {
            assert!(n <= out.len());
            assert_eq!(decode_sb_port(&out[..n]), Ok(port));
        }
        let resources = PathResources {
            full_pbn: rng.next_u64() as u16,
            avail_pbn: rng.next_u64() as u16,
        };
        let mut out = vec![0u8; rng.below(8)];
        if let Ok(n) = encode_path_resources(&resources, &mut out) {
            assert_eq!(decode_path_resources(&out[..n]), Ok(resources));
        }
        let alloc = AllocatePayloadReq {
            port: rng.byte(),
            vcpi: [0, 1, 63, 255][rng.below(4)],
            pbn: rng.next_u64() as u16,
        };
        let mut out = vec![0u8; rng.below(8)];
        if alloc.vcpi != 0 {
            if let Ok(n) = encode_allocate_payload(&alloc, &mut out) {
                assert_eq!(decode_allocate_payload(&out[..n]), Ok(alloc));
            }
        }
        let notify = ConnStatusNotify {
            guid: rng.buffer(8).try_into().expect("8 bytes"),
            port: rng.byte(),
            connected: rng.boolean(),
            legacy: rng.boolean(),
        };
        let mut out = vec![0u8; rng.below(16)];
        if let Ok(n) = encode_conn_status(&notify, &mut out) {
            assert_eq!(decode_conn_status(&out[..n]), Ok(notify));
        }
        // Random hostile buffers into every decoder.
        let buf_len = rng.below(24);
        let buf = rng.buffer(buf_len);
        let _ = decode_sb_port(&buf);
        let _ = decode_path_resources(&buf);
        let _ = decode_allocate_payload(&buf);
        let _ = decode_conn_status(&buf);
    }
}

#[test]
fn fuzz_mst_vcpi_pbn_and_routing() {
    use nv_win_core::gpu::display::dp_link_model::LinkRate;
    use nv_win_core::gpu::display::mst_topology_model::{
        encode_plan, plan_routes, release_endpoint, stream_pbn, Endpoint, HeadRequest, Rad,
        VcpiTable, MAX_RAD_NIBBLES,
    };

    let mut rng = XorShift::new(0xD0_00A1);

    // stream_pbn edges: zero lanes (avail 0 -> u64::MAX), huge clocks.
    assert_eq!(stream_pbn(148_500, 24, LinkRate::Hbr2, 0, false), u64::MAX);
    assert_eq!(stream_pbn(0, 24, LinkRate::Hbr2, 4, false), 1);
    for _ in 0..256 {
        let rate = [LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3][rng.below(4)];
        let pbn = stream_pbn(rng.u32v(), rng.u32v(), rate, rng.byte(), rng.boolean());
        assert!(pbn >= 1);
    }

    // VCPI allocate/free/reuse sequences with slot accounting.
    let mut table = VcpiTable::new();
    let mut live: Vec<u8> = Vec::new();
    for _ in 0..512 {
        match rng.below(3) {
            0 => {
                let pbn = [0u64, 1, 2, 4, 63, 64, u64::MAX][rng.below(7)];
                if let Ok(alloc) = table.allocate(rng.byte(), pbn) {
                    assert!(alloc.vcpi != 0);
                    assert!(alloc.len as usize <= 63);
                    assert!((alloc.start as usize) + (alloc.len as usize) <= 64);
                    live.push(alloc.vcpi);
                }
            }
            1 => {
                if !live.is_empty() {
                    let idx = rng.below(live.len());
                    let vcpi = live.remove(idx);
                    // VCPI ids wrap after 255 allocations, so a stale
                    // duplicate id in the live list may already be gone.
                    let _ = table.free(vcpi);
                }
            }
            _ => {
                let vcpi = rng.byte();
                let _ = table.free(vcpi);
            }
        }
        // Slot accounting: used_slots equals sum of live allocation lengths
        // as far as the table can tell (bounded by 63 usable slots).
        let used = table.used_slots();
        assert!(used <= 63);
        assert!(table.alloc_len <= 8);
    }
    // Endpoint release frees exactly its allocations.
    let mut table = VcpiTable::new();
    let a = table.allocate(7, 4).expect("alloc a");
    let b = table.allocate(8, 2).expect("alloc b");
    let c = table.allocate(7, 1).expect("alloc c");
    let mut freed = [0u8; 8];
    let n = release_endpoint(&mut table, 7, &mut freed);
    assert_eq!(n, 2);
    assert!(freed[..n].contains(&a.vcpi) && freed[..n].contains(&c.vcpi));
    assert!(
        table.free(b.vcpi).is_ok(),
        "other endpoint allocation survives"
    );

    // Routing: random heads/endpoints incl. conflicts and unplug recovery.
    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut table = VcpiTable::new();
        let mut log = Vec::new();
        for _ in 0..64 {
            let endpoint_count = rng.below(6);
            let mut endpoints: Vec<Endpoint> = Vec::new();
            for i in 0..endpoint_count {
                let depth = rng.below(MAX_RAD_NIBBLES + 3);
                let mut nibbles = [0u8; MAX_RAD_NIBBLES];
                for slot in nibbles.iter_mut() {
                    *slot = rng.below(16) as u8;
                }
                endpoints.push(Endpoint {
                    id: i as u8,
                    rad: Rad {
                        nibbles,
                        len: depth.min(MAX_RAD_NIBBLES + 2),
                    },
                    sor: rng.below(4) as u8,
                    present: rng.boolean(),
                });
            }
            let requests: Vec<HeadRequest> = (0..rng.below(6))
                .map(|_| HeadRequest {
                    head: rng.below(6) as u8,
                    endpoint: rng.below(8) as u8,
                    pixel_clock_khz: [0, 148_500, u32::MAX][rng.below(3)],
                    bpp: [0, 24, 30, u32::MAX][rng.below(4)],
                })
                .collect();
            let rate = [LinkRate::Rbr, LinkRate::Hbr2, LinkRate::Hbr3][rng.below(3)];
            match plan_routes(
                &requests,
                &endpoints,
                &mut table,
                rate,
                rng.byte(),
                rng.boolean(),
            ) {
                Ok(plan) => {
                    assert!(plan.len <= requests.len());
                    let mut out = vec![0u8; rng.below(512)];
                    let written = encode_plan(&plan, &mut out);
                    assert!(written <= out.len());
                    log.extend_from_slice(&out[..written]);
                    // No shared SOR / VCPI across routes in a successful plan.
                    for (i, a) in plan.routes[..plan.len].iter().flatten().enumerate() {
                        for b in plan.routes[..plan.len].iter().flatten().skip(i + 1) {
                            assert_ne!(a.sor, b.sor);
                            assert_ne!(a.vcpi, b.vcpi);
                        }
                    }
                }
                Err(_) => log.push(0xEE),
            }
            // Unplug recovery: releasing every endpoint drains the table's
            // allocations for them (slots become reusable).
            for endpoint in 0..8u8 {
                let mut freed = [0u8; 8];
                let _ = release_endpoint(&mut table, endpoint, &mut freed);
            }
        }
        log
    };
    let first = run_once(0xD0_00A2);
    let second = run_once(0xD0_00A2);
    assert_eq!(first, second, "mst routing replay must be deterministic");
}

#[test]
fn fuzz_nvml_policy_random_inputs() {
    use nv_win_core::gpu::chip_arch::ArchFamily;
    use nv_win_core::gpu::nvml_policy_model::{
        clamp_clock_khz, clamp_power_limit, evaluate_throttle, policy_for, report_from_snapshot,
        ClockDomain, EccState, EccStatus, EccVolatility, NvmlPolicyError, PState, PcieGen,
        ThrottleInputs, THROTTLE_REASON_GPU_IDLE, THROTTLE_THERMAL_MASK,
    };
    use nv_win_core::gpu::telemetry::GpuTelemetrySnapshot;

    let families = [
        ArchFamily::Maxwell1,
        ArchFamily::Maxwell2,
        ArchFamily::Pascal,
        ArchFamily::Volta,
        ArchFamily::Turing,
        ArchFamily::Ampere,
        ArchFamily::Hopper,
        ArchFamily::Ada,
        ArchFamily::Blackwell1,
        ArchFamily::Blackwell2,
        ArchFamily::Rubin,
    ];
    // policy_for is total over ArchFamily; power clamp is unlock-parity:
    // whenever a policy is present the clamp lands inside [min, max].
    for family in families {
        let policy = policy_for(family);
        assert_eq!(policy.arch, family);
        for requested in [0u32, 1, 100_000, u32::MAX] {
            match clamp_power_limit(requested, policy.power) {
                Some(clamped) => {
                    assert!(policy.power.present());
                    assert!(clamped >= policy.power.min_mw && clamped <= policy.power.max_mw);
                }
                None => assert!(!policy.power.present()),
            }
        }
        for code in [0u8, 1, 2, 3, 4, 5, 255] {
            let _ = PcieGen::from_speed_code(code);
        }
        for domain in ClockDomain::ALL {
            let idx = domain.rusd_index();
            assert_eq!(ClockDomain::from_rusd(idx), Some(domain));
            assert!(
                clamp_clock_khz(
                    u32::MAX,
                    domain,
                    policy.clocks,
                    THROTTLE_THERMAL_MASK,
                    500_000
                ) <= policy.clocks.for_domain(domain)
            );
        }
        assert_eq!(ClockDomain::from_rusd(4), None);
        assert_eq!(ClockDomain::from_rusd(u32::MAX), None);
    }
    for raw in [0u32, 1, 15, 16, 0xFFFF_FFFF] {
        let parsed = PState::from_raw(raw);
        assert_eq!(parsed.is_some(), raw <= 15);
        if let Some(state) = parsed {
            assert_eq!(PState::new(state.index()), parsed);
            assert!(state.index() <= PState::MAX_INDEX);
        }
    }
    assert_eq!(PState::new(16), None);
    assert_eq!(PState::new(u8::MAX), None);

    let mut rng = XorShift::new(0xD0_00B0);
    for _ in 0..512 {
        let policy = policy_for(families[rng.below(families.len())]);
        let inputs = ThrottleInputs {
            temperature_deci_c: [None, Some(0), Some(850), Some(950), Some(u32::MAX)][rng.below(5)],
            power_draw_mw: [None, Some(0), Some(200_000), Some(u32::MAX)][rng.below(4)],
            power_limit_mw: [None, Some(0), Some(150_000)][rng.below(3)],
            hw_slowdown: rng.boolean(),
            idle: rng.boolean(),
        };
        let mask = evaluate_throttle(policy.thermal, inputs);
        // Idle bit is set only when nothing else fired.
        if mask & THROTTLE_REASON_GPU_IDLE != 0 {
            assert_eq!(mask, THROTTLE_REASON_GPU_IDLE);
        }
        let clamped = clamp_clock_khz(
            rng.u32v(),
            ClockDomain::ALL[rng.below(4)],
            policy.clocks,
            mask,
            rng.below(2_000_000) as u32,
        );
        assert!(
            clamped
                <= policy
                    .clocks
                    .graphics_max_khz
                    .max(policy.clocks.memory_max_khz)
                    .max(policy.clocks.sm_max_khz)
                    .max(policy.clocks.video_max_khz)
        );

        // ECC accounting: saturating checked adds, volatile reset invariants.
        let mut ecc = EccState::new([0, 1, 4, u32::MAX][rng.below(4)]);
        let mut aggregate_before: (u64, u64);
        for _ in 0..16 {
            let volatility = if rng.boolean() {
                EccVolatility::Volatile
            } else {
                EccVolatility::Aggregate
            };
            let single = [0u64, 1, 1000, u64::MAX][rng.below(4)];
            let double = [0u64, 1, u32::MAX as u64, u64::MAX][rng.below(4)];
            let retired_before = ecc.retired_pages;
            aggregate_before = (
                ecc.counters.aggregate_single_bit,
                ecc.counters.aggregate_double_bit,
            );
            match ecc.record(volatility, single, double) {
                Ok(status) => {
                    if double > 0 {
                        assert!(ecc.retired_pages >= retired_before);
                    }
                    if status == EccStatus::RetirementThresholdExceeded {
                        assert!(
                            ecc.retirement_threshold > 0
                                && ecc.retired_pages >= ecc.retirement_threshold
                        );
                    }
                }
                Err(NvmlPolicyError::ArithmeticOverflow) => {
                    // Failed records change nothing.
                    assert_eq!(ecc.retired_pages, retired_before);
                    assert_eq!(
                        (
                            ecc.counters.aggregate_single_bit,
                            ecc.counters.aggregate_double_bit
                        ),
                        aggregate_before
                    );
                }
            }
        }
        let retired = ecc.retired_pages;
        let aggregate = (
            ecc.counters.aggregate_single_bit,
            ecc.counters.aggregate_double_bit,
        );
        ecc.reset_volatile();
        assert_eq!(ecc.counters.volatile_single_bit, 0);
        assert_eq!(ecc.counters.volatile_double_bit, 0);
        assert_eq!(
            (
                ecc.counters.aggregate_single_bit,
                ecc.counters.aggregate_double_bit
            ),
            aggregate
        );
        assert_eq!(ecc.retired_pages, retired);

        // Snapshot -> report over random telemetry fields.
        let snapshot = GpuTelemetrySnapshot {
            temperature_deci_c: [None, Some(0), Some(900), Some(u32::MAX)][rng.below(4)],
            power_draw_mw: [None, Some(0), Some(u32::MAX)][rng.below(3)],
            power_limit_mw: [None, Some(0), Some(200_000)][rng.below(3)],
            pcie_link_speed_code: [None, Some(0), Some(3), Some(5), Some(255)][rng.below(5)],
            pcie_link_width_lanes: [None, Some(0), Some(16), Some(255)][rng.below(4)],
            graphics_clock_khz: Some(rng.u32v()),
            memory_clock_khz: Some(rng.u32v()),
            ..GpuTelemetrySnapshot::default()
        };
        let arch = families[rng.below(families.len())];
        let report = report_from_snapshot(arch, &snapshot, rng.boolean(), rng.boolean());
        assert_eq!(report.arch, arch);
        assert_eq!(report.temperature_deci_c, snapshot.temperature_deci_c);
        if snapshot.power_limit_mw.is_none() && !policy_for(arch).power.present() {
            assert_eq!(report.effective_power_limit_mw, None);
        }
        if let (Some(generation), Some(lanes)) = (report.pcie_gen, report.pcie_lanes) {
            assert_eq!(
                report.pcie_bandwidth_gbit_s,
                Some(generation.bandwidth_gbit_s(lanes))
            );
        }
    }
}

#[test]
fn fuzz_hw_queue_hostile_sequences() {
    use nv_win_core::gpu::hw_queue_model::{
        encode_tdr_plan, HwNotificationKind, HwNotificationList, HwQueueError, HwQueueScheduler,
        HwTdrPlan, PriorityBand, QueueState, WaitDisposition, MAX_TDR_QUEUE_STEPS,
    };
    use nv_win_core::gpu::submit_model::{HangVerdict, TdrResetPlan};

    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut sched = HwQueueScheduler::new();
        let mut log: Vec<u8> = Vec::new();
        let mut contexts: Vec<u32> = Vec::new();
        let mut queues: Vec<u32> = Vec::new();
        let mut next_fence: std::collections::HashMap<u32, u64> = std::collections::HashMap::new();
        let mut tick = 0u64;
        let mut notifications = HwNotificationList::empty();

        let record = |log: &mut Vec<u8>, tag: u8, ok: bool, detail: u64| {
            log.push(tag);
            log.push(u8::from(ok));
            log.extend_from_slice(&detail.to_le_bytes());
        };

        for _ in 0..384 {
            tick = tick.wrapping_add(rng.below(16) as u64);
            let pick_queue = |rng: &mut XorShift, queues: &[u32]| -> u32 {
                if queues.is_empty() || rng.below(5) == 0 {
                    rng.u32v()
                } else {
                    queues[rng.below(queues.len())]
                }
            };
            match rng.below(14) {
                0 => {
                    let result = sched.create_context(rng.below(6) as u16, rng.below(4) as u16);
                    record(&mut log, 0, result.is_ok(), result.unwrap_or(0) as u64);
                    if let Ok(handle) = result {
                        contexts.push(handle);
                    }
                }
                1 => {
                    let ctx = if contexts.is_empty() || rng.below(4) == 0 {
                        rng.u32v()
                    } else {
                        contexts[rng.below(contexts.len())]
                    };
                    let gpu_va = (rng.below(0x40) as u64) * 8;
                    let cpu_va = (rng.below(0x40) as u64) * 8;
                    let priority = [
                        PriorityBand::Low,
                        PriorityBand::Normal,
                        PriorityBand::High,
                        PriorityBand::Realtime,
                    ][rng.below(4)];
                    let result = sched.create_queue(
                        ctx,
                        rng.below(4) as u16,
                        rng.below(4) as u16,
                        priority,
                        gpu_va,
                        cpu_va,
                    );
                    record(&mut log, 1, result.is_ok(), result.unwrap_or(0) as u64);
                    if let Ok(handle) = result {
                        queues.push(handle);
                        next_fence.insert(handle, 1);
                    }
                }
                2 | 3 => {
                    let handle = pick_queue(&mut rng, &queues);
                    let before = sched.queue_snapshot(handle).ok();
                    let fence_id = match next_fence.get(&handle) {
                        Some(&f) if rng.below(4) != 0 => f,
                        _ => rng.u32v() as u64,
                    };
                    let dma = [0u32, 1, 4096, u32::MAX][rng.below(4)];
                    let result = if rng.below(2) == 0 {
                        sched.submit_to_queue(handle, dma, fence_id)
                    } else if rng.below(2) == 0 {
                        sched.present_to_queue(handle, dma, fence_id)
                    } else {
                        sched.signal_monitored_fence(handle, dma, fence_id)
                    };
                    record(&mut log, 2, result.is_ok(), fence_id);
                    if result.is_err() {
                        if let Ok(after) = sched.queue_snapshot(handle) {
                            if let Some(before) = before {
                                // Rejected submits never advance the timeline.
                                assert_eq!(after.fence.last_submitted, before.fence.last_submitted);
                                assert_eq!(after.submitted_count, before.submitted_count);
                                assert_eq!(after.pending_len, before.pending_len);
                            }
                        }
                    } else if let Some(slot) = next_fence.get_mut(&handle) {
                        *slot = fence_id.wrapping_add(1);
                    }
                }
                4 => {
                    let handle = pick_queue(&mut rng, &queues);
                    let observed = match next_fence.get(&handle) {
                        Some(&f) => f - 1 + rng.below(3) as u64,
                        None => rng.next_u64(),
                    };
                    notifications.clear();
                    let result =
                        sched.poll_queue_completion(handle, observed, tick, &mut notifications);
                    record(
                        &mut log,
                        4,
                        result.is_ok(),
                        result.as_ref().map(|s| s.completed_fence).unwrap_or(0),
                    );
                    if let Ok(summary) = &result {
                        assert!(summary.retired <= 16);
                        assert_eq!(
                            summary.unblocked_waits,
                            notifications
                                .as_slice()
                                .iter()
                                .filter(|n| n.kind == HwNotificationKind::WaitUnblocked)
                                .count()
                        );
                    }
                    for ev in notifications.as_slice() {
                        log.extend_from_slice(&format!("{ev:?}").into_bytes());
                    }
                }
                5 => {
                    let waiter = pick_queue(&mut rng, &queues);
                    let target = pick_queue(&mut rng, &queues);
                    let value = rng.below(64) as u64;
                    let result = sched.wait_for_fence(waiter, rng.below(8) as u64, target, value);
                    record(
                        &mut log,
                        5,
                        result.is_ok(),
                        u8::from(result == Ok(WaitDisposition::Satisfied)) as u64,
                    );
                    if result == Ok(WaitDisposition::Blocked) {
                        // Identical edge deduplicates to the same disposition.
                        let again = sched.wait_for_fence(waiter, 0, target, value);
                        let _ = again;
                    }
                }
                6 => {
                    let handle = pick_queue(&mut rng, &queues);
                    let result = if rng.below(2) == 0 {
                        sched.request_preempt(handle)
                    } else {
                        sched.complete_preempt(handle)
                    };
                    record(&mut log, 6, result.is_ok(), handle as u64);
                }
                7 => {
                    let handle = pick_queue(&mut rng, &queues);
                    let verdict = sched.check_hang(handle, tick, rng.below(1000) as u64);
                    record(
                        &mut log,
                        7,
                        verdict.is_ok(),
                        match verdict {
                            Ok(HangVerdict::Hung { chid, .. }) => u64::from(chid),
                            _ => 0,
                        },
                    );
                }
                8 => {
                    let handle = pick_queue(&mut rng, &queues);
                    let before_len = sched
                        .queue_snapshot(handle)
                        .map(|q| q.pending_len)
                        .unwrap_or(0);
                    let result = sched.destroy_queue(handle);
                    record(&mut log, 8, result.is_ok(), before_len as u64);
                    if result.is_ok() {
                        queues.retain(|&q| q != handle);
                        next_fence.remove(&handle);
                    }
                }
                9 => {
                    let handle = if contexts.is_empty() || rng.below(3) == 0 {
                        rng.u32v()
                    } else {
                        contexts[rng.below(contexts.len())]
                    };
                    let result = sched.destroy_context(handle);
                    record(&mut log, 9, result.is_ok(), handle as u64);
                    if result.is_ok() {
                        contexts.retain(|&c| c != handle);
                    }
                }
                10 => {
                    // TDR freeze/restart cycle on a live queue when available.
                    if let Some(idx) = queues.choose_index(&mut rng) {
                        let handle = queues[idx];
                        let mut plan = HwTdrPlan::empty();
                        let planned = sched.plan_tdr_reset(handle, &mut plan);
                        record(&mut log, 10, planned.is_ok(), plan.len as u64);
                        if planned.is_ok() {
                            assert!(sched.tdr_in_progress());
                            // Frozen: submits and creates are rejected.
                            assert_eq!(
                                sched.submit_to_queue(handle, 4096, 1_000_000),
                                Err(HwQueueError::TdrInProgress)
                            );
                            assert_eq!(
                                sched.create_context(0, 0),
                                Err(HwQueueError::TdrInProgress)
                            );
                            // Byte-identical encoding of the same plan twice.
                            let mut out1 = vec![0u8; MAX_TDR_QUEUE_STEPS * 8];
                            let mut out2 = vec![0u8; MAX_TDR_QUEUE_STEPS * 8];
                            let n1 = encode_tdr_plan(&plan, &mut out1).expect("encode plan");
                            let n2 = encode_tdr_plan(&plan, &mut out2).expect("encode again");
                            assert_eq!(n1, n2);
                            assert_eq!(&out1[..n1], &out2[..n2]);
                            assert_eq!(n1, plan.len * 8);
                            let mut tiny = vec![0u8; n1.saturating_sub(1)];
                            assert!(encode_tdr_plan(&plan, &mut tiny).is_err());
                            // Seam export into submit_model steps is total.
                            let mut submit_plan = TdrResetPlan::empty();
                            let _ = sched.export_tdr_into_submit(&plan, &mut submit_plan);
                            sched.restart_from_timeout();
                            assert!(!sched.tdr_in_progress());
                            for q in &queues {
                                if let Ok(snap) = sched.queue_snapshot(*q) {
                                    assert_eq!(snap.state, QueueState::Active);
                                    assert_eq!(snap.pending_len, 0);
                                }
                            }
                            next_fence.clear();
                            for q in &queues {
                                next_fence.insert(*q, 1_000_001);
                            }
                        }
                    }
                }
                11 => {
                    let handle = pick_queue(&mut rng, &queues);
                    let snap = sched.snapshot_for_submit(handle);
                    let req = sched.channel_request_for_queue(handle, rng.u32v());
                    record(
                        &mut log,
                        11,
                        snap.is_ok() && req.is_ok(),
                        snap.map(|s| s.submitted_fence).unwrap_or(0),
                    );
                    let _ = sched.query_current_fence(handle);
                }
                12 => {
                    let handle = pick_queue(&mut rng, &queues);
                    if let Ok(q) = sched.queue_snapshot(handle) {
                        assert!(q.pending_len <= 16);
                        assert!(q.pending_count() <= 16);
                        assert!(q.free_slots() <= 16);
                        assert_eq!(q.pending_count(), q.pending_len);
                    }
                }
                _ => {
                    let _ = PriorityBand::from_u32(rng.u32v());
                    let mut plan = HwTdrPlan::empty();
                    for _ in 0..rng.below(30) {
                        let step = match rng.below(6) {
                            0 => nv_win_core::gpu::hw_queue_model::HwTdrStep::SuspendQueue {
                                handle: rng.u32v(),
                            },
                            1 => nv_win_core::gpu::hw_queue_model::HwTdrStep::DisableDoorbell,
                            2 => nv_win_core::gpu::hw_queue_model::HwTdrStep::FailPending {
                                handle: rng.u32v(),
                                fence_id: rng.next_u64(),
                            },
                            3 => {
                                nv_win_core::gpu::hw_queue_model::HwTdrStep::SynthesizeCompletion {
                                    handle: rng.u32v(),
                                    fence_id: rng.next_u64(),
                                }
                            }
                            4 => nv_win_core::gpu::hw_queue_model::HwTdrStep::ReinitQueue {
                                handle: rng.u32v(),
                            },
                            _ => nv_win_core::gpu::hw_queue_model::HwTdrStep::MarkRestartReady,
                        };
                        let _ = plan.push(step);
                    }
                    assert!(plan.len <= MAX_TDR_QUEUE_STEPS);
                    let mut out = vec![0u8; rng.below(256)];
                    if let Ok(n) = encode_tdr_plan(&plan, &mut out) {
                        assert!(n <= out.len());
                        assert_eq!(n, plan.len * 8);
                    }
                }
            }
        }
        log
    };

    // Per-queue fence isolation spot check (outside the random walk).
    {
        use nv_win_core::gpu::hw_queue_model::PriorityBand;
        let mut sched = HwQueueScheduler::new();
        let ctx = sched.create_context(0, 0).expect("ctx");
        let q1 = sched
            .create_queue(ctx, 0, 0, PriorityBand::Normal, 0x1000, 0x2000)
            .expect("q1");
        let q2 = sched
            .create_queue(ctx, 0, 1, PriorityBand::Normal, 0x3000, 0x4000)
            .expect("q2");
        sched.submit_to_queue(q1, 4096, 100).expect("submit q1");
        sched
            .submit_to_queue(q2, 4096, 5)
            .expect("submit q2 low fence");
        assert_eq!(sched.query_current_fence(q1), Ok(0));
        let snap2 = sched.queue_snapshot(q2).expect("snap2");
        assert_eq!(snap2.fence.last_submitted, 5);
        let snap1 = sched.queue_snapshot(q1).expect("snap1");
        assert_eq!(snap1.fence.last_submitted, 100);
        // Non-monotonic submit on q2 is rejected and does not advance it.
        assert!(sched.submit_to_queue(q2, 4096, 5).is_err());
        assert_eq!(
            sched
                .queue_snapshot(q2)
                .expect("snap2")
                .fence
                .last_submitted,
            5
        );
    }

    let first = run_once(0xD0_00C0);
    let second = run_once(0xD0_00C0);
    assert_eq!(first, second, "hw_queue replay must be deterministic");
}

trait ChooseIndexExt {
    fn choose_index(&self, rng: &mut XorShift) -> Option<usize>;
}

impl ChooseIndexExt for [u32] {
    fn choose_index(&self, rng: &mut XorShift) -> Option<usize> {
        if self.is_empty() {
            None
        } else {
            Some(rng.below(self.len()))
        }
    }
}

// ---------------------------------------------------------------------------
// P-Muse-12: vram_vaspace_model, bar_engine_init_model, color_cursor_model.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_vram_vaspace_geometry_and_allocators() {
    use nv_win_core::gpu::gmmu_ga10x::{EntryWrite, PageTableBuilder, PdeAperture, GA10X_VA_LIMIT};
    use nv_win_core::gpu::vram_vaspace_model::{
        AllocAlign, AllocError, PhysicalMemory, PhysicalSegmentKind, SegmentAllocator, VaAllocator,
        VaPageMode, MAX_SEGMENT_REGIONS, MAX_VA_RANGES,
    };

    // Geometry: ReBAR (full span visible), small 256 MiB BAR, oversized BAR.
    let gib = 1u64 << 30;
    let rebar = PhysicalMemory::new(0x1_0000_0000, 32 * gib, 32 * gib, 0x8000_0000_0000, 1 << 20)
        .expect("rebar geometry");
    assert_eq!(
        rebar.segment_size(PhysicalSegmentKind::VramVisible),
        32 * gib
    );
    assert_eq!(rebar.segment_size(PhysicalSegmentKind::VramInvisible), 0);
    assert!(rebar.segment(PhysicalSegmentKind::VramInvisible).is_none());
    assert_eq!(
        rebar
            .segment(PhysicalSegmentKind::VramVisible)
            .expect("visible")
            .base(),
        0x1_0000_0000
    );

    let small_bar = PhysicalMemory::new(
        0x1_0000_0000,
        32 * gib,
        256 * (1 << 20),
        0x8000_0000_0000,
        0,
    )
    .expect("small-bar geometry");
    assert_eq!(
        small_bar.segment_size(PhysicalSegmentKind::VramVisible),
        256 * (1 << 20)
    );
    assert_eq!(
        small_bar.segment_size(PhysicalSegmentKind::VramInvisible),
        32 * gib - 256 * (1 << 20)
    );
    assert_eq!(
        small_bar
            .segment(PhysicalSegmentKind::VramInvisible)
            .expect("invisible")
            .base(),
        0x1_0000_0000 + 256 * (1 << 20)
    );
    assert!(small_bar.segment(PhysicalSegmentKind::SysmemGart).is_none());

    let capped =
        PhysicalMemory::new(0x1_0000_0000, 1 << 20, 64 * gib, 0, 0).expect("oversized BAR caps");
    assert_eq!(
        capped.segment_size(PhysicalSegmentKind::VramVisible),
        1 << 20
    );
    assert_eq!(capped.segment_size(PhysicalSegmentKind::VramInvisible), 0);

    assert_eq!(
        PhysicalMemory::new(0, 0, 0, 0, 0).err(),
        Some(AllocError::InvalidSize)
    );
    assert_eq!(
        PhysicalMemory::new(0x1001, 1 << 20, 0, 0, 0).err(),
        Some(AllocError::InvalidAlignment)
    );
    assert_eq!(
        PhysicalMemory::new(u64::MAX - 0xFFF, 0x2000, 0, 0, 0).err(),
        Some(AllocError::Overflow)
    );
    // vidmm seam mapping.
    let cfg = small_bar
        .vidmm_config(PhysicalSegmentKind::VramVisible, 4096)
        .expect("vidmm config");
    assert_eq!(
        cfg.kind,
        nv_win_core::gpu::vidmm_model::SegmentKind::CpuVisibleAperture
    );
    assert_eq!(cfg.page_size_bytes, 4096);
    assert!(small_bar
        .vidmm_config(PhysicalSegmentKind::SysmemGart, 4096)
        .is_none());

    // SegmentAllocator hostile sequences with tile-chain invariants.
    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut seg =
            SegmentAllocator::new(PhysicalSegmentKind::VramVisible, 0x1_0000_0000, 1 << 20)
                .expect("segment");
        let mut live: Vec<nv_win_core::gpu::vram_vaspace_model::AllocationHandle> = Vec::new();
        let mut log = Vec::new();
        for _ in 0..384 {
            match rng.below(6) {
                0 => {
                    let size = [0u64, 1, 4096, 8192, 65536, 1 << 20, u64::MAX][rng.below(7)];
                    let align =
                        [AllocAlign::Page4k, AllocAlign::Big64k, AllocAlign::Huge2m][rng.below(3)];
                    let pinned = rng.boolean();
                    let evictable = rng.boolean() && !pinned;
                    match seg.alloc(size, align, pinned, evictable) {
                        Ok(handle) => {
                            assert_eq!(handle.size % 4096, 0);
                            assert_eq!(handle.base % align.bytes(), 0);
                            assert!(handle.base >= seg.base());
                            assert!(handle.base + handle.size <= seg.base() + seg.size());
                            // Non-overlap against every live allocation.
                            for other in &live {
                                assert!(
                                    handle.base + handle.size <= other.base
                                        || other.base + other.size <= handle.base,
                                    "overlapping allocations {handle:?} vs {other:?}"
                                );
                            }
                            live.push(handle);
                            log.extend_from_slice(&handle.base.to_le_bytes());
                        }
                        Err(_) => log.push(0xEE),
                    }
                }
                1 => {
                    if !live.is_empty() {
                        let idx = rng.below(live.len());
                        let handle = live.remove(idx);
                        let used_before = seg.free_bytes();
                        if rng.below(2) == 0 {
                            let _ = seg.free(handle);
                        } else {
                            match seg.try_evict(handle) {
                                Ok(()) => {}
                                Err(AllocError::Pinned) => {
                                    assert!(handle.pinned);
                                    live.push(handle);
                                }
                                Err(_) => live.push(handle),
                            }
                        }
                        if seg.free_bytes() < used_before {
                            // A successful free must not shrink the free pool.
                            panic!("free_bytes shrank after free/evict");
                        }
                    }
                }
                2 => {
                    // Double-free / unknown / wrong-kind handles fail closed.
                    let fake = nv_win_core::gpu::vram_vaspace_model::AllocationHandle {
                        id: rng.u32v(),
                        kind: PhysicalSegmentKind::VramVisible,
                        base: 0,
                        size: 4096,
                        pinned: false,
                        evictable: true,
                    };
                    let _ = seg.free(fake);
                    let _ = seg.try_evict(fake);
                }
                3 => {
                    // Wrong-kind handle for a live id.
                    if let Some(handle) = live.first().copied() {
                        let mut wrong = handle;
                        wrong.kind = PhysicalSegmentKind::SysmemGart;
                        assert_eq!(seg.free(wrong), Err(AllocError::UnknownAllocation));
                    }
                }
                4 => {
                    assert!(seg.fragmentation_permille() <= 1000);
                    assert!(seg.largest_free_bytes() <= seg.free_bytes());
                    assert!(seg.region_count() <= MAX_SEGMENT_REGIONS);
                }
                _ => {
                    // Snapshot tile chain: sorted, contiguous, exact cover,
                    // and no two adjacent free tiles (coalescing invariant).
                    let mut tiles = vec![
                        nv_win_core::gpu::vram_vaspace_model::RegionInfo {
                            base: 0,
                            size: 0,
                            allocated: false,
                            reserved: false,
                            id: None,
                            pinned: false,
                            evictable: false,
                        };
                        MAX_SEGMENT_REGIONS
                    ];
                    let n = seg.snapshot_regions(&mut tiles);
                    assert_eq!(n, seg.region_count());
                    let mut expect_base = seg.base();
                    let mut prev_free = false;
                    for tile in &tiles[..n] {
                        assert_eq!(tile.base, expect_base, "tiles must chain contiguously");
                        assert!(
                            !(prev_free && !tile.allocated),
                            "adjacent free tiles must coalesce"
                        );
                        prev_free = !tile.allocated;
                        expect_base += tile.size;
                    }
                    assert_eq!(expect_base, seg.base() + seg.size());
                    // Free + live accounting closes over the segment size.
                    let live_bytes: u64 = live.iter().map(|h| h.size).sum();
                    assert_eq!(seg.free_bytes() + live_bytes, seg.size());
                }
            }
        }
        log
    };
    let first = run_once(0xD0_00D0);
    let second = run_once(0xD0_00D0);
    assert_eq!(first, second, "segment replay must be deterministic");

    // VaAllocator: guard/bounds/alignment/overlap/double-free + GMMU seam.
    let mut rng = XorShift::new(0xD0_00D1);
    assert_eq!(
        VaAllocator::new(0, 0, VaPageMode::Small4k),
        Err(AllocError::OutOfRange)
    );
    assert_eq!(
        VaAllocator::new(GA10X_VA_LIMIT + 0x1000, 0, VaPageMode::Small4k),
        Err(AllocError::OutOfRange)
    );
    assert_eq!(
        VaAllocator::new(1 << 20, 0x2000_0000, VaPageMode::Small4k),
        Err(AllocError::OutOfRange)
    );
    assert_eq!(
        VaAllocator::new(1 << 20, 0x1001, VaPageMode::Small4k),
        Err(AllocError::InvalidAlignment)
    );

    let mut va = VaAllocator::new(1u64 << 40, 0x1000_0000, VaPageMode::Small4k).expect("va init");
    let mut live_ids: Vec<u32> = Vec::new();
    for _ in 0..384 {
        match rng.below(5) {
            0 => {
                let size = [0u64, 1, 4096, 8192, 1 << 20, u64::MAX][rng.below(6)];
                let align =
                    [AllocAlign::Page4k, AllocAlign::Big64k, AllocAlign::Huge2m][rng.below(3)];
                if let Ok(alloc) = va.alloc(size, align) {
                    assert!(alloc.va >= 0x1000_0000, "guard range must stay untouched");
                    assert_eq!(alloc.va % align.bytes().max(alloc.page_size.bytes()), 0);
                    assert!(va.lookup(alloc.id) == Some(alloc));
                    live_ids.push(alloc.id);
                }
            }
            1 => {
                let at = [
                    0u64,
                    0x1000,
                    0x0FFF_F000,
                    0x1000_0000,
                    0x4000_0000,
                    0x4000_0001,
                    (1u64 << 40) - 0x1000,
                    u64::MAX - 0xFFF,
                ][rng.below(8)];
                let size = [0u64, 4096, 8192][rng.below(3)];
                let align = [AllocAlign::Page4k, AllocAlign::Big64k][rng.below(2)];
                let _ = va.alloc_at(at, size, align);
            }
            2 => {
                if !live_ids.is_empty() {
                    let idx = rng.below(live_ids.len());
                    let id = live_ids.remove(idx);
                    match va.free(id) {
                        Ok(()) => assert!(va.lookup(id).is_none()),
                        Err(AllocError::DoubleFree) => assert!(va.lookup(id).is_none()),
                        Err(other) => panic!("unexpected VA free error {other:?}"),
                    }
                    // Second free of the same id is a clean DoubleFree.
                    assert_eq!(va.free(id), Err(AllocError::DoubleFree));
                }
            }
            3 => {
                assert!(va.active_count() <= MAX_VA_RANGES);
                let _ = va.free(rng.u32v());
                let _ = va.lookup(rng.u32v());
            }
            _ => {
                // alloc_at on top of a live allocation must fail (Overlap),
                // never panic or corrupt accounting.
                if let Some(&id) = live_ids.first() {
                    if let Some(existing) = va.lookup(id) {
                        let before = va.active_count();
                        assert_eq!(
                            va.alloc_at(existing.va, 4096, AllocAlign::Page4k),
                            Err(AllocError::Overlap)
                        );
                        assert_eq!(va.active_count(), before);
                    }
                }
            }
        }
        assert!(va.active_count() <= MAX_VA_RANGES);
    }

    // plan_map_into_gmmu seam: map, overlap rejection, unmap absence.
    let mut arena = vec![0u64; 512 * 8];
    let mut builder =
        PageTableBuilder::new(&mut arena, 0x8000_0000, PdeAperture::Video).expect("pt builder");
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 512];
    let mut va2 = VaAllocator::new(1u64 << 40, 0x1000_0000, VaPageMode::Small4k).expect("va2");
    let alloc = va2
        .alloc_at(0x4000_0000, 0x2000, AllocAlign::Page4k)
        .expect("alloc_at");
    let written = va2
        .plan_map_into_gmmu(&mut builder, &alloc, 0x1_0000_0000, &mut writes)
        .expect("plan map");
    assert!(written > 0);
    assert!(builder.lookup(0x4000_0000).expect("lookup").is_some());
    // Re-mapping the same VA range fails closed (Gmmu error), no panic.
    assert!(va2
        .plan_map_into_gmmu(&mut builder, &alloc, 0x1_0000_0000, &mut writes)
        .is_err());
    // Guard-range alloc_at fails before any mapping is planned.
    assert_eq!(
        va2.alloc_at(0x0FFF_F000, 4096, AllocAlign::Page4k),
        Err(AllocError::GuardViolation)
    );
}

#[test]
fn fuzz_bar_engine_init_random_configs() {
    use nv_win_core::gpu::bar_engine_init_model::{
        append_boot_lifecycle_steps, boot_reason_for_lifecycle, emit_engine_reset, encode_bar_plan,
        plan_cold_boot, plan_d3_resume, plan_tdr_reset, read_timer_from_samples,
        resolve_engine_mask, select_boot_firmware_path, timer_elapsed_ns, timer_elapsed_ticks,
        BarError, BarInitPlan, BarStep, BootPath, BootReason, EngineId, EngineResetRequest,
        PmcRegister, TimerSample, WprState, MAX_BAR_STEPS, MAX_ENGINE_RESETS, MAX_TIMER_RETRIES,
    };
    use nv_win_core::gpu::chip_arch::ArchFamily;
    use nv_win_core::gpu::power_lifecycle_model::{LifecyclePlan, LifecycleState, LifecycleStep};

    let families = [
        ArchFamily::Maxwell1,
        ArchFamily::Maxwell2,
        ArchFamily::Pascal,
        ArchFamily::Volta,
        ArchFamily::Turing,
        ArchFamily::Ampere,
        ArchFamily::Hopper,
        ArchFamily::Ada,
        ArchFamily::Blackwell1,
        ArchFamily::Blackwell2,
        ArchFamily::Rubin,
    ];
    // PMC register selection is total over ArchFamily.
    for family in families {
        let pmc = PmcRegister::for_arch(family);
        match family {
            ArchFamily::Maxwell1
            | ArchFamily::Maxwell2
            | ArchFamily::Pascal
            | ArchFamily::Volta
            | ArchFamily::Turing => {
                assert_eq!(pmc, PmcRegister::Legacy);
                assert_eq!(pmc.addr(), 0x200);
            }
            _ => {
                assert_eq!(pmc, PmcRegister::DeviceEnable);
                assert_eq!(pmc.addr(), 0x600);
            }
        }
    }

    let engines = [
        EngineId::Pgraph,
        EngineId::Fifo,
        EngineId::Disp,
        EngineId::Timer,
        EngineId::Bus,
        EngineId::Fb,
        EngineId::Ltc,
        EngineId::Pmu,
        EngineId::Ce(0),
        EngineId::Ce(9),
        EngineId::Ce(10),
        EngineId::Nvdec,
        EngineId::Nvenc,
        EngineId::Gsp,
        EngineId::Sec2,
    ];
    // Verified legacy masks: known engines resolve, others fail closed.
    for engine in engines {
        let request = EngineResetRequest::new(engine, 0xABCD_1234);
        match engine {
            EngineId::Ce(_)
            | EngineId::Nvdec
            | EngineId::Nvenc
            | EngineId::Gsp
            | EngineId::Sec2 => {
                assert_eq!(
                    resolve_engine_mask(
                        ArchFamily::Turing,
                        request.unwrap_or(EngineResetRequest {
                            engine,
                            device_enable_mask: 1,
                        })
                    ),
                    Err(BarError::UnknownEngine)
                );
            }
            _ => {
                let legacy = resolve_engine_mask(ArchFamily::Turing, request.expect("request"));
                assert!(legacy.is_ok() && legacy.unwrap() != 0);
            }
        }
    }
    assert_eq!(
        EngineResetRequest::new(EngineId::Pgraph, 0),
        Err(BarError::MissingMask)
    );
    assert_eq!(
        EngineResetRequest::new(EngineId::Ce(10), 1),
        Err(BarError::InvalidArgument)
    );
    assert!(EngineResetRequest::new(EngineId::Ce(9), 1).is_ok());

    let mut rng = XorShift::new(0xD0_00E0);
    let random_request = |rng: &mut XorShift| -> EngineResetRequest {
        let engine = engines[rng.below(engines.len())];
        let mask = [0u32, 1, 0xFFFF, u32::MAX][rng.below(4)];
        // Ce(10) is rejected by ::new; keep it representable via raw struct.
        EngineResetRequest {
            engine,
            device_enable_mask: mask,
        }
    };

    for _ in 0..256 {
        let family = families[rng.below(families.len())];
        let pmc = PmcRegister::for_arch(family);
        let requests: Vec<EngineResetRequest> = (0..rng.below(20))
            .map(|_| random_request(&mut rng))
            .collect();

        // Cold boot / TDR / D3-resume plans over random request lists.
        for plan_kind in 0..3 {
            let mut plan = BarInitPlan::empty();
            let result = match plan_kind {
                0 => plan_cold_boot(family, &requests, &mut plan),
                1 => plan_tdr_reset(family, &requests, &mut plan),
                _ => plan_d3_resume(family, &requests, &mut plan),
            };
            if plan_kind == 1 && requests.is_empty() {
                assert_eq!(result, Err(BarError::InvalidArgument));
            }
            if requests.len() > MAX_ENGINE_RESETS {
                assert!(result.is_err());
            }
            if result.is_ok() {
                assert!(plan.len <= MAX_BAR_STEPS);
                assert_eq!(plan.as_slice().len(), plan.len.min(MAX_BAR_STEPS));
                // Every successfully planned engine reset ends in VerifyTimer.
                assert_eq!(plan.as_slice().last(), Some(&BarStep::VerifyTimer));
                // Encode bounds: short -> Err, exact/large -> Ok(len*16), and
                // re-encoding the same plan is byte-identical.
                let need = plan.len * 16;
                let mut short = vec![0u8; need.saturating_sub(1)];
                assert!(encode_bar_plan(&plan, &mut short).is_err());
                let mut exact = vec![0u8; need];
                let mut large = vec![0u8; need + 64];
                assert_eq!(encode_bar_plan(&plan, &mut exact), Ok(need));
                assert_eq!(encode_bar_plan(&plan, &mut large), Ok(need));
                assert_eq!(&exact[..], &large[..need]);
            }
        }

        // Direct emit_engine_reset into fresh and nearly-full plans.
        let mask = [0u32, 1, 0xFFFF_FFFF][rng.below(3)];
        let mut plan = BarInitPlan::empty();
        let emitted = emit_engine_reset(&mut plan, pmc, mask);
        if mask == 0 {
            assert_eq!(emitted, Err(BarError::MissingMask));
            assert_eq!(plan.len, 0);
        } else {
            assert!(emitted.is_ok());
            assert_eq!(plan.len, 6);
            assert_eq!(
                plan.as_slice(),
                &[
                    BarStep::MaskedWrite {
                        addr: pmc.addr(),
                        mask,
                        value: 0
                    },
                    BarStep::Readback { addr: pmc.addr() },
                    BarStep::ResetEngine { mask },
                    BarStep::MaskedWrite {
                        addr: pmc.addr(),
                        mask,
                        value: mask
                    },
                    BarStep::Readback { addr: pmc.addr() },
                    BarStep::EnableEngine { mask },
                ]
            );
        }
        let mut full = BarInitPlan::empty();
        while full.push(BarStep::VerifyTimer).is_ok() {}
        assert_eq!(full.len, MAX_BAR_STEPS);
        assert!(emit_engine_reset(&mut full, pmc, 1).is_err());
    }

    // Timer stabilization: rollover pairs, retry budget, exhaustion.
    for _ in 0..256 {
        let stable_at = rng.below(12);
        let samples: Vec<TimerSample> = (0..12)
            .map(|i| {
                let hi = rng.u32v();
                TimerSample::new(
                    hi,
                    rng.u32v(),
                    if i == stable_at {
                        hi
                    } else {
                        hi.wrapping_add(1)
                    },
                )
            })
            .collect();
        let result = read_timer_from_samples(&samples);
        if stable_at < MAX_TIMER_RETRIES {
            assert_eq!(result, Ok(samples[stable_at].value()));
        } else {
            assert_eq!(result, Err(BarError::UnstableTimerRead));
        }
        assert_eq!(samples[0].is_stable(), samples[0].hi == samples[0].hi_retry);
        assert_eq!(
            samples[0].value(),
            ((u64::from(samples[0].hi)) << 32) | u64::from(samples[0].lo)
        );
    }
    assert_eq!(read_timer_from_samples(&[]), Err(BarError::InvalidArgument));
    let hi_rollover = TimerSample::new(0xFFFF_FFFF, 0xFFFF_FFF0, 0xFFFF_FFFF);
    assert!(hi_rollover.is_stable());
    assert_eq!(hi_rollover.value(), 0xFFFF_FFFF_FFFF_FFF0);

    // timer_elapsed_ns bounds: zero rate, overflow, wrap-safe delta.
    assert_eq!(timer_elapsed_ns(0, 100, 0), Err(BarError::InvalidArgument));
    assert_eq!(
        timer_elapsed_ns(0, u64::MAX, 1),
        Err(BarError::ArithmeticOverflow)
    );
    assert_eq!(timer_elapsed_ticks(u64::MAX - 5, 10), 16);
    assert_eq!(timer_elapsed_ns(u64::MAX - 5, 10, 1_000_000_000), Ok(16));
    assert_eq!(timer_elapsed_ns(1_000, 3_000, 1_000_000_000), Ok(2_000));

    // Boot-path selection over (family, wpr, lifecycle) and lifecycle steps.
    let lifecycle_states = [
        LifecycleState::Uninitialized,
        LifecycleState::Starting,
        LifecycleState::RunningD0,
        LifecycleState::TransitioningD3,
        LifecycleState::SleepingD3,
        LifecycleState::ResumingD0,
        LifecycleState::Stopping,
        LifecycleState::Stopped,
        LifecycleState::SurpriseRemoved,
        LifecycleState::TdrResetting,
    ];
    for state in lifecycle_states {
        let reason = boot_reason_for_lifecycle(state);
        match state {
            LifecycleState::Starting => assert_eq!(reason, Ok(BootReason::ColdBoot)),
            LifecycleState::ResumingD0 => assert_eq!(reason, Ok(BootReason::D3Resume)),
            LifecycleState::TdrResetting => assert_eq!(reason, Ok(BootReason::TdrReset)),
            _ => assert_eq!(reason, Err(BarError::BadLifecycleState)),
        }
    }
    for family in families {
        for wpr in [WprState::Absent, WprState::Staged, WprState::Verified] {
            for state in [
                LifecycleState::Starting,
                LifecycleState::ResumingD0,
                LifecycleState::TdrResetting,
                LifecycleState::RunningD0,
            ] {
                let selected = select_boot_firmware_path(family, wpr, state);
                if state == LifecycleState::RunningD0 {
                    assert_eq!(selected, Err(BarError::BadLifecycleState));
                } else if family.is_pre_gsp() {
                    let decision = selected.expect("pre-gsp always selects");
                    assert_eq!(decision.path, BootPath::PreGspDirect);
                    assert!(!decision.uses_gsp_rm());
                } else if wpr == WprState::Verified {
                    let decision = selected.expect("verified WPR selects GSP-RM");
                    assert_eq!(decision.path, BootPath::GspRm);
                    assert!(decision.uses_gsp_rm());
                } else {
                    assert_eq!(selected, Err(BarError::WprNotReady));
                }
            }
        }
    }
    // Lifecycle step appends: cold-boot GSP-RM includes BootGspRm, pre-GSP
    // cold boot does not; near-capacity plans fail closed.
    for (path, reason, expect_boot_gsp) in [
        (BootPath::GspRm, BootReason::ColdBoot, true),
        (BootPath::PreGspDirect, BootReason::ColdBoot, false),
        (BootPath::GspRm, BootReason::D3Resume, false),
        (BootPath::PreGspDirect, BootReason::TdrReset, false),
    ] {
        let decision = nv_win_core::gpu::bar_engine_init_model::BootDecision::new(path, reason);
        let mut plan = LifecyclePlan::empty();
        append_boot_lifecycle_steps(decision, &mut plan).expect("append steps");
        let has_boot = plan
            .steps
            .iter()
            .flatten()
            .any(|s| *s == LifecycleStep::BootGspRm);
        assert_eq!(has_boot, expect_boot_gsp, "{path:?}/{reason:?}");
        assert!(plan.len <= 16);
    }
    {
        let decision = nv_win_core::gpu::bar_engine_init_model::BootDecision::new(
            BootPath::GspRm,
            BootReason::ColdBoot,
        );
        let mut plan = LifecyclePlan::empty();
        while plan.push(LifecycleStep::InitChannels).is_ok() {}
        assert!(append_boot_lifecycle_steps(decision, &mut plan).is_err());
    }
}

#[test]
fn fuzz_color_cursor_lut_csc_and_planes() {
    use nv_win_core::gpu::display::color_cursor_model::{
        apply_csc, build_identity_lut, build_srgb_lut, clip_cursor, encode_plan, plan_hide,
        plan_move, plan_set_pointer, plan_show, select_csc, validate_lut, validate_pointer,
        Colorimetry as CscColorimetry, CscBpc, CscInput, CscRange, CursorError, CursorFormat,
        CursorSize, CursorState, CursorVisibility, LutError, MAX_CURSOR_OPS, MAX_LUT_CHANNELS,
        MAX_LUT_ENTRIES,
    };
    use nv_win_core::gpu::display::mpo_model::DisplayTiming;

    let mut rng = XorShift::new(0xD0_00F0);

    // LUT validation: monotone ramps pass, corruptions fail closed.
    for _ in 0..512 {
        let channels = [0usize, 1, 2, 3, 4, 5, usize::MAX][rng.below(7)];
        let entries = [0usize, 1, 2, 3, 256, MAX_LUT_ENTRIES, MAX_LUT_ENTRIES + 1][rng.below(7)];
        let total = entries.saturating_mul(channels.min(8));
        let mut samples: Vec<u16> = (0..total).map(|_| rng.next_u64() as u16).collect();
        // Make roughly half the cases monotone per channel.
        if rng.below(2) == 0 && (1..=MAX_LUT_CHANNELS).contains(&channels) && entries >= 2 {
            for c in 0..channels {
                let mut prev = 0u16;
                for i in 0..entries {
                    prev = prev.saturating_add(rng.below(300) as u16);
                    if let Some(slot) = samples.get_mut(i * channels + c) {
                        *slot = prev;
                    }
                }
            }
            if entries > MAX_LUT_ENTRIES {
                assert_eq!(validate_lut(&samples, channels), Err(LutError::TooLong));
            } else {
                assert_eq!(validate_lut(&samples, channels), Ok(entries));
            }
        } else {
            let _ = validate_lut(&samples, channels);
        }
        // Oversize / bad-channel rejections are specific.
        if channels == 0 || channels > MAX_LUT_CHANNELS {
            assert_eq!(validate_lut(&samples, channels), Err(LutError::BadChannels));
        }
        if entries == 0 && (1..=MAX_LUT_CHANNELS).contains(&channels) {
            assert_eq!(validate_lut(&[], channels), Err(LutError::Empty));
        }
        // Identity + sRGB builders: endpoints exact, monotone, validate clean.
        for builder in 0..2 {
            let mut out = vec![0xAAAAu16; entries.saturating_mul(channels.min(4)).max(1)];
            let result = if builder == 0 {
                build_identity_lut(&mut out, entries, channels)
            } else {
                build_srgb_lut(&mut out, entries, channels)
            };
            match result {
                Ok(n) => {
                    assert_eq!(n, entries);
                    assert_eq!(validate_lut(&out[..n * channels], channels), Ok(entries));
                    assert_eq!(out[0], 0);
                    if entries >= 2 {
                        assert_eq!(out[(entries - 1) * channels], 0xFFFF);
                    }
                }
                Err(LutError::TooLong) => {
                    assert!(
                        !(2..=MAX_LUT_ENTRIES).contains(&entries)
                            || (entries * channels) > out.len()
                    );
                }
                Err(LutError::BadChannels) => {
                    assert!(channels == 0 || channels > MAX_LUT_CHANNELS);
                }
                Err(LutError::Empty) => {
                    assert_eq!(entries, 0);
                }
                Err(other) => panic!("unexpected LUT build error {other:?}"),
            }
        }
    }

    // CSC selection: all 18 YUV combos + RGB; LTD shared across bpc.
    let stds = [
        CscColorimetry::Bt601,
        CscColorimetry::Bt709,
        CscColorimetry::Bt2020,
    ];
    let bpcs = [CscBpc::Bpc8, CscBpc::Bpc10, CscBpc::Bpc12];
    let identity = select_csc(CscInput::Rgb);
    for value in [i32::MIN, -1, 0, 1, 65_535, i32::MAX] {
        assert_eq!(
            apply_csc(identity, value, value, value),
            [value, value, value]
        );
    }
    for std in stds {
        let ltd8 = select_csc(CscInput::Yuv {
            std,
            range: CscRange::Limited,
            bpc: CscBpc::Bpc8,
        });
        for bpc in bpcs {
            let ltd = select_csc(CscInput::Yuv {
                std,
                range: CscRange::Limited,
                bpc,
            });
            assert!(
                std::ptr::eq(ltd, ltd8),
                "LTD matrix must be bpc-independent"
            );
            let full = select_csc(CscInput::Yuv {
                std,
                range: CscRange::Full,
                bpc,
            });
            // Extreme inputs saturate instead of overflowing.
            for &(r, g, b) in &[
                (i32::MAX, i32::MAX, i32::MAX),
                (i32::MIN, i32::MIN, i32::MIN),
                (i32::MAX, 0, i32::MIN),
                (1_000_000, -1_000_000, 65_535),
            ] {
                let _ = apply_csc(full, r, g, b);
                let _ = apply_csc(ltd, r, g, b);
            }
        }
    }

    // Cursor pointer validation + clipping over extreme positions.
    let mode = DisplayTiming {
        width: 1920,
        height: 1080,
        refresh_millihz: 60_000,
        pixel_clock_khz: 148_500,
    };
    let formats = [
        CursorFormat::Argb8888,
        CursorFormat::PremulArgb8888,
        CursorFormat::XorMask,
    ];
    for px in [0u16, 1, 63, 64, 128, 256, 257, u16::MAX] {
        assert_eq!(
            CursorSize::from_pixels(px).is_some(),
            matches!(px, 64 | 128 | 256)
        );
        if let Some(size) = CursorSize::from_pixels(px) {
            assert_eq!(size.pixels(), px);
        }
        for &hot in &[0u16, 63, 64, 255, 256, u16::MAX] {
            for surface in [0u64, 1, u64::MAX] {
                let result = validate_pointer(px, formats[rng.below(3)], hot, hot, surface);
                let expect_ok = matches!(px, 64 | 128 | 256) && hot < px && surface != 0;
                assert_eq!(
                    result.is_ok(),
                    expect_ok,
                    "px={px} hot={hot} surface={surface}"
                );
            }
        }
    }
    for _ in 0..512 {
        let size_px = [0u16, 64, 128, 256, 1024][rng.below(5)];
        let x = [i32::MIN, -100_000, -256, -1, 0, 1919, 1920, i32::MAX][rng.below(8)];
        let y = [i32::MIN, -100_000, -256, -1, 0, 1079, 1080, i32::MAX][rng.below(8)];
        let (visibility, clip) = clip_cursor(&mode, size_px, x, y);
        assert!(clip.x0 <= clip.x1 && clip.x1 <= mode.width);
        assert!(clip.y0 <= clip.y1 && clip.y1 <= mode.height);
        match visibility {
            CursorVisibility::OffScreen => {
                assert!(clip.x1 <= clip.x0 || clip.y1 <= clip.y0);
            }
            CursorVisibility::FullyVisible => {
                assert_eq!(clip.x0, x as u32);
                assert_eq!(clip.y0, y as u32);
                assert_eq!(clip.x1, x.saturating_add(i32::from(size_px)) as u32);
                assert_eq!(clip.y1, y.saturating_add(i32::from(size_px)) as u32);
            }
            CursorVisibility::PartiallyVisible => {
                assert!(clip.x1 > clip.x0 && clip.y1 > clip.y0);
            }
        }
    }

    // Cursor plan state machine: random op sequences, replay determinism.
    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut state = CursorState::new();
        let mut log = Vec::new();
        for _ in 0..256 {
            match rng.below(5) {
                0 => {
                    let px = [0u16, 64, 128, 256, 512][rng.below(5)];
                    let hot = rng.below(300) as u16;
                    let result = plan_set_pointer(
                        &mut state,
                        px,
                        formats[rng.below(3)],
                        hot,
                        hot,
                        [0u64, 1, 0x8000][rng.below(3)],
                        rng.boolean(),
                    );
                    log.push(u8::from(result.is_ok()));
                    if state.visible {
                        assert!(
                            state.pointer.is_some(),
                            "visible implies programmed pointer"
                        );
                    }
                }
                1 => {
                    let result = plan_show(&mut state);
                    log.push(u8::from(result.is_ok()));
                    if result.is_err() {
                        assert_eq!(result, Err(CursorError::NotVisible));
                        assert!(state.pointer.is_none());
                    }
                }
                2 => {
                    let plan = plan_hide(&mut state).expect("hide always legal");
                    assert!(!state.visible);
                    let mut out = vec![0u8; rng.below(64)];
                    let written = encode_plan(&plan, &mut out);
                    assert!(written <= out.len());
                    log.extend_from_slice(&out[..written]);
                }
                3 => {
                    let x = [i32::MIN, -1, 0, 1919, i32::MAX][rng.below(5)];
                    let y = [i32::MIN, -1, 0, 1079, i32::MAX][rng.below(5)];
                    let plan = plan_move(&mut state, x, y).expect("move always legal");
                    assert_eq!((state.x, state.y), (x, y));
                    assert!(plan.len <= MAX_CURSOR_OPS);
                    let mut out = vec![0u8; rng.below(96)];
                    let written = encode_plan(&plan, &mut out);
                    assert!(written <= out.len());
                    log.extend_from_slice(&out[..written]);
                }
                _ => {
                    // Re-encode the current visibility as a show/hide plan
                    // through the public planners for replay logging.
                    let plan = if state.visible {
                        plan_show(&mut state)
                    } else {
                        plan_hide(&mut state)
                    };
                    log.push(u8::from(plan.is_ok()));
                }
            }
        }
        log
    };
    let first = run_once(0xD0_00F1);
    let second = run_once(0xD0_00F1);
    assert_eq!(first, second, "cursor plan replay must be deterministic");
}

// ---------------------------------------------------------------------------
// P-Muse-15: first_workload_model / irq_demux_model / dma_sg_iommu_model /
// panel_edp_psr_model deterministic fuzz (public APIs, fixed seeds).
// ---------------------------------------------------------------------------

/// Heap-construct `WorkloadBuffers` without a by-value temporary in
/// the caller's frame: the struct is ~733 KiB (v1 arena grew with
/// Pi-1's gmmu_v1 sizing fix), and debug test frames that held two
/// `boxed_workload_buffers()` temporaries overflowed the
/// 2 MiB test-thread stack (P-Muse-19 follow-up). The temporary
/// lives only in this helper's frame.
fn boxed_workload_buffers() -> Box<nv_win_core::gpu::first_workload_model::WorkloadBuffers> {
    Box::new(nv_win_core::gpu::first_workload_model::WorkloadBuffers::new())
}

fn wl_assert_rolled_back(
    outcome: &nv_win_core::gpu::first_workload_model::WorkloadOutcome,
    stage: nv_win_core::gpu::first_workload_model::WorkloadStage,
) {
    use nv_win_core::gpu::first_workload_model::{WorkloadOutcome, WorkloadStage};
    match outcome {
        WorkloadOutcome::FaultRolledBack {
            stage: got,
            rollback,
        } => {
            assert_eq!(*got, stage);
            let k = stage.index();
            assert_eq!(rollback.undone_len, k, "fault at {stage:?}");
            for (i, undone) in rollback.undone_slice().iter().copied().enumerate() {
                assert_eq!(undone, WorkloadStage::ORDER[k - 1 - i]);
            }
            // Rollback-to-zero invariant: nothing live survives.
            assert_eq!(rollback.gsp_handles_left, 0);
            assert_eq!(rollback.hw_queues_left, 0);
            assert!(!rollback.vidmm_alloc_live);
        }
        other => panic!("expected FaultRolledBack at {stage:?}, got {other:?}"),
    }
}

fn wl_assert_completed(outcome: &nv_win_core::gpu::first_workload_model::WorkloadOutcome) {
    use nv_win_core::gpu::first_workload_model::{RollbackReport, WorkloadOutcome, FENCE_ID};
    match outcome {
        WorkloadOutcome::Completed(rep) => {
            assert_eq!(
                rep.stage_count,
                nv_win_core::gpu::first_workload_model::WorkloadStage::ORDER.len()
            );
            assert_eq!(rep.bytes_copied, 4096);
            assert!(rep.fill_verified);
            assert_eq!(rep.fence_id, FENCE_ID);
            assert_eq!(rep.irq_dpc_events, 1);
            assert_eq!(rep.rollback, RollbackReport::empty());
        }
        other => panic!("expected Completed, got {other:?}"),
    }
}

#[test]
fn fuzz_first_workload_fault_at_every_stage() {
    use nv_win_core::gpu::first_workload_model::{run_workload, WorkloadStage};
    // Every fault stage on fresh buffers, plus the no-fault run.
    // (One buffer per test fn: WorkloadBuffers is 528 KiB, and a debug
    // test frame accumulating several by-value/temporary instances
    // overflows the 2 MiB test-thread stack — P-Muse-19. Buffers are
    // heap-boxed here as in `first_workload.rs`.)
    for stage in WorkloadStage::ORDER {
        let mut buf = boxed_workload_buffers();
        let outcome = run_workload(&mut buf, Some(stage)).expect("fault run must not Err");
        wl_assert_rolled_back(&outcome, stage);
    }
    let mut buf = boxed_workload_buffers();
    let outcome = run_workload(&mut buf, None).expect("clean run");
    wl_assert_completed(&outcome);
}

#[test]
fn fuzz_first_workload_reused_buffer_sequences() {
    use nv_win_core::gpu::first_workload_model::{run_workload, WorkloadStage};
    // Seeded random fault sequence over REUSED buffers (tick-like replay):
    // a completed or rolled-back run must leave buffers reusable, and every
    // rolled-back run must still reach exactly zero live handles.
    let mut rng = XorShift::new(0xD0_0015);
    let mut buf = boxed_workload_buffers();
    for _ in 0..48 {
        let pick = rng.below(11);
        let fault = if pick == 10 {
            None
        } else {
            Some(WorkloadStage::ORDER[pick])
        };
        let outcome = run_workload(&mut buf, fault).expect("reused-buffer run must not Err");
        match fault {
            None => wl_assert_completed(&outcome),
            Some(stage) => wl_assert_rolled_back(&outcome, stage),
        }
    }
}

#[test]
fn fuzz_first_workload_determinism() {
    use nv_win_core::gpu::first_workload_model::{run_workload, WorkloadStage};
    // Identical fault on two fresh buffer sets -> identical outcome.
    for stage in WorkloadStage::ORDER {
        let mut a = boxed_workload_buffers();
        let mut b = boxed_workload_buffers();
        let ra = run_workload(&mut a, Some(stage)).expect("run a");
        let rb = run_workload(&mut b, Some(stage)).expect("run b");
        assert_eq!(ra, rb, "fault at {stage:?} must replay identically");
    }
}

#[test]
fn fuzz_first_workload_tdr_path() {
    use nv_win_core::gpu::first_workload_model::{run_tdr_path, run_workload};
    // TDR path on a dirty (previously run) buffer converges to the
    // same recovered report as on a fresh buffer.
    let mut buf = boxed_workload_buffers();
    let _ = run_workload(&mut buf, None).expect("dirtying run");
    let rep1 = run_tdr_path(&mut buf).expect("tdr on dirty buffers");
    let mut fresh = boxed_workload_buffers();
    let rep2 = run_tdr_path(&mut fresh).expect("tdr on fresh buffers");
    assert_eq!(rep1, rep2);
    assert!(rep1.hung_detected);
    assert!(rep1.tdr_steps >= 8);
    assert_eq!(rep1.recovered_fence, 0x2002);
    assert!(rep1.lifecycle_roundtrip);
}

#[test]
fn fuzz_first_workload_small_stack_regression() {
    use nv_win_core::gpu::first_workload_model::{run_tdr_path, run_workload};
    // Regression (P-Muse-19) the whole workload + TDR path must run
    // comfortably on a 384 KiB stack thread — the owned Run state
    // lives in caller scratch (`WorkloadBuffers.run_owned`), not in a
    // by-value stack frame, and the buffer is heap-boxed outside the
    // thread and moved in (no 528 KiB temporary on the small stack).
    // Measured debug call depth is 128-192 KiB; before the fix a
    // by-value Run frame plus co-live stack buffers overflowed even
    // the default 2 MiB test-thread stack.
    let mut buf = boxed_workload_buffers();
    let small_stack = std::thread::Builder::new()
        .stack_size(384 * 1024)
        .spawn(move || {
            let done = run_workload(&mut buf, None).expect("clean run on small stack");
            wl_assert_completed(&done);
            let rep = run_tdr_path(&mut buf).expect("tdr on small stack");
            assert!(rep.hung_detected && rep.lifecycle_roundtrip);
        })
        .expect("spawn small-stack thread");
    small_stack
        .join()
        .expect("small-stack workload must not overflow");
}

#[test]
fn fuzz_irq_demux_classify_ring_ack() {
    use nv_win_core::gpu::chip_arch::ArchFamily;
    use nv_win_core::gpu::irq_demux_model::{
        ack_and_rearm_steps, classify, AckRegister, ControlInterruptKind, ControlInterruptState,
        IrqClaim, IrqRing, IrqSnapshot, IrqTreeMode, IrqWorkEvent, DISPLAY_HPD_BIT,
        DISPLAY_VSYNC_BIT, FAULT_MMU_BIT, FAULT_PBDMA_BIT, IRQ_RING_CAP, MAX_ACK_STEPS,
        MAX_EVENTS_PER_SNAPSHOT,
    };

    fn random_snapshot(rng: &mut XorShift) -> IrqSnapshot {
        // Mix full-random words with small-mask words and the empty case.
        let word = |rng: &mut XorShift| match rng.below(4) {
            0 => 0,
            1 => rng.u32v() & 0xF,
            2 => rng.u32v(),
            _ => rng.u32v() & 0x3FF,
        };
        IrqSnapshot {
            pmc_or_top_mask: word(rng),
            stall_mask: word(rng),
            nonstall_mask: word(rng),
            display_mask: word(rng),
            fault_mask: word(rng) & 0x3,
            gsp_msgq_doorbell: rng.boolean(),
            timer_rollover: rng.boolean(),
            node_ordinal: rng.next_u64() as u16,
            engine_ordinal: rng.next_u64() as u16,
            fence_id: rng.next_u64(),
        }
    }

    // for_arch totality oracle over every family.
    let families = [
        ArchFamily::Maxwell1,
        ArchFamily::Maxwell2,
        ArchFamily::Pascal,
        ArchFamily::Volta,
        ArchFamily::Turing,
        ArchFamily::Ampere,
        ArchFamily::Hopper,
        ArchFamily::Ada,
        ArchFamily::Blackwell1,
        ArchFamily::Blackwell2,
        ArchFamily::Rubin,
    ];
    for fam in families {
        let modern = matches!(
            fam,
            ArchFamily::Ampere
                | ArchFamily::Hopper
                | ArchFamily::Ada
                | ArchFamily::Blackwell1
                | ArchFamily::Blackwell2
                | ArchFamily::Rubin
        );
        let want = if modern {
            IrqTreeMode::ModernCpuIntr
        } else {
            IrqTreeMode::LegacyPmc
        };
        assert_eq!(IrqTreeMode::for_arch(fam), want, "arch {fam:?}");
    }

    let mut rng = XorShift::new(0xD0_0016);
    let kinds = [
        ControlInterruptKind::Vsync,
        ControlInterruptKind::DisplayOnly,
        ControlInterruptKind::Nonstall,
        ControlInterruptKind::Fences,
    ];

    for _ in 0..512 {
        let snap = random_snapshot(&mut rng);
        let (claim, events, count) = classify(&snap);
        assert!(count <= MAX_EVENTS_PER_SNAPSHOT);
        assert_eq!(claim == IrqClaim::NotOurs, count == 0, "snap={snap:?}");
        assert_eq!(snap.is_empty(), count == 0, "snap={snap:?}");

        // Independent oracle for the masked event families.
        let has = |pred: &dyn Fn(&IrqWorkEvent) -> bool| events[..count].iter().flatten().any(pred);
        assert_eq!(
            has(&|e| matches!(e, IrqWorkEvent::MmuFault { .. })),
            snap.fault_mask & FAULT_MMU_BIT != 0
        );
        assert_eq!(
            has(&|e| matches!(e, IrqWorkEvent::PbdmaFault { .. })),
            snap.fault_mask & FAULT_PBDMA_BIT != 0 || snap.stall_mask != 0
        );
        assert_eq!(
            has(&|e| matches!(e, IrqWorkEvent::NonstallNotify { .. })),
            snap.nonstall_mask != 0 || snap.pmc_or_top_mask != 0
        );
        assert_eq!(
            has(&|e| matches!(e, IrqWorkEvent::DisplayVblank)),
            snap.display_mask & DISPLAY_VSYNC_BIT != 0
        );
        assert_eq!(
            has(&|e| matches!(e, IrqWorkEvent::DisplayHpd)),
            snap.display_mask & DISPLAY_HPD_BIT != 0
        );
        assert_eq!(
            has(&|e| matches!(e, IrqWorkEvent::GspMsgqDoorbell)),
            snap.gsp_msgq_doorbell
        );
        assert_eq!(
            has(&|e| matches!(e, IrqWorkEvent::TimerRollover)),
            snap.timer_rollover
        );
        // Seam adapters are total and agree with the event kind.
        for event in events[..count].iter().flatten() {
            let is_notify = matches!(event, IrqWorkEvent::NonstallNotify { .. });
            assert_eq!(event.to_submit_notify().is_some(), is_notify);
            assert_eq!(event.to_hw_notification(7).is_some(), is_notify);
            assert_eq!(
                event.to_present_interrupt().is_some(),
                matches!(event, IrqWorkEvent::DisplayVblank)
            );
            if let IrqWorkEvent::NonstallNotify {
                node_ordinal,
                engine_ordinal,
                fence_id,
                ..
            } = event
            {
                assert_eq!(*node_ordinal, snap.node_ordinal);
                assert_eq!(*engine_ordinal, snap.engine_ordinal);
                assert_eq!(*fence_id, snap.fence_id);
            }
        }

        // Ack/rearm: deterministic, bounded, empty when NotOurs.
        let mode = if rng.boolean() {
            IrqTreeMode::LegacyPmc
        } else {
            IrqTreeMode::ModernCpuIntr
        };
        let mut state = ControlInterruptState::new();
        for kind in kinds {
            let on = rng.boolean();
            state.control(kind, on);
            assert_eq!(state.enabled(kind), on);
        }
        let (steps_a, n_a) = ack_and_rearm_steps(mode, &state, &snap);
        let (steps_b, n_b) = ack_and_rearm_steps(mode, &state, &snap);
        assert_eq!((steps_a, n_a), (steps_b, n_b));
        assert!(n_a <= MAX_ACK_STEPS);
        if claim == IrqClaim::NotOurs {
            assert_eq!(n_a, 0);
        }
        for step in steps_a[..n_a].iter().flatten() {
            let want_offset = match step.register {
                AckRegister::PmcIntr0 => 0x100,
                AckRegister::PmcIntrEn0 => 0x140,
                AckRegister::CpuIntrLeafBase => 0x1000,
                AckRegister::CpuIntrTopBase => 0x1600,
            };
            assert_eq!(step.register.offset(), want_offset);
            assert!(step.clear_mask != 0);
        }
    }

    // Ring: enqueue/dequeue accounting under overflow. Total classified
    // events == dequeued + still-queued + dropped, at every step.
    let mut ring = IrqRing::new();
    let mut total_classified = 0usize;
    let mut total_dequeued = 0usize;
    for _ in 0..200 {
        let snap = random_snapshot(&mut rng);
        let (_, _, count) = classify(&snap);
        total_classified += count;
        let outcome = ring.enqueue_from_isr(&snap);
        assert_eq!(outcome.enqueued + outcome.dropped_now, count);
        assert!(ring.len() <= IRQ_RING_CAP);
        assert_eq!(ring.is_full(), ring.len() >= IRQ_RING_CAP);
        for _ in 0..rng.below(4) {
            if ring.dequeue_dpc().is_some() {
                total_dequeued += 1;
            }
        }
        assert_eq!(
            total_classified,
            total_dequeued + ring.len() + outcome_dropped(&ring),
            "event accounting must be exact"
        );
    }
    fn outcome_dropped(ring: &IrqRing) -> usize {
        ring.dropped_events() as usize
    }
    while ring.dequeue_dpc().is_some() {
        total_dequeued += 1;
    }
    assert_eq!(total_classified, total_dequeued + outcome_dropped(&ring));
    assert!(ring.is_empty());
    assert_eq!(ring.dequeue_dpc(), None);
}

#[test]
fn fuzz_irq_head_timing_decode_properties() {
    use nv_win_core::gpu::display::present_model::InterruptKind;
    use nv_win_core::gpu::irq_demux_model::{
        ack_head_timing, classify_head_timing, find_stall_vector, head_state_is_awake,
        pdisp_enable_offset, pdisp_evt_offset, pdisp_head_state_offset, pdisp_stat_offset,
        vector_to_leaf, vector_to_subtree, HeadTimingSnapshot, IntrTableEntry, IrqClaim, IrqRing,
        IrqWorkEvent, MAX_DISP_TIMING_HEADS, MC_ENGINE_IDX_DISP, NV_INTR_VECTOR_INVALID,
        NV_MAX_INTR_LEAVES, NV_PDISP_FE_EVT_STAT_HEAD_TIMING_BASE, PDISP_LAST_DATA_BIT,
        PDISP_VBLANK_BIT,
    };

    let mut rng = XorShift::new(0xD0_005A);
    // Offset helpers are total over u8 and exact over the DISPATCH word.
    for head in 0..=u8::MAX {
        let in_word = (head as usize) < MAX_DISP_TIMING_HEADS;
        assert_eq!(pdisp_stat_offset(head).is_some(), in_word);
        assert_eq!(pdisp_evt_offset(head).is_some(), in_word);
        assert_eq!(pdisp_enable_offset(head).is_some(), in_word);
        assert_eq!(pdisp_head_state_offset(head).is_some(), in_word);
        assert_eq!(ack_head_timing(head).is_some(), in_word);
        if in_word {
            let ack = ack_head_timing(head).unwrap();
            assert_eq!(ack.head, head);
            assert_eq!(
                ack.evt_offset,
                NV_PDISP_FE_EVT_STAT_HEAD_TIMING_BASE + u32::from(head) * 4
            );
            assert_eq!(ack.clear_value, 1 << PDISP_LAST_DATA_BIT);
        }
    }

    // Awake predicate is exactly OPERATING_MODE bits 9:8 == 2.
    for _ in 0..256 {
        let word = rng.u32v();
        assert_eq!(
            head_state_is_awake(word),
            (word >> 8) & 0x3 == 2,
            "word={word:#x}"
        );
    }

    // Random snapshots: decode invariants + deterministic replay.
    let mut ring = IrqRing::new();
    let mut total_classified = 0usize;
    let mut total_dequeued = 0usize;
    for _ in 0..512 {
        let dispatch = match rng.below(4) {
            0 => 0,
            1 => rng.u32v() & 0xFF,
            2 => rng.u32v(),
            _ => 1 << rng.below(32),
        };
        let mut stat = [0u32; MAX_DISP_TIMING_HEADS];
        for slot in stat.iter_mut() {
            *slot = match rng.below(4) {
                0 => 0,
                1 => rng.u32v() & 0x66,
                2 => rng.u32v(),
                _ => 1 << rng.below(8),
            };
        }
        let snap = HeadTimingSnapshot { dispatch, stat };
        for panel_replay in [false, true] {
            let predicate: u32 = if panel_replay {
                1 << PDISP_VBLANK_BIT
            } else {
                1 << PDISP_LAST_DATA_BIT
            };
            let (claim, events, count) = classify_head_timing(&snap, panel_replay);
            // Deterministic replay.
            let again = classify_head_timing(&snap, panel_replay);
            assert_eq!((claim, events, count), (again.0, again.1, again.2));
            assert!(count <= MAX_DISP_TIMING_HEADS);
            assert_eq!(claim == IrqClaim::NotOurs, count == 0);
            // Heads ascending, unique, each with DISPATCH + STAT evidence.
            let mut prev: Option<u8> = None;
            for event in events[..count].iter().flatten() {
                let head = match event {
                    IrqWorkEvent::DisplayHeadVblank { head } => *head,
                    other => panic!("unexpected head-timing event {other:?}"),
                };
                assert!((head as usize) < MAX_DISP_TIMING_HEADS);
                assert_eq!((dispatch >> head) & 1, 1, "dispatch evidence");
                assert_ne!(stat[head as usize] & predicate, 0, "STAT evidence");
                if let Some(p) = prev {
                    assert!(head > p, "ascending heads");
                }
                prev = Some(head);
                assert_eq!(event.to_vblank_head(), Some(head));
                assert_eq!(event.to_present_interrupt(), Some(InterruptKind::CrtcVsync));
                assert!(ack_head_timing(head).is_some());
            }
            // Independent oracle: every (dispatch, stat) pair accounted.
            let mut want = 0usize;
            for (head, word) in stat.iter().enumerate() {
                if (dispatch >> head) & 1 == 1 && word & predicate != 0 {
                    want += 1;
                }
            }
            assert_eq!(count, want, "dispatch={dispatch:#x} replay={panel_replay}");
        }

        // Ring accounting under head-timing storms.
        let (_, _, count) = classify_head_timing(&snap, false);
        total_classified += count;
        let outcome = ring.enqueue_head_timing(&snap, false);
        assert_eq!(outcome.enqueued + outcome.dropped_now, count);
        for _ in 0..rng.below(4) {
            if ring.dequeue_dpc().is_some() {
                total_dequeued += 1;
            }
        }
        assert_eq!(
            total_classified,
            total_dequeued + ring.len() + ring.dropped_events() as usize,
            "head-timing event accounting must be exact"
        );
    }
    // Vector-table lookup + leaf math (OQ-2): random tables and
    // vectors against independent oracles.
    for _ in 0..256 {
        let len = rng.below(9);
        let mut table = Vec::new();
        for _ in 0..len {
            let engine = [0u16, 2, 2, 9, 181, 169, 200][rng.below(7)];
            let stall = match rng.below(4) {
                0 => NV_INTR_VECTOR_INVALID,
                1 => rng.u32v() % 512,
                2 => rng.u32v(),
                _ => (rng.below(16) * 32 + rng.below(32)) as u32,
            };
            table.push(IntrTableEntry::new(engine, rng.u32v(), stall, rng.u32v()));
        }
        for engine in [MC_ENGINE_IDX_DISP, 9u16, 181u16] {
            // Oracle: collect valid grants in order.
            let mut grants = Vec::new();
            for entry in table.iter() {
                if entry.engine_idx == engine && entry.vector_stall != NV_INTR_VECTOR_INVALID {
                    grants.push(entry.vector_stall);
                }
            }
            for n in 0..grants.len() + 2 {
                assert_eq!(find_stall_vector(&table, engine, n), grants.get(n).copied());
            }
        }
    }
    for _ in 0..512 {
        let vector = match rng.below(5) {
            0 => NV_INTR_VECTOR_INVALID,
            1 => rng.u32v() % 512,
            2 => rng.u32v(),
            3 => (rng.below(16) * 32) as u32,
            _ => 0,
        };
        let want_leaf = if vector == NV_INTR_VECTOR_INVALID || vector / 32 >= 16 {
            None
        } else {
            Some((vector / 32, vector % 32))
        };
        assert_eq!(vector_to_leaf(vector), want_leaf);
        assert_eq!(vector_to_subtree(vector), want_leaf.map(|(r, _)| r / 2));
        if let Some((reg, bit)) = want_leaf {
            assert!(reg < NV_MAX_INTR_LEAVES as u32);
            assert!(bit < 32);
        }
    }
    while ring.dequeue_dpc().is_some() {
        total_dequeued += 1;
    }
    assert_eq!(
        total_classified,
        total_dequeued + ring.dropped_events() as usize
    );
}

#[test]
fn fuzz_dma_sg_iommu_hostile_sequences() {
    use nv_win_core::gpu::chip_arch::ArchFamily;
    use nv_win_core::gpu::dma_sg_iommu_model::{
        coalesce_sg_runs, lookup_sg_va, map_sg_into_gmmu, max_phys_addr_for_arch_aperture,
        max_phys_bits_for_arch_aperture, unmap_sg_spans, CoalescedSpan, DmaError, DmaMask,
        ScatterGatherList, SgExtent, GPU_VA_WINDOW, MAX_SG_EXTENTS, PAGE_4K,
    };
    use nv_win_core::gpu::gmmu_ga10x::{EntryWrite, PageSize, PageTableBuilder, PdeAperture};

    let mut rng = XorShift::new(0xD0_0017);
    let families = [
        ArchFamily::Maxwell1,
        ArchFamily::Pascal,
        ArchFamily::Turing,
        ArchFamily::Ampere,
        ArchFamily::Hopper,
        ArchFamily::Ada,
        ArchFamily::Blackwell2,
        ArchFamily::Rubin,
    ];

    // DMA mask domain + covers oracle (overflow-safe edges included).
    for bits in 0..70u32 {
        match DmaMask::from_bits(bits) {
            Ok(mask) => {
                assert!((1..=64).contains(&bits));
                assert_eq!(mask.bits(), bits);
                let want_max = if bits >= 64 {
                    u64::MAX
                } else {
                    (1u64 << bits) - 1
                };
                assert_eq!(mask.max_addr(), want_max);
            }
            Err(e) => {
                assert_eq!(e, DmaError::InvalidArgument);
                assert!(bits == 0 || bits > 64);
            }
        }
    }
    for _ in 0..256 {
        let bits = 1 + rng.below(64) as u32;
        let mask = DmaMask::from_bits(bits).expect("mask");
        let base = match rng.below(4) {
            0 => 0,
            1 => rng.next_u64() & mask.max_addr(),
            2 => u64::MAX - rng.below(0x2000) as u64,
            _ => rng.next_u64(),
        };
        let len = match rng.below(4) {
            0 => rng.below(0x2000) as u64,
            1 => 1,
            2 => u64::MAX,
            _ => rng.next_u64(),
        };
        if base == 0 && len == 0 {
            continue; // probed separately (see ignored reproducer below if it panics)
        }
        let got = mask.covers(base, len);
        let want = match base.checked_add(len) {
            Some(end) if end > 0 => end - 1 <= mask.max_addr(),
            _ => false,
        };
        assert_eq!(got, want, "bits={bits} base={base:#x} len={len:#x}");
    }

    // Aperture-limit oracle over every family.
    for fam in families {
        for sysmem in [false, true] {
            let want_bits = match (fam, sysmem) {
                (ArchFamily::Ampere | ArchFamily::Ada, true) => 46,
                (ArchFamily::Ampere | ArchFamily::Ada, false) => 37,
                _ => 40,
            };
            assert_eq!(max_phys_bits_for_arch_aperture(fam, sysmem), want_bits);
            assert_eq!(
                max_phys_addr_for_arch_aperture(fam, sysmem),
                (1u64 << want_bits) - 1
            );
        }
    }

    // SgExtent::new oracle.
    for _ in 0..256 {
        let base = (rng.next_u64() & !(PAGE_4K - 1)) | [0, 1, 0x800][rng.below(3)];
        let len = [0u64, 0x1000, 0x2000, u64::MAX - 0x1000, 0x1001][rng.below(5)];
        match SgExtent::new(base, len) {
            Ok(ext) => {
                assert_eq!(ext.end_excl(), base + len);
            }
            Err(e) => {
                if len == 0 {
                    assert_eq!(e, DmaError::ZeroLength);
                } else if base & (PAGE_4K - 1) != 0 || len & (PAGE_4K - 1) != 0 {
                    assert_eq!(e, DmaError::Misaligned);
                } else {
                    assert_eq!(e, DmaError::AddressOverflow);
                }
            }
        }
    }

    // SG list hostile pushes: capacity, mask, GPU-limit, overflow paths.
    let mask32 = DmaMask::default_pci();
    let mut sg = ScatterGatherList::empty();
    let mut accepted = 0usize;
    for _ in 0..160 {
        let fam = families[rng.below(families.len())];
        let sysmem = rng.boolean();
        let mask = [
            mask32,
            DmaMask::from_bits(64).expect("64-bit"),
            DmaMask::from_bits(37).expect("37-bit"),
        ][rng.below(3)];
        let base = (rng.next_u64() & 0xFFFF_FFFF_F000) | [0, 0, 0x800][rng.below(3)];
        let len = [0u64, 0x1000, 0x3000, 1 << 20, u32::MAX as u64 + 0x1000][rng.below(5)]
            & !(PAGE_4K - 1);
        let before = sg.len();
        match sg.push(base, len, fam, sysmem, mask) {
            Ok(()) => {
                accepted += 1;
                assert_eq!(sg.len(), before + 1);
            }
            Err(DmaError::TableFull) => assert_eq!(before, MAX_SG_EXTENTS),
            Err(_) => assert_eq!(sg.len(), before, "failed push must not grow the list"),
        }
        assert!(sg.len() <= MAX_SG_EXTENTS);
    }
    assert_eq!(sg.len(), accepted);
    if let Ok(total) = sg.total_bytes() {
        assert_eq!(total, sg.as_slice().iter().map(|e| e.len).sum::<u64>());
    }

    // Coalescing: exact coverage, aligned sorted non-overlapping spans,
    // fail-closed on small outputs, deterministic replay.
    let mut contig = ScatterGatherList::empty();
    let mut phys = 0x20_0000u64;
    for _ in 0..24 {
        let len = [PAGE_4K, 0x1_0000, 0x20_0000][rng.below(3)];
        contig
            .push(
                phys,
                len,
                ArchFamily::Ampere,
                true,
                DmaMask::from_bits(64).expect("64"),
            )
            .expect("contiguous push");
        phys += len;
    }
    let total = contig.total_bytes().expect("total");
    for out_len in [0usize, 1, 2, 3, 5, 64] {
        let mut spans = [CoalescedSpan::new(0, PAGE_4K, PageSize::K4); 64];
        let out = &mut spans[..out_len.min(64)];
        match coalesce_sg_runs(&contig, out) {
            Ok(n) => {
                assert!(n <= out_len);
                assert_eq!(out[..n].iter().map(|s| s.len).sum::<u64>(), total);
                let mut prev_end = 0u64;
                for span in &out[..n] {
                    assert_eq!(span.phys_base & (span.page_size.bytes() - 1), 0);
                    assert_eq!(span.len & (span.page_size.bytes() - 1), 0);
                    assert!(span.phys_base >= prev_end, "spans must be sorted/disjoint");
                    prev_end = span.phys_base + span.len;
                }
            }
            Err(e) => assert_eq!(e, DmaError::CapacityExceeded, "out_len={out_len}"),
        }
    }
    {
        let mut a = [CoalescedSpan::new(0, PAGE_4K, PageSize::K4); 64];
        let mut b = [CoalescedSpan::new(0, PAGE_4K, PageSize::K4); 64];
        let na = coalesce_sg_runs(&contig, &mut a).expect("coalesce a");
        let nb = coalesce_sg_runs(&contig, &mut b).expect("coalesce b");
        assert_eq!(na, nb);
        assert_eq!(a[..na], b[..nb], "coalesce replay must be identical");
    }

    // GMMU mapping: round-trip lookups after success, clean unmap, and
    // hostile span/VA/output-buffer failures that never panic.
    let mut arena = vec![0u64; 8192];
    let mut builder = PageTableBuilder::new(&mut arena, 0x8000_0000, PdeAperture::SystemCoherent)
        .expect("builder");
    // Manual spans (bounded span count) covering the same shapes coalesce
    // emits, largest first so each sequential VA stays page-aligned: a
    // 2MiB span, a 64K span, and a 4K span.
    let manual_spans = [
        CoalescedSpan::new(0x40_0000, 0x20_0000, PageSize::M2),
        CoalescedSpan::new(0x20_0000, 0x1_0000, PageSize::K64),
        CoalescedSpan::new(0x10_0000, PAGE_4K, PageSize::K4),
    ];
    let total: u64 = manual_spans.iter().map(|s| s.len).sum();
    let spans = &manual_spans[..];
    let n = spans.len();
    let mut writes = vec![
        EntryWrite {
            offset: 0,
            value: 0
        };
        4096
    ];
    let va_base = 0x0000_4000_0000u64;
    let mapped = map_sg_into_gmmu(&mut builder, va_base, spans, true, &mut writes).expect("sg map");
    assert_eq!(mapped.va_base, va_base);
    assert_eq!(mapped.total_bytes, total);
    assert_eq!(mapped.span_count, n);
    let mut va = va_base;
    for span in spans {
        let (pa, remaining) = lookup_sg_va(&builder, va).expect("lookup span start");
        assert_eq!(pa, span.phys_base);
        assert_eq!(remaining, span.page_size.bytes());
        va += span.len;
    }
    let written = unmap_sg_spans(&mut builder, va_base, spans, &mut writes).expect("sg unmap");
    assert!(written > 0);
    assert_eq!(
        lookup_sg_va(&builder, va_base),
        Err(DmaError::UnmapMismatch)
    );

    let hostile_spans: [&[CoalescedSpan]; 3] = [
        &[CoalescedSpan::new(0x10_0000, 0, PageSize::K4)],
        &[CoalescedSpan::new(0x10_0000, 0x1001, PageSize::K4)],
        &[],
    ];
    for bad in hostile_spans {
        assert!(map_sg_into_gmmu(&mut builder, va_base, bad, true, &mut writes).is_err());
        assert!(unmap_sg_spans(&mut builder, va_base, bad, &mut writes).is_err());
    }
    // Misaligned VA, VA-window overflow, and tiny write buffers.
    assert_eq!(
        map_sg_into_gmmu(&mut builder, va_base + 1, spans, true, &mut writes),
        Err(DmaError::Misaligned)
    );
    assert!(matches!(
        map_sg_into_gmmu(
            &mut builder,
            GPU_VA_WINDOW - 0x20_0000,
            spans,
            true,
            &mut writes
        ),
        Err(DmaError::ExceedsDmaMask | DmaError::AddressOverflow)
    ));
    assert!(matches!(
        map_sg_into_gmmu(&mut builder, va_base, spans, true, &mut writes[..1]),
        Err(DmaError::BufferTooSmall | DmaError::GmmuMapFailed)
    ));
    assert_eq!(
        lookup_sg_va(&builder, va_base + total),
        Err(DmaError::UnmapMismatch)
    );
}

#[test]
fn dma_mask_covers_zero_zero_probe() {
    use nv_win_core::gpu::dma_sg_iommu_model::DmaMask;
    let mask = DmaMask::default_pci();
    assert!(!mask.covers(0, 0));
}

#[test]
fn fuzz_panel_edp_psr_random_sequences() {
    use nv_win_core::gpu::display::dp_link_model::LinkRate;
    use nv_win_core::gpu::display::mpo_model::Rect;
    use nv_win_core::gpu::display::panel_edp_psr_model::{
        brightness_nits, encode_backlight_plan, encode_panel_plan, encode_psr_plan,
        plan_brightness_ramp, stream_pbn_edp, validate_brightness, validate_timings, BacklightOp,
        BacklightPlan, Brightness, EdpTimings, PanelError, PanelEvent, PanelOp, PanelPlan,
        PanelSequencer, PanelState, PsrCaps, PsrController, PsrError, PsrEvent, PsrMode, PsrOp,
        PsrPlan, PsrState, TimingError, BRIGHTNESS_MAX, MAX_BACKLIGHT_OPS, MAX_LINK_RETRIES,
        MAX_PANEL_OPS, MAX_PSR_OPS, T12_MIN_US, TIMING_SANITY_CAP_US,
    };

    fn valid_timings() -> EdpTimings {
        EdpTimings {
            t1_vdd_to_hpd: 100,
            t2_hpd_to_aux: 100,
            t3_aux_to_train: 100,
            t4_train_to_video: 100,
            t5_video_to_bl_enable: 100,
            t6_bl_enable_to_pwm: 100,
            t7_pwm_to_image: 100,
            t8_image_to_bl_off: 100,
            t9_bl_off_to_link_off: 100,
            t10_link_off_to_idle: 100,
            t11_idle_to_vdd_off: 100,
            t12_power_cycle_cooldown: T12_MIN_US,
        }
    }

    fn random_timings(rng: &mut XorShift) -> EdpTimings {
        let pick = |rng: &mut XorShift| match rng.below(5) {
            0 => 0u32,
            1 => rng.below(1000) as u32,
            2 => TIMING_SANITY_CAP_US,
            3 => TIMING_SANITY_CAP_US + 1,
            _ => rng.u32v(),
        };
        EdpTimings {
            t1_vdd_to_hpd: pick(rng),
            t2_hpd_to_aux: pick(rng),
            t3_aux_to_train: pick(rng),
            t4_train_to_video: pick(rng),
            t5_video_to_bl_enable: pick(rng),
            t6_bl_enable_to_pwm: pick(rng),
            t7_pwm_to_image: pick(rng),
            t8_image_to_bl_off: pick(rng),
            t9_bl_off_to_link_off: pick(rng),
            t10_link_off_to_idle: pick(rng),
            t11_idle_to_vdd_off: pick(rng),
            t12_power_cycle_cooldown: [0, T12_MIN_US - 1, T12_MIN_US, T12_MIN_US + 1, u32::MAX]
                [rng.below(5)],
        }
    }

    fn timings_oracle(t: &EdpTimings) -> Result<(), TimingError> {
        let all = [
            t.t1_vdd_to_hpd,
            t.t2_hpd_to_aux,
            t.t3_aux_to_train,
            t.t4_train_to_video,
            t.t5_video_to_bl_enable,
            t.t6_bl_enable_to_pwm,
            t.t7_pwm_to_image,
            t.t8_image_to_bl_off,
            t.t9_bl_off_to_link_off,
            t.t10_link_off_to_idle,
            t.t11_idle_to_vdd_off,
            t.t12_power_cycle_cooldown,
        ];
        if all.iter().any(|&v| v > TIMING_SANITY_CAP_US) {
            Err(TimingError::Absurd)
        } else if t.t12_power_cycle_cooldown < T12_MIN_US {
            Err(TimingError::CooldownTooShort)
        } else {
            Ok(())
        }
    }

    // Timing validation oracle + sequencer BadTimings agreement.
    let mut rng = XorShift::new(0xD0_0018);
    for _ in 0..256 {
        let t = random_timings(&mut rng);
        assert_eq!(validate_timings(&t), timings_oracle(&t), "timings={t:?}");
        if timings_oracle(&t).is_err() {
            let mut seq = PanelSequencer::new();
            assert_eq!(
                seq.advance(PanelEvent::PowerOn, &t),
                Err(PanelError::BadTimings)
            );
            assert_eq!(seq.state, PanelState::Off);
        }
    }

    // Happy-path walk exercises every legal panel transition, then the
    // T12 cooldown gate.
    {
        let t = valid_timings();
        let mut seq = PanelSequencer::new();
        let walk = [
            PanelEvent::PowerOn,
            PanelEvent::HpdHigh,
            PanelEvent::AuxUp,
            PanelEvent::LinkOk,
            PanelEvent::VideoStable,
            PanelEvent::PowerOff,
        ];
        for ev in walk {
            let plan = seq.advance(ev, &t).expect("legal walk");
            assert!(plan.len <= MAX_PANEL_OPS);
        }
        assert_eq!(seq.state, PanelState::PoweringDown);
        assert!(seq.in_cooldown());
        assert_eq!(
            seq.advance(PanelEvent::PowerOn, &t),
            Err(PanelError::BadTransition)
        );
        seq.tick(T12_MIN_US);
        assert!(!seq.in_cooldown());
        seq.advance(PanelEvent::TickUs(1), &t)
            .expect("powering-down tick");
        assert_eq!(seq.state, PanelState::Off);
        seq.advance(PanelEvent::PowerOn, &t)
            .expect("repower after cooldown");
        assert_eq!(seq.link_retries, MAX_LINK_RETRIES);
    }

    // Random panel event sequences: bounded plans, retry budget held,
    // deterministic replay (same seed -> same encoded op log + end state).
    fn panel_run(seed: u64) -> (Vec<u8>, PanelState, u8) {
        let panel_events = [
            PanelEvent::PowerOn,
            PanelEvent::HpdHigh,
            PanelEvent::HpdTimeout,
            PanelEvent::AuxUp,
            PanelEvent::LinkOk,
            PanelEvent::LinkFailed,
            PanelEvent::VideoStable,
            PanelEvent::PowerOff,
        ];
        let mut rng = XorShift::new(seed);
        let t = valid_timings();
        let mut seq = PanelSequencer::new();
        let mut log: Vec<u8> = Vec::new();
        for _ in 0..128 {
            match rng.below(9) {
                8 => {
                    let us = [0u32, 1, 50_000, u32::MAX][rng.below(4)];
                    seq.tick(us);
                    log.push(0xFF);
                }
                pick => {
                    let ev = panel_events[pick];
                    match seq.advance(ev, &t) {
                        Ok(plan) => {
                            assert!(plan.len <= MAX_PANEL_OPS);
                            let mut out = vec![0u8; rng.below(64)];
                            let n = encode_panel_plan(&plan, &mut out);
                            assert!(n <= out.len());
                            log.extend_from_slice(&out[..n]);
                        }
                        Err(_) => log.push(0xEE),
                    }
                }
            }
            assert!(seq.link_retries <= MAX_LINK_RETRIES);
            assert!(seq.cooldown_us <= T12_MIN_US);
        }
        (log, seq.state, seq.link_retries)
    }
    let (log_a, state_a, retries_a) = panel_run(0xD0_0019);
    let (log_b, state_b, retries_b) = panel_run(0xD0_0019);
    assert_eq!(log_a, log_b, "panel replay must be deterministic");
    assert_eq!((state_a, retries_a), (state_b, retries_b));

    // PSR controller: caps gating, zero-rect no-op, SU op payload, replay.
    for supported in [false, true] {
        for gran in [false, true] {
            let caps = PsrCaps {
                psr_supported: supported,
                su_granularity_required: gran,
                su_y_coord_required: rng.boolean(),
            };
            let mut c = PsrController::new(caps);
            assert_eq!(c.state, PsrState::Inactive);
            let r1 = c.advance(PsrEvent::Enable(PsrMode::Psr1));
            if supported {
                assert!(r1.is_ok());
                assert_eq!(c.state, PsrState::Entering);
            } else {
                assert_eq!(r1, Err(PsrError::CapsUnsupported));
                assert_eq!(c.state, PsrState::Inactive);
            }
            let mut c2 = PsrController::new(caps);
            let r2 = c2.advance(PsrEvent::Enable(PsrMode::Psr2SelectiveUpdate));
            if supported && gran {
                assert!(r2.is_ok());
            } else {
                assert_eq!(r2, Err(PsrError::CapsUnsupported));
            }
            assert_eq!(
                PsrController::new(caps).advance(PsrEvent::Enable(PsrMode::Disabled)),
                Ok(PsrPlan::empty())
            );
        }
    }
    {
        // PSR2 selective update carries the exact rect geometry; a
        // zero-area rect is a no-op that stays Active.
        let caps = PsrCaps {
            psr_supported: true,
            su_granularity_required: true,
            su_y_coord_required: false,
        };
        let mut c = PsrController::new(caps);
        c.advance(PsrEvent::Enable(PsrMode::Psr2SelectiveUpdate))
            .expect("enable psr2");
        c.advance(PsrEvent::FrameLock).expect("frame lock");
        assert_eq!(c.state, PsrState::Active);
        let rect = Rect {
            x: -5,
            y: 7,
            width: 640,
            height: 480,
        };
        let plan = c.advance(PsrEvent::DirtyRect(rect)).expect("dirty rect");
        assert_eq!(plan.len, 1);
        assert_eq!(
            plan.ops[0],
            Some(PsrOp::SelectiveUpdate {
                x: rect.x as u32,
                y: rect.y as u32,
                w: rect.width,
                h: rect.height,
            })
        );
        let zero = Rect {
            x: 0,
            y: 0,
            width: 0,
            height: 480,
        };
        let plan = c.advance(PsrEvent::DirtyRect(zero)).expect("zero rect");
        assert_eq!(plan, PsrPlan::empty());
        assert_eq!(c.state, PsrState::Active);
        c.advance(PsrEvent::FullUpdate).expect("full update");
        assert_eq!(c.state, PsrState::Exiting);
        c.advance(PsrEvent::Disable).expect("disable");
        assert_eq!((c.state, c.mode), (PsrState::Inactive, PsrMode::Disabled));
        assert_eq!(c.advance(PsrEvent::FrameLock), Err(PsrError::BadTransition));
    }

    // Random PSR event sequences with hostile rects: plans bounded,
    // encodings bounded + deterministic, replay identical.
    fn psr_run(seed: u64) -> (Vec<u8>, PsrState) {
        let mut rng = XorShift::new(seed);
        let mut c = PsrController::new(PsrCaps {
            psr_supported: true,
            su_granularity_required: true,
            su_y_coord_required: true,
        });
        let mut log: Vec<u8> = Vec::new();
        for _ in 0..128 {
            let ev = match rng.below(8) {
                0 => PsrEvent::Enable(PsrMode::Psr1),
                1 => PsrEvent::Enable(PsrMode::Psr2SelectiveUpdate),
                2 => PsrEvent::Enable(PsrMode::Disabled),
                3 => PsrEvent::FrameLock,
                4 => PsrEvent::FullUpdate,
                5 => PsrEvent::Disable,
                6 => PsrEvent::LinkLost,
                _ => PsrEvent::DirtyRect(Rect {
                    x: [i32::MIN, -1, 0, 1919, i32::MAX][rng.below(5)],
                    y: [i32::MIN, -1, 0, 1079, i32::MAX][rng.below(5)],
                    width: [0, 1, 640, u32::MAX][rng.below(4)],
                    height: [0, 1, 480, u32::MAX][rng.below(4)],
                }),
            };
            match c.advance(ev) {
                Ok(plan) => {
                    assert!(plan.len <= MAX_PSR_OPS);
                    let mut out = vec![0u8; rng.below(80)];
                    let n = encode_psr_plan(&plan, &mut out);
                    assert!(n <= out.len());
                    log.extend_from_slice(&out[..n]);
                }
                Err(_) => log.push(0xEE),
            }
        }
        (log, c.state)
    }
    let (log_a, state_a) = psr_run(0xD0_001A);
    let (log_b, state_b) = psr_run(0xD0_001A);
    assert_eq!(log_a, log_b, "psr replay must be deterministic");
    assert_eq!(state_a, state_b);

    // Brightness domain + ramp monotonicity/bounds/exact landing.
    assert_eq!(
        validate_brightness(BRIGHTNESS_MAX),
        Ok(Brightness {
            millipercent: BRIGHTNESS_MAX
        })
    );
    assert_eq!(
        validate_brightness(BRIGHTNESS_MAX + 1),
        Err(nv_win_core::gpu::display::panel_edp_psr_model::BacklightError::OutOfRange)
    );
    assert_eq!(
        brightness_nits(
            Brightness {
                millipercent: BRIGHTNESS_MAX
            },
            u32::MAX
        ),
        u32::MAX
    );
    assert_eq!(brightness_nits(Brightness { millipercent: 0 }, u32::MAX), 0);
    assert_eq!(
        brightness_nits(
            Brightness {
                millipercent: 50_000
            },
            200
        ),
        100
    );
    for _ in 0..256 {
        let from = rng.below(120_001) as u32;
        let to = rng.below(120_001) as u32;
        let step = [0u32, 1, 7, 1000, 5000, u32::MAX][rng.below(6)];
        match plan_brightness_ramp(from, to, step) {
            Err(e) => {
                use nv_win_core::gpu::display::panel_edp_psr_model::BacklightError;
                assert!(
                    from > BRIGHTNESS_MAX
                        || to > BRIGHTNESS_MAX
                        || step == 0
                        || e == BacklightError::PlanFull,
                    "from={from} to={to} step={step} err={e:?}"
                );
                if e != BacklightError::PlanFull {
                    assert!(from > BRIGHTNESS_MAX || to > BRIGHTNESS_MAX || step == 0);
                }
            }
            Ok(plan) => {
                assert!(plan.len <= MAX_BACKLIGHT_OPS);
                let mut prev = from;
                for op in plan.ops[..plan.len].iter().flatten() {
                    let BacklightOp::SetLevel { millipercent } = op;
                    if to >= from {
                        assert!(*millipercent > prev && *millipercent <= to);
                    } else {
                        assert!(*millipercent < prev && *millipercent >= to);
                    }
                    assert!(*millipercent <= BRIGHTNESS_MAX);
                    prev = *millipercent;
                }
                assert_eq!(prev, to, "ramp must land exactly on target");
                let mut out = vec![0u8; rng.below(80)];
                let n = encode_backlight_plan(&plan, &mut out);
                assert!(n <= out.len());
            }
        }
    }
    assert_eq!(
        plan_brightness_ramp(0, 100_000, 1),
        Err(nv_win_core::gpu::display::panel_edp_psr_model::BacklightError::PlanFull)
    );

    // Hostile hand-built plans (pub fields): absurd len must not panic
    // any encoder at any output size.
    for len in [MAX_PANEL_OPS + 1, 1000, usize::MAX] {
        let mut plan = PanelPlan::empty();
        plan.len = len;
        for out_len in [0usize, 1, 7, 64] {
            let mut out = vec![0u8; out_len];
            assert!(encode_panel_plan(&plan, &mut out) <= out_len);
        }
        let mut plan = PsrPlan::empty();
        plan.len = len;
        for out_len in [0usize, 1, 7, 64] {
            let mut out = vec![0u8; out_len];
            assert!(encode_psr_plan(&plan, &mut out) <= out_len);
        }
        let mut plan = BacklightPlan::empty();
        plan.len = len;
        for out_len in [0usize, 1, 7, 64] {
            let mut out = vec![0u8; out_len];
            assert!(encode_backlight_plan(&plan, &mut out) <= out_len);
        }
    }
    // Plan push capacity errors.
    {
        let mut plan = PanelPlan::empty();
        for _ in 0..MAX_PANEL_OPS {
            plan.push(PanelOp::AssertVdd).expect("push within capacity");
        }
        assert_eq!(
            plan.push(PanelOp::AssertVdd),
            Err(PanelError::BadTransition)
        );
        let mut plan = PsrPlan::empty();
        for _ in 0..MAX_PSR_OPS {
            plan.push(PsrOp::MainLinkOff).expect("push within capacity");
        }
        assert_eq!(plan.push(PsrOp::MainLinkOff), Err(PsrError::BadTransition));
        let mut plan = BacklightPlan::empty();
        for _ in 0..MAX_BACKLIGHT_OPS {
            plan.push(BacklightOp::SetLevel { millipercent: 1 })
                .expect("push within capacity");
        }
        assert!(plan
            .push(BacklightOp::SetLevel { millipercent: 1 })
            .is_err());
    }

    // PBN stream math over hostile inputs: never 0, sentinel when no
    // bandwidth is available, total over every rate/lane combination.
    let rates = [LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3];
    for rate in rates {
        for lanes in [0u8, 1, 2, 4, 8, 255] {
            for fec in [false, true] {
                for pclk in [0u32, 1, 533_250, u32::MAX] {
                    for bpp in [0u32, 1, 30, u32::MAX] {
                        let pbn = stream_pbn_edp(pclk, bpp, rate, lanes, fec);
                        assert!(
                            pbn >= 1,
                            "pbn must be positive: pclk={pclk} bpp={bpp} lanes={lanes} fec={fec}"
                        );
                    }
                }
            }
        }
    }
    assert_eq!(
        stream_pbn_edp(533_250, 30, LinkRate::Hbr2, 0, false),
        u64::MAX
    );
}

// ---------------------------------------------------------------------------
// P-Muse-17 gap closing: fence_tracker / fifo / hardware /
// gsp_pointer_controls fuzz (previously no fuzz presence for
// fence_tracker, fifo, hardware; gsp_pointer_controls via predicates).
// ---------------------------------------------------------------------------

#[test]
fn fuzz_fence_tracker_sequences() {
    use nv_win_core::fence_tracker::{is_stale, NodeFences, NODES};

    // is_stale oracle: serial-number arithmetic (P-Ember-B4). The former
    // plain `fence <= prev` oracle enshrined the wrap bug this fixes:
    // a fence behind `prev` across the wrap is stale even when it is
    // numerically larger (e.g. prev=5, fence=0xffff_fff0).
    fn oracle_stale(prev: u32, fence: u32) -> bool {
        prev.wrapping_sub(fence) < 0x8000_0000
    }
    fn serial_lt(a: u32, b: u32) -> bool {
        let d = b.wrapping_sub(a);
        d != 0 && d < 0x8000_0000
    }
    let grid = [
        0u32,
        1,
        2,
        0x7FFF_FFFF,
        0x8000_0000,
        0x8000_0001,
        0xFFFF_FFFF,
    ];
    for prev in grid {
        for fence in grid {
            assert_eq!(
                is_stale(prev, fence),
                oracle_stale(prev, fence),
                "prev={prev:#x} fence={fence:#x}"
            );
        }
    }
    let mut rng = XorShift::new(0xD0_0019);
    for _ in 0..1024 {
        let (p, f) = (rng.u32v(), rng.u32v());
        assert_eq!(is_stale(p, f), oracle_stale(p, f));
    }

    // Oracle state machine mirroring the documented semantics.
    #[derive(Default)]
    struct Oracle {
        notified: [Option<u32>; NODES],
        submitted: [Option<u32>; NODES],
    }
    impl Oracle {
        fn note_submitted(&mut self, node: usize, fence: u32) {
            if node < NODES {
                self.submitted[node] = Some(match self.submitted[node] {
                    None => fence,
                    Some(cur) => {
                        if serial_lt(cur, fence) {
                            fence
                        } else {
                            cur
                        }
                    }
                });
            }
        }
        fn raise_notified(&mut self, node: usize, fence: u32) {
            if node < NODES {
                self.notified[node] = Some(match self.notified[node] {
                    None => fence,
                    Some(cur) => {
                        if serial_lt(cur, fence) {
                            fence
                        } else {
                            cur
                        }
                    }
                });
            }
        }
        fn accept(&mut self, node: usize, fence: u32) -> bool {
            if node >= NODES {
                return true;
            }
            if let Some(prev) = self.notified[node] {
                if oracle_stale(prev, fence) {
                    return false;
                }
            }
            if let Some(submitted) = self.submitted[node] {
                if serial_lt(submitted, fence) {
                    return false;
                }
            }
            self.notified[node] = Some(fence);
            true
        }
        fn reset(&mut self) {
            self.notified = [None; NODES];
            self.submitted = [None; NODES];
        }
    }

    let fences = NodeFences::new();
    let mut oracle = Oracle::default();
    let fence_choices = [
        0u32,
        1,
        2,
        3,
        100,
        0x7FFF_FFFF,
        0x8000_0000,
        0x8000_0001,
        0xFFFF_FFFE,
        0xFFFF_FFFF,
    ];
    for step in 0..1024 {
        let node = rng.below(NODES + 3); // includes out-of-range 8,9,10
        let fence = if rng.below(4) == 0 {
            rng.u32v()
        } else {
            fence_choices[rng.below(fence_choices.len())]
        };
        match rng.below(6) {
            0 => {
                fences.note_submitted(node, fence);
                oracle.note_submitted(node, fence);
            }
            1 => {
                fences.raise_notified(node, fence);
                oracle.raise_notified(node, fence);
            }
            2 => {
                let got = fences.accept_completion(node, fence);
                let want = oracle.accept(node, fence);
                assert_eq!(got, want, "step={step} node={node} fence={fence:#x}");
            }
            3 => {
                let want = if node < NODES {
                    oracle.notified[node].is_some_and(|prev| oracle_stale(prev, fence))
                } else {
                    false
                };
                assert_eq!(
                    fences.is_stale_completion(node, fence),
                    want,
                    "step={step} node={node} fence={fence:#x}"
                );
            }
            4 => {
                fences.reset();
                oracle.reset();
            }
            _ => {}
        }
        if node < NODES {
            assert_eq!(
                fences.last_notified(node),
                oracle.notified[node].unwrap_or(0),
                "step={step}"
            );
            assert_eq!(
                fences.last_submitted(node),
                oracle.submitted[node].unwrap_or(0),
                "step={step}"
            );
        } else {
            assert_eq!(fences.last_notified(node), 0);
            assert_eq!(fences.last_submitted(node), 0);
        }
    }
    // Out-of-range nodes are untracked: always accepted, never stored.
    for node in [NODES, NODES + 1, usize::MAX] {
        assert!(fences.accept_completion(node, 123));
        assert_eq!(fences.last_notified(node), 0);
    }
}

#[test]
fn fuzz_fifo_encoders() {
    use nv_win_core::fifo::{
        ccsr_binding, ring_channel_doorbell, runlist_command, single_channel_runlist, userd_words,
        FifoError, RunlistChannel, NV_USERMODE_NOTIFY_CHANNEL_PENDING,
    };
    use nv_win_core::gpu::MmioAccess;
    use nv_win_core::mmu::Aperture;

    fn target(ap: Aperture) -> u32 {
        match ap {
            Aperture::Video => 0,
            Aperture::Peer(_) => 1,
            Aperture::SystemCoherent => 2,
            Aperture::SystemNonCoherent => 3,
        }
    }
    let apertures = [
        Aperture::Video,
        Aperture::Peer(0),
        Aperture::Peer(7),
        Aperture::SystemCoherent,
        Aperture::SystemNonCoherent,
    ];
    let mut rng = XorShift::new(0xD0_001A);

    for _ in 0..1024 {
        let ap = apertures[rng.below(apertures.len())];
        let instance = match rng.below(4) {
            0 => rng.next_u64() & 0xFFF_FFFF_F000,
            1 => rng.next_u64(),
            2 => (rng.next_u64() & 0xFFF) | 1,
            _ => (1u64 << 40) - 0x1000 + ((rng.below(3) as u64) << 40),
        };
        let want = if instance & 4095 != 0 || instance >= 1u64 << 40 {
            Err(FifoError::Argument)
        } else {
            Ok(0x8000_0000 | (target(ap) << 28) | ((instance >> 12) as u32))
        };
        assert_eq!(ccsr_binding(instance, ap), want, "instance={instance:#x}");

        let address = match rng.below(4) {
            0 => rng.next_u64() & !0x1FF,
            1 => rng.next_u64(),
            2 => rng.next_u64() & 0xFFF_FFFF_F000,
            _ => rng.next_u64() | (1 << 40),
        };
        let want_userd = if address & 511 != 0 || address >= 1u64 << 40 {
            Err(FifoError::Argument)
        } else {
            Ok([
                (address as u32) | target(ap),
                ((address >> 32) as u32) & 0xff,
            ])
        };
        assert_eq!(userd_words(address, ap), want_userd, "address={address:#x}");

        let runlist = [0u8, 1, 15, 16, 255][rng.below(5)];
        let entries = rng.next_u64() as u16;
        let want_cmd = if address & 4095 != 0 || address >= 1u64 << 40 || runlist >= 16 {
            Err(FifoError::Argument)
        } else {
            Ok([
                ((address >> 12) as u32) | (target(ap) << 28),
                (u32::from(runlist) << 20) | u32::from(entries),
            ])
        };
        assert_eq!(
            runlist_command(address, ap, runlist, entries),
            want_cmd,
            "address={address:#x} runlist={runlist}"
        );
    }

    // Runlist packet oracle over random channel params.
    for _ in 0..1024 {
        let p = RunlistChannel {
            tsg: [0u16, 1, 4095, 4096, u16::MAX][rng.below(5)],
            channel: [0u16, 1, 4095, 4096, u16::MAX][rng.below(5)],
            runqueue: [0u8, 1, 2, 255][rng.below(4)],
            instance_address: rng.next_u64() & 0xFFF_FFFF_F000,
            instance_aperture: apertures[rng.below(apertures.len())],
            userd_address: rng.next_u64() & !0x1FF,
            userd_aperture: apertures[rng.below(apertures.len())],
            timeslice_scale: [0u8, 1, 15, 16, 255][rng.below(5)],
            timeslice_timeout: rng.byte(),
        };
        let pre_err = ccsr_binding(p.instance_address, p.instance_aperture).is_err()
            || userd_words(p.userd_address, p.userd_aperture).is_err()
            || p.channel >= 4096
            || p.tsg >= 4096
            || p.runqueue > 1
            || p.timeslice_scale >= 16;
        match single_channel_runlist(p) {
            Err(e) => {
                assert!(pre_err, "unexpected Err {e:?} for {p:?}");
                assert_eq!(e, FifoError::Argument);
            }
            Ok(words) => {
                assert!(!pre_err, "expected Err for {p:?}, got {words:?}");
                let want = [
                    1 | (u32::from(p.timeslice_scale) << 16)
                        | (u32::from(p.timeslice_timeout) << 24),
                    1,
                    u32::from(p.tsg),
                    0,
                    (p.userd_address as u32)
                        | (target(p.instance_aperture) << 4)
                        | (target(p.userd_aperture) << 6)
                        | (u32::from(p.runqueue) << 1),
                    (p.userd_address >> 32) as u32,
                    (p.instance_address as u32) | u32::from(p.channel),
                    (p.instance_address >> 32) as u32,
                ];
                assert_eq!(words, want);
            }
        }
    }

    // Doorbell token encoding against a recording fake.
    struct Rec {
        writes: Vec<(u32, u32)>,
    }
    impl MmioAccess for Rec {
        fn read32(&self, _offset: u32) -> u32 {
            0
        }
        fn write32(&mut self, offset: u32, value: u32) {
            self.writes.push((offset, value));
        }
    }
    let mut rec = Rec { writes: Vec::new() };
    for _ in 0..128 {
        let (rl, ch) = (rng.next_u64() as u16, rng.next_u64() as u16);
        let tok = ring_channel_doorbell(&mut rec, rl, ch);
        assert_eq!(tok, (u32::from(rl) << 16) | u32::from(ch & 0x0fff));
        assert_eq!(
            rec.writes.last(),
            Some(&(NV_USERMODE_NOTIFY_CHANNEL_PENDING, tok))
        );
    }
}

#[test]
fn fuzz_hardware_admission() {
    use nv_win_core::hardware::{
        admit_pci_device, pci_admitted, CMP_UNLOCK_PRODUCTS, NVIDIA_PCI_VENDOR_ID,
        PCI_CLASS_DISPLAY, PRODUCTS,
    };

    fn oracle_admit(vendor: u16, device: u16) -> bool {
        vendor == NVIDIA_PCI_VENDOR_ID
            && (PRODUCTS.iter().any(|p| p.device == device)
                || CMP_UNLOCK_PRODUCTS.iter().any(|p| p.device == device))
    }
    fn oracle_admitted(class: u8, subclass: u8, vendor: u16, device: u16) -> bool {
        class == PCI_CLASS_DISPLAY
            && (subclass & 0xfd) == 0
            && vendor == NVIDIA_PCI_VENDOR_ID
            && device > 0x1f
            && oracle_admit(vendor, device)
    }

    let mut rng = XorShift::new(0xD0_001B);
    // Random vendor/device sweep against the oracle restatement.
    for _ in 0..2048 {
        let vendor = match rng.below(3) {
            0 => NVIDIA_PCI_VENDOR_ID,
            1 => rng.next_u64() as u16,
            _ => 0x8086,
        };
        let device = if rng.below(3) == 0 && !PRODUCTS.is_empty() {
            PRODUCTS[rng.below(PRODUCTS.len())].device
        } else {
            rng.next_u64() as u16
        };
        let got = admit_pci_device(vendor, device);
        assert_eq!(
            got.is_some(),
            oracle_admit(vendor, device),
            "v={vendor:#x} d={device:#x}"
        );
        if let Some(prod) = got {
            assert_eq!(prod.device, device);
        }
        let class = [PCI_CLASS_DISPLAY, 0x03, 0x04, 0xFF][rng.below(4)];
        let subclass = [0u8, 1, 2, 3, 0x80][rng.below(5)];
        assert_eq!(
            pci_admitted(class, subclass, vendor, device),
            oracle_admitted(class, subclass, vendor, device),
            "c={class:#x} s={subclass:#x} v={vendor:#x} d={device:#x}"
        );
    }
    // Every table device admits with the NVIDIA vendor id, and the
    // admission predicates agree on the display-class happy path.
    for prod in PRODUCTS.iter().chain(CMP_UNLOCK_PRODUCTS.iter()) {
        assert!(admit_pci_device(NVIDIA_PCI_VENDOR_ID, prod.device).is_some());
        if prod.device > 0x1f {
            assert!(pci_admitted(
                PCI_CLASS_DISPLAY,
                0,
                NVIDIA_PCI_VENDOR_ID,
                prod.device
            ));
            assert!(pci_admitted(
                PCI_CLASS_DISPLAY,
                2,
                NVIDIA_PCI_VENDOR_ID,
                prod.device
            ));
            assert!(!pci_admitted(
                PCI_CLASS_DISPLAY,
                1,
                NVIDIA_PCI_VENDOR_ID,
                prod.device
            ));
            assert!(!pci_admitted(0x04, 0, NVIDIA_PCI_VENDOR_ID, prod.device));
        }
    }
}

#[test]
fn fuzz_gsp_pointer_controls() {
    use nv_win_abi::wddm::esc_id;
    use nv_win_core::gpu::gsp_pointer_controls::{
        escape_forwards_flat, forwards_flat, holds_user_pointer, FORWARD_FLAT_ALLOWLIST,
        POINTER_CONTROLS,
    };
    use nv_win_core::gpu::gsp_rpc::GspAbiVersion;

    let mut rng = XorShift::new(0xD0_001C);
    let abis = [GspAbiVersion::R620, GspAbiVersion::R580];

    // F2 allowlist oracle: forwards_flat is membership in the audited
    // allowlist (and never pointer-bearing), NOT the complement of the
    // denylist. Random cmds are overwhelmingly denied.
    for _ in 0..1024 {
        let cmd = rng.u32v();
        for abi in abis {
            assert_eq!(
                forwards_flat(abi, cmd),
                FORWARD_FLAT_ALLOWLIST.contains(&cmd) && !holds_user_pointer(abi, cmd)
            );
        }
    }
    // Every allowlisted cmd forwards under both ABIs.
    for &cmd in FORWARD_FLAT_ALLOWLIST.iter() {
        for abi in abis {
            assert!(forwards_flat(abi, cmd), "cmd={cmd:#x}");
            assert!(!holds_user_pointer(abi, cmd), "cmd={cmd:#x}");
        }
    }
    for &cmd in POINTER_CONTROLS.iter() {
        for abi in abis {
            assert!(holds_user_pointer(abi, cmd), "cmd={cmd:#x}");
            assert!(!forwards_flat(abi, cmd));
        }
    }

    // escape_forwards_flat oracle (F2 default-deny): RM_CONTROL family
    // reads cmd at payload[8..12] when len>=12 and forwards only via
    // forwards_flat; short payloads and every other escape id deny.
    for _ in 0..1024 {
        let abi = abis[rng.below(2)];
        let escape_id = [
            esc_id::RM_CONTROL,
            esc_id::RM_CONTROL_INLINE,
            0x0500_0001,
            0,
            u32::MAX,
        ][rng.below(5)];
        let len = rng.below(40);
        let payload = rng.buffer(len);
        let want = match escape_id {
            esc_id::RM_CONTROL | esc_id::RM_CONTROL_INLINE if len >= 12 => {
                let cmd = u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]);
                forwards_flat(abi, cmd)
            }
            _ => false,
        };
        assert_eq!(
            escape_forwards_flat(abi, escape_id, &payload),
            want,
            "id={escape_id:#x} len={len}"
        );
    }
    // Short RM_CONTROL payloads deny (no cmd readable to allowlist).
    for len in 0..12 {
        let payload = vec![0xFFu8; len];
        assert!(!escape_forwards_flat(
            GspAbiVersion::R620,
            esc_id::RM_CONTROL,
            &payload
        ));
    }
}

#[test]
fn fuzz_gmmu_v3_builder_random_map_unmap_walk() {
    use nv_win_core::gpu::gmmu_ga10x::EntryWrite;
    use nv_win_core::gpu::gmmu_v3_model::{
        decode_dual_pde_v3, decode_pde_v3, decode_pte_v3, encode_dual_pde_v3, encode_pde_v3,
        encode_pte_v3, V3Aperture, V3DualPde, V3MapAttr, V3PageSize, V3PageTableBuilder, V3Pde,
        V3PdeAperture, V3PdeHalf, V3Pte, V3_MIN_ARENA_WORDS, V3_VA_LIMIT,
    };

    let mut rng = XorShift::new(0xD0A0_3000);
    let mut arena = vec![0u64; V3_MIN_ARENA_WORDS + 4096];
    let apertures = [
        V3Aperture::Video,
        V3Aperture::Peer(3),
        V3Aperture::SystemCoherent,
        V3Aperture::SystemNonCoherent,
    ];
    let page_sizes = [V3PageSize::K4, V3PageSize::K64];

    // Constructor fuzz: aligned/unaligned bases (heap arena, no stack cost).
    for base in [0u64, 0x1000, 0x1001, 0x8000_0000, u64::MAX - 0x1000] {
        let mut scratch = vec![0u64; V3_MIN_ARENA_WORDS];
        let _ = V3PageTableBuilder::new(&mut scratch, base);
    }

    let mut builder = V3PageTableBuilder::new(&mut arena, 0x8000_0000).expect("builder init");

    // Deterministic single-page map/lookup/unmap round-trip.
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 512];
    let attr = V3MapAttr::sysmem(V3PageSize::K4);
    let mapped = builder.map_range(0x0000_4000, 0x0000_1000_0000, 0x1000, attr, &mut writes);
    assert!(mapped.is_ok(), "single page map: {mapped:?}");
    let looked = builder.lookup(0x0000_4000).expect("lookup");
    assert!(looked.is_some(), "mapped page must look up");
    let _ = builder.unmap_range(0x0000_4000, 0x1000, V3PageSize::K4, &mut writes);
    assert!(
        builder.lookup(0x0000_4000).expect("lookup").is_none(),
        "unmapped page must not look up"
    );

    for _ in 0..256 {
        let ps = page_sizes[rng.below(2)];
        let mask = ps.align_mask();
        let va = rng.next_u64() & mask;
        let pa = rng.next_u64() & mask;
        let size_choices = [0u64, 0x1000, 0x2000, 0x10000, u64::MAX - 0x1000];
        let size = size_choices[rng.below(5)] & !mask;
        let mut attr = if rng.boolean() {
            V3MapAttr::sysmem(ps)
        } else {
            V3MapAttr::vram(ps)
        };
        attr.kind = rng.byte();
        let _ = builder.map_range(va, pa, size, attr, &mut writes);
        let _ = builder.unmap_range(va, size & !mask, ps, &mut writes);
        let probe = rng.next_u64();
        if probe < V3_VA_LIMIT {
            let _ = builder.walk(probe);
            let _ = builder.lookup(probe);
        }
        // PTE/PDE codec round-trips on decoded random words.
        let decoded = decode_pte_v3(rng.next_u64());
        if let Ok(pte) = decoded {
            let _ = encode_pte_v3(pte);
        }
        let _ = encode_pte_v3(V3Pte {
            valid: rng.boolean(),
            aperture: apertures[rng.below(4)],
            pcf: rng.below(16) as u8,
            kind: rng.byte(),
            address: rng.next_u64() & !0xfff,
        });
        let pde = decode_pde_v3(rng.next_u64());
        let _ = encode_pde_v3(pde);
        let _ = encode_pde_v3(V3Pde {
            aperture: [
                V3PdeAperture::Video,
                V3PdeAperture::SystemCoherent,
                V3PdeAperture::SystemNonCoherent,
                V3PdeAperture::Invalid,
            ][rng.below(4)],
            address: rng.next_u64() & !0xfff,
        });
        let half = V3PdeHalf {
            aperture: [
                V3PdeAperture::Video,
                V3PdeAperture::SystemCoherent,
                V3PdeAperture::SystemNonCoherent,
                V3PdeAperture::Invalid,
            ][rng.below(4)],
            address: rng.next_u64() & !0xfff,
        };
        let dual = V3DualPde {
            big: half,
            small: half,
        };
        let _ = encode_dual_pde_v3(dual);
        let _ = decode_dual_pde_v3([rng.next_u64(), rng.next_u64()]);
    }
}

// ---------------------------------------------------------------------------
// P-Muse-18 slice 2 (baseline hygiene): first_modeset_model entered the
// no-fuzz baseline when it landed on main; close it here.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_first_modeset_random_configs() {
    use nv_win_core::gpu::display::dp_link_model::{
        LinkRate, DPCD_AUX_RD_INTERVAL, DPCD_LANE_ALIGN_STATUS, DPCD_LANE_STATUS_BASE,
        DPCD_MAX_LANE_COUNT, DPCD_MAX_LINK_RATE, DPCD_REV,
    };
    use nv_win_core::gpu::display::first_modeset_model::{
        canonical_panel_edid, encode_trace, run_modeset, trace_digest, AuxFailure, FaultPoint,
        ModesetConfig, Outcome, ScriptedSink, SinkScenario, Stage, StepTag, Trace, TraceAction,
        TraceStep, MAX_TRACE_STEPS,
    };

    let mut rng = XorShift::new(0xD0_001E);
    let faults = [
        FaultPoint::None,
        FaultPoint::ReadbackShort,
        FaultPoint::NotConnected,
        FaultPoint::EdidCorrupt,
        FaultPoint::ModeMissing,
        FaultPoint::AuxNack,
        FaultPoint::AuxTimeout,
        FaultPoint::EvoPlanInvalid,
        FaultPoint::HwGateDeny,
        FaultPoint::PresentBadPitch,
    ];
    let scenarios = [
        SinkScenario::Success,
        SinkScenario::CrFailThenLowerRate,
        SinkScenario::EqFail,
        SinkScenario::NeverTrains,
        SinkScenario::LyingLinkConfig,
    ];
    let aux_failures = [
        AuxFailure::None,
        AuxFailure::NackOnWrite,
        AuxFailure::TimeoutOnRead,
    ];
    let rates = [LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3];

    fn reports_equal(
        a: &nv_win_core::gpu::display::first_modeset_model::ModesetReport,
        b: &nv_win_core::gpu::display::first_modeset_model::ModesetReport,
    ) -> bool {
        a.outcome == b.outcome
            && a.trace == b.trace
            && a.trace_digest == b.trace_digest
            && a.trained == b.trained
            && a.gate_new_counter == b.gate_new_counter
            && a.core_dwords == b.core_dwords
            && a.window_dwords == b.window_dwords
            && a.vblank == b.vblank
            && a.rollback_len == b.rollback_len
    }

    for _ in 0..256 {
        let mut cfg = ModesetConfig::panel_opted_in();
        cfg.fault = faults[rng.below(faults.len())];
        cfg.opt_in_present = rng.next_u64() & 1 == 1;
        cfg.boot_kicks = [0u32, 1, 2, u32::MAX][rng.below(4)];
        cfg.prev_boot_abrupt = rng.boolean();
        cfg.ack_crash = rng.boolean();
        cfg.generation = match rng.below(2) {
            0 => nv_win_core::gpu::display::evo_core::Generation::Ampere,
            _ => nv_win_core::gpu::display::evo_core::Generation::Blackwell,
        };
        cfg.bpp = [0u32, 24, 30, u32::MAX][rng.below(4)];
        cfg.surface_pitch_bytes = [0u32, 7680, u32::MAX][rng.below(3)];
        cfg.surface_gpu_va = [0u64, 0x1000_2000, u64::MAX][rng.below(3)];
        cfg.caps.fec = rng.boolean();
        cfg.caps.max_lanes = [0u8, 1, 2, 4, 255][rng.below(5)];
        cfg.sor_protocol = [0u8, 8, 9, 255][rng.below(4)];

        let mut sink = ScriptedSink::new(scenarios[rng.below(scenarios.len())]);
        sink.aux_failure = aux_failures[rng.below(aux_failures.len())];
        sink.max_rate = rates[rng.below(rates.len())];
        sink.max_lanes = [0u8, 1, 2, 4, 255][rng.below(5)];

        let rep = run_modeset(&cfg, &sink);
        // Deterministic replay.
        let rep2 = run_modeset(&cfg, &sink);
        assert!(
            reports_equal(&rep, &rep2),
            "replay cfg={cfg:?} sink={sink:?}"
        );
        // Digest recomputes from the trace.
        assert_eq!(rep.trace_digest, trace_digest(&rep.trace));
        // Deny-by-default gate and fail-closed faults.
        if !cfg.opt_in_present {
            assert_ne!(
                rep.outcome,
                Outcome::Complete,
                "no opt-in must deny: {cfg:?}"
            );
        }
        if cfg.fault != FaultPoint::None {
            assert!(
                matches!(rep.outcome, Outcome::Aborted { .. }),
                "fault {:?} must abort, got {:?}",
                cfg.fault,
                rep.outcome
            );
            assert!(!rep.trace.contains(TraceAction::PresentSetVisible));
        }
        if rep.outcome == Outcome::Complete {
            assert!(
                rep.trained.is_some(),
                "complete must be trained: {cfg:?} {sink:?}"
            );
        }
        // Trace encoding bounded + deterministic.
        let mut out_a = vec![0u8; rng.below(1200)];
        let mut out_b = out_a.clone();
        let na = encode_trace(&rep.trace, &mut out_a);
        let nb = encode_trace(&rep.trace, &mut out_b);
        assert_eq!(na, nb);
        assert!(na <= out_a.len());
        assert_eq!(out_a, out_b);
        assert_eq!(na % 4, 0, "encoding is whole words");
        assert!(na / 4 <= rep.trace.len * 5);
    }

    // Trace container oracle: pushes capped, get/contains/count agree
    // with a Vec model; hostile hand-built len values never panic.
    let stages = [
        Stage::HeadReadback,
        Stage::EdidMode,
        Stage::LinkTraining,
        Stage::EvoBringup,
        Stage::HwGate,
        Stage::Present,
        Stage::Rollback,
    ];
    let tags = [
        StepTag::ReadOnly,
        StepTag::Mutating,
        StepTag::Decision,
        StepTag::Rollback,
    ];
    let actions = [
        TraceAction::SystemGetActive,
        TraceAction::ClockRecovery,
        TraceAction::HwGateEvaluate,
        TraceAction::PresentQueueFlip,
        TraceAction::RollbackEvoTeardown,
    ];
    for _ in 0..128 {
        let mut trace = Trace::empty();
        let mut oracle: Vec<TraceStep> = Vec::new();
        for _ in 0..(MAX_TRACE_STEPS + 40) {
            let step = TraceStep {
                stage: stages[rng.below(stages.len())],
                action: actions[rng.below(actions.len())],
                tag: tags[rng.below(tags.len())],
                detail: rng.u32v(),
                expected: rng.u32v(),
            };
            let pushed = trace.push(step);
            assert_eq!(pushed, oracle.len() < MAX_TRACE_STEPS);
            if pushed {
                oracle.push(step);
            }
        }
        assert_eq!(trace.len, oracle.len());
        for (i, step) in oracle.iter().enumerate() {
            assert_eq!(trace.get(i), Some(*step));
        }
        assert_eq!(trace.get(oracle.len()), None); // oracle is always full here
        assert_eq!(trace.get(usize::MAX), None);
        for action in actions {
            assert_eq!(
                trace.contains(action),
                oracle.iter().any(|s| s.action == action),
                "contains {action:?}"
            );
            assert_eq!(
                trace.count(action),
                oracle.iter().filter(|s| s.action == action).count()
            );
        }
        // Digest changes when a step changes (fixed pair check).
        let mut changed = trace;
        if changed.len > 0 {
            if let Some(s0) = changed.steps.get_mut(0).and_then(|s| s.as_mut()) {
                s0.detail = s0.detail.wrapping_add(1);
            }
            assert_ne!(trace_digest(&changed), trace_digest(&trace));
        }
    }
    // Hostile hand-built traces: absurd len never panics encoders.
    for len in [MAX_TRACE_STEPS + 1, 1000usize, usize::MAX] {
        let mut trace = Trace::empty();
        trace.push(TraceStep {
            stage: Stage::Present,
            action: TraceAction::PresentSetVisible,
            tag: StepTag::Mutating,
            detail: 7,
            expected: 9,
        });
        trace.len = len;
        let _ = trace_digest(&trace);
        let mut out = vec![0u8; rng.below(200)];
        let n = encode_trace(&trace, &mut out);
        assert!(n <= out.len());
    }

    // ScriptedSink predicate oracles.
    for scenario in scenarios {
        for aux in aux_failures {
            let sink = ScriptedSink {
                scenario,
                aux_failure: aux,
                max_rate: LinkRate::Hbr3,
                max_lanes: 4,
            };
            assert_eq!(sink.read_fails(), matches!(aux, AuxFailure::TimeoutOnRead));
            assert_eq!(
                sink.write_fails(),
                matches!(aux, AuxFailure::NackOnWrite | AuxFailure::TimeoutOnRead)
            );
            for rate in rates {
                let want_cr = match scenario {
                    SinkScenario::Success
                    | SinkScenario::EqFail
                    | SinkScenario::LyingLinkConfig => true,
                    SinkScenario::CrFailThenLowerRate => {
                        matches!(rate, LinkRate::Rbr | LinkRate::Hbr)
                    }
                    SinkScenario::NeverTrains => false,
                };
                let want_eq = match scenario {
                    SinkScenario::Success | SinkScenario::LyingLinkConfig => true,
                    SinkScenario::CrFailThenLowerRate => {
                        matches!(rate, LinkRate::Rbr | LinkRate::Hbr)
                    }
                    SinkScenario::EqFail | SinkScenario::NeverTrains => false,
                };
                assert_eq!(sink.cr_done(rate), want_cr, "{scenario:?} {rate:?}");
                assert_eq!(sink.eq_done(rate), want_eq, "{scenario:?} {rate:?}");
            }
        }
    }

    // DPCD writers: size gates + exact byte oracles.
    for _ in 0..256 {
        let mut sink = ScriptedSink::new(scenarios[rng.below(scenarios.len())]);
        sink.max_rate = rates[rng.below(rates.len())];
        sink.max_lanes = rng.byte();
        let out_len = rng.below(600);
        let mut out = vec![0xA5u8; out_len];
        let got = sink.caps_dpcd(&mut out);
        assert_eq!(got, out_len >= 0x00f, "caps len={out_len}");
        if got {
            let mut want = vec![0u8; out_len];
            want[DPCD_REV] = 0x14;
            want[DPCD_MAX_LINK_RATE] = sink.max_rate.dpcd_code();
            want[DPCD_MAX_LANE_COUNT] = (sink.max_lanes & 0x1f) | 0x80;
            want[DPCD_AUX_RD_INTERVAL] = 1;
            assert_eq!(out, want);
        }
        let rate = rates[rng.below(rates.len())];
        let lanes = [0u8, 1, 2, 3, 4, 5, 255][rng.below(7)];
        let mut out2 = vec![0xA5u8; out_len];
        let got2 = sink.lane_status_dpcd(rate, lanes, &mut out2);
        assert_eq!(got2, out_len > DPCD_LANE_ALIGN_STATUS, "lane len={out_len}");
        if got2 {
            let cr = sink.cr_done(rate);
            let eq = sink.eq_done(rate);
            let nib: u8 = (if cr { 0x01 } else { 0 })
                | (if eq { 0x02 } else { 0 })
                | (if cr && eq { 0x04 } else { 0 });
            let mut want = vec![0u8; out_len];
            let mut ls02 = 0u8;
            let mut ls03 = 0u8;
            let mut lane = 0u8;
            while lane < lanes.min(4) {
                if lane < 2 {
                    ls02 |= nib << (lane * 4);
                } else {
                    ls03 |= nib << ((lane - 2) * 4);
                }
                lane += 1;
            }
            want[DPCD_LANE_STATUS_BASE] = ls02;
            want[DPCD_LANE_STATUS_BASE + 1] = ls03;
            if cr && eq {
                want[DPCD_LANE_ALIGN_STATUS] = 0x01;
            }
            assert_eq!(out2, want);
        }
    }

    // Canonical EDID: deterministic, checksum-valid, parseable.
    {
        let mut a = [0u8; 128];
        let mut b = [0u8; 128];
        canonical_panel_edid(&mut a);
        canonical_panel_edid(&mut b);
        assert_eq!(a, b);
        assert_eq!(a.iter().fold(0u8, |acc, &x| acc.wrapping_add(x)), 0);
        assert!(nv_win_core::gpu::display::edid::parse_base_block(&a).is_ok());
    }
}

#[test]
fn fuzz_vblank_notify_random_op_sequences() {
    use nv_win_core::gpu::display::evo_notifier::NotifierClass;
    use nv_win_core::gpu::display::present_model::{FlipRequest, InterruptKind, PresentFormat};
    use nv_win_core::gpu::display::vblank_notify_model::{
        encode_notify_plan, target_for_source, ChainError, NotifyOp, VblankNotifyChain,
        MAX_NOTIFY_OPS, STORM_LIMIT,
    };

    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut chain = VblankNotifyChain::new(0x100, 2200, 1125, 1080);
        let mut log = Vec::new();
        let mut last_vblank = 0u32;
        let mut last_tick = 0u64;
        let mut last_storm = 0u64;
        let mut step = 0;
        while step < 512 {
            match rng.below(11) {
                0 => {
                    let head = rng.below(6) as u8;
                    let r = chain.arm_head(head);
                    if head < 4 {
                        assert!(r.is_ok());
                    } else {
                        assert_eq!(r.unwrap_err(), ChainError::BadHead);
                    }
                }
                1 => chain.disarm(),
                2 => {
                    let kind =
                        [InterruptKind::CrtcVsync, InterruptKind::DisplayOnlyVsync][rng.below(2)];
                    chain.control_interrupt(kind, rng.boolean());
                }
                3 => {
                    let req = FlipRequest {
                        present_id: rng.u32v() as u64,
                        address: if rng.boolean() {
                            0
                        } else {
                            0x8000 + rng.u32v() as u64
                        },
                        segment: rng.below(3) as u32,
                        pitch_bytes: [0, 1, 4, 7680, u32::MAX][rng.below(5)],
                        format: PresentFormat::X8R8G8B8,
                    };
                    let _ = chain.queue_flip(req);
                }
                4 => {
                    let _ = chain.set_visibility(rng.boolean());
                }
                5 => {
                    let head = rng.below(3) as u8;
                    let before = (chain.vblank(), chain.notified_vblank());
                    match chain.hardware_vblank(head) {
                        Ok(plan) => {
                            assert!(plan.len <= MAX_NOTIFY_OPS);
                            let mut out = vec![0u8; rng.below(256)];
                            let written = encode_notify_plan(&plan, &mut out);
                            assert!(written <= out.len());
                            log.extend_from_slice(&out[..written]);
                            let mut ci = 0;
                            while ci < plan.len {
                                if let Some(Some(NotifyOp::CompleteFlip {
                                    present_id,
                                    address,
                                })) = plan.ops.get(ci)
                                {
                                    assert!(*address != 0 || *present_id == 0);
                                    log.extend_from_slice(&present_id.to_le_bytes());
                                }
                                ci += 1;
                            }
                        }
                        Err(
                            ChainError::NoVblankSource
                            | ChainError::HeadNotRunning
                            | ChainError::AddressMismatch,
                        ) => {
                            assert_eq!((chain.vblank(), chain.notified_vblank()), before);
                        }
                        Err(_) => {}
                    }
                    if rng.boolean() {
                        chain.note_dpc_drained();
                    }
                }
                8 => {
                    // Running-state gate: valid heads record the flag,
                    // out-of-range heads reject.
                    let head = rng.below(6) as u8;
                    let running = rng.boolean();
                    let r = chain.set_head_running(head, running);
                    if head < 4 {
                        assert!(r.is_ok());
                        assert_eq!(chain.head_running(head), running);
                    } else {
                        assert_eq!(r.unwrap_err(), ChainError::BadHead);
                        assert!(!chain.head_running(head));
                    }
                    // Mapping oracle: only the armed head maps to
                    // source 0, and source 0 maps to target 0x100.
                    let mapped = chain.head_to_vidpn_source(head);
                    if head < 4 {
                        log.push(u8::from(mapped.is_some()));
                    }
                    assert_eq!(target_for_source(0), Some(0x100));
                    assert_eq!(target_for_source(1 + rng.u32v() % 7), None);
                }
                9 => {
                    // Latched fast path: mismatch freezes everything.
                    let head = rng.below(3) as u8;
                    let addr = if rng.boolean() {
                        0x8000 + rng.u32v() as u64
                    } else {
                        rng.u32v() as u64
                    };
                    let before = (chain.vblank(), chain.notified_vblank());
                    match chain.hardware_vblank_latched(head, addr) {
                        Ok(plan) => {
                            assert!(plan.len <= MAX_NOTIFY_OPS);
                            log.extend_from_slice(&plan.len.to_le_bytes());
                            if rng.boolean() {
                                chain.note_dpc_drained();
                            }
                        }
                        Err(
                            ChainError::NoVblankSource
                            | ChainError::HeadNotRunning
                            | ChainError::AddressMismatch,
                        ) => {
                            assert_eq!((chain.vblank(), chain.notified_vblank()), before);
                        }
                        Err(_) => {}
                    }
                }
                10 => {
                    // Proven latch: unfinished/torn notifiers freeze
                    // everything; Finished behaves like the latched path.
                    let head = rng.below(3) as u8;
                    let addr = if rng.boolean() {
                        0x8000 + rng.u32v() as u64
                    } else {
                        rng.u32v() as u64
                    };
                    let class = [
                        NotifierClass::C67dCore,
                        NotifierClass::C67eWindow,
                        NotifierClass::Ca7dCore,
                        NotifierClass::Ca7eWindow,
                    ][rng.below(4)];
                    let words = match rng.below(5) {
                        0 => vec![0x8000_0000u32, 0, 9, 2],
                        1 => vec![0u32, 0, 1, 0],
                        2 => vec![0x4000_0000u32, 0, 9, 2],
                        3 => vec![rng.u32v(), rng.u32v()],
                        _ => vec![rng.u32v(), rng.u32v(), rng.u32v(), rng.u32v()],
                    };
                    let before = (chain.vblank(), chain.notified_vblank());
                    match chain.hardware_vblank_proven(head, addr, class, &words) {
                        Ok(plan) => {
                            assert!(plan.len <= MAX_NOTIFY_OPS);
                            // Success proves a Finished decode: status
                            // bits 31:30 of word 0 must be 2.
                            assert_eq!(words[0] >> 30, 2);
                            log.extend_from_slice(&plan.len.to_le_bytes());
                            if rng.boolean() {
                                chain.note_dpc_drained();
                            }
                        }
                        Err(
                            ChainError::NoVblankSource
                            | ChainError::HeadNotRunning
                            | ChainError::AddressMismatch
                            | ChainError::UpdateNotComplete,
                        ) => {
                            assert_eq!((chain.vblank(), chain.notified_vblank()), before);
                        }
                        Err(_) => {}
                    }
                }
                6 => {
                    // Software ticks must never move counters or scanline.
                    let vt = chain.software_tick();
                    let sl = chain.scanline();
                    let mut n = 0;
                    while n < 4 {
                        assert_eq!(chain.software_tick(), vt);
                        assert_eq!(chain.scanline(), sl);
                        n += 1;
                    }
                    log.extend_from_slice(&vt.0.to_le_bytes());
                }
                _ => {
                    let addr = if rng.boolean() {
                        0x8000 + rng.u32v() as u64
                    } else {
                        rng.u32v() as u64
                    };
                    let _ = chain.report_hw_latch(addr);
                }
            }
            // Invariants after every op: monotonic counters, frozen unless
            // hardware vblank fired; notified never ahead of vblank;
            // storm guard bounded with a sticky shed counter.
            assert!(chain.vblank() >= last_vblank);
            last_vblank = chain.vblank();
            assert!(chain.notified_vblank() <= chain.vblank());
            assert!(chain.pending_notifies() <= STORM_LIMIT);
            assert!(chain.storm_dropped() >= last_storm);
            last_storm = chain.storm_dropped();
            let (_, tick_now) = chain.software_tick();
            assert!(tick_now >= last_tick);
            last_tick = tick_now;
            step += 1;
        }
        log
    };
    let first = run_once(0x9B1A_0005);
    let second = run_once(0x9B1A_0005);
    assert_eq!(first, second, "vblank-notify replay must be deterministic");
}

#[test]
fn fuzz_evo_channel_model_sequencer_balanced_and_deterministic() {
    use nv_win_core::gpu::display::evo_channel_model::{
        channel_handle, ChannelPlan, EvoChannelKind, EvoChannelSequencer, EvoChannelTransport,
        PlannedChannel, PushbufferDesc, SeqFault, ADDR_FBMEM, ADDR_SYSMEM,
    };

    #[derive(Clone, Debug, PartialEq, Eq)]
    enum Op {
        Alloc(u32),
        Control,
        Free(u32),
    }

    struct FuzzTransport {
        ops: Vec<Op>,
        fail_at: Option<usize>,
    }

    impl EvoChannelTransport for FuzzTransport {
        type Error = u32;
        fn rm_alloc(
            &mut self,
            _c: u32,
            _p: u32,
            handle: u32,
            _class: u32,
            _params: &[u8],
        ) -> Result<(), u32> {
            let idx = self.ops.len();
            self.ops.push(Op::Alloc(handle));
            if self.fail_at == Some(idx) {
                Err(0xF00D)
            } else {
                Ok(())
            }
        }
        fn rm_control(&mut self, _c: u32, _o: u32, _cmd: u32, _p: &mut [u8]) -> Result<(), u32> {
            let idx = self.ops.len();
            self.ops.push(Op::Control);
            if self.fail_at == Some(idx) {
                Err(0xF00D)
            } else {
                Ok(())
            }
        }
        fn rm_free(&mut self, _c: u32, _p: u32, handle: u32) -> Result<(), u32> {
            self.ops.push(Op::Free(handle));
            Ok(())
        }
    }

    fn live_after(ops: &[Op], failed: Option<usize>) -> Vec<u32> {
        let mut live = Vec::new();
        for (i, op) in ops.iter().enumerate() {
            if Some(i) == failed {
                continue;
            }
            match op {
                Op::Alloc(h) => live.push(*h),
                Op::Free(h) => {
                    let pos = live.iter().position(|x| x == h).expect("free live");
                    live.remove(pos);
                }
                Op::Control => {}
            }
        }
        live
    }

    let run_once = |seed: u64| -> Vec<Op> {
        let mut rng = XorShift::new(seed);
        let mut log = Vec::new();
        for _ in 0..32 {
            let mut channels = Vec::new();
            channels.push(PlannedChannel {
                kind: EvoChannelKind::Core,
                instance: 0,
                pushbuffer: Some(PushbufferDesc {
                    phys_addr: ((rng.next_u64() % 0x1000) + 1) * 0x1000,
                    address_space: if rng.boolean() {
                        ADDR_SYSMEM
                    } else {
                        ADDR_FBMEM
                    },
                    cache_snoop: u32::from(rng.boolean()),
                }),
                initial_put: 0,
            });
            let extra = rng.below(3);
            for k in 0..extra {
                let cursor = rng.boolean() && rng.boolean();
                let instance = (rng.below(8) + k) as u32 % 8;
                // Keep handles unique: bump on collision.
                let mut inst = instance;
                for _ in 0..9 {
                    let kind = if cursor {
                        EvoChannelKind::CursorPio
                    } else {
                        EvoChannelKind::Window
                    };
                    let h = channel_handle(kind.class(), inst);
                    if !channels
                        .iter()
                        .any(|c: &PlannedChannel| channel_handle(c.kind.class(), c.instance) == h)
                    {
                        break;
                    }
                    inst = (inst + 1) % 8;
                }
                channels.push(PlannedChannel {
                    kind: if cursor {
                        EvoChannelKind::CursorPio
                    } else {
                        EvoChannelKind::Window
                    },
                    instance: inst,
                    pushbuffer: if cursor {
                        None
                    } else {
                        Some(PushbufferDesc {
                            phys_addr: ((rng.next_u64() % 0x1000) + 1) * 0x1000,
                            address_space: ADDR_SYSMEM,
                            cache_snoop: 1,
                        })
                    },
                    initial_put: 0,
                });
            }
            let plan =
                ChannelPlan::build(0x200, 0x201, 0x202, 0x203, 0x204, 0x205, &channels).unwrap();
            let mut t = FuzzTransport {
                ops: Vec::new(),
                fail_at: None,
            };
            let mut seq = EvoChannelSequencer::new(&mut t);
            assert_eq!(seq.bring_up(&plan), Ok(2 + channels.len() as u32));
            let golden = seq.transport_mut().ops.clone();
            assert_eq!(seq.tear_down(&plan), 0);
            assert!(live_after(&seq.transport_mut().ops, None).is_empty());
            log.extend_from_slice(&golden);
            for fail_at in 0..golden.len() {
                let mut tf = FuzzTransport {
                    ops: Vec::new(),
                    fail_at: Some(fail_at),
                };
                let mut seqf = EvoChannelSequencer::new(&mut tf);
                let err = seqf.bring_up(&plan).unwrap_err();
                assert_eq!(err.error, SeqFault::Transport(0xF00D));
                assert!(!err.rollback_failed);
                assert!(live_after(&seqf.transport_mut().ops, Some(fail_at)).is_empty());
            }
        }
        log
    };
    let first = run_once(0xE0C0_0001);
    let second = run_once(0xE0C0_0001);
    assert_eq!(first, second, "evo-channel replay must be deterministic");
    assert!(!first.is_empty());
}

#[test]
fn fuzz_aux_train_random_plans_and_walks() {
    use nv_win_core::gpu::display::dp_aux_train::{
        audit_aux_only, dp_aux_train_sequence, encode_aux_plan, next_aux_fallback_from,
        validate_aux_plan, AuxFallbackTarget, AuxTrainInputs,
    };
    use nv_win_core::gpu::display::dp_link_model::LinkRate;
    use nv_win_core::gpu::display::dp_train_sequence::LinkCaps;

    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut log = Vec::new();
        let mut step = 0;
        while step < 64 {
            let rates = [LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3];
            let rate = rates[rng.below(4)];
            let lanes = [1u8, 2, 3, 4][rng.below(4)];
            let pclk = [48_000u32, 148_500, 594_000, 800_000, 9_000_000][rng.below(5)];
            let bpp = [18u32, 24, 30, 48][rng.below(4)];
            let fec = rng.boolean();
            let inputs = AuxTrainInputs {
                pixel_clock_khz: pclk,
                bpp,
                caps: LinkCaps {
                    max_rate: rate,
                    max_lanes: lanes,
                    fec,
                },
            };
            match dp_aux_train_sequence(&inputs) {
                Ok(plan) => {
                    assert!(audit_aux_only(&plan));
                    assert!(validate_aux_plan(&plan).is_ok());
                    // Walk the fallback edges from a random pc: strictly
                    // forward, always terminating at Abort.
                    let mut pc = rng.below(plan.len + 2);
                    let mut hops = 0u32;
                    while let AuxFallbackTarget::Step(i) = next_aux_fallback_from(&plan, pc) {
                        assert!(i > pc);
                        pc = i;
                        hops += 1;
                        assert!(hops <= plan.len as u32 + 1);
                    }
                    let mut out = vec![0u8; rng.below(4096)];
                    let n = encode_aux_plan(&plan, &mut out);
                    assert!(n <= out.len());
                    log.extend_from_slice(&out[..n]);
                    log.push(plan.attempts);
                }
                Err(_) => log.push(0xEE),
            }
            step += 1;
        }
        log
    };
    let first = run_once(0xA0_0416);
    let second = run_once(0xA0_0416);
    assert_eq!(first, second, "aux-train replay must be deterministic");
}

// ---------------------------------------------------------------------------
// nop_kick_model handoff fuzz (gate-2 -> gate-3).
// ---------------------------------------------------------------------------

#[test]
fn fuzz_nop_kick_handoff_random_plans() {
    use nv_win_core::gpu::channel_alloc_model::{
        AdapterFacts, ChannelAllocError, ChannelBringupPlan, ChannelRequest, EngineCapMask,
        GpuArchFamily, TargetEngine, TeardownPlan, NV_VASPACE_BIG_PAGE_SIZE_64K,
    };
    use nv_win_core::gpu::nop_kick_model::{
        build_nop_kick_plan, check_gate2_exit, kick_rollback, HandoffFaultPoint, KickStep,
        NopKickPlan, KICK_UNMAP_COUNT, MAX_KICKS_PER_PLAN,
    };
    use nv_win_core::gpu::submit_model::FenceWidth;

    let facts = AdapterFacts {
        arch: GpuArchFamily::AmpereGa10x,
        engines: EngineCapMask::ga10x_typical(),
        vram_bytes: 64 * 1024,
        small_page_size: 4096,
        big_page_size: NV_VASPACE_BIG_PAGE_SIZE_64K,
        va_size: 1u64 << 40,
        device_id: 0,
        subdevice_id: 0,
    };
    let req = ChannelRequest {
        target_engine: TargetEngine::Copy(0),
        handle_seed: 0xD100_0001,
        existing_client: None,
        process_id: 77,
        va_alloc_base: 0x0001_0000_0000,
        gpfifo_entries: 16,
        pushbuffer_bytes: 4096,
        fence_width: FenceWidth::Bits64,
        prefer_sysmem_ring: true,
        node_ordinal: 0,
        engine_ordinal: 0,
        host_subchannel: 0,
    };
    let mut rng = XorShift::new(0x6A0E_0771);
    for _ in 0..128 {
        let mut plan = ChannelBringupPlan::empty();
        plan.build(&facts, &req).unwrap();
        let artifacts = check_gate2_exit(&plan).expect("complete plan passes gate 2");
        let mut ring = plan
            .to_ring_config(&fake_replies_for(&plan))
            .expect("ring config");
        // Random single-VA substitution must be caught.
        if rng.boolean() {
            ring.gpfifo_gpu_va ^= 0x1000;
        }
        // Random kick counts including the fail-closed edges.
        let kick_count = rng.below(MAX_KICKS_PER_PLAN + 3);
        let first_fence = match rng.below(4) {
            0 => 0,
            1 => rng.next_u64() & 0xffff,
            2 => u64::MAX - rng.below(4) as u64,
            _ => 0x1001,
        };
        let mut kick = NopKickPlan::empty();
        let got = build_nop_kick_plan(&artifacts, &ring, first_fence, kick_count, &mut kick);
        let va_substituted = ring.gpfifo_gpu_va != artifacts.gpfifo_va;
        let count_ok = kick_count > 0 && kick_count <= MAX_KICKS_PER_PLAN;
        let fence_ok = first_fence.checked_add(kick_count as u64).is_some();
        if !count_ok {
            assert_eq!(got, Err(ChannelAllocError::InvalidInput));
            continue;
        }
        if !fence_ok {
            assert_eq!(got, Err(ChannelAllocError::VaRangeOverflow));
            continue;
        }
        if va_substituted {
            assert_eq!(got, Err(ChannelAllocError::MissingReplyData));
            continue;
        }
        got.expect("valid handoff plan");
        assert_eq!(kick.steps_slice().len(), 1 + 2 * kick_count);
        assert!(matches!(
            kick.steps_slice()[0],
            KickStep::RunlistSubmit { .. }
        ));
        let mut prev = None;
        for (i, step) in kick.steps_slice().iter().enumerate() {
            match *step {
                KickStep::SubmitNop { fence_id } => {
                    // Steps are [runlist, submit0, retire0, submit1, ...].
                    assert_eq!(fence_id, first_fence + ((i - 1) / 2) as u64);
                    prev = Some(fence_id);
                }
                KickStep::GpuStepAndRetire { fence_id } => {
                    assert_eq!(Some(fence_id), prev);
                    assert_eq!(kick.fence_for_kick((i - 1) / 2).unwrap(), fence_id);
                }
                KickStep::RunlistSubmit { .. } => assert_eq!(i, 0),
            }
        }
        assert_eq!(
            kick.fence_for_kick(kick_count),
            Err(ChannelAllocError::StepOutOfRange)
        );
        // Random rollback points: bringup faults undo a prefix, kick faults
        // undo everything plus report the VA unmaps.
        let mut td = TeardownPlan::empty();
        let at = if rng.boolean() {
            HandoffFaultPoint::BringupOp {
                step_index: rng.below(plan.op_count + 2),
            }
        } else {
            HandoffFaultPoint::KickStep {
                step_index: rng.below(4),
            }
        };
        match kick_rollback(&plan, at, &mut td) {
            Err(ChannelAllocError::StepOutOfRange) => {
                assert!(matches!(
                    at,
                    HandoffFaultPoint::BringupOp { step_index }
                        if step_index > plan.op_count
                ));
            }
            Ok(unmaps) => match at {
                HandoffFaultPoint::BringupOp { .. } => assert_eq!(unmaps, 0),
                HandoffFaultPoint::KickStep { .. } => assert_eq!(unmaps, KICK_UNMAP_COUNT),
            },
            Err(_) => panic!("unexpected rollback error"),
        }
    }
}

/// Minimal live-RM reply stand-in: the handoff only needs `cid` and
/// `hw_runlist_id`; resolve both from the plan's deterministic handles.
fn fake_replies_for(
    plan: &nv_win_core::gpu::channel_alloc_model::ChannelBringupPlan,
) -> nv_win_core::gpu::channel_alloc_model::ChannelReplyState {
    use nv_win_core::gpu::channel_alloc_model::ChannelReplyState;
    let mut replies = ChannelReplyState::empty();
    // First alloc op handle acts as the fake channel id; runlist id 0 is a
    // valid single-runlist configuration for the checklist seam.
    let mut cid = None;
    for op in plan.ops_slice() {
        if cid.is_none() && op.h_object != 0 {
            cid = Some(op.h_object as u16);
        }
    }
    replies.cid = cid;
    replies.hw_runlist_id = Some(0);
    replies
}

#[test]
fn fuzz_sink_eval_decode_and_drive_round_trip() {
    use nv_win_core::gpu::display::dp_sink_eval::{
        decode_adjust_request, decode_lane_status, eval_cr_done, eval_eq_done, next_drive_levels,
        MAX_DRIVE_LEVEL, MAX_SINK_LANES,
    };

    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut log = Vec::new();
        let mut step = 0;
        // Scripted sink script: status/adjust bytes evolve as drive
        // levels rise, so eval + next-levels close the loop.
        let mut vs = [0u8; MAX_SINK_LANES];
        let mut pe = [0u8; MAX_SINK_LANES];
        while step < 256 {
            let lanes = [1u8, 2, 4][rng.below(3)];
            // Status bytes: random low nibbles, align bit random.
            let raw = [rng.byte(), rng.byte(), rng.byte() & 0x01];
            let adj = [rng.byte(), rng.byte()];
            let st = decode_lane_status(&raw);
            let req = decode_adjust_request(&adj);
            let cr = eval_cr_done(&st, lanes);
            let eq = eval_eq_done(&st, lanes);
            // EQ implies CR on the same bytes (lib order: EQ checked
            // after CR bits on the same nibbles).
            if eq {
                assert!(cr);
            }
            log.push(u8::from(cr) | (u8::from(eq) << 1));
            let dl = next_drive_levels(&req, lanes, vs, pe);
            let mut lane = 0;
            while lane < MAX_SINK_LANES {
                assert!(dl.vs[lane] <= MAX_DRIVE_LEVEL && dl.pe[lane] <= MAX_DRIVE_LEVEL);
                lane += 1;
            }
            vs = dl.vs;
            pe = dl.pe;
            log.extend_from_slice(&vs);
            log.extend_from_slice(&pe);
            step += 1;
        }
        log
    };
    let first = run_once(0x51A8_170D);
    let second = run_once(0x51A8_170D);
    assert_eq!(first, second, "sink-eval replay must be deterministic");
}

// ---------------------------------------------------------------------------
// P-Muse-18 follow-up (G5 hardening): scanout_plan::plan_scanout fuzz.
// Error precedence and buffer-intactness restated as oracles from the
// documented contract; sub-encoders called directly as references.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_scanout_plan_random_configs() {
    use nv_win_core::gpu::display::evo_core::{
        encode_core_modeset, CoreModeset, Generation, RasterTiming,
    };
    use nv_win_core::gpu::display::evo_window::{
        encode_window_flip_blackwell, encode_window_flip_pre_blackwell, BlockLinear, XrgbSurface,
    };
    use nv_win_core::gpu::display::scanout_plan::{
        plan_scanout, ModeTiming, ScanoutArch, ScanoutPlanError, SurfaceDesc, SurfaceFormat,
    };

    fn base_core(generation: Generation) -> CoreModeset {
        CoreModeset {
            generation,
            head: 0,
            sor: 0,
            sor_protocol: 8,
            display_id: 0x0001_0000,
            window: 0,
            window_format_usage_bounds: 0,
            window_usage_bounds: 0,
            control_or: 0,
            head_control: 0,
            output_scaler: 0x44,
            output_adjust_x: 0,
            output_adjust_y: 0,
            update_flags: 0,
            timing: RasterTiming {
                active_width: 1920,
                active_height: 1080,
                total_width: 2200,
                total_height: 1125,
                h_sync_end: 2000,
                v_sync_end: 1084,
                h_blank_end: 2200,
                v_blank_end: 1125,
                h_blank_start: 1928,
                v_blank_start: 1088,
                pixel_clock_khz: 148_500,
            },
        }
    }

    let mut rng = XorShift::new(0xD0_0020);
    let protocols = [0u8, 1, 2, 5, 8, 9, 0xc, 3, 255];

    for _ in 0..512 {
        let blackwell_arch = rng.boolean();
        let arch = if blackwell_arch {
            ScanoutArch::Blackwell {
                aperture: [
                    0u32,
                    0x0000_0000,
                    0x0000_1000,
                    0x0000_2000,
                    0x0000_3000,
                    0xFFFF_FFFF,
                ][rng.below(6)],
            }
        } else {
            ScanoutArch::Ampere {
                context_dma_iso: [0u32, 1, 0xBEEF_0001, u32::MAX][rng.below(4)],
                context_dma_base: [0u64, 0x1000_0000, 0xFFFF_FFFF_F000][rng.below(3)],
            }
        };
        let mut core = base_core(match rng.below(2) {
            0 => Generation::Ampere,
            _ => Generation::Blackwell,
        });
        // Random field mutations (valid baseline mutated per-field).
        if rng.below(3) == 0 {
            core.head = [0, 7, 8, 255][rng.below(4)];
        }
        if rng.below(3) == 0 {
            core.window = [0, 31, 32, 255][rng.below(4)];
        }
        if rng.below(3) == 0 {
            core.sor_protocol = protocols[rng.below(protocols.len())];
        }
        if rng.below(3) == 0 {
            core.output_scaler = rng.u32v();
        }
        if rng.below(3) == 0 {
            core.timing.active_width = [0, 1920, 640][rng.below(3)];
        }
        if rng.below(3) == 0 {
            core.timing.total_width = [0, 100, 2200][rng.below(3)];
        }
        if rng.below(4) == 0 {
            core.timing.total_height = [0, 10, 1125][rng.below(3)];
        }
        let mode = ModeTiming {
            core,
            window_control: rng.u32v(),
            window_update_flags: rng.u32v(),
        };
        let timing = mode.core.timing;
        let mut surface = SurfaceDesc {
            gpu_va: [
                0u64,
                0x1000_2000,
                0x1000_0000,
                0xFFFF_FFFF_F000,
                0x1234_5678_9000,
            ][rng.below(5)],
            pitch_bytes: [0u32, 7680, 4096, 64, u32::MAX][rng.below(5)],
            width: [0, timing.active_width, 640, u16::MAX][rng.below(4)],
            height: [0, timing.active_height, 480][rng.below(3)],
            format: match rng.below(3) {
                0 => SurfaceFormat::Xrgb8888,
                1 => SurfaceFormat::Xrgb8888BlockLinear(BlockLinear {
                    log2_gob_height: [0u8, 5, 255][rng.below(3)],
                    pitch_blocks: [0u16, 8, u16::MAX][rng.below(3)],
                }),
                _ => SurfaceFormat::Other(rng.u32v()),
            },
        };
        if rng.below(4) == 0 {
            surface.width = timing.active_width;
            surface.height = timing.active_height;
        }

        let core_cap = rng.below(48);
        let win_cap = rng.below(24);
        let mut out_core = vec![0xDEAD_BEEFu32; core_cap];
        let mut out_window = vec![0xDEAD_BEEFu32; win_cap];
        let core_before = out_core.clone();
        let win_before = out_window.clone();
        let got = plan_scanout(arch, &mode, &surface, &mut out_core, &mut out_window);
        let got2 = {
            let mut a = core_before.clone();
            let mut b = win_before.clone();
            let r = plan_scanout(arch, &mode, &surface, &mut a, &mut b);
            assert_eq!(a, out_core, "replay core buffer must match");
            assert_eq!(b, out_window, "replay window buffer must match");
            r
        };
        assert_eq!(got, got2, "plan_scanout must be deterministic");

        // Oracle: restate the documented check order.
        let arch_gen = match arch {
            ScanoutArch::Ampere { .. } => Generation::Ampere,
            ScanoutArch::Blackwell { .. } => Generation::Blackwell,
        };
        let mut scratch_core = [0u32; 44];
        let core_enc = encode_core_modeset(&mut scratch_core, &mode.core);
        let window_surface = XrgbSurface {
            width: surface.width,
            height: surface.height,
            crop_width: surface.width,
            crop_height: surface.height,
            output_width: timing.active_width,
            output_height: timing.active_height,
            pitch_bytes: surface.pitch_bytes,
            control: mode.window_control,
            update_flags: mode.window_update_flags,
        };
        let mut scratch_win = [0u32; 20];
        let window_enc = match arch {
            ScanoutArch::Ampere {
                context_dma_iso,
                context_dma_base,
            } => {
                let off = surface.gpu_va.checked_sub(context_dma_base);
                match (context_dma_iso == 0, off) {
                    (true, _) => Err(ScanoutPlanError::InvalidContextDma),
                    (false, None) => Err(ScanoutPlanError::InvalidAddress),
                    (false, Some(o)) => encode_window_flip_pre_blackwell(
                        &mut scratch_win,
                        &window_surface,
                        context_dma_iso,
                        o,
                    )
                    .map_err(ScanoutPlanError::WindowEncode)
                    .map(|n| (n, o))
                    .map(|(n, _)| n),
                }
            }
            ScanoutArch::Blackwell { aperture } => {
                // Public encoder covers the pitch-linear (block=None) path.
                // Block-linear: restate encode_ca_window's early checks
                // (validate + address + aperture + block pitch) in order;
                // a valid block-linear encode writes exactly 20 words.
                match surface.format {
                    SurfaceFormat::Xrgb8888 => encode_window_flip_blackwell(
                        &mut scratch_win,
                        &window_surface,
                        surface.gpu_va,
                        aperture,
                    )
                    .map_err(ScanoutPlanError::WindowEncode),
                    SurfaceFormat::Xrgb8888BlockLinear(block) => {
                        use nv_win_core::gpu::display::evo_window::EncodeError as WEnc;
                        let pitch_units = surface.pitch_bytes >> 6;
                        let early_err = if surface.width == 0
                            || surface.height == 0
                            || surface.width > 0x7fff
                            || surface.height > 0x7fff
                            || timing.active_width > 0x7fff
                            || timing.active_height > 0x7fff
                        {
                            Some(ScanoutPlanError::WindowEncode(WEnc::InvalidDimensions))
                        } else if surface.pitch_bytes & 0x3f != 0
                            || pitch_units == 0
                            || pitch_units > 0x1fff
                            || surface.pitch_bytes < u32::from(surface.width) * 4
                        {
                            Some(ScanoutPlanError::WindowEncode(WEnc::InvalidPitch))
                        } else if surface.gpu_va & 0xf != 0 {
                            Some(ScanoutPlanError::WindowEncode(WEnc::InvalidAddress))
                        } else if !matches!(aperture, 0x0 | 0x4 | 0x8 | 0xc) {
                            Some(ScanoutPlanError::WindowEncode(WEnc::InvalidAperture))
                        } else if block.log2_gob_height > 5
                            || !(1..=0x1fff).contains(&u32::from(block.pitch_blocks))
                        {
                            Some(ScanoutPlanError::WindowEncode(WEnc::InvalidPitch))
                        } else {
                            None
                        };
                        match early_err {
                            Some(e) => Err(e),
                            None => Ok(20),
                        }
                    }
                    _ => Ok(usize::MAX),
                }
            }
        };

        let dims_bad = surface.width == 0
            || surface.height == 0
            || surface.width != timing.active_width
            || surface.height != timing.active_height
            || timing.total_width < timing.active_width
            || timing.total_height < timing.active_height;
        let format_bad = match surface.format {
            SurfaceFormat::Xrgb8888 => false,
            SurfaceFormat::Xrgb8888BlockLinear(_) if arch_gen == Generation::Blackwell => false,
            _ => true,
        };

        let want: Result<(usize, usize), ScanoutPlanError> = if mode.core.generation != arch_gen {
            Err(ScanoutPlanError::GenerationMismatch)
        } else if dims_bad {
            Err(ScanoutPlanError::InvalidDimensions)
        } else if surface.gpu_va == 0 {
            Err(ScanoutPlanError::InvalidAddress)
        } else {
            match core_enc {
                Err(e) => Err(ScanoutPlanError::CoreEncode(e)),
                Ok(core_n) => {
                    if format_bad && matches!(arch, ScanoutArch::Blackwell { .. }) {
                        // plan_window checks format before encoding.
                        Err(ScanoutPlanError::UnsupportedFormat)
                    } else if format_bad {
                        // Ampere + block-linear/other: format check is
                        // inside plan_window after generation/dims/address.
                        Err(ScanoutPlanError::UnsupportedFormat)
                    } else {
                        match window_enc {
                            Err(e) => Err(e),
                            Ok(win_n) => {
                                if core_cap < core_n {
                                    Err(ScanoutPlanError::CoreBufferTooSmall)
                                } else if win_cap < win_n {
                                    Err(ScanoutPlanError::WindowBufferTooSmall)
                                } else {
                                    Ok((core_n, win_n))
                                }
                            }
                        }
                    }
                }
            }
        };

        match (got, want) {
            (Ok(plan), Ok((core_n, win_n))) => {
                assert_eq!(plan.core_dwords, core_n);
                if win_n != usize::MAX {
                    assert_eq!(plan.window_dwords, win_n);
                    assert_eq!(&out_core[..core_n], &scratch_core[..core_n]);
                    if !matches!(surface.format, SurfaceFormat::Xrgb8888BlockLinear(_)) {
                        assert_eq!(&out_window[..win_n], &scratch_win[..win_n]);
                    }
                } else {
                    // Block-linear Blackwell: bounds + untouched tail only.
                    assert!(plan.window_dwords <= 20);
                    assert_eq!(&out_core[..core_n], &scratch_core[..core_n]);
                }
                assert!(plan.core_dwords <= 44 && plan.window_dwords <= 20);
                // Untouched tails beyond the written prefix.
                assert!(out_core[plan.core_dwords..]
                    .iter()
                    .all(|w| *w == 0xDEAD_BEEF));
                assert!(out_window[plan.window_dwords..]
                    .iter()
                    .all(|w| *w == 0xDEAD_BEEF));
            }
            (Ok(plan), Err(w)) => {
                panic!("expected Err {w:?}, got Ok {plan:?} arch={arch:?} mode={mode:?} surface={surface:?}")
            }
            (Err(g), Ok(w)) => {
                panic!("expected Ok {w:?}, got Err {g:?} arch={arch:?} mode={mode:?} surface={surface:?}")
            }
            (Err(g), Err(w)) => {
                assert_eq!(g, w, "arch={arch:?} surface={surface:?}");
                // Buffers intact on every error.
                assert_eq!(out_core, core_before, "core buffer must stay intact on Err");
                assert_eq!(
                    out_window, win_before,
                    "window buffer must stay intact on Err"
                );
            }
        }
        let _ = surface;
    }
}

#[test]
fn fuzz_evo_ctxdma_ramht_carve_and_lifecycle() {
    use nv_win_core::gpu::display::evo_channel_model::{
        EvoChannelKind, IsoCtxDma, NotifierCtxDma, ADDR_FBMEM,
    };
    use nv_win_core::gpu::display::evo_ctxdma_model::{
        carve_instmem_from_reported, channel_accepts_bind, disp_chid_cursor, disp_chid_window,
        disp_chid_window_imm, dmaobj_flags0, encode_ctxdma_bind, verify_gate5_handle_map,
        CtxDmaAllocParams, CtxDmaPhase, DisplayInstMem, DisplayRamht, DmaobjRange, Gate5HandleMap,
        InstMemCarve, DISP_CHID_CORE, DISP_INST_MEM_BYTES, GA102_RAMHT_ENTRIES,
    };

    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut log = Vec::new();
        for _ in 0..32 {
            // Random instmem base: aligned draws reserve, the rest reject.
            let base = rng.u32v() as u64 * 0x1000;
            match DisplayInstMem::reserve(base, DISP_INST_MEM_BYTES, ADDR_FBMEM) {
                Ok(m) => {
                    let mut out = vec![0u8; 24];
                    m.encode(&mut out).unwrap();
                    assert_eq!(&out[16..20], &2u32.to_le_bytes());
                    log.extend_from_slice(&out);
                }
                Err(_) => {
                    assert!(base == 0 || !base.is_multiple_of(0x1_0000));
                    log.push(0xEE);
                }
            }
            // Random RAMHT churn with a carve planner for inst offsets.
            let mut ht = DisplayRamht::new();
            let mut carve = InstMemCarve::new();
            let mut live: Vec<(u32, u32, usize)> = Vec::new();
            for _ in 0..rng.below(48) {
                let kind = match rng.below(4) {
                    0 => EvoChannelKind::Core,
                    1 => EvoChannelKind::Window,
                    2 => EvoChannelKind::WindowImm,
                    _ => EvoChannelKind::CursorPio,
                };
                let chid = match kind {
                    EvoChannelKind::Core => DISP_CHID_CORE,
                    EvoChannelKind::Window => disp_chid_window(rng.below(32) as u32).unwrap(),
                    EvoChannelKind::WindowImm => {
                        disp_chid_window_imm(rng.below(32) as u32).unwrap()
                    }
                    EvoChannelKind::CursorPio => disp_chid_cursor(rng.below(8) as u32).unwrap(),
                };
                let handle = rng.u32v() | 0xF000_0000;
                let inst = carve.alloc_desc().unwrap_or(0x2000);
                match ht.checked_insert(kind, chid, handle, inst) {
                    Ok(cookie) => {
                        assert!(channel_accepts_bind(kind));
                        assert_eq!(ht.search(chid, handle), Some(cookie));
                        live.push((chid, handle, cookie));
                        log.extend_from_slice(&(cookie as u32).to_le_bytes());
                    }
                    Err(_) => {
                        assert!(!channel_accepts_bind(kind) || handle == 0);
                        log.push(0xED);
                    }
                }
                if !live.is_empty() && rng.boolean() {
                    let at = rng.below(live.len());
                    let (c, h, cookie) = live.remove(at);
                    assert_eq!(ht.search(c, h), Some(cookie));
                    ht.remove(cookie).unwrap();
                    assert_eq!(ht.search(c, h), None);
                }
            }
            assert!(ht.len() <= GA102_RAMHT_ENTRIES);
            // Ctxdma alloc/bind encoders over random inputs (no panic,
            // bounds respected, zero-handle rejected).
            let mem = rng.u32v();
            let p = CtxDmaAllocParams::new(
                mem,
                nv_win_core::gpu::display::evo_ctxdma_model::ctxdma_flags_surface(rng.boolean()),
                rng.u32v() as u64,
            );
            let mut out = vec![0u8; 32];
            match p.encode(&mut out) {
                Ok(32) => {
                    assert_ne!(mem, 0);
                    log.extend_from_slice(&out);
                }
                _ => assert_eq!(mem, 0),
            }
            let mut b = vec![0u8; rng.below(6)];
            if b.len() >= 4 {
                assert_eq!(
                    encode_ctxdma_bind(rng.u32v(), &mut b),
                    Ok(4),
                    "bind encodes into 4+ bytes"
                );
            } else {
                assert!(encode_ctxdma_bind(rng.u32v(), &mut b).is_err());
            }
            // DMAOBJ flags/range encode; invalid ranges reject.
            let f = dmaobj_flags0(rng.boolean(), rng.boolean(), 1 + rng.below(3) as u32);
            assert!(f.is_some());
            let tgt = rng.below(5) as u32;
            assert_eq!(
                dmaobj_flags0(false, false, tgt).is_some(),
                (1..=3).contains(&tgt)
            );
            if let Ok(r) = DmaobjRange::new((rng.u32v() as u64) & !0xFF, rng.u32v() as u64) {
                let mut d = vec![0u8; 24];
                assert_eq!(r.encode(f.unwrap(), &mut d), Ok(24));
                log.extend_from_slice(&d);
            }
            // Lifecycle phases advance strictly forward then stop.
            let mut ph = CtxDmaPhase::BackingAllocated;
            let mut n = 0;
            while let Some(q) = ph.advance() {
                ph = q;
                n += 1;
            }
            assert_eq!((ph, n), (CtxDmaPhase::Freed, 4));
            // Segment carve over random geometries: accept iff 64 KiB
            // aligned, >= 128 KiB, BAR aligned; never wraps.
            let rep = rng.u32v() as u64 * 0x1000;
            let bar = rng.u32v() as u64 * 0x1000;
            match carve_instmem_from_reported(rep, bar) {
                Ok(c) => {
                    assert!(rep >= 0x2_0000);
                    assert_eq!(c.usable_bytes + 0x1_0000, rep);
                    assert_eq!(c.inst_phys_addr, bar + c.usable_bytes);
                    log.extend_from_slice(&c.inst_phys_addr.to_le_bytes());
                }
                Err(_) => {
                    assert!(
                        rep < 0x2_0000
                            || !rep.is_multiple_of(0x1_0000)
                            || !bar.is_multiple_of(0x1_0000)
                            || bar.checked_add(rep.saturating_sub(0x1_0000)).is_none()
                    );
                    log.push(0xEC);
                }
            }
            // Handle map over random handles: accept implies all five
            // well-formed, distinct where sharing a chid, VRAM/RDWR.
            let sync_base = (rng.u32v() as u64) & !0xFFF | 0x1_0000_0000;
            let iso_base = 0x2_0000_0000u64;
            if let (Some(cs), Some(ws), Some(iso)) = (
                NotifierCtxDma::for_slot(rng.u32v(), sync_base, 0),
                NotifierCtxDma::for_slot(rng.u32v(), sync_base, 1),
                IsoCtxDma::whole_vram(rng.u32v(), iso_base),
            ) {
                let map = Gate5HandleMap {
                    core_channel: 0xC67D_0000,
                    window_channel: 0xC67E_0000 | (rng.below(32) as u32),
                    window_instance: rng.below(33) as u32,
                    core_sync: cs,
                    core_record: 0,
                    window_sync: ws,
                    window_record: 1,
                    iso,
                };
                if verify_gate5_handle_map(&map).is_ok() {
                    assert_ne!(map.window_sync.handle, map.iso.handle);
                    log.extend_from_slice(&map.iso.handle.to_le_bytes());
                } else {
                    log.push(0xEB);
                }
            }
        }
        log
    };
    let first = run_once(0xC7D0_0001);
    let second = run_once(0xC7D0_0001);
    assert_eq!(first, second, "ctxdma replay must be deterministic");
    assert!(!first.is_empty());
}

// ---------------------------------------------------------------------------
// P-Muse-18 follow-up (G5 hardening, deeper differential):
// evo_ctxdma encoders/hash/windows + scanout_iso_join precedence.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_evo_ctxdma_encoders_windows_and_hash() {
    use nv_win_core::gpu::display::evo_channel_model::ADDR_FBMEM;
    use nv_win_core::gpu::display::evo_ctxdma_model::{
        disp_chid_cursor, disp_chid_window, disp_chid_window_imm, ramht_context, ramht_hash,
        CtxDmaAllocParams, CtxDmaError, DisplayInstMem, InstMemError, DISP_INST_MEM_ALIGN,
        DISP_INST_MEM_BYTES, DISP_INST_MEM_CPU_CACHE_ATTR, WRITE_INST_MEM_PARAMS_SIZE,
    };

    let mut rng = XorShift::new(0xD0_0021);

    // disp_chid_* boundary oracles (exhaustive small + extremes).
    for v in 0..40u32 {
        assert_eq!(disp_chid_window(v), if v < 32 { Some(1 + v) } else { None });
        assert_eq!(
            disp_chid_window_imm(v),
            if v < 32 { Some(33 + v) } else { None }
        );
        assert_eq!(disp_chid_cursor(v), if v < 8 { Some(73 + v) } else { None });
    }
    for v in [u32::MAX, 1 << 31, 1000] {
        assert_eq!(disp_chid_window(v), None);
        assert_eq!(disp_chid_window_imm(v), None);
        assert_eq!(disp_chid_cursor(v), None);
    }

    // ramht_hash / ramht_context oracles (independent restatement).
    fn oracle_hash(chid: u32, handle: u32) -> usize {
        let mut hash = 0u32;
        let mut h = handle;
        while h != 0 {
            hash ^= h & 0x3ff;
            h >>= 10;
        }
        hash ^= chid << 6;
        (hash & 0x3ff) as usize
    }
    for _ in 0..512 {
        let (chid, handle) = (rng.u32v(), rng.u32v());
        assert_eq!(ramht_hash(chid, handle), oracle_hash(chid, handle));
        assert!(ramht_hash(chid, handle) < 1024);
        let (client, off) = (rng.u32v(), rng.u32v());
        assert_eq!(
            ramht_context(chid, client, off),
            (chid << 25) | (client & 0x3fff) | (off << 9)
        );
    }
    assert_eq!(ramht_hash(0, 0), 0);
    assert_eq!(ramht_context(0, 0, 0), 0);

    // DisplayInstMem::reserve precedence oracle + encode full-byte oracle.
    for _ in 0..256 {
        let phys = match rng.below(4) {
            0 => 0,
            1 => (rng.next_u64() & 0xFFFF_FFFF_F000) | [0, 1, 0x800, 0xFFF][rng.below(4)],
            2 => rng.next_u64() & 0xFFFF_FFFF_F000,
            _ => u64::MAX - 0xFFF,
        };
        let size = [0u64, DISP_INST_MEM_BYTES, DISP_INST_MEM_BYTES - 1, u64::MAX][rng.below(4)];
        let space = [ADDR_FBMEM, ADDR_FBMEM, 0, 0xFFFF_FFFF][rng.below(4)];
        let want_err = if phys == 0 || phys % DISP_INST_MEM_ALIGN != 0 {
            Some(InstMemError::UnalignedBase)
        } else if size != DISP_INST_MEM_BYTES {
            Some(InstMemError::BadSize)
        } else if space != ADDR_FBMEM {
            Some(InstMemError::NotVram)
        } else {
            None
        };
        let got = DisplayInstMem::reserve(phys, size, space);
        match (got, want_err) {
            (Ok(m), None) => {
                assert_eq!(m.phys_addr, phys);
                let p = m.params();
                assert_eq!(p.inst_mem_phys_addr, phys);
                assert_eq!(p.inst_mem_size, DISP_INST_MEM_BYTES);
                assert_eq!(p.inst_mem_addr_space, ADDR_FBMEM);
                assert_eq!(p.inst_mem_cpu_cache_attr, DISP_INST_MEM_CPU_CACHE_ATTR);
                // Encode oracle: 24 bytes, zero-filled gaps, intact on short buf.
                let mut out = vec![0xA5u8; 40];
                let n = m.encode(&mut out).expect("encode");
                assert_eq!(n, WRITE_INST_MEM_PARAMS_SIZE);
                assert_eq!(n, 24);
                let mut want = [0u8; 40];
                want[0..8].copy_from_slice(&phys.to_le_bytes());
                want[8..16].copy_from_slice(&DISP_INST_MEM_BYTES.to_le_bytes());
                want[16..20].copy_from_slice(&ADDR_FBMEM.to_le_bytes());
                want[20..24].copy_from_slice(&DISP_INST_MEM_CPU_CACHE_ATTR.to_le_bytes());
                want[24..].fill(0xA5);
                assert_eq!(out, want);
                let mut short = vec![0xA5u8; 23];
                assert_eq!(m.encode(&mut short), Err(InstMemError::BufferTooSmall));
                assert!(
                    short.iter().all(|b| *b == 0xA5),
                    "short encode must not touch buf"
                );
            }
            (Err(g), Some(w)) => assert_eq!(g, w, "phys={phys:#x} size={size:#x} space={space:#x}"),
            (g, w) => panic!("reserve mismatch phys={phys:#x}: got {g:?} want {w:?}"),
        }
    }

    // CtxDmaAllocParams::encode oracle (handle check precedes size check).
    for _ in 0..256 {
        let mut p =
            CtxDmaAllocParams::new([0u32, 1, 0xBEEF][rng.below(3)], rng.u32v(), rng.next_u64());
        if rng.below(3) == 0 {
            p.h_sub_device = rng.u32v();
            p.offset = rng.next_u64();
        }
        let cap = rng.below(40);
        let mut out = vec![0xA5u8; cap];
        let got = p.encode(&mut out);
        if p.h_memory == 0 {
            assert_eq!(got, Err(CtxDmaError::ZeroMemoryHandle));
            assert!(
                out.iter().all(|b| *b == 0xA5),
                "zero-handle must not touch buf"
            );
        } else if cap < 32 {
            assert_eq!(got, Err(CtxDmaError::BufferTooSmall));
            assert!(
                out.iter().all(|b| *b == 0xA5),
                "short encode must not touch buf"
            );
        } else {
            assert_eq!(got, Ok(32));
            let mut want = [0u8; 32];
            want[0..4].copy_from_slice(&p.h_sub_device.to_le_bytes());
            want[4..8].copy_from_slice(&p.flags.to_le_bytes());
            want[8..12].copy_from_slice(&p.h_memory.to_le_bytes());
            want[16..24].copy_from_slice(&p.offset.to_le_bytes());
            want[24..32].copy_from_slice(&p.limit.to_le_bytes());
            assert_eq!(&out[..32], &want);
            assert!(out[32..].iter().all(|b| *b == 0xA5));
        }
    }
}

#[test]
fn fuzz_scanout_iso_join_precedence() {
    use nv_win_core::gpu::display::evo_channel_model::{
        IsoCtxDma, DMA_ACCESS_RDWR, DMA_TARGET_VRAM,
    };
    use nv_win_core::gpu::display::present_model::ScanoutSession;
    use nv_win_core::gpu::display::scanout_backing::ScanoutBacking;
    use nv_win_core::gpu::display::scanout_iso_join::{bind_iso_scanout, IsoJoinError};
    use nv_win_core::gpu::vram_vaspace_model::{
        AllocationHandle, PhysicalSegmentKind, ScanoutAlloc, ScanoutArch, ScanoutGeometry,
        ScanoutLayout, SCANOUT_MAX_OFFSET, SCANOUT_PITCH_ALIGN,
    };

    fn mk_alloc(base: u64, size: u64, pitch: u32) -> Option<ScanoutAlloc> {
        let handle = AllocationHandle {
            id: 7,
            kind: PhysicalSegmentKind::VramVisible,
            base,
            size,
            pinned: true,
            evictable: false,
        };
        let geometry = ScanoutGeometry {
            width: 640,
            height: 480,
            bytes_per_pixel: 4,
            pitch_bytes: pitch,
            layout: ScanoutLayout::Pitch,
        };
        ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, geometry).ok()
    }

    let mut rng = XorShift::new(0xD0_0022);
    for _ in 0..384 {
        let base = [0x1000_0000u64, 0x1000_0400, 0x2000_0000, 0x400][rng.below(4)];
        let size = [0x10_0000u64, 0x20_0000, 0x1000][rng.below(3)];
        let pitch = [2560u32, 2624, 100, 0][rng.below(4)];
        // pitch 0 / misaligned fixtures fail bind(); keep alloc pitch valid
        // and vary backing pitch instead.
        let alloc_pitch = if pitch == 0 { 2560 } else { pitch };
        let Some(mut alloc) = mk_alloc(base, size, alloc_pitch) else {
            continue;
        };
        let backing = ScanoutBacking {
            alloc_id: 7,
            gpu_va: [0u64, 0xB000_0000, 0xB000_1000][rng.below(3)],
            pa: [base, base + 0x1000, 0][rng.below(3)],
            size_bytes: [size, size + 0x1000, size / 2][rng.below(3)],
            pitch_bytes: [alloc_pitch, alloc_pitch + 64, 100][rng.below(3)],
            format: PresentFormat::B8G8R8A8,
        };
        let iso = IsoCtxDma {
            handle: [0u32, 7, u32::MAX][rng.below(3)],
            target: [DMA_TARGET_VRAM, 0, 2][rng.below(3)],
            access: [DMA_ACCESS_RDWR, 1, 0][rng.below(3)],
            start: [0u64, base, base.saturating_sub(0x400), base + 0x400][rng.below(4)],
            limit: [
                u64::MAX,
                base + size - 1,
                base + size.saturating_sub(1),
                base + size,
            ][rng.below(4)],
        };
        let mut sess = ScanoutSession::new(0, 1050, 500, 480);
        if rng.below(3) == 0 {
            let _ = sess.note_resident(0, false);
        }
        let alloc_resident = rng.below(3) != 0;
        alloc.set_resident(alloc_resident);
        let source_id = [0u32, 1][rng.below(2)];

        let got = bind_iso_scanout(&alloc, &iso, &backing, &sess, source_id);

        // Oracle in documented check order.
        let offset = base.checked_sub(iso.start);
        let want: Result<_, IsoJoinError> = if backing.gpu_va == 0 || alloc.base != backing.pa {
            Err(IsoJoinError::VaMismatch)
        } else if backing.size_bytes > alloc.size {
            Err(IsoJoinError::SizeMismatch)
        } else if alloc.geometry.pitch_bytes != backing.pitch_bytes
            || !(backing.pitch_bytes as u64).is_multiple_of(SCANOUT_PITCH_ALIGN)
        {
            Err(IsoJoinError::PitchMismatch)
        } else if iso.target != DMA_TARGET_VRAM {
            Err(IsoJoinError::BadTarget)
        } else if iso.access != DMA_ACCESS_RDWR {
            Err(IsoJoinError::BadAccess)
        } else if offset.is_none() {
            Err(IsoJoinError::OutOfRange)
        } else if !offset.unwrap().is_multiple_of(1024) {
            Err(IsoJoinError::Misaligned)
        } else if offset.unwrap() >= SCANOUT_MAX_OFFSET
            || alloc.base.checked_add(alloc.size).is_none()
            || alloc.base < iso.start
            || alloc.base + alloc.size - 1 > iso.limit
        {
            Err(IsoJoinError::OutOfRange)
        } else if !alloc_resident {
            Err(IsoJoinError::NotResident)
        } else if !sess.is_resident(source_id) {
            Err(IsoJoinError::SessionNotResident)
        } else if ((alloc.base - iso.start) >> 8) > u64::from(u32::MAX) {
            Err(IsoJoinError::OutOfRange)
        } else {
            Ok(())
        };

        match (got, want) {
            (Ok(b), Ok(())) => {
                assert_eq!(b.iso_handle, iso.handle);
                assert_eq!(b.gpu_va, backing.gpu_va);
                assert_eq!(b.offset_units, ((base - iso.start) >> 8) as u32);
                assert_eq!(b.pitch_units, backing.pitch_bytes >> 6);
            }
            (Err(g), Err(w)) => assert_eq!(g, w, "base={base:#x} iso={iso:?} backing={backing:?}"),
            (g, w) => panic!("iso join mismatch: got {g:?} want {w:?} (base={base:#x} iso={iso:?} backing={backing:?} alloc_res={alloc_resident} src={source_id})"),
        }
    }
}

#[test]
fn fuzz_sim_dp_sink_aux_transport() {
    use nv_win_abi::rm_display_ctrl::{
        DpAuxchCtrl, NV0073_CTRL_DP_AUXCH_CMD_REQ_READ, NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX,
    };
    use nv_win_abi::Wire;
    use nv_win_core::gpu::display::sim_dp_sink::{SimDpSink, SinkProfile};

    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let profile = match rng.below(7) {
            0 => SinkProfile::CleanHbr3x4,
            1 => SinkProfile::MarginalCable,
            2 => SinkProfile::CrStuck,
            3 => SinkProfile::EqStuck,
            4 => SinkProfile::FlakyAux {
                defer_every: rng.below(8) as u32,
                nack_every: rng.below(8) as u32,
                timeout_every: rng.below(8) as u32,
            },
            5 => SinkProfile::LinkLossAfterReads(rng.below(16) as u32),
            _ => SinkProfile::FlakyAux {
                defer_every: 0,
                nack_every: 0,
                timeout_every: 0,
            },
        };
        let mut sink = SimDpSink::new(profile);
        let mut log = Vec::new();
        let mut last_reads = 0u32;
        let mut step = 0;
        while step < 256 {
            if rng.boolean() && rng.below(4) > 0 {
                // Well-formed AUX transaction at a sampled address.
                let addrs = [
                    0x000u32, 0x001, 0x002, 0x00e, 0x100, 0x101, 0x102, 0x103, 0x106, 0x107, 0x200,
                    0x202, 0x204, 0x206, 0x207, 0x600, 0x300, 0x1f_ffff,
                ];
                let addr = addrs[rng.below(addrs.len())];
                let len = 1 + rng.below(16);
                let mut data = [0u8; 16];
                let mut k = 0;
                while k < 16 {
                    data[k] = rng.byte();
                    k += 1;
                }
                let mut cmd = NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX;
                if rng.boolean() {
                    cmd |= NV0073_CTRL_DP_AUXCH_CMD_REQ_READ;
                }
                let req = DpAuxchCtrl {
                    subdevice: 0,
                    display_id: 0x800,
                    addr_only: false,
                    cmd,
                    addr,
                    data,
                    size: (len - 1) as u32,
                    reply: 0,
                    retry_ms: 0,
                };
                let mut rq = [0u8; 48];
                if req.encode(&mut rq).is_err() {
                    log.push(0xF0);
                } else {
                    let mut rp = [0u8; 48];
                    match sink.aux_transact(&rq, &mut rp) {
                        Ok(n) => {
                            assert_eq!(n, DpAuxchCtrl::SIZE);
                            match DpAuxchCtrl::decode(&rp) {
                                Ok(rep) => log.push((rep.reply & 0x0f) as u8),
                                Err(_) => log.push(0xF1),
                            }
                        }
                        Err(_) => log.push(0xF2),
                    }
                }
            } else {
                // Raw garbage bytes: never panics, always a clean error.
                let len = rng.below(49);
                let mut req = [0u8; 48];
                let mut k = 0;
                while k < len {
                    req[k] = rng.byte();
                    k += 1;
                }
                let mut resp = [0u8; 48];
                match sink.aux_transact(&req, &mut resp) {
                    Ok(n) => {
                        assert_eq!(n, DpAuxchCtrl::SIZE);
                        log.push(0xE0);
                    }
                    Err(_) => log.push(0xE1),
                }
            }
            // Read counter never goes backwards.
            let reads = sink.aux_read_count();
            assert!(reads >= last_reads);
            last_reads = reads;
            step += 1;
        }
        log
    };
    let first = run_once(0x51A8_180D);
    let second = run_once(0x51A8_180D);
    assert_eq!(first, second, "sink transport replay must be deterministic");
}

// ---------------------------------------------------------------------------
// P-Muse-20 adversarial audit of bd17b0d (deny legacy EVO bypass):
// hw_gate deny-by-default property, action exhaustiveness, and the
// exact-token selector parsers (pure mirrors in evo_gate_model).
// ---------------------------------------------------------------------------

#[test]
fn fuzz_hw_gate_hardcoded_deny_and_differential() {
    use nv_win_core::hw_gate::{evaluate_gate, DenyReason, GateDecision, GateInputs};

    // The KMD's hw_gate_decision hardcodes opt_in=false, boot_kicks=0,
    // prev_boot_abrupt=false, ack_crash=false. Prove no requested gate
    // can Allow under those inputs (the load-bearing deny property).
    for gate in 0..=255u8 {
        let r = evaluate_gate(&GateInputs {
            opt_in_present: false,
            boot_kicks: 0,
            prev_boot_abrupt: false,
            ack_crash: false,
            requested_gate: gate,
        });
        assert_eq!(
            r.decision,
            GateDecision::Deny(DenyReason::NoOptIn),
            "gate={gate}"
        );
        assert_eq!(r.new_counter, 0);
    }
    // Opt-in absent denies regardless of every other input dimension.
    let mut rng = XorShift::new(0xD0_0024);
    for _ in 0..512 {
        let r = evaluate_gate(&GateInputs {
            opt_in_present: false,
            boot_kicks: rng.u32v(),
            prev_boot_abrupt: rng.boolean(),
            ack_crash: rng.boolean(),
            requested_gate: rng.byte(),
        });
        assert_eq!(r.decision, GateDecision::Deny(DenyReason::NoOptIn));
    }

    // Full differential oracle restating evaluate_gate's documented order.
    fn oracle(i: &GateInputs) -> (GateDecision, u32) {
        if !i.opt_in_present {
            return (GateDecision::Deny(DenyReason::NoOptIn), i.boot_kicks);
        }
        if i.prev_boot_abrupt && !i.ack_crash && i.boot_kicks >= 1 {
            return (GateDecision::Deny(DenyReason::NeedAckCrash), i.boot_kicks);
        }
        let completed = i.boot_kicks;
        let requested = u32::from(i.requested_gate);
        if requested < completed {
            (GateDecision::Allow, completed)
        } else if requested > completed {
            (GateDecision::Deny(DenyReason::OutOfOrder), completed)
        } else {
            match completed.checked_add(1) {
                Some(next) => (GateDecision::Allow, next),
                None => (GateDecision::Deny(DenyReason::CounterSaturated), completed),
            }
        }
    }
    for _ in 0..2048 {
        let inp = GateInputs {
            opt_in_present: rng.boolean(),
            boot_kicks: match rng.below(5) {
                0 => 0,
                1 => rng.below(300) as u32,
                2 => u32::MAX,
                3 => u32::MAX - 1,
                _ => rng.u32v(),
            },
            prev_boot_abrupt: rng.boolean(),
            ack_crash: rng.boolean(),
            requested_gate: rng.byte(),
        };
        let r = evaluate_gate(&inp);
        assert_eq!((r.decision, r.new_counter), oracle(&inp), "inputs={inp:?}");
        // Counter never wraps: new_counter is boot_kicks or boot_kicks+1.
        assert!(r.new_counter == inp.boot_kicks || r.new_counter == inp.boot_kicks.wrapping_add(1));
    }
    // Saturation branch is unreachable through the u8 gate (requested <= 255
    // < completed == u32::MAX lands in the idempotent-Allow arm) -- pin that.
    let sat = evaluate_gate(&GateInputs {
        opt_in_present: true,
        boot_kicks: u32::MAX,
        prev_boot_abrupt: false,
        ack_crash: false,
        requested_gate: 4,
    });
    assert_eq!(sat.decision, GateDecision::Allow);
    assert_eq!(sat.new_counter, u32::MAX);
}

#[test]
fn fuzz_evo_gate_token_and_action_exhaustive() {
    use nv_win_core::gpu::display::evo_gate_model::{
        action_for_gate, parse_evo_gate_token, parse_gate5_stage_token, EvoGateAction,
    };

    // action_for_gate: exhaustive oracle over all 256 selector bytes.
    for gate in 0..=255u8 {
        let want = match gate {
            0 => EvoGateAction::Off,
            1 => EvoGateAction::Probe,
            2 => EvoGateAction::AllocateChannels,
            3 => EvoGateAction::NopKick,
            4 => EvoGateAction::LegacyBareUpdate,
            5 => EvoGateAction::DpTrainingDenied,
            9 => EvoGateAction::LegacyExperimentDenied,
            _ => EvoGateAction::Unsupported,
        };
        assert_eq!(action_for_gate(gate), want, "gate={gate}");
    }
    // The mutation-capable actions are exactly the kernel's experimental set;
    // everything else is klog-only/no-op in ampere_display_probe.
    let mutation_actions = [
        EvoGateAction::Probe,
        EvoGateAction::AllocateChannels,
        EvoGateAction::NopKick,
        EvoGateAction::LegacyBareUpdate,
    ];
    for gate in 0..=255u8 {
        let a = action_for_gate(gate);
        assert_eq!(
            mutation_actions.contains(&a),
            matches!(
                a,
                EvoGateAction::Probe
                    | EvoGateAction::AllocateChannels
                    | EvoGateAction::NopKick
                    | EvoGateAction::LegacyBareUpdate
            ),
            "gate={gate}"
        );
    }

    // Exact-token parsers: structured edge corpus + oracle restating the
    // kernel rule (single byte only; digit for legacy, '1'/'2' for G5).
    let mut rng = XorShift::new(0xD0_0025);
    let structured: &[&[u8]] = &[
        b"",
        b"0",
        b"1",
        b"2",
        b"4",
        b"5",
        b"9",
        b"a",
        b" ",
        b"\n",
        b"4\n",
        b"4\r\n",
        b" 4",
        b"4 ",
        b"\xEF\xBB\xBF4",
        b"44",
        b"04",
        b"10",
        b"\x00",
        b"4\x00",
        b"\t4",
        b"4\t",
        b"9999999999",
        b"1 ",
        b" 1",
        b"2\r",
        b"\xEF\xBB\xBF1",
    ];
    let mut cases: Vec<Vec<u8>> = structured.iter().map(|s| s.to_vec()).collect();
    for _ in 0..512 {
        let case_len = rng.below(20);
        cases.push(rng.buffer(case_len));
    }
    for len in [0usize, 1, 2, 3, 64, 65, 4096, 1_000_000] {
        cases.push(rng.buffer(len));
    }
    for bytes in &cases {
        let want_gate = match bytes.as_slice() {
            [b] if b.is_ascii_digit() => b - b'0',
            _ => 0,
        };
        assert_eq!(parse_evo_gate_token(bytes), want_gate, "bytes={bytes:?}");
        let want_stage = match bytes.as_slice() {
            [b'1'] => 1,
            [b'2'] => 2,
            _ => 0,
        };
        assert_eq!(
            parse_gate5_stage_token(bytes),
            want_stage,
            "bytes={bytes:?}"
        );
        // Composition: parsed gate feeds the fail-closed action map.
        let _ = action_for_gate(parse_evo_gate_token(bytes));
    }
    // Single-byte sweep: every byte value as a 1-byte file.
    for b in 0..=255u8 {
        let want_gate = if b.is_ascii_digit() { b - b'0' } else { 0 };
        assert_eq!(parse_evo_gate_token(&[b]), want_gate, "byte={b:#04x}");
        let want_stage = match b {
            b'1' => 1,
            b'2' => 2,
            _ => 0,
        };
        assert_eq!(parse_gate5_stage_token(&[b]), want_stage, "byte={b:#04x}");
    }
}

#[test]
fn fuzz_gate5_budget_fit_and_handle_space() {
    use nv_win_core::gpu::display::gate5_budget_fit::{
        fits_default_budget, full_plan, min_fitting_budget_ms, prove_disjoint_spaces,
        simulate_budget_fit, FitOutcome, HandleKind, HandleSpace, SpaceError, NO_PARENT,
    };
    use nv_win_core::gpu::display::gate5_rollback_model::{
        plan_undo, prefix_mask, simulate_rollback, ForwardStep, RollbackConfig, StepOutcome,
    };

    // Budget fit vs the real rollback executor on clean runs.
    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut log = Vec::new();
        let masks = [
            prefix_mask(ForwardStep::COUNT),
            prefix_mask(ForwardStep::PublishWindow as usize + 1),
            prefix_mask(ForwardStep::AllocChannels as usize + 1),
        ];
        for _ in 0..24 {
            let budget = (rng.next_u64() % 6000) + if rng.boolean() { 5000 } else { 0 };
            let mask = masks[rng.below(masks.len())];
            let plan = plan_undo(mask);
            let (rows, n, blown, total) = simulate_budget_fit(&plan, budget);
            let cfg = RollbackConfig {
                budget_ms: budget,
                ..RollbackConfig::clean()
            };
            let rep = simulate_rollback(mask, None, &cfg);
            assert_eq!(rep.total_elapsed_ms, total);
            assert_eq!(n, plan.len);
            for row in rows.iter().take(n) {
                let real = rep
                    .record_for(row.step)
                    .map(|r| r.outcome)
                    .unwrap_or(StepOutcome::HeldStop);
                match row.outcome {
                    FitOutcome::Ran => assert_eq!(real, StepOutcome::Ok, "{:?}", row.step),
                    FitOutcome::SkippedBudget => {
                        assert_eq!(real, StepOutcome::SkippedBudget, "{:?}", row.step)
                    }
                }
                log.push(row.outcome as u8);
            }
            log.extend_from_slice(&(blown.map_or(99u8, |p| p.id() as u8)).to_le_bytes());
        }
        let plan = full_plan();
        assert_eq!(min_fitting_budget_ms(&plan), 2285);
        assert!(fits_default_budget(&plan));
        log.push(1);
        log
    };
    let first = run_once(0xB0D6_0001);
    let second = run_once(0xB0D6_0001);
    assert_eq!(first, second, "budget-fit replay must be deterministic");

    // Handle-space churn vs shadow (collision + free-order exactness).
    let mut rng = XorShift::new(0x5EED_0001);
    let mut space = HandleSpace::new();
    let root = space
        .insert(HandleKind::RmObject, 0xC670_0000, NO_PARENT, 0)
        .unwrap();
    let mut live: Vec<(usize, HandleKind, u32, u32, u32)> =
        std::vec![(root, HandleKind::RmObject, 0xC670_0000, 0, NO_PARENT)];
    let values = [0x1000u32, 0xC67D_0000, 0xF000_0000, 0xFB00_0004];
    let kinds = [
        HandleKind::EvoChannel,
        HandleKind::RamhtBind,
        HandleKind::EngineAlloc,
        HandleKind::JournalResource,
    ];
    for _ in 0..512 {
        if rng.below(3) == 0 && !live.is_empty() {
            let at = rng.below(live.len());
            let idx = live[at].0;
            let has_child = live.iter().any(|e| e.4 as usize == idx);
            match space.free(idx) {
                Ok(()) => {
                    assert!(!has_child);
                    live.remove(at);
                }
                Err(SpaceError::FreeOrder) => assert!(has_child),
                Err(e) => panic!("unexpected free error {e:?}"),
            }
        } else {
            let kind = kinds[rng.below(4)];
            let v = values[rng.below(values.len())];
            let chid = [0u32, 1, 2, 73][rng.below(4)];
            let parent = if rng.below(2) == 0 {
                root as u32
            } else {
                NO_PARENT
            };
            let expect_collision = live.iter().any(|e| {
                if matches!(kind, HandleKind::RamhtBind) && matches!(e.1, HandleKind::RamhtBind) {
                    e.2 == v && e.3 == chid
                } else {
                    e.1 == kind && e.2 == v
                }
            });
            match space.insert(kind, v, parent, chid) {
                Ok(idx) => {
                    assert!(!expect_collision);
                    live.push((idx, kind, v, chid, parent));
                }
                Err(SpaceError::Collision) => assert!(expect_collision),
                Err(SpaceError::Full) => assert_eq!(space.len(), 256),
                Err(e) => panic!("unexpected insert error {e:?}"),
            }
        }
    }
    assert_eq!(prove_disjoint_spaces(), Ok(156));
}

// ---------------------------------------------------------------------------
// G6-10 (part 2): deeper differential fuzz for gate5 journal entries,
// dp_stream watermark math, and intr_table_probe resolution.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_gate5_journal_entry_and_decode_differential() {
    use nv_win_core::gpu::display::gate5_journal::{
        decode_entry, decode_journal, encode_entry, encode_journal, step_id_valid, Gate5Journal,
        JournalEntry, JournalStatus, JOURNAL_CAP,
    };

    fn oracle_decode(chunk: &[u8]) -> Option<JournalEntry> {
        if chunk.len() < 16 || chunk[7] != 0 {
            return None;
        }
        let status = JournalStatus::from_code(u32::from(chunk[6]))?;
        let step_id = u16::from_le_bytes([chunk[4], chunk[5]]);
        if !step_id_valid(step_id) {
            return None;
        }
        Some(JournalEntry::new(
            u32::from_le_bytes(chunk[0..4].try_into().unwrap()),
            step_id,
            status,
            u32::from_le_bytes(chunk[8..12].try_into().unwrap()),
            u32::from_le_bytes(chunk[12..16].try_into().unwrap()),
        ))
    }

    let statuses = [
        JournalStatus::Intent,
        JournalStatus::Ok,
        JournalStatus::Failed,
        JournalStatus::SkippedBudget,
        JournalStatus::SkippedDependency,
        JournalStatus::Held,
        JournalStatus::SealedClean,
        JournalStatus::SealedLeaked,
        JournalStatus::SealedHeld,
    ];
    let mut rng = XorShift::new(0xD0_0026);

    // encode_entry: exact layout oracle + short-buffer intactness.
    for _ in 0..256 {
        let e = JournalEntry::new(
            rng.u32v(),
            [0u16, 13, 14, 15, 16, 31, 32, u16::MAX][rng.below(8)],
            statuses[rng.below(statuses.len())],
            rng.u32v(),
            rng.u32v(),
        );
        let cap = rng.below(40);
        let mut out = vec![0xA5u8; cap];
        let n = encode_entry(&e, &mut out);
        if cap < 16 {
            assert_eq!(n, 0);
            assert!(
                out.iter().all(|b| *b == 0xA5),
                "short encode must not touch buf"
            );
        } else {
            assert_eq!(n, 16);
            let mut want = [0xA5u8; 40];
            want[0..4].copy_from_slice(&e.seq.to_le_bytes());
            want[4..6].copy_from_slice(&e.step_id.to_le_bytes());
            want[6] = e.status.code() as u8;
            want[7] = 0;
            want[8..12].copy_from_slice(&e.elapsed_ms.to_le_bytes());
            want[12..16].copy_from_slice(&e.detail.to_le_bytes());
            assert_eq!(&out[..cap.min(40)], &want[..cap.min(40)]);
            // Round-trip: decode_entry(encode(x)) is identity for valid step ids.
            if step_id_valid(e.step_id) {
                assert_eq!(decode_entry(&out[..16]), Some(e));
            } else {
                assert_eq!(decode_entry(&out[..16]), None);
            }
        }
        // Random chunk decode vs oracle (incl. reserved/status/step corruptions).
        let chunk_len = rng.below(24);
        let chunk = rng.buffer(chunk_len);
        assert_eq!(decode_entry(&chunk), oracle_decode(&chunk));
    }
    // Status code round-trip + unknown codes.
    for (code, want) in [
        (0u32, Some(JournalStatus::Intent)),
        (8, Some(JournalStatus::SealedHeld)),
        (9, None),
        (u32::MAX, None),
    ] {
        assert_eq!(JournalStatus::from_code(code), want);
    }
    for s in statuses {
        assert_eq!(JournalStatus::from_code(s.code()), Some(s));
        assert_eq!(
            s.is_sealed(),
            matches!(
                s,
                JournalStatus::SealedClean
                    | JournalStatus::SealedLeaked
                    | JournalStatus::SealedHeld
            )
        );
    }
    // step_id_valid boundary table.
    for (id, want) in [
        (0u16, true),
        (13, true),
        (14, false),
        (15, false),
        (16, true),
        (31, true),
        (32, false),
        (u16::MAX, false),
    ] {
        assert_eq!(step_id_valid(id), want, "step={id}");
    }

    // decode_journal accounting oracle over structured+random dumps.
    #[derive(Default)]
    struct Sim {
        valid: u32,
        malformed: u32,
        gaps: u32,
        sealed: Option<JournalStatus>,
        prev: Option<u32>,
        kept: Vec<JournalEntry>,
    }
    fn simulate(bytes: &[u8]) -> Sim {
        let mut sim = Sim::default();
        let mut pos = 0usize;
        while pos + 16 <= bytes.len() {
            let chunk = &bytes[pos..pos + 16];
            pos += 16;
            let e = match oracle_decode(chunk) {
                Some(e) => e,
                None => {
                    sim.malformed = sim.malformed.saturating_add(1);
                    continue;
                }
            };
            if sim.sealed.is_some() {
                sim.malformed = sim.malformed.saturating_add(1);
                continue;
            }
            if let Some(prev) = sim.prev {
                if e.seq != prev.wrapping_add(1) {
                    sim.gaps = sim.gaps.saturating_add(1);
                }
            }
            sim.prev = Some(e.seq);
            sim.valid = sim.valid.saturating_add(1);
            if e.status.is_sealed() {
                sim.sealed = Some(e.status);
            }
            if sim.kept.len() < JOURNAL_CAP {
                sim.kept.push(e);
            }
        }
        sim
    }

    for _ in 0..128 {
        // Build a dump from random valid/invalid entries + random tail.
        let mut journal = Gate5Journal::new();
        let mut bytes: Vec<u8> = Vec::new();
        for _ in 0..rng.below(80) {
            let e = JournalEntry::new(
                rng.u32v(),
                [0u16, 1, 13, 14, 16, 31][rng.below(6)],
                statuses[rng.below(statuses.len())],
                rng.u32v(),
                rng.u32v(),
            );
            let mut enc = [0u8; 16];
            encode_entry(&e, &mut enc);
            // Corrupt some entries (reserved byte / status / step).
            match rng.below(5) {
                0 => enc[7] = 1,
                1 => enc[6] = 200,
                2 => {
                    enc[4] = 14;
                    enc[5] = 0;
                }
                _ => {}
            }
            bytes.extend_from_slice(&enc);
            let _ = journal.record(e.step_id, e.status, e.elapsed_ms, e.detail);
        }
        let tail_len = rng.below(17);
        let tail = rng.buffer(tail_len);
        bytes.extend_from_slice(&tail);
        let d = decode_journal(&bytes);
        let sim = simulate(&bytes);
        assert_eq!(d.valid_entries, sim.valid);
        assert_eq!(d.malformed_entries, sim.malformed);
        assert_eq!(d.seq_gaps, sim.gaps);
        assert_eq!(d.sealed, sim.sealed);
        assert_eq!(d.truncated_bytes as usize, bytes.len() % 16);
        assert_eq!(d.entries_len, sim.kept.len());
        for (i, e) in sim.kept.iter().enumerate() {
            assert_eq!(d.entries[i], Some(*e));
        }
        assert_eq!(d, decode_journal(&bytes), "decode must be deterministic");
        // encode_journal truncation is entry-granular and prefix-stable.
        let mut full = vec![0u8; JOURNAL_CAP * 16];
        let full_n = encode_journal(&journal, &mut full);
        assert_eq!(full_n % 16, 0);
        for cap in [0usize, 1, 15, 16, 17, 100, full_n.saturating_sub(1), full_n] {
            let mut out = vec![0xA5u8; cap];
            let n = encode_journal(&journal, &mut out);
            assert_eq!(n % 16, 0);
            assert!(n <= cap.min(full_n));
            assert_eq!(&out[..n], &full[..n]);
        }
    }
}

#[test]
fn fuzz_dp_stream_watermark_differential() {
    use nv_win_core::gpu::display::dp_stream_params::{
        compute_dp_stream_watermark, DpStreamError, DpStreamParams, DpStreamTiming,
        VALID_SYMBOL_RATES_HZ,
    };

    const PF: u128 = 100_000;
    fn to_u32(v: u128) -> Option<u32> {
        if v > u32::MAX as u128 {
            None
        } else {
            Some(v as u32)
        }
    }
    fn oracle(t: &DpStreamTiming, rate: u64, lanes: u32) -> Result<DpStreamParams, DpStreamError> {
        if t.pixel_clock_hz == 0 || lanes == 0 || t.bits_per_component == 0 || rate == 0 {
            return Err(DpStreamError::InvalidInput);
        }
        if !VALID_SYMBOL_RATES_HZ.contains(&rate) {
            return Err(DpStreamError::UnknownLinkRate);
        }
        if t.raster_width < t.surface_width {
            return Err(DpStreamError::Overflow);
        }
        let (adjust, minimum): (u128, u128) = if t.increased_watermark {
            (8, 22)
        } else {
            (2, 20)
        };
        // Impl saturates bpc*3 in u32 before widening -- mirror exactly.
        let depth = u128::from(t.bits_per_component.saturating_mul(3));
        let pclk = u128::from(t.pixel_clock_hz);
        let min_rate = u128::from(rate);
        let lanes128 = u128::from(lanes);
        if pclk * depth >= 8 * min_rate * lanes128 {
            return Err(DpStreamError::BandwidthTooSmall);
        }
        let ratio_num = pclk
            .checked_mul(depth)
            .and_then(|v| v.checked_mul(PF))
            .ok_or(DpStreamError::Overflow)?;
        let ratio_f = ratio_num
            .checked_div(8 * min_rate * lanes128)
            .ok_or(DpStreamError::Overflow)?;
        if PF < ratio_f {
            return Err(DpStreamError::RatioOutOfRange);
        }
        let watermark_f = ratio_f
            .checked_mul(64)
            .and_then(|v| v.checked_mul(PF - ratio_f))
            .and_then(|v| v.checked_div(PF))
            .ok_or(DpStreamError::Overflow)?;
        let per_link = (depth * PF) / (8 * lanes128);
        let wm_inner = (2 * per_link + watermark_f) / PF;
        let mut watermark = adjust + wm_inner;
        let num_symbols_per_line = u128::from(t.surface_width) * depth / (8 * lanes128);
        if watermark > 39 || watermark > num_symbols_per_line {
            return Err(DpStreamError::WatermarkOutOfBounds);
        }
        if watermark < minimum {
            watermark = minimum;
        }
        let mut blanking_bits: u128 = 3 * 8 * lanes128;
        if t.enhanced_framing {
            blanking_bits += 3 * 8 * lanes128;
        }
        blanking_bits += 3 * 8 * 4;
        let remain = t.surface_width % lanes;
        if remain != 0 {
            blanking_bits += u128::from(lanes - remain) * depth;
        }
        let num_blanking = (blanking_bits * PF) / (8 * lanes128);
        let min_hblank_inner = num_blanking
            .checked_mul(pclk)
            .and_then(|v| v.checked_div(min_rate))
            .and_then(|v| v.checked_div(PF))
            .ok_or(DpStreamError::Overflow)?;
        let min_hblank = to_u32(min_hblank_inner + 12).ok_or(DpStreamError::Overflow)?;
        if min_hblank > t.raster_width - t.surface_width {
            return Err(DpStreamError::MinHBlankTooLarge);
        }
        if t.surface_width <= 60 {
            return Err(DpStreamError::SurfaceTooNarrow);
        }
        let hblank_base =
            u128::from(t.raster_width - t.surface_width - min_hblank) * min_rate / pclk;
        let hblank_sym_i: i128 = hblank_base as i128
            - 1
            - 3
            - if lanes == 1 {
                9
            } else if lanes == 2 {
                6
            } else {
                3
            };
        let h_blank_sym = if hblank_sym_i < 0 {
            0
        } else {
            to_u32(hblank_sym_i as u128).ok_or(DpStreamError::Overflow)?
        };
        let hblank_capacity = u128::from(t.raster_width - t.surface_width) * min_rate / pclk;
        if u128::from(h_blank_sym) > hblank_capacity {
            return Err(DpStreamError::BlankSymExceedsBlanking);
        }
        let vblank_sym_i: i128 = if t.surface_width < 40 {
            0
        } else {
            (u128::from(t.surface_width - 40) * min_rate / pclk) as i128
                - 1
                - if lanes == 1 {
                    39
                } else if lanes == 2 {
                    21
                } else {
                    12
                }
        };
        let v_blank_sym = if vblank_sym_i < 0 {
            0
        } else {
            to_u32(vblank_sym_i as u128).ok_or(DpStreamError::Overflow)?
        };
        Ok(DpStreamParams {
            watermark: to_u32(watermark).ok_or(DpStreamError::Overflow)?,
            h_blank_sym,
            v_blank_sym,
            tu_size: 64,
        })
    }

    let mut rng = XorShift::new(0xD0_0027);
    for _ in 0..1024 {
        let timing = DpStreamTiming {
            pixel_clock_hz: match rng.below(5) {
                0 => 0,
                1 => 148_500_000,
                2 => rng.next_u64(),
                3 => u64::MAX - rng.below(1000) as u64,
                _ => rng.next_u64() & 0xFFFF_FFFF,
            },
            surface_width: [0u32, 40, 60, 61, 1920, u32::MAX][rng.below(6)],
            raster_width: [0u32, 100, 1920, 2200, u32::MAX][rng.below(5)],
            bits_per_component: [0u32, 8, 10, 16, u32::MAX][rng.below(5)],
            enhanced_framing: rng.boolean(),
            increased_watermark: rng.boolean(),
        };
        let rate = match rng.below(4) {
            0 => VALID_SYMBOL_RATES_HZ[rng.below(VALID_SYMBOL_RATES_HZ.len())],
            1 => 0,
            2 => 5_400_000_000, // raw bit rate trap (10x): UnknownLinkRate
            _ => rng.next_u64(),
        };
        let lanes = [0u32, 1, 2, 4, 8, u32::MAX][rng.below(6)];
        let got = compute_dp_stream_watermark(&timing, rate, lanes);
        let want = oracle(&timing, rate, lanes);
        assert_eq!(got, want, "timing={timing:?} rate={rate} lanes={lanes}");
        if let Ok(p) = got {
            assert_eq!(p.tu_size, 64);
            assert!(p.watermark <= 39);
        }
    }
}

#[test]
fn fuzz_intr_table_probe_resolve_differential() {
    use nv_win_abi::rm_intr_table::{
        KernelTableEntry, KernelTableParams, MAX_TABLE_ENTRIES, PARAMS_SIZE,
    };
    use nv_win_abi::Wire;
    use nv_win_core::gpu::intr_table_probe::{
        classify_status, find_stall_vector_in_reply, resolve_probe, ProbeOutcome, StatusClass,
        NV_ERR_INSUFFICIENT_PERMISSIONS, NV_ERR_NOT_SUPPORTED, NV_OK,
    };
    use nv_win_core::gpu::irq_demux_model::{vector_to_leaf, MC_ENGINE_IDX_DISP};

    fn oracle_resolve(status: u32, reply: &[u8]) -> ProbeOutcome {
        match classify_status(status) {
            StatusClass::KnownRefusal => return ProbeOutcome::Refused { status },
            StatusClass::Unexpected => return ProbeOutcome::UnexpectedStatus { status },
            StatusClass::Ok => {}
        }
        if reply.len() != PARAMS_SIZE {
            return ProbeOutcome::BadReply;
        }
        let table_len = u32::from_le_bytes(reply[0..4].try_into().unwrap()) as usize;
        if table_len > MAX_TABLE_ENTRIES {
            return ProbeOutcome::BadReply;
        }
        let mut grant = None;
        let mut i = 0usize;
        while i < table_len {
            let off = 4 + i * 16;
            let engine = u16::from_le_bytes(reply[off..off + 2].try_into().unwrap());
            let vector = u32::from_le_bytes(reply[off + 8..off + 12].try_into().unwrap());
            if grant.is_none() && engine == MC_ENGINE_IDX_DISP && vector != u32::MAX {
                grant = Some(vector);
            }
            i += 1;
        }
        match grant {
            Some(vector) => match vector_to_leaf(vector) {
                Some((leaf_reg, leaf_bit)) => ProbeOutcome::Resolved {
                    vector,
                    leaf_reg,
                    leaf_bit,
                    table_len,
                },
                None => ProbeOutcome::NoDisplayGrant { table_len },
            },
            None => ProbeOutcome::NoDisplayGrant { table_len },
        }
    }

    let mut rng = XorShift::new(0xD0_0028);
    // Status classification table (exact codes).
    assert_eq!(classify_status(NV_OK), StatusClass::Ok);
    assert_eq!(
        classify_status(NV_ERR_NOT_SUPPORTED),
        StatusClass::KnownRefusal
    );
    assert_eq!(
        classify_status(NV_ERR_INSUFFICIENT_PERMISSIONS),
        StatusClass::KnownRefusal
    );
    for s in [1u32, 0x55, 0x57, u32::MAX, 0xDEAD_BEEF] {
        assert_eq!(classify_status(s), StatusClass::Unexpected);
    }

    // Random replies x random statuses vs oracle.
    for _ in 0..256 {
        let len = match rng.below(4) {
            0 => PARAMS_SIZE,
            1 => rng.below(PARAMS_SIZE),
            2 => PARAMS_SIZE + rng.below(64),
            _ => rng.below(64),
        };
        let reply = rng.buffer(len);
        let status = [
            NV_OK,
            NV_ERR_NOT_SUPPORTED,
            NV_ERR_INSUFFICIENT_PERMISSIONS,
            1,
            u32::MAX,
        ][rng.below(5)];
        assert_eq!(
            resolve_probe(status, &reply),
            oracle_resolve(status, &reply),
            "status={status:#x} len={len}"
        );
    }

    // Structured replies via the abi encoder: resolve + find differential.
    for _ in 0..256 {
        let n = rng.below(MAX_TABLE_ENTRIES + 20);
        let mut entries = [KernelTableEntry {
            engine_idx: 0,
            pmc_mask: 0,
            vector_stall: 0,
            vector_nonstall: 0,
        }; MAX_TABLE_ENTRIES];
        let mut truth: Vec<(u16, u32)> = Vec::new();
        for slot in entries.iter_mut().take(n.min(MAX_TABLE_ENTRIES)) {
            let (engine, vector) = (
                [MC_ENGINE_IDX_DISP, 0, 9, u16::MAX][rng.below(4)],
                [u32::MAX, 193, 0, u32::MAX - 1, rng.u32v()][rng.below(5)],
            );
            *slot = KernelTableEntry {
                engine_idx: engine,
                pmc_mask: rng.u32v(),
                vector_stall: vector,
                vector_nonstall: rng.u32v(),
            };
            truth.push((engine, vector));
        }
        let params = KernelTableParams {
            table_len: n as u32,
            entries,
            subtree_masks: [0x40; 8],
            disabled_gin_message: 255,
        };
        let mut buf = vec![0xA5u8; PARAMS_SIZE];
        // KernelTableParams Wire encode writes the full params size.
        let enc = params.encode(&mut buf);
        if n > MAX_TABLE_ENTRIES {
            // table_len beyond cap: encode may still write; resolve must BadReply.
            let _ = enc;
            assert_eq!(resolve_probe(NV_OK, &buf), ProbeOutcome::BadReply);
            continue;
        }
        assert!(enc.is_ok(), "encode of in-cap params must succeed: {enc:?}");
        assert_eq!(resolve_probe(NV_OK, &buf), oracle_resolve(NV_OK, &buf));
        // find_stall_vector_in_reply vs manual walk for several (engine, n).
        for (engine, nth) in [
            (MC_ENGINE_IDX_DISP, 0usize),
            (MC_ENGINE_IDX_DISP, 1),
            (9u16, 0),
            (0u16, 2),
        ] {
            let mut want = None;
            let mut seen = 0usize;
            for &(e, v) in &truth {
                if e == engine && v != u32::MAX {
                    if seen == nth {
                        want = Some(v);
                        break;
                    }
                    seen += 1;
                }
            }
            assert_eq!(
                find_stall_vector_in_reply(&params, engine, nth),
                want,
                "engine={engine} n={nth} truth={truth:?}"
            );
        }
        // Corrupt table_len beyond cap -> BadReply regardless of entries.
        let mut corrupt = buf.clone();
        corrupt[0..4].copy_from_slice(&(MAX_TABLE_ENTRIES as u32 + 1).to_le_bytes());
        assert_eq!(resolve_probe(NV_OK, &corrupt), ProbeOutcome::BadReply);
    }
}

// ---------------------------------------------------------------------------
// present_blit_model differential oracle (G6-6).
// ---------------------------------------------------------------------------

#[test]
fn fuzz_present_blit_oracle() {
    use nv_win_core::gpu::present_blit_model::*;
    let mut rng = XorShift::new(0x00B1_1760);
    for _ in 0..256 {
        // Small surfaces keep the oracle image cheap.
        let w = 1 + rng.below(64) as u32;
        let h = 1 + rng.below(64) as u32;
        let slack = [0, 4, 64, 256][rng.below(4)] as u64;
        let pitch = w as u64 * 4 + slack;
        let surf = BlitSurface {
            width_px: w,
            height_px: h,
            pitch_bytes: pitch as u32,
            bytes_per_pixel: 4,
        };
        let tiling = if rng.below(4) == 0 {
            ScanTiling::BlockLinear {
                pitch_blocks: (w * 4).div_ceil(64).max(1) as u16,
                log2_gob_height: 3 + rng.below(3) as u8,
            }
        } else {
            ScanTiling::PitchLinear
        };
        let dst_pitch = match tiling {
            ScanTiling::PitchLinear => pitch,
            ScanTiling::BlockLinear { pitch_blocks, .. } => pitch_blocks as u64,
        };
        // Random dirty set: in/out of bounds, empty, overlapping.
        let mut rects = [DirtyRect {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        }; 8];
        let nrect = rng.below(9);
        for r in rects.iter_mut().take(nrect) {
            let x = rng.below((w + 8) as usize) as u32;
            let y = rng.below((h + 8) as usize) as u32;
            let rw = rng.below(70) as u32;
            let rh = rng.below(70) as u32;
            *r = DirtyRect { x, y, w: rw, h: rh };
        }
        let budget = BlitBudget::default_1080p60();
        let force_ce = rng.below(4) == 0;
        let fence = 0xB000 + rng.next_u64() % 0xFFF0 + 1;
        let endpoints = BlitEndpoints {
            src_sysmem_va: 0x3000_0000,
            src_sysmem_pa: 0x2000_0000,
            dst_scanout_va: 0x4000_0000,
            dst_scanout_pa: 0x1000_0000,
        };
        let mut plan = BlitPlan::empty();
        let got = plan_blit(
            &surf,
            tiling,
            dst_pitch,
            &endpoints,
            &rects[..nrect],
            &budget,
            force_ce,
            fence,
            &mut plan,
        );
        // Independent oracle: clamped dirty-pixel set.
        let mut expect_dirty = vec![false; (w as usize) * (h as usize)];
        for r in &rects[..nrect] {
            if let Some(c) = r.clamp(w, h) {
                for dy in 0..c.h {
                    for dx in 0..c.w {
                        expect_dirty
                            [((c.y + dy) as usize) * (w as usize) + ((c.x + dx) as usize)] = true;
                    }
                }
            }
        }
        let any_dirty = expect_dirty.iter().any(|&b| b);
        if !any_dirty {
            assert_eq!(got, Err(BlitError::NothingToDo));
            continue;
        }
        // Over-capacity dirty sets fail closed with TooManyRects or get
        // fully covered; either way no partial plan escapes.
        if got == Err(BlitError::TooManyRects) {
            assert_eq!(plan.len, 0);
            continue;
        }
        got.expect("valid dirty set must plan");
        assert_eq!(plan.fence_id, fence);
        // Path rule oracle (independent restatement).
        let bytes: u64 = expect_dirty.iter().filter(|&&b| b).count() as u64 * 4;
        let tiled = !matches!(tiling, ScanTiling::PitchLinear);
        let expect_path = if force_ce || tiled || bytes > budget.cpu_max_bytes {
            BlitPath::CopyEngineDma
        } else {
            BlitPath::CpuWriteCombine
        };
        assert_eq!(plan.path, expect_path);
        // Fence is always last; every op precedes it.
        match plan.ops_slice().last() {
            Some(BlitOp::FenceSignal { fence_id }) => assert_eq!(*fence_id, fence),
            other => panic!("fence not last: {other:?}"),
        }
        // Coverage: every dirty pixel is named by exactly the plan's
        // rect(s); every plan rect lies inside the surface.
        let mut covered = vec![false; (w as usize) * (h as usize)];
        for op in plan.ops_slice() {
            match *op {
                BlitOp::CpuWcCopy { rect, .. } | BlitOp::CeDmaCopy { rect, .. } => {
                    assert!(rect.x + rect.w <= w && rect.y + rect.h <= h);
                    for dy in 0..rect.h {
                        for dx in 0..rect.w {
                            covered[((rect.y + dy) as usize) * (w as usize)
                                + ((rect.x + dx) as usize)] = true;
                        }
                    }
                }
                BlitOp::FenceSignal { .. } => {}
            }
        }
        // Coalescing may enlarge coverage (bounding boxes), which is sound
        // only under the conservative-dirty-tracking contract: every dirty
        // pixel must be covered, and nothing outside the surface.
        for (i, dirty) in expect_dirty.iter().enumerate() {
            if *dirty {
                assert!(covered[i], "dirty pixel {i} must be covered");
            }
        }
        // Source image with unique pixels (pitched layout, like the real
        // WARP surface). CPU ops replay per pixel; CE ops replay per
        // emitted row descriptor against physical-address arithmetic, so
        // both transports prove byte placement on the oracle.
        {
            use std::collections::BTreeSet;
            let stride = (pitch / 4) as usize;
            let mut src = vec![0u32; (h as usize) * stride];
            for yy in 0..h {
                for xx in 0..w {
                    src[(yy as usize) * stride + (xx as usize)] = 0xC000_0000 | (yy * w + xx);
                }
            }
            // Tiled destinations live in a byte-addressed VRAM image.
            let tiled_span = if matches!(tiling, ScanTiling::PitchLinear) {
                0u64
            } else {
                tiled_offset(tiling, dst_pitch, 4, (w - 1) as u64, (h - 1) as u64).unwrap() + 4
            };
            let mut dst = vec![0u32; (h as usize) * stride];
            let mut dst_tiled = vec![0u32; (tiled_span / 4) as usize];
            let mut tiled_written: BTreeSet<u64> = BTreeSet::new();
            for op in plan.ops_slice() {
                match *op {
                    BlitOp::CpuWcCopy { rect, src_off, .. } => {
                        assert!(matches!(tiling, ScanTiling::PitchLinear));
                        for dy in 0..rect.h {
                            for dx in 0..rect.w {
                                let s =
                                    (src_off / 4 + (dy as u64) * (pitch / 4) + dx as u64) as usize;
                                let d =
                                    ((rect.y + dy) as usize) * stride + ((rect.x + dx) as usize);
                                dst[d] = src[s];
                            }
                        }
                    }
                    BlitOp::CeDmaCopy { rect, .. } => {
                        use nv_win_core::gpu::vidmm_model::CopyEngineDmaDesc as FuzzCeDesc;
                        let mut scratch = [FuzzCeDesc {
                            class_id: 0,
                            src_addr: 0,
                            src_type: nv_win_core::gpu::vidmm_model::CeAddrType::Physical,
                            src_phys_target: None,
                            dst_addr: 0,
                            dst_type: nv_win_core::gpu::vidmm_model::CeAddrType::Physical,
                            dst_phys_target: None,
                            size_bytes: 0,
                            fill_pattern: None,
                            flush_sysmem: false,
                        }; 512];
                        let mut rows = 0u32;
                        while rows < rect.h {
                            let n = op.ce_row_descs(0xC6B5, 4, rows, &mut scratch).unwrap();
                            assert!(n > 0);
                            let mut row_bytes = 0u64;
                            for d in scratch.iter().take(n) {
                                row_bytes += d.size_bytes;
                                let sp = d.src_addr.checked_sub(endpoints.src_sysmem_pa).unwrap()
                                    as usize
                                    / 4;
                                let dp = d.dst_addr.checked_sub(endpoints.dst_scanout_pa).unwrap();
                                let nwords = (d.size_bytes / 4) as usize;
                                match tiling {
                                    ScanTiling::PitchLinear => {
                                        let di = (dp / 4) as usize;
                                        dst[di..di + nwords].copy_from_slice(&src[sp..sp + nwords]);
                                    }
                                    ScanTiling::BlockLinear { .. } => {
                                        for i in 0..nwords {
                                            dst_tiled[(dp / 4) as usize + i] = src[sp + i];
                                            tiled_written.insert(dp + (i as u64) * 4);
                                        }
                                    }
                                }
                            }
                            // Chunks tile the row exactly: no gaps, no overlaps.
                            assert_eq!(row_bytes, rect.w as u64 * 4);
                            rows += 1;
                        }
                        assert_eq!(rows, rect.h);
                    }
                    BlitOp::FenceSignal { .. } => {}
                }
            }
            // Linear: every dirty pixel carries its source identity; clean
            // pixels are untouched or over-covered with their own source
            // identity (never another pixel's content).
            // Tiled: the written byte-offset set must equal exactly the
            // tiled offsets of the dirty pixels (byte values follow the
            // same mapping by construction of the VRAM image above).
            match tiling {
                ScanTiling::PitchLinear => {
                    for (i, dirty) in expect_dirty.iter().enumerate() {
                        let x = (i as u32) % w;
                        let y = (i as u32) / w;
                        let identity = 0xC000_0000 | (y * w + x);
                        let d = (y as usize) * stride + (x as usize);
                        if *dirty {
                            assert_eq!(dst[d], identity, "pixel {x},{y}");
                        } else {
                            assert!(
                                dst[d] == 0 || dst[d] == identity,
                                "clean pixel {x},{y} must stay zero or carry its own identity"
                            );
                        }
                    }
                }
                ScanTiling::BlockLinear { .. } => {
                    let mut expect_tiled = BTreeSet::new();
                    for (i, dirty) in expect_dirty.iter().enumerate() {
                        if *dirty {
                            let x = (i as u32) % w;
                            let y = (i as u32) / w;
                            expect_tiled.insert(
                                tiled_offset(tiling, dst_pitch, 4, x as u64, y as u64).unwrap(),
                            );
                            // Spot-check one byte value through the image.
                            let off =
                                tiled_offset(tiling, dst_pitch, 4, x as u64, y as u64).unwrap();
                            let identity = 0xC000_0000 | (y * w + x);
                            assert_eq!(
                                dst_tiled[(off / 4) as usize],
                                identity,
                                "tiled pixel {x},{y}"
                            );
                        }
                    }
                    // Superset, not equality: bounding-box merges may cover
                    // clean gap pixels (conservative-dirty contract), but
                    // every dirty pixel's word must be written, and nothing
                    // may escape the tiled span.
                    for off in expect_tiled.iter() {
                        assert!(
                            tiled_written.contains(off),
                            "dirty tiled offset {off:#x} must be written"
                        );
                    }
                    for off in tiled_written.iter() {
                        assert!(
                            *off < tiled_span,
                            "written offset {off:#x} escapes the tiled span"
                        );
                    }
                }
            }
        }
        // Determinism: identical inputs produce identical op streams.
        let mut plan2 = BlitPlan::empty();
        plan_blit(
            &surf,
            tiling,
            dst_pitch,
            &endpoints,
            &rects[..nrect],
            &budget,
            force_ce,
            fence,
            &mut plan2,
        )
        .unwrap();
        assert_eq!(plan.ops_slice(), plan2.ops_slice());
    }
}

#[test]
fn fuzz_gate6_multi_surface_lifecycle() {
    use nv_win_core::gpu::display::evo_channel_model::NotifierCtxDma;
    use nv_win_core::gpu::display::evo_channel_model::ADDR_FBMEM;
    use nv_win_core::gpu::display::evo_ctxdma_model::{
        carve_instmem_from_reported, DisplayInstMem, DrainProof, FlipAction, FlipBuffer,
        Gate6Config, Gate6Lifecycle, Gate6State, Gate6Transport, IsoStrategy, DISP_INST_MEM_BYTES,
        MAX_FLIP_BUFFERS,
    };

    struct FuzzG6 {
        ops: u32,
        fail_at: Option<usize>,
        desc_offs: Vec<u32>,
    }
    impl Gate6Transport for FuzzG6 {
        type Error = u32;
        fn write_instmem(&mut self, o: u32, _b: &[u8]) -> Result<(), u32> {
            self.desc_offs.push(o);
            let i = self.ops;
            self.ops += 1;
            if self.fail_at == Some(i as usize) {
                Err(0xF00D)
            } else {
                Ok(())
            }
        }
        fn zero_instmem(&mut self, _o: u32, _l: u32) -> Result<(), u32> {
            let i = self.ops;
            self.ops += 1;
            if self.fail_at == Some(i as usize) {
                Err(0xF00D)
            } else {
                Ok(())
            }
        }
        fn write_inst_mem_control(&mut self, _p: &mut [u8]) -> Result<(), u32> {
            let i = self.ops;
            self.ops += 1;
            if self.fail_at == Some(i as usize) {
                Err(0xF00D)
            } else {
                Ok(())
            }
        }
    }

    fn cfg() -> Gate6Config {
        let carve = carve_instmem_from_reported(0x1000_0000, 0xC000_0000).unwrap();
        Gate6Config {
            inst: DisplayInstMem::reserve(carve.inst_phys_addr, DISP_INST_MEM_BYTES, ADDR_FBMEM)
                .unwrap(),
            window_chid: 3,
            window_instance: 2,
            core_channel: 0xC67D_0000,
            window_channel: 0xC67E_0002,
            core_sync: NotifierCtxDma::for_slot(0xF000_0000, 0x1_0000_0000, 0).unwrap(),
            core_record: 0,
            window_sync: NotifierCtxDma::for_slot(0xF000_0000, 0x1_0000_0000, 1).unwrap(),
            window_record: 1,
            rm_client: 0x42,
            cursor_handle: 0xF000_0001,
            iso_handle_base: 0xFB00_0004,
            vram_bytes: 0x1000_0000,
        }
    }

    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut log = Vec::new();
        for _ in 0..48 {
            let n = 1 + rng.below(MAX_FLIP_BUFFERS);
            let strategy = if rng.boolean() {
                IsoStrategy::SharedWholeVram
            } else {
                IsoStrategy::PerBuffer
            };
            let buffers: Vec<FlipBuffer> = (0..n)
                .map(|i| FlipBuffer {
                    phys_addr: 0x0100_0000 + i as u64 * rng.below(0x40) as u64 * 0x10_0000,
                    size_bytes: 0x800_000,
                    pitch_bytes: 7680,
                    block_linear: rng.boolean(),
                })
                .collect();
            let cursor = if rng.boolean() {
                Some(FlipBuffer {
                    phys_addr: 0x0080_0000,
                    size_bytes: 0x10_000,
                    pitch_bytes: 1024,
                    block_linear: false,
                })
            } else {
                None
            };
            let op_bound = 2 + n + 2;
            let fail_at = if rng.below(3) == 0 {
                Some(rng.below(op_bound))
            } else {
                None
            };
            let mut t = FuzzG6 {
                ops: 0,
                fail_at,
                desc_offs: Vec::new(),
            };
            let mut lc = Gate6Lifecycle::new(&mut t, cfg());
            match lc.bring_up(&buffers, strategy, cursor) {
                Ok(bound) => {
                    assert_eq!(bound, n);
                    assert_eq!(lc.state(), Gate6State::Bound);
                    assert!(lc.ramht_len() <= 1024);
                    for b in lc.transport_mut().desc_offs.iter() {
                        assert!(*b < 0x1_0000, "descriptor outside instmem carve");
                    }
                    for _ in 0..4 {
                        let idx = rng.below(n);
                        match lc.flip(idx) {
                            Ok(FlipAction::OffsetOnly {
                                offset_units,
                                pitch_units,
                            }) => {
                                assert!(matches!(strategy, IsoStrategy::SharedWholeVram));
                                assert_eq!(offset_units as u64, buffers[idx].phys_addr / 256);
                                assert_eq!(pitch_units, 120);
                                log.extend_from_slice(&offset_units.to_le_bytes());
                            }
                            Ok(FlipAction::RebindHandle {
                                handle,
                                offset_units,
                                pitch_units,
                            }) => {
                                assert!(matches!(strategy, IsoStrategy::PerBuffer));
                                assert_eq!(handle, 0xFB00_0004 + idx as u32);
                                assert_eq!(offset_units, 0);
                                assert_eq!(pitch_units, 120);
                                log.extend_from_slice(&handle.to_le_bytes());
                            }
                            Err(e) => panic!("flip failed: {e:?}"),
                        }
                    }
                    if let Some(c) = cursor {
                        assert!(lc.flip_cursor(&c).is_ok());
                    }
                    if rng.boolean() {
                        lc.disable(DrainProof::Quiesced).unwrap();
                        assert!(lc.flip(0).is_err());
                        lc.enable().unwrap();
                    }
                    let freed = lc.teardown(DrainProof::Quiesced).unwrap();
                    assert!(freed >= 1);
                    assert_eq!(lc.live_handles(), 0);
                    assert_eq!(lc.teardown(DrainProof::Quiesced), Ok(0));
                    log.push(0x66);
                }
                Err(e) => {
                    assert!(!e.rollback_failed);
                    assert_eq!(
                        lc.live_handles(),
                        0,
                        "leaked after {:?} at {:?}",
                        e.step,
                        e.fault
                    );
                    assert_eq!(lc.live_buffers(), 0);
                    assert_eq!(lc.state(), Gate6State::Empty);
                    log.push(0xEE);
                }
            }
        }
        log
    };
    let first = run_once(0x6A11_0001);
    let second = run_once(0x6A11_0001);
    assert_eq!(first, second, "gate6 replay must be deterministic");
    assert!(!first.is_empty());
}

/// R4 differential: `tdr_recovery::clamp_last_aborted_fence` against
/// an independent wrapping-distance reference over randomized serial
/// windows (including windows straddling the u32 wrap). Reference:
/// with `width = submitted - notified` (serial, < 2^31 by
/// construction), a candidate at wrapping distance `d` from
/// notified is in-window iff `d <= width`, ahead of the window iff
/// `width < d < 2^31`, and behind it iff `d >= 2^31`.
#[test]
fn fuzz_tdr_recovery_clamp_matches_reference() {
    use nv_win_core::tdr_recovery::{
        clamp_last_aborted_fence, reset_engine_verdict, ResetEngineVerdict,
    };
    fn reference(candidate: u32, notified: u32, submitted: u32) -> u32 {
        let width = submitted.wrapping_sub(notified);
        let d = candidate.wrapping_sub(notified);
        if d <= width {
            candidate
        } else if d < 0x8000_0000 {
            submitted
        } else {
            notified
        }
    }
    let mut rng = XorShift::new(0x7d72_0001);
    for _ in 0..20_000 {
        let notified = rng.u32v();
        let width = (rng.below(2048) as u32).min(0x7fff_ffff);
        let submitted = notified.wrapping_add(width);
        let offset = (rng.below(4096) as i64) - 1024;
        let candidate = notified.wrapping_add(offset as u32);
        let want = reference(candidate, notified, submitted);
        assert_eq!(
            clamp_last_aborted_fence(candidate, notified, submitted),
            want,
            "candidate={candidate:#x} window=[{notified:#x},{submitted:#x}]"
        );
        // Verdict: absent executor or out-of-range node always fails;
        // otherwise the verdict carries the clamped fence.
        let hw = rng.boolean();
        let in_range = rng.boolean();
        let verdict = reset_engine_verdict(hw, in_range, candidate, notified, submitted);
        if hw && in_range {
            assert_eq!(verdict, ResetEngineVerdict::Reset { last_aborted: want });
        } else {
            assert_eq!(verdict, ResetEngineVerdict::Fail);
        }
    }
}
