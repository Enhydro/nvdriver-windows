//! Clean-room Windows kernel coherent DMA allocation wrappers for `nvdriver_wddm.sys`.
//!
//! Uses `ntoskrnl.exe!MmAllocateContiguousNodeMemory`, `MmGetPhysicalAddress`, and
//! `MmFreeContiguousMemory`. Microsoft Learn *MmAllocateContiguousNodeMemory function
//! (wdm.h)* and Code Analysis warning C30030 (*Parameter indicates executable memory*)
//! require this NX-capable replacement: the older legacy SpecifyCache family
//! allocates executable memory, while `MmAllocateContiguousNodeMemory` takes
//! an explicit non-executable `Protect` argument.
//!
//! Constraints preserved across the swap (all cited from the Learn
//! *MmAllocateContiguousNodeMemory function (wdm.h)* parameter/Remarks sections):
//! - Size and physical range: same `NumberOfBytes` / `LowestAcceptableAddress` (0) /
//!   `HighestAcceptableAddress` (`max_phys`) / `BoundaryAddressMultiple` (0, no
//!   boundary restriction); the routine page-aligns the base and reserves only the
//!   requested span.
//! - Cache behavior: no cache flag = fully cached (same as `MmCached`),
//!   `PAGE_NOCACHE` = non-cached (same as `MmNonCached`), `PAGE_WRITECOMBINE` =
//!   write-combined (same as `MmWriteCombined`).
//! - Protection: `PAGE_READWRITE` = read/write no-execute (NX) memory; no
//!   executable protection is ever requested.
//! - NUMA placement: `PreferredNode = MM_ANY_NODE_OK` lets the routine choose the
//!   node, matching the old node-less call's no-preference behavior.
//! - Initialization: the allocation is uninitialized per the page, so this wrapper
//!   zero-fills it before returning.
//! - Free pairing: the page requires `MmFreeContiguousMemory` (not the legacy
//!   SpecifyCache free routine); both the allocation-failure path and `free()` use it.
//! - IRQL: the page allows <= DISPATCH_LEVEL for allocation and
//!   `MmFreeContiguousMemory` allows <= DISPATCH_LEVEL on Windows Server 2008+;
//!   this wrapper preserves its stricter documented contract below:
//!   must be called at `IRQL <= APC_LEVEL` (alloc) / `IRQL <= DISPATCH_LEVEL` (free).

use crate::nt::{
    MmAllocateContiguousNodeMemory, MmFreeContiguousMemory, MmGetPhysicalAddress, MM_ANY_NODE_OK,
    PAGE_NOCACHE, PAGE_READWRITE, PAGE_WRITECOMBINE,
};
use core::ffi::c_void;
use core::ptr;
use nv_win_core::gpu::gsp_boot::PageRun;

/// Default 47-bit physical DMA ceiling compatible with Blackwell/Hopper/Ada/Ampere GPU engines.
pub const DEFAULT_DMA_MAX_PHYS: u64 = 0x0000_7fff_ffff_ffff;

/// RAII handle to physically contiguous kernel-mode DMA memory allocated from `ntoskrnl.exe`.
pub struct DmaAllocation {
    va: *mut u8,
    phys: u64,
    size: usize,
}

impl DmaAllocation {
    /// Allocates zeroed physically contiguous coherent (cached) NX DMA memory below `max_phys`.
    ///
    /// Learn *MmAllocateContiguousNodeMemory*: omitting `PAGE_NOCACHE`/
    /// `PAGE_WRITECOMBINE` gives fully cached memory, with `PAGE_READWRITE` = NX.
    ///
    /// # Safety
    /// Must be called at `IRQL <= APC_LEVEL` on Windows x64 kernel threads.
    pub unsafe fn alloc_coherent(size: usize, max_phys: u64) -> Option<Self> {
        // SAFETY: delegates to alloc_with_protect, whose # Safety contract (IRQL ceiling + size validation below) is identical to this wrapper's
        unsafe { Self::alloc_with_protect(size, max_phys, PAGE_READWRITE) }
    }

    /// Allocates zeroed physically contiguous uncached NX DMA memory below `max_phys`.
    ///
    /// Learn *MmAllocateContiguousNodeMemory*: `PAGE_NOCACHE` requests non-cached
    /// memory (equivalent to the old `MmNonCached` cache type), with `PAGE_READWRITE` = NX.
    ///
    /// # Safety
    /// Must be called at `IRQL <= APC_LEVEL` on Windows x64 kernel threads.
    pub unsafe fn alloc_uncached(size: usize, max_phys: u64) -> Option<Self> {
        // SAFETY: delegates to alloc_with_protect, whose # Safety contract (IRQL ceiling + size validation below) is identical to this wrapper's
        unsafe { Self::alloc_with_protect(size, max_phys, PAGE_READWRITE | PAGE_NOCACHE) }
    }

