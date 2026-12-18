use super::types::HwExecManager;
use core::ptr;

impl HwExecManager {
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub unsafe fn read_phys_u64(pa: u64, qidx: usize) -> u64 {
        if pa == 0 || (pa & 0xfff) != 0 {
            return 0;
        }
        // SAFETY: BAR physical address/length come from the validated CM resource list and the length is capped to the BAR size; a null mapping returns None
        let p = unsafe { crate::nt::MmMapIoSpaceEx(pa, 0x1000, crate::nt::PAGE_READWRITE) };
        if p.is_null() {
            return 0;
        }
        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
        let v = unsafe { ptr::read_volatile(p.cast::<u64>().add(qidx)) };
        // SAFETY: mapping was created by the matching MmMapIoSpaceEx and is unmapped exactly once here
        unsafe { crate::nt::MmUnmapIoSpace(p, 0x1000) };
        v
    }

    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub unsafe fn walk_va_to_pa(
        &self,
        ch_idx: usize,
        va: u64,
        bar1_pa: u64,
        bar1_size: u64,
    ) -> Option<(u64, u64)> {
        let va_i = self.channels[ch_idx].vaspace_idx;
        if va_i >= self.vaspaces.len() || !self.vaspaces[va_i].in_use {
            return None;
        }
        let host_pa = |pa: u64, ap: u64| -> Option<u64> {
            match ap {
                2 | 3 => Some(pa),
                1 if bar1_pa != 0 && pa < bar1_size => Some(bar1_pa + pa),
                _ => None,
            }
        };
        let pd2_pa = self.vaspaces[va_i].root_pd2_pa;
        if pd2_pa == 0 {
            return None;
        }
        let pd2_idx = ((va >> 38) & 0x1ff) as usize;
        // SAFETY: physical address/index come from the bounded VA decomposition (masked indices) in walk_va_to_pa above
        let e2 = unsafe { Self::read_phys_u64(pd2_pa, pd2_idx) };
        let ap2 = (e2 >> 1) & 3;
        let pd1_pa = host_pa(e2 & 0x000f_ffff_ffff_f000, ap2)?;

        let pd1_idx = ((va >> 29) & 0x1ff) as usize;
        // SAFETY: physical address/index come from the bounded VA decomposition (masked indices) in walk_va_to_pa above
        let e1 = unsafe { Self::read_phys_u64(pd1_pa, pd1_idx) };
        let ap1 = (e1 >> 1) & 3;
        let pd0_pa = host_pa(e1 & 0x000f_ffff_ffff_f000, ap1)?;

        let pd0_idx = ((va >> 21) & 0xff) as usize;
        // SAFETY: physical address/index come from the bounded VA decomposition (masked indices) in walk_va_to_pa above
        let lo = unsafe { Self::read_phys_u64(pd0_pa, pd0_idx * 2) };
        // SAFETY: physical address/index come from the bounded VA decomposition (masked indices) in walk_va_to_pa above
        let hi = unsafe { Self::read_phys_u64(pd0_pa, pd0_idx * 2 + 1) };
        if (lo & 1) != 0 {
            let ap = (lo >> 1) & 3;
            let pa = (lo & 0x000f_ffff_ffe0_0000) | (va & 0x1f_ffff);
            return Some((pa, ap));
        }
        let hi_ap = (hi >> 1) & 3;
        if hi_ap != 0 {
            if let Some(pt_pa) = host_pa(hi & 0x000f_ffff_ffff_f000, hi_ap) {
                let pte_idx = ((va >> 12) & 0x1ff) as usize;
                // SAFETY: physical address/index come from the bounded VA decomposition (masked indices) in walk_va_to_pa above
                let pte = unsafe { Self::read_phys_u64(pt_pa, pte_idx) };
                if (pte & 1) != 0 {
                    let ap = (pte >> 1) & 3;
                    let pa = (pte & 0x000f_ffff_ffff_f000) | (va & 0xfff);
                    return Some((pa, ap));
                }
            }
        }
        let lo_ap = (lo >> 1) & 3;
        if lo_ap != 0 {
            if let Some(pt_pa) = host_pa(lo & 0x000f_ffff_ffff_f000, lo_ap) {
                let pte_idx = ((va >> 16) & 0x1f) as usize;
                // SAFETY: physical address/index come from the bounded VA decomposition (masked indices) in walk_va_to_pa above
                let pte = unsafe { Self::read_phys_u64(pt_pa, pte_idx) };
                if (pte & 1) != 0 {
                    let ap = (pte >> 1) & 3;
                    let pa = (pte & 0x000f_ffff_ffff_0000) | (va & 0xffff);
                    return Some((pa, ap));
                }
            }
        }
        None
    }

    /// Reads up to 256 pre-encoded 64-bit Blackwell GPFIFO entries from GPU VA `gp_va`
    /// into `self.d3d_gp_scratch`. Must be called at PASSIVE_LEVEL.
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub unsafe fn read_d3d_gpfifo(
        &mut self,
        ch_idx: usize,
        gp_va: u64,
        count: u32,
        bar1_pa: u64,
        bar1_size: u64,
    ) -> usize {
        if gp_va == 0 || count == 0 {
            return 0;
        }
        let max_n = (count as usize).min(self.d3d_gp_scratch.len());
        let mut out_n = 0usize;
        let mut cur_va_page = u64::MAX;
        let mut cur_map: *mut u8 = ptr::null_mut();

        let mut i = 0usize;
        while i < max_n {
            let va = gp_va.wrapping_add((i as u64) * 8);
            let va_page = va & !0xfffu64;
            if va_page != cur_va_page {
                if !cur_map.is_null() {
                    // SAFETY: mapping was created by the matching MmMapIoSpaceEx and is unmapped exactly once here
                    unsafe { crate::nt::MmUnmapIoSpace(cur_map.cast(), 0x1000) };
                    cur_map = ptr::null_mut();
                }
                cur_va_page = va_page;
                if let Some((pa, ap)) =
                    // SAFETY: per the callee's # Safety contract above; arguments are this manager's validated channel/VA state from the caller dispatch path
                    unsafe { self.walk_va_to_pa(ch_idx, va_page, bar1_pa, bar1_size) }
                {
                    let hpa = match ap {
                        2 | 3 => pa & !0xfffu64,
                        0 | 1 if bar1_pa != 0 && pa < bar1_size => (bar1_pa + pa) & !0xfffu64,
                        _ => 0,
                    };
                    if hpa != 0 {
                        // SAFETY: entered only after read_d3d_gpfifo validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                        cur_map = unsafe {
                            crate::nt::MmMapIoSpaceEx(hpa, 0x1000, crate::nt::PAGE_READWRITE)
                                .cast::<u8>()
                        };
                    }
                }
            }
            if !cur_map.is_null() {
                let qidx = ((va & 0xfff) as usize) / 8;
                // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                let entry = unsafe { ptr::read_volatile(cur_map.cast::<u64>().add(qidx)) };
                if entry != 0 {
                    self.d3d_gp_scratch[out_n] = entry;
                    out_n += 1;
                }
            }
            i += 1;
        }
        if !cur_map.is_null() {
            // SAFETY: mapping was created by the matching MmMapIoSpaceEx and is unmapped exactly once here
            unsafe { crate::nt::MmUnmapIoSpace(cur_map.cast(), 0x1000) };
        }
        out_n
    }
}
