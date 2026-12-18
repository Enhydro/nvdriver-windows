use super::layout::{
    CTRL_STATIC_KGR_GET_CTX_BUFS, GR_GLOBAL_COUNT, KMD_CH_GR_VA_BASE, KMD_GR_PD0_START,
    KMD_GR_PT_SLOTS, KMD_GR_VA_BASE, KMD_VA_BASE,
};
use super::mmu::zero_slice;
use super::types::HwExecManager;
use crate::dma::{DmaAllocation, DEFAULT_DMA_MAX_PHYS};
use crate::gsp_session::GspRuntimeSession;
use crate::klog;
use crate::pci::MappedBar0;
use core::ptr;
use core::sync::atomic::{fence, Ordering};
use nv_win_abi::NvStatus;
use nv_win_core::mmu::{
    encode_dual_pde0_v3, encode_pte_v3_with_kind, Aperture, Protection, Pte, K4,
};

impl HwExecManager {
    /// Maps `size` bytes (4 KiB multiple) of contiguous SysMem at `phys_base` to explicit `va_start`
    /// inside `vaspaces[va_idx]`'s 254 MiB KMD GR context window (`PD0[128..254]`).
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub(in crate::hw_exec) unsafe fn map_gr_va_at(
        &mut self,
        va_idx: usize,
        va_start: u64,
        phys_base: u64,
        size: usize,
    ) -> Option<u64> {
        let aligned = (size + 0xfff) & !0xfff;
        if va_start < KMD_GR_VA_BASE || va_start.checked_add(aligned as u64)? > KMD_VA_BASE {
            return None;
        }
        let pages = aligned / 0x1000;
        let mut p = 0usize;
        while p < pages {
            let cur_va = va_start + (p as u64) * K4;
            let pd0_idx = ((cur_va >> 21) & 0xff) as usize;
            if pd0_idx < KMD_GR_PD0_START || pd0_idx >= KMD_GR_PD0_START + KMD_GR_PT_SLOTS {
                return None;
            }
            let slot = pd0_idx - KMD_GR_PD0_START;
            if self.vaspaces[va_idx].kmd_gr_pts[slot].is_none() {
                // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
                let pt = unsafe { DmaAllocation::alloc_coherent(0x1000, DEFAULT_DMA_MAX_PHYS)? };
                let pt_pa = pt.phys_addr();
                if let Some(ref mut pd0) = self.vaspaces[va_idx].kmd_pd0_dma {
                    if let Ok([lo, hi]) =
                        encode_dual_pde0_v3(None, Some((pt_pa, Aperture::SystemCoherent, false)))
                    {
                        // SAFETY: entered only after map_gr_va_at validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                        unsafe {
                            let dst = pd0.as_mut_ptr().cast::<u64>().add(pd0_idx * 2);
                            ptr::write_volatile(dst, lo);
                            ptr::write_volatile(dst.add(1), hi);
                        }
                    }
                }
                self.vaspaces[va_idx].kmd_gr_pts[slot] = Some(pt);
            }
            let pt_idx = ((cur_va >> 12) & 0x1ff) as usize;
            if let Some(ref mut pt) = self.vaspaces[va_idx].kmd_gr_pts[slot] {
                if let Ok(pte) = encode_pte_v3_with_kind(
                    Pte {
                        address: phys_base + (p as u64) * K4,
                        aperture: Aperture::SystemCoherent,
                        protection: Protection::ReadWriteAtomic,
                        cached: true,
                        access_counters_disabled: true,
                    },
                    6,
                ) {
                    // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                    unsafe { ptr::write_volatile(pt.as_mut_ptr().cast::<u64>().add(pt_idx), pte) };
                }
            }
            p += 1;
        }
        fence(Ordering::SeqCst);
        Some(va_start)
    }

    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub(in crate::hw_exec) unsafe fn alloc_and_map_gr_va(
        &mut self,
        va_idx: usize,
        phys_base: u64,
        size: usize,
    ) -> Option<u64> {
        let aligned = (size + 0xfff) & !0xfff;
        let va_start = (self.vaspaces[va_idx].next_gr_va + 0xffff) & !0xffff;
        if va_start.checked_add(aligned as u64)? > KMD_CH_GR_VA_BASE {
            return None;
        }
        // SAFETY: per the callee's # Safety contract above; arguments are this manager's validated channel/VA state from the caller dispatch path
        let mapped = unsafe { self.map_gr_va_at(va_idx, va_start, phys_base, aligned)? };
        self.vaspaces[va_idx].next_gr_va = va_start + (aligned as u64);
        Some(mapped)
    }

    /// Queries `NV2080_CTRL_CMD_INTERNAL_STATIC_KGR_GET_CONTEXT_BUFFERS_INFO` (`0x2080_0a32`) once
    /// and allocates GPU-wide global GR context buffers for `GB202` (`bClientRmAllocatedCtxBuffer`).
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub(in crate::hw_exec) unsafe fn ensure_gr_global_ctx(
        &mut self,
        gsp: &mut GspRuntimeSession,
        bar0: &mut MappedBar0,
    ) -> bool {
        if self.gr_global.queried {
            return self.gr_global.main_size > 0;
        }
        let client = gsp.static_info.internal_client;
        let subdev = gsp.static_info.internal_subdevice;
        zero_slice(&mut self.rpc_buf[..0x680]);
        let res = gsp.forward_rm_control_obj_live(
            bar0,
            client,
            subdev,
            CTRL_STATIC_KGR_GET_CTX_BUFS,
            &mut self.rpc_buf[..0x680],
        );
        let st = match res {
            Ok(s) => s.0,
            Err(e) => e.0,
        };
        if !matches!(res, Ok(NvStatus::OK)) {
            klog::record(b"GrBufErr", u64::from(st), u64::from(subdev), 0, 0);
            return false;
        }
        // Pure reply-size decoding lives in `nv_win_abi::rpc_reply` (P-Muse-16);
        // the DMA allocation loop and klog below stay kernel-side.
        let parsed_sizes = nv_win_abi::rpc_reply::parse_gr_global_ctx_sizes(&self.rpc_buf);
        let gsz = parsed_sizes.sizes;
        self.gr_global.main_size = parsed_sizes.main_size;
        self.gr_global.patch_size = parsed_sizes.patch_size;
        self.gr_global.sizes = gsz;
        klog::record(
            b"GrBuf0",
            self.gr_global.main_size as u64,
            self.gr_global.patch_size as u64,
            gsz[0] as u64,
            gsz[1] as u64,
        );
        klog::record(
            b"GrBuf1",
            gsz[2] as u64,
            gsz[3] as u64,
            gsz[4] as u64,
            gsz[6] as u64,
        );

        let mut g = 0usize;
        while g < GR_GLOBAL_COUNT {
            if gsz[g] > 0 {
                // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
                let dma = unsafe { DmaAllocation::alloc_coherent(gsz[g], DEFAULT_DMA_MAX_PHYS) };
                if dma.is_none() {
                    klog::record(b"GrOom", g as u64, gsz[g] as u64, 0, 0);
                }
                self.gr_global.bufs[g] = dma;
            }
            g += 1;
        }
        self.gr_global.queried = true;
        self.gr_global.main_size > 0
    }
}
