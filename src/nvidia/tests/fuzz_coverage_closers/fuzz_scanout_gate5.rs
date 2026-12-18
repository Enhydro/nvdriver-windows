// ---------------------------------------------------------------------------
// scanout_backing residency oracle (gate-5): pinned VRAM + GMMU for ISO.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_scanout_backing_residency_oracle() {
    use nv_win_core::gpu::display::present_model::{PresentFormat, ScanoutSession};
    use nv_win_core::gpu::display::scanout_backing::{
        back_scanout_surface, is_scanout_resident, release_scanout_surface, MapError,
        ScanoutBackingError, SCANOUT_OFFSET_ALIGN, SCANOUT_VA_ALIGN,
    };
    use nv_win_core::gpu::vidmm_model::{
        PagingPlan, SegmentConfig, SegmentKind, VidMmModel, MAX_SEGMENTS,
    };

    fn oracle_valid(pitch: u32, w: u16, h: u16, size: u64) -> bool {
        if w == 0 || h == 0 {
            return false;
        }
        if !pitch.is_multiple_of(64) {
            return false;
        }
        let units = pitch >> 6;
        if units == 0 || units > 0x1fff {
            return false;
        }
        if pitch < (w as u32) * 4 {
            return false;
        }
        if size == 0 || !size.is_multiple_of(4096) {
            return false;
        }
        match (pitch as u64).checked_mul(h as u64) {
            Some(frame) => size >= frame,
            None => false,
        }
    }

    let mut rng = XorShift::new(0x005C_A007);
    for _ in 0..128 {
        let mut vidmm = VidMmModel::empty();
        vidmm
            .init([
                SegmentConfig {
                    kind: SegmentKind::Vram,
                    base_pa: 0x0010_0000,
                    size_bytes: 64 * 4096,
                    page_size_bytes: 4096,
                },
                SegmentConfig {
                    kind: SegmentKind::CpuVisibleAperture,
                    base_pa: 0x1000_0000,
                    size_bytes: 16 * 4096,
                    page_size_bytes: 4096,
                },
                SegmentConfig {
                    kind: SegmentKind::SystemMemory,
                    base_pa: 0x2000_0000,
                    size_bytes: 64 * 4096,
                    page_size_bytes: 4096,
                },
            ])
            .unwrap();
        let _ = MAX_SEGMENTS;
        let mut sess = ScanoutSession::new(0, 2200, 1125, 1080);
        let mut plan = PagingPlan::empty();
        // Random layout incl. invalid edges.
        let pitch = [0u32, 64, 100, 7680, 7681, 16320, 0x1fff * 64, 0x2000 * 64][rng.below(8)];
        let w = [0u16, 64, 1920, 4096][rng.below(4)];
        let h = [0u16, 1, 1080, 4096][rng.below(4)];
        let size = [0u64, 4096, 8192, 8294400, 100, 0x100_0000][rng.below(6)];
        let gpu_va = match rng.below(4) {
            0 => 0,
            1 => 0x0001_0000_0000 + (rng.next_u64() % 16) * 4096,
            2 => 0x0001_0000_0000 + rng.below(4096) as u64,
            _ => 0x0001_0000_0000,
        };
        let iso_base = if rng.boolean() { 0 } else { 512 };
        let alloc_id = 0x5100_0000 + (rng.next_u64() & 0xff);
        let mut mapped = Vec::new();
        let mut mapper = |va: u64, pa: u64, sz: u64| -> Result<(), MapError> {
            if rng.below(16) == 0 {
                return Err(MapError::Overlap);
            }
            mapped.push((va, pa, sz));
            Ok(())
        };
        let got = back_scanout_surface(
            &mut vidmm,
            &mut sess,
            0,
            alloc_id,
            gpu_va,
            iso_base,
            pitch,
            w,
            h,
            size,
            PresentFormat::B8G8R8A8,
            &mut plan,
            &mut mapper,
        );
        let layout_ok = oracle_valid(pitch, w, h, size);
        let va_ok = gpu_va != 0 && gpu_va % SCANOUT_VA_ALIGN == 0;
        let off_ok = match gpu_va.checked_sub(iso_base) {
            Some(off) => off % SCANOUT_OFFSET_ALIGN == 0 && off >> 40 == 0,
            None => false,
        };
        if !(layout_ok && va_ok && off_ok) {
            assert!(got.is_err(), "invalid layout must fail closed");
            assert!(vidmm.allocation(alloc_id).is_none());
            assert!(!sess.is_resident(0));
            continue;
        }
        match got {
            Err(ScanoutBackingError::Map(_)) => {
                // Injected mapper fault: no leak, session stays non-resident.
                assert!(vidmm.allocation(alloc_id).is_none());
                assert!(!sess.is_resident(0));
            }
            Err(ScanoutBackingError::VidMm(_)) if size > 64 * 4096 => {
                // Valid ISO layout but larger than the test VRAM segment:
                // fail-closed with no leak. (Capacity planning is the KMD's
                // job; the model only proves the failure is clean.)
                assert!(vidmm.allocation(alloc_id).is_none());
                assert!(!sess.is_resident(0));
            }
            Ok(backing) => {
                assert_eq!((backing.gpu_va, backing.size_bytes), (gpu_va, size));
                assert!(!mapped.is_empty());
                assert!(is_scanout_resident(&vidmm, &sess, 0, alloc_id));
                // Eviction pressure never picks the pinned scanout.
                for _ in 0..8 {
                    assert_ne!(
                        vidmm.pick_eviction_victim(SegmentKind::Vram),
                        Some(alloc_id)
                    );
                }
                // Release tears down in order.
                let mut unmapped = Vec::new();
                let mut unmapper = |va: u64, sz: u64| -> Result<(), MapError> {
                    unmapped.push((va, sz));
                    Ok(())
                };
                release_scanout_surface(&mut vidmm, &mut sess, 0, &backing, &mut unmapper).unwrap();
                assert_eq!(unmapped, [(gpu_va, size)]);
                assert!(vidmm.allocation(alloc_id).is_none());
                assert!(!sess.is_resident(0));
            }
            Err(other) => panic!("unexpected error on valid layout: {other:?}"),
        }
    }
}

