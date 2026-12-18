// ---------------------------------------------------------------------------
// P-Muse-18 follow-up (G5 hardening): scanout_plan::plan_scanout fuzz.
// Error precedence and buffer-intactness restated as oracles from the
// documented contract; sub-encoders called directly as references.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_scanout_plan_random_configs() {
    use nv_win_core::gpu::display::evo_core::{
        encode_core_modeset, CoreModeset, Generation, RasterTiming,
    };
    use nv_win_core::gpu::display::evo_window::{
        encode_window_flip_blackwell, encode_window_flip_pre_blackwell, BlockLinear, XrgbSurface,
    };
    use nv_win_core::gpu::display::scanout_plan::{
        plan_scanout, ModeTiming, ScanoutArch, ScanoutPlanError, SurfaceDesc, SurfaceFormat,
    };

    fn base_core(generation: Generation) -> CoreModeset {
        CoreModeset {
            generation,
            head: 0,
            sor: 0,
            sor_protocol: 8,
            display_id: 0x0001_0000,
            window: 0,
            window_format_usage_bounds: 0,
            window_usage_bounds: 0,
            control_or: 0,
            head_control: 0,
            output_scaler: 0x44,
            output_adjust_x: 0,
            output_adjust_y: 0,
            update_flags: 0,
            timing: RasterTiming {
                active_width: 1920,
                active_height: 1080,
                total_width: 2200,
                total_height: 1125,
                h_sync_end: 2000,
                v_sync_end: 1084,
                h_blank_end: 2200,
                v_blank_end: 1125,
                h_blank_start: 1928,
                v_blank_start: 1088,
                pixel_clock_khz: 148_500,
            },
        }
    }

    let mut rng = XorShift::new(0xD0_0020);
    let protocols = [0u8, 1, 2, 5, 8, 9, 0xc, 3, 255];

    for _ in 0..512 {
        let blackwell_arch = rng.boolean();
        let arch = if blackwell_arch {
            ScanoutArch::Blackwell {
                aperture: [
                    0u32,
                    0x0000_0000,
                    0x0000_1000,
                    0x0000_2000,
                    0x0000_3000,
                    0xFFFF_FFFF,
                ][rng.below(6)],
            }
        } else {
            ScanoutArch::Ampere {
                context_dma_iso: [0u32, 1, 0xBEEF_0001, u32::MAX][rng.below(4)],
                context_dma_base: [0u64, 0x1000_0000, 0xFFFF_FFFF_F000][rng.below(3)],
            }
        };
        let mut core = base_core(match rng.below(2) {
            0 => Generation::Ampere,
            _ => Generation::Blackwell,
        });
        // Random field mutations (valid baseline mutated per-field).
        if rng.below(3) == 0 {
            core.head = [0, 7, 8, 255][rng.below(4)];
        }
        if rng.below(3) == 0 {
            core.window = [0, 31, 32, 255][rng.below(4)];
        }
        if rng.below(3) == 0 {
            core.sor_protocol = protocols[rng.below(protocols.len())];
        }
        if rng.below(3) == 0 {
            core.output_scaler = rng.u32v();
        }
        if rng.below(3) == 0 {
            core.timing.active_width = [0, 1920, 640][rng.below(3)];
        }
        if rng.below(3) == 0 {
            core.timing.total_width = [0, 100, 2200][rng.below(3)];
        }
        if rng.below(4) == 0 {
            core.timing.total_height = [0, 10, 1125][rng.below(3)];
        }
        let mode = ModeTiming {
            core,
            window_control: rng.u32v(),
            window_update_flags: rng.u32v(),
        };
        let timing = mode.core.timing;
        let mut surface = SurfaceDesc {
            gpu_va: [
                0u64,
                0x1000_2000,
                0x1000_0000,
                0xFFFF_FFFF_F000,
                0x1234_5678_9000,
            ][rng.below(5)],
            pitch_bytes: [0u32, 7680, 4096, 64, u32::MAX][rng.below(5)],
            width: [0, timing.active_width, 640, u16::MAX][rng.below(4)],
            height: [0, timing.active_height, 480][rng.below(3)],
            format: match rng.below(3) {
                0 => SurfaceFormat::Xrgb8888,
                1 => SurfaceFormat::Xrgb8888BlockLinear(BlockLinear {
                    log2_gob_height: [0u8, 5, 255][rng.below(3)],
                    pitch_blocks: [0u16, 8, u16::MAX][rng.below(3)],
                }),
                _ => SurfaceFormat::Other(rng.u32v()),
            },
        };
        if rng.below(4) == 0 {
            surface.width = timing.active_width;
            surface.height = timing.active_height;
        }

        let core_cap = rng.below(48);
        let win_cap = rng.below(24);
        let mut out_core = vec![0xDEAD_BEEFu32; core_cap];
        let mut out_window = vec![0xDEAD_BEEFu32; win_cap];
        let core_before = out_core.clone();
        let win_before = out_window.clone();
        let got = plan_scanout(arch, &mode, &surface, &mut out_core, &mut out_window);
        let got2 = {
            let mut a = core_before.clone();
            let mut b = win_before.clone();
            let r = plan_scanout(arch, &mode, &surface, &mut a, &mut b);
            assert_eq!(a, out_core, "replay core buffer must match");
            assert_eq!(b, out_window, "replay window buffer must match");
            r
        };
        assert_eq!(got, got2, "plan_scanout must be deterministic");

        // Oracle: restate the documented check order.
        let arch_gen = match arch {
            ScanoutArch::Ampere { .. } => Generation::Ampere,
            ScanoutArch::Blackwell { .. } => Generation::Blackwell,
        };
        let mut scratch_core = [0u32; 44];
        let core_enc = encode_core_modeset(&mut scratch_core, &mode.core);
        let window_surface = XrgbSurface {
            width: surface.width,
            height: surface.height,
            crop_width: surface.width,
            crop_height: surface.height,
            output_width: timing.active_width,
            output_height: timing.active_height,
            pitch_bytes: surface.pitch_bytes,
            control: mode.window_control,
            update_flags: mode.window_update_flags,
        };
        let mut scratch_win = [0u32; 20];
        let window_enc = match arch {
            ScanoutArch::Ampere {
                context_dma_iso,
                context_dma_base,
            } => {
                let off = surface.gpu_va.checked_sub(context_dma_base);
                match (context_dma_iso == 0, off) {
                    (true, _) => Err(ScanoutPlanError::InvalidContextDma),
                    (false, None) => Err(ScanoutPlanError::InvalidAddress),
                    (false, Some(o)) => encode_window_flip_pre_blackwell(
                        &mut scratch_win,
                        &window_surface,
                        context_dma_iso,
                        o,
                    )
                    .map_err(ScanoutPlanError::WindowEncode)
                    .map(|n| (n, o))
                    .map(|(n, _)| n),
                }
            }
            ScanoutArch::Blackwell { aperture } => {
                // Public encoder covers the pitch-linear (block=None) path.
                // Block-linear: restate encode_ca_window's early checks
                // (validate + address + aperture + block pitch) in order;
                // a valid block-linear encode writes exactly 20 words.
                match surface.format {
                    SurfaceFormat::Xrgb8888 => encode_window_flip_blackwell(
                        &mut scratch_win,
                        &window_surface,
                        surface.gpu_va,
                        aperture,
                    )
                    .map_err(ScanoutPlanError::WindowEncode),
                    SurfaceFormat::Xrgb8888BlockLinear(block) => {
                        use nv_win_core::gpu::display::evo_window::EncodeError as WEnc;
                        let pitch_units = surface.pitch_bytes >> 6;
                        let early_err = if surface.width == 0
                            || surface.height == 0
                            || surface.width > 0x7fff
                            || surface.height > 0x7fff
                            || timing.active_width > 0x7fff
                            || timing.active_height > 0x7fff
                        {
                            Some(ScanoutPlanError::WindowEncode(WEnc::InvalidDimensions))
                        } else if surface.pitch_bytes & 0x3f != 0
                            || pitch_units == 0
                            || pitch_units > 0x1fff
                            || surface.pitch_bytes < u32::from(surface.width) * 4
                        {
                            Some(ScanoutPlanError::WindowEncode(WEnc::InvalidPitch))
                        } else if surface.gpu_va & 0xf != 0 {
                            Some(ScanoutPlanError::WindowEncode(WEnc::InvalidAddress))
                        } else if !matches!(aperture, 0x0 | 0x4 | 0x8 | 0xc) {
                            Some(ScanoutPlanError::WindowEncode(WEnc::InvalidAperture))
                        } else if block.log2_gob_height > 5
                            || !(1..=0x1fff).contains(&u32::from(block.pitch_blocks))
                        {
                            Some(ScanoutPlanError::WindowEncode(WEnc::InvalidPitch))
                        } else {
                            None
                        };
                        match early_err {
                            Some(e) => Err(e),
                            None => Ok(20),
                        }
                    }
                    _ => Ok(usize::MAX),
                }
            }
        };

        let dims_bad = surface.width == 0
            || surface.height == 0
            || surface.width != timing.active_width
            || surface.height != timing.active_height
            || timing.total_width < timing.active_width
            || timing.total_height < timing.active_height;
        let format_bad = match surface.format {
            SurfaceFormat::Xrgb8888 => false,
            SurfaceFormat::Xrgb8888BlockLinear(_) if arch_gen == Generation::Blackwell => false,
            _ => true,
        };

        let want: Result<(usize, usize), ScanoutPlanError> = if mode.core.generation != arch_gen {
            Err(ScanoutPlanError::GenerationMismatch)
        } else if dims_bad {
            Err(ScanoutPlanError::InvalidDimensions)
        } else if surface.gpu_va == 0 {
            Err(ScanoutPlanError::InvalidAddress)
        } else {
            match core_enc {
                Err(e) => Err(ScanoutPlanError::CoreEncode(e)),
                Ok(core_n) => {
                    if format_bad && matches!(arch, ScanoutArch::Blackwell { .. }) {
                        // plan_window checks format before encoding.
                        Err(ScanoutPlanError::UnsupportedFormat)
                    } else if format_bad {
                        // Ampere + block-linear/other: format check is
                        // inside plan_window after generation/dims/address.
                        Err(ScanoutPlanError::UnsupportedFormat)
                    } else {
                        match window_enc {
                            Err(e) => Err(e),
                            Ok(win_n) => {
                                if core_cap < core_n {
                                    Err(ScanoutPlanError::CoreBufferTooSmall)
                                } else if win_cap < win_n {
                                    Err(ScanoutPlanError::WindowBufferTooSmall)
                                } else {
                                    Ok((core_n, win_n))
                                }
                            }
                        }
                    }
                }
            }
        };

        match (got, want) {
            (Ok(plan), Ok((core_n, win_n))) => {
                assert_eq!(plan.core_dwords, core_n);
                if win_n != usize::MAX {
                    assert_eq!(plan.window_dwords, win_n);
                    assert_eq!(&out_core[..core_n], &scratch_core[..core_n]);
                    if !matches!(surface.format, SurfaceFormat::Xrgb8888BlockLinear(_)) {
                        assert_eq!(&out_window[..win_n], &scratch_win[..win_n]);
                    }
                } else {
                    // Block-linear Blackwell: bounds + untouched tail only.
                    assert!(plan.window_dwords <= 20);
                    assert_eq!(&out_core[..core_n], &scratch_core[..core_n]);
                }
                assert!(plan.core_dwords <= 44 && plan.window_dwords <= 20);
                // Untouched tails beyond the written prefix.
                assert!(out_core[plan.core_dwords..]
                    .iter()
                    .all(|w| *w == 0xDEAD_BEEF));
                assert!(out_window[plan.window_dwords..]
                    .iter()
                    .all(|w| *w == 0xDEAD_BEEF));
            }
            (Ok(plan), Err(w)) => {
                panic!("expected Err {w:?}, got Ok {plan:?} arch={arch:?} mode={mode:?} surface={surface:?}")
            }
            (Err(g), Ok(w)) => {
                panic!("expected Ok {w:?}, got Err {g:?} arch={arch:?} mode={mode:?} surface={surface:?}")
            }
            (Err(g), Err(w)) => {
                assert_eq!(g, w, "arch={arch:?} surface={surface:?}");
                // Buffers intact on every error.
                assert_eq!(out_core, core_before, "core buffer must stay intact on Err");
                assert_eq!(
                    out_window, win_before,
                    "window buffer must stay intact on Err"
                );
            }
        }
        let _ = surface;
    }
}

