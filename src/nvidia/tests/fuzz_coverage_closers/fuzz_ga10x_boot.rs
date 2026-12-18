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