// ---------------------------------------------------------------------------
// scanout_iso_join binding oracle: ScanoutAlloc + IsoCtxDma + backing agree.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_scanout_iso_join_random_bindings() {
    use nv_win_core::gpu::display::evo_channel_model::{IsoCtxDma, DMA_TARGET_VRAM};
    use nv_win_core::gpu::display::present_model::{PresentFormat, ScanoutSession};
    use nv_win_core::gpu::display::scanout_backing::{
        back_scanout_surface, release_scanout_surface,
    };
    use nv_win_core::gpu::display::scanout_iso_join::{bind_iso_scanout, IsoJoinError};
    use nv_win_core::gpu::vidmm_model::{
        PagingPlan, SegmentConfig, SegmentKind, VidMmModel, MAX_SEGMENTS,
    };
    use nv_win_core::gpu::vram_vaspace_model::{
        AllocationHandle, PhysicalSegmentKind, ScanoutAlloc, ScanoutArch, ScanoutGeometry,
        ScanoutLayout,
    };

    let mut rng = XorShift::new(0x150_B1D);
    for _ in 0..64 {
        let mut vidmm = VidMmModel::empty();
        vidmm
            .init([
                SegmentConfig {
                    kind: SegmentKind::Vram,
                    base_pa: 0,
                    size_bytes: 64 * 4096,
                    page_size_bytes: 4096,
                },
                SegmentConfig {
                    kind: SegmentKind::CpuVisibleAperture,
                    base_pa: 0x1000_0000,
                    size_bytes: 16 * 4096,
                    page_size_bytes: 4096,
                },
                SegmentConfig {
                    kind: SegmentKind::SystemMemory,
                    base_pa: 0x2000_0000,
                    size_bytes: 64 * 4096,
                    page_size_bytes: 4096,
                },
            ])
            .unwrap();
        let _ = MAX_SEGMENTS;
        let mut sess = ScanoutSession::new(0, 1050, 500, 480);
        let mut plan = PagingPlan::empty();
        // Small valid-or-not layouts.
        let pitch = [0u32, 64, 100, 2560, 2623][rng.below(5)];
        let w = [0u16, 64, 320, 640][rng.below(4)];
        let h = [0u16, 1, 240, 480][rng.below(4)];
        let pages = 1 + rng.below(8) as u64;
        let size = pages * 4096;
        let gpu_va = if rng.below(4) == 0 {
            0
        } else {
            0xB000_0000 + pages * 4096
        };
        let alloc_id = 0x1500 + (rng.next_u64() & 0xff);
        let mut mapper = |_: u64, _: u64, _: u64| Ok(());
        let backing = back_scanout_surface(
            &mut vidmm,
            &mut sess,
            0,
            alloc_id,
            gpu_va,
            0,
            pitch,
            w,
            h,
            size,
            PresentFormat::B8G8R8A8,
            &mut plan,
            &mut mapper,
        );
        let Ok(backing) = backing else {
            assert!(vidmm.allocation(alloc_id).is_none());
            continue;
        };
        let handle = AllocationHandle {
            id: alloc_id as u32,
            kind: PhysicalSegmentKind::VramVisible,
            base: backing.pa,
            size: backing.size_bytes,
            pinned: true,
            evictable: false,
        };
        let geometry = ScanoutGeometry {
            width: w as u32,
            height: h as u32,
            bytes_per_pixel: 4,
            pitch_bytes: pitch,
            layout: ScanoutLayout::Pitch,
        };
        // Zero dimensions never reach bind: the backing layout check
        // rejects them first (same rule, enforced at both layers).
        let mut alloc = ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, geometry).expect("bind");
        alloc.set_resident(true);
        // Random ISO descriptor: whole-VRAM, truncated, wrong target/access.
        let iso = match rng.below(5) {
            0 => IsoCtxDma::whole_vram(7, 64 * 4096).unwrap(),
            1 => IsoCtxDma {
                handle: 7,
                target: DMA_TARGET_VRAM,
                access: 3,
                start: 0,
                limit: 4095,
            },
            2 => IsoCtxDma {
                handle: 7,
                target: 0,
                access: 3,
                start: 0,
                limit: 64 * 4096 - 1,
            },
            3 => IsoCtxDma {
                handle: 7,
                target: DMA_TARGET_VRAM,
                access: 1,
                start: 0,
                limit: 64 * 4096 - 1,
            },
            _ => IsoCtxDma {
                handle: 7,
                target: DMA_TARGET_VRAM,
                access: 3,
                start: 0,
                limit: 64 * 4096 - 1,
            },
        };
        // Random session residency: gate must follow it exactly.
        if rng.boolean() {
            sess.note_resident(0, false).unwrap();
        }
        let got = bind_iso_scanout(&alloc, &iso, &backing, &sess, 0);
        let end = backing.pa + backing.size_bytes;
        let range_ok = end <= iso.limit + 1;
        let target_ok = iso.target == DMA_TARGET_VRAM;
        let access_ok = iso.access == 3;
        let resident_ok = sess.is_resident(0);
        if range_ok && target_ok && access_ok && resident_ok {
            let b = got.expect("consistent join must bind");
            assert_eq!(b.iso_handle, 7);
            assert_eq!(b.gpu_va, gpu_va);
            assert_eq!(b.offset_units, (backing.pa >> 8) as u32);
            assert_eq!(b.pitch_units, pitch >> 6);
        } else {
            assert!(got.is_err(), "inconsistent join must fail closed");
            let err = got.err().unwrap();
            if !range_ok {
                assert_eq!(err, IsoJoinError::OutOfRange);
            } else if !target_ok {
                assert_eq!(err, IsoJoinError::BadTarget);
            } else if !access_ok {
                assert_eq!(err, IsoJoinError::BadAccess);
            } else {
                assert_eq!(err, IsoJoinError::SessionNotResident);
            }
        }
        // Teardown always cleans up.
        let mut unmapper = |_: u64, _: u64| Ok(());
        release_scanout_surface(&mut vidmm, &mut sess, 0, &backing, &mut unmapper).unwrap();
        assert!(vidmm.allocation(alloc_id).is_none());
    }
}

