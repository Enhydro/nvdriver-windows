// ---------------------------------------------------------------------
// rc_watchdog + rtd3_pm + sync_timeline + video_falcon + gsp_live
// ---------------------------------------------------------------------

#[test]
fn fuzz_rc_watchdog_oracle() {
    use nv_win_core::gpu::rc_watchdog::{RcWatchdog, WatchdogVerdict};
    {
        let run = |rng: &mut XorShift| {
            let mut wd = RcWatchdog::new();
            wd.enabled = rng.boolean();
            wd.timeout_ms = match rng.below(4) {
                0 => 0,
                1 => 1,
                2 => u32::MAX,
                _ => 1000 + rng.u32v() % 10000,
            };
            let mut now = rng.next_u64() % 1_000_000;
            let mut log: Vec<(WatchdogVerdict, u32, u32, u32)> = Vec::new();
            for _ in 0..128 {
                now = now.saturating_add(rng.below(12_000) as u64);
                if rng.below(16) == 0 {
                    now = rng.next_u64(); // time going backwards must saturate, not panic
                }
                let chid = rng.u32v() % 4;
                let seq = rng.u32v() % 4;
                let pending = rng.boolean();
                let verdict = wd.poll_channel(now, chid, seq, pending);
                log.push((
                    verdict,
                    wd.rc_triggers,
                    wd.minion_timeout_count,
                    wd.tdr_reset_count,
                ));
                match rng.below(16) {
                    0 => {
                        wd.begin_tdr_reset();
                        assert!(wd.tdr_in_progress && !wd.armed);
                    }
                    1 => {
                        wd.complete_tdr_restart();
                        assert!(!wd.tdr_in_progress);
                    }
                    2 => assert_eq!(wd.report_minion_timeout(), WatchdogVerdict::MinionTimeout),
                    _ => {}
                }
            }
            (log, wd)
        };
        // Deterministic replay and counter monotonicity per run.
        let a = run(&mut XorShift::new(0xFEED_0001));
        let b = run(&mut XorShift::new(0xFEED_0001));
        assert_eq!(a.0, b.0, "rc_watchdog replay");
        assert_eq!(a.1, b.1);
        for seed in [1u64, 2, 3] {
            let (log, _) = run(&mut XorShift::new(0xE0_0013 + seed));
            assert_eq!(log.len(), 128);
            for pair in log.windows(2) {
                assert!(pair[1].1 >= pair[0].1, "rc_triggers monotonic");
                assert!(pair[1].2 >= pair[0].2, "minion_timeout_count monotonic");
                assert!(pair[1].3 >= pair[0].3, "tdr_reset_count monotonic");
            }
        }
    }
    // Oracle segment: arm a watchdog, then poll stalled polls.
    let mut wd = RcWatchdog::new();
    assert_eq!(wd.poll_channel(1000, 7, 1, true), WatchdogVerdict::Healthy);
    for now in [2000u64, 4999, 5000, 8999, 9000] {
        // heartbeat at 1000, timeout 8000: warn at >=4000 stalled,
        // trigger at >=8000 (only the 9000 poll reaches it).
        let stalled = (now - 1000) as u32;
        let want = if stalled >= 8000 {
            WatchdogVerdict::TriggerXid8Rc {
                chid: 7,
                stalled_ms: stalled,
            }
        } else if stalled >= 4000 {
            WatchdogVerdict::WarnStall {
                stalled_ms: stalled,
            }
        } else {
            WatchdogVerdict::Healthy
        };
        assert_eq!(wd.poll_channel(now, 7, 1, true), want, "now={now}");
    }
    assert_eq!(wd.rc_triggers, 1);
    // Saturation: counters at u32::MAX never wrap/panic.
    let mut wd = RcWatchdog::new();
    wd.minion_timeout_count = u32::MAX;
    wd.tdr_reset_count = u32::MAX;
    wd.rc_triggers = u32::MAX;
    assert_eq!(wd.report_minion_timeout(), WatchdogVerdict::MinionTimeout);
    assert_eq!(wd.minion_timeout_count, u32::MAX);
    wd.begin_tdr_reset();
    assert_eq!(wd.tdr_reset_count, u32::MAX);
    assert_eq!(wd.poll_channel(0, 1, 1, true), WatchdogVerdict::Healthy);
    assert_eq!(
        wd.poll_channel(9000, 1, 1, true),
        WatchdogVerdict::TriggerXid8Rc {
            chid: 1,
            stalled_ms: 9000
        }
    );
    assert_eq!(wd.rc_triggers, u32::MAX);
}

