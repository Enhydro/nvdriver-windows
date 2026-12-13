use super::*;
use crate::gpu::vidmm_model::{CeAddrType, CopyEngineDmaDesc};

fn surf_1080p() -> BlitSurface {
    BlitSurface {
        width_px: 1920,
        height_px: 1080,
        pitch_bytes: 7680,
        bytes_per_pixel: 4,
    }
}

fn endpoints() -> BlitEndpoints {
    BlitEndpoints {
        src_sysmem_va: 0x0000_3000_0000,
        src_sysmem_pa: 0x0000_2000_0000,
        dst_scanout_va: 0x0001_0000_0000,
        dst_scanout_pa: 0x0000_1000_0000,
    }
}

#[test]
fn coalesce_merges_overlap_and_clamps() {
    let rects = [
        DirtyRect {
            x: 0,
            y: 0,
            w: 100,
            h: 100,
        },
        DirtyRect {
            x: 50,
            y: 50,
            w: 100,
            h: 100,
        },
        DirtyRect {
            x: 500,
            y: 500,
            w: 10,
            h: 10,
        },
        DirtyRect {
            x: 0,
            y: 0,
            w: 0,
            h: 50,
        }, // empty: dropped
        DirtyRect {
            x: 1900,
            y: 1000,
            w: 500,
            h: 500,
        }, // clamped to surface
    ];
    let mut out = [DirtyRect {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    }; MAX_DIRTY_RECTS];
    let n = coalesce_dirty_rects(&rects, 1920, 1080, &mut out).unwrap();
    assert_eq!(n, 3);
    assert_eq!(
        out[0],
        DirtyRect {
            x: 0,
            y: 0,
            w: 150,
            h: 150
        },
        "overlapping pair merges to bounding box"
    );
    assert_eq!(
        out[1],
        DirtyRect {
            x: 500,
            y: 500,
            w: 10,
            h: 10
        }
    );
    assert_eq!(
        out[2],
        DirtyRect {
            x: 1900,
            y: 1000,
            w: 20,
            h: 80
        },
        "clamped to 1920x1080"
    );
    // Determinism: same input, same output.
    let mut out2 = [DirtyRect {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    }; MAX_DIRTY_RECTS];
    let n2 = coalesce_dirty_rects(&rects, 1920, 1080, &mut out2).unwrap();
    assert_eq!((n, out), (n2, out2));
}

#[test]
fn coalesce_overflow_fails_closed_with_fullscreen_fallback() {
    // 17 disjoint 1px rects cannot fit 16 slots.
    let mut rects = [DirtyRect {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    }; 17];
    let mut i = 0;
    while i < 17 {
        rects[i] = DirtyRect {
            x: (i * 100) as u32,
            y: 0,
            w: 1,
            h: 1,
        };
        i += 1;
    }
    let mut out = [DirtyRect {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    }; MAX_DIRTY_RECTS];
    assert_eq!(
        coalesce_dirty_rects(&rects, 1920, 1080, &mut out),
        Err(BlitError::TooManyRects)
    );
    // Explicit caller fallback: one fullscreen rect always plans.
    let full = [DirtyRect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    }];
    let mut out = [DirtyRect {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    }; MAX_DIRTY_RECTS];
    let n = coalesce_dirty_rects(&full, 1920, 1080, &mut out).unwrap();
    assert_eq!((n, out[0]), (1, full[0]));
}

#[test]
fn tiling_offsets_match_gob_geometry() {
    // Linear: plain pitch math.
    assert_eq!(
        tiled_offset(ScanTiling::PitchLinear, 7680, 4, 0, 0).unwrap(),
        0
    );
    assert_eq!(
        tiled_offset(ScanTiling::PitchLinear, 7680, 4, 10, 20).unwrap(),
        20 * 7680 + 40
    );
    // Block-linear, gob height 8 rows (log2 = 3): 64 B x 8 rows per tile.
    let t = ScanTiling::BlockLinear {
        pitch_blocks: 120,
        log2_gob_height: 3,
    };
    assert_eq!(tiled_offset(t, 0, 4, 0, 0).unwrap(), 0);
    // Second tile in the row: one 512-byte tile later (tile = 64 B x 8 rows).
    assert_eq!(tiled_offset(t, 0, 4, 16, 0).unwrap(), 512);
    // Second GOB row: one 64-byte row later.
    assert_eq!(tiled_offset(t, 0, 4, 0, 1).unwrap(), 64);
    // First pixel of the second tile row (y = 8): 120 tiles * 512 B.
    assert_eq!(tiled_offset(t, 0, 4, 0, 8).unwrap(), 120 * 512);
    // log2 < 3 is not a stock geometry: fail closed.
    let bad = ScanTiling::BlockLinear {
        pitch_blocks: 120,
        log2_gob_height: 2,
    };
    assert_eq!(
        tiled_offset(bad, 0, 4, 0, 0),
        Err(BlitError::InvalidGeometry)
    );
}