#[test]
fn fuzz_intr_table_probe_status_and_replies() {
    use nv_win_abi::rm_intr_table::{
        encode_probe_request, KernelTableEntry as AbiEntry, KernelTableParams, MAX_TABLE_ENTRIES,
        PARAMS_SIZE,
    };
    use nv_win_abi::Wire;
    use nv_win_core::gpu::intr_table_probe::{
        classify_status, resolve_probe, ProbeOutcome, StatusClass, NV_ERR_INSUFFICIENT_PERMISSIONS,
        NV_ERR_INVALID_ARGUMENT, NV_ERR_NOT_SUPPORTED, NV_OK,
    };
    use nv_win_core::gpu::irq_demux_model::{MC_ENGINE_IDX_DISP, NV_INTR_VECTOR_INVALID};

    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut log = Vec::new();
        let mut i = 0;
        while i < 256 {
            // Random status: OK, known refusals, unexpected, hostile.
            let status = match rng.below(8) {
                0 | 1 => NV_OK,
                2 => NV_ERR_NOT_SUPPORTED,
                3 => NV_ERR_INSUFFICIENT_PERMISSIONS,
                4 => NV_ERR_INVALID_ARGUMENT,
                5 => rng.u32v(),
                6 => 0x1,
                _ => u32::MAX,
            };
            // Random reply: hostile lengths, or a structured table.
            let shape = rng.below(6);
            let hostile_len = rng.below(PARAMS_SIZE + 64);
            let buf: Vec<u8> = match shape {
                0 => rng.buffer(hostile_len),
                1 => rng.buffer(PARAMS_SIZE),
                2 => encode_probe_request().to_vec(),
                _ => {
                    let len = rng.below(9);
                    let mut all = [AbiEntry {
                        engine_idx: 0,
                        pmc_mask: 0,
                        vector_stall: 0,
                        vector_nonstall: 0,
                    }; MAX_TABLE_ENTRIES];
                    let mut k = 0;
                    while k < len {
                        let engine = [0u16, 2, 2, 9, 181, 169, 200][rng.below(7)];
                        let vector = match rng.below(4) {
                            0 => NV_INTR_VECTOR_INVALID,
                            1 => rng.u32v() % 512,
                            2 => rng.u32v(),
                            _ => 0,
                        };
                        if let Some(dst) = all.get_mut(k) {
                            *dst = AbiEntry {
                                engine_idx: engine,
                                pmc_mask: rng.u32v(),
                                vector_stall: vector,
                                vector_nonstall: rng.u32v(),
                            };
                        }
                        k += 1;
                    }
                    let params = KernelTableParams {
                        table_len: len as u32,
                        entries: all,
                        subtree_masks: [rng.next_u64(); 8],
                        disabled_gin_message: rng.u32v(),
                    };
                    let mut out = encode_probe_request();
                    params.encode(&mut out).unwrap();
                    // Sometimes corrupt the count or truncate.
                    if rng.below(4) == 0 {
                        out[0..4].copy_from_slice(&rng.u32v().to_le_bytes());
                    }
                    if rng.below(4) == 0 {
                        out.to_vec()[..rng.below(PARAMS_SIZE + 1)].to_vec()
                    } else {
                        out.to_vec()
                    }
                }
            };
            let outcome = resolve_probe(status, &buf);
            // Oracle 1: status class decides the family; nonzero
            // statuses never resolve and never decode.
            match classify_status(status) {
                StatusClass::Ok => {}
                StatusClass::KnownRefusal => {
                    assert_eq!(outcome, ProbeOutcome::Refused { status });
                }
                StatusClass::Unexpected => {
                    assert_eq!(outcome, ProbeOutcome::UnexpectedStatus { status });
                }
            }
            // Oracle 2: resolved leaf math identity + grant bounds.
            if let ProbeOutcome::Resolved {
                vector,
                leaf_reg,
                leaf_bit,
                table_len,
            } = outcome
            {
                assert_eq!(status, NV_OK);
                assert_eq!(leaf_reg, vector / 32);
                assert_eq!(leaf_bit, vector % 32);
                assert!(leaf_reg < 16);
                assert!(table_len <= MAX_TABLE_ENTRIES);
                // The grant must exist in the decoded reply.
                let params = KernelTableParams::decode(&buf).unwrap();
                let mut found = false;
                let mut k = 0;
                while k < params.valid_entries().len() {
                    if let Some(e) = params.valid_entries().get(k) {
                        if e.engine_idx == MC_ENGINE_IDX_DISP && e.vector_stall == vector {
                            found = true;
                        }
                    }
                    k += 1;
                }
                assert!(found, "resolved vector must be granted");
                log.extend_from_slice(&vector.to_le_bytes());
            }
            // Oracle 3: every outcome is total (no panic possible by
            // construction); log discriminants for replay equality.
            let disc = match outcome {
                ProbeOutcome::Resolved { .. } => 1u8,
                ProbeOutcome::NoDisplayGrant { .. } => 2u8,
                ProbeOutcome::Refused { .. } => 3u8,
                ProbeOutcome::UnexpectedStatus { .. } => 4u8,
                ProbeOutcome::BadReply => 5u8,
            };
            log.push(disc);
            i += 1;
        }
        log
    };
    let first = run_once(0x1ABE_0001);
    let second = run_once(0x1ABE_0001);
    assert_eq!(first, second, "probe fuzz replay must be deterministic");
}

