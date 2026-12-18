// ---------------------------------------------------------------------------
// P-Muse-10: pre_gsp_exec_model, video_engine_model.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_pre_gsp_exec_random_configs() {
    use nv_win_core::gpu::chip_arch::{ArchFamily, MmuFormat};
    use nv_win_core::gpu::pre_gsp_exec_model::{
        encode_inst_pdb_writes, encode_ramfc_init_writes, encode_runlist_entry, InstMemPdbConfig,
        PreGspBringupConfig, PreGspBringupPlan, PreGspError, PreGspProfile, RamfcConfig,
        MAX_PRE_GSP_STEPS, MAX_PRE_GSP_WRITE_LIST,
    };
    use nv_win_core::mmu::Aperture;

    let families = [
        ArchFamily::Maxwell1,
        ArchFamily::Maxwell2,
        ArchFamily::Pascal,
        ArchFamily::Volta,
        ArchFamily::Turing,
        ArchFamily::Ampere,
        ArchFamily::Hopper,
        ArchFamily::Ada,
        ArchFamily::Blackwell1,
        ArchFamily::Blackwell2,
        ArchFamily::Rubin,
    ];
    // GSP-only archs fail closed at profile selection, before any encoding.
    for family in families {
        let profile = PreGspProfile::from_arch_family(family);
        match family {
            ArchFamily::Maxwell1
            | ArchFamily::Maxwell2
            | ArchFamily::Pascal
            | ArchFamily::Volta
            | ArchFamily::Turing => assert!(profile.is_ok(), "{family:?} must map to a profile"),
            _ => assert_eq!(profile, Err(PreGspError::UnsupportedArchitecture)),
        }
    }

    let apertures = [
        Aperture::Video,
        Aperture::SystemCoherent,
        Aperture::SystemNonCoherent,
        Aperture::Peer(0),
        Aperture::Peer(7),
    ];
    let mut rng = XorShift::new(0xD0_0080);
    let pas = [
        0u64,
        0x1000,
        0x1001,
        0x8000_0000,
        1u64 << 40,
        u64::MAX - 0xFFF,
    ];

    for _ in 0..256 {
        // INST_MEM PDB encoder over random configs and output sizes.
        let pdb_cfg = InstMemPdbConfig {
            mmu_format: [MmuFormat::Ver1, MmuFormat::Ver2, MmuFormat::Ver3][rng.below(3)],
            subcontext_capable: rng.boolean(),
            pdb_pa: pas[rng.below(pas.len())],
            pdb_aperture: apertures[rng.below(apertures.len())],
            va_limit: [0, 0x1000, 1u64 << 40, 1u64 << 49, u64::MAX][rng.below(5)],
            big_page_64k: rng.boolean(),
            fault_replay_tex: rng.boolean(),
            fault_replay_gcc: rng.boolean(),
            enable_ats: rng.boolean(),
            pasid: [0, 0xF_FFFF, 0x10_0000, u32::MAX][rng.below(4)],
        };
        for out_len in [0usize, 1, 4, 6, MAX_PRE_GSP_WRITE_LIST] {
            let mut out =
                vec![nv_win_core::gpu::pre_gsp_exec_model::PreGspRegWrite::empty(); out_len];
            if let Ok(n) = encode_inst_pdb_writes(&pdb_cfg, &mut out) {
                assert!(n <= out_len);
                assert!(n <= 7);
                for write in &out[..n] {
                    assert!(write.offset >= 0x200);
                }
            }
        }
        if pdb_cfg.mmu_format == MmuFormat::Ver3 {
            let mut out = vec![
                nv_win_core::gpu::pre_gsp_exec_model::PreGspRegWrite::empty();
                MAX_PRE_GSP_WRITE_LIST
            ];
            assert_eq!(
                encode_inst_pdb_writes(&pdb_cfg, &mut out),
                Err(PreGspError::UnsupportedArchitecture)
            );
        }

        // RAMFC encoder over random profiles/channels/sizes.
        let profile = [
            PreGspProfile::Maxwell,
            PreGspProfile::Pascal,
            PreGspProfile::Volta,
            PreGspProfile::Turing,
        ][rng.below(4)];
        let ramfc = RamfcConfig {
            profile,
            chid: [0, 1, 4095, 4096, u16::MAX][rng.below(5)],
            userd_pa: pas[rng.below(pas.len())],
            userd_aperture: apertures[rng.below(apertures.len())],
            gpfifo_gpu_va: pas[rng.below(pas.len())] & !7,
            gpfifo_bytes: [0, 8, 16, 24, 4096, 1u64 << 20, u64::MAX][rng.below(7)],
            devm: [0, 0xFFF, 0x1000, u32::MAX][rng.below(4)],
            privileged: rng.boolean(),
        };
        for out_len in [0usize, 3, 8, MAX_PRE_GSP_WRITE_LIST] {
            let mut out =
                vec![nv_win_core::gpu::pre_gsp_exec_model::PreGspRegWrite::empty(); out_len];
            if let Ok(n) = encode_ramfc_init_writes(&ramfc, &mut out) {
                assert!(n <= out_len);
            }
        }

        // Runlist entry encoder: word access stays inside dword_len.
        let entry = encode_runlist_entry(
            profile,
            [0, 1, 4095, 4096, u16::MAX][rng.below(5)],
            [0, 1, 2, 255][rng.below(4)],
            pas[rng.below(pas.len())] & !0xFFF,
            pas[rng.below(pas.len())] & !0x1FF,
        );
        if let Ok(entry) = entry {
            let len = entry.dword_len();
            assert!(matches!(len, 2 | 4));
            for idx in 0..len {
                assert!(entry.word(idx).is_some());
            }
            assert!(entry.word(len).is_none());
            assert!(entry.word(usize::MAX).is_none());
        }
    }

    // Full bringup plans: random families/configs; supported archs either
    // build a bounded deterministic plan or fail closed with an error.
    let run_once = |seed: u64| -> Vec<u8> {
        let mut rng = XorShift::new(seed);
        let mut log = Vec::new();
        for _ in 0..128 {
            let cfg = PreGspBringupConfig {
                family: families[rng.below(families.len())],
                boot0: rng.u32v(),
                boot42: [0, rng.u32v()][rng.below(2)],
                chid: [0, 1, 4095, 4096][rng.below(4)],
                runlist_id: [0, 1, 2, 255][rng.below(4)],
                runqueue: rng.byte(),
                inst_pa: pas[rng.below(pas.len())] & !0xFFF,
                inst_aperture: apertures[rng.below(apertures.len())],
                pdb_pa: pas[rng.below(pas.len())] & !0xFFF,
                pdb_aperture: apertures[rng.below(apertures.len())],
                va_limit: [0x1000, 1u64 << 40, 1u64 << 49][rng.below(3)],
                big_page_64k: rng.boolean(),
                userd_pa: pas[rng.below(pas.len())] & !0x1FF,
                userd_aperture: apertures[rng.below(apertures.len())],
                gpfifo_gpu_va: pas[rng.below(pas.len())] & !7,
                gpfifo_bytes: [0, 16, 4096][rng.below(3)],
                runlist_pa: pas[rng.below(pas.len())] & !0xFFF,
                runlist_aperture: apertures[rng.below(apertures.len())],
                privileged: rng.boolean(),
                enable_turing_tensor_unlock: rng.boolean(),
            };
            let mut plan = PreGspBringupPlan::empty();
            match plan.build(&cfg) {
                Ok(()) => {
                    assert!(plan.len <= MAX_PRE_GSP_STEPS);
                    assert_eq!(plan.as_slice().len(), plan.len.min(MAX_PRE_GSP_STEPS));
                    assert!(plan.unlocks.verify_no_locks().is_ok());
                    for step in plan.as_slice() {
                        log.extend_from_slice(&format!("{step:?}").into_bytes());
                    }
                }
                Err(_) => log.push(0xEE),
            }
        }
        log
    };
    let first = run_once(0xD0_0081);
    let second = run_once(0xD0_0081);
    assert_eq!(first, second, "pre-gsp plan replay must be deterministic");
}

