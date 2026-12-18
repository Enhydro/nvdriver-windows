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
