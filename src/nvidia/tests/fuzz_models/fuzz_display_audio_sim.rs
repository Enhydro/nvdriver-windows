// ---------------------------------------------------------------------------
// P-Muse-9: mpo_model, hdmi_audio_model, sim_gpu_model.
// ---------------------------------------------------------------------------

#[test]
fn fuzz_mpo_random_planes_and_flip_plans() {
    use nv_win_core::gpu::display::mpo_model::{
        build_mpo_flip_plan, check_mpo3_support, validate_target_adjusted_colorimetry, ColorSpace,
        Colorimetry, DirtyRects, DisplayState, DisplayTiming, Eotf, FlipSync, HdrMetadata, MpoCaps,
        MpoError, MpoFlipRequest, PixelFormat, Plane, PlaneKind, Rect, Rotation,
        TargetAdjustedColorimetry, Transition, VrrRange, MAX_DIRTY_RECTS, MAX_MPO_PLANES,
    };

    let base_caps = MpoCaps {
        max_planes: 4,
        max_upscale_num: 4,
        max_upscale_den: 1,
        max_downscale_num: 4,
        max_downscale_den: 1,
        max_pixel_clock_khz: 1_000_000,
        max_scanout_bits_per_second: 100_000_000_000,
        max_dirty_rects: 4,
        vrr: Some(VrrRange {
            min_refresh_millihz: 40_000,
            max_refresh_millihz: 144_000,
        }),
        allow_ordered_overlap: true,
        supported_formats: 0x3f,
        supported_rotations: 0x0f,
        hdr_supported: true,
        max_sdr_white_level_nits: 10_000,
    };
    let base_timing = DisplayTiming {
        width: 1920,
        height: 1080,
        refresh_millihz: 60_000,
        pixel_clock_khz: 148_500,
    };
    let formats = [
        PixelFormat::Xrgb8888,
        PixelFormat::Argb8888,
        PixelFormat::Rgba1010102,
        PixelFormat::Rgba16Float,
        PixelFormat::Nv12,
        PixelFormat::P010,
    ];
    let rotations = [
        Rotation::Identity,
        Rotation::Rotate90,
        Rotation::Rotate180,
        Rotation::Rotate270,
    ];

    let mut rng = XorShift::new(0xD0_0050);
    let random_rect = |rng: &mut XorShift| Rect {
        x: rng.below(4200) as i32 - 500,
        y: rng.below(2400) as i32 - 500,
        width: [0, 1, 16, 1920, u32::MAX][rng.below(5)],
        height: [0, 1, 16, 1080, u32::MAX][rng.below(5)],
    };
    let random_plane = |rng: &mut XorShift, kind: PlaneKind| Plane {
        kind,
        surface_id: rng.next_u64(),
        source: random_rect(rng),
        destination: random_rect(rng),
        format: formats[rng.below(formats.len())],
        rotation: rotations[rng.below(rotations.len())],
        z_order: rng.byte(),
        colorimetry: Colorimetry {
            color_space: if rng.boolean() {
                ColorSpace::Bt709
            } else {
                ColorSpace::Bt2020
            },
            eotf: [Eotf::Sdr, Eotf::Pq, Eotf::Hlg][rng.below(3)],
            sdr_white_level_nits: [0, 80, 203, u16::MAX][rng.below(4)],
            hdr_metadata: if rng.boolean() {
                Some(HdrMetadata {
                    max_mastering_luminance_nits: rng.u32v(),
                    min_mastering_luminance_millinits: rng.u32v(),
                    max_content_light_level_nits: rng.next_u64() as u16,
                    max_frame_average_light_level_nits: rng.next_u64() as u16,
                })
            } else {
                None
            },
        },
        enabled: rng.boolean(),
    };

    for _ in 0..512 {
        let mut caps = base_caps;
        match rng.below(6) {
            0 => caps.max_planes = rng.byte(),
            1 => caps.max_upscale_den = rng.byte(),
            2 => caps.supported_formats = rng.next_u64() as u16,
            3 => caps.max_scanout_bits_per_second = [0, 1, u64::MAX][rng.below(3)],
            4 => caps.allow_ordered_overlap = rng.boolean(),
            _ => {}
        }
        let mut timing = base_timing;
        if rng.below(4) == 0 {
            timing.width = [0, 1920, u32::MAX][rng.below(3)];
            timing.pixel_clock_khz = [0, 148_500, u32::MAX][rng.below(3)];
        }
        let plane_count = rng.below(MAX_MPO_PLANES + 3);
        let mut planes: Vec<Plane> = Vec::new();
        for _ in 0..plane_count {
            let kind = match rng.below(3) {
                0 => PlaneKind::Primary,
                1 => PlaneKind::Overlay,
                _ => PlaneKind::Cursor,
            };
            planes.push(random_plane(&mut rng, kind));
        }
        if let Ok(support) = check_mpo3_support(&planes, timing, caps) {
            assert!(support.plane_count <= MAX_MPO_PLANES);
            assert!(support.plane_count <= usize::from(caps.max_planes.max(1)));
            // Every validated plane is clipped inside the timing bounds.
            for validated in support.planes.iter().flatten() {
                let clipped = validated.clipped_destination;
                let right = clipped.x.saturating_add(clipped.width as i32);
                let bottom = clipped.y.saturating_add(clipped.height as i32);
                assert!(clipped.x >= 0 && clipped.y >= 0);
                assert!(right <= timing.width as i32 || clipped.width == 0);
                assert!(bottom <= timing.height as i32 || clipped.height == 0);
                assert!(validated.required_bits_per_second <= support.aggregate_bits_per_second);
            }
        }

        // VRR clamp + target-adjusted colorimetry scalar fuzz.
        if let Some(range) = caps.vrr {
            for frame_time in [0u32, 1, 16_667, u32::MAX] {
                let _ = range.clamp_frame_time_us(frame_time);
            }
        }
        let request = TargetAdjustedColorimetry {
            colorimetry: planes.first().map_or(
                Colorimetry {
                    color_space: ColorSpace::Bt709,
                    eotf: Eotf::Sdr,
                    sdr_white_level_nits: 203,
                    hdr_metadata: None,
                },
                |p| p.colorimetry,
            ),
            bits_per_component: [0, 8, 10, 12, 16, 255][rng.below(6)],
        };
        let _ =
            validate_target_adjusted_colorimetry(request, formats[rng.below(formats.len())], caps);

        // Flip plans: dirty rects, sync/transition rules, replay determinism.
        let dirty: Vec<Rect> = (0..rng.below(MAX_DIRTY_RECTS + 3))
            .map(|_| random_rect(&mut rng))
            .collect();
        let state = DisplayState {
            timing,
            colorimetry: request.colorimetry,
            vrr_enabled: rng.boolean(),
        };
        let next = if rng.below(2) == 0 {
            state
        } else {
            DisplayState {
                timing: DisplayTiming {
                    refresh_millihz: timing.refresh_millihz + 1,
                    ..timing
                },
                ..state
            }
        };
        let flip_req = MpoFlipRequest {
            planes: &planes,
            timing,
            caps,
            dirty_rects: &dirty,
            sync: if rng.boolean() {
                FlipSync::VSync
            } else {
                FlipSync::Immediate
            },
            current: state,
            next,
            requested_frame_time_us: [None, Some(0), Some(16_667), Some(u32::MAX)][rng.below(4)],
        };
        if let Ok(plan) = build_mpo_flip_plan(flip_req) {
            assert!(plan.dirty_rects.len <= MAX_DIRTY_RECTS);
            assert!(plan.transition == Transition::Seamless || plan.sync == FlipSync::VSync);
            let reflip = build_mpo_flip_plan(MpoFlipRequest {
                planes: &planes,
                timing,
                caps,
                dirty_rects: &dirty,
                sync: if plan.sync == FlipSync::VSync {
                    FlipSync::VSync
                } else {
                    FlipSync::Immediate
                },
                current: state,
                next,
                requested_frame_time_us: plan.frame_time_us,
            });
            assert_eq!(reflip, Ok(plan));
        }
        let mut rects = DirtyRects::empty();
        for _ in 0..(MAX_DIRTY_RECTS + 4) {
            let before = rects.len;
            match rects.push(random_rect(&mut rng), rng.byte()) {
                Ok(()) => assert_eq!(rects.len, before + 1),
                Err(MpoError::TooManyDirtyRects) => assert_eq!(rects.len, before),
                Err(other) => panic!("unexpected dirty-rect error {other:?}"),
            }
            assert!(rects.len <= MAX_DIRTY_RECTS);
        }
    }
}

