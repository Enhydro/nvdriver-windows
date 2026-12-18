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
