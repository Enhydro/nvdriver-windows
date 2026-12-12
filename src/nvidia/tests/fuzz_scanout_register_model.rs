//! Deterministic seeded fuzz + differential oracle for
//! `scanout_register_model` (S2 steps 2-3): random geometries,
//! VA/PA/size and step sequences through
//! plan -> map -> walk-verify -> bind -> unwind, with injected
//! failure at every step index. Evidence `[V]` offline only:
//! no hardware, no external crates, fixed xorshift seeds,
//! bounded iterations (house fuzz style, see `fuzz_decoders`).
//!
//! Differential oracle: the reference walkers below re-derive
//! VA indices from raw bits and traverse with public decoders
//! only, independently of the core walk; core `verify_gmmu_map`
//! must agree page for page. Invariants asserted on every case:
//! refusals never write the arena; step 3 never binds from an
//! unverified walk; unwind is exact-reverse and idempotent;
//! leaf-only clear leaves other slots byte-identical; no panic
//! on any generated input.

use nv_win_core::gpu::display::scanout_register_model::{
    clear_gmmu_map, plan_gmmu_map, step2_gmmu_map, step3_ctxdma_bind, verify_gmmu_map,
    RegisterError, S2SlotSteps, S2StepIo, UnwindAction, WriteScratch, PAGE_BYTES,
};
use nv_win_core::gpu::gmmu_ga10x::{
    decode_pde0_v2, decode_pte_v2, decode_single_pde_v2, EntryWrite, PageTableBuilder, Pde0Entry,
    PdeAperture,
};
use nv_win_core::gpu::gmmu_v3_model::{decode_dual_pde_v3, decode_pde_v3, decode_pte_v3};
use nv_win_core::gpu::vram_vaspace_model::{
    AllocationHandle, PhysicalSegmentKind, ScanoutAlloc, ScanoutArch, ScanoutGeometry,
    ScanoutLayout,
};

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
    fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n
    }
    fn range(&mut self, lo: u64, hi_inclusive: u64) -> u64 {
        lo + self.below(hi_inclusive - lo + 1)
    }
}

const ARENA_PA: u64 = 0x8000_0000;
const ARENA_WORDS: usize = 16384;
const SENTINEL: u64 = 0xA5A5_A5A5_A5A5_A5A5;

#[derive(Default)]
struct MockIo {
    channel: u32,
    install_ok: bool,
    alloc_ok: bool,
    bind_ok: bool,
    alloc_calls: u32,
    bind_calls: u32,
    freed: u32,
}

impl MockIo {
    fn new() -> Self {
        Self {
            channel: 0xC67E_0000,
            install_ok: true,
            alloc_ok: true,
            bind_ok: true,
            ..Default::default()
        }
    }
}

impl S2StepIo for MockIo {
    fn window_channel(&self) -> u32 {
        self.channel
    }
    fn install_gmmu_root(&mut self, _root_pa: u64) -> Result<(), RegisterError> {
        if self.install_ok {
            Ok(())
        } else {
            Err(RegisterError::CapabilityRefused)
        }
    }
    fn alloc_surface_ctxdma(
        &mut self,
        _pa: u64,
        _size: u64,
        _flags: u32,
        _limit_inclusive: u64,
    ) -> Result<u32, RegisterError> {
        self.alloc_calls += 1;
        if self.alloc_ok {
            Ok(0xBEEF_0001)
        } else {
            Err(RegisterError::CapabilityRefused)
        }
    }
    fn bind_ctxdma(&mut self, _ctxdma: u32, _channel: u32) -> Result<(), RegisterError> {
        self.bind_calls += 1;
        if self.bind_ok {
            Ok(())
        } else {
            Err(RegisterError::CapabilityRefused)
        }
    }
    fn free_ctxdma(&mut self, ctxdma: u32) -> Result<(), RegisterError> {
        self.freed = ctxdma;
        Ok(())
    }
}

fn word_base(pa: u64) -> Option<usize> {
    pa.checked_sub(ARENA_PA)
        .filter(|rel| rel % 8 == 0)
        .map(|rel| (rel / 8) as usize)
}

