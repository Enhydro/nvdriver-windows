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
