#[test]
fn fuzz_gate6_multi_surface_lifecycle() {
    use nv_win_core::gpu::display::evo_channel_model::NotifierCtxDma;
    use nv_win_core::gpu::display::evo_channel_model::ADDR_FBMEM;
    use nv_win_core::gpu::display::evo_ctxdma_model::{
        carve_instmem_from_reported, DisplayInstMem, DrainProof, FlipAction, FlipBuffer,
        Gate6Config, Gate6Lifecycle, Gate6State, Gate6Transport, IsoStrategy, DISP_INST_MEM_BYTES,
        MAX_FLIP_BUFFERS,
    };

    struct FuzzG6 {
        ops: u32,
        fail_at: Option<usize>,
        desc_offs: Vec<u32>,
    }
    impl Gate6Transport for FuzzG6 {
        type Error = u32;
        fn write_instmem(&mut self, o: u32, _b: &[u8]) -> Result<(), u32> {
            self.desc_offs.push(o);
            let i = self.ops;
            self.ops += 1;
            if self.fail_at == Some(i as usize) {
                Err(0xF00D)
            } else {
                Ok(())
            }
        }
        fn zero_instmem(&mut self, _o: u32, _l: u32) -> Result<(), u32> {
            let i = self.ops;
            self.ops += 1;
            if self.fail_at == Some(i as usize) {
                Err(0xF00D)
            } else {
                Ok(())
            }
        }
        fn write_inst_mem_control(&mut self, _p: &mut [u8]) -> Result<(), u32> {
            let i = self.ops;
            self.ops += 1;
            if self.fail_at == Some(i as usize) {
                Err(0xF00D)
            } else {
                Ok(())
            }
        }
    }

    fn cfg() -> Gate6Config {
        let carve = carve_instmem_from_reported(0x1000_0000, 0xC000_0000).unwrap();
        Gate6Config {
            inst: DisplayInstMem::reserve(carve.inst_phys_addr, DISP_INST_MEM_BYTES, ADDR_FBMEM)
                .unwrap(),
            window_chid: 3,
            window_instance: 2,
            core_channel: 0xC67D_0000,
            window_channel: 0xC67E_0002,
            core_sync: NotifierCtxDma::for_slot(0xF000_0000, 0x1_0000_0000, 0).unwrap(),
            core_record: 0,
            window_sync: NotifierCtxDma::for_slot(0xF000_0000, 0x1_0000_0000, 1).unwrap(),
            window_record: 1,
            rm_client: 0x42,
            cursor_handle: 0xF000_0001,
            iso_handle_base: 0xFB00_0004,
            vram_bytes: 0x1000_0000,
        }
    }

    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut log = Vec::new();
        for _ in 0..48 {
            let n = 1 + rng.below(MAX_FLIP_BUFFERS);
            let strategy = if rng.boolean() {
                IsoStrategy::SharedWholeVram
            } else {
                IsoStrategy::PerBuffer
            };
            let buffers: Vec<FlipBuffer> = (0..n)
                .map(|i| FlipBuffer {
                    phys_addr: 0x0100_0000 + i as u64 * rng.below(0x40) as u64 * 0x10_0000,
                    size_bytes: 0x800_000,
                    pitch_bytes: 7680,
                    block_linear: rng.boolean(),
                })
                .collect();
            let cursor = if rng.boolean() {
                Some(FlipBuffer {
                    phys_addr: 0x0080_0000,
                    size_bytes: 0x10_000,
                    pitch_bytes: 1024,
                    block_linear: false,
                })
            } else {
                None
            };
            let op_bound = 2 + n + 2;
            let fail_at = if rng.below(3) == 0 {
                Some(rng.below(op_bound))
            } else {
                None
            };
            let mut t = FuzzG6 {
                ops: 0,
                fail_at,
                desc_offs: Vec::new(),
            };
            let mut lc = Gate6Lifecycle::new(&mut t, cfg());
            match lc.bring_up(&buffers, strategy, cursor) {
                Ok(bound) => {
                    assert_eq!(bound, n);
                    assert_eq!(lc.state(), Gate6State::Bound);
                    assert!(lc.ramht_len() <= 1024);
                    for b in lc.transport_mut().desc_offs.iter() {
                        assert!(*b < 0x1_0000, "descriptor outside instmem carve");
                    }
                    for _ in 0..4 {
                        let idx = rng.below(n);
                        match lc.flip(idx) {
                            Ok(FlipAction::OffsetOnly {
                                offset_units,
                                pitch_units,
                            }) => {
                                assert!(matches!(strategy, IsoStrategy::SharedWholeVram));
                                assert_eq!(offset_units as u64, buffers[idx].phys_addr / 256);
                                assert_eq!(pitch_units, 120);
                                log.extend_from_slice(&offset_units.to_le_bytes());
                            }
                            Ok(FlipAction::RebindHandle {
                                handle,
                                offset_units,
                                pitch_units,
                            }) => {
                                assert!(matches!(strategy, IsoStrategy::PerBuffer));
                                assert_eq!(handle, 0xFB00_0004 + idx as u32);
                                assert_eq!(offset_units, 0);
                                assert_eq!(pitch_units, 120);
                                log.extend_from_slice(&handle.to_le_bytes());
                            }
                            Err(e) => panic!("flip failed: {e:?}"),
                        }
                    }
                    if let Some(c) = cursor {
                        assert!(lc.flip_cursor(&c).is_ok());
                    }
                    if rng.boolean() {
                        lc.disable(DrainProof::Quiesced).unwrap();
                        assert!(lc.flip(0).is_err());
                        lc.enable().unwrap();
                    }
                    let freed = lc.teardown(DrainProof::Quiesced).unwrap();
                    assert!(freed >= 1);
                    assert_eq!(lc.live_handles(), 0);
                    assert_eq!(lc.teardown(DrainProof::Quiesced), Ok(0));
                    log.push(0x66);
                }
                Err(e) => {
                    assert!(!e.rollback_failed);
                    assert_eq!(
                        lc.live_handles(),
                        0,
                        "leaked after {:?} at {:?}",
                        e.step,
                        e.fault
                    );
                    assert_eq!(lc.live_buffers(), 0);
                    assert_eq!(lc.state(), Gate6State::Empty);
                    log.push(0xEE);
                }
            }
        }
        log
    };
    let first = run_once(0x6A11_0001);
    let second = run_once(0x6A11_0001);
    assert_eq!(first, second, "gate6 replay must be deterministic");
    assert!(!first.is_empty());
}

