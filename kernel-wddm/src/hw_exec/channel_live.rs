use super::layout::{
    CLASS_BLACKWELL_B, CLASS_BLACKWELL_CHANNEL_GPFIFO_B, CLASS_BLACKWELL_COMPUTE_B,
    CLASS_BLACKWELL_DMA_COPY_B, CLASS_FERMI_TWOD_A, CLASS_KEPLER_CHANNEL_GROUP_A,
    CLASS_KEPLER_INLINE_TO_MEMORY_B, CTRL_CHAN_GET_WORK_SUBMIT_TOKEN, CTRL_CHAN_GPFIFO_SCHEDULE,
    CTRL_TSG_GPFIFO_SCHEDULE, ENGINE_COPY0, ENGINE_GR0, GPFIFO_ENTRIES, GPFIFO_RING_BYTES,
    KMD_PD2_INDEX, KMD_VA_BASE, MAX_HW_CHANNELS, MAX_HW_VASPACES,
};
use super::mmu::{flush_tlb_gb202, write_mem_desc, zero_slice};
use super::types::HwExecManager;
use crate::dma::{DmaAllocation, DEFAULT_DMA_MAX_PHYS};
use crate::gsp_session::GspRuntimeSession;
use crate::klog;
use crate::pci::MappedBar0;
use core::ptr;
use core::sync::atomic::{fence, Ordering};
use nv_win_abi::NvStatus;
use nv_win_core::channels::{GpEntry, HostFormat};
use nv_win_core::gpu::MmioAccess;
use nv_win_core::mmu::{encode_pde_v3, Aperture};

impl HwExecManager {
    /// Ensures WDDM context `context_handle` (`node_ordinal`) has a live scheduled Blackwell hardware channel.
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub unsafe fn ensure_channel_live(
        &mut self,
        gsp: &mut GspRuntimeSession,
        bar0: &mut MappedBar0,
        context_handle: u32,
        node_ordinal: u32,
        va_idx: usize,
    ) -> Option<usize> {
        if !gsp.ready || context_handle == 0 || va_idx >= MAX_HW_VASPACES {
            return None;
        }
        for i in 0..MAX_HW_CHANNELS {
            if self.channels[i].in_use && self.channels[i].context_handle == context_handle {
                return if self.channels[i].ready {
                    Some(i)
                } else {
                    None
                };
            }
        }
        let mut slot = None;
        for i in 0..MAX_HW_CHANNELS {
            if !self.channels[i].in_use {
                slot = Some(i);
                break;
            }
        }
        let ch_idx = slot?;
        let va_h = self.vaspaces[va_idx].gsp_vaspace_handle;
        if va_h == 0 {
            return None;
        }

        // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
        let instance_dma = unsafe { DmaAllocation::alloc_coherent(0x1000, DEFAULT_DMA_MAX_PHYS)? };
        // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
        let userd_dma = unsafe { DmaAllocation::alloc_coherent(0x1000, DEFAULT_DMA_MAX_PHYS)? };
        // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
        let mthdbuf_dma = unsafe { DmaAllocation::alloc_coherent(0x1_0000, DEFAULT_DMA_MAX_PHYS)? };
        // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
        let err_notif_dma = unsafe { DmaAllocation::alloc_coherent(0x1000, DEFAULT_DMA_MAX_PHYS)? };
        let gpfifo_dma =
            // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
            unsafe { DmaAllocation::alloc_coherent(GPFIFO_RING_BYTES, DEFAULT_DMA_MAX_PHYS)? };
        // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
        let fence_pb_dma = unsafe { DmaAllocation::alloc_coherent(0x1000, DEFAULT_DMA_MAX_PHYS)? };
        // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
        let sem_dma = unsafe { DmaAllocation::alloc_coherent(0x1000, DEFAULT_DMA_MAX_PHYS)? };

        let ch_va_base = KMD_VA_BASE + (ch_idx as u64) * 0x2_0000;
        let gpfifo_va = ch_va_base;
        let fence_pb_va = ch_va_base + 0x1_0000;
        let sem_va = ch_va_base + 0x1_1000;

        self.map_kmd_pages(va_idx, gpfifo_va, gpfifo_dma.phys_addr(), 16);
        self.map_kmd_pages(va_idx, fence_pb_va, fence_pb_dma.phys_addr(), 1);
        self.map_kmd_pages(va_idx, sem_va, sem_dma.phys_addr(), 1);
        let rpd2 = self.vaspaces[va_idx].root_pd2_pa;
        if rpd2 != 0 {
            if let Some(ref kmd_pd1) = self.vaspaces[va_idx].kmd_pd1_dma {
                if let Ok(pde) = encode_pde_v3(kmd_pd1.phys_addr(), Aperture::SystemCoherent, false)
                {
                    // SAFETY: entered only after ensure_channel_live validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                    let rp = unsafe {
                        crate::nt::MmMapIoSpaceEx(rpd2, 0x1000, crate::nt::PAGE_READWRITE)
                    };
                    if !rp.is_null() {
                        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                        unsafe { ptr::write_volatile(rp.cast::<u64>().add(KMD_PD2_INDEX), pde) };
                        // SAFETY: mapping was created by the matching MmMapIoSpaceEx and is unmapped exactly once here
                        unsafe { crate::nt::MmUnmapIoSpace(rp, 0x1000) };
                        fence(Ordering::SeqCst);
                    }
                }
            }
        }

