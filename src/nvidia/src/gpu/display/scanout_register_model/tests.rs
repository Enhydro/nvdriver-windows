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
