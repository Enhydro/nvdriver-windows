//! Deterministic coverage-closer fuzz for modules that had no
//! fuzz/differential suite (P-Ember-B1, evidence `[V]` offline only).
//! Fixed xorshift seeds, public APIs only, fake MMIO, no hardware.
//! Per module: seeded random inputs, boundary/edge values, oracle
//! restatements of the documented rules where the module documents
//! them, determinism (replay-equality), and fail-closed invariants
//! (rejected calls leave state/writes untouched).

use nv_win_abi::umd_submit::{UmdAllocHandle, UmdCapsBlob, UmdPatchEntry, UmdSubmitDesc};
use nv_win_abi::{NvStatus, Wire};
use nv_win_core::gpu::chip_arch::ArchFamily;
use nv_win_core::gpu::display::dp_link_model::{available_mbps, LinkRate};
use nv_win_core::gpu::gmmu_ga10x::EntryWrite;
use nv_win_core::gpu::MmioAccess;

/// Tiny deterministic xorshift64 PRNG (fixed seeds; no external crates).
struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn byte(&mut self) -> u8 {
        (self.next_u64() >> 32) as u8
    }
    fn buffer(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| self.byte()).collect()
    }
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound.max(1) as u64) as usize
    }
    fn u32v(&mut self) -> u32 {
        self.next_u64() as u32
    }
    fn boolean(&mut self) -> bool {
        self.next_u64() & 1 == 1
    }
    fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
}

/// Sparse fake MMIO: `forced` reads win (poll registers that must not
/// latch a written command), then last write, then `regs`, then default.
#[derive(Default)]
struct FakeMmio {
    regs: Vec<(u32, u32)>,
    forced: Vec<(u32, u32)>,
    writes: Vec<(u32, u32)>,
    default: u32,
}

impl FakeMmio {
    fn new() -> Self {
        Self::default()
    }
    fn with_reg(mut self, off: u32, val: u32) -> Self {
        self.regs.push((off, val));
        self
    }
    fn with_forced(mut self, off: u32, val: u32) -> Self {
        self.forced.push((off, val));
        self
    }
    fn set_reg(&mut self, off: u32, val: u32) {
        self.regs.push((off, val));
    }
    fn wrote(&self, off: u32) -> Option<u32> {
        self.writes
            .iter()
            .rev()
            .find(|(o, _)| *o == off)
            .map(|(_, v)| *v)
    }
}

impl MmioAccess for FakeMmio {
    fn read32(&self, offset: u32) -> u32 {
        if let Some((_, v)) = self.forced.iter().rev().find(|(o, _)| *o == offset) {
            return *v;
        }
        if let Some((_, v)) = self.writes.iter().rev().find(|(o, _)| *o == offset) {
            return *v;
        }
        if let Some((_, v)) = self.regs.iter().rev().find(|(o, _)| *o == offset) {
            return *v;
        }
        self.default
    }
    fn write32(&mut self, offset: u32, value: u32) {
        self.writes.push((offset, value));
    }
}

