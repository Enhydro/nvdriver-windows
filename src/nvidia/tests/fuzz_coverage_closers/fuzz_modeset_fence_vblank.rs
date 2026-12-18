// ---------------------------------------------------------------------
// first_modeset_model
// ---------------------------------------------------------------------

#[test]
fn fuzz_first_modeset_model_random_runs() {
    use nv_win_core::gpu::display::dp_link_model::LinkRate as MsRate;
    use nv_win_core::gpu::display::evo_core::Generation;
    use nv_win_core::gpu::display::first_modeset_model::{
        canonical_panel_edid, encode_trace, run_modeset, run_modeset_with_edid, trace_digest,
        AuxFailure, FaultPoint, ModesetConfig, Outcome, ScriptedSink, SinkScenario, Stage, StepTag,
        Trace, TraceStep, GATE_SLOT, MAX_TRACE_STEPS,
    };
    use nv_win_core::hw_gate::{evaluate_gate, GateInputs};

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
    let rates = [MsRate::Rbr, MsRate::Hbr, MsRate::Hbr2, MsRate::Hbr3];
    let mut rng = XorShift::new(0xE0_0026);

    // Trace capacity is fail-closed.
    let mut trace = Trace::empty();
    let step = TraceStep {
        stage: Stage::Present,
        action: nv_win_core::gpu::display::first_modeset_model::TraceAction::HwGateEvaluate,
        tag: StepTag::Decision,
        detail: 1,
        expected: 1,
    };
    for _ in 0..MAX_TRACE_STEPS {
        assert!(trace.push(step));
    }
    assert!(!trace.push(step));
    assert_eq!(trace.len, MAX_TRACE_STEPS);
    assert_eq!(trace.get(MAX_TRACE_STEPS), None);
    assert_eq!(
        trace.count(nv_win_core::gpu::display::first_modeset_model::TraceAction::HwGateEvaluate),
        MAX_TRACE_STEPS
    );
    assert!(
        trace.contains(nv_win_core::gpu::display::first_modeset_model::TraceAction::HwGateEvaluate)
    );

    let mut canonical = [0u8; 128];
    canonical_panel_edid(&mut canonical);
    assert_eq!(
        canonical[127],
        0u8.wrapping_sub(canonical[..127].iter().fold(0u8, |a, b| a.wrapping_add(*b)))
    );

    for _ in 0..1024 {
        let mut cfg = ModesetConfig::panel_default();
        cfg.subdevice = rng.u32v();
        cfg.display_id = match rng.below(3) {
            0 => 0x800,
            _ => rng.u32v(),
        };
        cfg.head = rng.below(6) as u32;
        cfg.sor = rng.byte();
        cfg.sor_protocol = rng.byte();
        cfg.window = rng.below(4) as u8;
        cfg.generation = match rng.below(2) {
            0 => Generation::Ampere,
            _ => Generation::Blackwell,
        };
        cfg.caps.max_rate = *rng.pick(&rates);
        cfg.caps.max_lanes = *rng.pick(&[0u8, 1, 2, 4, 255]);
        cfg.caps.fec = rng.boolean();
        cfg.bpp = match rng.below(3) {
            0 => 24,
            1 => 0,
            _ => rng.u32v(),
        };
        cfg.opt_in_present = rng.boolean();
        cfg.boot_kicks = match rng.below(4) {
            0 => 0,
            1 => 1,
            2 => u32::MAX,
            _ => rng.u32v() % 4,
        };
        cfg.prev_boot_abrupt = rng.boolean();
        cfg.ack_crash = rng.boolean();
        cfg.surface_gpu_va = match rng.below(3) {
            0 => 0x1000_2000,
            1 => 0,
            _ => rng.next_u64(),
        };
        cfg.surface_pitch_bytes = match rng.below(3) {
            0 => 7680,
            1 => 0,
            _ => rng.u32v(),
        };
        cfg.context_dma_iso = rng.u32v();
        cfg.context_dma_base = rng.next_u64();
        cfg.present_id = rng.next_u64();
        cfg.fault = *rng.pick(&faults);
        let sink = ScriptedSink {
            scenario: *rng.pick(&scenarios),
            aux_failure: *rng.pick(&aux_failures),
            max_rate: *rng.pick(&rates),
            max_lanes: *rng.pick(&[0u8, 1, 2, 4, 255]),
        };
        // EDID variants: canonical, truncated, random, corrupted.
        let edid_choice = rng.below(4);
        let mut corrupted = canonical;
        if edid_choice == 3 {
            let idx = rng.below(128);
            corrupted[idx] ^= 1u8 << rng.below(8) as u32;
        }
        let redid_len = rng.below(200);
        let random_edid = rng.buffer(redid_len);
        let report = match edid_choice {
            0 => run_modeset(&cfg, &sink),
            1 => run_modeset_with_edid(&cfg, &sink, &canonical),
            2 => run_modeset_with_edid(&cfg, &sink, &random_edid),
            _ => run_modeset_with_edid(&cfg, &sink, &corrupted),
        };
        if edid_choice == 0 {
            assert_eq!(report, run_modeset_with_edid(&cfg, &sink, &canonical));
        }
        // Deterministic replay.
        let replay = match edid_choice {
            0 => run_modeset(&cfg, &sink),
            1 => run_modeset_with_edid(&cfg, &sink, &canonical),
            2 => run_modeset_with_edid(&cfg, &sink, &random_edid),
            _ => run_modeset_with_edid(&cfg, &sink, &corrupted),
        };
        assert_eq!(report, replay, "first_modeset_model replay");
        // Trace invariants.
        assert!(report.trace.len <= MAX_TRACE_STEPS);
        assert_eq!(report.trace_digest, trace_digest(&report.trace));
        for (i, slot) in report.trace.steps.iter().enumerate() {
            if i < report.trace.len {
                assert!(
                    slot.is_some(),
                    "first_modeset_model step {i} must be filled"
                );
            } else {
                assert_eq!(*slot, None);
            }
        }
        let rollback_steps = report
            .trace
            .steps
            .iter()
            .flatten()
            .filter(|s| s.tag == StepTag::Rollback)
            .count();
        assert_eq!(
            rollback_steps, report.rollback_len,
            "first_modeset_model rollback accounting"
        );
        // encode_trace never exceeds the destination, deterministic.
        let out_len = rng.below(600);
        let mut out = vec![0xEEu8; out_len];
        let encoded = encode_trace(&report.trace, &mut out);
        assert!(encoded <= out_len);
        let mut out2 = vec![0x11u8; out_len];
        assert_eq!(encode_trace(&report.trace, &mut out2), encoded);
        assert_eq!(&out[..encoded], &out2[..encoded]);
        // Gate differential whenever the gate stage was reached.
        let reached_gate = report
            .trace
            .steps
            .iter()
            .flatten()
            .any(|s| s.stage == Stage::HwGate);
        if reached_gate {
            let gate = evaluate_gate(&GateInputs {
                opt_in_present: cfg.opt_in_present && cfg.fault != FaultPoint::HwGateDeny,
                boot_kicks: cfg.boot_kicks,
                prev_boot_abrupt: cfg.prev_boot_abrupt,
                ack_crash: cfg.ack_crash,
                requested_gate: GATE_SLOT,
            });
            assert_eq!(
                report.gate_decision, gate.decision,
                "first_modeset_model gate decision"
            );
            assert_eq!(report.gate_new_counter, gate.new_counter);
        }
        match report.outcome {
            Outcome::Complete => {
                assert!(
                    report.trained.is_some(),
                    "first_modeset_model complete trains"
                );
                assert!(
                    report.mode.is_some(),
                    "first_modeset_model complete picks a mode"
                );
                assert_eq!(cfg.fault, FaultPoint::None);
                assert_eq!(sink.aux_failure, AuxFailure::None);
            }
            Outcome::Aborted { .. } => {
                assert_eq!(report.rollback_len, rollback_steps);
            }
        }
    }
    // Happy path sanity: opted-in panel default completes.
    let happy = run_modeset(&ModesetConfig::panel_opted_in(), &ScriptedSink::success());
    assert_eq!(happy.outcome, Outcome::Complete);
}