#[test]
fn fuzz_hdmi_audio_infoframes_eld_and_eddc() {
    use nv_win_core::gpu::display::hdmi_audio_model::{
        decode_eld_summary, encode_audio, encode_avi, encode_drm, encode_eld, encode_vsif,
        pack_infoframe, parse_sads, verify_infoframe, AudioCoding, AudioParams, AuxOp, AuxResult,
        AviColorspace, AviParams, DrmParams, EddcReader, EldBuffer, EldConnector, EldInputs,
        ShortAudioDesc, VsifParams, AUX_BURST_LEN, ELD_MAX_SADS,
    };

    let mut rng = XorShift::new(0xD0_0060);
    let checksum_ok = |packet: &nv_win_core::gpu::display::hdmi_audio_model::InfoPacket| {
        verify_infoframe(packet)
            && packet
                .bytes
                .iter()
                .take(packet.len)
                .fold(0u32, |acc, &b| acc.wrapping_add(u32::from(b)))
                % 256
                == 0
    };

    for _ in 0..256 {
        let payload_len = rng.below(40);
        let payload = rng.buffer(payload_len);
        if let Ok(packet) = pack_infoframe(rng.byte(), rng.byte(), &payload) {
            assert_eq!(packet.len, 4 + payload_len);
            assert!(checksum_ok(&packet), "pack_infoframe checksum must verify");
            assert!(packet.len <= 32);
        }
        let avi = AviParams {
            vic: [0, 1, 16, 255][rng.below(4)],
            ycbcr420: rng.boolean(),
            colorspace: [
                AviColorspace::Rgb,
                AviColorspace::YcbCr422,
                AviColorspace::YcbCr444,
            ][rng.below(3)],
            aspect_16_9: rng.boolean(),
            full_range: rng.boolean(),
            colorimetry_709: rng.boolean(),
            pixel_repeat: [0, 1, 15, 16, 255][rng.below(5)],
        };
        if let Ok(packet) = encode_avi(&avi) {
            assert!(checksum_ok(&packet));
            assert_eq!(packet.len, 17);
        }
        let audio = AudioParams {
            channels: [0, 1, 2, 8, 9, 255][rng.below(6)],
            coding: [
                AudioCoding::Pcm,
                AudioCoding::Ac3,
                AudioCoding::Mpeg1,
                AudioCoding::Mp3,
                AudioCoding::Mpeg2,
                AudioCoding::Aac,
                AudioCoding::Dts,
            ][rng.below(7)],
            sample_freq_code: [0, 3, 7, 8, 255][rng.below(5)],
            sample_size_code: [0, 1, 2, 3, 4, 255][rng.below(6)],
            channel_allocation: rng.byte(),
        };
        if let Ok(packet) = encode_audio(&audio) {
            assert!(checksum_ok(&packet));
            assert_eq!(packet.len, 14);
        }
        let vsif = VsifParams {
            hdmi_vic: [0, 1, 4, 255][rng.below(4)],
        };
        if let Ok(packet) = encode_vsif(&vsif) {
            assert!(checksum_ok(&packet));
        }
        let drm = DrmParams {
            eotf: rng.byte(),
            metadata_type: rng.byte(),
            primaries: [
                rng.next_u64() as u16,
                50_000,
                50_001,
                u16::MAX,
                rng.next_u64() as u16,
                rng.next_u64() as u16,
            ],
            white_point: [rng.next_u64() as u16, 50_001],
            max_luminance: rng.next_u64() as u16,
            min_luminance: rng.next_u64() as u16,
        };
        if let Ok(packet) = encode_drm(&drm) {
            assert!(checksum_ok(&packet));
            assert_eq!(packet.len, 30);
        }
        // SAD parsing over random payloads: count bounded by output capacity.
        let mut sads = [ShortAudioDesc {
            format_code: 0,
            max_channels: 1,
            freq_bitmap: 0,
            detail: 0,
        }; ELD_MAX_SADS];
        let payload_len = rng.below(64);
        let payload = rng.buffer(payload_len);
        let count = parse_sads(&payload, &mut sads);
        assert!(count <= ELD_MAX_SADS);
    }

    // ELD encode from fuzzed inputs, then decode summary round-trip.
    for _ in 0..256 {
        let sad_count = rng.below(ELD_MAX_SADS + 3);
        let sads: Vec<ShortAudioDesc> = (0..rng.below(ELD_MAX_SADS + 3))
            .map(|_| ShortAudioDesc {
                format_code: rng.byte(),
                // Documented SAD contract is 1..=8 channels (parse_sads
                // guarantees >= 1); the 0-channel panic is covered by the
                // ignored reproducer below.
                max_channels: 1 + rng.below(8) as u8,
                freq_bitmap: rng.byte(),
                detail: rng.byte(),
            })
            .collect();
        let inputs = EldInputs {
            cea_edid_ver: rng.byte(),
            connector: if rng.boolean() {
                EldConnector::Hdmi
            } else {
                EldConnector::DisplayPort
            },
            support_hdcp: rng.boolean(),
            support_ai: rng.boolean(),
            speaker_bitmap24: rng.next_u64() as u32,
            sad_count,
        };
        let name_len = rng.below(40);
        let name = rng.buffer(name_len);
        let mut out = EldBuffer {
            bytes: [0xEE; 96],
            len: 0xDEAD,
        };
        if let Ok(len) = encode_eld(&inputs, &sads, &name, &mut out) {
            assert_eq!(len, out.len);
            assert!((4..=96).contains(&len));
            assert_eq!(out.bytes[1] as usize, len);
            // Content-protection E1 clamp: HDCP bit is never set on the wire,
            // even for raw inputs carrying support_hdcp = true.
            assert_eq!(out.bytes[3] & 0x08, 0, "ELD support_hdcp bit always 0");
            let summary = decode_eld_summary(&out.bytes[..len]).expect("own ELD decodes");
            assert_eq!(usize::from(summary.sad_count), sad_count);
            assert_eq!(
                summary.speaker_bitmap24,
                inputs.speaker_bitmap24 & 0x00FF_FFFF
            );
        }
    }

    // E-DDC sequencer under random AUX outcomes: always terminates the
    // submit loop (bounded steps), never panics, retries bounded.
    for _ in 0..128 {
        let blocks_wanted = rng.byte();
        let mut reader = EddcReader::new(blocks_wanted);
        let mut steps = 0usize;
        while let Some(op) = reader.next_op() {
            steps += 1;
            assert!(
                steps <= 4096,
                "sequencer must terminate within bounded steps"
            );
            let result = match rng.below(8) {
                0..=3 => AuxResult::Ack,
                4..=5 => AuxResult::Defer,
                6 => AuxResult::Nack,
                _ => AuxResult::Timeout,
            };
            match op {
                AuxOp::WriteSegment { segment } => {
                    assert_eq!(segment, reader.blocks_done / 2);
                }
                AuxOp::ReadChunk { addr, offset, len } => {
                    assert_eq!(addr, 0x50);
                    assert_eq!(len, AUX_BURST_LEN as u8);
                    assert!(offset.is_multiple_of(16));
                }
            }
            if reader.submit(op, result).is_err() {
                assert!(reader.failed);
                assert!(reader.next_op().is_none());
                break;
            }
            assert!(reader.blocks_done <= blocks_wanted.max(1));
            assert!(reader.chunk < 8);
        }
        assert!(reader.done() || reader.failed);
    }
}

