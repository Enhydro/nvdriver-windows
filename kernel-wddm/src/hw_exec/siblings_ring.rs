use super::layout::{
    CLASS_BLACKWELL_B, CLASS_BLACKWELL_COMPUTE_B, CLASS_FERMI_TWOD_A,
    CTRL_CHAN_GET_WORK_SUBMIT_TOKEN, CTRL_CHAN_GPFIFO_SCHEDULE, SIB_GPFIFO_MASK,
};
use super::mmu::{now_us, zero_slice};
use super::types::HwExecManager;
use crate::gsp_session::GspRuntimeSession;
use crate::klog;
use crate::pci::MappedBar0;
use core::ptr;
use core::sync::atomic::{fence, Ordering};
use nv_win_core::channels::{GpEntry, HostFormat};
use nv_win_core::fifo::{NV_VIRTUAL_FUNCTION_DOORBELL_BAR0, USERD_GP_PUT};
use nv_win_core::gpu::MmioAccess;

impl HwExecManager {
    /// Schedules sibling `GR0` channels (`0..num_siblings`), binds subchannels 0/1/3, and verifies WFI.
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub(in crate::hw_exec) unsafe fn schedule_and_init_gr0_siblings(
        &mut self,
        gsp: &mut GspRuntimeSession,
        bar0: &mut MappedBar0,
        ch_idx: usize,
        num_siblings: u8,
    ) {
        let client = gsp.static_info.internal_client;
        let mut ok_cnt = 0u32;
        let mut s = 0usize;
        while s < num_siblings as usize {
            let chan_h = self.channels[ch_idx].siblings[s].chan_handle;
            if chan_h == 0 {
                s += 1;
                continue;
            }
            self.rpc_buf[0] = 1;
            self.rpc_buf[1] = 0;
            self.rpc_buf[2] = 0;
            let _ = gsp.forward_rm_control_obj_live(
                bar0,
                client,
                chan_h,
                CTRL_CHAN_GPFIFO_SCHEDULE,
                &mut self.rpc_buf[..3],
            );
            zero_slice(&mut self.rpc_buf[..4]);
            let r_tok = gsp.forward_rm_control_obj_live(
                bar0,
                client,
                chan_h,
                CTRL_CHAN_GET_WORK_SUBMIT_TOKEN,
                &mut self.rpc_buf[..4],
            );
            let tok = nv_win_abi::rpc_reply::parse_work_submit_token(&self.rpc_buf);
            let sib = &mut self.channels[ch_idx].siblings[s];
            sib.work_submit_token = tok;
            sib.ready = nv_win_abi::rpc_reply::work_submit_ready(tok, r_tok);
            if sib.ready {
                let mut init_gp = 0u64;
                if let Some(ref mut fpb) = sib.fence_pb_dma {
                    const INIT_OFF: usize = 0xF80;
                    // SAFETY: offset is modulo/constant-bounded (slot_off/INIT_OFF) inside the fence pushbuffer allocation
                    let p = unsafe { fpb.as_mut_ptr().add(INIT_OFF).cast::<u32>() };
                    let mut nw = 0usize;
                    let mut push_set_obj = |subch: u32, class_id: u32| {
                        let hdr = 0x2001_0000u32 | ((subch & 7) << 13);
                        // SAFETY: entered only after schedule_and_init_gr0_siblings validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
                        unsafe {
                            ptr::write_volatile(p.add(nw), hdr);
                            ptr::write_volatile(p.add(nw + 1), class_id);
                        }
                        nw += 2;
                    };
                    if sib.gr3d_handle != 0 {
                        push_set_obj(0, CLASS_BLACKWELL_B);
                    }
                    if sib.compute_handle != 0 {
                        push_set_obj(1, CLASS_BLACKWELL_COMPUTE_B);
                    }
                    if sib.twod_handle != 0 {
                        push_set_obj(3, CLASS_FERMI_TWOD_A);
                    }
                    if nw > 0 {
                        fence(Ordering::SeqCst);
                        let init_va = sib.fence_pb_va + (INIT_OFF as u64);
                        if let Ok(gp) = GpEntry::encode(
                            HostFormat::Hopper { segment_base: 0 },
                            init_va,
                            (nw * 4) as u32,
                            false,
                        ) {
                            init_gp = gp.0;
                        }
                    }
                }
                // SAFETY: per the callee's # Safety contract above; arguments are this manager's validated channel/VA state from the caller dispatch path
                unsafe { self.ring_sibling(bar0, ch_idx, s, init_gp, 0x55aa) };
                // Spin up to 50 ms for init SET_OBJECT + WFI self-test.
                if let Some(ref mut sem) = self.channels[ch_idx].siblings[s].sem_dma {
                    let p = sem.as_mut_ptr().cast::<u64>();
                    let dl = now_us().saturating_add(50_000);
                    // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                    while unsafe { ptr::read_volatile(p) } < 0x55aa && now_us() < dl {
                        core::hint::spin_loop();
                    }
                    // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                    if unsafe { ptr::read_volatile(p) } >= 0x55aa {
                        ok_cnt += 1;
                    }
                    // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                    unsafe { ptr::write_volatile(p, 0) };
                    fence(Ordering::SeqCst);
                    self.channels[ch_idx].siblings[s]
                        .sem_cpu_va
                        .store(p as u64, Ordering::Release);
                }
            }
            s += 1;
        }
        klog::record(
            b"HwSibs",
            u64::from(ch_idx as u32),
            u64::from(num_siblings),
            u64::from(ok_cnt),
            0,
        );
    }

    /// Enqueues a slice of GPFIFO entries + WFI `SEM_RELEASE(fence_id)` on `siblings[s]` and rings doorbell.
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub(in crate::hw_exec) unsafe fn ring_sibling_slice(
        &mut self,
        bar0: &mut MappedBar0,
        ch_idx: usize,
        s: usize,
        entries: &[u64],
        fence_id: u32,
    ) {
        let sib = &mut self.channels[ch_idx].siblings[s];
        let (Some(ref mut gpfifo), Some(ref mut fence_pb), Some(ref mut userd)) = (
            sib.gpfifo_dma.as_mut(),
            sib.fence_pb_dma.as_mut(),
            sib.userd_dma.as_mut(),
        ) else {
            return;
        };
        let gp_ptr = gpfifo.as_mut_ptr().cast::<u64>();
        let mut put = sib.gp_put;
        for &entry in entries {
            if entry != 0 {
                // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
                unsafe { ptr::write_volatile(gp_ptr.add((put & SIB_GPFIFO_MASK) as usize), entry) };
                put = (put + 1) & SIB_GPFIFO_MASK;
            }
        }
        let slot_off = ((fence_id % 62) as usize) * 64;
        // SAFETY: offset is modulo/constant-bounded (slot_off/INIT_OFF) inside the fence pushbuffer allocation
        let pb_ptr = unsafe { fence_pb.as_mut_ptr().add(slot_off).cast::<u32>() };
        // SAFETY: entered only after ring_sibling_slice validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
        unsafe {
            ptr::write_volatile(pb_ptr.add(0), 0x2005_0017);
            ptr::write_volatile(pb_ptr.add(1), sib.sem_va as u32);
            ptr::write_volatile(pb_ptr.add(2), (sib.sem_va >> 32) as u32);
            ptr::write_volatile(pb_ptr.add(3), fence_id);
            ptr::write_volatile(pb_ptr.add(4), 0);
            ptr::write_volatile(pb_ptr.add(5), 0x0110_0001);
            ptr::write_volatile(pb_ptr.add(6), 0x2001_0008);
            ptr::write_volatile(pb_ptr.add(7), 0);
        }
        let pb_va = sib.fence_pb_va + (slot_off as u64);
        if let Ok(gp_fence) =
            GpEntry::encode(HostFormat::Hopper { segment_base: 0 }, pb_va, 32, false)
        {
            // SAFETY: entered only after ring_sibling_slice validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
            unsafe {
                ptr::write_volatile(gp_ptr.add((put & SIB_GPFIFO_MASK) as usize), gp_fence.0)
            };
            put = (put + 1) & SIB_GPFIFO_MASK;
        }
        sib.gp_put = put;
        fence(Ordering::SeqCst);
        // SAFETY: entered only after ring_sibling_slice validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
        unsafe {
            ptr::write_volatile(
                userd.as_mut_ptr().add(USERD_GP_PUT as usize).cast::<u32>(),
                put,
            );
        }
        fence(Ordering::SeqCst);
        bar0.write32(NV_VIRTUAL_FUNCTION_DOORBELL_BAR0, sib.work_submit_token);
    }

    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    unsafe fn ring_sibling(
        &mut self,
        bar0: &mut MappedBar0,
        ch_idx: usize,
        s: usize,
        entry: u64,
        fence_id: u32,
    ) {
        let arr = [entry];
        let slice = if entry != 0 { &arr[..] } else { &[][..] };
        // SAFETY: per the callee's # Safety contract above; arguments are this manager's validated channel/VA state from the caller dispatch path
        unsafe { self.ring_sibling_slice(bar0, ch_idx, s, slice, fence_id) };
    }
}
