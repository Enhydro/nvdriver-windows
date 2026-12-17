use super::*;
use crate::gpu::gmmu_ga10x::EntryWrite as V2Write;
use crate::gpu::gmmu_ga10x::EntryWrite as V3Write;
use crate::gpu::vram_vaspace_model::{
    AllocationHandle, PhysicalSegmentKind, ScanoutGeometry, ScanoutLayout,
};

const FB_BASE: u64 = 0x1000_0000;
const TILE_SIZE: u64 = 0x4000; // 16384 = 256 pitch * 64 rows
const VA: u64 = 0x20_0000_0000;

fn fixture_alloc(arch: ScanoutArch) -> ScanoutAlloc {
    let geometry = ScanoutGeometry {
        width: 64,
        height: 64,
        bytes_per_pixel: 4,
        pitch_bytes: 256,
        layout: ScanoutLayout::Pitch,
    };
    let handle = AllocationHandle {
        id: 7,
        kind: PhysicalSegmentKind::VramInvisible,
        base: FB_BASE,
        size: TILE_SIZE,
        pinned: true,
        evictable: false,
    };
    ScanoutAlloc::bind(arch, &handle, geometry).expect("fixture bind")
}

#[derive(Default)]
struct MockIo {
    channel: u32,
    install_ok: bool,
    alloc_ok: bool,
    bind_ok: bool,
    alloc_handle: u32,
    alloc_calls: u32,
    bind_calls: u32,
    freed: u32,
    installed_root: Option<u64>,
}

impl MockIo {
    fn refusing_install() -> Self {
        Self {
            channel: 0xC67E_0000,
            install_ok: false,
            alloc_ok: true,
            bind_ok: true,
            alloc_handle: 0xBEEF_0001,
            ..Default::default()
        }
    }
}

