use super::*;
use crate::gpu::channel_alloc_model::{
    AdapterFacts, ChannelBringupPlan, ChannelReplyState, ChannelRequest, EngineCapMask,
    GpuArchFamily, TargetEngine, NV_VASPACE_BIG_PAGE_SIZE_64K,
};
use crate::gpu::gmmu_ga10x::{
    PageSize, PdeAperture, TlbInvalidateLevel, TlbInvalidateRequest, TlbInvalidateScope,
};
use crate::gpu::submit_model::{
    decode_dma_header, ContextRingModel, RingWrite, SubmitPlan, USERD_GP_PUT_OFFSET,
};
use crate::gpu::vidmm_model::{
    PagingOpRequest, PagingPlan, SegmentConfig, SegmentKind, VidMmModel,
};

#[test]
fn test_method_stream_headers_set_object_wfi_mem_op_and_sem_release() {
    let mut words = [0u32; 64];
    let mut w = MethodStreamWriter::new(&mut words);

    assert_eq!(w.emit_set_object(1, 0xC6B5, 0).unwrap(), 2);
    assert_eq!(w.emit_nop().unwrap(), 1);
    assert_eq!(w.emit_wfi(0, WfiScope::All).unwrap(), 1);
    assert_eq!(
        w.emit_non_incr(2, 0x0100, &[0x1111_2222, 0x3333_4444])
            .unwrap(),
        3
    );
    assert_eq!(w.emit_immd(3, 0x0110, 0x42).unwrap(), 1);
    assert_eq!(w.emit_membar(0, true).unwrap(), 4);

    let tlb = TlbInvalidateRequest {
        pdb_pa: 0x0010_0000,
        pdb_aperture: PdeAperture::Video,
        all_pdbs: false,
        scope: TlbInvalidateScope::TargetedVa {
            va_start: 0x0001_0000_0000,
            size: 65536,
            page_size: PageSize::K4,
        },
        level: TlbInvalidateLevel::All,
        gpc_enable: true,
        sysmembar: true,
        ack_globally: true,
    };
    assert_eq!(w.emit_tlb_invalidate(0, &tlb).unwrap(), 5);

    let fence = FenceReleaseParams {
        sem_gpu_va: 0x0002_0000_1000,
        payload: 0x1122_3344_5566_7788,
        width: FenceWidth::Bits64,
        wfi: true,
        timestamp: true,
    };
    assert_eq!(w.emit_host_semaphore_release(0, &fence).unwrap(), 6);
    assert_eq!(w.words_written(), 23);

    let out = w.as_written();
    // SET_OBJECT: subch=1, method=0x0000, count=1 -> 0x2001_2000
    assert_eq!(
        decode_dma_header(out[0]).unwrap(),
        DmaHeader::Incr {
            method_offset: 0x0000,
            subchannel: 1,
            count: 1
        }
    );
    assert_eq!(out[1], 0x0000_C6B5);
    assert_eq!(out[2], 0x0000_0000); // NOP
    assert_eq!(
        decode_dma_header(out[3]).unwrap(),
        DmaHeader::Immd {
            method_offset: 0x0078,
            subchannel: 0,
            data: 1
        }
    );
    assert_eq!(
        decode_dma_header(out[4]).unwrap(),
        DmaHeader::NonIncr {
            method_offset: 0x0100,
            subchannel: 2,
            count: 2
        }
    );
    assert_eq!(out[5], 0x1111_2222);
    assert_eq!(out[6], 0x3333_4444);

    // Check SEM_EXECUTE flags at tail (WFI=1<<20 | 64BIT=1<<24 | TS=1<<25 | RELEASE=1)
    let sem_hdr_idx = 23 - 6;
    assert_eq!(
        decode_dma_header(out[sem_hdr_idx]).unwrap(),
        DmaHeader::Incr {
            method_offset: 0x005c,
            subchannel: 0,
            count: 5
        }
    );
    assert_eq!(out[sem_hdr_idx + 1], 0x0000_1000);
    assert_eq!(out[sem_hdr_idx + 2], 0x0000_0002);
    assert_eq!(out[sem_hdr_idx + 3], 0x5566_7788);
    assert_eq!(out[sem_hdr_idx + 4], 0x1122_3344);
    assert_eq!(
        out[sem_hdr_idx + 5],
        0x1 | (1 << 20) | (1 << 24) | (1 << 25)
    );
}