#[test]
fn tiling_is_bijective_over_test_grid() {
    // Round-trip via a test-local inverse: every covered pixel maps to a
    // distinct offset, and decoding recovers the pixel.
    let t = ScanTiling::BlockLinear {
        pitch_blocks: 8,
        log2_gob_height: 3,
    };
    let h = 8u64;
    let mut seen = [0u64; 512];
    let mut n = 0usize;
    let mut y = 0u64;
    while y < 16 {
        let mut x = 0u64;
        while x < 32 {
            let off = tiled_offset(t, 8, 4, x, y).unwrap();
            // Inverse: tile = off / 512, within-tile = off % 512.
            let tile = off / 512;
            let inner = off % 512;
            let x_gob = tile % 8;
            let y_gob = tile / 8;
            let xi = x_gob * 16 + (inner % 64) / 4;
            let yi = y_gob * h + inner / 64;
            assert_eq!((xi, yi), (x, y), "round-trip x={x} y={y}");
            // Distinctness.
            let mut k = 0usize;
            while k < n {
                assert_ne!(seen[k], off, "collision at x={x} y={y}");
                k += 1;
            }
            seen[n] = off;
            n += 1;
            x += 1;
        }
        y += 1;
    }
    assert_eq!(n, 512);
}

#[test]
fn budget_1080p60_numbers() {
    let b = BlitBudget::default_1080p60();
    let frame = 1920u64 * 1080 * 4;
    assert_eq!(frame, 8_294_400);
    // Full frame: ~97 us on CE, ~3863 us on BAR1 WC — both inside 16666 us.
    assert_eq!(BlitBudget::transfer_us(frame, b.ce_copy_bw_bps), Some(97));
    assert_eq!(
        BlitBudget::transfer_us(frame, b.bar1_wc_write_bw_bps),
        Some(3863)
    );
    assert!(b.fits(frame, BlitPath::CopyEngineDma));
    assert!(b.fits(frame, BlitPath::CpuWriteCombine));
    // Path rule: small partials go CPU, full frames go CE (cpu cap).
    assert_eq!(choose_blit_path(4096, &b, false), BlitPath::CpuWriteCombine);
    assert_eq!(choose_blit_path(frame, &b, false), BlitPath::CopyEngineDma);
    assert_eq!(choose_blit_path(4096, &b, true), BlitPath::CopyEngineDma);
    // Zero bandwidth never fits.
    let mut no_bw = b;
    no_bw.ce_copy_bw_bps = 0;
    assert!(!no_bw.fits(64, BlitPath::CopyEngineDma));
}

#[test]
fn plan_small_rect_takes_cpu_path_with_exact_spans() {
    let mut plan = BlitPlan::empty();
    let rects = [DirtyRect {
        x: 10,
        y: 20,
        w: 100,
        h: 50,
    }];
    plan_blit(
        &surf_1080p(),
        ScanTiling::PitchLinear,
        7680,
        &endpoints(),
        &rects,
        &BlitBudget::default_1080p60(),
        false,
        0x101,
        &mut plan,
    )
    .unwrap();
    assert_eq!(plan.path, BlitPath::CpuWriteCombine);
    assert_eq!(plan.fence_id, 0x101);
    assert_eq!(plan.len, 2, "one copy op + fence");
    match plan.ops_slice()[0] {
        BlitOp::CpuWcCopy {
            dst_va, src_off, ..
        } => {
            assert_eq!(src_off, 20 * 7680 + 10 * 4);
            assert_eq!(dst_va, 0x0001_0000_0000 + 20 * 7680 + 10 * 4);
        }
        op => panic!("expected CPU op, got {op:?}"),
    }
    assert!(matches!(
        plan.ops_slice()[1],
        BlitOp::FenceSignal { fence_id: 0x101 }
    ));
}