// ---------------------------------------------------------------------
// fence_tracker differential vs independent serial-number reference
// (P-Ember-B4). Reference implements RFC1982-style serial arithmetic
// from first principles: `a` is strictly before `b` iff the wrapping
// distance a->b is in 1..2^31. The implementation under test must
// agree on every operation, including across the u32 wrap boundary.
// ---------------------------------------------------------------------

#[test]
fn fuzz_fence_tracker_differential_reference() {
    use nv_win_core::fence_tracker::{is_stale, NodeFences, NODES};

    fn serial_lt(a: u32, b: u32) -> bool {
        let d = b.wrapping_sub(a);
        d != 0 && d < 0x8000_0000
    }
    fn ref_is_stale(prev: u32, fence: u32) -> bool {
        // fence is not strictly after prev (equal or behind, within the
        // unambiguous half-range).
        prev.wrapping_sub(fence) < 0x8000_0000
    }
    #[derive(Clone)]
    struct RefFences {
        notified: [Option<u32>; NODES + 2],
        submitted: [Option<u32>; NODES + 2],
    }
    impl RefFences {
        fn note_submitted(&mut self, node: usize, fence: u32) {
            let slot = &mut self.submitted[node];
            *slot = Some(match *slot {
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
        fn raise_notified(&mut self, node: usize, fence: u32) {
            let slot = &mut self.notified[node];
            *slot = Some(match *slot {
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
        fn accept(&mut self, node: usize, fence: u32) -> bool {
            if let Some(prev) = self.notified[node] {
                if ref_is_stale(prev, fence) {
                    return false;
                }
            }
            if let Some(sub) = self.submitted[node] {
                if serial_lt(sub, fence) {
                    return false;
                }
            }
            self.notified[node] = Some(fence);
            true
        }
        fn last_notified(&self, node: usize) -> u32 {
            self.notified[node].unwrap_or(0)
        }
        fn last_submitted(&self, node: usize) -> u32 {
            self.submitted[node].unwrap_or(0)
        }
    }

    // Direct is_stale probes over the full u32 space, including the
    // wrap window where a plain `fence <= prev` compare disagrees
    // with serial arithmetic (e.g. prev=5, fence=0xffff_fff0).
    let mut rng = XorShift::new(0xE0_0101);
    for _ in 0..8192 {
        let prev = match rng.below(4) {
            0 => rng.u32v() % 64,
            1 => u32::MAX - (rng.below(64) as u32),
            2 => rng.u32v(),
            _ => rng.u32v() & 0xffff,
        };
        let fence = prev.wrapping_add(match rng.below(4) {
            0 => 0,
            1 => 1 + rng.below(8) as u32,
            2 => u32::MAX - (rng.below(8) as u32),
            _ => rng.u32v(),
        });
        assert_eq!(
            is_stale(prev, fence),
            ref_is_stale(prev, fence),
            "is_stale(prev={prev:#x}, fence={fence:#x})"
        );
    }

    // Operation sequences per node with fence streams that cross the
    // u32 wrap boundary. Fences per node stay within a small window
    // ahead of the last notified value, so serial comparisons are
    // unambiguous (the contract dxgkrnl's monotonic ids give us).
    for round in 0..64u32 {
        let mut rng = XorShift::new(0xE0_0200 + u64::from(round));
        let fences = NodeFences::new();
        let mut reference = RefFences {
            notified: [None; NODES + 2],
            submitted: [None; NODES + 2],
        };
        // Per-node logical sequence counters (u64, wraps into u32 ids).
        let mut seq: [u64; NODES] = [0; NODES];
        let base: [u64; NODES] = core::array::from_fn(|i| match (round + i as u32) % 4 {
            0 => 0xFFFF_FFF0,
            1 => 0xFFFF_FFFF,
            2 => 0,
            _ => 0x8000_0000,
        });
        for _step in 0..512 {
            let node = rng.below(NODES + 2);
            match rng.below(6) {
                0 => {
                    // submit a fresh fence (in-range nodes only)
                    if node < NODES {
                        seq[node] += 1 + (rng.next_u64() % 3);
                        let f = (base[node] + seq[node]) as u32;
                        fences.note_submitted(node, f);
                        reference.note_submitted(node, f);
                    }
                }
                1 => {
                    // complete the latest submitted fence for this node
                    if node < NODES && reference.submitted[node].is_some() {
                        let f = reference.submitted[node].expect("some");
                        assert_eq!(
                            fences.accept_completion(node, f),
                            reference.accept(node, f),
                            "accept latest node={node} fence={f:#x}"
                        );
                    }
                }
                2 => {
                    // complete a random recent fence (current seq window)
                    if node < NODES {
                        let back = rng.below(6) as u64;
                        let f = (base[node] + seq[node].saturating_sub(back)) as u32;
                        assert_eq!(
                            fences.accept_completion(node, f),
                            reference.accept(node, f),
                            "accept recent node={node} fence={f:#x} seq={}",
                            seq[node]
                        );
                    }
                }
                3 => {
                    // raise_notified with a recent fence
                    if node < NODES {
                        let f = (base[node] + seq[node]) as u32;
                        fences.raise_notified(node, f);
                        reference.raise_notified(node, f);
                    }
                }
                4 => {
                    // stale/ahead probes: far-behind and far-ahead fences
                    if node < NODES {
                        let f = (base[node] + seq[node]).wrapping_add(0x1000) as u32;
                        let f = if rng.boolean() {
                            f
                        } else {
                            f.wrapping_add(0xFFFF_F000)
                        };
                        let want = reference.accept(node, f);
                        assert_eq!(
                            fences.accept_completion(node, f),
                            want,
                            "accept probe node={node} fence={f:#x}"
                        );
                    }
                }
                _ => {
                    if node < NODES && rng.below(8) == 0 {
                        fences.reset();
                        reference = RefFences {
                            notified: [None; NODES + 2],
                            submitted: [None; NODES + 2],
                        };
                        seq = [0; NODES];
                    }
                }
            }
            if node < NODES {
                assert_eq!(
                    fences.last_notified(node),
                    reference.last_notified(node),
                    "last_notified node={node}"
                );
                assert_eq!(
                    fences.last_submitted(node),
                    reference.last_submitted(node),
                    "last_submitted node={node}"
                );
                assert_eq!(
                    fences.is_stale_completion(node, reference.last_notified(node)),
                    reference.notified[node].is_some(),
                    "equal-to-last-notified is stale once anything was notified node={node}"
                );
            } else {
                // Out-of-range nodes: reads are 0, completions untracked.
                assert_eq!(fences.last_notified(node), 0);
            }
        }
    }
}

// ---------------------------------------------------------------------
// vblank_notify_model sequencing differential (P-Ember-B4).
// Independent shadow state machine derived from docs/PRESENT_MODEL.md
// blink rules: no CRTC_VSYNC notify before a head is armed, software
// ticks never advance counters, at most one flip latches per hardware
// vblank (FIFO), completion carries the latched address, visible
// requires a programmed address.
// ---------------------------------------------------------------------

#[test]
fn fuzz_vblank_notify_differential_shadow() {
    use nv_win_core::gpu::display::present_model::{
        FlipRequest, InterruptKind, PresentError, PresentFormat, MAX_PENDING_FLIPS,
    };
    use nv_win_core::gpu::display::vblank_notify_model::{
        encode_notify_plan, ChainError, NotifyOp, VblankNotifyChain, MAX_VBLANK_HEADS,
    };

    struct Shadow {
        armed: Option<u8>,
        enabled: bool,
        kind: InterruptKind,
        queue: [Option<FlipRequest>; MAX_PENDING_FLIPS],
        queue_len: usize,
        programmed: u64,
        visible: bool,
        vblank: u32,
        tick: u64,
        notified_vblank: u32,
        target_id: u32,
        vtotal: u32,
        vactive: u32,
    }
    impl Shadow {
        fn scanline(&self) -> (u32, bool) {
            if self.vtotal == 0 {
                return (0, false);
            }
            let line = (self.tick % u64::from(self.vtotal)) as u32;
            (line, line >= self.vactive)
        }
    }

    let formats = [
        PresentFormat::A8R8G8B8,
        PresentFormat::X8R8G8B8,
        PresentFormat::R8G8B8A8,
        PresentFormat::A2R10G10B10,
        PresentFormat::Fp16,
    ];
    let kinds = [InterruptKind::CrtcVsync, InterruptKind::DisplayOnlyVsync];
    let mut rng = XorShift::new(0xE0_0404);
    for _round in 0..256 {
        let (htotal, vtotal, vactive) = match rng.below(4) {
            0 => (2200, 1125, 1080),
            1 => (0, 0, 0),
            2 => (640, 480, 480),
            _ => (1920, 1080, 2000),
        };
        let target_id = match rng.below(3) {
            0 => 0x100,
            _ => rng.u32v(),
        };
        let mut chain = VblankNotifyChain::new(target_id, htotal, vtotal, vactive);
        let mut shadow = Shadow {
            armed: None,
            enabled: false,
            kind: InterruptKind::CrtcVsync,
            queue: [None; MAX_PENDING_FLIPS],
            queue_len: 0,
            programmed: 0,
            visible: false,
            vblank: 0,
            tick: 0,
            notified_vblank: 0,
            target_id,
            vtotal,
            vactive,
        };
        for _step in 0..128 {
            match rng.below(8) {
                0 => {
                    let head = rng.below(6) as u8;
                    let got = chain.arm_head(head);
                    if head >= MAX_VBLANK_HEADS {
                        assert_eq!(got, Err(ChainError::BadHead));
                    } else {
                        assert_eq!(got, Ok(()));
                        // G5-4 contract: an armed head only notifies once the
                        // latched CORE state says it is running.
                        assert!(!chain.head_running(head));
                        assert_eq!(chain.set_head_running(head, true), Ok(()));
                        shadow.armed = Some(head);
                    }
                }
                1 => {
                    chain.disarm();
                    shadow.armed = None;
                }
                2 => {
                    let kind = *rng.pick(&kinds);
                    let enable = rng.boolean();
                    chain.control_interrupt(kind, enable);
                    shadow.kind = kind;
                    shadow.enabled = enable;
                }
                3 => {
                    let req = FlipRequest {
                        present_id: rng.next_u64(),
                        address: match rng.below(3) {
                            0 => 0,
                            1 => 0x1000 + (rng.below(64) as u64) * 0x1000,
                            _ => rng.next_u64(),
                        },
                        segment: rng.u32v(),
                        pitch_bytes: match rng.below(4) {
                            0 => 0,
                            1 => 2,
                            2 => 7680,
                            _ => rng.u32v(),
                        },
                        format: *rng.pick(&formats),
                    };
                    let want: Result<(), ChainError> = if req.address == 0 {
                        Err(ChainError::Present(PresentError::NullAddress))
                    } else if req.pitch_bytes == 0 || !req.pitch_bytes.is_multiple_of(4) {
                        Err(ChainError::Present(PresentError::BadPitch))
                    } else if shadow.queue_len >= MAX_PENDING_FLIPS {
                        Err(ChainError::Present(PresentError::QueueFull))
                    } else {
                        Ok(())
                    };
                    assert_eq!(
                        chain.queue_flip(req),
                        want,
                        "queue_flip addr={:#x} pitch={}",
                        req.address,
                        req.pitch_bytes
                    );
                    if want.is_ok() {
                        shadow.queue[shadow.queue_len] = Some(req);
                        shadow.queue_len += 1;
                    }
                }
                4 => {
                    let visible = rng.boolean();
                    let got = chain.set_visibility(visible);
                    if visible && shadow.programmed == 0 {
                        assert_eq!(got, Err(ChainError::Present(PresentError::NullAddress)));
                    } else {
                        assert_eq!(got, Ok(()));
                        shadow.visible = visible;
                    }
                }
                5 => {
                    let head = rng.below(6) as u8;
                    let got = chain.hardware_vblank(head);
                    if shadow.armed != Some(head) {
                        assert_eq!(
                            got,
                            Err(ChainError::NoVblankSource),
                            "vblank head={head} armed={:?}",
                            shadow.armed
                        );
                    } else {
                        shadow.vblank = shadow.vblank.wrapping_add(1);
                        shadow.tick = shadow.tick.saturating_add(1);
                        let mut want: Vec<NotifyOp> = Vec::new();
                        if shadow.queue_len > 0 {
                            let req = shadow.queue[0].expect("queued");
                            for i in 1..shadow.queue_len {
                                shadow.queue[i - 1] = shadow.queue[i];
                            }
                            shadow.queue_len -= 1;
                            shadow.queue[shadow.queue_len] = None;
                            shadow.programmed = req.address;
                            want.push(NotifyOp::CompleteFlip {
                                present_id: req.present_id,
                                address: req.address,
                            });
                        }
                        if shadow.enabled {
                            want.push(NotifyOp::NotifyInterrupt {
                                kind: shadow.kind,
                                target_id: shadow.target_id,
                                address: shadow.programmed,
                                // Shadow drives legacy entry points only:
                                // no timestamped retrace was accepted, so
                                // the stamp is the pre-anchor 0 (G6-11).
                                ts_ns: 0,
                            });
                            want.push(NotifyOp::NotifyDpc);
                            shadow.notified_vblank = shadow.vblank;
                        }
                        let plan = got.expect("armed vblank");
                        let got_ops: Vec<NotifyOp> = plan.ops.iter().flatten().copied().collect();
                        assert_eq!(got_ops, want, "vblank ops vblank={}", shadow.vblank);
                        // Plan encoding: deterministic, bounds-respecting,
                        // independent word-level oracle.
                        let out_len = rng.below(80);
                        let mut out = vec![0xEEu8; out_len];
                        let encoded = encode_notify_plan(&plan, &mut out);
                        let full = want.len() * 16;
                        let want_len = full.min(out_len & !3);
                        assert_eq!(encoded, want_len, "encode len out={out_len}");
                        let mut want_bytes: Vec<u8> = Vec::new();
                        for op in &want {
                            let (tag, a, b, c) = match *op {
                                NotifyOp::NotifyInterrupt {
                                    kind,
                                    target_id,
                                    address,
                                    ts_ns: _,
                                } => (1u32, kind.wdk_type(), target_id, address as u32),
                                NotifyOp::NotifyDpc => (2, 0, 0, 0),
                                NotifyOp::CompleteFlip {
                                    present_id,
                                    address,
                                } => (3, present_id as u32, address as u32, 0),
                            };
                            for w in [tag, a, b, c] {
                                want_bytes.extend_from_slice(&w.to_le_bytes());
                            }
                        }
                        assert_eq!(&out[..encoded], &want_bytes[..encoded]);
                    }
                }
                6 => {
                    // Software ticks are frozen: no counter movement, ever.
                    assert_eq!(chain.software_tick(), (shadow.vblank, shadow.tick));
                }
                _ => {
                    let addr = match rng.below(3) {
                        0 => shadow.programmed,
                        1 => shadow.programmed.wrapping_add(0x1000),
                        _ => rng.next_u64(),
                    };
                    let got = chain.report_hw_latch(addr);
                    if addr == shadow.programmed {
                        assert_eq!(got, Ok(()));
                    } else {
                        assert_eq!(got, Err(ChainError::AddressMismatch));
                    }
                }
            }
            assert_eq!(chain.vblank(), shadow.vblank);
            assert_eq!(chain.notified_vblank(), shadow.notified_vblank);
            assert_eq!(
                chain.scanline(),
                shadow.scanline(),
                "scanline tick={}",
                shadow.tick
            );
            assert_eq!(chain.software_tick(), (shadow.vblank, shadow.tick));
            if shadow.enabled && shadow.armed.is_some() {
                // The sequencing invariant from the ticket: a notify is
                // only ever *observed* after arm + enable; notified_vblank
                // can never run ahead of the hardware vblank counter.
                assert!(shadow.notified_vblank <= shadow.vblank || shadow.vblank == u32::MAX);
            }
        }
    }
}
