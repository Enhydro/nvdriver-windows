// ---------------------------------------------------------------------------
// P-Muse-18 follow-up (G5 hardening, deeper differential):
// evo_ctxdma encoders/hash/windows + scanout_iso_join precedence.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_evo_ctxdma_encoders_windows_and_hash() {
    use nv_win_core::gpu::display::evo_channel_model::ADDR_FBMEM;
    use nv_win_core::gpu::display::evo_ctxdma_model::{
        disp_chid_cursor, disp_chid_window, disp_chid_window_imm, ramht_context, ramht_hash,
        CtxDmaAllocParams, CtxDmaError, DisplayInstMem, InstMemError, DISP_INST_MEM_ALIGN,
        DISP_INST_MEM_BYTES, DISP_INST_MEM_CPU_CACHE_ATTR, WRITE_INST_MEM_PARAMS_SIZE,
    };

    let mut rng = XorShift::new(0xD0_0021);

    // disp_chid_* boundary oracles (exhaustive small + extremes).
    for v in 0..40u32 {
        assert_eq!(disp_chid_window(v), if v < 32 { Some(1 + v) } else { None });
        assert_eq!(
            disp_chid_window_imm(v),
            if v < 32 { Some(33 + v) } else { None }
        );
        assert_eq!(disp_chid_cursor(v), if v < 8 { Some(73 + v) } else { None });
    }
    for v in [u32::MAX, 1 << 31, 1000] {
        assert_eq!(disp_chid_window(v), None);
        assert_eq!(disp_chid_window_imm(v), None);
        assert_eq!(disp_chid_cursor(v), None);
    }

    // ramht_hash / ramht_context oracles (independent restatement).
    fn oracle_hash(chid: u32, handle: u32) -> usize {
        let mut hash = 0u32;
        let mut h = handle;
        while h != 0 {
            hash ^= h & 0x3ff;
            h >>= 10;
        }
        hash ^= chid << 6;
        (hash & 0x3ff) as usize
    }
    for _ in 0..512 {
        let (chid, handle) = (rng.u32v(), rng.u32v());
        assert_eq!(ramht_hash(chid, handle), oracle_hash(chid, handle));
        assert!(ramht_hash(chid, handle) < 1024);
        let (client, off) = (rng.u32v(), rng.u32v());
        assert_eq!(
            ramht_context(chid, client, off),
            (chid << 25) | (client & 0x3fff) | (off << 9)
        );
    }
    assert_eq!(ramht_hash(0, 0), 0);
    assert_eq!(ramht_context(0, 0, 0), 0);

    // DisplayInstMem::reserve precedence oracle + encode full-byte oracle.
    for _ in 0..256 {
        let phys = match rng.below(4) {
            0 => 0,
            1 => (rng.next_u64() & 0xFFFF_FFFF_F000) | [0, 1, 0x800, 0xFFF][rng.below(4)],
            2 => rng.next_u64() & 0xFFFF_FFFF_F000,
            _ => u64::MAX - 0xFFF,
        };
        let size = [0u64, DISP_INST_MEM_BYTES, DISP_INST_MEM_BYTES - 1, u64::MAX][rng.below(4)];
        let space = [ADDR_FBMEM, ADDR_FBMEM, 0, 0xFFFF_FFFF][rng.below(4)];
        let want_err = if phys == 0 || phys % DISP_INST_MEM_ALIGN != 0 {
            Some(InstMemError::UnalignedBase)
        } else if size != DISP_INST_MEM_BYTES {
            Some(InstMemError::BadSize)
        } else if space != ADDR_FBMEM {
            Some(InstMemError::NotVram)
        } else {
            None
        };
        let got = DisplayInstMem::reserve(phys, size, space);
        match (got, want_err) {
            (Ok(m), None) => {
                assert_eq!(m.phys_addr, phys);
                let p = m.params();
                assert_eq!(p.inst_mem_phys_addr, phys);
                assert_eq!(p.inst_mem_size, DISP_INST_MEM_BYTES);
                assert_eq!(p.inst_mem_addr_space, ADDR_FBMEM);
                assert_eq!(p.inst_mem_cpu_cache_attr, DISP_INST_MEM_CPU_CACHE_ATTR);
                // Encode oracle: 24 bytes, zero-filled gaps, intact on short buf.
                let mut out = vec![0xA5u8; 40];
                let n = m.encode(&mut out).expect("encode");
                assert_eq!(n, WRITE_INST_MEM_PARAMS_SIZE);
                assert_eq!(n, 24);
                let mut want = [0u8; 40];
                want[0..8].copy_from_slice(&phys.to_le_bytes());
                want[8..16].copy_from_slice(&DISP_INST_MEM_BYTES.to_le_bytes());
                want[16..20].copy_from_slice(&ADDR_FBMEM.to_le_bytes());
                want[20..24].copy_from_slice(&DISP_INST_MEM_CPU_CACHE_ATTR.to_le_bytes());
                want[24..].fill(0xA5);
                assert_eq!(out, want);
                let mut short = vec![0xA5u8; 23];
                assert_eq!(m.encode(&mut short), Err(InstMemError::BufferTooSmall));
                assert!(
                    short.iter().all(|b| *b == 0xA5),
                    "short encode must not touch buf"
                );
            }
            (Err(g), Some(w)) => assert_eq!(g, w, "phys={phys:#x} size={size:#x} space={space:#x}"),
            (g, w) => panic!("reserve mismatch phys={phys:#x}: got {g:?} want {w:?}"),
        }
    }

    // CtxDmaAllocParams::encode oracle (handle check precedes size check).
    for _ in 0..256 {
        let mut p =
            CtxDmaAllocParams::new([0u32, 1, 0xBEEF][rng.below(3)], rng.u32v(), rng.next_u64());
        if rng.below(3) == 0 {
            p.h_sub_device = rng.u32v();
            p.offset = rng.next_u64();
        }
        let cap = rng.below(40);
        let mut out = vec![0xA5u8; cap];
        let got = p.encode(&mut out);
        if p.h_memory == 0 {
            assert_eq!(got, Err(CtxDmaError::ZeroMemoryHandle));
            assert!(
                out.iter().all(|b| *b == 0xA5),
                "zero-handle must not touch buf"
            );
        } else if cap < 32 {
            assert_eq!(got, Err(CtxDmaError::BufferTooSmall));
            assert!(
                out.iter().all(|b| *b == 0xA5),
                "short encode must not touch buf"
            );
        } else {
            assert_eq!(got, Ok(32));
            let mut want = [0u8; 32];
            want[0..4].copy_from_slice(&p.h_sub_device.to_le_bytes());
            want[4..8].copy_from_slice(&p.flags.to_le_bytes());
            want[8..12].copy_from_slice(&p.h_memory.to_le_bytes());
            want[16..24].copy_from_slice(&p.offset.to_le_bytes());
            want[24..32].copy_from_slice(&p.limit.to_le_bytes());
            assert_eq!(&out[..32], &want);
            assert!(out[32..].iter().all(|b| *b == 0xA5));
        }
    }
}