/// Regression test for P-Muse-9 `encode_eld` panic: `sad.max_channels == 0`
/// previously underflowed `(sad.max_channels - 1)`. Now returns `Err(BadPayload)`.
#[test]
fn encode_eld_zero_channels_returns_err() {
    use nv_win_core::gpu::display::hdmi_audio_model::{
        encode_eld, EldBuffer, EldConnector, EldInputs, ShortAudioDesc,
    };
    let inputs = EldInputs {
        cea_edid_ver: 3,
        connector: EldConnector::Hdmi,
        support_hdcp: false,
        support_ai: false,
        speaker_bitmap24: 0,
        sad_count: 1,
    };
    let sads = [ShortAudioDesc {
        format_code: 1,
        max_channels: 0,
        freq_bitmap: 0,
        detail: 0,
    }];
    let mut out = EldBuffer {
        bytes: [0u8; 96],
        len: 0,
    };
    assert!(encode_eld(&inputs, &sads, b"", &mut out).is_err());
}

#[test]
fn fuzz_sim_gpu_hostile_sequences() {
    use nv_win_core::gpu::gmmu_ga10x::{EntryWrite, MapAttr, PageSize, PdeAperture};
    use nv_win_core::gpu::sim_gpu_model::{FaultAccess, SimGpuDevice, MAX_SIM_CHANNELS};
    use nv_win_core::gpu::submit_model::{
        ContextRingModel, FenceWidth, NotificationList, RingConfig, SchedulerModel, TdrResetPlan,
    };

    let mut rng = XorShift::new(0xD0_0070);
    let mut vram = vec![0u8; 1 << 20];
    let mut sysmem = vec![0u8; 1 << 18];
    let mut arena = vec![0u64; 512 * 8];
    let mut writes = [EntryWrite {
        offset: 0,
        value: 0,
    }; 512];
    let mut device = SimGpuDevice::new(
        &mut vram,
        0x1_0000_0000,
        &mut sysmem,
        0x8000_0000_0000,
        &mut arena,
        0x2_0000_0000,
        PdeAperture::Video,
    )
    .expect("sim device init");

    let vas = [
        0x0000_4000_0000u64,
        0x0000_4000_1000,
        0,
        0xFFFF_FFFF_FFFF_F000,
        u64::MAX,
        0x0000_4000_0001,
    ];
    let pas = [
        0x1_0000_0000u64,
        0x1_0000_1000,
        0x8000_0000_0ABCu64,
        0,
        u64::MAX,
        0x1_0010_0000,
    ];
    let page_sizes = [PageSize::K4, PageSize::K64, PageSize::M2];
    let accesses = [
        FaultAccess::DmaRead,
        FaultAccess::DmaWrite,
        FaultAccess::PushbufferFetch,
        FaultAccess::GpFifoFetch,
        FaultAccess::SemaphoreWrite,
    ];

    // Map a couple of known-good pages first (gpfifo / pushbuffer / sem).
    let attr = MapAttr::default_vram(PageSize::K4);
    assert!(device
        .map_va(0x0000_4000_0000, 0x1_0000_0000, 0x3000, attr, &mut writes)
        .is_ok());

    let random_cfg = |rng: &mut XorShift| RingConfig {
        chid: rng.next_u64() as u16,
        runlist_id: rng.next_u64() as u16,
        node_ordinal: rng.below(4) as u16,
        engine_ordinal: rng.below(4) as u16,
        gpfifo_gpu_va: vas[rng.below(vas.len())],
        ring_entries: [0, 1, 2, 4, 64, 3][rng.below(6)],
        sem_gpu_va: vas[rng.below(vas.len())],
        fence_width: if rng.boolean() {
            FenceWidth::Bits32
        } else {
            FenceWidth::Bits64
        },
        pb_arena_gpu_va: vas[rng.below(vas.len())],
        pb_arena_dwords: [0, 1024, 16384][rng.below(3)],
        host_subchannel: rng.byte() & 0x1f,
    };

    for _ in 0..512 {
        match rng.below(12) {
            0 => {
                let ps = page_sizes[rng.below(3)];
                let va = rng.next_u64() & ps.align_mask();
                let pa = pas[rng.below(pas.len())] & ps.align_mask();
                let size = [0u64, 0x1000, 0x2000, 1 << 20][rng.below(4)] & !ps.align_mask();
                let mut attr = MapAttr::default_vram(ps);
                attr.kind = rng.byte();
                let _ = device.map_va(va, pa, size, attr, &mut writes);
            }
            1 => {
                let va = vas[rng.below(vas.len())];
                let _ = device.unmap_va(
                    va,
                    [0, 0x1000, 0x2000][rng.below(3)],
                    page_sizes[rng.below(3)],
                    &mut writes,
                );
                let _ = device.walk_va(va);
                let _ = device.verify_va_backed_page(va);
            }
            2 => {
                let cfg = random_cfg(&mut rng);
                let _ = device.register_channel(&cfg);
            }
            3 => {
                let chid = rng.next_u64() as u16;
                let _ = device.unregister_channel(chid);
                let _ = device.set_channel_stalled(chid, rng.boolean());
                let _ = device.channel_gp_pointers(chid);
                let _ = device.channel_fault(chid);
                let _ = device.engine_snapshot(chid, rng.next_u64());
            }
            4 => {
                let pa = pas[rng.below(pas.len())];
                let sys = rng.boolean();
                let _ = device.read_phys_u8(pa, sys);
                let _ = device.write_phys_u8(pa, sys, rng.byte());
                let _ = device.read_phys_u32(pa.wrapping_add(rng.below(16) as u64), sys);
                let _ = device.write_phys_u32(pa, sys, rng.u32v());
            }
            5 => {
                let va = vas[rng.below(vas.len())];
                let access = accesses[rng.below(accesses.len())];
                let _ = device.read_va_u8(va, access);
                let _ = device.write_va_u8(va, rng.byte(), access);
                let _ = device.read_va_u32(va, access);
                let _ = device.write_va_u32(va, rng.u32v(), access);
                let _ = device.write_va_u64(va, rng.next_u64(), access);
                let _ = device.read_va_u64(va, access);
                let _ = device.translate_va(va, rng.boolean(), access);
            }
            6 => {
                let va = vas[rng.below(vas.len())];
                let words: Vec<u32> = (0..rng.below(9)).map(|_| rng.u32v()).collect();
                let _ = device.write_pushbuffer_words(va, &words);
            }
            7 => {
                let max_entries = [0usize, 1, 4, 64, usize::MAX][rng.below(5)];
                if let Ok(report) = device.step(max_entries) {
                    assert!(report.gp_entries_executed <= max_entries);
                }
            }
            8 => {
                let mut sched = SchedulerModel::new();
                let mut ring = ContextRingModel::empty();
                let mut notifies = NotificationList::empty();
                let _ = device.poll_and_retire_channel(
                    rng.next_u64() as u16,
                    &mut sched,
                    &mut ring,
                    &mut notifies,
                );
            }
            9 => {
                let chid = rng.next_u64() as u16;
                let mut sched = SchedulerModel::new();
                let _ = device.check_hang_at_tick(
                    chid,
                    rng.next_u64(),
                    rng.next_u64(),
                    rng.next_u64(),
                    &mut sched,
                );
            }
            10 => {
                let cfg = random_cfg(&mut rng);
                let chid = cfg.chid;
                if device.register_channel(&cfg).is_ok() {
                    // Freshly registered channels start un-stalled and unfaulted.
                    assert_eq!(device.channel_fault(chid), Ok(None));
                    let _ = device.unregister_channel(chid);
                }
            }
            _ => {
                let va = pas[rng.below(pas.len())];
                let _ = device.read_phys_u32(va, rng.boolean());
                let _ = device.write_phys_u32(va.wrapping_add(1), rng.boolean(), rng.u32v());
            }
        }
    }

    // Fixed channel table exhaustion on a fresh device (the hostile loop
    // above may have left slots registered): exactly MAX_SIM_CHANNELS
    // register, the next distinct chid fails, freeing one slot admits one more.
    let mut vram2 = vec![0u8; 1 << 20];
    let mut sysmem2 = vec![0u8; 1 << 18];
    let mut arena2 = vec![0u64; 512 * 8];
    let mut device = SimGpuDevice::new(
        &mut vram2,
        0x1_0000_0000,
        &mut sysmem2,
        0x8000_0000_0000,
        &mut arena2,
        0x2_0000_0000,
        PdeAperture::Video,
    )
    .expect("fresh sim device");
    assert!(device
        .map_va(0x0000_4000_0000, 0x1_0000_0000, 0x3000, attr, &mut writes)
        .is_ok());
    for i in 0..MAX_SIM_CHANNELS {
        let mut cfg = random_cfg(&mut rng);
        cfg.chid = 1000 + i as u16;
        cfg.node_ordinal = 0;
        assert!(
            device.register_channel(&cfg).is_ok(),
            "slot {i} must register"
        );
    }
    let mut extra = random_cfg(&mut rng);
    extra.chid = 1999;
    assert!(
        device.register_channel(&extra).is_err(),
        "table full must Err"
    );
    assert!(device.unregister_channel(1000).is_ok());
    assert!(
        device.register_channel(&extra).is_ok(),
        "freed slot must admit"
    );

    // Stalled channel -> step reports it -> TDR plan recovery unsticks it.
    let mut cfg = random_cfg(&mut rng);
    cfg.chid = 4242;
    cfg.node_ordinal = 0;
    cfg.engine_ordinal = 0;
    cfg.runlist_id = 3;
    cfg.ring_entries = 64;
    cfg.gpfifo_gpu_va = 0x0000_4000_0000;
    cfg.sem_gpu_va = 0x0000_4000_2000;
    cfg.pb_arena_gpu_va = 0x0000_4000_1000;
    cfg.pb_arena_dwords = 16384;
    cfg.host_subchannel = 0;
    // Free a slot first if the table filled during the loop above.
    if device.register_channel(&cfg).is_err() {
        let _ = device.unregister_channel(1001);
        assert!(device.register_channel(&cfg).is_ok());
    }
    assert!(device.set_channel_stalled(4242, true).is_ok());
    let report = device.step(0).expect("step with stalled channel");
    assert!(report.stalled_channels >= 1);
    let snap = device.engine_snapshot(4242, 77).expect("snapshot");
    let mut sched = SchedulerModel::new();
    let mut plan = TdrResetPlan::empty();
    sched
        .plan_tdr_reset(snap, &[77], &mut plan)
        .expect("tdr plan");
    assert!(!plan.as_slice().is_empty());
    let mut ring = ContextRingModel::empty();
    device
        .apply_tdr_recovery(4242, &cfg, &plan, &mut ring, &mut sched)
        .expect("tdr recovery");
    let report = device.step(0).expect("step after recovery");
    assert_eq!(report.stalled_channels, 0, "recovery must clear the stall");
}