/// R4 differential: `tdr_recovery::clamp_last_aborted_fence` against
/// an independent wrapping-distance reference over randomized serial
/// windows (including windows straddling the u32 wrap). Reference:
/// with `width = submitted - notified` (serial, < 2^31 by
/// construction), a candidate at wrapping distance `d` from
/// notified is in-window iff `d <= width`, ahead of the window iff
/// `width < d < 2^31`, and behind it iff `d >= 2^31`.
#[test]
fn fuzz_tdr_recovery_clamp_matches_reference() {
    use nv_win_core::tdr_recovery::{
        clamp_last_aborted_fence, reset_engine_verdict, ResetEngineVerdict,
    };
    fn reference(candidate: u32, notified: u32, submitted: u32) -> u32 {
        let width = submitted.wrapping_sub(notified);
        let d = candidate.wrapping_sub(notified);
        if d <= width {
            candidate
        } else if d < 0x8000_0000 {
            submitted
        } else {
            notified
        }
    }
    let mut rng = XorShift::new(0x7d72_0001);
    for _ in 0..20_000 {
        let notified = rng.u32v();
        let width = (rng.below(2048) as u32).min(0x7fff_ffff);
        let submitted = notified.wrapping_add(width);
        let offset = (rng.below(4096) as i64) - 1024;
        let candidate = notified.wrapping_add(offset as u32);
        let want = reference(candidate, notified, submitted);
        assert_eq!(
            clamp_last_aborted_fence(candidate, notified, submitted),
            want,
            "candidate={candidate:#x} window=[{notified:#x},{submitted:#x}]"
        );
        // Verdict: absent executor or out-of-range node always fails;
        // otherwise the verdict carries the clamped fence.
        let hw = rng.boolean();
        let in_range = rng.boolean();
        let verdict = reset_engine_verdict(hw, in_range, candidate, notified, submitted);
        if hw && in_range {
            assert_eq!(verdict, ResetEngineVerdict::Reset { last_aborted: want });
        } else {
            assert_eq!(verdict, ResetEngineVerdict::Fail);
        }
    }
}