/// Independent v2 reference walker: own index math from raw VA
/// bits, public decoders only. `Some(pa)` iff a valid leaf maps
/// `va`.
fn ref_walk_v2(arena: &[u64], va: u64) -> Option<u64> {
    let pde3 = ((va >> 47) & 0x3) as usize;
    let pde2 = ((va >> 38) & 0x1ff) as usize;
    let pde1 = ((va >> 29) & 0x1ff) as usize;
    let pde0 = ((va >> 21) & 0xff) as usize;
    let pte4k = ((va >> 12) & 0x1ff) as usize;
    let b2 = word_base(decode_single_pde_v2(*arena.get(pde3)?).ok()?.address)?;
    let b1 = word_base(decode_single_pde_v2(*arena.get(b2 + pde2)?).ok()?.address)?;
    let b0 = word_base(decode_single_pde_v2(*arena.get(b1 + pde1)?).ok()?.address)?;
    let lo = *arena.get(b0 + pde0 * 2)?;
    let hi = *arena.get(b0 + pde0 * 2 + 1)?;
    let dual = match decode_pde0_v2([lo, hi]).ok()? {
        Pde0Entry::Dual(d) => d,
        Pde0Entry::Huge2MPte(_) => return None,
    };
    if dual.small.aperture == PdeAperture::Invalid {
        return None;
    }
    let pt = word_base(dual.small.address)?;
    let pte = decode_pte_v2(*arena.get(pt + pte4k)?);
    if pte.valid {
        Some(pte.address)
    } else {
        None
    }
}

/// Independent v3 reference walker (same discipline as v2).
fn ref_walk_v3(arena: &[u64], va: u64) -> Option<u64> {
    let indices = [
        ((va >> 56) & 0x1) as usize,
        ((va >> 47) & 0x1ff) as usize,
        ((va >> 38) & 0x1ff) as usize,
        ((va >> 29) & 0x1ff) as usize,
    ];
    let pde0 = ((va >> 21) & 0xff) as usize;
    let pte4k = ((va >> 12) & 0x1ff) as usize;
    let mut base = 0usize;
    for idx in indices {
        let pde = decode_pde_v3(*arena.get(base + idx)?);
        if pde.aperture == nv_win_core::gpu::gmmu_v3_model::V3PdeAperture::Invalid {
            return None;
        }
        base = word_base(pde.address)?;
    }
    let lo = *arena.get(base + pde0 * 2)?;
    let hi = *arena.get(base + pde0 * 2 + 1)?;
    let dual = decode_dual_pde_v3([lo, hi]);
    if dual.small.aperture == nv_win_core::gpu::gmmu_v3_model::V3PdeAperture::Invalid {
        return None;
    }
    let pt = word_base(dual.small.address)?;
    let pte = decode_pte_v3(*arena.get(pt + pte4k)?).ok()?;
    if pte.valid {
        Some(pte.address)
    } else {
        None
    }
}

fn ref_walk(arena: &[u64], arch: ScanoutArch, va: u64) -> Option<u64> {
    match arch {
        ScanoutArch::Ampere => ref_walk_v2(arena, va),
        ScanoutArch::Blackwell => ref_walk_v3(arena, va),
    }
}

fn make_alloc(
    arch: ScanoutArch,
    base: u64,
    size: u64,
    geometry: ScanoutGeometry,
) -> Option<ScanoutAlloc> {
    let handle = AllocationHandle {
        id: 7,
        kind: PhysicalSegmentKind::VramInvisible,
        base,
        size,
        pinned: true,
        evictable: false,
    };
    ScanoutAlloc::bind(arch, &handle, geometry).ok()
}