#[test]
fn fuzz_scanout_iso_join_precedence() {
    use nv_win_core::gpu::display::evo_channel_model::{
        IsoCtxDma, DMA_ACCESS_RDWR, DMA_TARGET_VRAM,
    };
    use nv_win_core::gpu::display::present_model::ScanoutSession;
    use nv_win_core::gpu::display::scanout_backing::ScanoutBacking;
    use nv_win_core::gpu::display::scanout_iso_join::{bind_iso_scanout, IsoJoinError};
    use nv_win_core::gpu::vram_vaspace_model::{
        AllocationHandle, PhysicalSegmentKind, ScanoutAlloc, ScanoutArch, ScanoutGeometry,
        ScanoutLayout, SCANOUT_MAX_OFFSET, SCANOUT_PITCH_ALIGN,
    };

    fn mk_alloc(base: u64, size: u64, pitch: u32) -> Option<ScanoutAlloc> {
        let handle = AllocationHandle {
            id: 7,
            kind: PhysicalSegmentKind::VramVisible,
            base,
            size,
            pinned: true,
            evictable: false,
        };
        let geometry = ScanoutGeometry {
            width: 640,
            height: 480,
            bytes_per_pixel: 4,
            pitch_bytes: pitch,
            layout: ScanoutLayout::Pitch,
        };
        ScanoutAlloc::bind(ScanoutArch::Ampere, &handle, geometry).ok()
    }

    let mut rng = XorShift::new(0xD0_0022);
    for _ in 0..384 {
        let base = [0x1000_0000u64, 0x1000_0400, 0x2000_0000, 0x400][rng.below(4)];
        let size = [0x10_0000u64, 0x20_0000, 0x1000][rng.below(3)];
        let pitch = [2560u32, 2624, 100, 0][rng.below(4)];
        // pitch 0 / misaligned fixtures fail bind(); keep alloc pitch valid
        // and vary backing pitch instead.
        let alloc_pitch = if pitch == 0 { 2560 } else { pitch };
        let Some(mut alloc) = mk_alloc(base, size, alloc_pitch) else {
            continue;
        };
        let backing = ScanoutBacking {
            alloc_id: 7,
            gpu_va: [0u64, 0xB000_0000, 0xB000_1000][rng.below(3)],
            pa: [base, base + 0x1000, 0][rng.below(3)],
            size_bytes: [size, size + 0x1000, size / 2][rng.below(3)],
            pitch_bytes: [alloc_pitch, alloc_pitch + 64, 100][rng.below(3)],
            format: PresentFormat::B8G8R8A8,
        };
        let iso = IsoCtxDma {
            handle: [0u32, 7, u32::MAX][rng.below(3)],
            target: [DMA_TARGET_VRAM, 0, 2][rng.below(3)],
            access: [DMA_ACCESS_RDWR, 1, 0][rng.below(3)],
            start: [0u64, base, base.saturating_sub(0x400), base + 0x400][rng.below(4)],
            limit: [
                u64::MAX,
                base + size - 1,
                base + size.saturating_sub(1),
                base + size,
            ][rng.below(4)],
        };
        let mut sess = ScanoutSession::new(0, 1050, 500, 480);
        if rng.below(3) == 0 {
            let _ = sess.note_resident(0, false);
        }
        let alloc_resident = rng.below(3) != 0;
        alloc.set_resident(alloc_resident);
        let source_id = [0u32, 1][rng.below(2)];

        let got = bind_iso_scanout(&alloc, &iso, &backing, &sess, source_id);

        // Oracle in documented check order.
        let offset = base.checked_sub(iso.start);
        let want: Result<_, IsoJoinError> = if backing.gpu_va == 0 || alloc.base != backing.pa {
            Err(IsoJoinError::VaMismatch)
        } else if backing.size_bytes > alloc.size {
            Err(IsoJoinError::SizeMismatch)
        } else if alloc.geometry.pitch_bytes != backing.pitch_bytes
            || !(backing.pitch_bytes as u64).is_multiple_of(SCANOUT_PITCH_ALIGN)
        {
            Err(IsoJoinError::PitchMismatch)
        } else if iso.target != DMA_TARGET_VRAM {
            Err(IsoJoinError::BadTarget)
        } else if iso.access != DMA_ACCESS_RDWR {
            Err(IsoJoinError::BadAccess)
        } else if offset.is_none() {
            Err(IsoJoinError::OutOfRange)
        } else if !offset.unwrap().is_multiple_of(1024) {
            Err(IsoJoinError::Misaligned)
        } else if offset.unwrap() >= SCANOUT_MAX_OFFSET
            || alloc.base.checked_add(alloc.size).is_none()
            || alloc.base < iso.start
            || alloc.base + alloc.size - 1 > iso.limit
        {
            Err(IsoJoinError::OutOfRange)
        } else if !alloc_resident {
            Err(IsoJoinError::NotResident)
        } else if !sess.is_resident(source_id) {
            Err(IsoJoinError::SessionNotResident)
        } else if ((alloc.base - iso.start) >> 8) > u64::from(u32::MAX) {
            Err(IsoJoinError::OutOfRange)
        } else {
            Ok(())
        };

        match (got, want) {
            (Ok(b), Ok(())) => {
                assert_eq!(b.iso_handle, iso.handle);
                assert_eq!(b.gpu_va, backing.gpu_va);
                assert_eq!(b.offset_units, ((base - iso.start) >> 8) as u32);
                assert_eq!(b.pitch_units, backing.pitch_bytes >> 6);
            }
            (Err(g), Err(w)) => assert_eq!(g, w, "base={base:#x} iso={iso:?} backing={backing:?}"),
            (g, w) => panic!("iso join mismatch: got {g:?} want {w:?} (base={base:#x} iso={iso:?} backing={backing:?} alloc_res={alloc_resident} src={source_id})"),
        }
    }
}

