// ---------------------------------------------------------------------
// dp_train_sequence
// ---------------------------------------------------------------------

#[test]
fn fuzz_dp_train_sequence_random_inputs() {
    use nv_win_abi::rm_display_ctrl::{
        NV0073_CTRL_DP_CMD_ENABLE_FEC, NV0073_CTRL_DP_CMD_SET_LANE_COUNT,
        NV0073_CTRL_DP_CMD_SET_LINK_BW,
    };
    use nv_win_core::gpu::display::dp_train_sequence::{
        dp_ctrl_bw_code, dp_ctrl_set_cmd, dp_ctrl_set_data, dp_train_sequence, dpcd_rate_code,
        effective_available, next_fallback_from, validate_plan, FallbackTarget, LinkCaps,
        TrainError, TrainInputs, TrainPlan, TrainStep, MAX_ATTEMPTS, MAX_TRAIN_STEPS,
    };

    // Scalar helper oracles over every rate/lane/fec combination.
    for rate in RATES {
        let (dpcd, bw) = match rate {
            LinkRate::Rbr => (0x06u8, 0x06u32),
            LinkRate::Hbr => (0x0a, 0x0a),
            LinkRate::Hbr2 => (0x14, 0x14),
            LinkRate::Hbr3 => (0x1e, 0x1e),
        };
        assert_eq!(dpcd_rate_code(rate), dpcd);
        assert_eq!(dp_ctrl_bw_code(rate), bw);
        for lanes in [0u8, 1, 2, 4, 0x1f, 0x20, 0xff] {
            assert_eq!(
                dp_ctrl_set_data(rate, lanes),
                (u32::from(lanes) & 0x1f) | (bw << 8)
            );
            assert_eq!(
                effective_available(rate, lanes, false),
                available_mbps(rate, lanes)
            );
            let fec = effective_available(rate, lanes, true);
            let plain = available_mbps(rate, lanes);
            assert_eq!(fec, plain * 250 / 256);
            assert!(fec <= plain);
        }
    }
    for fec in [false, true] {
        let mut want = NV0073_CTRL_DP_CMD_SET_LANE_COUNT | NV0073_CTRL_DP_CMD_SET_LINK_BW;
        if fec {
            want |= NV0073_CTRL_DP_CMD_ENABLE_FEC;
        }
        assert_eq!(dp_ctrl_set_cmd(fec), want);
    }

    let mut rng = XorShift::new(0xE0_0001);
    let lane_pool = [0u8, 1, 2, 3, 4, 5, 8, 255];
    for _ in 0..1024 {
        let lanes = *rng.pick(&lane_pool);
        let inputs = TrainInputs {
            subdevice: rng.u32v(),
            display_id: rng.u32v(),
            pixel_clock_khz: match rng.below(4) {
                0 => 0,
                1 => u32::MAX,
                2 => rng.u32v() % 2_000_000,
                _ => rng.u32v(),
            },
            bpp: match rng.below(4) {
                0 => 0,
                1 => u32::MAX,
                _ => rng.u32v() % 64,
            },
            caps: LinkCaps {
                max_rate: *rng.pick(&RATES),
                max_lanes: lanes,
                fec: rng.boolean(),
            },
        };
        let result = dp_train_sequence(&inputs);
        // Deterministic replay.
        assert_eq!(result, dp_train_sequence(&inputs), "inputs={inputs:?}");
        match result {
            Err(TrainError::BadLanes) => {
                assert!(
                    !matches!(lanes, 1 | 2 | 4),
                    "lanes={lanes} must be accepted"
                );
            }
            Err(e) => panic!("unexpected error {e:?} for lanes={lanes}"),
            Ok(plan) => {
                assert!(matches!(lanes, 1 | 2 | 4));
                validate_plan(&plan).expect("emitted plan must validate");
                assert!(plan.len >= 2 && plan.len <= MAX_TRAIN_STEPS);
                assert!(usize::from(plan.attempts) <= MAX_ATTEMPTS);
                assert_eq!(plan.steps[plan.len - 1], Some(TrainStep::Abort));
                assert_eq!(plan.steps[0], Some(TrainStep::AuxReadCaps));
                for slot in &plan.steps[plan.len..] {
                    assert_eq!(*slot, None);
                }
                // Fallback edges strictly advance and terminate at Abort.
                for pc in 0..plan.len {
                    let mut cur = pc;
                    for _ in 0..=MAX_TRAIN_STEPS {
                        match next_fallback_from(&plan, cur) {
                            FallbackTarget::Abort => break,
                            FallbackTarget::Step(i) => {
                                assert!(i > cur && i < plan.len, "pc={pc} edge={i}");
                                assert!(matches!(plan.steps[i], Some(TrainStep::Fallback { .. })));
                                cur = i;
                            }
                        }
                        if cur >= plan.len {
                            break;
                        }
                    }
                }
                assert_eq!(next_fallback_from(&plan, usize::MAX), FallbackTarget::Abort);
                assert_eq!(next_fallback_from(&plan, plan.len), FallbackTarget::Abort);
            }
        }
    }

    // Push overflow fails closed at capacity.
    let mut plan = TrainPlan::empty();
    for _ in 0..MAX_TRAIN_STEPS {
        plan.push(TrainStep::Abort).expect("within capacity");
    }
    assert_eq!(plan.push(TrainStep::Abort), Err(TrainError::TooLong));
    assert_eq!(plan.len, MAX_TRAIN_STEPS);
    // Hand-broken shapes are rejected.
    let mut bogus = TrainPlan::empty();
    bogus.push(TrainStep::AuxReadCaps).expect("push");
    assert_eq!(validate_plan(&bogus), Err(TrainError::TooLong));
    bogus.push(TrainStep::Done).expect("push");
    assert_eq!(validate_plan(&bogus), Err(TrainError::BadShape));
}