#[test]
fn fuzz_vblank_proven_ts_monotonic_and_anchored() {
    // G6-11: timestamped proven path under hostile ts/address/notifier
    // mixes. Oracles: any Err freezes (vblank, fence, anchor); an
    // accepted event stamps its NotifyInterrupt with the input ts and
    // moves the anchor; a storm-shed empty plan moves nothing;
    // scanline_at unwrapped position is monotonic in now_ts.
    use nv_win_core::gpu::display::evo_notifier::NotifierClass;
    use nv_win_core::gpu::display::present_model::{FlipRequest, InterruptKind, PresentFormat};
    use nv_win_core::gpu::display::vblank_notify_model::{ChainError, NotifyOp, VblankNotifyChain};

    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut log: Vec<u8> = Vec::new();
        let mut c = VblankNotifyChain::new(0x100, 2200, 1125, 1080);
        c.arm_head(0).unwrap();
        c.set_head_running(0, true).unwrap();
        c.control_interrupt(InterruptKind::CrtcVsync, true);
        let finished = [0x8000_0000u32, 0, 9, 2];
        let beguned = [0x4000_0000u32, 0, 9, 2];
        let mut programmed: u64 = 0;
        let mut queue: Vec<(u64, u64)> = Vec::new(); // (present_id, address)
        let mut next_id: u64 = 1;
        let mut anchor: Option<u64> = None;
        let mut fence: u64 = 0;
        let mut now: u64 = 1_000_000;
        let period: u64 = 16_666_667;
        let mut i = 0;
        while i < 512 {
            // Occasionally queue a flip (FIFO head determines expected).
            if rng.below(3) == 0 && queue.len() < 3 {
                let addr = [0x6000u64, 0x7000, 0x8000][rng.below(3)];
                let req = FlipRequest {
                    present_id: next_id,
                    address: addr,
                    segment: 1,
                    pitch_bytes: 7680,
                    format: PresentFormat::X8R8G8B8,
                };
                if c.queue_flip(req).is_ok() {
                    queue.push((next_id, addr));
                    next_id += 1;
                }
            }
            let expected = match queue.first() {
                Some(&(_, a)) => a,
                None => programmed,
            };
            let addr = match rng.below(4) {
                0 => expected,
                1 => expected ^ 0x1000,
                _ => expected,
            };
            let words = if rng.below(4) == 0 { beguned } else { finished };
            // Ts usually advances; sometimes hostile-backwards/equal.
            let ts = match rng.below(6) {
                0 => anchor.map_or(now, |a| a.wrapping_sub(1)),
                1 => anchor.unwrap_or(now),
                _ => {
                    now = now.saturating_add(1 + (rng.next_u64() % 20_000_000));
                    now
                }
            };
            let (v_before, fence_before, anchor_before) =
                (c.vblank(), c.last_retired_present_id(), c.last_hw_ts_ns());
            assert_eq!(anchor_before, anchor);
            assert_eq!(c.last_retired_present_id(), fence);
            match c.hardware_vblank_proven_ts(0, addr, NotifierClass::C67eWindow, &words, ts) {
                Err(e) => {
                    // Frozen: nothing moved, flip queue intact.
                    assert_eq!(c.vblank(), v_before);
                    assert_eq!(c.last_retired_present_id(), fence_before);
                    assert_eq!(c.last_hw_ts_ns(), anchor_before);
                    let _ = e;
                    log.push(0xE0);
                }
                Ok(plan) => {
                    if plan.len == 0 {
                        // Storm shed: anchor and vblank frozen.
                        assert_eq!(c.last_hw_ts_ns(), anchor_before);
                        assert_eq!(c.vblank(), v_before);
                        log.push(0x50);
                    } else {
                        // Accepted: anchor == ts, stamps match.
                        assert_eq!(c.last_hw_ts_ns(), Some(ts));
                        anchor = Some(ts);
                        let mut saw_notify = false;
                        let mut k = 0;
                        while k < plan.len {
                            match plan.ops.get(k) {
                                Some(Some(NotifyOp::NotifyInterrupt {
                                    ts_ns: ots,
                                    address,
                                    ..
                                })) => {
                                    assert_eq!(*ots, ts, "notify must carry input ts");
                                    // Notify address is the post-latch
                                    // programmed address == expected at
                                    // event start (head addr or previous).
                                    assert_eq!(*address, expected);
                                    saw_notify = true;
                                }
                                Some(Some(NotifyOp::CompleteFlip { present_id, .. })) => {
                                    let (id, a) = queue.remove(0);
                                    assert_eq!(*present_id, id);
                                    programmed = a;
                                    fence = id;
                                }
                                _ => {}
                            }
                            k += 1;
                        }
                        assert!(saw_notify, "enabled accepted event must notify");
                        assert_eq!(c.last_retired_present_id(), fence);
                        log.push(0xA0);
                    }
                }
            }
            // Scanline anchoring oracle (when anchored).
            if let Some(a) = anchor {
                let probe_now = a.saturating_add(rng.next_u64() % 40_000_000);
                let got = c.scanline_at(probe_now, period);
                let into = (probe_now - a) as u128 * 1125u128 / period as u128;
                let want_line = ((1080u128 + into) % 1125u128) as u32;
                assert_eq!(got, Some((want_line, want_line >= 1080)));
                assert_eq!(c.scanline_at(a.wrapping_sub(1), period), None);
            }
            i += 1;
        }
        log
    };
    let first = run_once(0x9B1A_0001);
    let second = run_once(0x9B1A_0001);
    assert_eq!(first, second, "proven-ts fuzz replay must be deterministic");
    let _ = ChainError::NonMonotonicTimestamp;
}