#[test]
fn fuzz_rtd3_pm_oracle() {
    use nv_win_core::gpu::rtd3_pm::{GpuPowerState, Rtd3PmController, VramPreservationMode};
    let mut rng = XorShift::new(0xE0_0014);
    for _ in 0..1024 {
        let mut ctl = Rtd3PmController::new();
        ctl.force_d3hot = rng.boolean();
        ctl.vram_threshold_bytes = match rng.below(3) {
            0 => 0,
            1 => u64::MAX,
            _ => rng.next_u64() % (512 << 20),
        };
        let used = match rng.below(4) {
            0 => 0,
            1 => u64::MAX,
            _ => rng.next_u64(),
        };
        let clients = rng.u32v();
        let result = ctl.evaluate_rtd3_entry(used, clients);
        if clients > 0 {
            // Fresh controller is D0Active, so only clients can reject.
            assert_eq!(result, Err(NvStatus::STATE_IN_USE));
            assert_eq!(ctl.state, GpuPowerState::D0Active);
            assert_eq!(ctl.suspend_count, 0);
        } else {
            let want_mode = if used > ctl.vram_threshold_bytes {
                VramPreservationMode::SelfRefresh
            } else {
                VramPreservationMode::EvacuateToSysmem
            };
            let want_state = match want_mode {
                VramPreservationMode::SelfRefresh => GpuPowerState::D3Hot,
                _ if ctl.force_d3hot => GpuPowerState::D3Hot,
                _ => GpuPowerState::D3Cold,
            };
            assert_eq!(result, Ok(want_state));
            assert_eq!(ctl.preservation_mode, want_mode);
            assert_eq!(ctl.suspend_count, 1);
            // Second entry attempt from non-D0 is rejected untouched.
            let snapshot = ctl;
            assert_eq!(ctl.evaluate_rtd3_entry(0, 0), Err(NvStatus::STATE_IN_USE));
            assert_eq!(ctl, snapshot);
        }

        // Saved extents: zero size/token rejected; 32 slots then full.
        let mut ctl2 = Rtd3PmController::new();
        let mut stored = 0usize;
        for _ in 0..40 {
            let size = match rng.below(3) {
                0 => 0,
                _ => rng.next_u64(),
            };
            let token = match rng.below(3) {
                0 => 0,
                _ => rng.next_u64(),
            };
            let status = ctl2.record_saved_extent(rng.next_u64(), token, size);
            if size == 0 || token == 0 {
                assert_eq!(status, NvStatus::INVALID_ARGUMENT);
            } else if stored < 32 {
                assert_eq!(status, NvStatus::OK);
                stored += 1;
            } else {
                assert_eq!(status, NvStatus::INSUFFICIENT_RESOURCES);
            }
            assert_eq!(
                ctl2.saved_extents.iter().filter(|s| s.is_some()).count(),
                stored
            );
        }
        assert_eq!(ctl2.resume_to_d0(), stored, "rtd3_pm resume drains extents");
        assert_eq!(ctl2.state, GpuPowerState::D0Active);
        assert!(ctl2.saved_extents.iter().all(|s| s.is_none()));
        assert_eq!(ctl2.preservation_mode, VramPreservationMode::None);
        assert_eq!(ctl2.resume_to_d0(), 0);

        // S3 enter + double-enter rejection.
        let mut ctl3 = Rtd3PmController::new();
        if rng.boolean() {
            assert_eq!(ctl3.enter_s3(), NvStatus::OK);
            assert_eq!(ctl3.state, GpuPowerState::S3Suspended);
            assert_eq!(
                ctl3.preservation_mode,
                VramPreservationMode::EvacuateToSysmem
            );
            assert_eq!(ctl3.enter_s3(), NvStatus::STATE_IN_USE);
        }
    }
}