        let client = gsp.static_info.internal_client;
        let device = gsp.static_info.internal_device;
        let engine_type = if node_ordinal == 1 || node_ordinal == 2 {
            ENGINE_COPY0
        } else {
            ENGINE_GR0
        };

        // 1. Allocate TSG (KEPLER_CHANNEL_GROUP_A 0xa06c, 0x20 B).
        let tsg_h = self.alloc_rm_handle();
        zero_slice(&mut self.rpc_buf[..0x20]);
        self.rpc_buf[0x08..0x0c].copy_from_slice(&va_h.to_le_bytes());
        self.rpc_buf[0x0c..0x10].copy_from_slice(&engine_type.to_le_bytes());
        let res_tsg = gsp.forward_rm_alloc_live(
            bar0,
            client,
            device,
            tsg_h,
            CLASS_KEPLER_CHANNEL_GROUP_A,
            &mut self.rpc_buf[..0x20],
        );
        let st_tsg = match res_tsg {
            Ok(s) => s.0,
            Err(e) => e.0,
        };
        klog::record(
            b"HwTsg",
            u64::from(context_handle),
            u64::from(engine_type),
            u64::from(tsg_h),
            u64::from(st_tsg),
        );
        if !matches!(res_tsg, Ok(NvStatus::OK)) {
            return None;
        }

        // 2. Allocate Channel (BLACKWELL_CHANNEL_GPFIFO_B 0xca6f, 0x178 B) under TSG.
        let chan_h = self.alloc_rm_handle();
        zero_slice(&mut self.rpc_buf[..0x178]);
        self.rpc_buf[0x08..0x10].copy_from_slice(&gpfifo_va.to_le_bytes());
        self.rpc_buf[0x10..0x14].copy_from_slice(&GPFIFO_ENTRIES.to_le_bytes());
        self.rpc_buf[0x88..0x8c].copy_from_slice(&engine_type.to_le_bytes());
        // Physical memory descriptors for GSP-RM client mode
        write_mem_desc(&mut self.rpc_buf, 0x98, instance_dma.phys_addr(), 0x1000);
        write_mem_desc(&mut self.rpc_buf, 0xb0, userd_dma.phys_addr(), 0x200);
        write_mem_desc(&mut self.rpc_buf, 0xc8, instance_dma.phys_addr(), 0x200);
        write_mem_desc(&mut self.rpc_buf, 0xe0, mthdbuf_dma.phys_addr(), 0x1_0000);
        // internalFlags = PRIVILEGE_KERNEL(2) | ERROR_NOTIFIER_NONE(1<<2) | ECC_NONE(1<<4) = 0x16
        self.rpc_buf[0xfc..0x100].copy_from_slice(&0x16u32.to_le_bytes());

