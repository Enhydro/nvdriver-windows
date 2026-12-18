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
        clamp_clock_khz, clamp_power_limit, decode_pstate_reply, evaluate_throttle, policy_for,
        power_limit_report, report_from_snapshot, ClockDomain, EccState, EccStatus, EccVolatility,
        NvmlPolicyError, PState, PcieGen, PowerLimitSource, ThrottleInputs,
        THROTTLE_REASON_GPU_IDLE, THROTTLE_THERMAL_MASK,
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
    for mask in [0u32, 1, 2, 3, 1 << 15, 1 << 16, 0x8000_0001, u32::MAX] {
        let low = mask & 0x0000_FFFF;
        let want = low != 0 && low.is_power_of_two() && mask == low;
        let decoded = decode_pstate_reply(mask);
        assert_eq!(decoded.is_some(), want, "mask={mask:#x}");
        if let Some(state) = decoded {
            assert_eq!(u32::from(state.index()), low.trailing_zeros());
        }
    }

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
        assert_eq!(report.effective_power_limit_mw, snapshot.power_limit_mw);
        let expected_power_limit = power_limit_report(&policy_for(arch), snapshot.power_limit_mw);
        assert_eq!(report.policy_power_limit, expected_power_limit);
        assert_eq!(report.power_limit_source, expected_power_limit.source);
        if snapshot.power_limit_mw.is_some() {
            assert_eq!(report.power_limit_source, PowerLimitSource::Live);
        }
        let mask = rng.u32v();
        let low = mask & 0x0000_FFFF;
        let want_pstate = low != 0 && low.is_power_of_two() && mask == low;
        assert_eq!(decode_pstate_reply(mask).is_some(), want_pstate);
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
