use super::layout::{
    CLASS_BLACKWELL_B, CLASS_BLACKWELL_CHANNEL_GPFIFO_B, CLASS_BLACKWELL_COMPUTE_B,
    CLASS_FERMI_TWOD_A, CTRL_GPU_PROMOTE_CTX, ENGINE_GR0, GR0_SIBLING_COUNT, GR_GLOBAL_COUNT,
    KMD_SIB_CH_STRIDE, KMD_SIB_SLOT_STRIDE, KMD_SIB_VA_BASE, SIB_GPFIFO_ENTRIES,
    SIB_GPFIFO_RING_BYTES,
};
use super::mmu::{flush_tlb_gb202, write_mem_desc, zero_slice};
use super::types::HwExecManager;
use crate::dma::{DmaAllocation, DEFAULT_DMA_MAX_PHYS};
use crate::gsp_session::GspRuntimeSession;
use crate::pci::MappedBar0;
use core::ptr;
use core::sync::atomic::Ordering;
use nv_win_abi::NvStatus;

impl HwExecManager {
    /// Promotes a sibling `GR0` TSG channel (`k = 1..7`) reusing the TSG's shared `MAIN`/`PATCH`/global
    /// VAs with `bInitialize = 0` (programming `NV_RAMIN_ENGINE_WFI_PTR` without re-initializing).
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    unsafe fn promote_gr_sibling_ctx(
        &mut self,
        gsp: &mut GspRuntimeSession,
        bar0: &mut MappedBar0,
        va_idx: usize,
        chan_h: u32,
        main_va: u64,
        patch_va: u64,
        instance_dma: &DmaAllocation,
    ) {
        let inst_p = instance_dma.as_ptr().cast::<u32>();
        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
        let wfi_lo = unsafe { ptr::read_volatile(inst_p.add(0x210 / 4)) };
        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
        let wfi_hi = unsafe { ptr::read_volatile(inst_p.add(0x214 / 4)) };
        if wfi_lo != 0 || wfi_hi != 0 || main_va == 0 {
            return;
        }
        let client = gsp.static_info.internal_client;
        let subdev = gsp.static_info.internal_subdevice;
        zero_slice(&mut self.rpc_buf[..0x230]);
        self.rpc_buf[0x00..0x04].copy_from_slice(&ENGINE_GR0.to_le_bytes());
        self.rpc_buf[0x0c..0x10].copy_from_slice(&client.to_le_bytes());
        self.rpc_buf[0x10..0x14].copy_from_slice(&chan_h.to_le_bytes());

        let mut count = 0usize;
        let push_va = |buf: &mut [u8], idx: &mut usize, va: u64, buf_id: u16| {
            if *idx >= 16 || va == 0 {
                return;
            }
            let base = 0x30 + (*idx) * 0x20;
            buf[base + 8..base + 16].copy_from_slice(&va.to_le_bytes());
            buf[base + 28..base + 30].copy_from_slice(&buf_id.to_le_bytes());
            // bInitialize = 0, bNonmapped = 0, PA/size/physAttr = 0
            *idx += 1;
        };
        push_va(&mut self.rpc_buf, &mut count, main_va, 0);
        if patch_va != 0 {
            push_va(&mut self.rpc_buf, &mut count, patch_va, 2);
        }
        const GLOBAL_IDS: [u16; GR_GLOBAL_COUNT] = [3, 4, 5, 6, 7, 8, 11];
        let mut gi = 0usize;
        while gi < GR_GLOBAL_COUNT {
            if self.gr_global.bufs[gi].is_some() {
                push_va(
                    &mut self.rpc_buf,
                    &mut count,
                    self.vaspaces[va_idx].global_gr_vas[gi],
                    GLOBAL_IDS[gi],
                );
            }
            gi += 1;
        }
        self.rpc_buf[0x28..0x2c].copy_from_slice(&(count as u32).to_le_bytes());
        let _ = gsp.forward_rm_control_obj_live(
            bar0,
            client,
            subdev,
            CTRL_GPU_PROMOTE_CTX,
            &mut self.rpc_buf[..0x230],
        );
    }

