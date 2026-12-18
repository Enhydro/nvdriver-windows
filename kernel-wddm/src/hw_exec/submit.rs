use super::layout::GPFIFO_MASK;
use super::mmu::{now_us, sleep_100us};
use super::types::HwExecManager;
use crate::klog;
use crate::pci::MappedBar0;
use core::ptr;
use core::sync::atomic::{fence, Ordering};
use nv_win_core::channels::{GpEntry, HostFormat};
use nv_win_core::fifo::{NV_VIRTUAL_FUNCTION_DOORBELL_BAR0, USERD_GP_GET, USERD_GP_PUT};
use nv_win_core::gpu::MmioAccess;

impl HwExecManager {
    /// Enqueues pre-encoded 64-bit Blackwell GPFIFO entries onto channel `ch_idx`, appends a
    /// 64-bit WFI semaphore release + `NON_STALL_INTERRUPT`, rings BAR0 `0x00BB_0090`, and
    /// waits (up to `timeout_us`) for the RTX 5090 to write `fence_id` to `sem_dma`.
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub unsafe fn submit_and_wait(
        &mut self,
        bar0: &mut MappedBar0,
        ch_idx: usize,
        entries: &[u64],
        fence_id: u32,
        timeout_us: u64,
    ) -> (u64, u32, u64) {
        let ch = &mut self.channels[ch_idx];
        let (Some(ref mut gpfifo), Some(ref mut fence_pb), Some(ref mut userd), Some(ref sem)) = (
            ch.gpfifo_dma.as_mut(),
            ch.fence_pb_dma.as_mut(),
            ch.userd_dma.as_mut(),
            ch.sem_dma.as_ref(),
        ) else {
            return (0, 0, 0);
        };

        let gp_ptr = gpfifo.as_mut_ptr().cast::<u64>();
        let mut put = ch.gp_put;
        for &e in entries {
            if e != 0 {
                // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                unsafe { ptr::write_volatile(gp_ptr.add((put & GPFIFO_MASK) as usize), e) };
                put = (put + 1) & GPFIFO_MASK;
            }
        }

        // Write 8-dword KMD fence pushbuffer in rolling 64-byte slot inside fence_pb_dma:
        // [0] 0x2005_0017 = Increment(subch=0, method=0x5c SEM_ADDR_LO, count=5)
        // [1] sem_va_lo, [2] sem_va_hi, [3] fence_id, [4] 0, [5] 0x0110_0001 (RELEASE | WFI | 64BIT)
        // [6] 0x2001_0008 = Increment(subch=0, method=0x20 NON_STALL_INTERRUPT, count=1)
        // [7] 0
        // Use rolling 64-byte slots 0..61 (0x000..0xF80); +0xF80..0x1000 is reserved for init SET_OBJECT.
        let slot_off = ((fence_id % 62) as usize) * 64;
        // SAFETY: offset is modulo/constant-bounded (slot_off/INIT_OFF) inside the fence pushbuffer allocation
        let pb_ptr = unsafe { fence_pb.as_mut_ptr().add(slot_off).cast::<u32>() };
        // SAFETY: entered only after submit_and_wait validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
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
            // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
            unsafe { ptr::write_volatile(gp_ptr.add((put & GPFIFO_MASK) as usize), gp_fence.0) };
            put = (put + 1) & GPFIFO_MASK;
        }
        ch.gp_put = put;
        fence(Ordering::SeqCst);

        // Publish USERD.GPPut (+0x8c) and ring GB202 BAR0 doorbell (0x00BB_0090).
        // SAFETY: entered only after submit_and_wait validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
        unsafe {
            ptr::write_volatile(
                userd.as_mut_ptr().add(USERD_GP_PUT as usize).cast::<u32>(),
                put,
            );
        }
        fence(Ordering::SeqCst);
        bar0.write32(NV_VIRTUAL_FUNCTION_DOORBELL_BAR0, ch.work_submit_token);

        let start = now_us();
        let spin_dl = start.saturating_add(2_000);
        let dl = start.saturating_add(timeout_us);
        let sem_ptr = sem.as_ptr().cast::<u64>();
        let target = u64::from(fence_id);
        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
        let mut cur_sem = unsafe { ptr::read_volatile(sem_ptr) };
        while cur_sem < target && now_us() < spin_dl {
            core::hint::spin_loop();
            // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
            cur_sem = unsafe { ptr::read_volatile(sem_ptr) };
        }
        while cur_sem < target && now_us() < dl {
            sleep_100us();
            // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
            cur_sem = unsafe { ptr::read_volatile(sem_ptr) };
        }
        let gp_get =
            // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
            unsafe { ptr::read_volatile(userd.as_ptr().add(USERD_GP_GET as usize).cast::<u32>()) };
        let gp_put_rd =
            // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
            unsafe { ptr::read_volatile(userd.as_ptr().add(USERD_GP_PUT as usize).cast::<u32>()) };
        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
        let pb_get = unsafe { ptr::read_volatile(userd.as_ptr().add(0x44).cast::<u32>()) };
        let elapsed = now_us().saturating_sub(start);
        if cur_sem < target {
            klog::record(
                b"HwTout",
                u64::from(gp_get),
                u64::from(gp_put_rd),
                u64::from(pb_get),
                u64::from(ch.node_ordinal),
            );
            if ch.node_ordinal == 1 && self.last_ce_pb_pa != 0 && !entries.is_empty() {
                let off = (entries[0] & 0xfff) as usize;
                // SAFETY: entered only after submit_and_wait validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                let p = unsafe {
                    crate::nt::MmMapIoSpaceEx(self.last_ce_pb_pa, 0x1000, crate::nt::PAGE_READWRITE)
                };
                if !p.is_null() && off + 0x50 <= 0x1000 {
                    // SAFETY: off is masked to <4096 (entries[0] & 0xfff) inside the 4 KiB page mapped immediately above
                    let u = unsafe { p.cast::<u8>().add(off).cast::<u32>() };
                    let mut k = 0usize;
                    while k < 20 {
                        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                        let w0 = unsafe { ptr::read_volatile(u.add(k)) };
                        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                        let w1 = unsafe { ptr::read_volatile(u.add(k + 1)) };
                        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                        let w2 = unsafe { ptr::read_volatile(u.add(k + 2)) };
                        // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                        let w3 = unsafe { ptr::read_volatile(u.add(k + 3)) };
                        klog::record(
                            b"CePb",
                            u64::from(w0),
                            u64::from(w1),
                            u64::from(w2),
                            u64::from(w3),
                        );
                        k += 4;
                    }
                    // SAFETY: mapping was created by the matching MmMapIoSpaceEx and is unmapped exactly once here
                    unsafe { crate::nt::MmUnmapIoSpace(p, 0x1000) };
                }
            }
        }
        (cur_sem, gp_get, elapsed)
    }

    /// Non-blocking submission with short fast-path spin (`fast_spin_us`).
    /// Returns `true` if hardware already completed `fence_id` (caller notifies immediately),
    /// or `false` if left pending for the background completion poller thread (preventing
    /// `GR0` <-> `COPY0` cross-channel scheduler deadlocks on `dxgmms2`).
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub unsafe fn submit_async(
        &mut self,
        bar0: &mut MappedBar0,
        ch_idx: usize,
        entries: &[u64],
        fence_id: u32,
        engine_ordinal: u32,
        fast_spin_us: u64,
    ) -> bool {
        // SAFETY: entered only after submit_async validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
        unsafe {
            self.submit_async_ex(
                bar0,
                ch_idx,
                entries,
                fence_id,
                engine_ordinal,
                fast_spin_us,
                true,
            )
        }
    }
}