#[test]
fn fuzz_video_engine_sessions_random_sequences() {
    use nv_win_core::gpu::chip_arch::ArchFamily;
    use nv_win_core::gpu::video_engine_model::{
        caps_for, class_id, max_sessions, nvdec_engine_type, nvenc_engine_type, ofa_engine_type,
        VideoCodec, VideoEngineKind, VideoSessionError, VideoSessionTable,
        NVENC_SESSIONS_UNLIMITED,
    };

    let families = [
        ArchFamily::Maxwell1,
        ArchFamily::Maxwell2,
        ArchFamily::Pascal,
        ArchFamily::Volta,
        ArchFamily::Turing,
        ArchFamily::Ampere,
        ArchFamily::Hopper,
        ArchFamily::Ada,
        ArchFamily::Blackwell1,
        ArchFamily::Blackwell2,
        ArchFamily::Rubin,
    ];
    let kinds = [
        VideoEngineKind::Encode,
        VideoEngineKind::Decode,
        VideoEngineKind::Ofa,
    ];
    let codecs = [
        VideoCodec::H264,
        VideoCodec::Hevc,
        VideoCodec::Av1,
        VideoCodec::Vp9,
    ];

    // Capability lookups are total functions of (arch, kind, instance).
    for family in families {
        let caps = caps_for(family);
        for kind in kinds {
            let count = caps.instance_count(kind);
            let ceiling = max_sessions(family, kind);
            if count == 0 {
                assert_eq!(ceiling, 0, "{family:?} {kind:?}");
            } else if kind == VideoEngineKind::Encode {
                assert_eq!(
                    ceiling, NVENC_SESSIONS_UNLIMITED,
                    "{family:?} encode parity"
                );
            } else {
                assert!(ceiling > 0);
            }
            for instance in [0u32, 1, 2, 7, u32::MAX] {
                let type2080 = kind.engine_type_2080(instance);
                // 2080 engine-type lookups are generation maxima
                // (NVDEC < 8, NVENC <= 3, OFA <= 1), independent of
                // the per-arch instance count in caps.
                let generation_max = match kind {
                    VideoEngineKind::Decode => 8,
                    VideoEngineKind::Encode => 4,
                    VideoEngineKind::Ofa => 2,
                };
                assert_eq!(type2080.is_some(), instance < generation_max);
                let class = class_id(family, kind, instance);
                if instance >= u32::from(count) {
                    assert!(class.is_none());
                }
            }
            for codec in codecs {
                let supported = caps.supports_codec(kind, codec);
                if kind == VideoEngineKind::Ofa {
                    assert_eq!(supported, count > 0);
                }
            }
        }
        assert_eq!(nvdec_engine_type(0), Some(0x13));
        assert!(nvenc_engine_type(0).is_some());
        assert_eq!(ofa_engine_type(0), Some(0x33));
        assert_eq!(ofa_engine_type(2), None);
    }

    // Session lifecycle: allocate/submit/complete/destroy/reset fuzz.
    let mut rng = XorShift::new(0xD0_0090);
    let caps = caps_for(ArchFamily::Ampere);
    // At least 16 concurrent NVENC sessions (table capacity is 64).
    let mut table = VideoSessionTable::new();
    let mut nvenc_ids = Vec::new();
    for _ in 0..16 {
        let id = table
            .allocate(caps, VideoEngineKind::Encode, 0, Some(VideoCodec::Hevc))
            .expect("16 concurrent NVENC sessions must allocate");
        nvenc_ids.push(id);
    }
    assert_eq!(table.active_count(Some(VideoEngineKind::Encode)), 16);
    assert_eq!(table.active_count(None), 16);

    let mut sessions: Vec<u32> = Vec::new();
    let mut expected_seq: std::collections::HashMap<u32, u64> = std::collections::HashMap::new();
    for _ in 0..512 {
        let family = families[rng.below(families.len())];
        let caps = caps_for(family);
        let kind = kinds[rng.below(kinds.len())];
        match rng.below(6) {
            0 => {
                let instance = rng.byte();
                let codec = match kind {
                    VideoEngineKind::Ofa => {
                        if rng.below(3) == 0 {
                            Some(codecs[rng.below(codecs.len())])
                        } else {
                            None
                        }
                    }
                    _ => {
                        if rng.below(3) == 0 {
                            None
                        } else {
                            Some(codecs[rng.below(codecs.len())])
                        }
                    }
                };
                if let Ok(id) = table.allocate(caps, kind, instance, codec) {
                    sessions.push(id);
                    expected_seq.insert(id, 1);
                }
            }
            1 => {
                let picked = (!sessions.is_empty()).then(|| sessions[rng.below(sessions.len())]);
                if let Some(id) = picked {
                    let dwords = [0u32, 1, 4096, u32::MAX][rng.below(4)];
                    if let Ok(receipt) = table.submit(id, dwords) {
                        assert_eq!(receipt.session_id, id);
                        assert_eq!(receipt.seq, *expected_seq.get(&id).unwrap_or(&1));
                        assert!(dwords > 0);
                    }
                }
            }
            2 => {
                let picked = (!sessions.is_empty()).then(|| sessions[rng.below(sessions.len())]);
                if let Some(id) = picked {
                    let seq = if rng.below(2) == 0 {
                        *expected_seq.get(&id).unwrap_or(&1)
                    } else {
                        rng.next_u64()
                    };
                    if table.complete(id, seq).is_ok() {
                        if let Some(next) = expected_seq.get_mut(&id) {
                            *next += 1;
                        }
                    }
                }
            }
            3 => {
                let picked = (!sessions.is_empty()).then(|| sessions[rng.below(sessions.len())]);
                if let Some(id) = picked {
                    // Busy sessions refuse destroy; idle ones free the slot.
                    match table.destroy(id) {
                        Ok(()) => {
                            sessions.retain(|&s| s != id);
                        }
                        Err(VideoSessionError::Busy) => {
                            assert!(table.outstanding(id).is_some_and(|n| n > 0));
                        }
                        Err(_) => {}
                    }
                }
            }
            4 => {
                let freed = table.reset();
                assert!(freed <= 64);
                sessions.clear();
                expected_seq.clear();
                assert_eq!(table.active_count(None), 0);
            }
            _ => {
                let id = rng.u32v();
                let _ = table.submit(id, 1);
                let _ = table.complete(id, 1);
                let _ = table.destroy(id);
                assert_eq!(table.outstanding(id), None);
            }
        }
        assert!(table.active_count(None) <= 64);
    }

    // OFA codec rejection is structural, encode needs a codec.
    let mut table = VideoSessionTable::new();
    let ampere = caps_for(ArchFamily::Ampere);
    assert_eq!(
        table.allocate(ampere, VideoEngineKind::Ofa, 0, Some(VideoCodec::Hevc)),
        Err(VideoSessionError::UnsupportedCodec)
    );
    assert!(table
        .allocate(ampere, VideoEngineKind::Ofa, 0, None)
        .is_ok());
    assert_eq!(
        table.allocate(ampere, VideoEngineKind::Encode, 0, None),
        Err(VideoSessionError::UnsupportedCodec)
    );
    // Busy destroy refusal, then drain + destroy, then stale ID fails closed.
    let id = table
        .allocate(ampere, VideoEngineKind::Encode, 1, Some(VideoCodec::Av1))
        .expect("allocate");
    let receipt = table.submit(id, 16).expect("submit");
    assert_eq!(table.destroy(id), Err(VideoSessionError::Busy));
    assert!(table.complete(id, receipt.seq).is_ok());
    assert!(table.destroy(id).is_ok());
    assert_eq!(table.destroy(id), Err(VideoSessionError::UnknownSession));
    assert_eq!(table.submit(id, 1), Err(VideoSessionError::UnknownSession));
}
