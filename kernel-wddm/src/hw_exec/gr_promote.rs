use super::layout::{
    CTRL_GPU_PROMOTE_CTX, CTRL_GR_CTXSW_ZCULL_BIND, ENGINE_GR0, GR_GLOBAL_COUNT, KMD_CH_GR_STRIDE,
    KMD_CH_GR_VA_BASE,
};
use super::mmu::{flush_tlb_gb202, zero_slice};
use super::types::HwExecManager;
use crate::dma::{DmaAllocation, DEFAULT_DMA_MAX_PHYS};
use crate::gsp_session::GspRuntimeSession;
use crate::klog;
use crate::pci::MappedBar0;
use core::ptr;
use nv_win_abi::NvStatus;

impl HwExecManager {
    /// Allocates per-channel `MAIN` & `PATCH` GR context buffers, maps all GR context buffers into
    /// `va_idx`, and promotes the channel via `NV2080_CTRL_CMD_GPU_PROMOTE_CTX` (`0x2080_012b`).
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub(in crate::hw_exec) unsafe fn promote_gr_channel_ctx(
        &mut self,
        gsp: &mut GspRuntimeSession,
        bar0: &mut MappedBar0,
        va_idx: usize,
        ch_idx: usize,
        chan_h: u32,
        instance_dma: &DmaAllocation,
    ) -> (Option<DmaAllocation>, Option<DmaAllocation>, u64, u64) {
        // SAFETY: per the callee's # Safety contract above; arguments are this manager's validated channel/VA state from the caller dispatch path
        if !unsafe { self.ensure_gr_global_ctx(gsp, bar0) } {
            return (None, None, 0, 0);
        }
        // SAFETY: entered only after promote_gr_channel_ctx validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
        let Some(main_dma) = (unsafe {
            DmaAllocation::alloc_coherent(self.gr_global.main_size, DEFAULT_DMA_MAX_PHYS)
        }) else {
            klog::record(b"GrOom", 0xfe, self.gr_global.main_size as u64, 0, 0);
            return (None, None, 0, 0);
        };
        let patch_dma = if self.gr_global.patch_size > 0 {
            // SAFETY: entered only after promote_gr_channel_ctx validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
            unsafe {
                DmaAllocation::alloc_coherent(self.gr_global.patch_size, DEFAULT_DMA_MAX_PHYS)
            }
        } else {
            None
        };

        // Ensure GPU-global GR buffers are mapped into `va_idx` (once per VASpace).
        let mut g = 0usize;
        while g < GR_GLOBAL_COUNT {
            if self.vaspaces[va_idx].global_gr_vas[g] == 0 {
                if let Some((pa, sz)) = self.gr_global.bufs[g]
                    .as_ref()
                    .map(|d| (d.phys_addr(), d.size()))
                {
                    // SAFETY: per the callee's # Safety contract above; arguments are this manager's validated channel/VA state from the caller dispatch path
                    if let Some(va) = unsafe { self.alloc_and_map_gr_va(va_idx, pa, sz) } {
                        self.vaspaces[va_idx].global_gr_vas[g] = va;
                    }
                }
            }
            g += 1;
        }
        // Map per-channel MAIN + PATCH into fixed non-leaking 4 MiB slot for `ch_idx`.
        let ch_gr_base = KMD_CH_GR_VA_BASE + (ch_idx as u64) * KMD_CH_GR_STRIDE;
        // SAFETY: entered only after promote_gr_channel_ctx validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
        let Some(main_va) = (unsafe {
            self.map_gr_va_at(va_idx, ch_gr_base, main_dma.phys_addr(), main_dma.size())
        }) else {
            return (Some(main_dma), patch_dma, 0, 0);
        };
        let patch_off = ((main_dma.size() as u64) + 0xffff) & !0xffff;
        let patch_va = match patch_dma.as_ref() {
            // SAFETY: entered only after promote_gr_channel_ctx validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
            Some(d) => unsafe {
                self.map_gr_va_at(va_idx, ch_gr_base + patch_off, d.phys_addr(), d.size())
            },
            None => None,
        };

        // Synchronous GB202 TLB + L2 flush so GSP/FECS sees the newly mapped GR context buffer PTEs.
        flush_tlb_gb202(bar0);

        // Build NV2080_CTRL_GPU_PROMOTE_CTX_PARAMS (0x230 B).
        let client = gsp.static_info.internal_client;
        let subdev = gsp.static_info.internal_subdevice;
        zero_slice(&mut self.rpc_buf[..0x230]);
        self.rpc_buf[0x00..0x04].copy_from_slice(&ENGINE_GR0.to_le_bytes());
        self.rpc_buf[0x0c..0x10].copy_from_slice(&client.to_le_bytes());
        self.rpc_buf[0x10..0x14].copy_from_slice(&chan_h.to_le_bytes());

        let mut count = 0usize;
        let push_entry = |buf: &mut [u8],
                          idx: &mut usize,
                          pa: u64,
                          va: u64,
                          sz: u64,
                          buf_id: u16,
                          init: bool| {
            if *idx >= 16 || va == 0 || (init && (pa == 0 || sz == 0)) {
                return;
            }
            let base = 0x30 + (*idx) * 0x20;
            // Per R620 kgrctxPreparePromoteCtxBuffer_IMPL: only pass PA/size/physAttr when bInitialize == 1.
            if init {
                buf[base..base + 8].copy_from_slice(&pa.to_le_bytes());
                buf[base + 16..base + 24].copy_from_slice(&sz.to_le_bytes());
                // physAttr = APERTURE_COH_SYS (1) | (GPU_CACHEABLE_NO (1) << 2) = 0x5
                buf[base + 24..base + 28].copy_from_slice(&0x5u32.to_le_bytes());
            }
            buf[base + 8..base + 16].copy_from_slice(&va.to_le_bytes());
            buf[base + 28..base + 30].copy_from_slice(&buf_id.to_le_bytes());
            buf[base + 30] = u8::from(init);
            buf[base + 31] = 0; // bNonmapped = 0
            *idx += 1;
        };

        // Per-channel MAIN (id=0) & PATCH (id=2)
        push_entry(
            &mut self.rpc_buf,
            &mut count,
            main_dma.phys_addr(),
            main_va,
            main_dma.size() as u64,
            0,
            true,
        );
        if let (Some(pd), Some(pva)) = (&patch_dma, patch_va) {
            push_entry(
                &mut self.rpc_buf,
                &mut count,
                pd.phys_addr(),
                pva,
                pd.size() as u64,
                2,
                true,
            );
        }
        // Global buffers: BUNDLE_CB(3), PAGEPOOL(4), ATTR_CB(5), RTV_CB(6),
        //                 GFXP_POOL(7), GFXP_CTRL_BLK(8), UNRESTRICTED_PRIV_ACCESS_MAP(11)
        // Note: PRIVILEGE_KERNEL channels on PF require bufferId = 11 (UNRESTRICTED_PRIV_ACCESS_MAP), NOT 10!
        const GLOBAL_IDS: [u16; GR_GLOBAL_COUNT] = [3, 4, 5, 6, 7, 8, 11];
        const GLOBAL_INIT_ONCE: [bool; GR_GLOBAL_COUNT] =
            [false, false, false, false, false, true, true];
        let first_init = !self.gr_global.initialized;
        let mut gi = 0usize;
        while gi < GR_GLOBAL_COUNT {
            if let Some(ref gd) = self.gr_global.bufs[gi] {
                let gva = self.vaspaces[va_idx].global_gr_vas[gi];
                push_entry(
                    &mut self.rpc_buf,
                    &mut count,
                    gd.phys_addr(),
                    gva,
                    gd.size() as u64,
                    GLOBAL_IDS[gi],
                    first_init && GLOBAL_INIT_ONCE[gi],
                );
            }
            gi += 1;
        }

        self.rpc_buf[0x28..0x2c].copy_from_slice(&(count as u32).to_le_bytes());
        let res = gsp.forward_rm_control_obj_live(
            bar0,
            client,
            subdev,
            CTRL_GPU_PROMOTE_CTX,
            &mut self.rpc_buf[..0x230],
        );
        let st = match res {
            Ok(s) => s.0,
            Err(e) => e.0,
        };
        if matches!(res, Ok(NvStatus::OK)) {
            self.gr_global.initialized = true;
        }
        let inst_p = instance_dma.as_ptr().cast::<u32>();
        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
        let wfi_lo = unsafe { ptr::read_volatile(inst_p.add(0x210 / 4)) };
        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
        let wfi_hi = unsafe { ptr::read_volatile(inst_p.add(0x214 / 4)) };
        klog::record(
            b"GrProm",
            u64::from(st),
            count as u64,
            u64::from(wfi_lo),
            u64::from(wfi_hi),
        );
        (Some(main_dma), patch_dma, main_va, patch_va.unwrap_or(0))
    }

