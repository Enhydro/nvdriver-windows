use super::layout::{
    CLASS_FERMI_VASPACE_A, CTRL_DMA_SET_PAGE_DIRECTORY, GR_GLOBAL_COUNT, KMD_GR_VA_BASE,
    MAX_HW_CHANNELS, MAX_HW_VASPACES,
};
use super::mmu::zero_slice;
use super::types::HwExecManager;
use crate::gsp_session::GspRuntimeSession;
use crate::klog;
use crate::pci::MappedBar0;
use core::ptr;
use core::sync::atomic::{fence, Ordering};
use nv_win_abi::NvStatus;
use nv_win_core::mmu::{encode_pde_v3, Aperture};

impl HwExecManager {
    /// Ensures the `HwVaSpace` has a live GSP-RM `FERMI_VASPACE_A` bound to `PD4 -> PD3 -> root_pd2_pa`.
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub unsafe fn bind_vaspace_live(
        &mut self,
        gsp: &mut GspRuntimeSession,
        bar0: &mut MappedBar0,
        root_pd2_pa: u64,
        root_ap: Aperture,
    ) -> Option<usize> {
        if !gsp.ready {
            return None;
        }
        // Reclaim any unreferenced HwVaSpace slots (e.g. transient DWM contexts) so the table never exhausts.
        let client_r = gsp.static_info.internal_client;
        let device_r = gsp.static_info.internal_device;
        for v in 0..MAX_HW_VASPACES {
            if !self.vaspaces[v].in_use || self.vaspaces[v].root_pd2_pa == root_pd2_pa {
                continue;
            }
            let mut has_ch = false;
            for c in 0..MAX_HW_CHANNELS {
                if self.channels[c].in_use && self.channels[c].vaspace_idx == v {
                    has_ch = true;
                    break;
                }
            }
            if !has_ch {
                if self.vaspaces[v].gsp_vaspace_handle != 0 {
                    let _ = gsp.forward_rm_free_live(
                        bar0,
                        client_r,
                        device_r,
                        self.vaspaces[v].gsp_vaspace_handle,
                    );
                    self.vaspaces[v].gsp_vaspace_handle = 0;
                }
                self.vaspaces[v].pd4_dma.take();
                self.vaspaces[v].pd3_dma.take();
                self.vaspaces[v].kmd_pd1_dma.take();
                self.vaspaces[v].kmd_pd0_dma.take();
                self.vaspaces[v].kmd_pt_dma.take();
                for pt in &mut self.vaspaces[v].kmd_gr_pts {
                    pt.take();
                }
                self.vaspaces[v].global_gr_vas = [0; GR_GLOBAL_COUNT];
                self.vaspaces[v].next_gr_va = KMD_GR_VA_BASE;
                self.vaspaces[v].root_pd2_pa = 0;
                self.vaspaces[v].in_use = false;
            }
        }
        // SAFETY: per the callee's # Safety contract above; arguments are this manager's validated channel/VA state from the caller dispatch path
        let idx = unsafe { self.get_or_create_vaspace(root_pd2_pa)? };
        // Always refresh PD3[0] -> WDDM's root PD2
        if let Some(ref mut pd3) = self.vaspaces[idx].pd3_dma {
            if let Ok(pde3) = encode_pde_v3(root_pd2_pa, root_ap, false) {
                // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                unsafe { ptr::write_volatile(pd3.as_mut_ptr().cast::<u64>(), pde3) };
                fence(Ordering::SeqCst);
            }
        }
        self.vaspaces[idx].root_ap = root_ap;

        let client = gsp.static_info.internal_client;
        let device = gsp.static_info.internal_device;

        // 1. Allocate externally owned FERMI_VASPACE_A (0x90f1) if not yet allocated.
        if self.vaspaces[idx].gsp_vaspace_handle == 0 {
            let va_h = self.alloc_rm_handle();
            zero_slice(&mut self.rpc_buf[..0x38]);
            // +0x00 index = 0 (GPU_NEW), +0x04 flags = 0x08 (IS_EXTERNALLY_OWNED)
            self.rpc_buf[0x04..0x08].copy_from_slice(&0x08u32.to_le_bytes());
            // +0x20 bigPageSize = 0x10000 (64 KiB)
            self.rpc_buf[0x20..0x24].copy_from_slice(&0x1_0000u32.to_le_bytes());
            let res = gsp.forward_rm_alloc_live(
                bar0,
                client,
                device,
                va_h,
                CLASS_FERMI_VASPACE_A,
                &mut self.rpc_buf[..0x38],
            );
            let st_raw = match res {
                Ok(s) => s.0,
                Err(e) => e.0,
            };
            klog::record(
                b"HwVaAl",
                u64::from(va_h),
                u64::from(st_raw),
                root_pd2_pa,
                0,
            );
            if matches!(res, Ok(NvStatus::OK)) {
                self.vaspaces[idx].gsp_vaspace_handle = va_h;
            } else {
                return None;
            }
        }

        // 2. Bind PD4 PA via NV0080_CTRL_CMD_DMA_SET_PAGE_DIRECTORY (0x0080_1813).
        if !self.vaspaces[idx].pd_bound {
            let pd4_pa = self.vaspaces[idx].pd4_dma.as_ref()?.phys_addr();
            let va_h = self.vaspaces[idx].gsp_vaspace_handle;
            zero_slice(&mut self.rpc_buf[..0x20]);
            // +0x00 physAddress = pd4_pa
            self.rpc_buf[0x00..0x08].copy_from_slice(&pd4_pa.to_le_bytes());
            // +0x08 numEntries = 2 (Ver3 PD4)
            self.rpc_buf[0x08..0x0c].copy_from_slice(&2u32.to_le_bytes());
            // +0x0c flags = SYSMEM_COH(1) | ALL_CHANNELS(8) | IGNORE_CHANNEL_BUSY(0x10)
            self.rpc_buf[0x0c..0x10].copy_from_slice(&0x19u32.to_le_bytes());
            // +0x10 hVASpace = va_h
            self.rpc_buf[0x10..0x14].copy_from_slice(&va_h.to_le_bytes());
            let res = gsp.forward_rm_control_obj_live(
                bar0,
                client,
                device,
                CTRL_DMA_SET_PAGE_DIRECTORY,
                &mut self.rpc_buf[..0x20],
            );
            let st_raw = match res {
                Ok(s) => s.0,
                Err(e) => e.0,
            };
            klog::record(b"HwVaPd", u64::from(va_h), u64::from(st_raw), pd4_pa, 0);
            if matches!(res, Ok(NvStatus::OK)) {
                self.vaspaces[idx].pd_bound = true;
            }
        }
        Some(idx)
    }
}