/// Deterministic fuzz for the P5 read-only PCIe ASPM/AER decoders.
/// Random register words/bytes never panic; ASPM negotiated level is the
/// support/control intersection; AER class matches raw status/severity;
/// and malformed byte/word lengths fail closed.
#[test]
fn fuzz_pcie_aspm_aer_decoders() {
    use nv_win_core::gpu::pcie_aspm_aer::aer::{
        decode_aer_capability, decode_aer_config_bytes, decode_aer_status, AerErrorClass,
        DecodeError, AER_MIN_BYTES, AER_MIN_WORDS,
    };
    use nv_win_core::gpu::pcie_aspm_aer::aspm::{
        decode_aspm, decode_aspm_control, decode_aspm_support, AspmLevel, AspmSupport,
    };
    let mut rng = XorShift::new(0x0A5E_0001);
    for _ in 0..20_000 {
        let cap = rng.u32v();
        let ctl = rng.u32v() as u16;
        let d = decode_aspm(cap, ctl);
        assert_eq!(d.support, decode_aspm_support(cap));
        assert_eq!(d.enabled, decode_aspm_control(ctl));
        let sbits = match d.support {
            AspmSupport::NotSupported | AspmSupport::Reserved => 0u8,
            AspmSupport::L0sOnly => 1,
            AspmSupport::L0sAndL1 => 3,
        };
        let ebits = match d.enabled {
            AspmLevel::Disabled => 0u8,
            AspmLevel::L0s => 1,
            AspmLevel::L1 => 2,
            AspmLevel::L0sAndL1 => 3,
        };
        let want = match (ebits & sbits) & 3 {
            0 => AspmLevel::Disabled,
            1 => AspmLevel::L0s,
            2 => AspmLevel::L1,
            _ => AspmLevel::L0sAndL1,
        };
        assert_eq!(d.negotiated, want, "cap={cap:#x} ctl={ctl:#x}");
        assert_eq!(d.l0s_exit_latency as u32, (cap >> 12) & 7);
        assert_eq!(d.l1_exit_latency as u32, (cap >> 15) & 7);
        assert_eq!(d.clock_power_management, (cap & (1 << 18)) != 0);
    }

    for _ in 0..20_000 {
        let u = rng.u32v();
        let severity = rng.u32v();
        let corr = rng.u32v();
        let status = decode_aer_status(u, severity, corr);
        assert_eq!(status.fatal_bits, u & severity);
        assert_eq!(status.nonfatal_bits, u & !severity);
        assert_eq!(status.correctable_bits, corr);
        let want_class = if status.fatal_bits != 0 {
            AerErrorClass::Fatal
        } else if status.nonfatal_bits != 0 {
            AerErrorClass::NonFatal
        } else if corr != 0 {
            AerErrorClass::Correctable
        } else {
            AerErrorClass::None
        };
        assert_eq!(status.class, want_class);

        let words = [
            rng.u32v(),
            u,
            rng.u32v(),
            severity,
            corr,
            rng.u32v(),
            rng.u32v(),
        ];
        let decoded = decode_aer_capability(&words).expect("minimum AER words");
        assert_eq!(decoded.status, status);
        assert_eq!(decoded.uncorrectable_status, u);
        assert_eq!(decoded.uncorrectable_severity, severity);
        assert_eq!(decoded.correctable_status, corr);

        let n = rng.below(AER_MIN_WORDS);
        assert_eq!(
            decode_aer_capability(&words[..n]),
            Err(DecodeError::TruncatedWords {
                need_words: AER_MIN_WORDS,
                got_words: n,
            }),
            "n={n}"
        );
    }

    for _ in 0..2_000 {
        let len = rng.below(65);
        let mut bytes = [0u8; 64];
        for b in bytes.iter_mut().take(len) {
            *b = rng.u32v() as u8;
        }
        let res = decode_aer_config_bytes(&bytes[..len]);
        if !len.is_multiple_of(4) {
            assert_eq!(
                res,
                Err(DecodeError::MisalignedBytes { len_bytes: len }),
                "len={len}"
            );
        } else if len < AER_MIN_BYTES {
            assert_eq!(
                res,
                Err(DecodeError::TruncatedWords {
                    need_words: AER_MIN_WORDS,
                    got_words: len / 4,
                }),
                "len={len}"
            );
        } else {
            assert!(res.is_ok(), "len={len}");
        }
    }
}