    /// Binds a separate ZCull context-switch buffer to a promoted GR0 channel via
    /// `NV2080_CTRL_CMD_GR_CTXSW_ZCULL_BIND` (`0x2080_1207`, `zcullMode = 2` `SEPARATE_BUFFER`).
    #[allow(dead_code)]
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub unsafe fn bind_gr_zcull_ctx(
        &mut self,
        gsp: &mut GspRuntimeSession,
        bar0: &mut MappedBar0,
        chan_h: u32,
        zcull_va: u64,
    ) -> Result<NvStatus, NvStatus> {
        let client = gsp.static_info.internal_client;
        let subdev = gsp.static_info.internal_subdevice;
        zero_slice(&mut self.rpc_buf[..24]);
        self.rpc_buf[0x00..0x04].copy_from_slice(&client.to_le_bytes());
        self.rpc_buf[0x04..0x08].copy_from_slice(&chan_h.to_le_bytes());
        self.rpc_buf[0x08..0x10].copy_from_slice(&zcull_va.to_le_bytes());
        self.rpc_buf[0x10..0x14].copy_from_slice(&2u32.to_le_bytes()); // SEPARATE_BUFFER
        gsp.forward_rm_control_obj_live(
            bar0,
            client,
            subdev,
            CTRL_GR_CTXSW_ZCULL_BIND,
            &mut self.rpc_buf[..24],
        )
    }
}
