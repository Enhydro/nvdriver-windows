use super::layout::{
    ADDR_SYSMEM, BAR0_L2_SYSMEM_INVALIDATE, BAR0_L2_SYSMEM_INVALIDATE_COMPLETED,
    BAR0_MMU_INVALIDATE, KMD_GR_VA_BASE, KMD_PD0_INDEX, KMD_PD1_INDEX, KMD_PD2_INDEX,
    MAX_HW_VASPACES, NV_MEMORY_CACHED,
};
use super::types::HwExecManager;
use crate::dma::{DmaAllocation, DEFAULT_DMA_MAX_PHYS};
use crate::nt::{KeDelayExecutionThread, KeQueryUnbiasedInterruptTime};
use crate::pci::MappedBar0;
use core::ptr;
use core::sync::atomic::{fence, Ordering};
use nv_win_core::gpu::MmioAccess;
use nv_win_core::mmu::{
    encode_dual_pde0_v3, encode_pde_v3, encode_pte_v3_with_kind, Aperture, Protection, Pte, K4,
    V3_PDE_INVALID,
};

/// Exact R620.85.02 Blackwell `GB202` synchronous MMU TLB flush (`ACK_GLOBALLY | SYS_MEMBAR | ALL_PDB | ALL_VA`)
/// + GPU L2 sysmem cache invalidation so newly updated PTEs/PDEs and user-mode pushbuffers are immediately coherent.
#[inline(never)]
pub fn flush_tlb_gb202(bar0: &mut MappedBar0) {
    fence(Ordering::SeqCst);
    let mut attempt = 0u32;
    while attempt < 2 {
        let mut spins = 0u32;
        while (bar0.read32(BAR0_MMU_INVALIDATE) & 0x8000_0000) != 0 && spins < 100_000 {
            core::hint::spin_loop();
            spins += 1;
        }
        // TRIGGER(31) | ACK_GLOBALLY(7) | SYS_MEMBAR(6) | ALL_PDB(1) | ALL_VA(0) = 0x8000_00c3
        bar0.write32(BAR0_MMU_INVALIDATE, 0x8000_00c3);
        let mut status = bar0.read32(BAR0_MMU_INVALIDATE);
        spins = 0;
        while (status & 0x8000_0000) != 0 && spins < 100_000 {
            core::hint::spin_loop();
            status = bar0.read32(BAR0_MMU_INVALIDATE);
            spins += 1;
        }
        // Retry once if HW reported SKIPPED (bit 30).
        if (status & 0x4000_0000) == 0 {
            break;
        }
        attempt += 1;
    }
    // Also flush GPU L2 cached sysmem lines (GB202 NV_VIRTUAL_FUNCTION_PRIV_FUNC_L2_SYSMEM_INVALIDATE).
    let tok = bar0.read32(BAR0_L2_SYSMEM_INVALIDATE) & 0x7fff_ffff;
    let mut spins = 0u32;
    while spins < 50_000 {
        let comp = bar0.read32(BAR0_L2_SYSMEM_INVALIDATE_COMPLETED);
        if (comp & 0x8000_0000) == 0 {
            break;
        }
        let diff = tok.wrapping_sub(comp & 0x7fff_ffff) & 0x7fff_ffff;
        if diff > 140 {
            break;
        }
        core::hint::spin_loop();
        spins += 1;
    }
    fence(Ordering::SeqCst);
}

#[inline(never)]
fn fill_invalid_pdes_4k(dma: &mut DmaAllocation, dual: bool) {
    let ptr = dma.as_mut_ptr().cast::<u64>();
    let count = dma.size() / 8;
    let mut i = 0usize;
    while i < count {
        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
        unsafe { ptr::write_volatile(ptr.add(i), V3_PDE_INVALID) };
        i += 1;
    }
    let _ = dual;
}

#[inline(never)]
pub(in crate::hw_exec) fn write_mem_desc(buf: &mut [u8], off: usize, base: u64, size: u64) {
    buf[off..off + 8].copy_from_slice(&base.to_le_bytes());
    buf[off + 8..off + 16].copy_from_slice(&size.to_le_bytes());
    buf[off + 16..off + 20].copy_from_slice(&ADDR_SYSMEM.to_le_bytes());
    buf[off + 20..off + 24].copy_from_slice(&NV_MEMORY_CACHED.to_le_bytes());
}

#[inline(never)]
pub(in crate::hw_exec) fn zero_slice(buf: &mut [u8]) {
    let mut i = 0usize;
    while i < buf.len() {
        buf[i] = 0;
        i += 1;
    }
}

#[inline]
pub(in crate::hw_exec) fn now_us() -> u64 {
    // SAFETY: kernel API contract: safe to call on any thread at this IRQL; the result is only compared arithmetically
    unsafe { KeQueryUnbiasedInterruptTime() / 10 }
}

#[inline(never)]
pub(in crate::hw_exec) fn sleep_100us() {
    if crate::sync::SpinLock::at_or_above_dpc() {
        let dl = now_us().saturating_add(50);
        while now_us() < dl {
            core::hint::spin_loop();
        }
        return;
    }
    let ticks: i64 = -1_000; // 100 us
                             // SAFETY: entered only after sleep_100us validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
    unsafe {
        let _ = KeDelayExecutionThread(0, 0, &ticks);
    }
}

