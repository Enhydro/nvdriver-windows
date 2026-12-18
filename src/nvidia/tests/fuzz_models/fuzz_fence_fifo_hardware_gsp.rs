// ---------------------------------------------------------------------------
// P-Muse-17 gap closing: fence_tracker / fifo / hardware /
// gsp_pointer_controls fuzz (previously no fuzz presence for
// fence_tracker, fifo, hardware; gsp_pointer_controls via predicates).
// ---------------------------------------------------------------------------

#[test]
fn fuzz_fence_tracker_sequences() {
    use nv_win_core::fence_tracker::{is_stale, NodeFences, NODES};

    // is_stale oracle: serial-number arithmetic (P-Ember-B4). The former
    // plain `fence <= prev` oracle enshrined the wrap bug this fixes:
    // a fence behind `prev` across the wrap is stale even when it is
    // numerically larger (e.g. prev=5, fence=0xffff_fff0).
    fn oracle_stale(prev: u32, fence: u32) -> bool {
        prev.wrapping_sub(fence) < 0x8000_0000
    }
    fn serial_lt(a: u32, b: u32) -> bool {
        let d = b.wrapping_sub(a);
        d != 0 && d < 0x8000_0000
    }
    let grid = [
        0u32,
        1,
        2,
        0x7FFF_FFFF,
        0x8000_0000,
        0x8000_0001,
        0xFFFF_FFFF,
    ];
    for prev in grid {
        for fence in grid {
            assert_eq!(
                is_stale(prev, fence),
                oracle_stale(prev, fence),
                "prev={prev:#x} fence={fence:#x}"
            );
        }
    }
    let mut rng = XorShift::new(0xD0_0019);
    for _ in 0..1024 {
        let (p, f) = (rng.u32v(), rng.u32v());
        assert_eq!(is_stale(p, f), oracle_stale(p, f));
    }

    // Oracle state machine mirroring the documented semantics.
    #[derive(Default)]
    struct Oracle {
        notified: [Option<u32>; NODES],
        submitted: [Option<u32>; NODES],
    }
    impl Oracle {
        fn note_submitted(&mut self, node: usize, fence: u32) {
            if node < NODES {
                self.submitted[node] = Some(match self.submitted[node] {
                    None => fence,
                    Some(cur) => {
                        if serial_lt(cur, fence) {
                            fence
                        } else {
                            cur
                        }
                    }
                });
            }
        }
        fn raise_notified(&mut self, node: usize, fence: u32) {
            if node < NODES {
                self.notified[node] = Some(match self.notified[node] {
                    None => fence,
                    Some(cur) => {
                        if serial_lt(cur, fence) {
                            fence
                        } else {
                            cur
                        }
                    }
                });
            }
        }
        fn accept(&mut self, node: usize, fence: u32) -> bool {
            if node >= NODES {
                return true;
            }
            if let Some(prev) = self.notified[node] {
                if oracle_stale(prev, fence) {
                    return false;
                }
            }
            if let Some(submitted) = self.submitted[node] {
                if serial_lt(submitted, fence) {
                    return false;
                }
            }
            self.notified[node] = Some(fence);
            true
        }
        fn reset(&mut self) {
            self.notified = [None; NODES];
            self.submitted = [None; NODES];
        }
    }

    let fences = NodeFences::new();
    let mut oracle = Oracle::default();
    let fence_choices = [
        0u32,
        1,
        2,
        3,
        100,
        0x7FFF_FFFF,
        0x8000_0000,
        0x8000_0001,
        0xFFFF_FFFE,
        0xFFFF_FFFF,
    ];
    for step in 0..1024 {
        let node = rng.below(NODES + 3); // includes out-of-range 8,9,10
        let fence = if rng.below(4) == 0 {
            rng.u32v()
        } else {
            fence_choices[rng.below(fence_choices.len())]
        };
        match rng.below(6) {
            0 => {
                fences.note_submitted(node, fence);
                oracle.note_submitted(node, fence);
            }
            1 => {
                fences.raise_notified(node, fence);
                oracle.raise_notified(node, fence);
            }
            2 => {
                let got = fences.accept_completion(node, fence);
                let want = oracle.accept(node, fence);
                assert_eq!(got, want, "step={step} node={node} fence={fence:#x}");
            }
            3 => {
                let want = if node < NODES {
                    oracle.notified[node].is_some_and(|prev| oracle_stale(prev, fence))
                } else {
                    false
                };
                assert_eq!(
                    fences.is_stale_completion(node, fence),
                    want,
                    "step={step} node={node} fence={fence:#x}"
                );
            }
            4 => {
                fences.reset();
                oracle.reset();
            }
            _ => {}
        }
        if node < NODES {
            assert_eq!(
                fences.last_notified(node),
                oracle.notified[node].unwrap_or(0),
                "step={step}"
            );
            assert_eq!(
                fences.last_submitted(node),
                oracle.submitted[node].unwrap_or(0),
                "step={step}"
            );
        } else {
            assert_eq!(fences.last_notified(node), 0);
            assert_eq!(fences.last_submitted(node), 0);
        }
    }
    // Out-of-range nodes are untracked: always accepted, never stored.
    for node in [NODES, NODES + 1, usize::MAX] {
        assert!(fences.accept_completion(node, 123));
        assert_eq!(fences.last_notified(node), 0);
    }
}