#[test]
fn plan_full_frame_takes_ce_path_with_fence_last() {
    let mut plan = BlitPlan::empty();
    let rects = [DirtyRect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    }];
    plan_blit(
        &surf_1080p(),
        ScanTiling::PitchLinear,
        7680,
        &endpoints(),
        &rects,
        &BlitBudget::default_1080p60(),
        false,
        0x102,
        &mut plan,
    )
    .unwrap();
    assert_eq!(plan.path, BlitPath::CopyEngineDma);
    assert_eq!(plan.len, 2);
    match plan.ops_slice()[0] {
        BlitOp::CeDmaCopy { src_pa, dst_pa, .. } => {
            assert_eq!(src_pa, 0x0000_2000_0000);
            assert_eq!(dst_pa, 0x0000_1000_0000);
        }
        op => panic!("expected CE op, got {op:?}"),
    }
    // Untouched VRAM end of the op list is always the fence.
    assert!(matches!(
        plan.ops_slice()[plan.len - 1],
        BlitOp::FenceSignal { fence_id: 0x102 }
    ));
}

#[test]
fn plan_tiled_dest_forces_ce_path() {
    let mut plan = BlitPlan::empty();
    // Small rect that would fit the CPU budget, but block-linear forces CE.
    let rects = [DirtyRect {
        x: 0,
        y: 0,
        w: 64,
        h: 8,
    }];
    let tiling = ScanTiling::BlockLinear {
        pitch_blocks: 120,
        log2_gob_height: 3,
    };
    plan_blit(
        &surf_1080p(),
        tiling,
        120,
        &endpoints(),
        &rects,
        &BlitBudget::default_1080p60(),
        false,
        0x103,
        &mut plan,
    )
    .unwrap();
    assert_eq!(plan.path, BlitPath::CopyEngineDma);
    match plan.ops_slice()[0] {
        BlitOp::CeDmaCopy { tiling: t, .. } => assert_eq!(t, tiling),
        op => panic!("expected CE op, got {op:?}"),
    }
}

#[test]
fn plan_rejects_bad_inputs_before_emitting() {
    let mut plan = BlitPlan::empty();
    let surf = surf_1080p();
    let rects = [DirtyRect {
        x: 0,
        y: 0,
        w: 64,
        h: 64,
    }];
    let budget = BlitBudget::default_1080p60();
    // Zero fence.
    assert_eq!(
        plan_blit(
            &surf,
            ScanTiling::PitchLinear,
            7680,
            &endpoints(),
            &rects,
            &budget,
            false,
            0,
            &mut plan
        ),
        Err(BlitError::InvalidFence)
    );
    // Empty dirty set.
    assert_eq!(
        plan_blit(
            &surf,
            ScanTiling::PitchLinear,
            7680,
            &endpoints(),
            &[],
            &budget,
            false,
            1,
            &mut plan
        ),
        Err(BlitError::NothingToDo)
    );
    // Degenerate surface.
    let mut bad = surf;
    bad.pitch_bytes = 0;
    assert_eq!(
        plan_blit(
            &bad,
            ScanTiling::PitchLinear,
            7680,
            &endpoints(),
            &rects,
            &budget,
            false,
            1,
            &mut plan
        ),
        Err(BlitError::InvalidGeometry)
    );
    // Nothing was emitted by the failed plans.
    assert_eq!(plan.len, 0);
}