/// Drain `steps` through the unwind walker, executing
/// `UnmapGmmu` via the plan-scoped core clear (the glue op).
/// Returns the action sequence in emission order.
fn drain_unwind(
    arena: &mut [u64],
    steps: &mut S2SlotSteps,
    io: &mut MockIo,
) -> [Option<UnwindAction>; 4] {
    let mut out = [None, None, None, None];
    for slot in out.iter_mut() {
        *slot = steps.unwind_next();
        match *slot {
            Some(UnwindAction::UnmapGmmu(plan)) => {
                clear_gmmu_map(arena, ARENA_PA, &plan).expect("clear");
            }
            Some(UnwindAction::FreeCtxdma(h)) => {
                io.free_ctxdma(h).expect("free");
            }
            _ => {}
        }
    }
    out
}

#[test]
fn seeded_step_sequences_agree_with_reference_walker() {
    let mut rng = XorShift::new(0x5EED_0001);
    for iter in 0..48u64 {
        let arch = if iter % 2 == 0 {
            ScanoutArch::Ampere
        } else {
            ScanoutArch::Blackwell
        };
        let width = rng.range(1, 320) as u32;
        let height = rng.range(1, 160) as u32;
        let pitch = ((width * 4 + 63) & !63) + (rng.below(4) as u32) * 64;
        let geometry = ScanoutGeometry {
            width,
            height,
            bytes_per_pixel: 4,
            pitch_bytes: pitch,
            layout: ScanoutLayout::Pitch,
        };
        let frame = pitch as u64 * height as u64;
        let alloc_size = ((frame + 4095) & !4095) + rng.below(3) * 4096;
        let alloc_base = 0x1000_0000 + iter * 0x10_0000;
        let Some(alloc) = make_alloc(arch, alloc_base, alloc_size, geometry) else {
            continue;
        };
        let va_base = 0x20_0000_0000 + iter * 0x40_0000;
        // Injected failure / mutation mode cycles every step index.
        let mode = iter % 8;
        let phys = match mode {
            2 => alloc_base + alloc_size,
            3 => alloc_base + 4096,
            _ => alloc_base,
        };
        let va = if mode == 1 { va_base + 0x800 } else { va_base };
        let mut arena = vec![SENTINEL; ARENA_WORDS];
        let snapshot = arena.clone();
        let mut steps = S2SlotSteps::new();
        let mut io = MockIo::new();
        io.install_ok = mode != 4;
        io.alloc_ok = mode != 6;
        io.bind_ok = mode != 5;

        let plan = match plan_gmmu_map(&alloc, arch, phys, va) {
            Ok(plan) => plan,
            Err(_) => {
                // Refusal before write: arena byte-identical.
                assert_eq!(arena, snapshot, "plan refusal wrote arena (iter {iter})");
                assert_eq!(steps.map, None);
                continue;
            }
        };

        if mode == 7 {
            // Unverified-walk bind must refuse before any RM call.
            steps.mark_mapped(plan).unwrap();
            assert_eq!(
                step3_ctxdma_bind(&mut io, &mut steps, &alloc),
                Err(RegisterError::UnverifiedMap),
                "iter {iter}"
            );
            assert_eq!(io.alloc_calls, 0);
            assert_eq!(io.bind_calls, 0);
            let drained = drain_unwind(&mut arena, &mut steps, &mut io);
            assert_eq!(
                drained.first(),
                Some(&Some(UnwindAction::UnmapGmmu(plan))),
                "iter {iter}"
            );
            continue;
        }

        let mut writes = vec![
            EntryWrite {
                offset: 0,
                value: 0
            };
            4096
        ];
        let scratch = if arch == ScanoutArch::Ampere {
            WriteScratch::V2(&mut writes)
        } else {
            WriteScratch::V3(&mut writes)
        };
        let map_result = step2_gmmu_map(
            &mut io, &mut steps, &alloc, arch, phys, va, &mut arena, ARENA_PA, scratch,
        );
        if map_result.is_ok() {
            assert!(steps.map_verified, "iter {iter}");
            // Differential agreement: core verify + reference walker.
            verify_gmmu_map(&arena, ARENA_PA, &plan).expect("core verify");
            for i in 0..plan.pages {
                let page_va = plan.va + i * PAGE_BYTES;
                let want = Some(plan.pa + i * PAGE_BYTES);
                assert_eq!(
                    ref_walk(&arena, arch, page_va),
                    want,
                    "ref walk iter {iter} page {i}"
                );
            }
        } else {
            // Install/build refusal: unwind clears every leaf.
            let drained = drain_unwind(&mut arena, &mut steps, &mut io);
            assert_eq!(
                drained.first(),
                Some(&Some(UnwindAction::UnmapGmmu(plan))),
                "iter {iter}"
            );
            for i in 0..plan.pages {
                let page_va = plan.va + i * PAGE_BYTES;
                assert_ne!(
                    ref_walk(&arena, arch, page_va),
                    Some(plan.pa + i * PAGE_BYTES),
                    "leaf survived unwind iter {iter} page {i}"
                );
            }
        }

        // Bind (only from a verified walk) + unwind discipline.
        if steps.map_verified && steps.map.is_some() {
            let bind = step3_ctxdma_bind(&mut io, &mut steps, &alloc);
            match bind {
                Ok(()) => assert_eq!(steps.ctxdma, Some(0xBEEF_0001), "iter {iter}"),
                Err(RegisterError::UnverifiedMap) => {
                    panic!("verified walk refused as unverified (iter {iter})")
                }
                Err(_) => {
                    // Marked-bound iff the alloc succeeded (bind may
                    // still have failed after marking for unwind).
                    if io.alloc_calls == 0 {
                        assert_eq!(steps.ctxdma, None, "iter {iter}");
                    }
                }
            }
        }
        let order_before = steps.unwind_order();
        let drained = drain_unwind(&mut arena, &mut steps, &mut io);
        let compacted: [Option<UnwindAction>; 4] =
            [order_before[0], order_before[1], order_before[2], None];
        assert_eq!(drained, compacted, "unwind order iter {iter}");
        assert_eq!(
            drain_unwind(&mut arena, &mut steps, &mut io),
            [None, None, None, None],
            "second drain must be empty iter {iter}"
        );
        assert_eq!(steps.ctxdma, None);
        assert_eq!(steps.map, None);
        assert!(!steps.map_verified);

        // Multi-slot isolation (clean plans): B's leaf-only clear
        // leaves A's leaves and shared intermediates intact.
        if mode == 0 {
            multi_slot_isolation(arch, alloc_base, alloc_size, geometry, va_base);
        }
    }
}