// ---------------------------------------------------------------------
// gmmu_v1_model
// ---------------------------------------------------------------------

#[test]
fn fuzz_gmmu_v1_pte_and_pde_codecs() {
    use nv_win_core::gpu::gmmu_v1_model::{
        decode_dual_pde_v1, decode_pte_v1, encode_dual_pde_v1, encode_pte_v1, V1DualPde,
        V1PdeAperture, V1PdeHalf, V1Pte, V1PteAperture,
    };
    let apertures = [
        V1PteAperture::Video,
        V1PteAperture::Peer(0),
        V1PteAperture::Peer(7),
        V1PteAperture::Peer(8),
        V1PteAperture::SystemCoherent,
        V1PteAperture::SystemNonCoherent,
    ];
    let mut rng = XorShift::new(0xE0_0002);
    for _ in 0..2048 {
        let aperture = *rng.pick(&apertures);
        let addr_bits = match aperture {
            V1PteAperture::Video | V1PteAperture::Peer(_) => 37,
            _ => 40,
        };
        let address = match rng.below(3) {
            0 => (rng.next_u64() & ((1u64 << addr_bits) - 1)) & !0xfff,
            1 => (rng.next_u64() & 0xfff) | 1, // misaligned
            _ => rng.next_u64(),               // arbitrary (overflow/misaligned)
        };
        let pte = V1Pte {
            valid: rng.boolean(),
            aperture,
            privileged: rng.boolean(),
            read_only: rng.boolean(),
            encrypted: rng.boolean(),
            volatile: rng.boolean(),
            locked: rng.boolean(),
            read_disable: rng.boolean(),
            write_disable: rng.boolean(),
            kind: rng.byte(),
            comptagline: match rng.below(3) {
                0 => rng.u32v() & 0x1_ffff,
                1 => 1 << 17,
                _ => rng.u32v(),
            },
            address,
        };
        match encode_pte_v1(pte) {
            Ok(raw) => {
                // Differential: decode(encode(x)) == x for in-range fields.
                assert_eq!(decode_pte_v1(raw), Ok(pte), "pte={pte:?}");
            }
            Err(_) => {
                let bad_peer = matches!(pte.aperture, V1PteAperture::Peer(id) if id > 7);
                assert!(
                    bad_peer
                        || address & 0xfff != 0
                        || pte.comptagline >= 1 << 17
                        || address >> addr_bits != 0,
                    "unexpected encode error for {pte:?}"
                );
            }
        }
        // Random raw words: decode is total, re-encode is stable.
        let raw = [rng.next_u64(), rng.next_u64()];
        let decoded = decode_pte_v1(raw).expect("2-bit aperture always decodes");
        let re = encode_pte_v1(decoded).expect("decoded PTE re-encodes");
        assert_eq!(decode_pte_v1(re), Ok(decoded));
    }
    // Single-bit corruptions of one valid PTE never panic and stay stable.
    let base = V1Pte {
        valid: true,
        aperture: V1PteAperture::Peer(3),
        kind: 0x5a,
        comptagline: 0x1_2345,
        address: 0x1234_5000,
        ..V1Pte::empty()
    };
    let raw = encode_pte_v1(base).expect("valid PTE");
    for word in 0..2 {
        for bit in 0..64u32 {
            let mut corrupted = raw;
            corrupted[word] ^= 1u64 << bit;
            let decoded = decode_pte_v1(corrupted).expect("decode corrupted");
            let re = encode_pte_v1(decoded).expect("re-encode corrupted");
            assert_eq!(decode_pte_v1(re), Ok(decoded));
        }
    }

    // Dual-PDE codec: big.volatile rides in the small word (bit 3).
    let pde_apertures = [
        V1PdeAperture::Invalid,
        V1PdeAperture::Video,
        V1PdeAperture::SystemCoherent,
        V1PdeAperture::SystemNonCoherent,
    ];
    let half = |rng: &mut XorShift| {
        let aperture = *rng.pick(&pde_apertures);
        let bits = if aperture == V1PdeAperture::Video {
            37
        } else {
            40
        };
        V1PdeHalf {
            aperture,
            volatile: rng.boolean(),
            address: (rng.next_u64() & ((1u64 << bits) - 1)) & !0xfff,
        }
    };
    for _ in 0..1024 {
        let big = half(&mut rng);
        let small = half(&mut rng);
        let big_volatile = rng.boolean();
        let raw = encode_dual_pde_v1(V1DualPde { big, small }, big_volatile)
            .expect("in-range PDE halves encode");
        let decoded = decode_dual_pde_v1(raw);
        assert_eq!(decoded.big.aperture, big.aperture);
        assert_eq!(decoded.big.address, big.address);
        assert_eq!(decoded.big.volatile, big_volatile);
        assert_eq!(decoded.small.aperture, small.aperture);
        assert_eq!(decoded.small.address, small.address);
        assert_eq!(decoded.small.volatile, small.volatile);
        // Random raw dual words decode totally and re-encode stably.
        let raw = [rng.next_u64(), rng.next_u64()];
        let decoded = decode_dual_pde_v1(raw);
        let re = encode_dual_pde_v1(decoded, decoded.big.volatile).expect("re-encode PDE");
        assert_eq!(decode_dual_pde_v1(re), decoded);
    }
}