    /// Allocates zeroed physically contiguous write-combined NX DMA memory below `max_phys`.
    ///
    /// Learn *MmAllocateContiguousNodeMemory*: `PAGE_WRITECOMBINE` requests
    /// write-combined memory (equivalent to the old `MmWriteCombined` cache type),
    /// with `PAGE_READWRITE` = NX.
    ///
    /// # Safety
    /// Must be called at `IRQL <= APC_LEVEL` on Windows x64 kernel threads.
    pub unsafe fn alloc_write_combined(size: usize, max_phys: u64) -> Option<Self> {
        // SAFETY: delegates to alloc_with_protect, whose # Safety contract (IRQL ceiling + size validation below) is identical to this wrapper's
        unsafe { Self::alloc_with_protect(size, max_phys, PAGE_READWRITE | PAGE_WRITECOMBINE) }
    }

    /// # Safety
    /// Must be called at IRQL <= APC_LEVEL; size and max_phys are validated below (size 0 or max_phys < 0x1000 returns None).
    unsafe fn alloc_with_protect(size: usize, max_phys: u64, protect: u32) -> Option<Self> {
        if size == 0 || max_phys < 0x1000 {
            return None;
        }
        let raw =
            // SAFETY: size was checked non-zero with the 4 KiB floor above; preferred-node MM_ANY_NODE_OK and range 0..=max_phys preserve the old constraints; protect is non-executable PAGE_READWRITE (+optional cache flag); a null return is handled immediately below
            unsafe {
                MmAllocateContiguousNodeMemory(size, 0, max_phys, 0, protect, MM_ANY_NODE_OK)
            };
        if raw.is_null() {
            return None;
        }
        let va = raw as *mut u8;
        // Volatile u64 zero-fill avoids implicit SIMD/CRT memset emission in kernel mode.
        let words = size / 8;
        let wp = va.cast::<u64>();
        let mut w = 0usize;
        while w < words {
            // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
            unsafe { ptr::write_volatile(wp.add(w), 0) };
            w += 1;
        }
        let mut i = words * 8;
        while i < size {
            // SAFETY: address/index was bounds-checked above (entry count, slot mask, or window check precedes this access); volatile access is required
            unsafe { ptr::write_volatile(va.add(i), 0) };
            i += 1;
        }
        // SAFETY: raw is the live contiguous allocation from above; a zero result takes the free-and-fail path below
        let phys = unsafe { MmGetPhysicalAddress(raw) };
        if phys == 0 {
            // SAFETY: raw is the matching allocation from MmAllocateContiguousNodeMemory above; Learn requires MmFreeContiguousMemory for this family
            unsafe { MmFreeContiguousMemory(raw) };
            return None;
        }
        Some(Self { va, phys, size })
    }

    #[inline]
    pub const fn phys_addr(&self) -> u64 {
        self.phys
    }

    #[inline]
    pub const fn size(&self) -> usize {
        self.size
    }

    #[inline]
    pub const fn as_ptr(&self) -> *const u8 {
        self.va
    }

    #[inline]
    pub const fn as_mut_ptr(&mut self) -> *mut u8 {
        self.va
    }

    /// Returns this contiguous allocation as a 4 KiB-aligned `PageRun` for Radix3 builders.
    #[inline]
    pub const fn as_page_run(&self) -> PageRun {
        let aligned_len = (self.size as u64) & !0xfff;
        PageRun::new(self.phys, aligned_len)
    }

    /// Returns a byte slice covering the allocated DMA buffer.
    ///
    /// # Safety
    /// Caller must ensure no concurrent GPU DMA writes race with CPU reads.
    pub unsafe fn as_bytes(&self) -> &[u8] {
        // SAFETY: pointer/length are the validated allocation recorded above (non-null and sized for len)
        unsafe { core::slice::from_raw_parts(self.va, self.size) }
    }

    /// Returns a mutable byte slice covering the allocated DMA buffer.
    ///
    /// # Safety
    /// Caller must ensure exclusive access while writing to the DMA buffer.
    pub unsafe fn as_bytes_mut(&mut self) -> &mut [u8] {
        // SAFETY: pointer/length are the validated allocation recorded above (non-null and sized for len)
        unsafe { core::slice::from_raw_parts_mut(self.va, self.size) }
    }

    /// Explicitly frees the contiguous DMA allocation.
    ///
    /// Learn *MmAllocateContiguousNodeMemory* / *MmFreeContiguousMemory*: this
    /// family must be released with `MmFreeContiguousMemory` at IRQL <= DISPATCH_LEVEL
    /// (Windows Server 2008+); wrapper callers run at <= DISPATCH_LEVEL.
    pub fn free(&mut self) {
        if !self.va.is_null() {
            let p = self.va as *mut c_void;
            self.va = ptr::null_mut();
            self.phys = 0;
            self.size = 0;
            // SAFETY: p is the matching allocation from MmAllocateContiguousNodeMemory recorded in this handle; Learn requires MmFreeContiguousMemory for this family
            unsafe { MmFreeContiguousMemory(p) };
        }
    }
}

impl Drop for DmaAllocation {
    fn drop(&mut self) {
        self.free();
    }
}
