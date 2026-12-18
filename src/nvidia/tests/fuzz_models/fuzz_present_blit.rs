// ---------------------------------------------------------------------------
// present_blit_model differential oracle (G6-6).
// ---------------------------------------------------------------------------

#[test]
fn fuzz_present_blit_oracle() {
    use nv_win_core::gpu::present_blit_model::*;
    let mut rng = XorShift::new(0x00B1_1760);
    for _ in 0..256 {
        // Small surfaces keep the oracle image cheap.
        let w = 1 + rng.below(64) as u32;
        let h = 1 + rng.below(64) as u32;
        let slack = [0, 4, 64, 256][rng.below(4)] as u64;
        let pitch = w as u64 * 4 + slack;
        let surf = BlitSurface {
            width_px: w,
            height_px: h,
            pitch_bytes: pitch as u32,
            bytes_per_pixel: 4,
        };
        let tiling = if rng.below(4) == 0 {
            ScanTiling::BlockLinear {
                pitch_blocks: (w * 4).div_ceil(64).max(1) as u16,
                log2_gob_height: 3 + rng.below(3) as u8,
            }
        } else {
            ScanTiling::PitchLinear
        };
        let dst_pitch = match tiling {
            ScanTiling::PitchLinear => pitch,
            ScanTiling::BlockLinear { pitch_blocks, .. } => pitch_blocks as u64,
        };
        // Random dirty set: in/out of bounds, empty, overlapping.
        let mut rects = [DirtyRect {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        }; 8];
        let nrect = rng.below(9);
        for r in rects.iter_mut().take(nrect) {
            let x = rng.below((w + 8) as usize) as u32;
            let y = rng.below((h + 8) as usize) as u32;
            let rw = rng.below(70) as u32;
            let rh = rng.below(70) as u32;
            *r = DirtyRect { x, y, w: rw, h: rh };
        }
        let budget = BlitBudget::default_1080p60();
        let force_ce = rng.below(4) == 0;
        let fence = 0xB000 + rng.next_u64() % 0xFFF0 + 1;
        let endpoints = BlitEndpoints {
            src_sysmem_va: 0x3000_0000,
            src_sysmem_pa: 0x2000_0000,
            dst_scanout_va: 0x4000_0000,
            dst_scanout_pa: 0x1000_0000,
        };
        let mut plan = BlitPlan::empty();
        let got = plan_blit(
            &surf,
            tiling,
            dst_pitch,
            &endpoints,
            &rects[..nrect],
            &budget,
            force_ce,
            fence,
            &mut plan,
        );
        // Independent oracle: clamped dirty-pixel set.
        let mut expect_dirty = vec![false; (w as usize) * (h as usize)];
        for r in &rects[..nrect] {
            if let Some(c) = r.clamp(w, h) {
                for dy in 0..c.h {
                    for dx in 0..c.w {
                        expect_dirty
                            [((c.y + dy) as usize) * (w as usize) + ((c.x + dx) as usize)] = true;
                    }
                }
            }
        }
        let any_dirty = expect_dirty.iter().any(|&b| b);
        if !any_dirty {
            assert_eq!(got, Err(BlitError::NothingToDo));
            continue;
        }
        // Over-capacity dirty sets fail closed with TooManyRects or get
        // fully covered; either way no partial plan escapes.
        if got == Err(BlitError::TooManyRects) {
            assert_eq!(plan.len, 0);
            continue;
        }
        got.expect("valid dirty set must plan");
        assert_eq!(plan.fence_id, fence);
        // Path rule oracle (independent restatement).
        let bytes: u64 = expect_dirty.iter().filter(|&&b| b).count() as u64 * 4;
        let tiled = !matches!(tiling, ScanTiling::PitchLinear);
        let expect_path = if force_ce || tiled || bytes > budget.cpu_max_bytes {
            BlitPath::CopyEngineDma
        } else {
            BlitPath::CpuWriteCombine
        };
        assert_eq!(plan.path, expect_path);
        // Fence is always last; every op precedes it.
        match plan.ops_slice().last() {
            Some(BlitOp::FenceSignal { fence_id }) => assert_eq!(*fence_id, fence),
            other => panic!("fence not last: {other:?}"),
        }
        // Coverage: every dirty pixel is named by exactly the plan's
        // rect(s); every plan rect lies inside the surface.
        let mut covered = vec![false; (w as usize) * (h as usize)];
        for op in plan.ops_slice() {
            match *op {
                BlitOp::CpuWcCopy { rect, .. } | BlitOp::CeDmaCopy { rect, .. } => {
                    assert!(rect.x + rect.w <= w && rect.y + rect.h <= h);
                    for dy in 0..rect.h {
                        for dx in 0..rect.w {
                            covered[((rect.y + dy) as usize) * (w as usize)
                                + ((rect.x + dx) as usize)] = true;
                        }
                    }
                }
                BlitOp::FenceSignal { .. } => {}
            }
        }
        // Coalescing may enlarge coverage (bounding boxes), which is sound
        // only under the conservative-dirty-tracking contract: every dirty
        // pixel must be covered, and nothing outside the surface.
        for (i, dirty) in expect_dirty.iter().enumerate() {
            if *dirty {
                assert!(covered[i], "dirty pixel {i} must be covered");
            }
        }
        // Source image with unique pixels (pitched layout, like the real
        // WARP surface). CPU ops replay per pixel; CE ops replay per
        // emitted row descriptor against physical-address arithmetic, so
        // both transports prove byte placement on the oracle.
        {
            use std::collections::BTreeSet;
            let stride = (pitch / 4) as usize;
            let mut src = vec![0u32; (h as usize) * stride];
            for yy in 0..h {
                for xx in 0..w {
                    src[(yy as usize) * stride + (xx as usize)] = 0xC000_0000 | (yy * w + xx);
                }
            }
            // Tiled destinations live in a byte-addressed VRAM image.
            let tiled_span = if matches!(tiling, ScanTiling::PitchLinear) {
                0u64
            } else {
                tiled_offset(tiling, dst_pitch, 4, (w - 1) as u64, (h - 1) as u64).unwrap() + 4
            };
            let mut dst = vec![0u32; (h as usize) * stride];
            let mut dst_tiled = vec![0u32; (tiled_span / 4) as usize];
            let mut tiled_written: BTreeSet<u64> = BTreeSet::new();
            for op in plan.ops_slice() {
                match *op {
                    BlitOp::CpuWcCopy { rect, src_off, .. } => {
                        assert!(matches!(tiling, ScanTiling::PitchLinear));
                        for dy in 0..rect.h {
                            for dx in 0..rect.w {
                                let s =
                                    (src_off / 4 + (dy as u64) * (pitch / 4) + dx as u64) as usize;
                                let d =
                                    ((rect.y + dy) as usize) * stride + ((rect.x + dx) as usize);
                                dst[d] = src[s];
                            }
                        }
                    }
                    BlitOp::CeDmaCopy { rect, .. } => {
                        use nv_win_core::gpu::vidmm_model::CopyEngineDmaDesc as FuzzCeDesc;
                        let mut scratch = [FuzzCeDesc {
                            class_id: 0,
                            src_addr: 0,
                            src_type: nv_win_core::gpu::vidmm_model::CeAddrType::Physical,
                            src_phys_target: None,
                            dst_addr: 0,
                            dst_type: nv_win_core::gpu::vidmm_model::CeAddrType::Physical,
                            dst_phys_target: None,
                            size_bytes: 0,
                            fill_pattern: None,
                            flush_sysmem: false,
                        }; 512];
                        let mut rows = 0u32;
                        while rows < rect.h {
                            let n = op.ce_row_descs(0xC6B5, 4, rows, &mut scratch).unwrap();
                            assert!(n > 0);
                            let mut row_bytes = 0u64;
                            for d in scratch.iter().take(n) {
                                row_bytes += d.size_bytes;
                                let sp = d.src_addr.checked_sub(endpoints.src_sysmem_pa).unwrap()
                                    as usize
                                    / 4;
                                let dp = d.dst_addr.checked_sub(endpoints.dst_scanout_pa).unwrap();
                                let nwords = (d.size_bytes / 4) as usize;
                                match tiling {
                                    ScanTiling::PitchLinear => {
                                        let di = (dp / 4) as usize;
                                        dst[di..di + nwords].copy_from_slice(&src[sp..sp + nwords]);
                                    }
                                    ScanTiling::BlockLinear { .. } => {
                                        for i in 0..nwords {
                                            dst_tiled[(dp / 4) as usize + i] = src[sp + i];
                                            tiled_written.insert(dp + (i as u64) * 4);
                                        }
                                    }
                                }
                            }
                            // Chunks tile the row exactly: no gaps, no overlaps.
                            assert_eq!(row_bytes, rect.w as u64 * 4);
                            rows += 1;
                        }
                        assert_eq!(rows, rect.h);
                    }
                    BlitOp::FenceSignal { .. } => {}
                }
            }
            // Linear: every dirty pixel carries its source identity; clean
            // pixels are untouched or over-covered with their own source
            // identity (never another pixel's content).
            // Tiled: the written byte-offset set must equal exactly the
            // tiled offsets of the dirty pixels (byte values follow the
            // same mapping by construction of the VRAM image above).
            match tiling {
                ScanTiling::PitchLinear => {
                    for (i, dirty) in expect_dirty.iter().enumerate() {
                        let x = (i as u32) % w;
                        let y = (i as u32) / w;
                        let identity = 0xC000_0000 | (y * w + x);
                        let d = (y as usize) * stride + (x as usize);
                        if *dirty {
                            assert_eq!(dst[d], identity, "pixel {x},{y}");
                        } else {
                            assert!(
                                dst[d] == 0 || dst[d] == identity,
                                "clean pixel {x},{y} must stay zero or carry its own identity"
                            );
                        }
                    }
                }
                ScanTiling::BlockLinear { .. } => {
                    let mut expect_tiled = BTreeSet::new();
                    for (i, dirty) in expect_dirty.iter().enumerate() {
                        if *dirty {
                            let x = (i as u32) % w;
                            let y = (i as u32) / w;
                            expect_tiled.insert(
                                tiled_offset(tiling, dst_pitch, 4, x as u64, y as u64).unwrap(),
                            );
                            // Spot-check one byte value through the image.
                            let off =
                                tiled_offset(tiling, dst_pitch, 4, x as u64, y as u64).unwrap();
                            let identity = 0xC000_0000 | (y * w + x);
                            assert_eq!(
                                dst_tiled[(off / 4) as usize],
                                identity,
                                "tiled pixel {x},{y}"
                            );
                        }
                    }
                    // Superset, not equality: bounding-box merges may cover
                    // clean gap pixels (conservative-dirty contract), but
                    // every dirty pixel's word must be written, and nothing
                    // may escape the tiled span.
                    for off in expect_tiled.iter() {
                        assert!(
                            tiled_written.contains(off),
                            "dirty tiled offset {off:#x} must be written"
                        );
                    }
                    for off in tiled_written.iter() {
                        assert!(
                            *off < tiled_span,
                            "written offset {off:#x} escapes the tiled span"
                        );
                    }
                }
            }
        }
        // Determinism: identical inputs produce identical op streams.
        let mut plan2 = BlitPlan::empty();
        plan_blit(
            &surf,
            tiling,
            dst_pitch,
            &endpoints,
            &rects[..nrect],
            &budget,
            force_ce,
            fence,
            &mut plan2,
        )
        .unwrap();
        assert_eq!(plan.ops_slice(), plan2.ops_slice());
    }
}