#[test]
fn ce_desc_for_row_matches_tiling_math() {
    let mut plan = BlitPlan::empty();
    let rects = [DirtyRect {
        x: 10,
        y: 20,
        w: 100,
        h: 50,
    }];
    plan_blit(
        &surf_1080p(),
        ScanTiling::PitchLinear,
        7680,
        &endpoints(),
        &rects,
        &BlitBudget::default_1080p60(),
        true,
        0x104,
        &mut plan,
    )
    .unwrap();
    let op = plan.ops_slice()[0];
    let mut descs = [crate::gpu::vidmm_model::CopyEngineDmaDesc {
        class_id: 0,
        src_addr: 0,
        src_type: crate::gpu::vidmm_model::CeAddrType::Physical,
        src_phys_target: None,
        dst_addr: 0,
        dst_type: crate::gpu::vidmm_model::CeAddrType::Physical,
        dst_phys_target: None,
        size_bytes: 0,
        fill_pattern: None,
        flush_sysmem: false,
    }; 4];
    // Linear row: a single span desc.
    let n = op.ce_row_descs(0xC6B5, 4, 0, &mut descs).unwrap();
    assert_eq!(n, 1);
    assert_eq!(descs[0].src_addr, 0x0000_2000_0000 + 20 * 7680 + 40);
    assert_eq!(descs[0].dst_addr, 0x0000_1000_0000 + 20 * 7680 + 40);
    assert_eq!(descs[0].size_bytes, 400);
    // Sysmem source must select coherent-sysmem phys mode (a bare
    // PHYSICAL launch defaults to VRAM on both HW and the sim).
    assert_eq!(
        descs[0].src_phys_target,
        Some(crate::gpu::vidmm_model::CePhysTarget::CoherentSysmem)
    );
    assert_eq!(descs[0].dst_phys_target, None);
    // Row 5 strides both sides by 5 pitches.
    let n = op.ce_row_descs(0xC6B5, 4, 5, &mut descs).unwrap();
    assert_eq!(n, 1);
    assert_eq!(descs[0].src_addr, 0x0000_2000_0000 + 25 * 7680 + 40);
    assert_eq!(descs[0].dst_addr, 0x0000_1000_0000 + 25 * 7680 + 40);
    // Out-of-range row yields zero descs.
    assert_eq!(op.ce_row_descs(0xC6B5, 4, 50, &mut descs).unwrap(), 0);
    let op2 = BlitOp::CpuWcCopy {
        rect: rects[0],
        src_off: 0,
        dst_va: 0,
        src_pitch: 7680,
        dst_pitch: 7680,
        streaming_unit: 64,
    };
    assert_eq!(op2.ce_row_descs(0xC6B5, 4, 0, &mut descs).unwrap(), 0);
}

#[test]
fn ce_desc_rows_stride_linear_and_tiled() {
    // Linear: stride = pitch per row.
    let op = BlitOp::CeDmaCopy {
        rect: DirtyRect {
            x: 10,
            y: 20,
            w: 100,
            h: 50,
        },
        src_pa: 0x0000_2000_0000,
        dst_pa: 0x0000_1000_0000,
        src_pitch: 7680,
        dst_pitch_units: 7680,
        tiling: ScanTiling::PitchLinear,
        src_coherent: true,
        dst_coherent: false,
    };
    let mut one = [CopyEngineDmaDesc {
        class_id: 0,
        src_addr: 0,
        src_type: CeAddrType::Physical,
        src_phys_target: None,
        dst_addr: 0,
        dst_type: CeAddrType::Physical,
        dst_phys_target: None,
        size_bytes: 0,
        fill_pattern: None,
        flush_sysmem: false,
    }; 4];
    let n = op.ce_row_descs(0xC6B5, 4, 0, &mut one).unwrap();
    assert_eq!(n, 1, "linear row is a single span");
    assert_eq!(one[0].src_addr, 0x0000_2000_0000 + 20 * 7680 + 40);
    assert_eq!(one[0].dst_addr, 0x0000_1000_0000 + 20 * 7680 + 40);
    assert_eq!(one[0].size_bytes, 400);
    // Tiled: row dst matches tiled_offset directly.
    let top = ScanTiling::BlockLinear {
        pitch_blocks: 120,
        log2_gob_height: 3,
    };
    let top = BlitOp::CeDmaCopy {
        rect: DirtyRect {
            x: 16,
            y: 8,
            w: 32,
            h: 4,
        },
        src_pa: 0x0000_2000_0000,
        dst_pa: 0x0000_1000_0000,
        src_pitch: 7680,
        dst_pitch_units: 120,
        tiling: top,
        src_coherent: true,
        dst_coherent: false,
    };
    let tiling = ScanTiling::BlockLinear {
        pitch_blocks: 120,
        log2_gob_height: 3,
    };
    let mut row = 0u32;
    while row < 4 {
        // Row x=[16,48) crosses a 64-byte tile boundary: two chunk descs.
        let n = top.ce_row_descs(0xC6B5, 4, row, &mut one).unwrap();
        assert_eq!(n, 2, "row {row} crosses a tile boundary");
        for d in one.iter().take(n) {
            assert_eq!(d.size_bytes, 64);
        }
        let expect0 = 0x0000_1000_0000 + tiled_offset(tiling, 120, 4, 16, 8 + row as u64).unwrap();
        assert_eq!(one[0].dst_addr, expect0);
        assert_eq!(one[0].size_bytes + one[1].size_bytes, 128);
        assert_eq!(one[1].src_addr, one[0].src_addr + 64);
        row += 1;
    }
    // Short buffer fails closed before writing.
    let mut one_short = [one[0]; 1];
    assert_eq!(
        top.ce_row_descs(0xC6B5, 4, 0, &mut one_short),
        Err(BlitError::DescBufferTooSmall)
    );
}

