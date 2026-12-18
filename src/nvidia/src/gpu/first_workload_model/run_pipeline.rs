use super::constants::{
    FENCE_ID, FILL_PATTERN, FILL_VRAM_OFF, HW_FENCE_CPU_VA, HW_FENCE_GPU_VA, RING_VA_BASE,
    STAGE_VA, SYSMEM_BASE_PA, UPLOAD_ALLOC_ID, UPLOAD_BYTES, UPLOAD_SYS_OFF, UPLOAD_VA,
    VRAM_BASE_PA,
};
use super::run_entry::pin_graphics_encoding_arch;
use super::run_state::{check_fault, make_channel_req, make_facts, sysmem_coherent_k4, Run};
use super::types::{
    gpu_va_bits_for_arch, pre_gsp_config_for, submit_kind_for_arch, FirmwarePath, SubmitKind,
    WorkloadError, WorkloadReport, WorkloadStage,
};
use crate::gpu::channel_alloc_model::{ChannelReplyState, MemRole, TeardownPlan};
use crate::gpu::chip_arch::MmuFormat;
use crate::gpu::dma_sg_iommu_model::{
    coalesce_sg_runs, lookup_sg_va, map_sg_into_gmmu, unmap_sg_spans, CoalescedSpan, DmaMask,
    ScatterGatherList, MAX_COALESCED_SPANS,
};
use crate::gpu::engine_push_model::{
    compute_class_for_arch, copy_class_for_arch, emit_compute_nop_sync_arch,
    emit_paging_plan_pushbuffer_arch, graphics_class_for_arch, FenceReleaseParams,
    MethodStreamWriter,
};
use crate::gpu::gmmu_ga10x::{EntryWrite, MapAttr, PageSize, PAGE_SIZE_4K};
use crate::gpu::gmmu_v1_model::{V1MapAttr, V1PageSize};
use crate::gpu::gmmu_v3_model::{V3MapAttr, V3PageSize};
use crate::gpu::hw_queue_model::PriorityBand;
use crate::gpu::irq_demux_model::{classify, IrqSnapshot, IrqWorkEvent};
use crate::gpu::pre_gsp_exec_model::{PreGspBringupPlan, PreGspProfile, PreGspStep};
use crate::gpu::sim_gpu_model::SimError;
use crate::gpu::submit_model::{
    DmaInterruptNotify, FenceWidth, NotificationList, RingConfig, SubmitPlan,
};
use crate::gpu::vidmm_model::{
    AllocRequest, PagingOpRequest, PagingPlan, SegmentConfig, SegmentKind,
};
use crate::gpu::vram_vaspace_model::{AllocAlign, PhysicalSegmentKind};

