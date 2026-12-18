use super::layout::GPFIFO_MASK;
use super::mmu::now_us;
use super::types::HwExecManager;
use crate::pci::MappedBar0;
use core::ptr;
use core::sync::atomic::{fence, Ordering};
use nv_win_core::channels::{GpEntry, HostFormat};
use nv_win_core::fifo::{NV_VIRTUAL_FUNCTION_DOORBELL_BAR0, USERD_GP_PUT};
use nv_win_core::gpu::MmioAccess;

impl HwExecManager {
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub unsafe fn submit_async_ex(
        &mut self,
        bar0: &mut MappedBar0,
        ch_idx: usize,
        entries: &[u64],
        fence_id: u32,
        engine_ordinal: u32,
        fast_spin_us: u64,
        allow_subctx: bool,
    ) -> bool {
        // Group GR0 entries by their 4 MiB subcontext pushbuffer ring (relative to subctx 0 ring base)
        // so wrapped/split multi-segment entries stay ordered on their own subcontext channel while
        // distinct subcontext rings (PB0..PB7) execute concurrently on sibling TSG channels.
        let use_subctx = allow_subctx
            && self.channels[ch_idx].node_ordinal == 0
            && self.channels[ch_idx].num_siblings > 0
            && !entries.is_empty();
        if use_subctx && self.channels[ch_idx].pb0_ring_base == 0 {
            // Subcontext 0 PB ring is 2 MiB-aligned (e.g. 0x2_0060_0000), followed by 4 MiB-strided
            // subcontexts 0..7 (0x2_0060_0000, 0x2_00a0_0000, ..., 0x2_0220_0000).
            let mut min_base = u64::MAX;
            for &e in entries {
                if e != 0 {
                    let va = e & 0x0000_00ff_ffe0_0000;
                    if va < min_base {
                        min_base = va;
                    }
                }
            }
            if min_base != u64::MAX {
                self.channels[ch_idx].pb0_ring_base = min_base;
            }
        }
        let ring_base = self.channels[ch_idx].pb0_ring_base;
        let num_sibs = self.channels[ch_idx].num_siblings as usize;
        self.channels[ch_idx]
            .last_gp_count
            .store(entries.len() as u32, Ordering::Release);
        self.channels[ch_idx].last_gp0.store(
            if !entries.is_empty() { entries[0] } else { 0 },
            Ordering::Release,
        );
        self.channels[ch_idx].last_gp1.store(
            if entries.len() > 1 { entries[1] } else { 0 },
            Ordering::Release,
        );
        self.channels[ch_idx].last_gp2.store(
            if entries.len() > 2 { entries[2] } else { 0 },
            Ordering::Release,
        );

        // 1. Enqueue all slot-0 (primary) entries + WFI semaphore release and ring primary doorbell.
        {
            let ch = &mut self.channels[ch_idx];
            let (Some(ref mut gpfifo), Some(ref mut fence_pb), Some(ref mut userd)) = (
                ch.gpfifo_dma.as_mut(),
                ch.fence_pb_dma.as_mut(),
                ch.userd_dma.as_mut(),
            ) else {
                return true;
            };
            let gp_ptr = gpfifo.as_mut_ptr().cast::<u64>();
            let mut put = ch.gp_put;
            for &e in entries {
                if e == 0 {
                    continue;
                }
                let is_primary = if use_subctx && ring_base != 0 {
                    let va = e & 0x0000_00ff_ffff_fffc;
                    let slot = (va.wrapping_sub(ring_base) >> 22) as usize;
                    slot == 0 || slot > num_sibs
                } else {
                    true
                };
                if is_primary {
                    // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                    unsafe { ptr::write_volatile(gp_ptr.add((put & GPFIFO_MASK) as usize), e) };
                    put = (put + 1) & GPFIFO_MASK;
                }
            }
            let slot_off = ((fence_id % 62) as usize) * 64;
            // SAFETY: offset is modulo/constant-bounded (slot_off/INIT_OFF) inside the fence pushbuffer allocation
            let pb_ptr = unsafe { fence_pb.as_mut_ptr().add(slot_off).cast::<u32>() };
            // SAFETY: entered only after submit_async_ex validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
            unsafe {
                ptr::write_volatile(pb_ptr.add(0), 0x2005_0017);
                ptr::write_volatile(pb_ptr.add(1), ch.sem_va as u32);
                ptr::write_volatile(pb_ptr.add(2), (ch.sem_va >> 32) as u32);
                ptr::write_volatile(pb_ptr.add(3), fence_id);
                ptr::write_volatile(pb_ptr.add(4), 0);
                ptr::write_volatile(pb_ptr.add(5), 0x0110_0001);
                ptr::write_volatile(pb_ptr.add(6), 0x2001_0008);
                ptr::write_volatile(pb_ptr.add(7), 0);
            }
            let pb_va = ch.fence_pb_va + (slot_off as u64);
            if let Ok(gp_fence) =
                GpEntry::encode(HostFormat::Hopper { segment_base: 0 }, pb_va, 32, false)
            {
                // SAFETY: entered only after submit_async_ex validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                unsafe {
                    ptr::write_volatile(gp_ptr.add((put & GPFIFO_MASK) as usize), gp_fence.0)
                };
                put = (put + 1) & GPFIFO_MASK;
            }
            ch.gp_put = put;
            fence(Ordering::SeqCst);
            // SAFETY: entered only after submit_async_ex validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
            unsafe {
                ptr::write_volatile(
                    userd.as_mut_ptr().add(USERD_GP_PUT as usize).cast::<u32>(),
                    put,
                );
            }
            fence(Ordering::SeqCst);
            bar0.write32(NV_VIRTUAL_FUNCTION_DOORBELL_BAR0, ch.work_submit_token);
        }