#[test]
fn fence_state_is_monotonic_and_wrap_safe() {
    let mut st = BlitFenceState::empty();
    // Nothing submitted: flip closed, completion rejected.
    assert!(!st.flip_allowed(1));
    assert_eq!(st.note_completed(1), Err(BlitError::FenceNotMonotonic));
    // Fence 0 is a legal id (real timelines wrap through it).
    st.note_submitted(0).unwrap();
    assert!(!st.flip_allowed(0));
    st.note_completed(0).unwrap();
    assert!(st.flip_allowed(0));
    // A fresh timeline for the main sequence.
    let mut st = BlitFenceState::empty();
    st.note_submitted(0x101).unwrap();
    // Copy fence not yet retired: flip closed.
    assert!(!st.flip_allowed(0x101));
    st.note_completed(0x101).unwrap();
    assert!(st.flip_allowed(0x101));
    // Older fence ids are rejected (no rewind).
    assert_eq!(st.note_submitted(0x100), Err(BlitError::FenceNotMonotonic));
    // Later fence: closed until it retires too.
    st.note_submitted(0x102).unwrap();
    assert!(!st.flip_allowed(0x102));
    assert!(st.flip_allowed(0x101), "retired fence stays retired");
    // Wrap-around: MAX then 0 is forward progress, not a rewind.
    let mut w = BlitFenceState::empty();
    w.note_submitted(u64::MAX).unwrap();
    w.note_completed(u64::MAX).unwrap();
    w.note_submitted(0).unwrap();
    assert!(!w.flip_allowed(0));
    w.note_completed(0).unwrap();
    assert!(w.flip_allowed(0));
}

#[test]
fn rollback_never_presents_a_half_copied_frame() {
    let mut plan = BlitPlan::empty();
    let rects = [DirtyRect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    }];
    plan_blit(
        &surf_1080p(),
        ScanTiling::PitchLinear,
        7680,
        &endpoints(),
        &rects,
        &BlitBudget::default_1080p60(),
        false,
        0x201,
        &mut plan,
    )
    .unwrap();
    // Failure at the first copy op: the fence fails, the old frame stays,
    // and exactly zero ops are marked complete (nothing to undo: copies
    // never latched).
    let rb = rollback_blit(&plan, 0);
    assert_eq!(rb.failed_fence, 0x201);
    assert_eq!(rb.failed_op_index, 0);
    assert!(rb.keep_old_frame);
    // Failure at the fence op itself: same story.
    let rb = rollback_blit(&plan, plan.len - 1);
    assert_eq!(rb.failed_fence, 0x201);
    assert!(rb.keep_old_frame);
}