const RATES: [LinkRate; 4] = [LinkRate::Rbr, LinkRate::Hbr, LinkRate::Hbr2, LinkRate::Hbr3];
const FAMILIES: [ArchFamily; 11] = [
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

// ---------------------------------------------------------------------
// hdcp + vrr_gsync + fan_cooler + ada_tensor_unlock
// ---------------------------------------------------------------------

#[test]
fn fuzz_hdcp_controller_oracle() {
    use nv_win_core::gpu::display::hdcp::{HdcpController, HdcpVersion};
    let versions = [HdcpVersion::None, HdcpVersion::Hdcp1x, HdcpVersion::Hdcp22];
    let mut rng = XorShift::new(0xE0_0005);
    for _ in 0..2048 {
        let mut hdcp = HdcpController::new();
        hdcp.skip_hdcp22_init = rng.boolean();
        // load_decrypted_keys oracle: invalid leaves state untouched.
        let valid = rng.boolean();
        let before = hdcp;
        let status = hdcp.load_decrypted_keys(valid);
        if valid {
            assert_eq!(status, NvStatus::OK);
            assert!(hdcp.keys_decrypted);
        } else {
            assert_eq!(status, NvStatus::INVALID_DATA);
            assert_eq!(hdcp, before);
        }
        // authenticate_head oracle (documented rejection order).
        let head = rng.byte();
        let version = *rng.pick(&versions);
        let mut bksv = [0u8; 5];
        for b in &mut bksv {
            *b = rng.byte();
        }
        if rng.boolean() {
            bksv = [0xFF, 0xFF, 0xFF, 0x0F, 0x00]; // exactly 20 ones
        }
        let heads_before = hdcp.heads;
        let keys = hdcp.keys_decrypted;
        let skip = hdcp.skip_hdcp22_init;
        let ones: u32 = bksv.iter().map(|b| b.count_ones()).sum();
        let want = if usize::from(head) >= 4 || !keys {
            NvStatus::STATE_IN_USE
        } else if version == HdcpVersion::None {
            NvStatus::INVALID_ARGUMENT
        } else if version == HdcpVersion::Hdcp22 && skip {
            NvStatus::NOT_SUPPORTED
        } else if version == HdcpVersion::Hdcp1x && ones != 20 {
            NvStatus::INVALID_DATA
        } else {
            NvStatus::OK
        };
        let got = hdcp.authenticate_head(head, version, bksv);
        assert_eq!(
            got, want,
            "hdcp head={head} version={version:?} ones={ones}"
        );
        if want == NvStatus::OK {
            let slot = hdcp.heads[usize::from(head)];
            assert_eq!(slot.version, version);
            assert_eq!(slot.bksv, bksv);
            assert!(slot.authenticated && slot.encryption_enabled);
        } else {
            assert_eq!(
                hdcp.heads, heads_before,
                "rejection leaves sessions untouched"
            );
        }
    }
}

#[test]
fn fuzz_vrr_gsync_oracle() {
    use nv_win_core::gpu::display::vrr_gsync::{
        VrrHeadState, NV_PDISP_RG_VRR_RELEASE_BASE, NV_PDISP_RG_VRR_STRIDE, VRR_RELEASE_TRIGGER_BIT,
    };
    let mut rng = XorShift::new(0xE0_0006);
    for _ in 0..2048 {
        let mut state = VrrHeadState::new();
        let min_hz = match rng.below(4) {
            0 => 0,
            1 => u16::MAX,
            _ => rng.u32v() as u16,
        };
        let max_hz = match rng.below(4) {
            0 => 0,
            1 => 540,
            2 => 541,
            _ => rng.u32v() as u16,
        };
        let override_us = if rng.boolean() {
            Some(rng.u32v())
        } else {
            None
        };
        let before = state;
        let status = state.configure(min_hz, max_hz, override_us);
        if min_hz == 0 || max_hz < min_hz || max_hz > 540 {
            assert_eq!(status, NvStatus::INVALID_ARGUMENT);
            assert_eq!(state, before);
        } else {
            assert_eq!(status, NvStatus::OK);
            assert!(state.enabled);
            assert_eq!(state.min_refresh_hz, min_hz);
            assert_eq!(state.max_refresh_hz, max_hz);
            assert_eq!(
                state.max_frame_delta_us,
                override_us.unwrap_or(1_000_000 / u32::from(min_hz))
            );
        }
        // can_switch oracle over random thresholds.
        state.mclk_switch_in_vblank = rng.boolean();
        let vblank = rng.u32v();
        assert_eq!(
            state.can_switch_mclk_in_vblank(vblank),
            state.mclk_switch_in_vblank && vblank >= 250
        );
        // release_frame oracle + write recording.
        let head = rng.byte();
        let mut fake = FakeMmio::new();
        let count_before = state.release_count;
        let result = state.release_frame(&mut fake, head);
        if !state.enabled || head >= 4 {
            assert_eq!(result, Err(NvStatus::STATE_IN_USE));
            assert!(fake.writes.is_empty());
            assert_eq!(state.release_count, count_before);
        } else {
            assert_eq!(result, Ok(()));
            let reg = NV_PDISP_RG_VRR_RELEASE_BASE + u32::from(head) * NV_PDISP_RG_VRR_STRIDE;
            assert_eq!(fake.writes, [(reg, VRR_RELEASE_TRIGGER_BIT)]);
            assert_eq!(state.release_count, count_before.saturating_add(1));
        }
    }
}

#[test]
fn fuzz_fan_cooler_oracle() {
    use nv_win_core::gpu::fan_cooler::{
        FanCoolerState, FanMode, NV_PMGR_TACH0, NV_THERM_PWM0, NV_THERM_PWM1, PWM1_SETTING_NEW_BIT,
    };
    let mut rng = XorShift::new(0xE0_0007);
    for _ in 0..2048 {
        let mut fan = FanCoolerState::new();
        fan.mode = match rng.below(3) {
            0 => FanMode::AutoCurve,
            1 => FanMode::ManualPercent(rng.byte()),
            _ => FanMode::ManualPercent(255),
        };
        fan.min_duty_pct = rng.byte();
        fan.max_duty_pct = rng.byte();
        fan.zero_rpm_stop_temp_c = rng.byte();
        fan.zero_rpm_start_temp_c = rng.byte();
        fan.max_temp_c = rng.byte();
        fan.fan_running = rng.boolean();
        let temp = rng.byte();
        let duty = fan.evaluate_curve(temp);
        assert!(duty <= 100, "duty={duty}");
        assert_eq!(fan.current_duty_pct, duty);
        if let FanMode::ManualPercent(pct) = fan.mode {
            assert_eq!(duty, pct.min(100));
            assert_eq!(fan.fan_running, duty > 0);
        }
        // apply_pwm_duty against scripted PWM0 reads.
        let pwm0 = match rng.below(4) {
            0 => u32::MAX,
            1 => 0,
            2 => 1 << 31,
            _ => rng.u32v(),
        };
        let mut fake = FakeMmio::new().with_reg(NV_THERM_PWM0, pwm0);
        let pct = rng.byte();
        let duty_before = fan.current_duty_pct;
        let result = fan.apply_pwm_duty(&mut fake, pct);
        if pwm0 == u32::MAX {
            assert_eq!(result, Err(NvStatus::INSUFFICIENT_RESOURCES));
            assert!(fake.writes.is_empty());
            assert_eq!(fan.current_duty_pct, duty_before);
        } else {
            assert_eq!(result, Ok(()));
            let period = pwm0 & 0x7fff_ffff;
            let effective = if period == 0 { 1000 } else { period };
            let hi = ((u64::from(effective) * u64::from(pct.min(100))) / 100) as u32;
            assert_eq!(
                fake.writes,
                [(NV_THERM_PWM1, PWM1_SETTING_NEW_BIT | (hi & 0x7fff_ffff))]
            );
            assert_eq!(fan.current_duty_pct, pct.min(100));
        }

        // Tach read oracle.
        let tach = match rng.below(4) {
            0 => u32::MAX,
            1 => 0,
            2 => 0xFF00_0000,
            _ => rng.u32v(),
        };
        let fake = FakeMmio::new().with_reg(NV_PMGR_TACH0, tach);
        let period = tach & 0x00ff_ffff;
        let want = if tach == u32::MAX {
            Err(NvStatus::INSUFFICIENT_RESOURCES)
        } else if period == 0 {
            Ok(0)
        } else {
            Ok((3_240_000_000u64 / u64::from(period)) as u32)
        };
        assert_eq!(fan.read_tach_rpm(&fake), want);
    }
}

#[test]
fn fuzz_ada_tensor_unlock_oracle() {
    use nv_win_core::gpu::ada_tensor_unlock::{
        probe_tensor_speed_select, try_unlock_tensor_speed_select, AdaUnlockStatus,
        SpeedSelectLayout, TensorFp32Rate, ARCH_ADA_LOVELACE, ARCH_AMPERE, ARCH_TURING,
        FEAT_READOUT_1_MASK, PLM_WRITE_LEVEL0_ENABLE, SS0_FULL_RATE, SS1_FULL_RATE,
    };
    fn bad(v: u32) -> bool {
        v == u32::MAX || (v & 0xfff0_0000) == 0xbad0_0000
    }
    let mut rng = XorShift::new(0xE0_0008);
    let archs = [ARCH_TURING, ARCH_AMPERE, ARCH_ADA_LOVELACE, 0, 0x11, 0x3f];
    for _ in 0..2048 {
        let arch = *rng.pick(&archs);
        let boot42 = (arch << 24) | (rng.u32v() & 0x00ff_ffff);
        let layout = SpeedSelectLayout::for_arch(arch);
        let vals: [u32; 4] = [
            match rng.below(4) {
                0 => u32::MAX,
                1 => 0xbad0_1234,
                2 => PLM_WRITE_LEVEL0_ENABLE,
                _ => rng.u32v(),
            },
            match rng.below(3) {
                0 => SS0_FULL_RATE,
                1 => u32::MAX,
                _ => rng.u32v(),
            },
            match rng.below(3) {
                0 => SS1_FULL_RATE,
                1 => 0,
                _ => rng.u32v(),
            },
            match rng.below(3) {
                0 => 0,
                1 => rng.u32v() & FEAT_READOUT_1_MASK,
                _ => rng.u32v(),
            },
        ];
        let build_fake = |writes_land: bool| {
            let mut fake = FakeMmio::new();
            if let Some(l) = layout {
                fake.set_reg(l.plm, vals[0]);
                fake.set_reg(l.ss0, vals[1]);
                fake.set_reg(l.ss1, vals[2]);
                if let Some(r) = l.readout {
                    fake.set_reg(r, vals[3]);
                }
                let _ = writes_land;
            }
            fake
        };
        let fake = build_fake(true);
        let probe = probe_tensor_speed_select(boot42, &fake);
        match layout {
            None => {
                assert_eq!(probe.arch, arch);
                assert_eq!(probe.rate, TensorFp32Rate::Unknown);
                assert_eq!(
                    (probe.plm, probe.ss0, probe.ss1, probe.readout),
                    (0, 0, 0, 0)
                );
            }
            Some(l) => {
                assert_eq!(probe.plm, vals[0]);
                assert_eq!(probe.ss0, vals[1]);
                assert_eq!(probe.ss1, vals[2]);
                assert_eq!(probe.readout, if l.readout.is_some() { vals[3] } else { 0 });
                let want_rate = if bad(vals[0]) || bad(vals[1]) || bad(vals[2]) {
                    TensorFp32Rate::Unknown
                } else {
                    let full = if l.readout.is_some() && !bad(vals[3]) {
                        vals[3] & FEAT_READOUT_1_MASK == 0
                    } else {
                        vals[1] == SS0_FULL_RATE && vals[2] == SS1_FULL_RATE
                    };
                    if full {
                        TensorFp32Rate::Full
                    } else {
                        TensorFp32Rate::Half
                    }
                };
                assert_eq!(probe.rate, want_rate, "ada vals={vals:?}");
            }
        }
        // Unlock oracle (fake stores writes, so read-after-write is exact).
        let mut fake = build_fake(true);
        let status = try_unlock_tensor_speed_select(boot42, &mut fake);
        match layout {
            None => assert_eq!(status, AdaUnlockStatus::UnsupportedArch { arch }),
            Some(_) => match probe.rate {
                TensorFp32Rate::Unknown => assert_eq!(status, AdaUnlockStatus::BusError),
                TensorFp32Rate::Full => assert_eq!(status, AdaUnlockStatus::AlreadyUnlocked),
                TensorFp32Rate::Half => {
                    if probe.plm & PLM_WRITE_LEVEL0_ENABLE == 0 {
                        assert_eq!(status, AdaUnlockStatus::PlmLocked { plm: probe.plm });
                        assert!(fake.writes.is_empty());
                    } else {
                        assert_eq!(
                            status,
                            AdaUnlockStatus::Unlocked {
                                ss0_before: vals[1],
                                ss0_after: SS0_FULL_RATE,
                                ss1_before: vals[2],
                                ss1_after: SS1_FULL_RATE,
                            }
                        );
                    }
                }
            },
        }
    }
}

// ---------------------------------------------------------------------
// evo_window + gsp_split_turing + nvlink + ofa_nvjpg
// ---------------------------------------------------------------------

#[test]
fn fuzz_evo_window_encoders() {
    use nv_win_core::gpu::display::evo_window::{
        encode_window_flip_blackwell, encode_window_flip_pre_blackwell, EncodeError, XrgbSurface,
        CA7E_APERTURE_IOVA, CA7E_APERTURE_PHYSICAL_NVM, CA7E_APERTURE_PHYSICAL_PCI,
        CA7E_APERTURE_PHYSICAL_PCI_COHERENT,
    };
    fn hdr(method: u32) -> u32 {
        (1 << 18) | (method & 0xfffc)
    }
    let mut rng = XorShift::new(0xE0_0009);
    let dim = |rng: &mut XorShift| match rng.below(5) {
        0 => 0,
        1 => 1,
        2 => 1920,
        3 => 0x7fff,
        _ => rng.u32v() as u16,
    };
    for _ in 0..2048 {
        let surface = XrgbSurface {
            width: dim(&mut rng),
            height: dim(&mut rng),
            crop_width: dim(&mut rng),
            crop_height: dim(&mut rng),
            output_width: dim(&mut rng),
            output_height: dim(&mut rng),
            pitch_bytes: match rng.below(4) {
                0 => 0,
                1 => 7680,
                2 => rng.u32v(),
                _ => (rng.u32v() & !0x3f) | 0x40,
            },
            control: rng.u32v(),
            update_flags: rng.u32v(),
        };
        let out_len = rng.below(26);
        let mut out = vec![0xdead_beefu32; out_len];
        let before = out.clone();
        let pre = encode_window_flip_pre_blackwell(
            &mut out,
            &surface,
            rng.u32v(),
            match rng.below(3) {
                0 => 0x2_1234_5600,
                1 => rng.next_u64(),
                _ => (rng.next_u64() & 0xff) << 40,
            },
        );
        match pre {
            Err(EncodeError::BufferTooSmall) => {
                assert!(out_len < 20);
                assert_eq!(out, before, "short buffer must stay untouched");
            }
            Err(_) => assert_eq!(out, before, "rejected encode must not write"),
            Ok(n) => {
                assert_eq!(n, 20);
                assert!(out_len >= 20);
                for i in (0..20).step_by(2) {
                    assert_ne!(out[i] & (1 << 18), 0, "method header bit18 at {i}");
                }
                assert_eq!(out[0], hdr(0x0308));
                assert_eq!(out[1], surface.control);
                assert_eq!(
                    out[3],
                    (u32::from(surface.height) << 16) | u32::from(surface.width)
                );
                assert_eq!(
                    out[5],
                    (u32::from(surface.crop_height) << 16) | u32::from(surface.crop_width)
                );
                assert_eq!(
                    out[7],
                    (u32::from(surface.output_height) << 16) | u32::from(surface.output_width)
                );
                assert_eq!(out[11], 0xe6);
                assert_eq!(out[13], surface.pitch_bytes >> 6);
                assert_eq!(out[19], surface.update_flags);
                // Deterministic replay into a fresh buffer.
                let mut out2 = vec![0u32; out_len];
                let replay = encode_window_flip_pre_blackwell(
                    &mut out2,
                    &surface,
                    out[15],
                    u64::from(out[17]) << 8,
                );
                assert!(replay.is_ok());
                assert_eq!(&out2[..20], &out[..20]);
            }
        }

        let aperture = *rng.pick(&[
            CA7E_APERTURE_IOVA,
            CA7E_APERTURE_PHYSICAL_NVM,
            CA7E_APERTURE_PHYSICAL_PCI,
            CA7E_APERTURE_PHYSICAL_PCI_COHERENT,
            1,
            2,
            0x10,
            u32::MAX,
        ]);
        let address = match rng.below(3) {
            0 => 0x2_1234_5600,
            1 => 0,
            _ => rng.next_u64(),
        };
        let mut out = vec![0xdead_beefu32; out_len];
        let before = out.clone();
        let bw = encode_window_flip_blackwell(&mut out, &surface, address, aperture);
        match bw {
            Err(EncodeError::BufferTooSmall) => {
                assert!(out_len < 20);
                assert_eq!(out, before);
            }
            Err(_) => assert_eq!(out, before),
            Ok(n) => {
                assert_eq!(n, 20);
                assert_eq!(out[14], hdr(0x0658));
                assert_eq!(out[15], (address >> 32) as u32);
                assert_eq!(out[16], hdr(0x0670));
                assert_eq!(out[17], (address as u32 & !0xf) | aperture | 1);
                assert_eq!(out[13], surface.pitch_bytes >> 6);
            }
        }
    }
}

#[test]
fn fuzz_gsp_split_turing_oracle() {
    use nv_win_core::gpu::gsp_split_turing::{engine_exposed, stubbed_without_runlist};
    fn oracle_exposed(caps: &[u32; 3], stubbed: u32, t: u32) -> bool {
        if t >= 96 || t == 0x26 {
            return false;
        }
        if (9..19).contains(&t) && (stubbed >> (t - 9)) & 1 != 0 {
            return false;
        }
        let word = caps[(t / 32) as usize];
        (word >> (t % 32)) & 1 != 0
    }
    fn oracle_stubbed(stubbed: u32, caps: &[u32; 3], runlist: u64) -> u32 {
        let mut m = stubbed;
        for i in 0..10u32 {
            let t = 9 + i;
            if (caps[0] >> t) & 1 != 0 && (runlist >> t) & 1 == 0 {
                m |= 1 << i;
            }
        }
        m
    }
    let mut rng = XorShift::new(0xE0_0010);
    for _ in 0..4096 {
        let caps = [rng.u32v(), rng.u32v(), rng.u32v()];
        let stubbed = rng.u32v();
        let t = match rng.below(4) {
            0 => rng.u32v() % 128,
            1 => u32::MAX,
            _ => rng.u32v(),
        };
        assert_eq!(
            engine_exposed(&caps, stubbed, t),
            oracle_exposed(&caps, stubbed, t),
            "gsp_split_turing t={t} caps={caps:?} stubbed={stubbed:#x}"
        );
        let runlist = rng.next_u64();
        assert_eq!(
            stubbed_without_runlist(stubbed, &caps, runlist),
            oracle_stubbed(stubbed, &caps, runlist)
        );
        // Engines added by stubbed_without_runlist are never exposed.
        let m = stubbed_without_runlist(stubbed, &caps, runlist);
        for i in 0..10u32 {
            let t = 9 + i;
            if (runlist >> t) & 1 == 0 && (caps[0] >> t) & 1 != 0 {
                assert!(!engine_exposed(&caps, m, t));
            }
        }
    }
}

#[test]
fn fuzz_nvlink_encode_caps_oracle() {
    use nv_win_core::gpu::nvlink::{encode_caps, NvlinkProfile, NvlinkVersion, CAPS_PARAMS_BYTES};
    let versions = [
        NvlinkVersion::None,
        NvlinkVersion::V1_0,
        NvlinkVersion::V2_0,
        NvlinkVersion::V2_2,
        NvlinkVersion::V3_0,
        NvlinkVersion::V3_1,
        NvlinkVersion::V4_0,
        NvlinkVersion::V5_0,
    ];
    fn oracle_tbl(version: NvlinkVersion, enabled: bool) -> u32 {
        let mut lo: u32 = match version {
            NvlinkVersion::None => return 0,
            NvlinkVersion::V1_0 => 0x0f,
            _ => 0x1f,
        };
        // Power-state byte per open-gpu-kernel-modules
        // common_nvlinkapi.c global-caps switch (see gpu/nvlink.rs).
        let mut hi: u32 = match version {
            NvlinkVersion::None => 0,
            NvlinkVersion::V1_0 | NvlinkVersion::V2_0 => 0x01,
            NvlinkVersion::V2_2 | NvlinkVersion::V3_0 | NvlinkVersion::V3_1 => 0x05,
            NvlinkVersion::V4_0 => 0x03,
            NvlinkVersion::V5_0 => 0x07,
        };
        if enabled {
            hi |= 0x10;
        }
        lo |= hi << 8;
        lo
    }
    let mut rng = XorShift::new(0xE0_0011);
    for version in versions {
        for enabled in [false, true] {
            assert_eq!(
                NvlinkProfile::caps_tbl_for_version(version, enabled),
                oracle_tbl(version, enabled),
                "nvlink version={version:?} enabled={enabled}"
            );
        }
    }
    for family in FAMILIES {
        let profile = NvlinkProfile::for_family(family);
        assert_eq!(
            profile.caps_tbl,
            NvlinkProfile::caps_tbl_for_version(profile.version, true),
            "family={family:?}"
        );
        if profile.version == NvlinkVersion::None {
            assert_eq!(profile.max_links, 0);
        }
    }
    for _ in 0..1024 {
        let version = *rng.pick(&versions);
        let profile = NvlinkProfile {
            version,
            max_links: rng.byte(),
            caps_tbl: rng.u32v(),
        };
        let discovered = match rng.below(3) {
            0 => 0,
            _ => rng.next_u64(),
        };
        let enabled = match rng.below(3) {
            0 => 0,
            _ => rng.next_u64(),
        };
        let out_len = rng.below(80);
        let mut out = vec![0xEEu8; out_len];
        let status = encode_caps(profile, discovered, enabled, &mut out);
        if out_len < CAPS_PARAMS_BYTES {
            assert_eq!(status, NvStatus::INVALID_ARGUMENT);
            assert!(
                out.iter().all(|b| *b == 0xEE),
                "short encode must not write"
            );
            continue;
        }
        assert_eq!(status, NvStatus::OK);
        // encode_caps zeroes the whole destination buffer first.
        assert!(out[CAPS_PARAMS_BYTES..].iter().all(|b| *b == 0));
        let word =
            |off: usize| u32::from_le_bytes([out[off], out[off + 1], out[off + 2], out[off + 3]]);
        let qword = |off: usize| {
            u64::from_le_bytes([
                out[off],
                out[off + 1],
                out[off + 2],
                out[off + 3],
                out[off + 4],
                out[off + 5],
                out[off + 6],
                out[off + 7],
            ])
        };
        assert_eq!(word(0x00), profile.caps_tbl);
        let ver = u32::from(version as u8);
        assert_eq!(word(0x04), ver | ver << 8 | ver << 16 | ver << 24);
        assert_eq!(word(0x08), discovered as u32);
        assert_eq!(word(0x0c), enabled as u32);
        if discovered != 0 {
            assert_eq!(word(0x10), 1);
            assert_eq!(qword(0x18), discovered);
        } else {
            assert_eq!(word(0x10), 0);
        }
        if enabled != 0 {
            assert_eq!(word(0x20), 1);
            assert_eq!(qword(0x28), enabled);
        } else {
            assert_eq!(word(0x20), 0);
        }
    }
}

#[test]
fn fuzz_ofa_nvjpg_oracle() {
    use nv_win_core::gpu::ofa_nvjpg::{
        MediaAccelState, FALCON_IDLESTATE_OFF, FALCON_SCTL_LSMODE, FALCON_SCTL_OFF,
        NV_POFA_FALCON_BASE,
    };
    let mut rng = XorShift::new(0xE0_0012);
    for _ in 0..2048 {
        let mut state = MediaAccelState::new();
        state.ofa_enabled = rng.boolean();
        state.nvjpg_instance_mask = rng.byte();
        state.ofa_active_contexts = u32::MAX - rng.below(3) as u32;
        state.nvjpg_active_contexts = u32::MAX - rng.below(3) as u32;
        let sctl = match rng.below(4) {
            0 => u32::MAX,
            _ => rng.u32v(),
        };
        let idle = match rng.below(4) {
            0 => u32::MAX,
            1 => 0,
            _ => rng.u32v(),
        };
        let fake = FakeMmio::new()
            .with_reg(NV_POFA_FALCON_BASE + FALCON_SCTL_OFF, sctl)
            .with_reg(NV_POFA_FALCON_BASE + FALCON_IDLESTATE_OFF, idle);
        let result = state.probe_hw(&fake);
        if !state.ofa_enabled {
            assert_eq!(result, Ok(()));
            assert!(!state.ofa_ls_ready);
        } else if sctl == u32::MAX || idle == u32::MAX {
            assert_eq!(result, Err(NvStatus::INSUFFICIENT_RESOURCES));
            assert!(!state.ofa_ls_ready);
        } else {
            assert_eq!(result, Ok(()));
            assert_eq!(
                state.ofa_ls_ready,
                (sctl & FALCON_SCTL_LSMODE) != 0 && idle == 0
            );
        }
        let ofa_before = state.ofa_active_contexts;
        let ofa_status = state.construct_ofa_context();
        if state.ofa_enabled {
            assert_eq!(ofa_status, NvStatus::OK);
            assert_eq!(state.ofa_active_contexts, ofa_before.saturating_add(1));
        } else {
            assert_eq!(ofa_status, NvStatus::NOT_SUPPORTED);
            assert_eq!(state.ofa_active_contexts, ofa_before);
        }
        let instance = rng.byte();
        let nvjpg_before = state.nvjpg_active_contexts;
        let mask = state.nvjpg_instance_mask;
        let status = state.construct_nvjpg_context(instance);
        if instance >= 8 || (mask & (1u8 << instance)) == 0 {
            assert_eq!(
                status,
                NvStatus::NOT_SUPPORTED,
                "ofa_nvjpg instance={instance}"
            );
            assert_eq!(state.nvjpg_active_contexts, nvjpg_before);
        } else {
            assert_eq!(status, NvStatus::OK);
            assert_eq!(state.nvjpg_active_contexts, nvjpg_before.saturating_add(1));
        }
    }
}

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

// ---------------------------------------------------------------------
// ga10x_gfw + ga10x_falcon_ctl + ga10x_hs_falcon
// ---------------------------------------------------------------------

#[test]
fn fuzz_ga10x_gfw_oracle() {
    use nv_win_core::gpu::ga10x_falcon_ctl::GSP;
    use nv_win_core::gpu::ga10x_gfw::{
        check_frts_result, gfw_boot_complete, wpr2_up, GfwError, GC6_PLM, GFW_BOOT,
        VBIOS_SCRATCH_0E, WPR2_ADDR_HI, WPR2_ADDR_LO,
    };
    fn val(reg: u32) -> u32 {
        (reg >> 4) & 0x0fff_ffff
    }
    let mut rng = XorShift::new(0xE0_0018);
    for _ in 0..2048 {
        let cpuctl = match rng.below(3) {
            0 => 1 << 4,
            1 => 0,
            _ => rng.u32v(),
        };
        let plm = rng.u32v();
        let gfw = rng.u32v();
        let scratch = rng.u32v();
        let lo = rng.u32v();
        let hi = rng.u32v();
        let fake = FakeMmio::new()
            .with_reg(GSP.base + 0x100, cpuctl)
            .with_reg(GC6_PLM, plm)
            .with_reg(GFW_BOOT, gfw)
            .with_reg(VBIOS_SCRATCH_0E, scratch)
            .with_reg(WPR2_ADDR_LO, lo)
            .with_reg(WPR2_ADDR_HI, hi);
        assert_eq!(wpr2_up(&fake), val(hi) != 0, "ga10x_gfw wpr2_up");

        let limit = rng.below(4) as u32;
        let halted = limit > 0 && (cpuctl & (1 << 4)) != 0;
        let progress = gfw & 0xff;
        let want = if !halted {
            Err(GfwError::HaltTimeout)
        } else if plm & 1 == 0 {
            Err(GfwError::PlmNotLowered)
        } else if progress != 0xff {
            Err(GfwError::NotComplete(progress))
        } else {
            Ok(())
        };
        assert_eq!(
            gfw_boot_complete(&fake, limit),
            want,
            "ga10x_gfw boot limit={limit}"
        );

        let frts_offset = match rng.below(4) {
            0 => u64::from(val(lo)) << 12,
            1 => u64::MAX,
            _ => rng.next_u64(),
        };
        let err = scratch >> 16;
        let want = if err != 0 {
            Err(GfwError::FrtsErrCode(err))
        } else if val(hi) == 0 {
            Err(GfwError::Wpr2NotUp)
        } else if u64::from(val(lo)) != frts_offset >> 12 {
            Err(GfwError::Wpr2LoMismatch { lo_val: val(lo) })
        } else {
            Ok(())
        };
        assert_eq!(
            check_frts_result(&fake, frts_offset),
            want,
            "ga10x_gfw frts"
        );
    }
}

#[test]
fn fuzz_ga10x_falcon_ctl_oracle() {
    use core::cell::Cell;
    use nv_win_core::gpu::ga10x_falcon_ctl::{
        reset, reset_into_riscv, riscv_active, riscv_enabled, switch_to_falcon, wait_riscv_halt,
        wait_scrub_done, CtlError, FalconBlock, GSP, SEC2,
    };
    const HWCFG2_OFF: u32 = 0xf4;
    const RISCV_CPUCTL_OFF: u32 = 0x388;
    const BCR_OFF: u32 = 0x668;
    struct CtlFake {
        block: FalconBlock,
        hwcfg2: u32,
        riscv_cpuctl: u32,
        bcr: Cell<u32>,
        boot0: u32,
        writes: Vec<(u32, u32)>,
    }
    impl MmioAccess for CtlFake {
        fn read32(&self, offset: u32) -> u32 {
            if offset == self.block.base + HWCFG2_OFF {
                return self.hwcfg2;
            }
            if offset == self.block.riscv_base + RISCV_CPUCTL_OFF {
                return self.riscv_cpuctl;
            }
            if offset == self.block.riscv_base + BCR_OFF {
                return self.bcr.get();
            }
            if offset == 0 {
                return self.boot0;
            }
            0
        }
        fn write32(&mut self, offset: u32, value: u32) {
            self.writes.push((offset, value));
            if offset == self.block.riscv_base + BCR_OFF {
                // Hardware: selecting the falcon core raises BCR.VALID.
                self.bcr.set(if value == 0 { 1 } else { value });
            }
        }
    }
    let mut rng = XorShift::new(0xE0_0019);
    for _ in 0..2048 {
        let block = if rng.boolean() { GSP } else { SEC2 };
        let hwcfg2 = rng.u32v();
        let riscv_cpuctl = rng.u32v();
        let bcr_init = rng.u32v();
        let boot0 = rng.u32v();
        let limit = rng.below(4) as u32;
        let make = || CtlFake {
            block,
            hwcfg2,
            riscv_cpuctl,
            bcr: Cell::new(bcr_init),
            boot0,
            writes: Vec::new(),
        };
        let scrub_done = hwcfg2 & (1 << 12) == 0;
        let can_poll = limit > 0;

        let fake = make();
        assert_eq!(riscv_enabled(&fake, block), hwcfg2 & (1 << 10) != 0);
        assert_eq!(riscv_active(&fake, block), riscv_cpuctl & (1 << 7) != 0);
        assert_eq!(
            wait_scrub_done(&fake, block, limit),
            if can_poll && scrub_done {
                Ok(())
            } else {
                Err(CtlError::ScrubTimeout)
            },
            "ga10x_falcon_ctl scrub limit={limit} hwcfg2={hwcfg2:#x}"
        );
        assert_eq!(
            wait_riscv_halt(&fake, block, limit),
            if can_poll && (riscv_cpuctl & (1 << 4)) != 0 {
                Ok(())
            } else {
                Err(CtlError::HaltTimeout)
            }
        );

        // switch_to_falcon oracle.
        let riscv_sel = hwcfg2 & (1 << 10) != 0 && (bcr_init & (1 << 4)) != 0;
        let mut fake = make();
        let result = switch_to_falcon(&mut fake, block, limit);
        if !riscv_sel {
            assert_eq!(result, Ok(()));
            assert!(!fake
                .writes
                .iter()
                .any(|w| w.0 == block.riscv_base + BCR_OFF));
        } else if can_poll {
            assert_eq!(result, Ok(()));
            assert!(fake.writes.contains(&(block.riscv_base + BCR_OFF, 0)));
        } else {
            assert_eq!(result, Err(CtlError::SwitchTimeout));
        }

        // reset_into_riscv: scrub failure skips the BCR program.
        let mut fake = make();
        let result = reset_into_riscv(&mut fake, block, limit);
        if can_poll && scrub_done {
            assert_eq!(result, Ok(()));
            assert_eq!(
                fake.writes.last(),
                Some(&(block.riscv_base + BCR_OFF, 0x111))
            );
        } else {
            assert_eq!(result, Err(CtlError::ScrubTimeout));
            assert!(!fake
                .writes
                .iter()
                .any(|w| w.0 == block.riscv_base + BCR_OFF));
        }

        // reset: scrub -> switch -> FALCON_RM(boot0) tail.
        let mut fake = make();
        let result = reset(&mut fake, block, limit);
        let switch_would_fail = riscv_sel && !can_poll;
        if !(can_poll && scrub_done) {
            assert_eq!(
                result,
                Err(CtlError::ScrubTimeout),
                "ga10x_falcon_ctl reset scrub"
            );
        } else if switch_would_fail {
            assert_eq!(result, Err(CtlError::SwitchTimeout));
        } else {
            assert_eq!(result, Ok(()));
            assert_eq!(fake.writes.last(), Some(&(block.base + 0x84, boot0)));
        }
    }
}

#[test]
fn fuzz_ga10x_hs_falcon_oracle() {
    use nv_win_core::gpu::ga10x_hs_falcon::{
        dma_cmd, load_hs_ucode, start_cpu, wait_for_halt, HsError, HsUcode, CPUCTL_ALIAS_EN,
        FALCON2_BROM_CURR_UCODE_ID, FALCON2_BROM_ENGIDMASK, FALCON2_BROM_PARAADDR0,
        FALCON2_MOD_SEL, FALCON_BOOTVEC, FALCON_CPUCTL, FALCON_CPUCTL_ALIAS, FALCON_DMATRFCMD,
        FALCON_MAILBOX0,
    };
    for imem in [false, true] {
        for tag in [false, true] {
            let mut want = 6 << 8;
            if imem {
                want |= (1 << 4) | (1 << 2);
            }
            if tag {
                want |= 1 << 16;
            }
            assert_eq!(dma_cmd(imem, tag), want);
        }
    }
    let mut rng = XorShift::new(0xE0_0020);
    let base = 0x2000u32;
    let fbif = 0x1000u32;
    let riscv = 0x3000u32;
    for _ in 0..1024 {
        let ucode = HsUcode {
            imem_pa: rng.u32v(),
            imem_va: match rng.below(3) {
                0 => 0,
                1 => 0x100,
                _ => rng.u32v(),
            },
            imem_size: match rng.below(5) {
                0 => 0,
                1 => 1,
                2 => 255,
                3 => 256,
                _ => 512,
            },
            code_offset: rng.u32v() % 0x1000,
            dmem_pa: rng.u32v(),
            dmem_va: if rng.boolean() {
                Some(rng.u32v())
            } else {
                None
            },
            dmem_size: match rng.below(4) {
                0 => 0,
                1 => 256,
                _ => 511,
            },
            data_offset: rng.u32v() % 0x1000,
            hs_sig_dmem_addr: rng.u32v(),
            engine_id_mask: rng.u32v(),
            ucode_id: rng.u32v(),
        };
        let phys = match rng.below(3) {
            0 => 0x10_0000,
            1 => 0x1000,
            _ => rng.next_u64() & 0xffff_ffff,
        };
        let cmd_read = match rng.below(4) {
            0 => 2, // idle, not full: polls pass
            1 => 0, // not full, never idle: final poll fails
            2 => 1, // full: first poll fails
            _ => rng.u32v() & !3 | 2,
        };
        let limit = rng.below(4) as u32 + 1;
        let mb0 = if rng.boolean() {
            Some(rng.u32v())
        } else {
            None
        };
        let mb1 = if rng.boolean() {
            Some(rng.u32v())
        } else {
            None
        };
        let mut fake = FakeMmio::new().with_forced(base + FALCON_DMATRFCMD, cmd_read);
        let result = load_hs_ucode(&mut fake, base, fbif, riscv, phys, &ucode, mb0, mb1, limit);
        let want_ok = cmd_read & 0b11 == 0b10;
        if want_ok {
            assert_eq!(
                result,
                Ok(()),
                "ga10x_hs_falcon load cmd_read={cmd_read:#x}"
            );
            assert_eq!(
                fake.wrote(riscv + FALCON2_BROM_PARAADDR0),
                Some(ucode.hs_sig_dmem_addr)
            );
            assert_eq!(
                fake.wrote(riscv + FALCON2_BROM_ENGIDMASK),
                Some(ucode.engine_id_mask)
            );
            assert_eq!(
                fake.wrote(riscv + FALCON2_BROM_CURR_UCODE_ID),
                Some(ucode.ucode_id & 0xff)
            );
            assert_eq!(fake.wrote(riscv + FALCON2_MOD_SEL), Some(1));
            assert_eq!(fake.wrote(base + FALCON_BOOTVEC), Some(ucode.imem_va));
            if let Some(v) = mb0 {
                assert_eq!(fake.wrote(base + FALCON_MAILBOX0), Some(v));
            }
        } else {
            assert_eq!(
                result,
                Err(HsError::DmaTimeout),
                "ga10x_hs_falcon cmd_read={cmd_read:#x}"
            );
        }
        // limit=0 always times out on the first DMA poll, after the
        // FBIF/DMACTL/transcfg setup writes -- and never panics.
        let mut fake0 = FakeMmio::new().with_forced(base + FALCON_DMATRFCMD, 2);
        assert_eq!(
            load_hs_ucode(&mut fake0, base, fbif, riscv, phys, &ucode, mb0, mb1, 0),
            Err(HsError::DmaTimeout)
        );
    }
    // Regression: imem_va larger than phys+code_offset underflowed u64
    // subtraction (debug panic). Must complete with the idle fake.
    let hostile = HsUcode {
        imem_size: 256,
        dmem_size: 256,
        imem_va: 0xffff_f000,
        dmem_va: Some(0xffff_0000),
        code_offset: 0,
        data_offset: 0,
        ..Default::default()
    };
    let mut fake = FakeMmio::new().with_forced(base + FALCON_DMATRFCMD, 2);
    assert_eq!(
        load_hs_ucode(&mut fake, base, fbif, riscv, 0x1000, &hostile, None, None, 4),
        Ok(())
    );

    for _ in 0..512 {
        let cpuctl = rng.u32v();
        let limit = rng.below(4) as u32;
        let fake = FakeMmio::new().with_reg(base + FALCON_CPUCTL, cpuctl);
        assert_eq!(
            wait_for_halt(&fake, base, limit),
            if limit > 0 && (cpuctl & (1 << 4)) != 0 {
                Ok(())
            } else {
                Err(HsError::HaltTimeout)
            }
        );
        let mut fake = FakeMmio::new().with_reg(base + FALCON_CPUCTL, cpuctl);
        start_cpu(&mut fake, base);
        if cpuctl & CPUCTL_ALIAS_EN != 0 {
            assert_eq!(fake.writes, [(base + FALCON_CPUCTL_ALIAS, 2)]);
        } else {
            assert_eq!(fake.writes, [(base + FALCON_CPUCTL, 2)]);
        }
    }
}

// ---------------------------------------------------------------------
// ga10x_boot + ga10x_wpr_meta
// ---------------------------------------------------------------------

#[test]
fn fuzz_ga10x_boot_oracle() {
    use nv_win_core::gpu::ga10x_boot::{
        booter_unload, bootstrap, run_frts, run_fwsec_sb, BootError, BootPlan, StagedUcode,
    };
    use nv_win_core::gpu::ga10x_falcon_ctl::{GSP, SEC2};
    use nv_win_core::gpu::ga10x_gfw::{VBIOS_SCRATCH_0E, WPR2_ADDR_HI, WPR2_ADDR_LO};
    use nv_win_core::gpu::ga10x_hs_falcon::HsUcode;

    struct Script {
        hi_val: u32,
        lo_val: u32,
        frts_err: u32,
        sb_err: u32,
        booter_result: u32,
        gsp_mb0: u32,
        riscv_active: bool,
    }
    fn fake_for(s: &Script) -> FakeMmio {
        let mut fake = FakeMmio::new();
        for block in [GSP, SEC2] {
            fake.set_reg(block.base + 0x118, 2); // DMATRFCMD idle
            fake.forced.push((block.base + 0x118, 2));
            fake.forced.push((block.base + 0x100, 1 << 4)); // CPUCTL halted
        }
        fake.forced.push((SEC2.base + 0x40, s.booter_result));
        fake.forced.push((GSP.base + 0x40, s.gsp_mb0));
        fake.set_reg(
            GSP.riscv_base + 0x388,
            if s.riscv_active { 1 << 7 } else { 0 },
        );
        fake.set_reg(WPR2_ADDR_HI, s.hi_val << 4);
        fake.set_reg(WPR2_ADDR_LO, s.lo_val << 4);
        fake.set_reg(VBIOS_SCRATCH_0E, s.frts_err << 16);
        fake.set_reg(0x1454, s.sb_err);
        fake
    }
    fn staged(rng: &mut XorShift, phys: u64) -> StagedUcode {
        StagedUcode {
            ucode: HsUcode {
                imem_size: 256,
                dmem_size: 256,
                data_offset: 0x800,
                imem_va: match rng.below(3) {
                    0 => 0x100,
                    1 => 0,
                    _ => rng.u32v(),
                },
                code_offset: 0x300,
                ucode_id: rng.u32v(),
                ..Default::default()
            },
            phys,
        }
    }
    let mut rng = XorShift::new(0xE0_0021);
    for _ in 0..1024 {
        let script = Script {
            hi_val: match rng.below(3) {
                0 => 0,
                _ => rng.u32v() & 0x0fff_ffff,
            },
            lo_val: rng.u32v() & 0x0fff_ffff,
            frts_err: rng.below(4) as u32,
            sb_err: rng.below(4) as u32,
            booter_result: match rng.below(3) {
                0 => 0,
                _ => rng.u32v(),
            },
            gsp_mb0: match rng.below(3) {
                0 => 0x8000_0000,
                1 => 0,
                _ => rng.u32v(),
            },
            riscv_active: rng.boolean(),
        };
        let frts_offset = u64::from(script.lo_val) << 12;
        let fwsec_phys = rng.next_u64() & 0xffff_ffff;
        let fwsec = staged(&mut rng, fwsec_phys);

        // run_frts oracle (limit>=1 reaches the FRTS checks).
        let mut fake = fake_for(&script);
        let frts_result = run_frts(&mut fake, &fwsec, frts_offset, 2);
        let want_frts = if script.frts_err != 0 {
            Err(BootError::Frts(
                nv_win_core::gpu::ga10x_gfw::GfwError::FrtsErrCode(script.frts_err),
            ))
        } else if script.hi_val == 0 {
            Err(BootError::Frts(
                nv_win_core::gpu::ga10x_gfw::GfwError::Wpr2NotUp,
            ))
        } else {
            Ok(())
        };
        assert_eq!(frts_result, want_frts, "ga10x_boot run_frts");
        let mut fake0 = fake_for(&script);
        assert!(run_frts(&mut fake0, &fwsec, frts_offset, 0).is_err());

        // run_fwsec_sb oracle.
        let mut fake = fake_for(&script);
        let want_sb = if script.sb_err & 0xffff != 0 {
            Err(BootError::BooterFailed(script.sb_err & 0xffff))
        } else {
            Ok(())
        };
        assert_eq!(
            run_fwsec_sb(&mut fake, &fwsec, 2),
            want_sb,
            "ga10x_boot run_fwsec_sb"
        );

        // booter_unload oracle.
        let mut fake = fake_for(&script);
        let unload = booter_unload(&mut fake, &fwsec, 2);
        if script.hi_val == 0 {
            assert_eq!(unload, Ok(()));
            assert!(
                fake.writes.is_empty(),
                "ga10x_boot unload early-out writes nothing"
            );
        } else {
            assert_eq!(unload, Err(BootError::BooterFailed(0xffff_fff0)));
        }

        // bootstrap oracle + determinism.
        let frts_size = match rng.below(3) {
            0 => 0,
            _ => 0x10_0000,
        };
        let has_fwsec = rng.boolean();
        let booter_phys = rng.next_u64() & 0xffff_ffff;
        let staged_booter = staged(&mut rng, booter_phys);
        let plan = BootPlan {
            fwsec: if has_fwsec { Some(fwsec) } else { None },
            frts_offset,
            frts_size,
            booter_load: staged_booter,
            wpr_meta_phys: rng.next_u64(),
            libos_args_phys: rng.next_u64(),
            riscv_app_version: rng.u32v(),
            poll_limit: 2,
        };
        let want_boot = if frts_size > 0 && !has_fwsec {
            Err(BootError::MissingFwsec)
        } else if frts_size > 0 && script.frts_err != 0 {
            Err(BootError::Frts(
                nv_win_core::gpu::ga10x_gfw::GfwError::FrtsErrCode(script.frts_err),
            ))
        } else if frts_size > 0 && script.hi_val == 0 {
            Err(BootError::Frts(
                nv_win_core::gpu::ga10x_gfw::GfwError::Wpr2NotUp,
            ))
        } else if script.booter_result != 0 {
            Err(BootError::BooterFailed(script.booter_result))
        } else if script.riscv_active || (script.gsp_mb0 & 0x8000_0000) != 0 {
            Ok(())
        } else {
            Err(BootError::GspNotStarted)
        };
        let mut fake = fake_for(&script);
        let got = bootstrap(&mut fake, &plan);
        assert_eq!(got, want_boot, "ga10x_boot bootstrap");
        if want_boot == Err(BootError::MissingFwsec) {
            assert!(fake.writes.is_empty(), "missing fwsec fails before MMIO");
        }
        let mut fake2 = fake_for(&script);
        assert_eq!(bootstrap(&mut fake2, &plan), got);
        assert_eq!(
            fake.writes, fake2.writes,
            "ga10x_boot bootstrap replay writes"
        );
        // poll_limit=0 fails closed at the first scrub wait.
        let mut plan0 = plan;
        plan0.poll_limit = 0;
        let mut fake0 = fake_for(&script);
        assert!(bootstrap(&mut fake0, &plan0).is_err());
    }
}

#[test]
fn fuzz_ga10x_wpr_meta_oracle() {
    use nv_win_core::gpu::ga10x_wpr_meta::{
        align_down, align_up, clamp_heap_to_prescrubbed, compute_layout, frts_offset, fw_heap_size,
        fw_heap_size_r570, read_hw_fb_inputs, HwFbInputs, HwInputError, LayoutError, LayoutInputs,
        WprMetaV1, PRAMIN_SIZE, REG_FUSE_STATUS_OPT_DISPLAY, REG_MMU_LOCK_ADDR_HI,
        REG_MMU_LOCK_ADDR_LO, REG_MMU_LOCK_ADDR_LO_PLM, REG_PDISP_VGA_WORKSPACE_BASE,
        REG_USABLE_FB_SIZE_IN_MB, WPR_ALIGNMENT, WPR_META_SIZE,
    };
    const MIB: u64 = 1 << 20;
    let mut rng = XorShift::new(0xE0_0022);
    // align_up/down oracles incl. powers of two, 0-area edges (a>=1)
    // and u64::MAX (regression: naive v+a-1 overflow-panics in debug).
    for _ in 0..4096 {
        let v = match rng.below(5) {
            0 => u64::MAX,
            1 => 0,
            2 => u64::MAX - 1,
            3 => 1,
            _ => rng.next_u64(),
        };
        let a = match rng.below(6) {
            0 => 1,
            1 => 0x1000,
            2 => MIB,
            3 => WPR_ALIGNMENT,
            4 => 1u64 << 63,
            _ => rng.next_u64() | 1,
        };
        assert_eq!(
            align_up(v, a),
            v.saturating_add(a - 1) & !(a - 1),
            "align_up v={v:#x} a={a:#x}"
        );
        assert_eq!(align_down(v, a), v & !(a - 1));
        if a.is_power_of_two() && v < u64::MAX - a {
            assert_eq!(align_up(v, a) % a, 0);
            assert!(align_up(v, a) >= v);
            assert_eq!(align_down(v, a) % a, 0);
            assert!(align_down(v, a) <= v);
        }
    }
    // Heap sizing: floors, known r570 point, monotonicity.
    assert_eq!(fw_heap_size_r570(8 << 30), 127 * MIB);
    let mut samples: Vec<u64> = (0..64)
        .map(|_| match rng.below(3) {
            0 => rng.next_u64() % (32 << 30),
            1 => rng.next_u64(),
            _ => u64::MAX - rng.below(1 << 20) as u64,
        })
        .collect();
    samples.sort_unstable();
    let mut prev = 0u64;
    let mut prev570 = 0u64;
    for &s in &samples {
        let h = fw_heap_size(s);
        assert!(h >= 37 * MIB && h >= prev, "fw_heap_size({s}) = {h}");
        prev = h;
        let h570 = fw_heap_size_r570(s);
        assert!(
            h570 >= 88 * MIB && h570 >= prev570,
            "fw_heap_size_r570({s}) = {h570}"
        );
        prev570 = h570;
    }
    // Scrub clamp oracle (saturating used-span; regression for the
    // anterior+posterior overflow at huge inputs).
    for _ in 0..1024 {
        let heap = rng.next_u64();
        let anterior = match rng.below(3) {
            0 => u64::MAX,
            _ => rng.next_u64() % (512 << 20),
        };
        let posterior = match rng.below(3) {
            0 => u64::MAX,
            _ => rng.next_u64() % (512 << 20),
        };
        let used = anterior.saturating_add(posterior);
        const PRE: u64 = 256 * MIB;
        let want = if used >= PRE {
            0
        } else {
            heap.min(((PRE - used) >> 20) << 20)
        };
        assert_eq!(
            clamp_heap_to_prescrubbed(heap, anterior, posterior),
            want,
            "clamp({heap:#x},{anterior:#x},{posterior:#x})"
        );
    }
    // compute_layout: random inputs never panic; Ok satisfies the
    // descending offset chain; replay is deterministic. Err is only
    // DoesNotFit.
    for _ in 0..2048 {
        let pick_sz = |rng: &mut XorShift| match rng.below(5) {
            0 => 0,
            1 => rng.next_u64() % (64 << 30),
            2 => u64::MAX,
            3 => WPR_ALIGNMENT,
            _ => rng.next_u64(),
        };
        let inputs = LayoutInputs {
            fb_size: pick_sz(&mut rng),
            vga_workspace_base: if rng.boolean() {
                let _ = rng;
                match rng.below(3) {
                    0 => Some(0),
                    1 => Some(1 << 30),
                    _ => Some(rng.next_u64()),
                }
            } else {
                None
            },
            pramin_size: pick_sz(&mut rng),
            mmu_lock_lo: if rng.boolean() {
                Some(rng.next_u64())
            } else {
                None
            },
            elf_size: pick_sz(&mut rng),
            boot_bin_size: pick_sz(&mut rng),
            frts_size: pick_sz(&mut rng),
            wpr_end_margin: pick_sz(&mut rng),
            non_wpr_heap_size: pick_sz(&mut rng),
            wpr_heap_size: pick_sz(&mut rng),
        };
        let result = compute_layout(&inputs);
        assert_eq!(result, compute_layout(&inputs), "ga10x_wpr_meta replay");
        match result {
            Err(LayoutError::DoesNotFit) => {}
            Ok(m) => {
                assert_eq!(m.fb_size, inputs.fb_size);
                assert!(m.vga_workspace_offset <= m.fb_size);
                assert_eq!(m.vga_workspace_size, m.fb_size - m.vga_workspace_offset);
                assert!(m.gsp_fw_wpr_end <= m.vga_workspace_offset);
                assert_eq!(m.gsp_fw_wpr_end % WPR_ALIGNMENT, 0);
                assert!(m.frts_offset <= m.gsp_fw_wpr_end);
                assert_eq!(m.frts_offset + m.frts_size, m.gsp_fw_wpr_end);
                assert!(m.boot_bin_offset <= m.frts_offset);
                assert!(m.gsp_fw_offset <= m.boot_bin_offset);
                assert_eq!(m.non_wpr_heap_size, align_up(inputs.non_wpr_heap_size, MIB));
                assert_eq!(
                    m.gsp_fw_heap_size,
                    align_down(m.gsp_fw_offset - m.gsp_fw_heap_offset, MIB)
                );
                assert!(m.gsp_fw_heap_offset <= m.gsp_fw_offset);
                assert!(m.gsp_fw_wpr_start <= m.gsp_fw_heap_offset);
                assert!(m.non_wpr_heap_offset <= m.gsp_fw_wpr_start);
                assert_eq!(m.gsp_fw_rsvd_start, m.non_wpr_heap_offset);
                let bytes = m.to_bytes();
                assert_eq!(bytes.len(), WPR_META_SIZE);
                assert_eq!(&bytes[0..8], &0xdc3a_ae21_371a_60b3u64.to_le_bytes());
                assert_eq!(
                    u64::from_le_bytes(bytes[176..184].try_into().expect("fb_size word")),
                    m.fb_size
                );
            }
        }
        // frts_offset wrapper agrees with a direct compute_layout.
        let hw = HwFbInputs {
            fb_size: inputs.fb_size,
            vga_workspace_base: inputs.vga_workspace_base,
            mmu_lock_lo: inputs.mmu_lock_lo,
        };
        let direct = compute_layout(&LayoutInputs {
            pramin_size: PRAMIN_SIZE,
            elf_size: 0,
            boot_bin_size: 0,
            wpr_end_margin: inputs.wpr_end_margin,
            non_wpr_heap_size: 0,
            wpr_heap_size: 0,
            ..inputs
        });
        match (
            frts_offset(&hw, inputs.wpr_end_margin, inputs.frts_size),
            direct,
        ) {
            (Ok(off), Ok(m)) => assert_eq!(off, m.frts_offset),
            (Err(e1), Err(e2)) => assert_eq!(e1, e2),
            other => panic!("frts_offset mismatch: {other:?}"),
        }
    }
    // read_hw_fb_inputs differential over scripted registers (word
    // tokens: ga10x_wpr_meta hardware readers).
    for _ in 0..1024 {
        let mb = rng.u32v();
        let fuse = rng.u32v();
        let vga = rng.u32v();
        let plm = rng.u32v();
        let lo_reg = rng.u32v();
        let hi_reg = rng.u32v();
        let has_lock = rng.boolean();
        let fake = FakeMmio::new()
            .with_reg(REG_USABLE_FB_SIZE_IN_MB, mb)
            .with_reg(REG_FUSE_STATUS_OPT_DISPLAY, fuse)
            .with_reg(REG_PDISP_VGA_WORKSPACE_BASE, vga)
            .with_reg(REG_MMU_LOCK_ADDR_LO_PLM, plm)
            .with_reg(REG_MMU_LOCK_ADDR_LO, lo_reg)
            .with_reg(REG_MMU_LOCK_ADDR_HI, hi_reg);
        let fb_size = u64::from(mb) << 20;
        let display = fuse & 1 == 0;
        let want_vga = if display && (vga & (1 << 3)) != 0 {
            Some(u64::from(vga >> 8) << 16)
        } else {
            None
        };
        let result = read_hw_fb_inputs(&fake, has_lock);
        if !has_lock {
            assert_eq!(
                result,
                Ok(HwFbInputs {
                    fb_size,
                    vga_workspace_base: want_vga,
                    mmu_lock_lo: None
                })
            );
        } else if plm & 1 == 0 {
            assert_eq!(result, Err(HwInputError::MmuLockNotReadable(plm)));
        } else {
            let lo = u64::from(lo_reg >> 4) << 12;
            let hi = u64::from(hi_reg >> 4) << 12;
            assert_eq!(
                result,
                Ok(HwFbInputs {
                    fb_size,
                    vga_workspace_base: want_vga,
                    mmu_lock_lo: if hi >= lo { Some(lo) } else { None },
                })
            );
        }
        let _ = WprMetaV1::default();
    }
}

// ---------------------------------------------------------------------
// pre_gsp::{falcon, mc, acr, pmu} + wddm_state
// ---------------------------------------------------------------------

#[test]
fn fuzz_pre_gsp_falcon_mc_oracle() {
    use nv_win_core::gpu::pre_gsp::falcon::{
        FalconUnit, CPUCTL_HALTED, CPUCTL_STARTCPU, FALCON_BOOTVEC, FALCON_CPUCTL, FALCON_CTXACK,
        FALCON_DMACTL, FALCON_ENGINE_RESET, FALCON_INSTANCE, FALCON_IRQSCLR, FALCON_MAILBOX0,
    };
    use nv_win_core::gpu::pre_gsp::mc::{
        reset_and_enable_engines, NV_PCFG_PCI_COMMAND, NV_PMC_ENABLE, NV_PMC_INTR_EN_0,
        PCI_COMMAND_BUS_MASTER,
    };
    let units = [
        FalconUnit::SEC2,
        FalconUnit::PMU,
        FalconUnit::FECS,
        FalconUnit::GPCCS,
    ];
    let mut rng = XorShift::new(0xE0_0023);
    for _ in 0..1024 {
        let unit = *rng.pick(&units);
        let custom = FalconUnit {
            name: "X",
            base: rng.u32v(),
        };
        let unit = if rng.boolean() { unit } else { custom };
        // reset write sequence oracle.
        let mut fake = FakeMmio::new();
        assert_eq!(unit.reset(&mut fake), Ok(()));
        assert_eq!(
            fake.writes,
            [
                (unit.base + FALCON_ENGINE_RESET, 1),
                (unit.base + FALCON_ENGINE_RESET, 0),
                (unit.base + FALCON_IRQSCLR, 0xffff_ffff),
            ]
        );
        // bind_instance oracle (phys>>12 truncated to u32 | bit30).
        let phys = rng.next_u64();
        let mut fake = FakeMmio::new();
        assert_eq!(unit.bind_instance(&mut fake, phys), Ok(()));
        assert_eq!(
            fake.writes,
            [
                (
                    unit.base + FALCON_INSTANCE,
                    ((phys >> 12) as u32) | (1 << 30)
                ),
                (unit.base + FALCON_CTXACK, 1),
            ]
        );
        // start: wait_halt=false returns mailbox immediately.
        let bootvec = rng.u32v();
        let mailbox = rng.u32v();
        let halted = rng.boolean();
        let mut fake = FakeMmio::new()
            .with_reg(unit.base + FALCON_MAILBOX0, mailbox)
            .with_forced(
                unit.base + FALCON_CPUCTL,
                if halted { CPUCTL_HALTED } else { 0 },
            );
        assert_eq!(unit.start(&mut fake, bootvec, false, 1), Ok(mailbox));
        assert_eq!(
            fake.writes,
            [
                (unit.base + FALCON_BOOTVEC, bootvec),
                (unit.base + FALCON_DMACTL, 0),
                (unit.base + FALCON_CPUCTL, CPUCTL_STARTCPU),
            ]
        );
        // start with halt wait (bounded polls): halted -> mailbox, else TIMEOUT.
        let polls = rng.below(4) as u32;
        let mut fake = FakeMmio::new()
            .with_reg(unit.base + FALCON_MAILBOX0, mailbox)
            .with_forced(
                unit.base + FALCON_CPUCTL,
                if halted { CPUCTL_HALTED } else { 0 },
            );
        let result = unit.start(&mut fake, bootvec, true, polls);
        if halted {
            // polls.max(1) guarantees at least one read.
            assert_eq!(result, Ok(mailbox), "pre_gsp falcon halt-wait");
        } else {
            assert_eq!(result, Err(NvStatus::TIMEOUT));
        }
    }
    // mc::reset_and_enable_engines oracle.
    for _ in 0..1024 {
        let pci_cmd = match rng.below(4) {
            0 => u32::MAX,
            _ => rng.u32v(),
        };
        let intr = rng.u32v();
        let enable = rng.u32v();
        let mask = rng.u32v();
        let mut fake = FakeMmio::new()
            .with_reg(NV_PCFG_PCI_COMMAND, pci_cmd)
            .with_reg(NV_PMC_INTR_EN_0, intr)
            .with_reg(NV_PMC_ENABLE, enable);
        let result = reset_and_enable_engines(&mut fake, mask);
        if pci_cmd == u32::MAX {
            assert_eq!(result, Err(NvStatus(0x40)));
            assert!(fake.writes.is_empty(), "pre_gsp mc bus-drop must not write");
        } else {
            let receipt = result.expect("mc reset");
            assert_eq!(receipt.saved_pci_cmd, pci_cmd);
            assert_eq!(receipt.intr_en_snapshot, intr);
            assert_eq!(receipt.pmc_enable_after, enable | mask);
            assert_eq!(
                fake.writes,
                [
                    (NV_PCFG_PCI_COMMAND, pci_cmd & !PCI_COMMAND_BUS_MASTER),
                    (NV_PMC_ENABLE, enable & !mask),
                    (NV_PMC_ENABLE, enable | mask),
                    (NV_PCFG_PCI_COMMAND, pci_cmd | PCI_COMMAND_BUS_MASTER),
                ]
            );
        }
    }
}

#[test]
fn fuzz_pre_gsp_acr_and_pmu_oracle() {
    use nv_win_core::gpu::pre_gsp::acr::{
        bootstrap_acr, select_acr_host_falcon, AcrWprConfig, ACR_REGION_ALIGNMENT,
        NV_PFB_PRI_MMU_WPR1_ADDR_HI, NV_PFB_PRI_MMU_WPR1_ADDR_LO,
    };
    use nv_win_core::gpu::pre_gsp::falcon::{FalconUnit, FALCON_CPUCTL, FALCON_MAILBOX0};
    use nv_win_core::gpu::pre_gsp::pmu::{
        boot_and_parse_pmu_init, encode_pmu_init_frame, PMU_INIT_MIN_LEN, PMU_INIT_UNIT,
        PMU_MSGQ_TAIL,
    };
    // Host-falcon selection oracle over every family.
    for family in FAMILIES {
        let want = match family {
            ArchFamily::Maxwell1 | ArchFamily::Maxwell2 => Some(FalconUnit::PMU),
            ArchFamily::Pascal | ArchFamily::Volta => Some(FalconUnit::SEC2),
            _ => None,
        };
        assert_eq!(
            select_acr_host_falcon(family),
            want,
            "acr family={family:?}"
        );
    }
    let mut rng = XorShift::new(0xE0_0024);
    for _ in 0..1024 {
        let family = *rng.pick(&FAMILIES);
        let host = select_acr_host_falcon(family);
        let cfg = AcrWprConfig {
            wpr_base: match rng.below(4) {
                0 => 0,
                1 => ACR_REGION_ALIGNMENT * (rng.below(8) as u64),
                2 => rng.next_u64() & !(ACR_REGION_ALIGNMENT - 1),
                _ => rng.next_u64(),
            },
            wpr_size: match rng.below(4) {
                0 => 0,
                1 => ACR_REGION_ALIGNMENT,
                2 => rng.next_u64() & !(ACR_REGION_ALIGNMENT - 1),
                _ => rng.next_u64(),
            },
            instance_block_phys: rng.next_u64(),
            hs_bootvec: rng.u32v(),
        };
        let mailbox0 = match rng.below(3) {
            0 => 0,
            _ => rng.u32v(),
        };
        let mut fake = FakeMmio::new();
        if let Some(h) = host {
            fake.forced.push((h.base + FALCON_CPUCTL, 1 << 4));
            fake.forced.push((h.base + FALCON_MAILBOX0, mailbox0));
        }
        let result = bootstrap_acr(&mut fake, family, &cfg);
        let aligned = cfg.wpr_size >= ACR_REGION_ALIGNMENT
            && cfg.wpr_base & (ACR_REGION_ALIGNMENT - 1) == 0
            && cfg.wpr_size & (ACR_REGION_ALIGNMENT - 1) == 0;
        match (host, result) {
            (None, Err(s)) => {
                assert_eq!(s, NvStatus::NOT_SUPPORTED);
                assert!(fake.writes.is_empty());
            }
            (Some(_), Err(s)) if !aligned => {
                assert_eq!(s, NvStatus::INVALID_ARGUMENT);
                assert!(
                    fake.writes.is_empty(),
                    "acr misaligned config must not touch MMIO"
                );
            }
            (Some(h), Err(s)) => {
                assert_eq!(s, NvStatus(0xffff), "acr nonzero mailbox0");
                assert_ne!(mailbox0, 0);
                assert_eq!(
                    fake.wrote(NV_PFB_PRI_MMU_WPR1_ADDR_LO),
                    Some((cfg.wpr_base >> 12) as u32)
                );
                assert_eq!(
                    fake.wrote(NV_PFB_PRI_MMU_WPR1_ADDR_HI),
                    Some((cfg.wpr_base.saturating_add(cfg.wpr_size) >> 12) as u32)
                );
                let _ = h;
            }
            (Some(h), Ok(receipt)) => {
                assert!(aligned && mailbox0 == 0, "acr cfg={cfg:?}");
                assert_eq!(receipt.host_falcon, h.name);
                assert_eq!(receipt.wpr_base, cfg.wpr_base);
                assert_eq!(receipt.wpr_end, cfg.wpr_base.saturating_add(cfg.wpr_size));
                assert_eq!(receipt.mailbox0, 0);
                assert!(receipt.ls_falcons_authorized);
            }
            (None, Ok(_)) => panic!("unsupported family must not bootstrap"),
        }
    }

    // pmu frame encode oracle + boot/parse differential.
    for _ in 0..1024 {
        let offs = [rng.u32v(), rng.u32v(), rng.u32v()];
        let mut frame = [0u8; 40];
        encode_pmu_init_frame(&mut frame, offs[0], offs[1], offs[2]);
        assert_eq!(frame[0], PMU_INIT_UNIT);
        assert_eq!(frame[1] as usize, PMU_INIT_MIN_LEN);
        for (i, &off) in offs.iter().enumerate() {
            let at = 8 + i * 8;
            assert_eq!(&frame[at..at + 4], &off.to_le_bytes());
            assert_eq!(&frame[at + 4..at + 8], &0x100u32.to_le_bytes());
        }
        let mut fake = FakeMmio::new();
        let state = boot_and_parse_pmu_init(&mut fake, &frame).expect("valid frame parses");
        for (i, q) in state.queues.iter().enumerate() {
            assert_eq!(q.index as usize, i);
            assert_eq!(q.dmem_offset, offs[i], "pmu queue {i}");
            assert_eq!(q.size_bytes, 0x100);
        }
        assert!(state.acknowledged);
        assert_eq!(state.msgq_tail, 40);
        assert_eq!(fake.wrote(PMU_MSGQ_TAIL), Some(40));
    }
    // Random and single-bit-corrupted frames: fail closed before MMIO
    // when invalid; parsed fields match the bytes when valid.
    for _ in 0..2048 {
        let len = rng.below(72);
        let mut frame = rng.buffer(len);
        if rng.below(2) == 0 && len >= 2 {
            frame[0] = PMU_INIT_UNIT;
            frame[1] = PMU_INIT_MIN_LEN as u8;
        }
        let mut fake = FakeMmio::new();
        let result = boot_and_parse_pmu_init(&mut fake, &frame);
        let unit_ok = len >= PMU_INIT_MIN_LEN && frame[0] == PMU_INIT_UNIT && {
            let fl = frame[1] as usize;
            fl >= PMU_INIT_MIN_LEN && fl <= len
        };
        if !unit_ok {
            assert_eq!(result, Err(NvStatus::INVALID_ARGUMENT), "pmu len={len}");
            assert!(
                fake.writes.is_empty(),
                "invalid pmu frame must not reach MMIO"
            );
        } else {
            let state = result.expect("valid pmu frame");
            let fl = frame[1] as usize;
            assert_eq!(state.msgq_tail, (fl as u32).next_multiple_of(4));
            for (i, q) in state.queues.iter().enumerate() {
                let at = 8 + i * 8;
                assert_eq!(
                    q.dmem_offset,
                    u32::from_le_bytes(frame[at..at + 4].try_into().expect("word"))
                );
                assert_eq!(
                    q.size_bytes,
                    u32::from_le_bytes(frame[at + 4..at + 8].try_into().expect("word"))
                );
            }
        }
    }
    let mut frame = [0u8; 40];
    encode_pmu_init_frame(&mut frame, 0x400, 0x500, 0x600);
    for byte_idx in 0..16usize {
        for bit in 0..8u32 {
            let mut corrupted = frame;
            corrupted[byte_idx] ^= 1u8 << bit;
            let mut fake = FakeMmio::new();
            let _ = boot_and_parse_pmu_init(&mut fake, &corrupted);
        }
    }
}

#[test]
fn fuzz_wddm_state_random_ops() {
    use nv_win_core::wddm_state::{WddmAllocationDesc, WddmState};
    let mut rng = XorShift::new(0xE0_0025);
    for _round in 0..16 {
        let seed = rng.next_u64();
        let run = |seed: u64| -> Vec<(u32, u64, u64, u64, u64)> {
            let mut rng = XorShift::new(seed);
            let mut state = Box::new(WddmState::new());
            let mut devices: Vec<u32> = Vec::new();
            let mut allocs: Vec<u32> = Vec::new();
            let mut contexts: Vec<u32> = Vec::new();
            let mut processes: Vec<u32> = Vec::new();
            let mut queues: Vec<u32> = Vec::new();
            let mut log = Vec::new();
            let mut prev_counters = (0u64, 0u64, 0u64, 0u64);
            for _ in 0..256 {
                match rng.below(12) {
                    0 => {
                        if let Ok(h) = state.create_device(rng.u32v()) {
                            devices.push(h)
                        }
                    }
                    1 => {
                        let h = if devices.is_empty() || rng.boolean() {
                            rng.u32v()
                        } else {
                            devices[rng.below(devices.len())]
                        };
                        let _ = state.destroy_device(h);
                    }
                    2 => {
                        let desc = WddmAllocationDesc {
                            device_handle: if devices.is_empty() {
                                rng.u32v()
                            } else {
                                devices[rng.below(devices.len())]
                            },
                            size: match rng.below(3) {
                                0 => 0,
                                _ => rng.next_u64() % (1 << 24),
                            },
                            alignment: match rng.below(3) {
                                0 => 0,
                                1 => 1,
                                _ => rng.u32v(),
                            },
                            prefer_vram: rng.boolean(),
                            width: rng.u32v(),
                            height: rng.u32v(),
                            pitch: rng.u32v(),
                            format: rng.u32v(),
                        };
                        if let Ok(entry) = state.create_allocation(&desc) {
                            assert!(entry.in_use);
                            assert_eq!(entry.device_handle, desc.device_handle);
                            let align = desc.alignment.max(0x1000);
                            let aligned =
                                (desc.size.max(0x1000).saturating_add(u64::from(align) - 1))
                                    & !(u64::from(align) - 1);
                            assert_eq!(entry.size, aligned);
                            assert_eq!(entry.alignment, align);
                            allocs.push(entry.handle);
                        }
                    }
                    3 => {
                        let h = if allocs.is_empty() || rng.boolean() {
                            rng.u32v()
                        } else {
                            allocs[rng.below(allocs.len())]
                        };
                        if let Some(entry) = state.describe_allocation(h) {
                            assert!(entry.in_use);
                            assert_eq!(entry.handle, h);
                        }
                        let _ = state.destroy_allocation(h);
                    }
                    4 => {
                        let dev = if devices.is_empty() {
                            rng.u32v()
                        } else {
                            devices[rng.below(devices.len())]
                        };
                        if let Ok(h) = state.create_context(dev, rng.u32v(), rng.u32v()) {
                            contexts.push(h)
                        }
                    }
                    5 => {
                        let h = if contexts.is_empty() || rng.boolean() {
                            rng.u32v()
                        } else {
                            contexts[rng.below(contexts.len())]
                        };
                        let _ = state.destroy_context(h);
                        let _ = state.submit_command(h, rng.u32v(), rng.boolean());
                        let _ = state.preempt_command(rng.u32v());
                    }
                    6 => {
                        if let Ok(h) = state.create_process(*rng.pick(&FAMILIES)) {
                            processes.push(h)
                        }
                    }
                    7 => {
                        let h = if processes.is_empty() || rng.boolean() {
                            rng.u32v()
                        } else {
                            processes[rng.below(processes.len())]
                        };
                        let _ = state.destroy_process(h);
                        let _ = state.set_root_page_table(
                            h,
                            rng.next_u64() & !0xfff,
                            nv_win_core::mmu::Aperture::Video,
                            None::<&mut FakeMmio>,
                        );
                    }
                    8 => {
                        let ctx = if contexts.is_empty() {
                            rng.u32v()
                        } else {
                            contexts[rng.below(contexts.len())]
                        };
                        if let Ok(h) = state.create_hw_queue(ctx, rng.next_u64()) {
                            queues.push(h)
                        }
                    }
                    9 => {
                        let h = if queues.is_empty() || rng.boolean() {
                            rng.u32v()
                        } else {
                            queues[rng.below(queues.len())]
                        };
                        let _ = state.destroy_hw_queue(h);
                        let _ = state.signal_monitored_fence(rng.next_u64());
                    }
                    10 => {
                        let _ = state.control_interrupt(rng.u32v(), rng.boolean());
                        let _ = state.set_power_state(rng.u32v());
                        state.record_paging_op();
                        state.record_dpc_completed();
                        let _ = state.reset_from_timeout();
                        let _ = state.restart_from_timeout();
                        let _ = state.take_pending_interrupt();
                    }
                    _ => {
                        let h = if allocs.is_empty() {
                            rng.u32v()
                        } else {
                            allocs[rng.below(allocs.len())]
                        };
                        let _ = state.map_cpu_host_aperture(h, rng.next_u64(), rng.u32v());
                        let _ = state.unmap_cpu_host_aperture(rng.next_u64());
                    }
                }
                let counters = (
                    state.commands_submitted,
                    state.hw_queue_submissions,
                    state.dpcs_completed,
                    state.paging_ops_built,
                );
                assert!(
                    counters.0 >= prev_counters.0 && counters.1 >= prev_counters.1,
                    "wddm_state counters monotonic"
                );
                assert!(counters.2 >= prev_counters.2 && counters.3 >= prev_counters.3);
                prev_counters = counters;
                log.push((rng.u32v(), counters.0, counters.1, counters.2, counters.3));
            }
            log
        };
        assert_eq!(run(seed), run(seed), "wddm_state replay seed={seed:#x}");
    }
    // Root-page-table sizes are total over families.
    for family in FAMILIES {
        let size = WddmState::get_root_page_table_size(family);
        assert!(size > 0, "wddm_state root pt size family={family:?}");
        assert_eq!(size, WddmState::get_root_page_table_size(family));
    }
}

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