        let res_ch = gsp.forward_rm_alloc_live(
            bar0,
            client,
            tsg_h,
            chan_h,
            CLASS_BLACKWELL_CHANNEL_GPFIFO_B,
            &mut self.rpc_buf[..0x178],
        );
        let st_ch = match res_ch {
            Ok(s) => s.0,
            Err(e) => e.0,
        };
        let cid = nv_win_abi::rpc_reply::parse_channel_create_id(&self.rpc_buf);
        klog::record(
            b"HwCh",
            u64::from(context_handle),
            u64::from(chan_h),
            u64::from(cid),
            u64::from(st_ch),
        );
        if !matches!(res_ch, Ok(NvStatus::OK)) {
            let _ = gsp.forward_rm_free_live(bar0, client, device, tsg_h);
            return None;
        }

        // 3. Allocate engine class objects on the channel.
        let mut compute_h = 0u32;
        let mut gr3d_h = 0u32;
        let mut i2m_h = 0u32;
        let mut twod_h = 0u32;
        let mut copy_h = 0u32;
        let mut main_ctx_dma: Option<DmaAllocation> = None;
        let mut patch_ctx_dma: Option<DmaAllocation> = None;
        let mut main_ctx_va: u64 = 0;
        let mut patch_ctx_va: u64 = 0;
        let mut num_siblings: u8 = 0;
        if node_ordinal == 0 || node_ordinal == 3 {
            let h_cmp = self.alloc_rm_handle();
            zero_slice(&mut self.rpc_buf[..0x10]);
            self.rpc_buf[0x00..0x04].copy_from_slice(&2u32.to_le_bytes()); // version = 2
            self.rpc_buf[0x08..0x0c].copy_from_slice(&16u32.to_le_bytes());
            let r_cmp = gsp.forward_rm_alloc_live(
                bar0,
                client,
                chan_h,
                h_cmp,
                CLASS_BLACKWELL_COMPUTE_B,
                &mut self.rpc_buf[..0x10],
            );
            let s_cmp = match r_cmp {
                Ok(s) => s.0,
                Err(e) => e.0,
            };
            if matches!(r_cmp, Ok(NvStatus::OK)) {
                compute_h = h_cmp;
            }

            let h_3d = self.alloc_rm_handle();
            zero_slice(&mut self.rpc_buf[..0x10]);
            self.rpc_buf[0x00..0x04].copy_from_slice(&2u32.to_le_bytes()); // version = 2
            self.rpc_buf[0x08..0x0c].copy_from_slice(&16u32.to_le_bytes());
            let r_3d = gsp.forward_rm_alloc_live(
                bar0,
                client,
                chan_h,
                h_3d,
                CLASS_BLACKWELL_B,
                &mut self.rpc_buf[..0x10],
            );
            let s_3d = match r_3d {
                Ok(s) => s.0,
                Err(e) => e.0,
            };
            if matches!(r_3d, Ok(NvStatus::OK)) {
                gr3d_h = h_3d;
            }

            let h_i2m = self.alloc_rm_handle();
            let r_i2m = gsp.forward_rm_alloc_live(
                bar0,
                client,
                chan_h,
                h_i2m,
                CLASS_KEPLER_INLINE_TO_MEMORY_B,
                &mut [],
            );
            let s_i2m = match r_i2m {
                Ok(s) => s.0,
                Err(e) => e.0,
            };
            if matches!(r_i2m, Ok(NvStatus::OK)) {
                i2m_h = h_i2m;
            }

            let h_2d = self.alloc_rm_handle();
            let r_2d =
                gsp.forward_rm_alloc_live(bar0, client, chan_h, h_2d, CLASS_FERMI_TWOD_A, &mut []);
            let s_2d = match r_2d {
                Ok(s) => s.0,
                Err(e) => e.0,
            };
            if matches!(r_2d, Ok(NvStatus::OK)) {
                twod_h = h_2d;
            }

            // Do NOT allocate ENGINE_COPY0 (async CE runlist) on a GR0 channel:
            // sending SET_OBJECT(subch 4, 0xcab5) on GR0 runlist causes Xid 32!
            klog::record(
                b"HwEng",
                u64::from(chan_h),
                (u64::from(s_cmp) << 16) | u64::from(s_3d & 0xffff),
                (u64::from(s_i2m) << 16) | u64::from(s_2d & 0xffff),
                0,
            );

            // Promote GR0 context buffers (GB202 bClientRmAllocatedCtxBuffer = NV_TRUE) before scheduling!
            // SAFETY: entered only after ensure_channel_live validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
            let (m_dma, p_dma, m_va, p_va) = unsafe {
                self.promote_gr_channel_ctx(gsp, bar0, va_idx, ch_idx, chan_h, &instance_dma)
            };
            main_ctx_dma = m_dma;
            patch_ctx_dma = p_dma;
            main_ctx_va = m_va;
            patch_ctx_va = p_va;
            // Allocate 7 sibling GR0 channels inside the same TSG BEFORE CTRL_TSG_GPFIFO_SCHEDULE!
            // SAFETY: entered only after ensure_channel_live validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
            num_siblings = unsafe {
                self.alloc_gr0_siblings(gsp, bar0, va_idx, ch_idx, tsg_h, main_ctx_va, patch_ctx_va)
            };
        } else {
            let h_ce = self.alloc_rm_handle();
            zero_slice(&mut self.rpc_buf[..0x08]);
            // NVB0B5_ALLOCATION_PARAMETERS: version=1, engineType=COPY0(9)
            self.rpc_buf[0x00..0x04].copy_from_slice(&1u32.to_le_bytes());
            self.rpc_buf[0x04..0x08].copy_from_slice(&ENGINE_COPY0.to_le_bytes());
            let r_ce = gsp.forward_rm_alloc_live(
                bar0,
                client,
                chan_h,
                h_ce,
                CLASS_BLACKWELL_DMA_COPY_B,
                &mut self.rpc_buf[..0x08],
            );
            let s_ce = match r_ce {
                Ok(s) => s.0,
                Err(e) => e.0,
            };
            if matches!(r_ce, Ok(NvStatus::OK)) {
                copy_h = h_ce;
            }
            klog::record(b"HwEng", u64::from(chan_h), 0, 0, u64::from(s_ce));
        }