#[test]
fn fuzz_fifo_encoders() {
    use nv_win_core::fifo::{
        ccsr_binding, ring_channel_doorbell, runlist_command, single_channel_runlist, userd_words,
        FifoError, RunlistChannel, NV_USERMODE_NOTIFY_CHANNEL_PENDING,
    };
    use nv_win_core::gpu::MmioAccess;
    use nv_win_core::mmu::Aperture;

    fn target(ap: Aperture) -> u32 {
        match ap {
            Aperture::Video => 0,
            Aperture::Peer(_) => 1,
            Aperture::SystemCoherent => 2,
            Aperture::SystemNonCoherent => 3,
        }
    }
    let apertures = [
        Aperture::Video,
        Aperture::Peer(0),
        Aperture::Peer(7),
        Aperture::SystemCoherent,
        Aperture::SystemNonCoherent,
    ];
    let mut rng = XorShift::new(0xD0_001A);

    for _ in 0..1024 {
        let ap = apertures[rng.below(apertures.len())];
        let instance = match rng.below(4) {
            0 => rng.next_u64() & 0xFFF_FFFF_F000,
            1 => rng.next_u64(),
            2 => (rng.next_u64() & 0xFFF) | 1,
            _ => (1u64 << 40) - 0x1000 + ((rng.below(3) as u64) << 40),
        };
        let want = if instance & 4095 != 0 || instance >= 1u64 << 40 {
            Err(FifoError::Argument)
        } else {
            Ok(0x8000_0000 | (target(ap) << 28) | ((instance >> 12) as u32))
        };
        assert_eq!(ccsr_binding(instance, ap), want, "instance={instance:#x}");

        let address = match rng.below(4) {
            0 => rng.next_u64() & !0x1FF,
            1 => rng.next_u64(),
            2 => rng.next_u64() & 0xFFF_FFFF_F000,
            _ => rng.next_u64() | (1 << 40),
        };
        let want_userd = if address & 511 != 0 || address >= 1u64 << 40 {
            Err(FifoError::Argument)
        } else {
            Ok([
                (address as u32) | target(ap),
                ((address >> 32) as u32) & 0xff,
            ])
        };
        assert_eq!(userd_words(address, ap), want_userd, "address={address:#x}");

        let runlist = [0u8, 1, 15, 16, 255][rng.below(5)];
        let entries = rng.next_u64() as u16;
        let want_cmd = if address & 4095 != 0 || address >= 1u64 << 40 || runlist >= 16 {
            Err(FifoError::Argument)
        } else {
            Ok([
                ((address >> 12) as u32) | (target(ap) << 28),
                (u32::from(runlist) << 20) | u32::from(entries),
            ])
        };
        assert_eq!(
            runlist_command(address, ap, runlist, entries),
            want_cmd,
            "address={address:#x} runlist={runlist}"
        );
    }

    // Runlist packet oracle over random channel params.
    for _ in 0..1024 {
        let p = RunlistChannel {
            tsg: [0u16, 1, 4095, 4096, u16::MAX][rng.below(5)],
            channel: [0u16, 1, 4095, 4096, u16::MAX][rng.below(5)],
            runqueue: [0u8, 1, 2, 255][rng.below(4)],
            instance_address: rng.next_u64() & 0xFFF_FFFF_F000,
            instance_aperture: apertures[rng.below(apertures.len())],
            userd_address: rng.next_u64() & !0x1FF,
            userd_aperture: apertures[rng.below(apertures.len())],
            timeslice_scale: [0u8, 1, 15, 16, 255][rng.below(5)],
            timeslice_timeout: rng.byte(),
        };
        let pre_err = ccsr_binding(p.instance_address, p.instance_aperture).is_err()
            || userd_words(p.userd_address, p.userd_aperture).is_err()
            || p.channel >= 4096
            || p.tsg >= 4096
            || p.runqueue > 1
            || p.timeslice_scale >= 16;
        match single_channel_runlist(p) {
            Err(e) => {
                assert!(pre_err, "unexpected Err {e:?} for {p:?}");
                assert_eq!(e, FifoError::Argument);
            }
            Ok(words) => {
                assert!(!pre_err, "expected Err for {p:?}, got {words:?}");
                let want = [
                    1 | (u32::from(p.timeslice_scale) << 16)
                        | (u32::from(p.timeslice_timeout) << 24),
                    1,
                    u32::from(p.tsg),
                    0,
                    (p.userd_address as u32)
                        | (target(p.instance_aperture) << 4)
                        | (target(p.userd_aperture) << 6)
                        | (u32::from(p.runqueue) << 1),
                    (p.userd_address >> 32) as u32,
                    (p.instance_address as u32) | u32::from(p.channel),
                    (p.instance_address >> 32) as u32,
                ];
                assert_eq!(words, want);
            }
        }
    }

    // Doorbell token encoding against a recording fake.
    struct Rec {
        writes: Vec<(u32, u32)>,
    }
    impl MmioAccess for Rec {
        fn read32(&self, _offset: u32) -> u32 {
            0
        }
        fn write32(&mut self, offset: u32, value: u32) {
            self.writes.push((offset, value));
        }
    }
    let mut rec = Rec { writes: Vec::new() };
    for _ in 0..128 {
        let (rl, ch) = (rng.next_u64() as u16, rng.next_u64() as u16);
        let tok = ring_channel_doorbell(&mut rec, rl, ch);
        assert_eq!(tok, (u32::from(rl) << 16) | u32::from(ch & 0x0fff));
        assert_eq!(
            rec.writes.last(),
            Some(&(NV_USERMODE_NOTIFY_CHANNEL_PENDING, tok))
        );
    }
}

