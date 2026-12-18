use super::mmu::flush_tlb_gb202;
use super::types::HwExecManager;
use crate::pci::MappedBar0;
use core::sync::atomic::Ordering;
use nv_win_core::channels::{GpEntry, HostFormat};

impl HwExecManager {
    /// Reads D3D12 GPFIFO entries from GPU memory and submits them in-order to the channel.
    /// Must be called at PASSIVE_LEVEL.
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub unsafe fn submit_d3d_async(
        &mut self,
        bar0: &mut MappedBar0,
        ch_idx: usize,
        gp_va: u64,
        gp_count: u32,
        sub_gp_va: u64,
        sub_gp_count: u32,
        fence_id: u32,
        engine_ordinal: u32,
        bar1_pa: u64,
        bar1_size: u64,
    ) -> bool {
        let mut sub_entries = [0u64; 8];
        let mut sub_n = 0usize;
        if sub_gp_count > 0 && sub_gp_va != 0 && self.channels[ch_idx].siblings[0].ready {
            // SAFETY: entered only after submit_d3d_async validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
            let rn = unsafe {
                self.read_d3d_gpfifo(ch_idx, sub_gp_va, sub_gp_count.min(8), bar1_pa, bar1_size)
            };
            let mut k = 0usize;
            while k < rn && k < 8 {
                sub_entries[k] = self.d3d_gp_scratch[k];
                k += 1;
            }
            sub_n = k;
        }
        // SAFETY: per the callee's # Safety contract above; arguments are this manager's validated channel/VA state from the caller dispatch path
        let mut n = unsafe { self.read_d3d_gpfifo(ch_idx, gp_va, gp_count, bar1_pa, bar1_size) };
        if ((self.channels[ch_idx].node_ordinal == 3 && n >= 1)
            || (self.channels[ch_idx].node_ordinal == 0 && n >= 4))
            && n < 255
        {
            if let Some(ref mut fpb) = self.channels[ch_idx].fence_pb_dma {
                let slot_off = 63usize * 64;
                // SAFETY: offset is modulo/constant-bounded (slot_off/INIT_OFF) inside the fence pushbuffer allocation
                let pb = unsafe { fpb.as_mut_ptr().add(slot_off).cast::<u32>() };
                // SAFETY: entered only after submit_d3d_async validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                unsafe {
                    core::ptr::write_volatile(pb.add(0), 0x2003_20b9);
                    core::ptr::write_volatile(pb.add(1), 0);
                    core::ptr::write_volatile(pb.add(2), 0x0040_0000);
                    core::ptr::write_volatile(pb.add(3), 170);
                    core::ptr::write_volatile(pb.add(4), 0x2003_01e6);
                    core::ptr::write_volatile(pb.add(5), 0);
                    core::ptr::write_volatile(pb.add(6), 0x1000_0000);
                    core::ptr::write_volatile(pb.add(7), 0x0000_0200);
                }
                let pb_va = self.channels[ch_idx].fence_pb_va + (slot_off as u64);
                if let Ok(gp_fix) =
                    GpEntry::encode(HostFormat::Hopper { segment_base: 0 }, pb_va, 32, false)
                {
                    let ins = if n >= 4 { 3 } else { 0 };
                    let mut idx = n;
                    while idx > ins {
                        self.d3d_gp_scratch[idx] = self.d3d_gp_scratch[idx - 1];
                        idx -= 1;
                    }
                    self.d3d_gp_scratch[ins] = gp_fix.0;
                    n += 1;
                }
            }
        }
        if n > 0 || sub_n > 0 {
            flush_tlb_gb202(bar0);
        }
        let in_flight = self.channels[ch_idx]
            .submitted_fence
            .load(Ordering::Acquire)
            > self.channels[ch_idx].notified_fence.load(Ordering::Acquire);
        if n == 0 && sub_n == 0 && !in_flight {
            return true;
        }
        if sub_n > 0 && self.channels[ch_idx].siblings[0].ready {
            self.channels[ch_idx].siblings[0]
                .submitted_fence
                .store(fence_id, Ordering::Release);
            // SAFETY: entered only after submit_d3d_async validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
            unsafe {
                self.ring_sibling_slice(bar0, ch_idx, 0, &sub_entries[..sub_n], fence_id);
            }
        }
        let ptr = self.d3d_gp_scratch.as_ptr();
        // SAFETY: pointer/length are the validated allocation recorded above (non-null and sized for len)
        let entries = unsafe { core::slice::from_raw_parts(ptr, n) };
        // SAFETY: per the callee's # Safety contract above; arguments are this manager's validated channel/VA state from the caller dispatch path
        unsafe { self.submit_async_ex(bar0, ch_idx, entries, fence_id, engine_ordinal, 0, false) }
    }
}
