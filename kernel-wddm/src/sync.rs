//! Clean-room Windows kernel IRQL-safe spinlock wrappers (`ntoskrnl.exe`).
//!
//! Uses `KeInitializeSpinLock`, `KeAcquireSpinLockRaiseToDpc`, `KeReleaseSpinLock`,
//! `KeAcquireSpinLockAtDpcLevel`, `KeReleaseSpinLockFromDpcLevel`, and `KeGetCurrentIrql`
//! (all verified statically imported by `621.47` `nvlddmkm.sys` `[A]`).

use crate::nt::{
    KSpinLock, KeAcquireSpinLockAtDpcLevel, KeAcquireSpinLockRaiseToDpc, KeGetCurrentIrql,
    KeInitializeSpinLock, KeReleaseSpinLock, KeReleaseSpinLockFromDpcLevel, Kirql, DISPATCH_LEVEL,
};
use core::cell::UnsafeCell;

/// Non-pageable kernel spinlock suitable for synchronizing `WddmAdapterContext` across
/// `PASSIVE_LEVEL` DDIs and `DISPATCH_LEVEL` DPCs.
#[repr(C)]
pub struct SpinLock {
    raw: UnsafeCell<KSpinLock>,
}

// SAFETY: SpinLock only hands out access under the acquired KSPIN_LOCK; all raw access goes through the unsafe lock_* functions whose contracts require init-before-use.
unsafe impl Sync for SpinLock {}

impl SpinLock {
    pub const fn uninit() -> Self {
        Self {
            raw: UnsafeCell::new(0),
        }
    }

    /// Initializes the underlying `KSPIN_LOCK` via `KeInitializeSpinLock`.
    /// # Safety
    /// init must be called exactly once before any lock_* use and before the SpinLock is shared with other processors.
    pub unsafe fn init(&self) {
        // SAFETY: called exactly once on the uninitialized lock storage before any sharing or acquisition
        unsafe { KeInitializeSpinLock(self.raw.get()) };
    }

    /// Acquires the spinlock, raising IRQL to `DISPATCH_LEVEL` (`IRQL <= DISPATCH_LEVEL`).
    #[inline]
    /// # Safety
    /// The lock must have been initialized with init() before first use; acquisition raises IRQL to DISPATCH_LEVEL.
    pub unsafe fn lock_raise_to_dpc(&self) -> SpinLockGuard<'_> {
        // SAFETY: per this method's # Safety contract; the lock was initialized by init() before first use
        let old_irql = unsafe { KeAcquireSpinLockRaiseToDpc(self.raw.get()) };
        SpinLockGuard {
            lock: self,
            old_irql,
        }
    }

    /// Acquires the spinlock when already executing at `DISPATCH_LEVEL` (e.g., inside `DxgkDdiDpcRoutine`).
    #[inline]
    /// # Safety
    /// The lock must have been initialized with init() before first use, and the caller must already be at DISPATCH_LEVEL.
    pub unsafe fn lock_at_dpc(&self) -> SpinLockDpcGuard<'_> {
        // SAFETY: per this method's # Safety contract; the caller is already at DISPATCH_LEVEL and the lock was initialized by init()
        unsafe { KeAcquireSpinLockAtDpcLevel(self.raw.get()) };
        SpinLockDpcGuard { lock: self }
    }

    /// Returns the current processor IRQL (`KeGetCurrentIrql`).
    #[inline]
    pub fn current_irql() -> Kirql {
        // SAFETY: kernel API contract: safe to call on any thread at this IRQL; the result is only compared, never dereferenced
        unsafe { KeGetCurrentIrql() }
    }

    /// Returns true if the caller is currently at `DISPATCH_LEVEL` or higher.
    #[inline]
    pub fn at_or_above_dpc() -> bool {
        Self::current_irql() >= DISPATCH_LEVEL
    }
}

pub struct SpinLockGuard<'a> {
    lock: &'a SpinLock,
    old_irql: Kirql,
}

impl Drop for SpinLockGuard<'_> {
    #[inline]
    fn drop(&mut self) {
        // SAFETY: this guard owns the lock from its matching lock_* acquisition and releases it exactly once
        unsafe { KeReleaseSpinLock(self.lock.raw.get(), self.old_irql) };
    }
}

pub struct SpinLockDpcGuard<'a> {
    lock: &'a SpinLock,
}

impl Drop for SpinLockDpcGuard<'_> {
    #[inline]
    fn drop(&mut self) {
        // SAFETY: this guard owns the lock from its matching lock_* acquisition and releases it exactly once
        unsafe { KeReleaseSpinLockFromDpcLevel(self.lock.raw.get()) };
    }
}