#[test]
fn fuzz_sync_timeline_oracle() {
    use nv_win_core::gpu::sync_timeline::SyncTimeline;
    let mut rng = XorShift::new(0xE0_0015);
    for _ in 0..512 {
        let mut tl = SyncTimeline::new();
        // Shadow slots mirror the model's 16-slot first-free allocation.
        let mut shadow: [Option<(u64, u64)>; 16] = [None; 16];
        let mut current = 0u64;
        let mut max_submitted = 0u64;
        for step in 0..64 {
            match rng.below(3) {
                0 => {
                    let target = match rng.below(4) {
                        0 => 0,
                        1 => u64::MAX,
                        _ => rng.next_u64() % 100,
                    };
                    let token = match rng.below(4) {
                        0 => 0,
                        _ => rng.next_u64(),
                    };
                    let result = tl.register_waiter(target, token);
                    if token == 0 {
                        assert_eq!(
                            result,
                            Err(NvStatus::INVALID_ARGUMENT),
                            "sync_timeline step={step}"
                        );
                    } else if current >= target {
                        assert_eq!(result, Ok(true));
                    } else {
                        // Model updates max_submitted before the slot search.
                        max_submitted = max_submitted.max(target);
                        if shadow.iter().all(|s| s.is_some()) {
                            assert_eq!(result, Err(NvStatus::INSUFFICIENT_RESOURCES));
                        } else {
                            assert_eq!(result, Ok(false));
                            if let Some(slot) = shadow.iter_mut().find(|s| s.is_none()) {
                                *slot = Some((target, token));
                            }
                        }
                    }
                }
                _ => {
                    let new_value = match rng.below(4) {
                        0 => u64::MAX,
                        1 => 0,
                        _ => rng.next_u64() % 120,
                    };
                    if new_value > current {
                        current = new_value;
                    }
                    let out_len = rng.below(20);
                    let mut histogram = vec![0xEEu64; out_len];
                    let count = tl.advance(new_value, &mut histogram);
                    assert!(count <= out_len);
                    // Oracle: signal in slot order while capacity remains.
                    let mut want: Vec<u64> = Vec::new();
                    for slot in shadow.iter_mut() {
                        if let Some((target, token)) = *slot {
                            if target <= current && want.len() < out_len {
                                want.push(token);
                                *slot = None;
                            }
                        }
                    }
                    assert_eq!(count, want.len(), "sync_timeline advance step={step}");
                    assert_eq!(&histogram[..count], &want[..]);
                }
            }
            assert_eq!(tl.current_value, current);
            assert_eq!(tl.max_submitted_value, max_submitted);
            let live: Vec<(u64, u64)> = tl
                .waiters
                .iter()
                .filter_map(|w| w.map(|w| (w.target_value, w.fence_token)))
                .collect();
            let shadow_live: Vec<(u64, u64)> = shadow.iter().flatten().copied().collect();
            assert_eq!(live, shadow_live, "sync_timeline waiters step={step}");
        }
    }
}