#[test]
fn test_writer_error_guards() {
    let mut small = [0u32; 2];
    let mut w = MethodStreamWriter::new(&mut small);
    assert_eq!(w.emit_incr(8, 0x0100, &[1]), Err(PushError::BadSubchannel));
    assert_eq!(w.emit_incr(0, 0x0102, &[1]), Err(PushError::BadAlignment));
    assert_eq!(
        w.emit_incr(0, 0x4000, &[1]),
        Err(PushError::BadMethodOffset)
    );
    assert_eq!(
        w.emit_incr(0, 0x0100, &[]),
        Err(PushError::EmptyMethodBurst)
    );
    assert_eq!(
        w.emit_immd(0, 0x0100, 0x2000),
        Err(PushError::ImmediateOverflow)
    );
    assert_eq!(
        w.emit_incr(0, 0x0100, &[1, 2]),
        Err(PushError::BufferTooSmall)
    );
    assert_eq!(
        w.emit_host_semaphore_release(
            0,
            &FenceReleaseParams {
                sem_gpu_va: 1 << 40,
                payload: 1,
                width: FenceWidth::Bits32,
                wfi: false,
                timestamp: false,
            }
        ),
        Err(PushError::AddressOutOfRange)
    );
}

#[test]
fn test_ampere_dma_copy_paging_plan_transfer_and_fill() {
    let mut vidmm = VidMmModel::empty();
    vidmm
        .init([
            SegmentConfig {
                kind: SegmentKind::Vram,
                base_pa: 0x0,
                size_bytes: 64 * 1024 * 1024,
                page_size_bytes: 4096,
            },
            SegmentConfig {
                kind: SegmentKind::CpuVisibleAperture,
                base_pa: 0x8000_0000,
                size_bytes: 16 * 1024 * 1024,
                page_size_bytes: 4096,
            },
            SegmentConfig {
                kind: SegmentKind::SystemMemory,
                base_pa: 0x1_0000_0000,
                size_bytes: 64 * 1024 * 1024,
                page_size_bytes: 4096,
            },
        ])
        .unwrap();

    let mut plan = PagingPlan::empty();
    vidmm
        .translate_paging_op(
            &PagingOpRequest::Transfer {
                alloc_id: 1,
                src_segment: SegmentKind::SystemMemory,
                src_offset: 0,
                dst_segment: SegmentKind::Vram,
                dst_offset: 0x2_0000,
                size_bytes: 4096,
            },
            None,
            &mut plan,
        )
        .unwrap();

    let mut fill_plan = PagingPlan::empty();
    vidmm
        .translate_paging_op(
            &PagingOpRequest::Fill {
                alloc_id: 2,
                dst_segment: SegmentKind::Vram,
                dst_offset: 0x4_0000,
                size_bytes: 4096,
                pattern: 0xCAFE_BABE,
            },
            None,
            &mut fill_plan,
        )
        .unwrap();

    let mut combined = PagingPlan::empty();
    for s in plan.as_slice() {
        combined.push(*s).unwrap();
    }
    for s in fill_plan.as_slice() {
        combined.push(*s).unwrap();
    }

    let mut pb = [0u32; 128];
    let mut w = MethodStreamWriter::new(&mut pb);
    let fence = FenceReleaseParams {
        sem_gpu_va: 0x0002_0000_2000,
        payload: 42,
        width: FenceWidth::Bits32,
        wfi: true,
        timestamp: false,
    };
    let stats = emit_paging_plan_pushbuffer(&mut w, 1, 0, true, &combined, Some(&fence)).unwrap();
    assert_eq!(stats.ce_launches, 2);
    assert!(stats.emitted_fence);
    assert_eq!(stats.words_written, w.words_written());

    let slice = w.as_written();
    assert_eq!(slice[1], AMPERE_DMA_COPY_A);
    // Coalesced SET_REMAP_CONST_A (`0x700`) and LAUNCH_DMA (`0x300`) appear in stream
    assert!(slice.contains(&0xCAFE_BABE));
    assert!(slice.contains(&42));
}