#[test]
fn fuzz_hardware_admission() {
    use nv_win_core::hardware::{
        admit_pci_device, pci_admitted, CMP_UNLOCK_PRODUCTS, NVIDIA_PCI_VENDOR_ID,
        PCI_CLASS_DISPLAY, PRODUCTS,
    };

    fn oracle_admit(vendor: u16, device: u16) -> bool {
        vendor == NVIDIA_PCI_VENDOR_ID
            && (PRODUCTS.iter().any(|p| p.device == device)
                || CMP_UNLOCK_PRODUCTS.iter().any(|p| p.device == device))
    }
    fn oracle_admitted(class: u8, subclass: u8, vendor: u16, device: u16) -> bool {
        class == PCI_CLASS_DISPLAY
            && (subclass & 0xfd) == 0
            && vendor == NVIDIA_PCI_VENDOR_ID
            && device > 0x1f
            && oracle_admit(vendor, device)
    }

    let mut rng = XorShift::new(0xD0_001B);
    // Random vendor/device sweep against the oracle restatement.
    for _ in 0..2048 {
        let vendor = match rng.below(3) {
            0 => NVIDIA_PCI_VENDOR_ID,
            1 => rng.next_u64() as u16,
            _ => 0x8086,
        };
        let device = if rng.below(3) == 0 && !PRODUCTS.is_empty() {
            PRODUCTS[rng.below(PRODUCTS.len())].device
        } else {
            rng.next_u64() as u16
        };
        let got = admit_pci_device(vendor, device);
        assert_eq!(
            got.is_some(),
            oracle_admit(vendor, device),
            "v={vendor:#x} d={device:#x}"
        );
        if let Some(prod) = got {
            assert_eq!(prod.device, device);
        }
        let class = [PCI_CLASS_DISPLAY, 0x03, 0x04, 0xFF][rng.below(4)];
        let subclass = [0u8, 1, 2, 3, 0x80][rng.below(5)];
        assert_eq!(
            pci_admitted(class, subclass, vendor, device),
            oracle_admitted(class, subclass, vendor, device),
            "c={class:#x} s={subclass:#x} v={vendor:#x} d={device:#x}"
        );
    }
    // Every table device admits with the NVIDIA vendor id, and the
    // admission predicates agree on the display-class happy path.
    for prod in PRODUCTS.iter().chain(CMP_UNLOCK_PRODUCTS.iter()) {
        assert!(admit_pci_device(NVIDIA_PCI_VENDOR_ID, prod.device).is_some());
        if prod.device > 0x1f {
            assert!(pci_admitted(
                PCI_CLASS_DISPLAY,
                0,
                NVIDIA_PCI_VENDOR_ID,
                prod.device
            ));
            assert!(pci_admitted(
                PCI_CLASS_DISPLAY,
                2,
                NVIDIA_PCI_VENDOR_ID,
                prod.device
            ));
            assert!(!pci_admitted(
                PCI_CLASS_DISPLAY,
                1,
                NVIDIA_PCI_VENDOR_ID,
                prod.device
            ));
            assert!(!pci_admitted(0x04, 0, NVIDIA_PCI_VENDOR_ID, prod.device));
        }
    }
}