#[test]
fn fuzz_sim_dp_sink_aux_transport() {
    use nv_win_abi::rm_display_ctrl::{
        DpAuxchCtrl, NV0073_CTRL_DP_AUXCH_CMD_REQ_READ, NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX,
    };
    use nv_win_abi::Wire;
    use nv_win_core::gpu::display::sim_dp_sink::{SimDpSink, SinkProfile};

    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let profile = match rng.below(7) {
            0 => SinkProfile::CleanHbr3x4,
            1 => SinkProfile::MarginalCable,
            2 => SinkProfile::CrStuck,
            3 => SinkProfile::EqStuck,
            4 => SinkProfile::FlakyAux {
                defer_every: rng.below(8) as u32,
                nack_every: rng.below(8) as u32,
                timeout_every: rng.below(8) as u32,
            },
            5 => SinkProfile::LinkLossAfterReads(rng.below(16) as u32),
            _ => SinkProfile::FlakyAux {
                defer_every: 0,
                nack_every: 0,
                timeout_every: 0,
            },
        };
        let mut sink = SimDpSink::new(profile);
        let mut log = Vec::new();
        let mut last_reads = 0u32;
        let mut step = 0;
        while step < 256 {
            if rng.boolean() && rng.below(4) > 0 {
                // Well-formed AUX transaction at a sampled address.
                let addrs = [
                    0x000u32, 0x001, 0x002, 0x00e, 0x100, 0x101, 0x102, 0x103, 0x106, 0x107, 0x200,
                    0x202, 0x204, 0x206, 0x207, 0x600, 0x300, 0x1f_ffff,
                ];
                let addr = addrs[rng.below(addrs.len())];
                let len = 1 + rng.below(16);
                let mut data = [0u8; 16];
                let mut k = 0;
                while k < 16 {
                    data[k] = rng.byte();
                    k += 1;
                }
                let mut cmd = NV0073_CTRL_DP_AUXCH_CMD_TYPE_AUX;
                if rng.boolean() {
                    cmd |= NV0073_CTRL_DP_AUXCH_CMD_REQ_READ;
                }
                let req = DpAuxchCtrl {
                    subdevice: 0,
                    display_id: 0x800,
                    addr_only: false,
                    cmd,
                    addr,
                    data,
                    size: (len - 1) as u32,
                    reply: 0,
                    retry_ms: 0,
                };
                let mut rq = [0u8; 48];
                if req.encode(&mut rq).is_err() {
                    log.push(0xF0);
                } else {
                    let mut rp = [0u8; 48];
                    match sink.aux_transact(&rq, &mut rp) {
                        Ok(n) => {
                            assert_eq!(n, DpAuxchCtrl::SIZE);
                            match DpAuxchCtrl::decode(&rp) {
                                Ok(rep) => log.push((rep.reply & 0x0f) as u8),
                                Err(_) => log.push(0xF1),
                            }
                        }
                        Err(_) => log.push(0xF2),
                    }
                }
            } else {
                // Raw garbage bytes: never panics, always a clean error.
                let len = rng.below(49);
                let mut req = [0u8; 48];
                let mut k = 0;
                while k < len {
                    req[k] = rng.byte();
                    k += 1;
                }
                let mut resp = [0u8; 48];
                match sink.aux_transact(&req, &mut resp) {
                    Ok(n) => {
                        assert_eq!(n, DpAuxchCtrl::SIZE);
                        log.push(0xE0);
                    }
                    Err(_) => log.push(0xE1),
                }
            }
            // Read counter never goes backwards.
            let reads = sink.aux_read_count();
            assert!(reads >= last_reads);
            last_reads = reads;
            step += 1;
        }
        log
    };
    let first = run_once(0x51A8_180D);
    let second = run_once(0x51A8_180D);
    assert_eq!(first, second, "sink transport replay must be deterministic");
}