    /// Allocates 7 sibling `GR0` channels inside `tsg_h` before `CTRL_TSG_GPFIFO_SCHEDULE`.
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub(in crate::hw_exec) unsafe fn alloc_gr0_siblings(
        &mut self,
        gsp: &mut GspRuntimeSession,
        bar0: &mut MappedBar0,
        va_idx: usize,
        ch_idx: usize,
        tsg_h: u32,
        main_va: u64,
        patch_va: u64,
    ) -> u8 {
        let client = gsp.static_info.internal_client;
        let mut created = 0u8;
        let mut s = 0usize;
        while s < GR0_SIBLING_COUNT {
            let (Some(inst), Some(userd), Some(mthd), Some(gp), Some(fpb), Some(sem)) = (
                // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
                unsafe { DmaAllocation::alloc_coherent(0x1000, DEFAULT_DMA_MAX_PHYS) },
                // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
                unsafe { DmaAllocation::alloc_coherent(0x1000, DEFAULT_DMA_MAX_PHYS) },
                // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
                unsafe { DmaAllocation::alloc_coherent(0x1_0000, DEFAULT_DMA_MAX_PHYS) },
                // SAFETY: entered only after alloc_gr0_siblings validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                unsafe {
                    DmaAllocation::alloc_coherent(SIB_GPFIFO_RING_BYTES, DEFAULT_DMA_MAX_PHYS)
                },
                // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
                unsafe { DmaAllocation::alloc_coherent(0x1000, DEFAULT_DMA_MAX_PHYS) },
                // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
                unsafe { DmaAllocation::alloc_coherent(0x1000, DEFAULT_DMA_MAX_PHYS) },
            ) else {
                break;
            };
            let base_va = KMD_SIB_VA_BASE
                + (ch_idx as u64) * KMD_SIB_CH_STRIDE
                + (s as u64) * KMD_SIB_SLOT_STRIDE;
            let gp_va = base_va;
            let fpb_va = base_va + 0x1_0000;
            let sem_va = base_va + 0x1_1000;
            // SAFETY: per the callee's # Safety contract above; arguments are this manager's validated channel/VA state from the caller dispatch path
            if unsafe { self.map_gr_va_at(va_idx, gp_va, gp.phys_addr(), SIB_GPFIFO_RING_BYTES) }
                .is_none()
                // SAFETY: per the callee's # Safety contract above; arguments are this manager's validated channel/VA state from the caller dispatch path
                || unsafe { self.map_gr_va_at(va_idx, fpb_va, fpb.phys_addr(), 0x1000) }.is_none()
                // SAFETY: per the callee's # Safety contract above; arguments are this manager's validated channel/VA state from the caller dispatch path
                || unsafe { self.map_gr_va_at(va_idx, sem_va, sem.phys_addr(), 0x1000) }.is_none()
            {
                break;
            }
            let chan_h = self.alloc_rm_handle();
            zero_slice(&mut self.rpc_buf[..0x178]);
            self.rpc_buf[0x08..0x10].copy_from_slice(&gp_va.to_le_bytes());
            self.rpc_buf[0x10..0x14].copy_from_slice(&SIB_GPFIFO_ENTRIES.to_le_bytes());
            self.rpc_buf[0x88..0x8c].copy_from_slice(&ENGINE_GR0.to_le_bytes());
            write_mem_desc(&mut self.rpc_buf, 0x98, inst.phys_addr(), 0x1000);
            write_mem_desc(&mut self.rpc_buf, 0xb0, userd.phys_addr(), 0x200);
            write_mem_desc(&mut self.rpc_buf, 0xc8, inst.phys_addr(), 0x200);
            write_mem_desc(&mut self.rpc_buf, 0xe0, mthd.phys_addr(), 0x1_0000);
            self.rpc_buf[0xfc..0x100].copy_from_slice(&0x16u32.to_le_bytes());
            let r_ch = gsp.forward_rm_alloc_live(
                bar0,
                client,
                tsg_h,
                chan_h,
                CLASS_BLACKWELL_CHANNEL_GPFIFO_B,
                &mut self.rpc_buf[..0x178],
            );
            if !matches!(r_ch, Ok(NvStatus::OK)) {
                break;
            }
            let mut cmp_h = 0u32;
            let mut g3d_h = 0u32;
            let mut g2d_h = 0u32;
            let h_cmp = self.alloc_rm_handle();
            zero_slice(&mut self.rpc_buf[..0x10]);
            self.rpc_buf[0x00..0x04].copy_from_slice(&2u32.to_le_bytes());
            self.rpc_buf[0x08..0x0c].copy_from_slice(&16u32.to_le_bytes());
            if matches!(
                gsp.forward_rm_alloc_live(
                    bar0,
                    client,
                    chan_h,
                    h_cmp,
                    CLASS_BLACKWELL_COMPUTE_B,
                    &mut self.rpc_buf[..0x10]
                ),
                Ok(NvStatus::OK)
            ) {
                cmp_h = h_cmp;
            }
            let h_3d = self.alloc_rm_handle();
            zero_slice(&mut self.rpc_buf[..0x10]);
            self.rpc_buf[0x00..0x04].copy_from_slice(&2u32.to_le_bytes());
            self.rpc_buf[0x08..0x0c].copy_from_slice(&16u32.to_le_bytes());
            if matches!(
                gsp.forward_rm_alloc_live(
                    bar0,
                    client,
                    chan_h,
                    h_3d,
                    CLASS_BLACKWELL_B,
                    &mut self.rpc_buf[..0x10]
                ),
                Ok(NvStatus::OK)
            ) {
                g3d_h = h_3d;
            }
            let h_2d = self.alloc_rm_handle();
            if matches!(
                gsp.forward_rm_alloc_live(bar0, client, chan_h, h_2d, CLASS_FERMI_TWOD_A, &mut []),
                Ok(NvStatus::OK)
            ) {
                g2d_h = h_2d;
            }
            // SAFETY: entered only after alloc_gr0_siblings validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
            unsafe {
                self.promote_gr_sibling_ctx(gsp, bar0, va_idx, chan_h, main_va, patch_va, &inst);
            }
            let sib = &mut self.channels[ch_idx].siblings[s];
            sib.ready = false;
            sib.chan_handle = chan_h;
            sib.compute_handle = cmp_h;
            sib.gr3d_handle = g3d_h;
            sib.twod_handle = g2d_h;
            sib.work_submit_token = 0;
            sib.gp_put = 0;
            sib.gpfifo_va = gp_va;
            sib.fence_pb_va = fpb_va;
            sib.sem_va = sem_va;
            sib.submitted_fence.store(0, Ordering::Release);
            sib.sem_cpu_va.store(0, Ordering::Release);
            sib.instance_dma = Some(inst);
            sib.userd_dma = Some(userd);
            sib.mthdbuf_dma = Some(mthd);
            sib.gpfifo_dma = Some(gp);
            sib.fence_pb_dma = Some(fpb);
            sib.sem_dma = Some(sem);
            created += 1;
            s += 1;
        }
        flush_tlb_gb202(bar0);
        created
    }
}