#[test]
fn fuzz_gmmu_v1_builder_map_walk_unmap() {
    use nv_win_core::gpu::gmmu_v1_model::{
        Gm107PageTableBuilder, V1Error, V1Family, V1MapAttr, V1PageSize, V1WalkLeaf,
    };
    let mut rng = XorShift::new(0xE0_0003);
    // Constructor rejects misaligned base / tiny arena, never panics.
    let mut tiny = [0u64; 16];
    assert_eq!(
        Gm107PageTableBuilder::new(&mut tiny, 0x1000).err(),
        Some(V1Error::ArenaExhausted)
    );
    // Family-locked page sizes: big pages only map on their native family.
    let family_sizes = [
        (V1Family::Desc17, V1PageSize::K4),
        (V1Family::Desc16, V1PageSize::K64),
        (V1Family::Desc17, V1PageSize::K128),
    ];
    for _ in 0..256 {
        let (family, ps) = family_sizes[rng.below(3)];
        let arena_len = family.min_arena_words() + 40_000;
        let mut arena = vec![0x5a5au64; arena_len];
        let base_pa = match rng.below(3) {
            0 => rng.next_u64() & !0xfff,
            1 => (rng.next_u64() & !0xfff) | 1,
            _ => u64::MAX - 0x1000,
        };
        let mut builder = match Gm107PageTableBuilder::new_with_family(&mut arena, base_pa, family)
        {
            Ok(b) => b,
            Err(e) => {
                assert!(
                    base_pa & 0xfff != 0
                        || base_pa > u64::MAX - 0x2000
                        || matches!(
                            e,
                            V1Error::Misaligned
                                | V1Error::ArenaExhausted
                                | V1Error::AddressOverflow
                        ),
                    "base={base_pa:#x} err={e:?}"
                );
                continue;
            }
        };
        let bytes = ps.bytes();
        let pages = 1 + rng.below(4) as u64;
        let size = pages * bytes;
        // Keep VA inside the 40-bit space with room to spare.
        let va = (rng.next_u64() % ((1u64 << 40) / bytes - 8)) * bytes;
        let pa = (rng.next_u64() % (1u64 << 28)) * 0x1000;
        let pa = pa & !(bytes - 1);
        let attr = V1MapAttr {
            page_size: ps,
            ..V1MapAttr::vram(ps)
        };
        let mut writes = [EntryWrite {
            offset: 0,
            value: 0,
        }; 64];
        let mapped = builder.map_range(va, pa, size, attr, &mut writes);
        // Deterministic replay on a fresh identical builder.
        let replay_out = {
            let mut arena2 = vec![0x5a5au64; arena_len];
            let mut b2 = Gm107PageTableBuilder::new_with_family(&mut arena2, base_pa, family)
                .expect("replay ctor");
            let mut w2 = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            let r = b2.map_range(va, pa, size, attr, &mut w2);
            (r, w2)
        };
        assert_eq!(mapped, replay_out.0, "va={va:#x} pa={pa:#x} size={size:#x}");
        if mapped.is_ok() {
            assert_eq!(writes, replay_out.1);
            for off in 0..pages {
                let at = va + off * bytes + bytes - 1;
                let leaf = builder.walk(at).expect("walk in range").leaf;
                match leaf {
                    V1WalkLeaf::Mapped(m) => {
                        assert_eq!(m.page_size, ps);
                        assert_eq!(m.pa, pa + off * bytes, "va={va:#x}");
                        assert!(m.pte.valid);
                    }
                    V1WalkLeaf::Unmapped => panic!("mapped page {at:#x} walked unmapped"),
                }
                assert!(builder.lookup(at).expect("lookup").is_some());
            }
            let mut uwrites = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            assert!(builder.unmap_range(va, size, ps, &mut uwrites).is_ok());
            assert_eq!(builder.lookup(va).expect("lookup"), None);
            // Double unmap fails closed.
            assert!(builder.unmap_range(va, size, ps, &mut uwrites).is_err());
        }
        // Random hostile map attempts on the same builder never panic.
        for _ in 0..16 {
            let hva = match rng.below(4) {
                0 => rng.next_u64(),
                1 => u64::MAX - 0xfff,
                2 => (rng.next_u64() & ((1u64 << 40) - 1)) | 1,
                _ => (rng.next_u64() % (1u64 << 39)) * 0x1000,
            };
            let hsize = match rng.below(4) {
                0 => 0,
                1 => 1,
                2 => rng.next_u64(),
                _ => bytes * (1 + rng.below(3) as u64),
            };
            let mut hw = [EntryWrite {
                offset: 0,
                value: 0,
            }; 8];
            let _ = builder.map_range(hva, rng.next_u64() & !0xfff, hsize, attr, &mut hw);
            let _ = builder.walk(hva);
            let _ = builder.lookup(hva);
            let _ = builder.unmap_range(hva, hsize, ps, &mut hw);
        }
    }
}