#[test]
fn test_compute_and_graphics_sync_streams() {
    let mut buf = [0u32; 96];
    let mut w = MethodStreamWriter::new(&mut buf);
    let fence = FenceReleaseParams {
        sem_gpu_va: 0x0002_0000_3000,
        payload: 99,
        width: FenceWidth::Bits64,
        wfi: true,
        timestamp: false,
    };

    let n_cmp = emit_compute_nop_sync(&mut w, 2, 0, true, Some(&fence)).unwrap();
    assert_eq!(n_cmp, 2 + 1 + 1 + 6); // SET_OBJECT(2) + NOP(1) + WFI(1) + SEM(6)

    let dispatch = ComputePcasDispatchDesc {
        bind_object: false,
        qmd_gpu_va: 0x0000_1234_0000,
        inline_qmd_words: Some(&[0xAABB_CCDD, 0x1122_3344]),
        pcas_from: 0,
        pcas_delta: 0,
        action: PcasAction::InvalidateCopySchedule,
        wait_for_idle: true,
    };
    let n_disp = emit_compute_pcas_dispatch(&mut w, 2, 0, &dispatch, None).unwrap();
    assert!(n_disp > 8);

    // Unaligned QMD VA rejected
    let bad_dispatch = ComputePcasDispatchDesc {
        qmd_gpu_va: 0x1080,
        ..dispatch
    };
    assert_eq!(
        emit_compute_pcas_dispatch(&mut w, 2, 0, &bad_dispatch, None),
        Err(PushError::BadAlignment)
    );

    let gr_desc = GraphicsSyncDesc {
        bind_object: true,
        invalidate_shader_instruction: true,
        invalidate_shader_global_data: true,
        invalidate_shader_constant: false,
        invalidate_texture_data: true,
        wait_for_idle: true,
    };
    let mut gr_buf = [0u32; 32];
    let mut gw = MethodStreamWriter::new(&mut gr_buf);
    let n_gr = emit_graphics_sync(&mut gw, 0, 0, &gr_desc, Some(&fence)).unwrap();
    // SET_OBJECT(2) + INVAL_SHADER(2) + INVAL_TEX(1) + NOP(1) + WFI(1) + SEM(6) = 13
    assert_eq!(n_gr, 13);
    assert_eq!(gw.as_written()[1], AMPERE_A);
    assert_eq!(gw.as_written()[3], (1 << 0) | (1 << 4));
}