        // 2. Enqueue sibling subcontext entries (slot 1..=num_sibs) onto their dedicated TSG sibling channels.
        if use_subctx && ring_base != 0 {
            let mut s = 0usize;
            while s < num_sibs {
                if self.channels[ch_idx].siblings[s].ready {
                    let mut bucket = [0u64; 8];
                    let mut bcnt = 0usize;
                    for &e in entries {
                        if e == 0 {
                            continue;
                        }
                        let va = e & 0x0000_00ff_ffff_fffc;
                        let slot = (va.wrapping_sub(ring_base) >> 22) as usize;
                        if slot == s + 1 && bcnt < bucket.len() {
                            bucket[bcnt] = e;
                            bcnt += 1;
                        }
                    }
                    if bcnt > 0 {
                        self.channels[ch_idx].siblings[s]
                            .submitted_fence
                            .store(fence_id, Ordering::Release);
                        // SAFETY: entered only after submit_async_ex validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                        unsafe {
                            self.ring_sibling_slice(bar0, ch_idx, s, &bucket[..bcnt], fence_id);
                        }
                    }
                }
                s += 1;
            }
        }

        let start = now_us();
        let spin_dl = start.saturating_add(fast_spin_us);
        let ch = &self.channels[ch_idx];
        let sem_va = ch.sem_cpu_va.load(Ordering::Acquire);
        if sem_va == 0 {
            return true;
        }
        let all_done = || -> bool {
            // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
            let cur0 = unsafe { ptr::read_volatile(sem_va as *const u64) } as u32;
            if cur0.wrapping_sub(fence_id) >= 0x8000_0000 {
                return false;
            }
            let mut s = 0usize;
            while s < num_sibs {
                let target_s = ch.siblings[s].submitted_fence.load(Ordering::Acquire);
                if target_s != 0 {
                    let sv = ch.siblings[s].sem_cpu_va.load(Ordering::Acquire);
                    if sv != 0 {
                        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                        let cs = unsafe { ptr::read_volatile(sv as *const u64) } as u32;
                        if cs.wrapping_sub(target_s) >= 0x8000_0000 {
                            return false;
                        }
                    }
                }
                s += 1;
            }
            true
        };
        let mut done = all_done();
        while !done && now_us() < spin_dl {
            core::hint::spin_loop();
            done = all_done();
        }
        if done {
            ch.submitted_fence.store(fence_id, Ordering::Release);
            ch.notified_fence.store(fence_id, Ordering::Release);
            ch.stall_fence.store(0, Ordering::Release);
            ch.hung_logged.store(0, Ordering::Release);
            true
        } else {
            if ch
                .stall_fence
                .compare_exchange(0, fence_id, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                ch.stall_gp_count
                    .store(entries.len() as u32, Ordering::Release);
                ch.stall_gp0.store(
                    if !entries.is_empty() { entries[0] } else { 0 },
                    Ordering::Release,
                );
                ch.stall_gp1.store(
                    if entries.len() > 1 { entries[1] } else { 0 },
                    Ordering::Release,
                );
                ch.pending_since_us.store(start, Ordering::Release);
                ch.hung_logged.store(0, Ordering::Release);
            }
            ch.engine_ordinal.store(engine_ordinal, Ordering::Release);
            ch.submitted_fence.store(fence_id, Ordering::Release);
            false
        }
    }
}