#[test]
fn hang_detector_fires_only_on_stalled_progress() {
    let mut st = BlitFenceState::empty();
    st.note_submitted(0x301).unwrap();
    let prog = BlitProgress {
        submitted_tick: 1000,
        last_seen_completed: 0,
    };
    // Heartbeat advancing: no hang even past the timeout.
    let mut advancing = st;
    advancing.note_completed(0x301).unwrap();
    assert_eq!(
        check_blit_hang(
            BlitProgress {
                submitted_tick: 1000,
                last_seen_completed: 0
            },
            &advancing,
            1000 + 5000,
            1000,
        ),
        Ok(())
    );
    // Stalled: completed never moved and the deadline passed.
    assert_eq!(
        check_blit_hang(prog, &st, 1000 + 1000, 1000),
        Err(BlitError::TdrHung)
    );
    // Stalled but inside the grace window: still OK.
    assert_eq!(check_blit_hang(prog, &st, 1000 + 999, 1000), Ok(()));
}

#[test]
fn estimate_write_paths_uses_caller_estimates() {
    // [V] Both transports are estimated from the caller's bandwidth
    // numbers only; the full-frame CE estimate is below the WC estimate,
    // while a small dirty rect still selects the WC path.
    let budget = BlitBudget::default_1080p60();
    let full_frame = 1920u64 * 1080 * 4;
    let est = estimate_write_paths(full_frame, &budget);
    assert_eq!(est[0].path, BlitPath::CpuWriteCombine);
    assert_eq!(est[1].path, BlitPath::CopyEngineDma);
    assert!(est[0].transfer_us > est[1].transfer_us);
    assert!(est[0].fits_budget && est[1].fits_budget);
    assert_eq!(
        choose_blit_path(full_frame, &budget, false),
        BlitPath::CopyEngineDma
    );
    assert_eq!(
        choose_blit_path(64 * 1024, &budget, false),
        BlitPath::CpuWriteCombine
    );
    let unknown = BlitBudget {
        bar1_wc_write_bw_bps: 0,
        ce_copy_bw_bps: 0,
        ..budget
    };
    let est = estimate_write_paths(4096, &unknown);
    assert_eq!(est[0].transfer_us, WRITE_PATH_ESTIMATE_UNKNOWN);
    assert_eq!(est[1].transfer_us, WRITE_PATH_ESTIMATE_UNKNOWN);
    assert!(!est[0].fits_budget && !est[1].fits_budget);
}

fn write_plan() -> BlitPlan {
    let mut plan = BlitPlan::empty();
    let rects = [
        DirtyRect {
            x: 0,
            y: 0,
            w: 64,
            h: 16,
        },
        DirtyRect {
            x: 128,
            y: 0,
            w: 64,
            h: 16,
        },
    ];
    plan_blit(
        &surf_1080p(),
        ScanTiling::PitchLinear,
        7680,
        &endpoints(),
        &rects,
        &BlitBudget::default_1080p60(),
        false,
        0x401,
        &mut plan,
    )
    .unwrap();
    plan
}

#[test]
fn write_sequence_orders_copy_flush_fence_flip() {
    // [V] Copy ops -> dirty flush -> fence submit -> fence retire ->
    // flip program; the flip gate opens only after retirement.
    let plan = write_plan();
    let mut seq = WriteSequence::begin(&plan).unwrap();
    assert_eq!(seq.path(), BlitPath::CpuWriteCombine);
    assert_eq!(seq.fence_id(), 0x401);
    assert_eq!(seq.copy_total(), 2);
    assert_eq!(seq.copy_done(), 0);
    assert!(!seq.flip_allowed());
    assert_eq!(seq.program_flip(), Err(WriteSequenceError::FlipBeforeFence));
    assert_eq!(seq.submit_fence(), Err(WriteSequenceError::DirtyNotFlushed));
    assert_eq!(seq.flush_dirty(), Err(WriteSequenceError::CopiesIncomplete));
    seq.note_copy_complete().unwrap();
    seq.note_copy_complete().unwrap();
    assert_eq!(seq.note_copy_complete(), Err(WriteSequenceError::WrongStep));
    assert_eq!(seq.flush_dirty(), Ok(()));
    assert_eq!(
        seq.note_fence_complete(),
        Err(WriteSequenceError::FenceNotSubmitted)
    );
    assert_eq!(seq.submit_fence(), Ok(()));
    assert_eq!(seq.state(), WriteSequenceState::FencePending);
    assert!(!seq.flip_allowed());
    assert_eq!(seq.note_fence_complete(), Ok(()));
    assert_eq!(seq.state(), WriteSequenceState::FenceRetired);
    assert!(seq.flip_allowed());
    assert_eq!(seq.program_flip(), Ok(()));
    assert_eq!(seq.state(), WriteSequenceState::FlipProgrammed);
    assert!(!seq.flip_allowed());
}