impl S2StepIo for MockIo {
    fn window_channel(&self) -> u32 {
        self.channel
    }
    fn install_gmmu_root(&mut self, root_pa: u64) -> Result<(), RegisterError> {
        if self.install_ok {
            self.installed_root = Some(root_pa);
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
            Ok(self.alloc_handle)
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

#[test]
fn plan_happy_both_arch() {
    for arch in [ScanoutArch::Ampere, ScanoutArch::Blackwell] {
        let alloc = fixture_alloc(arch);
        let plan = plan_gmmu_map(&alloc, arch, FB_BASE, VA).expect("plan");
        assert_eq!(plan.va, VA);
        assert_eq!(plan.pa, FB_BASE);
        assert_eq!(plan.size_bytes, TILE_SIZE);
        assert_eq!(plan.pages, 4);
        assert_eq!(plan.arch, arch);
    }
}

#[test]
fn plan_refuses_before_write_on_bad_va_and_pa() {
    let alloc = fixture_alloc(ScanoutArch::Ampere);
    // 1024-aligned but not 4 KiB-aligned: presenter passes, step 2 refuses.
    let mut steps = S2SlotSteps::new();
    let mut io = MockIo::refusing_install();
    let mut arena = [0u64; 4096];
    let mut writes = [V2Write {
        offset: 0,
        value: 0,
    }; 256];
    let err = step2_gmmu_map(
        &mut io,
        &mut steps,
        &alloc,
        ScanoutArch::Ampere,
        FB_BASE,
        VA + 0x800,
        &mut arena,
        0x8000_0000,
        WriteScratch::V2(&mut writes),
    )
    .unwrap_err();
    assert_eq!(err, RegisterError::MisalignedVa);
    assert!(
        arena.iter().all(|&w| w == 0),
        "refusal must not write arena"
    );
    assert_eq!(steps.map, None);

    // PA outside the allocation refuses via the presenter contract.
    let err = plan_gmmu_map(&alloc, ScanoutArch::Ampere, FB_BASE + 0x3000, VA).unwrap_err();
    assert!(matches!(err, RegisterError::BadBacking(_)), "{err:?}");
}

#[test]
fn step2_builds_and_verifies_then_refuses_at_install() {
    let alloc = fixture_alloc(ScanoutArch::Ampere);
    let mut steps = S2SlotSteps::new();
    let mut io = MockIo::refusing_install();
    let mut arena = [0u64; 8192];
    let mut writes = [V2Write {
        offset: 0,
        value: 0,
    }; 512];
    let err = step2_gmmu_map(
        &mut io,
        &mut steps,
        &alloc,
        ScanoutArch::Ampere,
        FB_BASE,
        VA,
        &mut arena,
        0x8000_0000,
        WriteScratch::V2(&mut writes),
    )
    .unwrap_err();
    assert_eq!(err, RegisterError::CapabilityRefused);
    let plan = steps.map.expect("state marked before install attempt");
    verify_gmmu_map(&arena, 0x8000_0000, &plan).expect("arena verifies");
    // Unwind: unmap, then step-1 undo. Clear zeroes every leaf.
    assert_eq!(
        steps.unwind_order(),
        [
            Some(UnwindAction::UnmapGmmu(plan)),
            Some(UnwindAction::UndoStep1),
            None
        ]
    );
    match steps.unwind_next() {
        Some(UnwindAction::UnmapGmmu(p)) => {
            assert_eq!(
                clear_gmmu_map(&mut arena, 0x8000_0000, &p).unwrap(),
                plan.pages
            );
        }
        other => panic!("expected unmap first, got {other:?}"),
    }
    assert_eq!(steps.unwind_next(), Some(UnwindAction::UndoStep1));
    assert_eq!(steps.unwind_next(), None);
}

#[test]
fn both_arch_map_happy_path_decode_verified() {
    for arch in [ScanoutArch::Ampere, ScanoutArch::Blackwell] {
        let alloc = fixture_alloc(arch);
        let mut steps = S2SlotSteps::new();
        let mut io = MockIo::refusing_install();
        io.install_ok = true;
        let mut arena = [0u64; 8192];
        let mut writes = [V2Write {
            offset: 0,
            value: 0,
        }; 512];
        let scratch = match arch {
            ScanoutArch::Ampere => WriteScratch::V2(&mut writes),
            ScanoutArch::Blackwell => WriteScratch::V3(&mut writes),
        };
        step2_gmmu_map(
            &mut io,
            &mut steps,
            &alloc,
            arch,
            FB_BASE,
            VA,
            &mut arena,
            0x8000_0000,
            scratch,
        )
        .expect("map happy path");
        assert_eq!(io.installed_root, Some(0x8000_0000));
        assert!(steps.map_verified, "walk-verify recorded before install");
        let plan = steps.map.expect("plan marked");
        verify_gmmu_map(&arena, 0x8000_0000, &plan).expect("both-arch decode verify");
    }
}

#[test]
fn refuse_before_write_leaves_arena_byte_identical() {
    for arch in [ScanoutArch::Ampere, ScanoutArch::Blackwell] {
        let alloc = fixture_alloc(arch);
        for (phys_base, backing_va) in [
            (FB_BASE, VA + 0x800),
            (FB_BASE + TILE_SIZE, VA),
            (FB_BASE, 0),
        ] {
            let mut steps = S2SlotSteps::new();
            let mut io = MockIo::refusing_install();
            let mut arena = [0xA5A5_5A5A_1234_5678u64; 512];
            let before = arena;
            let mut writes = [V3Write {
                offset: 0,
                value: 0,
            }; 512];
            let scratch = match arch {
                ScanoutArch::Ampere => WriteScratch::V2(&mut writes),
                ScanoutArch::Blackwell => WriteScratch::V3(&mut writes),
            };
            let result = step2_gmmu_map(
                &mut io,
                &mut steps,
                &alloc,
                arch,
                phys_base,
                backing_va,
                &mut arena,
                0x8000_0000,
                scratch,
            );
            assert!(result.is_err(), "{arch:?} {phys_base:#x} {backing_va:#x}");
            assert_eq!(arena, before, "refusal wrote arena bytes");
            assert_eq!(steps.map, None, "refusal marked a plan");
        }
    }
}

#[test]
fn step3_zero_alloc_handle_refuses_unmarked() {
    let alloc = fixture_alloc(ScanoutArch::Ampere);
    let mut steps = S2SlotSteps::new();
    let mut io = MockIo::refusing_install();
    io.alloc_handle = 0;
    steps
        .mark_mapped(plan_gmmu_map(&alloc, ScanoutArch::Ampere, FB_BASE, VA).unwrap())
        .unwrap();
    steps.mark_verified().unwrap();
    assert_eq!(
        step3_ctxdma_bind(&mut io, &mut steps, &alloc),
        Err(RegisterError::ZeroHandle)
    );
    assert_eq!(io.bind_calls, 0, "zero handle must not bind");
    assert_eq!(steps.ctxdma, None, "zero handle must not mark bound");
}

#[test]
fn step2_install_ok_when_capability_allows() {
    let alloc = fixture_alloc(ScanoutArch::Blackwell);
    let mut steps = S2SlotSteps::new();
    let mut io = MockIo::refusing_install();
    io.install_ok = true;
    let mut arena = [0u64; 8192];
    let mut writes = [V3Write {
        offset: 0,
        value: 0,
    }; 512];
    step2_gmmu_map(
        &mut io,
        &mut steps,
        &alloc,
        ScanoutArch::Blackwell,
        FB_BASE,
        VA,
        &mut arena,
        0x8000_0000,
        WriteScratch::V3(&mut writes),
    )
    .expect("step2 v3");
    assert_eq!(io.installed_root, Some(0x8000_0000));
    let plan = steps.map.unwrap();
    verify_gmmu_map(&arena, 0x8000_0000, &plan).expect("v3 arena verifies");
}

#[test]
fn step2_double_map_refused_state_unchanged() {
    let alloc = fixture_alloc(ScanoutArch::Ampere);
    let mut steps = S2SlotSteps::new();
    let plan = plan_gmmu_map(&alloc, ScanoutArch::Ampere, FB_BASE, VA).unwrap();
    steps.mark_mapped(plan).unwrap();
    assert_eq!(steps.mark_mapped(plan), Err(RegisterError::AlreadyMapped));
    assert_eq!(steps.map, Some(plan));
}

#[test]
fn step3_requires_map_and_known_channel() {
    let alloc = fixture_alloc(ScanoutArch::Ampere);
    let mut steps = S2SlotSteps::new();
    let mut io = MockIo::refusing_install();
    assert_eq!(
        step3_ctxdma_bind(&mut io, &mut steps, &alloc),
        Err(RegisterError::NotMapped)
    );
    steps
        .mark_mapped(plan_gmmu_map(&alloc, ScanoutArch::Ampere, FB_BASE, VA).unwrap())
        .unwrap();
    assert_eq!(
        step3_ctxdma_bind(&mut io, &mut steps, &alloc),
        Err(RegisterError::UnverifiedMap)
    );
    assert_eq!(
        io.alloc_calls, 0,
        "unverified walk must refuse before RM alloc"
    );
    steps.mark_verified().unwrap();
    io.channel = 0;
    assert_eq!(
        step3_ctxdma_bind(&mut io, &mut steps, &alloc),
        Err(RegisterError::ZeroChannel)
    );
    assert_eq!(
        io.alloc_calls, 0,
        "zero channel must refuse before RM alloc"
    );
    assert_eq!(steps.ctxdma, None);
}

#[test]
fn step3_happy_path_marks_bound() {
    let alloc = fixture_alloc(ScanoutArch::Ampere);
    let mut steps = S2SlotSteps::new();
    let mut io = MockIo::refusing_install();
    steps
        .mark_mapped(plan_gmmu_map(&alloc, ScanoutArch::Ampere, FB_BASE, VA).unwrap())
        .unwrap();
    steps.mark_verified().unwrap();
    step3_ctxdma_bind(&mut io, &mut steps, &alloc).expect("bind");
    assert_eq!(steps.ctxdma, Some(0xBEEF_0001));
    assert_eq!(steps.channel, Some(0xC67E_0000));
    assert_eq!(io.bind_calls, 1);
    let plan = plan_ctxdma_bind(&alloc, 0xC67E_0000).unwrap();
    assert_eq!(plan.pa, FB_BASE);
    assert_eq!(plan.limit_inclusive, FB_BASE + TILE_SIZE - 1);
    assert_ne!(plan.flags & 0x0002_0000, 0, "pitch-kind surface flag set");
}

#[test]
fn step3_alloc_refused_is_fail_closed_unmarked() {
    let alloc = fixture_alloc(ScanoutArch::Ampere);
    let mut steps = S2SlotSteps::new();
    let mut io = MockIo::refusing_install();
    io.alloc_ok = false;
    steps
        .mark_mapped(plan_gmmu_map(&alloc, ScanoutArch::Ampere, FB_BASE, VA).unwrap())
        .unwrap();
    steps.mark_verified().unwrap();
    assert_eq!(
        step3_ctxdma_bind(&mut io, &mut steps, &alloc),
        Err(RegisterError::CapabilityRefused)
    );
    assert_eq!(steps.ctxdma, None, "nothing allocated, nothing marked");
    let plan = steps.map.expect("map still marked");
    assert_eq!(steps.unwind_next(), Some(UnwindAction::UnmapGmmu(plan)));
}

#[test]
fn unwind_failure_at_every_step_exact_reverse() {
    let alloc = fixture_alloc(ScanoutArch::Ampere);
    let plan = plan_gmmu_map(&alloc, ScanoutArch::Ampere, FB_BASE, VA).unwrap();

    // Failure at step 2 entry (step 1 done only): undo step 1.
    let mut s = S2SlotSteps::new();
    assert_eq!(s.unwind_next(), Some(UnwindAction::UndoStep1));
    assert_eq!(s.unwind_next(), None);

    // Failure at step 3 entry (mapped): unmap, then undo.
    let mut s = S2SlotSteps::new();
    s.mark_mapped(plan).unwrap();
    assert_eq!(s.unwind_next(), Some(UnwindAction::UnmapGmmu(plan)));
    assert_eq!(s.unwind_next(), Some(UnwindAction::UndoStep1));
    assert_eq!(s.unwind_next(), None);

    // Bind failure (bound marked): free ctxdma FIRST, then unmap, then undo.
    let mut s = S2SlotSteps::new();
    let mut io = MockIo::refusing_install();
    io.bind_ok = false;
    s.mark_mapped(plan).unwrap();
    s.mark_verified().unwrap();
    assert_eq!(
        step3_ctxdma_bind(&mut io, &mut s, &alloc),
        Err(RegisterError::CapabilityRefused)
    );
    assert_eq!(s.unwind_next(), Some(UnwindAction::FreeCtxdma(0xBEEF_0001)));
    assert_eq!(s.unwind_next(), Some(UnwindAction::UnmapGmmu(plan)));
    assert_eq!(s.unwind_next(), Some(UnwindAction::UndoStep1));
    assert_eq!(s.unwind_next(), None);
    assert_eq!(s.ctxdma, None);
    assert_eq!(s.map, None);
}

#[test]
fn arch_mismatch_refuses_before_write() {
    let alloc = fixture_alloc(ScanoutArch::Ampere);
    let mut steps = S2SlotSteps::new();
    let mut io = MockIo::refusing_install();
    let mut arena = [0u64; 4096];
    let mut writes = [V3Write {
        offset: 0,
        value: 0,
    }; 64];
    let err = step2_gmmu_map(
        &mut io,
        &mut steps,
        &alloc,
        ScanoutArch::Ampere,
        FB_BASE,
        VA,
        &mut arena,
        0x8000_0000,
        WriteScratch::V3(&mut writes),
    )
    .unwrap_err();
    assert_eq!(err, RegisterError::ArchMismatch);
    assert!(arena.iter().all(|&w| w == 0));
}

#[test]
fn step3_never_binds_from_unverified_walk() {
    // M5 invariant: a marked-but-never-verified plan (step 2
    // bypassed or failed before walk-verify) can never reach the
    // RM alloc/bind calls, via either entry point.
    let alloc = fixture_alloc(ScanoutArch::Ampere);
    let mut steps = S2SlotSteps::new();
    let mut io = MockIo::refusing_install();
    steps
        .mark_mapped(plan_gmmu_map(&alloc, ScanoutArch::Ampere, FB_BASE, VA).unwrap())
        .unwrap();
    assert!(!steps.map_verified);
    assert_eq!(
        step3_ctxdma_bind(&mut io, &mut steps, &alloc),
        Err(RegisterError::UnverifiedMap)
    );
    assert_eq!(
        steps.mark_bound(0xBEEF_0001, 0xC67E_0000),
        Err(RegisterError::UnverifiedMap)
    );
    assert_eq!(io.alloc_calls, 0);
    assert_eq!(io.bind_calls, 0);
    assert_eq!(steps.ctxdma, None);
    // After verify, the same bind proceeds.
    steps.mark_verified().unwrap();
    step3_ctxdma_bind(&mut io, &mut steps, &alloc).expect("verified bind");
    assert_eq!(steps.ctxdma, Some(0xBEEF_0001));
}

#[test]
fn unwind_partial_indices_exact_reverse_and_idempotent() {
    // M4 invariant: at every partial-failure index the drain is
    // the exact reverse sequence, each action exactly once, and
    // a second drain is empty (walker clears as it emits).
    let alloc = fixture_alloc(ScanoutArch::Ampere);
    let plan = plan_gmmu_map(&alloc, ScanoutArch::Ampere, FB_BASE, VA).unwrap();
    let drain = |s: &mut S2SlotSteps| {
        let mut out = [None, None, None, None];
        for slot in out.iter_mut() {
            *slot = s.unwind_next();
        }
        out
    };

    // Index 0: step 1 only.
    let mut s = S2SlotSteps::new();
    assert_eq!(
        drain(&mut s),
        [Some(UnwindAction::UndoStep1), None, None, None]
    );
    assert_eq!(
        drain(&mut s),
        [None, None, None, None],
        "second drain empty"
    );

    // Index 1: mapped (verified or not), step 3 never ran.
    let mut s = S2SlotSteps::new();
    s.mark_mapped(plan).unwrap();
    s.mark_verified().unwrap();
    assert_eq!(
        drain(&mut s),
        [
            Some(UnwindAction::UnmapGmmu(plan)),
            Some(UnwindAction::UndoStep1),
            None,
            None
        ]
    );
    assert_eq!(
        drain(&mut s),
        [None, None, None, None],
        "second drain empty"
    );
    assert!(!s.map_verified, "unmap clears verified");

    // Index 2: bound. Mid-drain snapshot must agree with the walker.
    let mut s = S2SlotSteps::new();
    let mut io = MockIo::refusing_install();
    s.mark_mapped(plan).unwrap();
    s.mark_verified().unwrap();
    step3_ctxdma_bind(&mut io, &mut s, &alloc).expect("bind");
    assert_eq!(
        s.unwind_order(),
        [
            Some(UnwindAction::FreeCtxdma(0xBEEF_0001)),
            Some(UnwindAction::UnmapGmmu(plan)),
            Some(UnwindAction::UndoStep1)
        ]
    );
    assert_eq!(s.unwind_next(), Some(UnwindAction::FreeCtxdma(0xBEEF_0001)));
    assert_eq!(
        s.unwind_order(),
        [
            Some(UnwindAction::UnmapGmmu(plan)),
            Some(UnwindAction::UndoStep1),
            None
        ],
        "snapshot after first action shows the remaining reverse tail"
    );
    assert_eq!(s.unwind_next(), Some(UnwindAction::UnmapGmmu(plan)));
    assert_eq!(s.unwind_next(), Some(UnwindAction::UndoStep1));
    assert_eq!(s.unwind_next(), None);
    assert_eq!(
        drain(&mut s),
        [None, None, None, None],
        "second drain empty"
    );
}

#[test]
fn multi_slot_undo_b_leaves_a_and_shared_intermediates_intact() {
    // Shared-intermediate semantics (P2 follow-up): A and B share
    // the root PDE3 page and the PDE2/PDE1 table pages (VAs 2 MiB
    // apart share bits 47:29); only PDE0/PTE tables and leaf words
    // are per-slot. Undo of B must zero ONLY B's leaf PTE words
    // (core `clear_gmmu_map`): shared intermediates stay
    // byte-identical, A still walk-verifies, B's leaves read
    // invalid. No refcounting: intermediates are never zeroed on
    // undo, and the arena is session-lifetime (no reclamation).
    let alloc_a = fixture_alloc(ScanoutArch::Ampere);
    let handle_b = AllocationHandle {
        id: 8,
        kind: PhysicalSegmentKind::VramInvisible,
        base: FB_BASE + TILE_SIZE,
        size: TILE_SIZE,
        pinned: true,
        evictable: false,
    };
    let geometry = ScanoutGeometry {
        width: 64,
        height: 64,
        bytes_per_pixel: 4,
        pitch_bytes: 256,
        layout: ScanoutLayout::Pitch,
    };
    let alloc_b = ScanoutAlloc::bind(ScanoutArch::Ampere, &handle_b, geometry).expect("fixture B");
    let plan_a = plan_gmmu_map(&alloc_a, ScanoutArch::Ampere, FB_BASE, VA).unwrap();
    let plan_b = plan_gmmu_map(
        &alloc_b,
        ScanoutArch::Ampere,
        FB_BASE + TILE_SIZE,
        VA + 0x20_0000,
    )
    .unwrap();

    for bound_b in [false, true] {
        let mut arena = [0u64; 8192];
        let mut writes_a = [V2Write {
            offset: 0,
            value: 0,
        }; 512];
        let mut writes_b = [V2Write {
            offset: 0,
            value: 0,
        }; 512];
        let (na, nb) = {
            let mut builder = crate::gpu::gmmu_ga10x::PageTableBuilder::new(
                &mut arena,
                0x8000_0000,
                crate::gpu::gmmu_ga10x::PdeAperture::SystemCoherent,
            )
            .unwrap();
            let attr =
                crate::gpu::gmmu_ga10x::MapAttr::default_vram(crate::gpu::gmmu_ga10x::PageSize::K4);
            let na = builder
                .map_range(plan_a.va, plan_a.pa, plan_a.size_bytes, attr, &mut writes_a)
                .unwrap();
            let nb = builder
                .map_range(plan_b.va, plan_b.pa, plan_b.size_bytes, attr, &mut writes_b)
                .unwrap();
            (na, nb)
        };
        apply_writes(
            &mut arena,
            0x8000_0000,
            false,
            writes_a.iter().take(na).map(|w| (w.offset, w.value)),
        )
        .unwrap();
        apply_writes(
            &mut arena,
            0x8000_0000,
            false,
            writes_b.iter().take(nb).map(|w| (w.offset, w.value)),
        )
        .unwrap();
        verify_gmmu_map(&arena, 0x8000_0000, &plan_a).expect("A verifies pre-undo");
        verify_gmmu_map(&arena, 0x8000_0000, &plan_b).expect("B verifies pre-undo");
        let snapshot = arena;

        // B leaf word indices (pre-clear) for the byte-identical diff.
        let mut b_leaves = [0usize; 8];
        for (i, va) in (0..plan_b.pages)
            .map(|i| plan_b.va + i * PAGE_BYTES)
            .enumerate()
        {
            let (word, _) = walk_v2_leaf(&snapshot, 0x8000_0000, va).unwrap();
            let slot = b_leaves.get_mut(i).unwrap();
            *slot = word;
        }

        // Slot B fails: at index 2 (mapped only) or index 3 (bound).
        // Drain B's unwind in exact reverse, executing UnmapGmmu
        // via the plan-scoped core clear (the glue's required op).
        let mut steps_b = S2SlotSteps::new();
        steps_b.mark_mapped(plan_b).unwrap();
        steps_b.mark_verified().unwrap();
        if bound_b {
            let mut io = MockIo::refusing_install();
            step3_ctxdma_bind(&mut io, &mut steps_b, &alloc_b).expect("B bind");
        }
        let mut actions = [None, None, None, None];
        for action in actions.iter_mut() {
            *action = steps_b.unwind_next();
            if let Some(UnwindAction::UnmapGmmu(plan)) = *action {
                assert_eq!(plan, plan_b);
                assert_eq!(
                    clear_gmmu_map(&mut arena, 0x8000_0000, &plan).unwrap(),
                    plan_b.pages,
                    "every B leaf cleared"
                );
            }
        }
        if bound_b {
            assert_eq!(
                actions.first(),
                Some(&Some(UnwindAction::FreeCtxdma(0xBEEF_0001)))
            );
        }
        assert_eq!(actions.get(3), Some(&None));

        // A intact: walk-verifies, and every arena word outside
        // B's leaf set is byte-identical to the pre-undo snapshot
        // (shared intermediates included). B leaves are zero.
        verify_gmmu_map(&arena, 0x8000_0000, &plan_a).expect("A verifies post-undo");
        for (i, (now, before)) in arena.iter().zip(snapshot.iter()).enumerate() {
            if b_leaves.iter().take(plan_b.pages as usize).any(|&w| w == i) {
                assert_eq!(*now, 0, "B leaf word {i} zeroed");
            } else {
                assert_eq!(now, before, "word {i} outside B leaves must be identical");
            }
        }
    }
}

fn fixture_alloc_at(id: u32, base: u64) -> ScanoutAlloc {
    let geometry = ScanoutGeometry {
        width: 64,
        height: 64,
        bytes_per_pixel: 4,
        pitch_bytes: 256,
        layout: ScanoutLayout::Pitch,
    };
    let handle = AllocationHandle {
        id,
        kind: PhysicalSegmentKind::VramInvisible,
        base,
        size: TILE_SIZE,
        pinned: true,
        evictable: false,
    };
    ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, geometry).expect("fixture bind")
}

#[test]
fn sequential_slots_coexist_on_persistent_builder() {
    // Roadmap s11.7 Item 2(a): two slots mapped sequentially
    // through ONE persistent-builder session (shared arena, one
    // root) must BOTH stay walkable afterwards — the fresh-builder
    // per-call step2 path re-zeros the root and cannot do this.
    let alloc_a = fixture_alloc_at(7, FB_BASE);
    let alloc_b = fixture_alloc_at(8, FB_BASE + TILE_SIZE);
    let plan_a = plan_gmmu_map(&alloc_a, ScanoutArch::Ampere, FB_BASE, VA).unwrap();
    let plan_b = plan_gmmu_map(
        &alloc_b,
        ScanoutArch::Ampere,
        FB_BASE + TILE_SIZE,
        VA + 0x20_0000,
    )
    .unwrap();
    let mut arena = [0u64; 16384];
    let mut writes = [V2Write {
        offset: 0,
        value: 0,
    }; 512];
    {
        let mut session =
            GmmuRegistrationSession::new(ScanoutArch::Ampere, &mut arena, 0x8000_0000).unwrap();
        session
            .map_slot(0, plan_a, WriteScratch::V2(&mut writes))
            .unwrap();
        session
            .map_slot(1, plan_b, WriteScratch::V2(&mut writes))
            .unwrap();
        session.verify_slot(0).unwrap();
        session.verify_slot(1).unwrap();
        assert_eq!(session.plan(0), Some(plan_a));
        assert_eq!(session.plan(1), Some(plan_b));
    }
    // Free-function cross-check on the same arena bytes.
    verify_gmmu_map(&arena, 0x8000_0000, &plan_a).unwrap();
    verify_gmmu_map(&arena, 0x8000_0000, &plan_b).unwrap();
}

#[test]
fn session_clear_one_slot_leaves_other_byte_identical() {
    let alloc_a = fixture_alloc_at(7, FB_BASE);
    let alloc_b = fixture_alloc_at(8, FB_BASE + TILE_SIZE);
    let plan_a = plan_gmmu_map(&alloc_a, ScanoutArch::Ampere, FB_BASE, VA).unwrap();
    let plan_b = plan_gmmu_map(
        &alloc_b,
        ScanoutArch::Ampere,
        FB_BASE + TILE_SIZE,
        VA + 0x20_0000,
    )
    .unwrap();
    let mut arena = [0u64; 16384];
    let mut writes = [V2Write {
        offset: 0,
        value: 0,
    }; 512];
    {
        let mut session =
            GmmuRegistrationSession::new(ScanoutArch::Ampere, &mut arena, 0x8000_0000).unwrap();
        session
            .map_slot(0, plan_a, WriteScratch::V2(&mut writes))
            .unwrap();
        session
            .map_slot(1, plan_b, WriteScratch::V2(&mut writes))
            .unwrap();
        assert_eq!(
            session
                .clear_slot(1, WriteScratch::V2(&mut writes))
                .unwrap(),
            plan_b.pages
        );
        session.verify_slot(0).expect("A intact after B clear");
        assert!(session.verify_slot(1).is_err(), "B gone after clear");
        assert_eq!(session.plan(1), None);
        // Remap B's slot with a fresh plan on the same session.
        session
            .map_slot(1, plan_b, WriteScratch::V2(&mut writes))
            .unwrap();
        session.verify_slot(1).unwrap();
    }
    verify_gmmu_map(&arena, 0x8000_0000, &plan_a).expect("A verifies at end");
    verify_gmmu_map(&arena, 0x8000_0000, &plan_b).expect("B remap verifies");
}

#[test]
fn session_refuses_double_map_bad_slot_and_exact_overlap() {
    let alloc_a = fixture_alloc_at(7, FB_BASE);
    let alloc_b = fixture_alloc_at(8, FB_BASE + TILE_SIZE);
    let plan_a = plan_gmmu_map(&alloc_a, ScanoutArch::Ampere, FB_BASE, VA).unwrap();
    let plan_b = plan_gmmu_map(
        &alloc_b,
        ScanoutArch::Ampere,
        FB_BASE + TILE_SIZE,
        VA + 0x20_0000,
    )
    .unwrap();
    let plan_overlap =
        plan_gmmu_map(&alloc_b, ScanoutArch::Ampere, FB_BASE + TILE_SIZE, VA).unwrap();
    let mut arena = [0u64; 16384];
    let mut writes = [V2Write {
        offset: 0,
        value: 0,
    }; 512];
    let mut session =
        GmmuRegistrationSession::new(ScanoutArch::Ampere, &mut arena, 0x8000_0000).unwrap();
    session
        .map_slot(0, plan_a, WriteScratch::V2(&mut writes))
        .unwrap();
    assert_eq!(
        session.map_slot(0, plan_b, WriteScratch::V2(&mut writes)),
        Err(RegisterError::AlreadyMapped)
    );
    assert_eq!(
        session.map_slot(4, plan_b, WriteScratch::V2(&mut writes)),
        Err(RegisterError::BadSlot)
    );
    assert!(
        session
            .map_slot(1, plan_overlap, WriteScratch::V2(&mut writes))
            .is_err(),
        "exact leaf double-map across slots must refuse at map time"
    );
    assert_eq!(session.plan(1), None, "refused map stores no plan");
    session.verify_slot(0).unwrap();
}

#[test]
fn verify_slot_catches_corrupted_leaf() {
    // Pins verify_slot's builder-lookup walk (Helper 5 O3b
    // surviving mutant): corrupting one leaf through the
    // session's own builder must make verify_slot fail, not
    // trust the stored plan.
    let alloc = fixture_alloc_at(7, FB_BASE);
    let plan = plan_gmmu_map(&alloc, ScanoutArch::Ampere, FB_BASE, VA).unwrap();
    let mut arena = [0u64; 16384];
    let mut writes = [V2Write {
        offset: 0,
        value: 0,
    }; 512];
    let mut session =
        GmmuRegistrationSession::new(ScanoutArch::Ampere, &mut arena, 0x8000_0000).unwrap();
    session
        .map_slot(0, plan, WriteScratch::V2(&mut writes))
        .unwrap();
    session.verify_slot(0).unwrap();
    match &mut session.builder {
        SessionBuilder::V2(builder) => {
            builder
                .unmap_range(plan.va, PAGE_BYTES, PageSize::K4, &mut writes)
                .unwrap();
        }
        SessionBuilder::V3(_) => panic!("Ampere session expected"),
    }
    assert_eq!(
        session.verify_slot(0),
        Err(RegisterError::VerifyMismatch),
        "verify_slot must walk leaves, not trust the stored plan"
    );
}

fn reported_fixture() -> ReportedReserves {
    ReportedReserves::new(
        0x1000_0000,
        Some((0x0C00_0000, 0x0400_0000)),
        Some((0x0800_0000, 0x0100_0000)),
        Some((0x0200_0000, 0x0010_0000)),
        None,
        None,
    )
    .expect("fixture ranges valid")
}

fn caller_fixture() -> [ReserveSpec; 3] {
    [
        (ReserveKind::Wpr, 0x0C00_0000, 0x0400_0000),
        (ReserveKind::Gfw, 0x0800_0000, 0x0100_0000),
        (ReserveKind::DisplayCarve, 0x0200_0000, 0x0010_0000),
    ]
}

#[test]
fn attest_happy_and_from_wpr_meta() {
    let reported = reported_fixture();
    attest_reserve_set(&reported, &caller_fixture(), true).expect("exact attestation");
    // Unattested completeness never passes, even with exact ranges.
    assert_eq!(
        attest_reserve_set(&reported, &caller_fixture(), false),
        Err(ReserveAttestError::AttestationMissing)
    );
    // WPR range sourced from the boot WPR meta carveout base
    // (gsp_fw_rsvd_start .. fb_size per OGKM; see F1 test below).
    let meta = crate::gpu::ga10x_wpr_meta::WprMetaV1 {
        fb_size: 0x1000_0000,
        gsp_fw_rsvd_start: 0x0C00_0000,
        gsp_fw_wpr_start: 0x0C00_0000,
        gsp_fw_wpr_end: 0x1000_0000,
        ..Default::default()
    };
    let reported = ReportedReserves::from_wpr_meta(&meta, None, None, None, None);
    assert_eq!(reported.wpr(), Some((0x0C00_0000, 0x0400_0000)));
    assert_eq!(reported.fb_size(), 0x1000_0000);
    assert_eq!(reported.gfw(), None);
    assert_eq!(reported.display_carve(), None);
    assert_eq!(reported.vga(), None);
    assert_eq!(reported.inst_vram(), None);
    // Caller inventing a GFW range with no reported source refuses.
    let caller = [
        (ReserveKind::Wpr, 0x0C00_0000, 0x0400_0000),
        (ReserveKind::Gfw, 0x0800_0000, 0x0100_0000),
    ];
    assert_eq!(
        attest_reserve_set(&reported, &caller, true),
        Err(ReserveAttestError::UnverifiedCallerRange)
    );
}

#[test]
fn attest_rejects_mismatch_overlap_oob_zero_and_too_many() {
    let reported = reported_fixture();
    // Trust-caller-only mutant target: caller range differs from reported.
    let mut caller = caller_fixture();
    caller[0].1 -= 0x1000;
    assert_eq!(
        attest_reserve_set(&reported, &caller, true),
        Err(ReserveAttestError::Mismatch)
    );
    // Missing a required kind entirely.
    assert_eq!(
        attest_reserve_set(&reported, &caller_fixture()[..2], true),
        Err(ReserveAttestError::Mismatch)
    );
    // Overlapping-range mutant target: caller GFW overlaps WPR.
    let overlap = [
        (ReserveKind::Wpr, 0x0C00_0000, 0x0400_0000),
        (ReserveKind::Gfw, 0x0E00_0000, 0x0100_0000),
        (ReserveKind::DisplayCarve, 0x0200_0000, 0x0010_0000),
    ];
    assert_eq!(
        attest_reserve_set(&reported, &overlap, true),
        Err(ReserveAttestError::Overlap)
    );
    // Zero-length and out-of-FB caller ranges.
    let zero = [
        (ReserveKind::Wpr, 0x0C00_0000, 0),
        (ReserveKind::Gfw, 0x0800_0000, 0x0100_0000),
        (ReserveKind::DisplayCarve, 0x0200_0000, 0x0010_0000),
    ];
    assert_eq!(
        attest_reserve_set(&reported, &zero, true),
        Err(ReserveAttestError::ZeroSize)
    );
    let oob = [
        (ReserveKind::Wpr, 0x0F00_0000, 0x0200_0000),
        (ReserveKind::Gfw, 0x0800_0000, 0x0100_0000),
        (ReserveKind::DisplayCarve, 0x0200_0000, 0x0010_0000),
    ];
    assert_eq!(
        attest_reserve_set(&reported, &oob, true),
        Err(ReserveAttestError::OutOfFb)
    );
    // Reported-side overlap refuses even if the caller mirrors it.
    let mut bad_reported = reported_fixture();
    bad_reported.gfw = Some((0x0E00_0000, 0x0100_0000));
    assert_eq!(
        attest_reserve_set(&bad_reported, &overlap, true),
        Err(ReserveAttestError::Overlap)
    );
    // Exceeding the reserve-set entry bound refuses.
    let five = [
        (ReserveKind::Wpr, 0x0C00_0000, 0x0400_0000),
        (ReserveKind::Gfw, 0x0800_0000, 0x0100_0000),
        (ReserveKind::DisplayCarve, 0x0200_0000, 0x0010_0000),
        (ReserveKind::Other, 0x0100_0000, 0x0010_0000),
        (ReserveKind::Other, 0x0110_0000, 0x0010_0000),
    ];
    assert_eq!(
        attest_reserve_set(&reported, &five, true),
        Err(ReserveAttestError::TooManyEntries)
    );
    // Exact duplicate caller entries refuse.
    let dup = [
        (ReserveKind::Wpr, 0x0C00_0000, 0x0400_0000),
        (ReserveKind::Wpr, 0x0C00_0000, 0x0400_0000),
    ];
    assert_eq!(
        attest_reserve_set(&reported, &dup, true),
        Err(ReserveAttestError::Duplicate)
    );
}

#[test]
fn reported_wpr_covers_rsvd_start_below_wpr_start() {
    // F1 (E5): OGKM reserves [gspFwRsvdStart, fbSize) where
    // gspFwRsvdStart == nonWprHeapOffset sits BELOW gspFwWprStart
    // (kernel_gsp_tu102.c:675,1345; gsp_fw_wpr_meta.h diagram).
    // Reporting only [gspFwWprStart, ...) leaves the non-WPR heap
    // allocatable as scanout.
    let meta = crate::gpu::ga10x_wpr_meta::WprMetaV1 {
        fb_size: 0x1000_0000,
        gsp_fw_rsvd_start: 0x0B00_0000,
        non_wpr_heap_offset: 0x0B00_0000,
        gsp_fw_wpr_start: 0x0C00_0000,
        gsp_fw_wpr_end: 0x1000_0000,
        ..Default::default()
    };
    let reported = ReportedReserves::from_wpr_meta(&meta, None, None, None, None);
    assert_eq!(reported.wpr(), Some((0x0B00_0000, 0x0500_0000)));
    // A caller reserving only the old undercovered range mismatches.
    let undercovered = [(ReserveKind::Wpr, 0x0C00_0000, 0x0400_0000)];
    assert_eq!(
        attest_reserve_set(&reported, &undercovered, true),
        Err(ReserveAttestError::Mismatch)
    );
    let exact = [(ReserveKind::Wpr, 0x0B00_0000, 0x0500_0000)];
    attest_reserve_set(&reported, &exact, true).expect("full carveout attests");
}

#[test]
fn attest_rejects_vacuous_unsourced_and_zero_fb() {
    // F4 (E5): empty caller + complete=true against an unsourced
    // set (or zero FB) must never attest Ok.
    let unsourced = ReportedReserves {
        fb_size: 0x1000_0000,
        wpr: None,
        gfw: None,
        display_carve: None,
        vga: None,
        inst_vram: None,
    };
    assert_eq!(
        attest_reserve_set(&unsourced, &[], true),
        Err(ReserveAttestError::AttestationMissing)
    );
    let zero_fb = ReportedReserves {
        fb_size: 0,
        wpr: None,
        gfw: None,
        display_carve: None,
        vga: None,
        inst_vram: None,
    };
    assert_eq!(
        attest_reserve_set(&zero_fb, &[], true),
        Err(ReserveAttestError::OutOfFb)
    );
    let zero_fb_sourced = ReportedReserves {
        fb_size: 0,
        wpr: Some((0x1000, 0x1000)),
        gfw: None,
        display_carve: None,
        vga: None,
        inst_vram: None,
    };
    assert_eq!(
        attest_reserve_set(&zero_fb_sourced, &[], true),
        Err(ReserveAttestError::OutOfFb)
    );
}

#[test]
fn reported_gfw_overlapping_non_wpr_heap_refuses() {
    // B/E5 follow-up: with the carveout reported from
    // gspFwRsvdStart, a sourced GFW or display-carve range that
    // overlaps the non-WPR heap span [rsvd_start, wpr_start)
    // overlaps the reported WPR carveout and must refuse.
    let reported = ReportedReserves {
        fb_size: 0x1000_0000,
        wpr: Some((0x0B00_0000, 0x0500_0000)),
        gfw: Some((0x0B80_0000, 0x0010_0000)),
        display_carve: None,
        vga: None,
        inst_vram: None,
    };
    let caller = [
        (ReserveKind::Wpr, 0x0B00_0000, 0x0500_0000),
        (ReserveKind::Gfw, 0x0B80_0000, 0x0010_0000),
    ];
    assert_eq!(
        attest_reserve_set(&reported, &caller, true),
        Err(ReserveAttestError::Overlap)
    );
    let mut reported_carve = reported;
    reported_carve.gfw = None;
    reported_carve.display_carve = Some((0x0B80_0000, 0x0010_0000));
    let caller_carve = [
        (ReserveKind::Wpr, 0x0B00_0000, 0x0500_0000),
        (ReserveKind::DisplayCarve, 0x0B80_0000, 0x0010_0000),
    ];
    assert_eq!(
        attest_reserve_set(&reported_carve, &caller_carve, true),
        Err(ReserveAttestError::Overlap)
    );
}

#[test]
fn reported_new_validates_ranges() {
    // R2: the validated constructor refuses zero FB, zero-size,
    // out-of-FB, and overlapping reported ranges.
    assert!(ReportedReserves::new(0, None, None, None, None, None).is_none());
    assert!(ReportedReserves::new(0x1000, Some((0, 0)), None, None, None, None).is_none());
    assert!(ReportedReserves::new(0x1000, Some((0x800, 0x1000)), None, None, None, None).is_none());
    assert!(ReportedReserves::new(
        0x10000,
        Some((0, 0x8000)),
        Some((0x4000, 0x8000)),
        None,
        None,
        None,
    )
    .is_none());
    let ok = ReportedReserves::new(
        0x10000,
        Some((0, 0x8000)),
        None,
        None,
        Some((0x8000, 0x8000)),
        None,
    )
    .expect("disjoint in-FB ranges construct");
    assert_eq!(ok.fb_size(), 0x10000);
    assert_eq!(ok.vga(), Some((0x8000, 0x8000)));
}

#[test]
fn attest_vga_and_inst_vram_are_required_kinds() {
    // R3: the live cited set (Vga at fb - vga_size, InstVram at
    // its fixed base/size, kernel ampere.rs) is attested, not
    // generic-only. Caller omitting or misranging either kind
    // mismatches; inventing Vga against an unsourced reported
    // range refuses unverified.
    let reported = ReportedReserves::new(
        0x1000_0000,
        Some((0x0C00_0000, 0x0100_0000)),
        None,
        None,
        Some((0x0FFE_0000, 0x0002_0000)),
        Some((0x0200_0000, 0x0001_0000)),
    )
    .expect("cited ranges valid");
    let exact = [
        (ReserveKind::Wpr, 0x0C00_0000, 0x0100_0000),
        (ReserveKind::Vga, 0x0FFE_0000, 0x0002_0000),
        (ReserveKind::InstVram, 0x0200_0000, 0x0001_0000),
    ];
    attest_reserve_set(&reported, &exact, true).expect("exact cited set attests");
    // Missing Vga (the pre-R3 permissive case) now mismatches.
    assert_eq!(
        attest_reserve_set(&reported, &exact[..1], true),
        Err(ReserveAttestError::Mismatch)
    );
    // Missing InstVram mismatches.
    let no_inst = [exact[0], exact[1]];
    assert_eq!(
        attest_reserve_set(&reported, &no_inst, true),
        Err(ReserveAttestError::Mismatch)
    );
    // Wrong-range Vga mismatches.
    let wrong_vga = [
        exact[0],
        (ReserveKind::Vga, 0x0F00_0000, 0x0002_0000),
        exact[2],
    ];
    assert_eq!(
        attest_reserve_set(&reported, &wrong_vga, true),
        Err(ReserveAttestError::Mismatch)
    );
    // Invented Vga against an unsourced reported range refuses.
    let wpr_only = ReportedReserves::new(
        0x1000_0000,
        Some((0x0C00_0000, 0x0100_0000)),
        None,
        None,
        None,
        None,
    )
    .expect("wpr-only valid");
    let invented = [exact[0], exact[1]];
    assert_eq!(
        attest_reserve_set(&wpr_only, &invented, true),
        Err(ReserveAttestError::UnverifiedCallerRange)
    );
    // Other passes generic validation only (documented scope):
    // a disjoint in-FB Other entry attests alongside exact kinds.
    let with_other = [exact[0], (ReserveKind::Other, 0x0100_0000, 0x0010_0000)];
    attest_reserve_set(&wpr_only, &with_other, true).expect("Other is generic-only");
}

#[test]
fn s2_arena_bound_covers_v2_and_v3_minimums() {
    assert_eq!(S2_ARENA_BYTES, V3_MIN_ARENA_WORDS * 8);
    assert_eq!(S2_ARENA_BYTES % PAGE_BYTES as usize, 0);
    let words = S2_ARENA_BYTES / 8;
    assert!(words >= V3_MIN_ARENA_WORDS);
    assert!(words >= crate::gpu::gmmu_ga10x::TABLE_4K_WORDS);
    for arch in [ScanoutArch::Ampere, ScanoutArch::Blackwell] {
        let mut arena = [0u64; S2_ARENA_BYTES / 8];
        GmmuRegistrationSession::new(arch, &mut arena, 0x8000_0000)
            .expect("core session fits the session arena bound");
    }
}

struct FixedHandleResolver(Option<usize>);

impl DxgkHandleDataResolver for FixedHandleResolver {
    fn resolve_alloc_handle_data(&self, _dxgk_handle: u64) -> Option<usize> {
        self.0
    }
}

fn validated_handle(handle: u64) -> ValidatedAllocHandle {
    ValidatedAllocHandle::validate_caller_handle(handle, &FixedHandleResolver(Some(0x2000)))
        .expect("resolved handle validates")
}

#[test]
fn validated_alloc_handle_requires_gethandledata_resolution() {
    // Zero is rejected even with a successful resolver; a nonzero
    // handle alone is not enough — a NULL callback resolution (None)
    // or zero private-data result rejects UnresolvedObject, matching
    // the DXGKCB_GETHANDLEDATA NULL => STATUS_INVALID_HANDLE contract.
    assert_eq!(
        ValidatedAllocHandle::validate_caller_handle(0, &FixedHandleResolver(Some(0x2000))),
        Err(ValidatedAllocHandleError::ZeroHandle)
    );
    assert_eq!(
        ValidatedAllocHandle::validate_caller_handle(0xABCD_1234, &FixedHandleResolver(None)),
        Err(ValidatedAllocHandleError::UnresolvedObject)
    );
    assert_eq!(
        ValidatedAllocHandle::validate_caller_handle(0xABCD_1234, &FixedHandleResolver(Some(0))),
        Err(ValidatedAllocHandleError::UnresolvedObject)
    );
    let validated = ValidatedAllocHandle::validate_caller_handle(
        0xABCD_1234,
        &FixedHandleResolver(Some(0x2000)),
    )
    .expect("resolved nonzero handle validates");
    assert_eq!(validated.dxgk_handle(), 0xABCD_1234);
}

#[test]
fn registration_identity_denies_unbound_without_planner_fallback() {
    assert_eq!(
        registration_alloc_id(None),
        Err(RegisterError::UnboundDxgkHandle)
    );
    let bound = validated_handle(0xABCD_1234);
    let dxgk_key = registration_alloc_id(Some(bound)).expect("bound handle resolves");
    assert_eq!(dxgk_key, 0xABCD_1234);
    // The validated DXGK handle key is bound to the planner slot/alloc
    // id through the explicit identity map; planner ids are never
    // compared with raw DXGK handles.
    let planner_id = 7u64;
    let mut identities = crate::gpu::display::flip_chain_model::AllocationIdentityMap::empty();
    identities.bind(dxgk_key, 0, planner_id).unwrap();
    let binding = identities.resolve(dxgk_key).expect("binding");
    assert_eq!((binding.slot, binding.alloc_id), (0, planner_id));
    assert_ne!(dxgk_key, planner_id);
    assert_eq!(
        identities.resolve(planner_id),
        Err(crate::gpu::display::flip_chain_model::FlipChainError::AllocationNotMapped)
    );
}

#[test]
fn handle_binding_refuses_duplicate() {
    let mut bound = None;
    let first = validated_handle(11);
    bind_dxgk_handle(&mut bound, first).expect("bind");
    assert_eq!(bound.map(|h| h.dxgk_handle()), Some(11));
    let second = validated_handle(12);
    assert_eq!(
        bind_dxgk_handle(&mut bound, second),
        Err(RegisterError::AlreadyBound)
    );
    assert_eq!(bound.map(|h| h.dxgk_handle()), Some(11));
}