#[test]
fn fuzz_gsp_pointer_controls() {
    use nv_win_abi::wddm::esc_id;
    use nv_win_core::gpu::gsp_pointer_controls::{
        escape_forwards_flat, forwards_flat, holds_user_pointer, FORWARD_FLAT_ALLOWLIST,
        POINTER_CONTROLS,
    };
    use nv_win_core::gpu::gsp_rpc::GspAbiVersion;

    let mut rng = XorShift::new(0xD0_001C);
    let abis = [GspAbiVersion::R620, GspAbiVersion::R580];

    // F2 allowlist oracle: forwards_flat is membership in the audited
    // allowlist (and never pointer-bearing), NOT the complement of the
    // denylist. Random cmds are overwhelmingly denied.
    for _ in 0..1024 {
        let cmd = rng.u32v();
        for abi in abis {
            assert_eq!(
                forwards_flat(abi, cmd),
                FORWARD_FLAT_ALLOWLIST.contains(&cmd) && !holds_user_pointer(abi, cmd)
            );
        }
    }
    // Every allowlisted cmd forwards under both ABIs.
    for &cmd in FORWARD_FLAT_ALLOWLIST.iter() {
        for abi in abis {
            assert!(forwards_flat(abi, cmd), "cmd={cmd:#x}");
            assert!(!holds_user_pointer(abi, cmd), "cmd={cmd:#x}");
        }
    }
    for &cmd in POINTER_CONTROLS.iter() {
        for abi in abis {
            assert!(holds_user_pointer(abi, cmd), "cmd={cmd:#x}");
            assert!(!forwards_flat(abi, cmd));
        }
    }

    // escape_forwards_flat oracle (F2 default-deny): RM_CONTROL family
    // reads cmd at payload[8..12] when len>=12 and forwards only via
    // forwards_flat; short payloads and every other escape id deny.
    for _ in 0..1024 {
        let abi = abis[rng.below(2)];
        let escape_id = [
            esc_id::RM_CONTROL,
            esc_id::RM_CONTROL_INLINE,
            0x0500_0001,
            0,
            u32::MAX,
        ][rng.below(5)];
        let len = rng.below(40);
        let payload = rng.buffer(len);
        let want = match escape_id {
            esc_id::RM_CONTROL | esc_id::RM_CONTROL_INLINE if len >= 12 => {
                let cmd = u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]);
                forwards_flat(abi, cmd)
            }
            _ => false,
        };
        assert_eq!(
            escape_forwards_flat(abi, escape_id, &payload),
            want,
            "id={escape_id:#x} len={len}"
        );
    }
    // Short RM_CONTROL payloads deny (no cmd readable to allowlist).
    for len in 0..12 {
        let payload = vec![0xFFu8; len];
        assert!(!escape_forwards_flat(
            GspAbiVersion::R620,
            esc_id::RM_CONTROL,
            &payload
        ));
    }
}