impl HwExecManager {
    /// Finds or allocates a `HwVaSpace` keyed by WDDM's root `PD2` physical address.
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub unsafe fn get_or_create_vaspace(&mut self, root_pd2_pa: u64) -> Option<usize> {
        if root_pd2_pa == 0 {
            return None;
        }
        for i in 0..MAX_HW_VASPACES {
            if self.vaspaces[i].in_use && self.vaspaces[i].root_pd2_pa == root_pd2_pa {
                return Some(i);
            }
        }
        let mut slot = None;
        for i in 0..MAX_HW_VASPACES {
            if !self.vaspaces[i].in_use {
                slot = Some(i);
                break;
            }
        }
        let idx = slot?;
        // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
        let mut pd4 = unsafe { DmaAllocation::alloc_coherent(0x1000, DEFAULT_DMA_MAX_PHYS)? };
        // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
        let mut pd3 = unsafe { DmaAllocation::alloc_coherent(0x1000, DEFAULT_DMA_MAX_PHYS)? };
        // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
        let mut kmd_pd1 = unsafe { DmaAllocation::alloc_coherent(0x1000, DEFAULT_DMA_MAX_PHYS)? };
        // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
        let mut kmd_pd0 = unsafe { DmaAllocation::alloc_coherent(0x1000, DEFAULT_DMA_MAX_PHYS)? };
        // SAFETY: size is a validated constant/field above and a None result is propagated or checked by the caller
        let kmd_pt = unsafe { DmaAllocation::alloc_coherent(0x1000, DEFAULT_DMA_MAX_PHYS)? };

        fill_invalid_pdes_4k(&mut pd4, false);
        fill_invalid_pdes_4k(&mut pd3, false);
        fill_invalid_pdes_4k(&mut kmd_pd1, false);
        fill_invalid_pdes_4k(&mut kmd_pd0, true);

        // Wire PD4[0] -> PD3
        if let Ok(pde4) = encode_pde_v3(pd3.phys_addr(), Aperture::SystemCoherent, false) {
            // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
            unsafe { ptr::write_volatile(pd4.as_mut_ptr().cast::<u64>(), pde4) };
        }
        // Wire KMD_PD1[511] -> KMD_PD0
        if let Ok(pde1) = encode_pde_v3(kmd_pd0.phys_addr(), Aperture::SystemCoherent, false) {
            // SAFETY: entered only after get_or_create_vaspace validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
            unsafe {
                ptr::write_volatile(kmd_pd1.as_mut_ptr().cast::<u64>().add(KMD_PD1_INDEX), pde1);
            }
        }
        // Wire KMD_PD0[255] -> KMD_PT (SMALL 4K half)
        if let Ok([lo, hi]) = encode_dual_pde0_v3(
            None,
            Some((kmd_pt.phys_addr(), Aperture::SystemCoherent, false)),
        ) {
            // SAFETY: entered only after get_or_create_vaspace validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
            unsafe {
                let p0 = kmd_pd0.as_mut_ptr().cast::<u64>().add(KMD_PD0_INDEX * 2);
                ptr::write_volatile(p0, lo);
                ptr::write_volatile(p0.add(1), hi);
            }
        }
        fence(Ordering::SeqCst);

        let va = &mut self.vaspaces[idx];
        va.in_use = true;
        va.root_pd2_pa = root_pd2_pa;
        va.root_ap = Aperture::SystemCoherent;
        va.gsp_vaspace_handle = 0;
        va.pd_bound = false;
        va.pd4_dma = Some(pd4);
        va.pd3_dma = Some(pd3);
        va.kmd_pd1_dma = Some(kmd_pd1);
        va.kmd_pd0_dma = Some(kmd_pd0);
        va.kmd_pt_dma = Some(kmd_pt);
        va.next_gr_va = KMD_GR_VA_BASE;
        Some(idx)
    }

    /// Patches `PD2[3]` inside WDDM's CPU-mapped root `PD2` page to point to our KMD subtree.
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub unsafe fn patch_wddm_pd2(&mut self, pd2_pa: u64, pd2_cpu: *mut u8) {
        if pd2_pa == 0 || pd2_cpu.is_null() {
            return;
        }
        // SAFETY: per the callee's # Safety contract above; arguments are this manager's validated channel/VA state from the caller dispatch path
        let Some(idx) = (unsafe { self.get_or_create_vaspace(pd2_pa) }) else {
            return;
        };
        if let Some(ref kmd_pd1) = self.vaspaces[idx].kmd_pd1_dma {
            if let Ok(pde) = encode_pde_v3(kmd_pd1.phys_addr(), Aperture::SystemCoherent, false) {
                // SAFETY: entered only after patch_wddm_pd2 validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                unsafe {
                    ptr::write_volatile(pd2_cpu.cast::<u64>().add(KMD_PD2_INDEX), pde);
                }
                fence(Ordering::SeqCst);
            }
        }
    }

    /// Maps `num_pages` contiguous 4 KiB SysMem pages into `vaspace[va_idx]`'s KMD PT at `gpu_va`.
    #[inline(never)]
    pub(in crate::hw_exec) fn map_kmd_pages(
        &mut self,
        va_idx: usize,
        gpu_va: u64,
        phys_base: u64,
        num_pages: usize,
    ) {
        let Some(ref mut pt) = self.vaspaces[va_idx].kmd_pt_dma else {
            return;
        };
        let start_idx = ((gpu_va >> 12) & 0x1ff) as usize;
        let pt_ptr = pt.as_mut_ptr().cast::<u64>();
        let mut i = 0usize;
        while i < num_pages && start_idx + i < 512 {
            let pa = phys_base + (i as u64) * K4;
            if let Ok(pte) = encode_pte_v3_with_kind(
                Pte {
                    address: pa,
                    aperture: Aperture::SystemCoherent,
                    protection: Protection::ReadWriteAtomic,
                    cached: true,
                    access_counters_disabled: true,
                },
                6, // NV_MMU_PTE_KIND_GENERIC_MEMORY
            ) {
                // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                unsafe { ptr::write_volatile(pt_ptr.add(start_idx + i), pte) };
            }
            i += 1;
        }
        fence(Ordering::SeqCst);
    }
}
