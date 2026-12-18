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