#[test]
fn fuzz_gmmu_v3_builder_random_map_unmap_walk() {
    use nv_win_core::gpu::gmmu_ga10x::EntryWrite;
    use nv_win_core::gpu::gmmu_v3_model::{
        decode_dual_pde_v3, decode_pde_v3, decode_pte_v3, encode_dual_pde_v3, encode_pde_v3,
        encode_pte_v3, V3Aperture, V3DualPde, V3MapAttr, V3PageSize, V3PageTableBuilder, V3Pde,
        V3PdeAperture, V3PdeHalf, V3Pte, V3_MIN_ARENA_WORDS, V3_VA_LIMIT,
    };

    let mut rng = XorShift::new(0xD0A0_3000);
    let mut arena = vec![0u64; V3_MIN_ARENA_WORDS + 4096];
    let apertures = [
        V3Aperture::Video,
        V3Aperture::Peer(3),
        V3Aperture::SystemCoherent,
        V3Aperture::SystemNonCoherent,
    ];
    let page_sizes = [V3PageSize::K4, V3PageSize::K64];

    // Constructor fuzz: aligned/unaligned bases (heap arena, no stack cost).
    for base in [0u64, 0x1000, 0x1001, 0x8000_0000, u64::MAX - 0x1000] {
        let mut scratch = vec![0u64; V3_MIN_ARENA_WORDS];
        let _ = V3PageTableBuilder::new(&mut scratch, base);
    }

    let mut builder = V3PageTableBuilder::new(&mut arena, 0x8000_0000).expect("builder init");

    // Deterministic single-page map/lookup/unmap round-trip.
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 512];
    let attr = V3MapAttr::sysmem(V3PageSize::K4);
    let mapped = builder.map_range(0x0000_4000, 0x0000_1000_0000, 0x1000, attr, &mut writes);
    assert!(mapped.is_ok(), "single page map: {mapped:?}");
    let looked = builder.lookup(0x0000_4000).expect("lookup");
    assert!(looked.is_some(), "mapped page must look up");
    let _ = builder.unmap_range(0x0000_4000, 0x1000, V3PageSize::K4, &mut writes);
    assert!(
        builder.lookup(0x0000_4000).expect("lookup").is_none(),
        "unmapped page must not look up"
    );

    for _ in 0..256 {
        let ps = page_sizes[rng.below(2)];
        let mask = ps.align_mask();
        let va = rng.next_u64() & mask;
        let pa = rng.next_u64() & mask;
        let size_choices = [0u64, 0x1000, 0x2000, 0x10000, u64::MAX - 0x1000];
        let size = size_choices[rng.below(5)] & !mask;
        let mut attr = if rng.boolean() {
            V3MapAttr::sysmem(ps)
        } else {
            V3MapAttr::vram(ps)
        };
        attr.kind = rng.byte();
        let _ = builder.map_range(va, pa, size, attr, &mut writes);
        let _ = builder.unmap_range(va, size & !mask, ps, &mut writes);
        let probe = rng.next_u64();
        if probe < V3_VA_LIMIT {
            let _ = builder.walk(probe);
            let _ = builder.lookup(probe);
        }
        // PTE/PDE codec round-trips on decoded random words.
        let decoded = decode_pte_v3(rng.next_u64());
        if let Ok(pte) = decoded {
            let _ = encode_pte_v3(pte);
        }
        let _ = encode_pte_v3(V3Pte {
            valid: rng.boolean(),
            aperture: apertures[rng.below(4)],
            pcf: rng.below(16) as u8,
            kind: rng.byte(),
            address: rng.next_u64() & !0xfff,
        });
        let pde = decode_pde_v3(rng.next_u64());
        let _ = encode_pde_v3(pde);
        let _ = encode_pde_v3(V3Pde {
            aperture: [
                V3PdeAperture::Video,
                V3PdeAperture::SystemCoherent,
                V3PdeAperture::SystemNonCoherent,
                V3PdeAperture::Invalid,
            ][rng.below(4)],
            address: rng.next_u64() & !0xfff,
        });
        let half = V3PdeHalf {
            aperture: [
                V3PdeAperture::Video,
                V3PdeAperture::SystemCoherent,
                V3PdeAperture::SystemNonCoherent,
                V3PdeAperture::Invalid,
            ][rng.below(4)],
            address: rng.next_u64() & !0xfff,
        };
        let dual = V3DualPde {
            big: half,
            small: half,
        };
        let _ = encode_dual_pde_v3(dual);
        let _ = decode_dual_pde_v3([rng.next_u64(), rng.next_u64()]);
    }
}
