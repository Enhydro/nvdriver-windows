use super::layout::{MAX_HW_CHANNELS, MAX_HW_VASPACES};
use super::mmu::now_us;
use super::types::HwExecManager;
use crate::gsp_session::GspRuntimeSession;
use crate::nt::{ExAllocatePool2, ExFreePoolWithTag, NVWIN_POOL_TAG, POOL_FLAG_NON_PAGED};
use crate::pci::MappedBar0;
use core::mem::size_of;
use core::ptr;

impl HwExecManager {
    /// Allocates and zero-initializes `HwExecManager` in NonPagedPool.
    #[inline(never)]
    /// # Safety
    /// Returns null on allocation failure; the caller must treat the result as uninitialized storage and initialize it before any other use.
    pub unsafe fn alloc_uninit() -> *mut Self {
        let raw =
            // SAFETY: allocation size was validated above; the returned pointer is null-checked immediately below before any use
            unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, size_of::<Self>(), NVWIN_POOL_TAG) };
        if raw.is_null() {
            return ptr::null_mut();
        }
        let p = raw.cast::<Self>();
        // SAFETY: entered only after alloc_uninit validated its pointer/length preconditions at entry above; accesses below stay within those validated objects
        unsafe {
            ptr::write_bytes(p, 0, 1);
            (*p).next_rm_handle = 0x7700_0001;
        }
        p
    }

    #[inline]
    pub(in crate::hw_exec) fn alloc_rm_handle(&mut self) -> u32 {
        let h = self.next_rm_handle;
        self.next_rm_handle = self.next_rm_handle.wrapping_add(1);
        if self.next_rm_handle < 0x7700_0001 {
            self.next_rm_handle = 0x7700_0001;
        }
        h
    }

    /// Finds the active `HwChannel` index for `context_handle`.
    pub fn find_channel(&self, context_handle: u32) -> Option<usize> {
        for i in 0..MAX_HW_CHANNELS {
            if self.channels[i].in_use
                && self.channels[i].ready
                && self.channels[i].context_handle == context_handle
            {
                return Some(i);
            }
        }
        None
    }

    /// Tears down all live channels & VASpaces and frees the `HwExecManager` pool block.
    /// IRQL: PASSIVE_LEVEL. `deadline_ms` is an absolute stop-budget tick
    /// (`StopBudget::deadline_ms`, `KeQueryUnbiasedInterruptTime/10_000`);
    /// `u64::MAX` means no deadline (ordinary destroy paths). When finite,
    /// the session RPC deadline is armed for the duration and the loops
    /// stop starting new channel/vaspace RPCs past it: remaining manager
    /// state is abandoned with the pool block (leaked DMA descriptors,
    /// never freed under a live GSP) instead of serially timing out.
    #[inline(never)]
    /// # Safety
    /// The caller must uphold the validity preconditions documented at the call sites in this module (live session/mapping objects and validated indices/handles).
    pub unsafe fn teardown_and_free(
        ptr: *mut Self,
        mut gsp: Option<&mut GspRuntimeSession>,
        bar0: &mut MappedBar0,
        deadline_ms: u64,
    ) {
        if ptr.is_null() {
            return;
        }
        if deadline_ms != u64::MAX {
            if let Some(g) = gsp.as_deref_mut() {
                g.rpc_deadline_us = deadline_ms.saturating_mul(1_000);
            }
        }
        {
            // SAFETY: ptr null-checked immediately above; it owns the pool-allocated manager being torn down and freed exactly once in this call
            let mgr = unsafe { &mut *ptr };
            for i in 0..MAX_HW_CHANNELS {
                if deadline_ms != u64::MAX && now_us() / 10_000 >= deadline_ms {
                    break;
                }
                if mgr.channels[i].in_use {
                    let h = mgr.channels[i].context_handle;
                    // SAFETY: per the callee's # Safety contract above; arguments are this manager's validated channel/VA state from the caller dispatch path
                    unsafe { mgr.destroy_channel(gsp.as_deref_mut(), bar0, h) };
                }
            }
            for i in 0..MAX_HW_VASPACES {
                if deadline_ms != u64::MAX && now_us() / 10_000 >= deadline_ms {
                    break;
                }
                if mgr.vaspaces[i].in_use {
                    if let Some(g) = gsp.as_deref_mut() {
                        if g.ready && mgr.vaspaces[i].gsp_vaspace_handle != 0 {
                            let _ = g.forward_rm_free_live(
                                bar0,
                                g.static_info.internal_client,
                                g.static_info.internal_device,
                                mgr.vaspaces[i].gsp_vaspace_handle,
                            );
                        }
                    }
                    mgr.vaspaces[i].pd4_dma.take();
                    mgr.vaspaces[i].pd3_dma.take();
                    mgr.vaspaces[i].kmd_pd1_dma.take();
                    mgr.vaspaces[i].kmd_pd0_dma.take();
                    mgr.vaspaces[i].kmd_pt_dma.take();
                    for pt in &mut mgr.vaspaces[i].kmd_gr_pts {
                        pt.take();
                    }
                    mgr.vaspaces[i].in_use = false;
                }
            }
            for b in &mut mgr.gr_global.bufs {
                b.take();
            }
            mgr.gr_global.queried = false;
            mgr.gr_global.initialized = false;
        }
        if let Some(g) = gsp.as_deref_mut() {
            g.rpc_deadline_us = 0;
        }
        // SAFETY: pointer came from the matching pool allocation and is freed exactly once on this path
        unsafe { ExFreePoolWithTag(ptr.cast(), NVWIN_POOL_TAG) };
    }
}
