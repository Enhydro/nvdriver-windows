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