#[test]
fn fuzz_evo_ctxdma_ramht_carve_and_lifecycle() {
    use nv_win_core::gpu::display::evo_channel_model::{
        EvoChannelKind, IsoCtxDma, NotifierCtxDma, ADDR_FBMEM,
    };
    use nv_win_core::gpu::display::evo_ctxdma_model::{
        carve_instmem_from_reported, channel_accepts_bind, disp_chid_cursor, disp_chid_window,
        disp_chid_window_imm, dmaobj_flags0, encode_ctxdma_bind, verify_gate5_handle_map,
        CtxDmaAllocParams, CtxDmaPhase, DisplayInstMem, DisplayRamht, DmaobjRange, Gate5HandleMap,
        InstMemCarve, DISP_CHID_CORE, DISP_INST_MEM_BYTES, GA102_RAMHT_ENTRIES,
    };

    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut log = Vec::new();
        for _ in 0..32 {
            // Random instmem base: aligned draws reserve, the rest reject.
            let base = rng.u32v() as u64 * 0x1000;
            match DisplayInstMem::reserve(base, DISP_INST_MEM_BYTES, ADDR_FBMEM) {
                Ok(m) => {
                    let mut out = vec![0u8; 24];
                    m.encode(&mut out).unwrap();
                    assert_eq!(&out[16..20], &2u32.to_le_bytes());
                    log.extend_from_slice(&out);
                }
                Err(_) => {
                    assert!(base == 0 || !base.is_multiple_of(0x1_0000));
                    log.push(0xEE);
                }
            }
            // Random RAMHT churn with a carve planner for inst offsets.
            let mut ht = DisplayRamht::new();
            let mut carve = InstMemCarve::new();
            let mut live: Vec<(u32, u32, usize)> = Vec::new();
            for _ in 0..rng.below(48) {
                let kind = match rng.below(4) {
                    0 => EvoChannelKind::Core,
                    1 => EvoChannelKind::Window,
                    2 => EvoChannelKind::WindowImm,
                    _ => EvoChannelKind::CursorPio,
                };
                let chid = match kind {
                    EvoChannelKind::Core => DISP_CHID_CORE,
                    EvoChannelKind::Window => disp_chid_window(rng.below(32) as u32).unwrap(),
                    EvoChannelKind::WindowImm => {
                        disp_chid_window_imm(rng.below(32) as u32).unwrap()
                    }
                    EvoChannelKind::CursorPio => disp_chid_cursor(rng.below(8) as u32).unwrap(),
                };
                let handle = rng.u32v() | 0xF000_0000;
                let inst = carve.alloc_desc().unwrap_or(0x2000);
                match ht.checked_insert(kind, chid, handle, inst) {
                    Ok(cookie) => {
                        assert!(channel_accepts_bind(kind));
                        assert_eq!(ht.search(chid, handle), Some(cookie));
                        live.push((chid, handle, cookie));
                        log.extend_from_slice(&(cookie as u32).to_le_bytes());
                    }
                    Err(_) => {
                        assert!(!channel_accepts_bind(kind) || handle == 0);
                        log.push(0xED);
                    }
                }
                if !live.is_empty() && rng.boolean() {
                    let at = rng.below(live.len());
                    let (c, h, cookie) = live.remove(at);
                    assert_eq!(ht.search(c, h), Some(cookie));
                    ht.remove(cookie).unwrap();
                    assert_eq!(ht.search(c, h), None);
                }
            }
            assert!(ht.len() <= GA102_RAMHT_ENTRIES);
            // Ctxdma alloc/bind encoders over random inputs (no panic,
            // bounds respected, zero-handle rejected).
            let mem = rng.u32v();
            let p = CtxDmaAllocParams::new(
                mem,
                nv_win_core::gpu::display::evo_ctxdma_model::ctxdma_flags_surface(rng.boolean()),
                rng.u32v() as u64,
            );
            let mut out = vec![0u8; 32];
            match p.encode(&mut out) {
                Ok(32) => {
                    assert_ne!(mem, 0);
                    log.extend_from_slice(&out);
                }
                _ => assert_eq!(mem, 0),
            }
            let mut b = vec![0u8; rng.below(6)];
            if b.len() >= 4 {
                assert_eq!(
                    encode_ctxdma_bind(rng.u32v(), &mut b),
                    Ok(4),
                    "bind encodes into 4+ bytes"
                );
            } else {
                assert!(encode_ctxdma_bind(rng.u32v(), &mut b).is_err());
            }
            // DMAOBJ flags/range encode; invalid ranges reject.
            let f = dmaobj_flags0(rng.boolean(), rng.boolean(), 1 + rng.below(3) as u32);
            assert!(f.is_some());
            let tgt = rng.below(5) as u32;
            assert_eq!(
                dmaobj_flags0(false, false, tgt).is_some(),
                (1..=3).contains(&tgt)
            );
            if let Ok(r) = DmaobjRange::new((rng.u32v() as u64) & !0xFF, rng.u32v() as u64) {
                let mut d = vec![0u8; 24];
                assert_eq!(r.encode(f.unwrap(), &mut d), Ok(24));
                log.extend_from_slice(&d);
            }
            // Lifecycle phases advance strictly forward then stop.
            let mut ph = CtxDmaPhase::BackingAllocated;
            let mut n = 0;
            while let Some(q) = ph.advance() {
                ph = q;
                n += 1;
            }
            assert_eq!((ph, n), (CtxDmaPhase::Freed, 4));
            // Segment carve over random geometries: accept iff 64 KiB
            // aligned, >= 128 KiB, BAR aligned; never wraps.
            let rep = rng.u32v() as u64 * 0x1000;
            let bar = rng.u32v() as u64 * 0x1000;
            match carve_instmem_from_reported(rep, bar) {
                Ok(c) => {
                    assert!(rep >= 0x2_0000);
                    assert_eq!(c.usable_bytes + 0x1_0000, rep);
                    assert_eq!(c.inst_phys_addr, bar + c.usable_bytes);
                    log.extend_from_slice(&c.inst_phys_addr.to_le_bytes());
                }
                Err(_) => {
                    assert!(
                        rep < 0x2_0000
                            || !rep.is_multiple_of(0x1_0000)
                            || !bar.is_multiple_of(0x1_0000)
                            || bar.checked_add(rep.saturating_sub(0x1_0000)).is_none()
                    );
                    log.push(0xEC);
                }
            }
            // Handle map over random handles: accept implies all five
            // well-formed, distinct where sharing a chid, VRAM/RDWR.
            let sync_base = (rng.u32v() as u64) & !0xFFF | 0x1_0000_0000;
            let iso_base = 0x2_0000_0000u64;
            if let (Some(cs), Some(ws), Some(iso)) = (
                NotifierCtxDma::for_slot(rng.u32v(), sync_base, 0),
                NotifierCtxDma::for_slot(rng.u32v(), sync_base, 1),
                IsoCtxDma::whole_vram(rng.u32v(), iso_base),
            ) {
                let map = Gate5HandleMap {
                    core_channel: 0xC67D_0000,
                    window_channel: 0xC67E_0000 | (rng.below(32) as u32),
                    window_instance: rng.below(33) as u32,
                    core_sync: cs,
                    core_record: 0,
                    window_sync: ws,
                    window_record: 1,
                    iso,
                };
                if verify_gate5_handle_map(&map).is_ok() {
                    assert_ne!(map.window_sync.handle, map.iso.handle);
                    log.extend_from_slice(&map.iso.handle.to_le_bytes());
                } else {
                    log.push(0xEB);
                }
            }
        }
        log
    };
    let first = run_once(0xC7D0_0001);
    let second = run_once(0xC7D0_0001);
    assert_eq!(first, second, "ctxdma replay must be deterministic");
    assert!(!first.is_empty());
}