        // 4. Schedule TSG & Channel (`bEnable = 1`).
        self.rpc_buf[0] = 1;
        self.rpc_buf[1] = 0;
        self.rpc_buf[2] = 0;
        let r_stsg = gsp.forward_rm_control_obj_live(
            bar0,
            client,
            tsg_h,
            CTRL_TSG_GPFIFO_SCHEDULE,
            &mut self.rpc_buf[..3],
        );
        self.rpc_buf[0] = 1;
        self.rpc_buf[1] = 0;
        self.rpc_buf[2] = 0;
        let r_sch = gsp.forward_rm_control_obj_live(
            bar0,
            client,
            chan_h,
            CTRL_CHAN_GPFIFO_SCHEDULE,
            &mut self.rpc_buf[..3],
        );
        let s_stsg = match r_stsg {
            Ok(s) => s.0,
            Err(e) => e.0,
        };
        let s_sch = match r_sch {
            Ok(s) => s.0,
            Err(e) => e.0,
        };

        // 5. Query work submit token (`NVC36F_CTRL_CMD_GPFIFO_GET_WORK_SUBMIT_TOKEN = 0xc36f_0108`).
        zero_slice(&mut self.rpc_buf[..4]);
        let r_tok = gsp.forward_rm_control_obj_live(
            bar0,
            client,
            chan_h,
            CTRL_CHAN_GET_WORK_SUBMIT_TOKEN,
            &mut self.rpc_buf[..4],
        );
        let s_tok = match r_tok {
            Ok(s) => s.0,
            Err(e) => e.0,
        };
        let work_submit_token = nv_win_abi::rpc_reply::parse_work_submit_token(&self.rpc_buf);
        klog::record(
            b"HwSch",
            u64::from(s_stsg),
            u64::from(s_sch),
            u64::from(s_tok),
            u64::from(work_submit_token),
        );
        // Inspect what GSP-RM wrote into instance_dma (RAMFC + NV_RAMIN_PAGE_DIR_BASE at +0x200)
        // and check BAR1 mode register (NV_PBUS_BAR1_BLOCK = 0x1704).
        let inst_p = instance_dma.as_ptr().cast::<u32>();
        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
        let i0 = unsafe { ptr::read_volatile(inst_p.add(0x48 / 4)) };
        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
        let i1 = unsafe { ptr::read_volatile(inst_p.add(0x4c / 4)) };
        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
        let pdb_lo = unsafe { ptr::read_volatile(inst_p.add(0x200 / 4)) };
        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
        let pdb_hi = unsafe { ptr::read_volatile(inst_p.add(0x204 / 4)) };
        klog::record(
            b"HwInst",
            u64::from(i0),
            u64::from(i1),
            u64::from(pdb_lo),
            u64::from(pdb_hi),
        );
        klog::record(
            b"Bar1Blk",
            u64::from(bar0.read32(0x0000_1704)),
            u64::from(bar0.read32(0x0000_1714)),
            // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
            u64::from(unsafe { ptr::read_volatile(inst_p.add(0x00)) }),
            // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
            u64::from(unsafe { ptr::read_volatile(inst_p.add(0x50 / 4)) }),
        );