#[test]
fn write_sequence_failure_at_every_step_keeps_flip_closed() {
    // [V] A failure injected at each step leaves the flip gate closed
    // and every later action returns Failed(step).
    let plan = write_plan();
    for step in [
        WriteStep::Copy,
        WriteStep::DirtyFlush,
        WriteStep::FenceSubmit,
        WriteStep::FenceRetire,
        WriteStep::FlipProgram,
    ] {
        let mut seq = WriteSequence::begin(&plan).unwrap();
        match step {
            WriteStep::Copy => {}
            WriteStep::DirtyFlush => {
                seq.note_copy_complete().unwrap();
                seq.note_copy_complete().unwrap();
            }
            WriteStep::FenceSubmit => {
                seq.note_copy_complete().unwrap();
                seq.note_copy_complete().unwrap();
                seq.flush_dirty().unwrap();
            }
            WriteStep::FenceRetire => {
                seq.note_copy_complete().unwrap();
                seq.note_copy_complete().unwrap();
                seq.flush_dirty().unwrap();
                seq.submit_fence().unwrap();
            }
            WriteStep::FlipProgram => {
                seq.note_copy_complete().unwrap();
                seq.note_copy_complete().unwrap();
                seq.flush_dirty().unwrap();
                seq.submit_fence().unwrap();
                seq.note_fence_complete().unwrap();
            }
        }
        seq.abort(step);
        assert_eq!(seq.state(), WriteSequenceState::Failed(step));
        assert!(!seq.flip_allowed());
        assert_eq!(
            seq.program_flip(),
            Err(WriteSequenceError::Failed(step)),
            "step {step:?}"
        );
    }
}

#[test]
fn write_sequence_dirty_flush_and_fence_are_mandatory() {
    // [V] Skipping the dirty flush cannot submit a fence; skipping fence
    // retirement cannot program a flip.
    let plan = write_plan();
    let mut seq = WriteSequence::begin(&plan).unwrap();
    seq.note_copy_complete().unwrap();
    seq.note_copy_complete().unwrap();
    assert_eq!(seq.submit_fence(), Err(WriteSequenceError::DirtyNotFlushed));
    seq.flush_dirty().unwrap();
    assert_eq!(seq.program_flip(), Err(WriteSequenceError::FlipBeforeFence));
    seq.submit_fence().unwrap();
    assert_eq!(seq.program_flip(), Err(WriteSequenceError::FlipBeforeFence));
    assert_eq!(seq.note_fence_complete(), Ok(()));
    assert!(seq.flip_allowed());
    assert_eq!(seq.program_flip(), Ok(()));
}

#[test]
fn plan_force_ce_over_budget_is_rejected() {
    // [V] Hardening pin: force_ce cannot bypass the CE frame budget; an
    // oversized CE plan must fail closed before emitting ops.
    let budget = BlitBudget {
        bar1_wc_write_bw_bps: 2 * 1024 * 1024 * 1024,
        ce_copy_bw_bps: 1,
        frame_budget_us: 1,
        cpu_max_bytes: 256 * 1024,
    };
    let rects = [DirtyRect {
        x: 0,
        y: 0,
        w: 1920,
        h: 1080,
    }];
    let mut plan = BlitPlan::empty();
    assert_eq!(
        plan_blit(
            &surf_1080p(),
            ScanTiling::PitchLinear,
            7680,
            &endpoints(),
            &rects,
            &budget,
            true,
            0x501,
            &mut plan,
        ),
        Err(BlitError::BudgetExceeded)
    );
    assert_eq!(plan.len, 0, "rejected plan emits nothing");

    // Auto-selected CE path (bytes > cpu_max) has the same byte bound.
    assert_eq!(
        plan_blit(
            &surf_1080p(),
            ScanTiling::PitchLinear,
            7680,
            &endpoints(),
            &rects,
            &budget,
            false,
            0x502,
            &mut plan,
        ),
        Err(BlitError::BudgetExceeded)
    );
    assert_eq!(plan.len, 0, "auto-CE rejection emits nothing");
}