pub(super) fn run_workload_inner(
    run: &mut Run<'_>,
    report: &mut WorkloadReport,
    done: &mut usize,
    fault_at: Option<WorkloadStage>,
    path: FirmwarePath,
) -> Result<(), WorkloadError> {
    // -- Stage 0: segment plan -------------------------------------------
    check_fault(fault_at, WorkloadStage::SegmentPlan)?;
    {
        let seg = run
            .phys
            .segment(PhysicalSegmentKind::VramVisible)
            .ok_or(WorkloadError::ByteMismatch)?;
        let before = seg.free_bytes();
        let handle = run.phys.alloc(
            PhysicalSegmentKind::VramVisible,
            8192,
            AllocAlign::Page4k,
            false,
            true,
        )?;
        let after = run
            .phys
            .segment(PhysicalSegmentKind::VramVisible)
            .ok_or(WorkloadError::ByteMismatch)?
            .free_bytes();
        if before < after + 8192 {
            return Err(WorkloadError::ByteMismatch);
        }
        run.phys_handle = Some(handle);
    }
    *done += 1;

    // -- Stage 1: VidMm allocation ----------------------------------------
    check_fault(fault_at, WorkloadStage::VidmmAlloc)?;
    {
        run.vidmm.init([
            SegmentConfig {
                kind: SegmentKind::Vram,
                base_pa: VRAM_BASE_PA,
                size_bytes: 65536,
                page_size_bytes: 4096,
            },
            SegmentConfig {
                kind: SegmentKind::CpuVisibleAperture,
                base_pa: 0x8000_0000,
                size_bytes: 16384,
                page_size_bytes: 4096,
            },
            SegmentConfig {
                kind: SegmentKind::SystemMemory,
                base_pa: SYSMEM_BASE_PA,
                size_bytes: 65536,
                page_size_bytes: 4096,
            },
        ])?;
        let rec = run.vidmm.allocate(
            AllocRequest {
                alloc_id: UPLOAD_ALLOC_ID,
                size_bytes: UPLOAD_BYTES,
                alignment: 4096,
                preferred_segment: SegmentKind::Vram,
                pinned: false,
                evictable: true,
                gpu_va: UPLOAD_VA,
            },
            false,
            &mut PagingPlan::empty(),
        )?;
        run.upload_offset = rec.offset;
        run.vidmm_alloc = true;
    }
    *done += 1;

    // -- Stage 2: channel bring-up (GSP-RM plan vs Pre-GSP direct plan) ----
    check_fault(fault_at, WorkloadStage::ChannelBringup)?;
    let ring_cfg = match path {
        FirmwarePath::GspRm | FirmwarePath::GspArch { .. } => {
            let facts = make_facts();
            let req = make_channel_req();
            run.bringup.build(&facts, &req)?;
            let replies: ChannelReplyState = run.owned.gsp.execute_bringup(&run.owned.bringup)?;
            let cfg = run.bringup.to_ring_config(&replies)?;
            run.sim.register_channel(&cfg)?;
            run.ring.init(cfg)?;
            run.sched
                .set_node_fence_width(cfg.node_ordinal, cfg.fence_width)?;
            run.channel_live = true;
            run.chid = cfg.chid;
            cfg
        }
        FirmwarePath::PreGsp { arch } => {
            let profile = PreGspProfile::from_arch_family(arch)?;
            let mut plan = PreGspBringupPlan::empty();
            plan.build(&pre_gsp_config_for(arch))?;
            // Invariants the matrix test pins: the plan must carry a runlist
            // submission and the arch-correct doorbell mechanism.
            if !plan
                .as_slice()
                .iter()
                .any(|s| matches!(s, PreGspStep::WriteRunlistDword { .. }))
            {
                return Err(WorkloadError::ByteMismatch);
            }
            let usermode = plan.as_slice().iter().any(|s| {
                matches!(
                    s,
                    PreGspStep::ArmDoorbell {
                        is_usermode: true,
                        ..
                    }
                )
            });
            if usermode != profile.uses_usermode_doorbell() {
                return Err(WorkloadError::ByteMismatch);
            }
            report.pre_gsp_steps = plan.len;
            report.pre_gsp_usermode_doorbell = usermode;
            run.pre_gsp_profile = Some(profile);
            // Same ring layout shape as the GSP path (16-entry GPFIFO, 4 KiB
            // pushbuffer arena, 64-bit fence) so submission stages stay
            // identical; only the bring-up mechanism differs.
            let cfg = RingConfig {
                chid: 1,
                runlist_id: 0,
                node_ordinal: 0,
                engine_ordinal: 0,
                ring_entries: 16,
                gpfifo_gpu_va: RING_VA_BASE,
                pb_arena_gpu_va: RING_VA_BASE + 0x1000,
                pb_arena_dwords: 1024,
                sem_gpu_va: RING_VA_BASE + 0x2000,
                fence_width: FenceWidth::Bits64,
                host_subchannel: 0,
            };
            run.sim.register_channel(&cfg)?;
            run.ring.init(cfg)?;
            run.sched
                .set_node_fence_width(cfg.node_ordinal, cfg.fence_width)?;
            run.channel_live = true;
            run.chid = cfg.chid;
            cfg
        }
    };
    *done += 1;

    // -- Stage 3: GMMU maps (ring + upload) ---------------------------------
    // Ring VAs always ride the sim's v2 transport. The upload VA is mapped
    // through the arch-native page-table format (v1 Maxwell, v2 Ampere/Ada
    // and pre-Ampere v2, v3 Hopper/Blackwell/Rubin) and walk-verified; the
    // sim transport additionally maps it whenever a Copy Engine transfer
    // will execute through it.
    check_fault(fault_at, WorkloadStage::GmmuMap)?;
    {
        let arch = path.arch().ok_or(WorkloadError::ByteMismatch)?;
        if let Some(bits) = gpu_va_bits_for_arch(arch) {
            let limit = 1u64 << bits;
            if UPLOAD_VA >= limit || RING_VA_BASE >= limit {
                return Err(WorkloadError::ByteMismatch);
            }
        }
        let (gpfifo_va, pb_va, sem_va) = match path {
            FirmwarePath::GspRm | FirmwarePath::GspArch { .. } => {
                let gpfifo = run
                    .bringup
                    .find_mem(MemRole::GpFifoRing)
                    .ok_or(WorkloadError::Sim(SimError::InvalidArgument))?;
                let pb = run
                    .bringup
                    .find_mem(MemRole::PushbufferArena)
                    .ok_or(WorkloadError::Sim(SimError::InvalidArgument))?;
                let sem = run
                    .bringup
                    .find_mem(MemRole::SemaphorePage)
                    .ok_or(WorkloadError::Sim(SimError::InvalidArgument))?;
                (gpfifo.gpu_va, pb.gpu_va, sem.gpu_va)
            }
            FirmwarePath::PreGsp { .. } => {
                (RING_VA_BASE, RING_VA_BASE + 0x1000, RING_VA_BASE + 0x2000)
            }
        };
        let mut w = [EntryWrite {
            offset: 0,
            value: 0,
        }; 64];
        let attr = sysmem_coherent_k4();
        // Ring backing pages live in the simulated Sysmem window.
        let sys_off = SYSMEM_BASE_PA;
        run.sim
            .map_va(gpfifo_va, sys_off + 0x4000, PAGE_SIZE_4K, attr, &mut w)?;
        run.sim
            .map_va(pb_va, sys_off + 0x5000, PAGE_SIZE_4K, attr, &mut w)?;
        run.sim
            .map_va(sem_va, sys_off + 0x6000, PAGE_SIZE_4K, attr, &mut w)?;
        // Upload destination: arch-native mapping (walk-verified below).
        let mut vram_attr = MapAttr::default_vram(PageSize::K4);
        vram_attr.atomic_disable = true;
        let transfer = matches!(submit_kind_for_arch(arch), SubmitKind::CeTransfer);
        if transfer {
            // Copy Engine executes through the sim transport.
            run.sim.map_va(
                UPLOAD_VA,
                VRAM_BASE_PA + run.upload_offset,
                UPLOAD_BYTES,
                vram_attr,
                &mut w,
            )?;
            run.sim_upload_mapped = true;
        }
        match arch.mmu_format() {
            MmuFormat::Ver1 => {
                let mut vw = [EntryWrite {
                    offset: 0,
                    value: 0,
                }; 64];
                let v1_attr = V1MapAttr {
                    aperture: crate::gpu::gmmu_v1_model::V1PteAperture::Video,
                    page_size: V1PageSize::K4,
                    read_only: false,
                    privileged: false,
                    kind: 0,
                };
                run.v1.map_range(
                    UPLOAD_VA,
                    VRAM_BASE_PA + run.upload_offset,
                    UPLOAD_BYTES,
                    v1_attr,
                    &mut vw,
                )?;
                let page = run
                    .v1
                    .lookup(UPLOAD_VA)?
                    .ok_or(WorkloadError::ByteMismatch)?;
                if page.pa != VRAM_BASE_PA + run.upload_offset {
                    return Err(WorkloadError::ByteMismatch);
                }
                report.v1_upload_pte = page.pte_raw;
                report.mapped_mmu = Some(MmuFormat::Ver1);
                run.v1_mapped = true;
            }
            MmuFormat::Ver3 => {
                let mut vw = [EntryWrite {
                    offset: 0,
                    value: 0,
                }; 64];
                run.v3.map_range(
                    UPLOAD_VA,
                    VRAM_BASE_PA + run.upload_offset,
                    UPLOAD_BYTES,
                    V3MapAttr::vram(V3PageSize::K4),
                    &mut vw,
                )?;
                let page = run
                    .v3
                    .lookup(UPLOAD_VA)?
                    .ok_or(WorkloadError::ByteMismatch)?;
                if page.pa != VRAM_BASE_PA + run.upload_offset {
                    return Err(WorkloadError::ByteMismatch);
                }
                report.v3_upload_pte = page.pte_raw;
                report.mapped_mmu = Some(MmuFormat::Ver3);
                run.v3_mapped = true;
            }
            MmuFormat::Ver2 => {
                report.mapped_mmu = Some(MmuFormat::Ver2);
            }
        }
        run.mapped = [
            (gpfifo_va, PAGE_SIZE_4K, PageSize::K4),
            (pb_va, PAGE_SIZE_4K, PageSize::K4),
            (sem_va, PAGE_SIZE_4K, PageSize::K4),
        ];
        run.mapped_len = 3;
    }
    *done += 1;

    // -- Stage 4: pushbuffer build -------------------------------------------
    // Submit streaming follows `submit_kind_for_arch`: a Copy Engine
    // transfer with the arch-correct class where verified, else an
    // engine-neutral NOP/WFI/fence stream bound to the arch compute class,
    // else a class-free host-only stream.
    check_fault(fault_at, WorkloadStage::PushBuild)?;
    let (submit_dma_va, submit_dma_bytes);
    {
        let arch = path.arch().ok_or(WorkloadError::ByteMismatch)?;
        let (pb_gpu_va, sem_gpu_va) = match path {
            FirmwarePath::GspRm | FirmwarePath::GspArch { .. } => {
                let pb = run
                    .bringup
                    .find_mem(MemRole::PushbufferArena)
                    .ok_or(WorkloadError::Sim(SimError::InvalidArgument))?;
                let sem = run
                    .bringup
                    .find_mem(MemRole::SemaphorePage)
                    .ok_or(WorkloadError::Sim(SimError::InvalidArgument))?;
                (pb.gpu_va, sem.gpu_va)
            }
            FirmwarePath::PreGsp { .. } => (RING_VA_BASE + 0x1000, RING_VA_BASE + 0x2000),
        };
        let fence = FenceReleaseParams {
            sem_gpu_va,
            payload: FENCE_ID,
            width: FenceWidth::Bits64,
            wfi: true,
            timestamp: false,
        };
        // Best-effort pinned encodings (execution UNVERIFIED): compute and
        // graphics streams are pinned only where the class offsets are
        // verified; otherwise the report keeps zeros.
        if let Ok(cc) = compute_class_for_arch(arch) {
            let mut c_words = [0u32; 32];
            let n = {
                let mut cw = MethodStreamWriter::new(&mut c_words);
                emit_compute_nop_sync_arch(&mut cw, 1, 0, true, cc, None)?
            };
            if n == 0 {
                return Err(WorkloadError::ByteMismatch);
            }
            report.compute_words = n;
        }
        if let Ok(gc) = graphics_class_for_arch(arch) {
            pin_graphics_encoding_arch(report, gc)?;
        }
        match submit_kind_for_arch(arch) {
            SubmitKind::CeTransfer => {
                let copy = copy_class_for_arch(arch)?;
                let mut xfer = PagingPlan::empty();
                // Source bytes were seeded at `UPLOAD_SYS_OFF` during setup.
                run.vidmm.translate_paging_op(
                    &PagingOpRequest::Transfer {
                        alloc_id: UPLOAD_ALLOC_ID,
                        src_segment: SegmentKind::SystemMemory,
                        src_offset: UPLOAD_SYS_OFF,
                        dst_segment: SegmentKind::Vram,
                        dst_offset: run.upload_offset,
                        size_bytes: UPLOAD_BYTES,
                    },
                    None,
                    &mut xfer,
                )?;
                let mut fill = PagingPlan::empty();
                run.vidmm.translate_paging_op(
                    &PagingOpRequest::Fill {
                        alloc_id: UPLOAD_ALLOC_ID,
                        dst_segment: SegmentKind::Vram,
                        dst_offset: FILL_VRAM_OFF,
                        size_bytes: UPLOAD_BYTES,
                        pattern: FILL_PATTERN,
                    },
                    None,
                    &mut fill,
                )?;
                let mut combined = PagingPlan::empty();
                for st in xfer.as_slice().iter().chain(fill.as_slice().iter()) {
                    combined.push(*st)?;
                }
                let mut pb_words = [0u32; 96];
                let emitted = {
                    let mut pw = MethodStreamWriter::new(&mut pb_words);
                    let stats = emit_paging_plan_pushbuffer_arch(
                        &mut pw,
                        1,
                        0,
                        true,
                        copy,
                        &combined,
                        Some(&fence),
                    )?;
                    if stats.ce_launches != 2 {
                        return Err(WorkloadError::ByteMismatch);
                    }
                    pw.words_written()
                };
                let dma_va = pb_gpu_va + 2048;
                let burst = pb_words.get(..emitted).ok_or(WorkloadError::ByteMismatch)?;
                run.sim.write_pushbuffer_words(dma_va, burst)?;
                submit_dma_va = dma_va;
                submit_dma_bytes = (emitted as u32) * 4;
            }
            SubmitKind::ComputeNop => {
                let cc = compute_class_for_arch(arch)?;
                let mut pb_words = [0u32; 32];
                let emitted = {
                    let mut pw = MethodStreamWriter::new(&mut pb_words);
                    emit_compute_nop_sync_arch(&mut pw, 1, 0, true, cc, Some(&fence))?;
                    pw.words_written()
                };
                if emitted == 0 {
                    return Err(WorkloadError::ByteMismatch);
                }
                report.compute_words = emitted;
                let dma_va = pb_gpu_va + 2048;
                let burst = pb_words.get(..emitted).ok_or(WorkloadError::ByteMismatch)?;
                run.sim.write_pushbuffer_words(dma_va, burst)?;
                submit_dma_va = dma_va;
                submit_dma_bytes = (emitted as u32) * 4;
            }
            SubmitKind::HostOnly => {
                // No verified engine class: class-free host methods only
                // (host NOP + host semaphore release need no SET_OBJECT).
                let mut pb_words = [0u32; 32];
                let emitted = {
                    let mut pw = MethodStreamWriter::new(&mut pb_words);
                    pw.emit_nop()?;
                    pw.emit_host_semaphore_release(0, &fence)?;
                    pw.words_written()
                };
                if emitted == 0 {
                    return Err(WorkloadError::ByteMismatch);
                }
                let dma_va = pb_gpu_va + 2048;
                let burst = pb_words.get(..emitted).ok_or(WorkloadError::ByteMismatch)?;
                run.sim.write_pushbuffer_words(dma_va, burst)?;
                submit_dma_va = dma_va;
                submit_dma_bytes = (emitted as u32) * 4;
            }
        }
    }
    *done += 1;

    // -- Stage 5: GPFIFO submit --------------------------------------------
    check_fault(fault_at, WorkloadStage::GpfifoSubmit)?;
    let chid = run.ring_cfg_chid();
    {
        let mut submit_plan = SubmitPlan::empty();
        run.ring
            .submit_dma(submit_dma_va, submit_dma_bytes, FENCE_ID, &mut submit_plan)?;
        run.sched.note_submitted(0, FENCE_ID)?;
        run.sim.apply_submit_plan(chid, &ring_cfg, &submit_plan)?;
    }
    *done += 1;

    // -- Stage 6: fake-GPU step + poll/retire + byte verification ----------
    check_fault(fault_at, WorkloadStage::GpuStep)?;
    {
        let step_report = run.sim.step(8)?;
        if step_report.gp_entries_executed == 0 {
            return Err(WorkloadError::ByteMismatch);
        }
        report.gp_entries_executed = step_report.gp_entries_executed;
        let mut notifies = NotificationList::empty();
        let (observed, retired) = run.sim.poll_and_retire_channel(
            chid,
            &mut run.owned.sched,
            &mut run.owned.ring,
            &mut notifies,
        )?;
        if observed != FENCE_ID || retired == 0 {
            return Err(WorkloadError::ByteMismatch);
        }
        let expect_dma_completed = DmaInterruptNotify::DmaCompleted {
            node_ordinal: ring_cfg.node_ordinal,
            engine_ordinal: ring_cfg.engine_ordinal,
            fence_id: FENCE_ID,
        };
        if !notifies.as_slice().contains(&expect_dma_completed) {
            return Err(WorkloadError::IrqMismatch);
        }
        report.fence_id = FENCE_ID;
        // Byte-exact copy verification wherever the submit carried an
        // arch-correct Copy Engine transfer (GSP Ampere plus Ver2/Ver3
        // pre-GSP/GSP paths with verified copy classes).
        let arch = path.arch().ok_or(WorkloadError::ByteMismatch)?;
        let verify_bytes = matches!(submit_kind_for_arch(arch), SubmitKind::CeTransfer);
        if verify_bytes {
            for i in 0..UPLOAD_BYTES {
                let want = ((i * 7) & 0xff) as u8;
                let got = run
                    .sim
                    .read_phys_u8(VRAM_BASE_PA + run.upload_offset + i, false)?;
                if got != want {
                    return Err(WorkloadError::ByteMismatch);
                }
            }
            // Fill-pattern verification.
            for i in (0..UPLOAD_BYTES).step_by(4) {
                let got = run
                    .sim
                    .read_phys_u32(VRAM_BASE_PA + FILL_VRAM_OFF + i, false)?;
                if got != FILL_PATTERN {
                    return Err(WorkloadError::ByteMismatch);
                }
            }
            report.bytes_copied = UPLOAD_BYTES;
            report.fill_verified = true;
            report.transfer_verified = true;
        }
    }
    *done += 1;

    // -- Stage 7: IRQ demux (fence interrupt -> DPC ring) -------------------
    check_fault(fault_at, WorkloadStage::IrqDispatch)?;
    {
        let snapshot = IrqSnapshot {
            nonstall_mask: 0x1,
            node_ordinal: ring_cfg.node_ordinal,
            engine_ordinal: ring_cfg.engine_ordinal,
            fence_id: FENCE_ID,
            ..IrqSnapshot::empty()
        };
        let (claim, _, _) = classify(&snapshot);
        if claim != crate::gpu::irq_demux_model::IrqClaim::Claimed {
            return Err(WorkloadError::IrqMismatch);
        }
        let outcome = run.irq.enqueue_from_isr(&snapshot);
        if outcome.enqueued != 1 {
            return Err(WorkloadError::IrqMismatch);
        }
        match run.irq.dequeue_dpc() {
            Some(IrqWorkEvent::NonstallNotify { fence_id, .. }) if fence_id == FENCE_ID => {
                report.irq_dpc_events = 1;
            }
            _ => return Err(WorkloadError::IrqMismatch),
        }
    }
    *done += 1;

    // -- Stage 8: hardware-queue monitored-fence signal ---------------------
    check_fault(fault_at, WorkloadStage::HwQueueSignal)?;
    {
        let ctx = run
            .hw
            .create_context(ring_cfg.node_ordinal, ring_cfg.engine_ordinal)?;
        let q = run.hw.create_queue(
            ctx,
            ring_cfg.node_ordinal,
            ring_cfg.engine_ordinal,
            PriorityBand::Normal,
            HW_FENCE_GPU_VA,
            HW_FENCE_CPU_VA,
        )?;
        run.hw_context = ctx;
        run.hw_queue = q;
        run.hw_live = true;
        report.hw_queue_handle = q;
        run.hw.signal_monitored_fence(q, 512, FENCE_ID)?;
        let mut out = crate::gpu::hw_queue_model::HwNotificationList::empty();
        let summary = run.hw.poll_queue_completion(q, FENCE_ID, 1, &mut out)?;
        if !summary.advanced {
            return Err(WorkloadError::IrqMismatch);
        }
    }
    *done += 1;

    // -- Stage 9: upload-path SG validation (host/IOMMU staging) -----------
    check_fault(fault_at, WorkloadStage::DmaUpload)?;
    {
        let mut sg = ScatterGatherList::empty();
        let mask = DmaMask::from_bits(48)?;
        sg.push(
            SYSMEM_BASE_PA + UPLOAD_SYS_OFF,
            UPLOAD_BYTES,
            crate::gpu::chip_arch::ArchFamily::Ampere,
            true,
            mask,
        )?;
        let mut spans = [CoalescedSpan::new(0, PAGE_SIZE_4K, PageSize::K4); MAX_COALESCED_SPANS];
        let n = coalesce_sg_runs(&sg, &mut spans)?;
        if n == 0 {
            return Err(WorkloadError::ByteMismatch);
        }
        let mut writes = [EntryWrite {
            offset: 0,
            value: 0,
        }; 64];
        let mapped = map_sg_into_gmmu(
            &mut run.staging,
            STAGE_VA,
            spans.get(..n).ok_or(WorkloadError::ByteMismatch)?,
            true,
            &mut writes,
        )?;
        // Staging translation must agree with the GPU-side mapping: the same
        // source page resolves to the same physical address.
        let (pa, _) = lookup_sg_va(&run.staging, STAGE_VA)?;
        if pa != SYSMEM_BASE_PA + UPLOAD_SYS_OFF {
            return Err(WorkloadError::ByteMismatch);
        }
        run.staging_span_count = n;
        for (i, s) in spans
            .get(..n)
            .ok_or(WorkloadError::ByteMismatch)?
            .iter()
            .enumerate()
        {
            if let Some(slot) = run.staging_spans.get_mut(i) {
                *slot = *s;
            }
        }
        run.staging_mapped = true;
        report.dma_spans = mapped.span_count;
    }
    *done += 1;

    // -- Complete: deterministic reverse teardown ---------------------------
    {
        // Drain DPC leftovers (none expected after stage 7).
        while run.irq.dequeue_dpc().is_some() {}
        // Hardware queue + context.
        if run.hw_live {
            let (q, c) = (run.hw_queue, run.hw_context);
            run.hw.destroy_queue(q)?;
            run.hw.destroy_context(c)?;
            run.hw_live = false;
        }
        // RM channel teardown (GSP path only; the pre-GSP plan is pure
        // descriptors, so only the sim registration is released there).
        if run.use_gsp {
            let mut td = TeardownPlan::empty();
            run.owned.bringup.build_teardown(&mut td)?;
            run.owned.gsp.execute_teardown(&td)?;
        }
        run.sim.unregister_channel(chid)?;
        run.channel_live = false;
        // GMMU unmaps (staging + sim).
        {
            let mut w = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            let spans = run
                .owned
                .staging_spans
                .get(..run.owned.staging_span_count)
                .ok_or(WorkloadError::ByteMismatch)?;
            unmap_sg_spans(&mut run.staging, STAGE_VA, spans, &mut w)?;
            run.staging_mapped = false;
        }
        if run.v1_mapped {
            let mut vw = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            run.v1.unmap_range(
                UPLOAD_VA,
                UPLOAD_BYTES,
                crate::gpu::gmmu_v1_model::V1PageSize::K4,
                &mut vw,
            )?;
            run.v1_mapped = false;
        }
        if run.v3_mapped {
            let mut vw = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            run.v3.unmap_range(
                UPLOAD_VA,
                UPLOAD_BYTES,
                crate::gpu::gmmu_v3_model::V3PageSize::K4,
                &mut vw,
            )?;
            run.v3_mapped = false;
        }
        if run.sim_upload_mapped {
            let mut uw = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            run.sim
                .unmap_va(UPLOAD_VA, UPLOAD_BYTES, PageSize::K4, &mut uw)?;
            run.sim_upload_mapped = false;
        }
        {
            let mut w = [EntryWrite {
                offset: 0,
                value: 0,
            }; 64];
            for k in (0..run.mapped_len).rev() {
                let (va, size, ps) = run
                    .mapped
                    .get(k)
                    .copied()
                    .ok_or(WorkloadError::ByteMismatch)?;
                run.sim.unmap_va(va, size, ps, &mut w)?;
            }
            run.mapped_len = 0;
        }
        // Allocations.
        run.vidmm.free(UPLOAD_ALLOC_ID)?;
        run.vidmm_alloc = false;
        if let Some(h) = run.phys_handle {
            if let Some(seg) = run.phys.segment_mut(PhysicalSegmentKind::VramVisible) {
                seg.free(h)?;
            }
            run.phys_handle = None;
        }
    }
    Ok(())
}