        let ch = &mut self.channels[ch_idx];
        ch.in_use = true;
        ch.ready = work_submit_token != 0
            && (matches!(r_tok, Ok(NvStatus::OK)) || matches!(r_tok, Ok(NvStatus(0x40))));
        ch.context_handle = context_handle;
        ch.node_ordinal = node_ordinal;
        ch.vaspace_idx = va_idx;
        ch.tsg_handle = tsg_h;
        ch.chan_handle = chan_h;
        ch.compute_handle = compute_h;
        ch.gr3d_handle = gr3d_h;
        ch.i2m_handle = i2m_h;
        ch.twod_handle = twod_h;
        ch.copy_handle = copy_h;
        ch.work_submit_token = work_submit_token;
        ch.cid = cid;
        ch.gp_put = 0;
        ch.gpfifo_va = gpfifo_va;
        ch.fence_pb_va = fence_pb_va;
        ch.sem_va = sem_va;
        ch.main_ctx_va = main_ctx_va;
        ch.patch_ctx_va = patch_ctx_va;
        ch.pb0_ring_base = 0;
        ch.num_siblings = num_siblings;
        ch.pending_sib_mask.store(0, Ordering::Release);
        ch.instance_dma = Some(instance_dma);
        ch.userd_dma = Some(userd_dma);
        ch.mthdbuf_dma = Some(mthdbuf_dma);
        ch.err_notif_dma = Some(err_notif_dma);
        ch.gpfifo_dma = Some(gpfifo_dma);
        ch.fence_pb_dma = Some(fence_pb_dma);
        ch.sem_dma = Some(sem_dma);
        ch.main_ctx_dma = main_ctx_dma;
        ch.patch_ctx_dma = patch_ctx_dma;

