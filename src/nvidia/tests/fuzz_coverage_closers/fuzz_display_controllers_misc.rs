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