/// Deterministic property/differential fuzz for the PT-4 graded thermal
/// monitor: seeded snapshots/policy rows must match the independent tri-state
/// oracle, unknown live sources never contribute mask bits, and zero-power
/// Rubin policy rows stay fully Unknown.
#[test]
fn fuzz_thermal_monitor_graded_report() {
    use nv_win_core::gpu::chip_arch::ArchFamily;
    use nv_win_core::gpu::nvml_policy_model::{
        policy_for, THROTTLE_REASON_GPU_IDLE, THROTTLE_REASON_HW_POWER_BRAKES_SLOWDOWN,
        THROTTLE_REASON_HW_SLOWDOWN, THROTTLE_REASON_HW_THERMAL_SLOWDOWN,
        THROTTLE_REASON_SW_POWER_CAP, THROTTLE_REASON_SW_THERMAL_SLOWDOWN,
    };
    use nv_win_core::gpu::telemetry::GpuTelemetrySnapshot;
    use nv_win_core::gpu::thermal_monitor::{ReasonKnowledge, ThrottleReport};
    let archs = [
        ArchFamily::Ampere,
        ArchFamily::Ada,
        ArchFamily::Blackwell2,
        ArchFamily::Rubin,
    ];
    let mut rng = XorShift::new(0x7E4A_0001);
    for _ in 0..10_000 {
        let arch = archs[rng.below(archs.len())];
        let policy = policy_for(arch);
        let temps = [
            None,
            Some(0),
            Some(rng.u32v()),
            Some(policy.thermal.slowdown_deci_c),
            Some(policy.thermal.shutdown_deci_c),
        ];
        let temp = temps[rng.below(temps.len())];
        let draws = [None, Some(0), Some(rng.u32v()), Some(500_000)];
        let draw = draws[rng.below(draws.len())];
        let limits = [None, Some(0), Some(rng.u32v()), Some(450_000)];
        let limit = limits[rng.below(limits.len())];
        let snapshot = GpuTelemetrySnapshot {
            temperature_deci_c: temp,
            power_draw_mw: draw,
            power_limit_mw: limit,
            ..GpuTelemetrySnapshot::default()
        };
        let report = ThrottleReport::from_policy_and_snapshot(&policy, &snapshot);
        assert_eq!(
            report,
            ThrottleReport::from_policy_and_snapshot(&policy, &snapshot),
            "report must be fixed by policy+snapshot"
        );
        assert_eq!(report.hw_slowdown, ReasonKnowledge::Unknown);
        assert_eq!(report.idle, ReasonKnowledge::Unknown);
        if !policy.power.present() {
            assert_eq!(report.sw_thermal_slowdown, ReasonKnowledge::Unknown);
            assert_eq!(report.hw_thermal_slowdown, ReasonKnowledge::Unknown);
            assert_eq!(report.sw_power_cap, ReasonKnowledge::Unknown);
            assert_eq!(report.policy_trip_slowdown_deci_c, None);
            assert_eq!(report.policy_trip_shutdown_deci_c, None);
            assert_eq!(report.active_mask(), 0);
            continue;
        }
        assert_eq!(
            report.policy_trip_slowdown_deci_c,
            Some(policy.thermal.slowdown_deci_c)
        );
        assert_eq!(
            report.policy_trip_shutdown_deci_c,
            Some(policy.thermal.shutdown_deci_c)
        );
        let want_sw_thermal = temp.map_or(ReasonKnowledge::Unknown, |t| {
            ReasonKnowledge::Known(t >= policy.thermal.slowdown_deci_c)
        });
        let want_hw_thermal = temp.map_or(ReasonKnowledge::Unknown, |t| {
            ReasonKnowledge::Known(t >= policy.thermal.shutdown_deci_c)
        });
        let want_power_cap = match (draw, limit) {
            (Some(d), Some(l)) => ReasonKnowledge::Known(d > l),
            _ => ReasonKnowledge::Unknown,
        };
        assert_eq!(report.sw_thermal_slowdown, want_sw_thermal);
        assert_eq!(report.hw_thermal_slowdown, want_hw_thermal);
        assert_eq!(report.sw_power_cap, want_power_cap);
        let mut want_mask = 0u64;
        if want_sw_thermal == ReasonKnowledge::Known(true) {
            want_mask |= THROTTLE_REASON_SW_THERMAL_SLOWDOWN;
        }
        if want_hw_thermal == ReasonKnowledge::Known(true) {
            want_mask |= THROTTLE_REASON_HW_THERMAL_SLOWDOWN;
        }
        if want_power_cap == ReasonKnowledge::Known(true) {
            want_mask |= THROTTLE_REASON_SW_POWER_CAP;
        }
        assert_eq!(report.active_mask(), want_mask);
        assert_eq!(
            report.active_mask()
                & (THROTTLE_REASON_HW_SLOWDOWN
                    | THROTTLE_REASON_GPU_IDLE
                    | THROTTLE_REASON_HW_POWER_BRAKES_SLOWDOWN),
            0,
            "unknown/unset reasons must not contribute bits"
        );
    }
}
