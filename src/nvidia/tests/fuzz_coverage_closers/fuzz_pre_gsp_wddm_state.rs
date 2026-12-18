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