        if ch.ready {
            // Pre-bind standard NVIDIA WDDM subchannels via SET_OBJECT (method 0x0000) in the
            // reserved init slot of fence_pb_dma (+0xF80, 128 B), then run the 0x55aa WFI self-test.
            // Windows nvcuda64.dll assumes subchannels are pre-bound by KMD:
            //   subch 0 = 3D (0xce97), subch 1 = COMPUTE (0xcec0), subch 2 = I2M (0xa140),
            //   subch 3 = 2D (0x902d), subch 4 = COPY (0xcab5).
            let mut init_gp = [0u64; 1];
            let mut init_cnt = 0usize;
            if let Some(ref mut fpb) = self.channels[ch_idx].fence_pb_dma {
                const INIT_OFF: usize = 0xF80;
                // SAFETY: offset is modulo/constant-bounded (slot_off/INIT_OFF) inside the fence pushbuffer allocation
                let p = unsafe { fpb.as_mut_ptr().add(INIT_OFF).cast::<u32>() };
                let mut nw = 0usize;
                let mut push_set_obj = |subch: u32, class_id: u32| {
                    let hdr = 0x2001_0000u32 | ((subch & 7) << 13);
                    // SAFETY: entered only after ensure_channel_live validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                    unsafe {
                        ptr::write_volatile(p.add(nw), hdr);
                        ptr::write_volatile(p.add(nw + 1), class_id);
                    }
                    nw += 2;
                };
                if self.channels[ch_idx].gr3d_handle != 0 {
                    push_set_obj(0, CLASS_BLACKWELL_B);
                }
                if self.channels[ch_idx].compute_handle != 0 {
                    push_set_obj(1, CLASS_BLACKWELL_COMPUTE_B);
                }
                if self.channels[ch_idx].i2m_handle != 0 {
                    push_set_obj(2, CLASS_KEPLER_INLINE_TO_MEMORY_B);
                }
                if self.channels[ch_idx].twod_handle != 0 {
                    push_set_obj(3, CLASS_FERMI_TWOD_A);
                }
                if self.channels[ch_idx].copy_handle != 0 {
                    push_set_obj(4, CLASS_BLACKWELL_DMA_COPY_B);
                }
                if nw > 0 {
                    fence(Ordering::SeqCst);
                    let init_va = self.channels[ch_idx].fence_pb_va + (INIT_OFF as u64);
                    if let Ok(gp) = GpEntry::encode(
                        HostFormat::Hopper { segment_base: 0 },
                        init_va,
                        (nw * 4) as u32,
                        false,
                    ) {
                        init_gp[0] = gp.0;
                        init_cnt = 1;
                    }
                }
            }
            flush_tlb_gb202(bar0);
            // SAFETY: entered only after ensure_channel_live validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
            let (sv, gg, el) = unsafe {
                self.submit_and_wait(bar0, ch_idx, &init_gp[..init_cnt], 0x55aa, 100_000)
            };
            klog::record(
                b"HwSelf",
                sv,
                u64::from(gg),
                el,
                u64::from(self.channels[ch_idx].gp_put),
            );
            gsp.drain_events_to_klog(bar0);
            // Reset sem_dma back to 0 so user fence_id=1 waits properly, and publish sem_cpu_va for async poller.
            if let Some(ref mut sem) = self.channels[ch_idx].sem_dma {
                let p = sem.as_mut_ptr();
                // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                unsafe { ptr::write_volatile(p.cast::<u64>(), 0) };
                fence(Ordering::SeqCst);
                self.channels[ch_idx]
                    .submitted_fence
                    .store(0, Ordering::Release);
                self.channels[ch_idx]
                    .notified_fence
                    .store(0, Ordering::Release);
                self.channels[ch_idx]
                    .pending_sib_mask
                    .store(0, Ordering::Release);
                self.channels[ch_idx]
                    .hung_logged
                    .store(0, Ordering::Release);
                self.channels[ch_idx]
                    .sem_cpu_va
                    .store(p as u64, Ordering::Release);
            }
            if num_siblings > 0 {
                // SAFETY: entered only after ensure_channel_live validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                unsafe {
                    self.schedule_and_init_gr0_siblings(gsp, bar0, ch_idx, num_siblings);
                }
            }
            Some(ch_idx)
        } else {
            None
        }
    }
}