#[test]
fn fuzz_video_falcon_oracle() {
    use nv_win_core::gpu::video_falcon::{
        is_ls_authenticated, start_ls_falcon, NvencSessionTracker, VideoEngine, FALCON_CPUCTL,
        FALCON_CPUCTL_HALTED, FALCON_DMACTL, FALCON_MAILBOX0, FALCON_SCTL, FALCON_SCTL_LSMODE,
        NVENC_MAX_CONCURRENT_SESSIONS,
    };
    fn want_base(engine: VideoEngine, arch: u32) -> u32 {
        match (arch, engine) {
            (0x110..=0x14f, VideoEngine::Nvdec0) => 0x0008_4000,
            (0x110..=0x14f, VideoEngine::Nvenc0) => 0x001c_8000,
            (0x110..=0x14f, VideoEngine::Nvenc1) => 0x001c_c000,
            (0x110..=0x14f, VideoEngine::Nvenc2) => 0x001d_0000,
            (0x110..=0x14f, VideoEngine::Sec2) => 0x0008_7000,
            (_, VideoEngine::Nvdec0) => 0x0084_8000,
            (_, VideoEngine::Nvenc0) => 0x001c_8000,
            (_, VideoEngine::Nvenc1) => 0x001c_c000,
            (_, VideoEngine::Nvenc2) => 0x001d_0000,
            (_, VideoEngine::Sec2) => 0x0084_0000,
        }
    }
    fn want_class(engine: VideoEngine, arch: u32) -> u32 {
        match (arch, engine) {
            (_, VideoEngine::Sec2) => 0xb6b9,
            (0x110..=0x12f, VideoEngine::Nvdec0) => 0xb0b0,
            (0x110..=0x12f, _) => 0xb0b7,
            (0x130, VideoEngine::Nvdec0) => 0xc1b0,
            (0x130, _) => 0xc1b7,
            (0x131..=0x13f, VideoEngine::Nvdec0) => 0xc2b0,
            (0x131..=0x13f, _) => 0xc2b7,
            (0x140..=0x14f, VideoEngine::Nvdec0) => 0xc3b0,
            (0x140..=0x14f, _) => 0xc3b7,
            (_, VideoEngine::Nvdec0) => 0xc6b0,
            (_, _) => 0xc7b7,
        }
    }
    let mut rng = XorShift::new(0xE0_0016);
    let archs: [u32; 12] = [
        0,
        0x10f,
        0x110,
        0x12f,
        0x130,
        0x131,
        0x13f,
        0x140,
        0x14f,
        0x150,
        0x1b0,
        u32::MAX,
    ];
    for engine in VideoEngine::ALL {
        let want_runlist = match engine {
            VideoEngine::Nvdec0 => 1,
            VideoEngine::Nvenc0 => 2,
            VideoEngine::Nvenc1 => 3,
            VideoEngine::Nvenc2 => 4,
            VideoEngine::Sec2 => 5,
        };
        assert_eq!(engine.runlist_id(), want_runlist);
        for arch in archs {
            assert_eq!(
                engine.base_for_arch(arch),
                want_base(engine, arch),
                "video_falcon base {engine:?} {arch:#x}"
            );
            assert_eq!(
                engine.class_id_for_arch(arch),
                want_class(engine, arch),
                "video_falcon class {engine:?} {arch:#x}"
            );
        }
    }
    for _ in 0..1024 {
        let engine = VideoEngine::ALL[rng.below(5)];
        let arch = *rng.pick(&archs);
        let base = engine.base_for_arch(arch);
        let sctl = rng.u32v();
        let fake = FakeMmio::new().with_reg(base + FALCON_SCTL, sctl);
        assert_eq!(
            is_ls_authenticated(&fake, engine, arch),
            sctl != u32::MAX && (sctl & FALCON_SCTL_LSMODE) != 0
        );
        // start_ls_falcon: DMACTL bus-drop rejects; otherwise writes the
        // boot sequence; halted+mailbox0 fake decides the result.
        let dmactl = match rng.below(3) {
            0 => u32::MAX,
            _ => rng.u32v(),
        };
        let halted = rng.boolean();
        let mailbox0 = rng.u32v();
        let mut fake = FakeMmio::new()
            .with_reg(base + FALCON_DMACTL, dmactl)
            .with_forced(
                base + FALCON_CPUCTL,
                if halted { FALCON_CPUCTL_HALTED } else { 0 },
            )
            .with_forced(base + FALCON_MAILBOX0, mailbox0);
        let bootvec = rng.u32v();
        let result = start_ls_falcon(&mut fake, engine, arch, bootvec);
        if dmactl == u32::MAX {
            assert_eq!(result, Err(NvStatus::INSUFFICIENT_RESOURCES));
            assert_eq!(fake.writes.len(), 2);
        } else {
            assert!(fake.writes.iter().any(|w| *w == (base + 0x104, bootvec)));
            let want = if halted { Ok(mailbox0 == 0) } else { Ok(true) };
            assert_eq!(result, want, "video_falcon start halted={halted}");
        }
        let _ = base + FALCON_MAILBOX0;
    }
    // Session tracker: saturating close, cap at NVENC_MAX_CONCURRENT_SESSIONS.
    let mut tracker = NvencSessionTracker::new();
    tracker.close_session();
    assert_eq!(tracker.active_sessions, 0);
    tracker.active_sessions = NVENC_MAX_CONCURRENT_SESSIONS;
    assert_eq!(
        tracker.open_session(),
        Err(NvStatus::INSUFFICIENT_RESOURCES)
    );
    assert_eq!(tracker.active_sessions, NVENC_MAX_CONCURRENT_SESSIONS);
    tracker.active_sessions = NVENC_MAX_CONCURRENT_SESSIONS - 1;
    assert_eq!(tracker.open_session(), Ok(NVENC_MAX_CONCURRENT_SESSIONS));
    tracker.total_opened = u64::MAX;
    tracker.active_sessions = 0;
    assert_eq!(tracker.open_session(), Ok(1));
    // Regression: `total_opened += 1` overflow-panicked in debug builds
    // at u64::MAX; the counter must wrap (release semantics), not panic.
    assert_eq!(tracker.total_opened, 0);
}