#[test]
fn test_integration_seam_work_item_to_ring() {
    let facts = AdapterFacts {
        arch: GpuArchFamily::AmpereGa10x,
        engines: EngineCapMask::ga10x_typical(),
        vram_bytes: 8 * 1024 * 1024 * 1024,
        small_page_size: 4096,
        big_page_size: NV_VASPACE_BIG_PAGE_SIZE_64K,
        va_size: 1u64 << 40,
        device_id: 0,
        subdevice_id: 0,
    };
    let req = ChannelRequest {
        target_engine: TargetEngine::Copy(0),
        handle_seed: 0xC200_0001,
        existing_client: None,
        process_id: 42,
        va_alloc_base: 0x0001_0000_0000,
        gpfifo_entries: 64,
        pushbuffer_bytes: 65_536,
        fence_width: FenceWidth::Bits64,
        prefer_sysmem_ring: true,
        node_ordinal: 1,
        engine_ordinal: 0,
        host_subchannel: 0,
    };
    let mut bringup = ChannelBringupPlan::empty();
    bringup.build(&facts, &req).unwrap();

    let mut replies = ChannelReplyState::empty();
    replies.cid = Some(12);
    replies.record_runlist_id(3);
    replies.record_work_submit_token(0x0003_000C);

    let ring_cfg = bringup.to_ring_config(&replies).unwrap();
    let mut ring = ContextRingModel::empty();
    ring.init(ring_cfg).unwrap();

    // Emit a real Copy transfer + semaphore pushbuffer into the simulated pushbuffer slice
    let mut pb_words = [0u32; 64];
    let mut pw = MethodStreamWriter::new(&mut pb_words);
    let sem_va = bringup.find_mem(MemRole::SemaphorePage).unwrap().gpu_va;
    let ce_desc = CopyEngineDmaDesc {
        class_id: AMPERE_DMA_COPY_A,
        src_addr: 0x0002_0000_0000,
        src_type: crate::gpu::vidmm_model::CeAddrType::Virtual,
        src_phys_target: None,
        dst_addr: 0x0003_0000_0000,
        dst_type: crate::gpu::vidmm_model::CeAddrType::Virtual,
        dst_phys_target: None,
        size_bytes: 4096,
        fill_pattern: None,
        flush_sysmem: true,
    };
    pw.emit_set_object(1, AMPERE_DMA_COPY_A as u16, 0).unwrap();
    emit_ce_dma_desc(&mut pw, 1, &ce_desc).unwrap();
    pw.emit_host_semaphore_release(
        0,
        &FenceReleaseParams {
            sem_gpu_va: sem_va,
            payload: 0x100,
            width: FenceWidth::Bits64,
            wfi: true,
            timestamp: false,
        },
    )
    .unwrap();
    let emitted = pw.words_written() as u32;

    let mut submit_plan = SubmitPlan::empty();
    let summary = submit_work_item_to_ring(
        &bringup,
        &replies,
        &mut ring,
        0,
        emitted,
        0x100,
        &mut submit_plan,
    )
    .unwrap();

    assert_eq!(summary.chid, 12);
    assert_eq!(summary.runlist_id, 3);
    assert_eq!(summary.dma_bytes, emitted * 4);
    assert_eq!(summary.doorbell_offset, NV_VF_DOORBELL_BAR0_OFFSET);
    assert!(submit_plan
        .as_slice()
        .iter()
        .any(|w| matches!(w, RingWrite::GpEntry { .. })));
    assert!(submit_plan
        .as_slice()
        .iter()
        .any(|w| matches!(w, RingWrite::UserdGpPut { reg_offset, .. } if *reg_offset == USERD_GP_PUT_OFFSET)));
}

#[test]
fn test_arch_engine_class_table_matches_open_headers() {
    use crate::gpu::chip_arch::ArchFamily;
    // Exact IDs from the open class headers (clb0b5/clb0c0/clb097 :32-33,
    // clc0b5/clc0c0/clc097 :32-33, clc3b5/clc3c0/clc397 :32-33,
    // clc5b5/clc5c0/clc597 :32-33).
    let maxwell = engine_classes_for_arch(ArchFamily::Maxwell2).unwrap();
    assert_eq!(
        maxwell,
        EngineClasses {
            copy: 0xB0B5,
            compute: 0xB0C0,
            graphics: 0xB097,
        }
    );
    let pascal = engine_classes_for_arch(ArchFamily::Pascal).unwrap();
    assert_eq!(
        pascal,
        EngineClasses {
            copy: 0xC0B5,
            compute: 0xC0C0,
            graphics: 0xC097,
        }
    );
    let volta = engine_classes_for_arch(ArchFamily::Volta).unwrap();
    assert_eq!(
        volta,
        EngineClasses {
            copy: 0xC3B5,
            compute: 0xC3C0,
            graphics: 0xC397,
        }
    );
    let turing = engine_classes_for_arch(ArchFamily::Turing).unwrap();
    assert_eq!(
        turing,
        EngineClasses {
            copy: 0xC5B5,
            compute: 0xC5C0,
            graphics: 0xC597,
        }
    );
    assert_eq!(
        engine_classes_for_arch(ArchFamily::Ampere).unwrap(),
        EngineClasses::ampere()
    );
    // Unverified generations fail closed (Ada and newer have no open
    // class-ID evidence in the inspected headers).
    assert_eq!(
        engine_classes_for_arch(ArchFamily::Ada),
        Err(PushError::UnsupportedArch)
    );
    assert_eq!(
        engine_classes_for_arch(ArchFamily::Blackwell1),
        Err(PushError::UnsupportedArch)
    );
}