/// One builder maps A then B (shared root/upper tables, VAs 2 MiB
/// apart); clearing B must not disturb any other arena word.
fn multi_slot_isolation(
    arch: ScanoutArch,
    alloc_base: u64,
    alloc_size: u64,
    geometry: ScanoutGeometry,
    va_base: u64,
) {
    let Some(alloc_a) = make_alloc(arch, alloc_base, alloc_size, geometry) else {
        return;
    };
    let Some(alloc_b) = make_alloc(arch, alloc_base + alloc_size, alloc_size, geometry) else {
        return;
    };
    let (Ok(plan_a), Ok(plan_b)) = (
        plan_gmmu_map(&alloc_a, arch, alloc_base, va_base),
        plan_gmmu_map(&alloc_b, arch, alloc_base + alloc_size, va_base + 0x20_0000),
    ) else {
        return;
    };
    let mut arena = vec![0u64; ARENA_WORDS];
    let mut writes = vec![
        EntryWrite {
            offset: 0,
            value: 0
        };
        4096
    ];
    let built = match arch {
        ScanoutArch::Ampere => {
            let mut builder =
                PageTableBuilder::new(&mut arena, ARENA_PA, PdeAperture::SystemCoherent)
                    .expect("builder");
            let attr = nv_win_core::gpu::gmmu_ga10x::MapAttr::default_vram(
                nv_win_core::gpu::gmmu_ga10x::PageSize::K4,
            );
            let a = builder.map_range(plan_a.va, plan_a.pa, plan_a.size_bytes, attr, &mut writes);
            let b = builder.map_range(plan_b.va, plan_b.pa, plan_b.size_bytes, attr, &mut writes);
            a.is_ok() && b.is_ok()
        }
        ScanoutArch::Blackwell => {
            let mut builder =
                nv_win_core::gpu::gmmu_v3_model::V3PageTableBuilder::new(&mut arena, ARENA_PA)
                    .expect("builder");
            let attr = nv_win_core::gpu::gmmu_v3_model::V3MapAttr::vram(
                nv_win_core::gpu::gmmu_v3_model::V3PageSize::K4,
            );
            let a = builder.map_range(plan_a.va, plan_a.pa, plan_a.size_bytes, attr, &mut writes);
            let b = builder.map_range(plan_b.va, plan_b.pa, plan_b.size_bytes, attr, &mut writes);
            a.is_ok() && b.is_ok()
        }
    };
    assert!(built, "multi-slot build");
    verify_gmmu_map(&arena, ARENA_PA, &plan_a).expect("A verifies");
    let snapshot = arena.clone();
    assert_eq!(
        clear_gmmu_map(&mut arena, ARENA_PA, &plan_b).unwrap(),
        plan_b.pages
    );
    verify_gmmu_map(&arena, ARENA_PA, &plan_a).expect("A verifies after B clear");
    for i in 0..plan_a.pages {
        assert_eq!(
            ref_walk(&arena, arch, plan_a.va + i * PAGE_BYTES),
            Some(plan_a.pa + i * PAGE_BYTES),
            "A leaf {i} changed by B clear"
        );
    }
    // Exactly B's leaf words changed (each was a nonzero valid
    // PTE, now zero); every other word — shared intermediates
    // included — is byte-identical to the pre-clear snapshot.
    let mut changed = 0u64;
    for (now, before) in arena.iter().zip(snapshot.iter()) {
        if now != before {
            assert_eq!(*now, 0, "changed word was not a cleared leaf");
            assert_ne!(*before, 0, "changed word was already zero");
            changed += 1;
        }
    }
    assert_eq!(changed, plan_b.pages, "exactly B's leaves changed");
    for p in 0..plan_b.pages {
        assert_eq!(
            ref_walk(&arena, arch, plan_b.va + p * PAGE_BYTES),
            None,
            "B leaf {p} not cleared"
        );
    }
}