// ---------------------------------------------------------------------
// umd_submit_valid
// ---------------------------------------------------------------------

#[test]
fn fuzz_umd_submit_valid_bytes_and_state() {
    use nv_win_abi::umd_submit::{
        UmdAllocParams, UmdAllocPrivate, UmdDevicePrivate, BIND_RENDER_TARGET, ENGINE_TYPE_3D,
        FORMAT_R8G8B8A8_UNORM, MAX_KNOWN_ALLOCS, TILING_TILED,
    };
    use nv_win_core::gpu::umd_submit_valid::{
        validate_alloc_bytes, validate_caps, validate_device_bytes, validate_submit_bytes,
        SubmitAbiError, SubmitValidator,
    };

    let mut rng = XorShift::new(0xE0_0004);
    let reference = SubmitValidator::with_reference_caps();
    assert_eq!(reference.last_fence(), None);
    assert_eq!(validate_caps(&UmdCapsBlob::reference()), Ok(()));

    // Caps: random decoded blobs never panic; acceptance implies verify().
    for _ in 0..1024 {
        let buf = rng.buffer(UmdCapsBlob::SIZE);
        let caps = UmdCapsBlob::decode(&buf).expect("fixed-size decode");
        if validate_caps(&caps).is_ok() {
            assert!(caps.verify());
        }
        // Mutated reference caps (checksum now stale unless field is
        // checksum-exempt) are rejected or still verify.
        let mut mutated = UmdCapsBlob::reference();
        match rng.below(4) {
            0 => mutated.max_allocs = rng.u32v(),
            1 => mutated.max_patches = rng.u32v(),
            2 => mutated.max_cmd_bytes = rng.u32v(),
            _ => mutated.caps_flags = rng.u32v(),
        }
        if validate_caps(&mutated).is_ok() {
            assert!(mutated.verify(), "accepted caps must verify");
        }
    }
    assert_eq!(
        SubmitValidator::new(&UmdCapsBlob::decode(&[0u8; UmdCapsBlob::SIZE]).expect("decode"))
            .err(),
        Some(SubmitAbiError::BadMagic)
    );

    // Device/alloc byte entry points: random lengths and corruptions.
    let dev = UmdDevicePrivate::build(2, ENGINE_TYPE_3D, 0xdead);
    let mut dev_bytes = [0u8; UmdDevicePrivate::SIZE];
    dev.encode(&mut dev_bytes).expect("encode");
    assert_eq!(validate_device_bytes(&reference, &dev_bytes), Ok(()));
    let alloc = UmdAllocPrivate::build(UmdAllocParams {
        width: 64,
        height: 64,
        depth: 1,
        mip_levels: 1,
        format: FORMAT_R8G8B8A8_UNORM,
        bind_flags: BIND_RENDER_TARGET,
        tiling: TILING_TILED,
        size_bytes: 16384,
    })
    .expect("reference alloc builds");
    let mut alloc_bytes = [0u8; UmdAllocPrivate::SIZE];
    alloc.encode(&mut alloc_bytes).expect("encode");
    assert_eq!(validate_alloc_bytes(&reference, &alloc_bytes), Ok(()));

    for len in 0..=512usize {
        let buf = rng.buffer(len);
        let _ = validate_device_bytes(&reference, &buf);
        let _ = validate_alloc_bytes(&reference, &buf);
    }
    for seed_bytes in [&dev_bytes[..], &alloc_bytes[..]] {
        for byte_idx in 0..seed_bytes.len() {
            for bit in 0..8u32 {
                let mut corrupted = seed_bytes.to_vec();
                corrupted[byte_idx] ^= 1u8 << bit;
                let by_dev = validate_device_bytes(&reference, &corrupted);
                let by_alloc = validate_alloc_bytes(&reference, &corrupted);
                // A corruption in the checksum-covered region can only
                // pass if it lands in an unchecked/reserved byte; then
                // the decoded blob must still verify.
                if by_dev.is_ok() {
                    let d = UmdDevicePrivate::decode(&corrupted).expect("decode");
                    assert!(d.verify());
                }
                if by_alloc.is_ok() {
                    let a = UmdAllocPrivate::decode(&corrupted).expect("decode");
                    assert!(a.verify());
                }
            }
        }
    }

    // register_alloc: zero rejected, duplicates idempotent, overflow closed.
    let mut reg = SubmitValidator::with_reference_caps();
    assert_eq!(reg.register_alloc(0), Err(SubmitAbiError::ZeroHandle));
    for handle in 1..=MAX_KNOWN_ALLOCS as u32 {
        assert_eq!(reg.register_alloc(handle), Ok(()));
        assert_eq!(
            reg.register_alloc(handle),
            Ok(()),
            "duplicate must be idempotent"
        );
    }
    assert_eq!(
        reg.register_alloc(999_999),
        Err(SubmitAbiError::TooManyAllocs)
    );

    // Whole-submit byte path: one valid submission, then hostile bytes.
    let mut state = SubmitValidator::with_reference_caps();
    state.register_alloc(7).expect("register");
    let desc = UmdSubmitDesc::build(0x1_0000_1000, 64, 10, 1, 1, 0);
    let mut header = [0u8; UmdSubmitDesc::SIZE];
    desc.encode(&mut header).expect("encode desc");
    let mut abytes = [0u8; UmdAllocHandle::SIZE];
    UmdAllocHandle {
        handle: 7,
        flags: 0,
    }
    .encode(&mut abytes)
    .expect("encode handle");
    let mut pbytes = [0u8; UmdPatchEntry::SIZE];
    UmdPatchEntry {
        patch_offset: 8,
        alloc_slot: 0,
    }
    .encode(&mut pbytes)
    .expect("encode patch");
    assert_eq!(
        validate_submit_bytes(&mut state, &header, &abytes, &pbytes),
        Ok(())
    );
    assert_eq!(state.last_fence(), Some(10));
    // Replay is fenced out and leaves state untouched.
    assert_eq!(
        validate_submit_bytes(&mut state, &header, &abytes, &pbytes),
        Err(SubmitAbiError::FenceNotMonotonic)
    );
    assert_eq!(state.last_fence(), Some(10));

    for _ in 0..2048 {
        let before = state.last_fence();
        let hlen = rng.below(80);
        let h = rng.buffer(hlen);
        let alen = rng.below(80);
        let a = rng.buffer(alen);
        let plen = rng.below(80);
        let p = rng.buffer(plen);
        let result = validate_submit_bytes(&mut state, &h, &a, &p);
        if result.is_err() {
            assert_eq!(
                state.last_fence(),
                before,
                "rejection must not advance fence"
            );
        } else if let Ok(d) = UmdSubmitDesc::decode(&h) {
            assert_eq!(state.last_fence(), Some(d.fence_value));
        }
    }
    // Every truncation of the valid triple fails closed, fence intact.
    for hlen in 0..header.len() {
        assert!(validate_submit_bytes(&mut state, &header[..hlen], &abytes, &pbytes).is_err());
    }
    for alen in 0..abytes.len() {
        assert!(validate_submit_bytes(&mut state, &header, &abytes[..alen], &pbytes).is_err());
    }
    assert_eq!(state.last_fence(), Some(10));

    // Struct-level random submits: acceptance implies monotonic fence move.
    for _ in 0..1024 {
        let mut st = SubmitValidator::with_reference_caps();
        let _ = st.register_alloc(7);
        let d = UmdSubmitDesc::build(
            rng.next_u64(),
            rng.u32v(),
            rng.u32v(),
            rng.below(3) as u32,
            rng.below(3) as u32,
            rng.u32v(),
        );
        let allocs = [UmdAllocHandle {
            handle: *rng.pick(&[0u32, 7, 8]),
            flags: rng.u32v(),
        }];
        let patches = [UmdPatchEntry {
            patch_offset: rng.u32v(),
            alloc_slot: rng.u32v(),
        }];
        let before = st.last_fence();
        let result = st.validate_submit(
            &d,
            &allocs[..d.alloc_count.min(1) as usize],
            &patches[..d.patch_count.min(1) as usize],
        );
        if result.is_err() {
            assert_eq!(st.last_fence(), before);
        } else {
            assert_eq!(st.last_fence(), Some(d.fence_value));
        }
    }
}