#[test]
fn fuzz_gsp_live_oracle() {
    use nv_win_core::gpu::gsp_live::{
        ConfidentialComputeState, GspLiveQueue, LibosLogCursor, NV_PFB_PRI_MMU_CC_CTL,
        NV_PGSP_QUEUE_HEAD_0, NV_PGSP_QUEUE_TAIL_0,
    };
    let mut rng = XorShift::new(0xE0_0017);
    for _ in 0..2048 {
        let elem_count = match rng.below(5) {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 3 + rng.u32v() % 64,
        };
        let mut queue = GspLiveQueue {
            elem_count,
            write_ptr: rng.u32v(),
            read_ptr: rng.u32v(),
            tx_seq: rng.u32v(),
        };
        let want_free = if elem_count <= 1 {
            0
        } else {
            let w = queue.write_ptr % elem_count;
            let r = queue.read_ptr % elem_count;
            let used = if w >= r { w - r } else { elem_count - r + w };
            elem_count - 1 - used
        };
        assert_eq!(queue.free_slots(), want_free, "gsp_live elem={elem_count}");
        let elements = rng.u32v() % (want_free + 3);
        let tail = match rng.below(4) {
            0 => u32::MAX,
            _ => rng.u32v(),
        };
        let mut fake = FakeMmio::new().with_reg(NV_PGSP_QUEUE_TAIL_0, tail);
        let before = queue;
        let result = queue.submit_and_ring(&mut fake, elements);
        if elements == 0 || elements > want_free || tail == u32::MAX {
            assert_eq!(result, Err(NvStatus::INSUFFICIENT_RESOURCES));
            assert_eq!(queue, before);
        } else {
            let cur = before.write_ptr % elem_count;
            let next = ((u64::from(cur) + u64::from(elements)) % u64::from(elem_count)) as u32;
            assert_eq!(result, Ok(before.tx_seq.wrapping_add(1)));
            assert_eq!(queue.write_ptr, next);
            assert_eq!(queue.tx_seq, before.tx_seq.wrapping_add(1));
            assert_eq!(fake.writes, [(NV_PGSP_QUEUE_HEAD_0, next)]);
        }
        let before_read = queue.read_ptr;
        let synced = queue.sync_tail(&fake);
        if tail == u32::MAX {
            assert_eq!(synced, Err(NvStatus::INSUFFICIENT_RESOURCES));
            assert_eq!(queue.read_ptr, before_read);
        } else if elem_count > 0 {
            assert_eq!(synced, Ok(tail % elem_count));
        } else {
            assert_eq!(synced, Ok(before_read));
        }
        assert!(queue.free_slots() <= elem_count.max(1).saturating_sub(1) || elem_count <= 1);

        // Confidential-compute probe oracle.
        let ctl = match rng.below(4) {
            0 => u32::MAX,
            1 => 0xbadf_5101,
            2 => 1,
            _ => rng.u32v(),
        };
        let fake = FakeMmio::new().with_reg(NV_PFB_PRI_MMU_CC_CTL, ctl);
        let mut cc = ConfidentialComputeState::new();
        cc.key_rotation_epoch = u32::MAX - rng.below(2) as u32;
        let probed = cc.probe_hw(&fake);
        if ctl == u32::MAX {
            assert_eq!(probed, Err(NvStatus::INSUFFICIENT_RESOURCES));
        } else if (ctl & 0xffff_0000) == 0xbadf_0000 {
            assert_eq!(probed, Ok(false));
            assert!(!cc.hw_cc_enabled);
        } else {
            assert_eq!(probed, Ok((ctl & 1) != 0));
            assert_eq!(cc.hw_cc_enabled, (ctl & 1) != 0);
        }
        let epoch = cc.key_rotation_epoch;
        let hs = cc.complete_spdm_handshake();
        if cc.hw_cc_enabled {
            assert_eq!(hs, NvStatus::OK);
            assert!(cc.spdm_session_ready);
            assert_eq!(cc.key_rotation_epoch, epoch.saturating_add(1));
        } else {
            assert_eq!(hs, NvStatus::NOT_SUPPORTED);
            assert_eq!(cc.key_rotation_epoch, epoch);
        }
    }

    // LibosLogCursor::drain_words oracle over random rings.
    for _ in 0..1024 {
        let len = rng.below(72);
        let mut ring = rng.buffer(len);
        let put = match rng.below(4) {
            0 => rng.next_u64() % 8,
            1 => rng.next_u64(),
            2 => u64::MAX,
            _ => rng.next_u64() % 64,
        };
        if len >= 8 {
            ring[0..8].copy_from_slice(&put.to_le_bytes());
        }
        let last_put = rng.next_u64() % 32;
        let out_len = rng.below(10);
        let mut cursor = LibosLogCursor { last_put };
        let mut out = [0xEEu64; 16];
        let copied = cursor.drain_words(&ring, &mut out[..out_len]);
        assert!(copied <= out_len);
        if len < 16 || out_len == 0 || put <= last_put {
            assert_eq!(copied, 0);
            assert_eq!(cursor.last_put, last_put);
            continue;
        }
        let data_words = ((len - 8) / 8) as u64;
        if data_words == 0 {
            assert_eq!(copied, 0);
            assert_eq!(cursor.last_put, last_put);
            continue;
        }
        let mut start = if put - last_put > data_words {
            put - data_words
        } else {
            last_put
        };
        let mut want: Vec<u64> = Vec::new();
        while start < put && want.len() < out_len {
            let slot = (start % data_words) as usize;
            let off = 8 + slot * 8;
            let word = u64::from_le_bytes(ring[off..off + 8].try_into().expect("slot in range"));
            want.push(word);
            start += 1;
        }
        assert_eq!(
            copied,
            want.len(),
            "gsp_live drain len={len} put={put} last={last_put}"
        );
        assert_eq!(&out[..copied], &want[..]);
        assert_eq!(cursor.last_put, start);
    }
}