#[test]
fn refusals_never_write_arena() {
    // Every refusal class through step2_gmmu_map (not just the
    // planner) leaves a sentinel-filled arena byte-identical and
    // marks no slot state.
    let geometry = ScanoutGeometry {
        width: 64,
        height: 64,
        bytes_per_pixel: 4,
        pitch_bytes: 256,
        layout: ScanoutLayout::Pitch,
    };
    let alloc = make_alloc(ScanoutArch::Ampere, 0x1000_0000, 0x4000, geometry).expect("alloc");
    for (phys, va) in [
        (0x1000_0000u64, 0x20_0000_0800u64), // VA not 4 KiB-aligned
        (0x1000_0000, 0),                    // null VA
        (0x1000_4000, 0x20_0000_0000),       // PA at alloc end (outside)
        (0x0FFF_F000, 0x20_0000_0000),       // PA below alloc base
    ] {
        let mut arena = vec![SENTINEL; ARENA_WORDS];
        let snapshot = arena.clone();
        let mut steps = S2SlotSteps::new();
        let mut io = MockIo::new();
        let mut writes = vec![
            EntryWrite {
                offset: 0,
                value: 0
            };
            4096
        ];
        let result = step2_gmmu_map(
            &mut io,
            &mut steps,
            &alloc,
            ScanoutArch::Ampere,
            phys,
            va,
            &mut arena,
            ARENA_PA,
            WriteScratch::V2(&mut writes),
        );
        assert!(result.is_err(), "phys {phys:#x} va {va:#x} must refuse");
        assert_eq!(
            arena, snapshot,
            "refusal wrote arena phys {phys:#x} va {va:#x}"
        );
        assert_eq!(steps.map, None);
        assert!(!steps.map_verified);
    }
}