#[test]
fn test_per_kind_engine_classes_for_newer_generations() {
    use crate::gpu::chip_arch::ArchFamily;
    // Hopper copy (clc8b5.h:27), Hopper/Ada 3D (clcb97.h:32, clc997.h:32),
    // and Blackwell compute (clcdc0.h:29) have verified offsets.
    assert_eq!(copy_class_for_arch(ArchFamily::Hopper), Ok(0xC8B5));
    assert_eq!(graphics_class_for_arch(ArchFamily::Hopper), Ok(0xCB97));
    assert_eq!(graphics_class_for_arch(ArchFamily::Ada), Ok(0xC997));
    assert_eq!(compute_class_for_arch(ArchFamily::Blackwell1), Ok(0xCDC0));
    // ID-only or absent classes fail closed: Ada copy (0xC9B5 is
    // BLACKWELL_DMA_COPY_A, not Ada's), Hopper/Ada compute, Blackwell
    // copy/3D, and everything on Rubin.
    assert_eq!(
        copy_class_for_arch(ArchFamily::Ada),
        Err(PushError::UnsupportedArch)
    );
    assert_eq!(
        copy_class_for_arch(ArchFamily::Blackwell1),
        Err(PushError::UnsupportedArch)
    );
    assert_eq!(
        compute_class_for_arch(ArchFamily::Hopper),
        Err(PushError::UnsupportedArch)
    );
    assert_eq!(
        compute_class_for_arch(ArchFamily::Ada),
        Err(PushError::UnsupportedArch)
    );
    assert_eq!(
        graphics_class_for_arch(ArchFamily::Blackwell1),
        Err(PushError::UnsupportedArch)
    );
    assert_eq!(
        copy_class_for_arch(ArchFamily::Rubin),
        Err(PushError::UnsupportedArch)
    );
}

#[test]
fn test_arch_emitters_match_ampere_wrappers() {
    // Same streams, only the SET_OBJECT class word differs.
    let mut a_words = [0u32; 32];
    let mut b_words = [0u32; 32];
    let a_n = {
        let mut pw = MethodStreamWriter::new(&mut a_words);
        emit_compute_nop_sync(&mut pw, 1, 0, true, None).unwrap();
        pw.words_written()
    };
    let b_n = {
        let mut pw = MethodStreamWriter::new(&mut b_words);
        emit_compute_nop_sync_arch(&mut pw, 1, 0, true, 0xC6C0, None).unwrap();
        pw.words_written()
    };
    assert_eq!(a_n, b_n);
    assert_eq!(&a_words[..a_n], &b_words[..b_n]);
    // The arch class lands in the SET_OBJECT class word; the rest of the
    // stream is offset-identical across generations.
    let mut c_words = [0u32; 32];
    let c_n = {
        let mut pw = MethodStreamWriter::new(&mut c_words);
        emit_compute_nop_sync_arch(&mut pw, 1, 0, true, 0xC0C0, None).unwrap();
        pw.words_written()
    };
    assert_eq!(c_n, a_n);
    assert_eq!(c_words[1], 0xC0C0);
    assert_eq!(&c_words[2..c_n], &a_words[2..a_n]);

    let mut g_a = [0u32; 32];
    let mut g_b = [0u32; 32];
    let desc = GraphicsSyncDesc::minimal_nop_wfi(true);
    let ga_n = {
        let mut pw = MethodStreamWriter::new(&mut g_a);
        emit_graphics_sync(&mut pw, 2, 0, &desc, None).unwrap();
        pw.words_written()
    };
    let gb_n = {
        let mut pw = MethodStreamWriter::new(&mut g_b);
        emit_graphics_sync_arch(&mut pw, 2, 0, 0xC697, &desc, None).unwrap();
        pw.words_written()
    };
    assert_eq!(ga_n, gb_n);
    assert_eq!(&g_a[..ga_n], &g_b[..gb_n]);
    let mut g_c = [0u32; 32];
    let gc_n = {
        let mut pw = MethodStreamWriter::new(&mut g_c);
        emit_graphics_sync_arch(&mut pw, 2, 0, 0xC097, &desc, None).unwrap();
        pw.words_written()
    };
    assert_eq!(gc_n, ga_n);
    assert_eq!(g_c[1], 0xC097);
    assert_eq!(&g_c[2..gc_n], &g_a[2..ga_n]);
}
