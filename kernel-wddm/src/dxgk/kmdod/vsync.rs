//! Software VSync source for the display-only miniport.
//!
//! `[A]` kd (run #64): dxgkrnl's `BLTQUEUE` enables VSync via `DxgkDdiControlInterrupt(DXGK_INTERRUPT_DISPLAYONLY_VSYNC=5)`
//! and arms a watchdog (`BLTQUEUE::ProcessVSyncTdrWorker` -> `DXGDODPRESENT::TriggerDisplayOnlyTdr` after
//! `g_TdrConfig+0xC` seconds); without VSync notifications the adapter is torn down by
//! `DXGADAPTER::PresentDisplayOnlyRecoveryWorker` (`CM_PROB_FAILED_POST_START`). The panel refresh is inherited from
//! the firmware modeset (1080p60), so a 60 Hz timer stands in for the display interrupt: timer DPC ->
//! `DxgkCbSynchronizeExecution` (DIRQL) -> `DxgkCbNotifyInterrupt{DISPLAYONLY_VSYNC, VidPnTargetId}` + `DxgkCbQueueDpc`.
//! IRQL: `ControlInterrupt` runs at PASSIVE..DIRQL as called by dxgkrnl; the timer DPC at DISPATCH_LEVEL.

use super::super::{DxgkArgCbNotifyInterruptData, WddmAdapterContext};
use crate::klog;
use crate::nt::{
    ExAllocatePool2, ExFreePoolWithTag, KeCancelTimer, KeFlushQueuedDpcs, KeInitializeDpc,
    KeInitializeTimerEx, KeSetCoalescableTimer, Pvoid, NVWIN_POOL_TAG, POOL_FLAG_NON_PAGED,
};
use core::ptr;
use core::sync::atomic::{AtomicBool, AtomicPtr, AtomicU32, Ordering};

/// `DXGK_INTERRUPT_DISPLAYONLY_VSYNC`.
pub const INTERRUPT_DISPLAYONLY_VSYNC: u32 = 5;
/// `DXGK_INTERRUPT_CRTC_VSYNC` (full WDDM miniport).
pub const INTERRUPT_CRTC_VSYNC: u32 = 3;
/// Interrupt type delivered by the timer (3 for the full miniport, 5 for display-only).
static ITYPE: AtomicU32 = AtomicU32::new(INTERRUPT_DISPLAYONLY_VSYNC);
/// VidPn target id reported by `ChildRelations` (see `KdEnum` dump: target `0x100`).
const TARGET_ID: u32 = 0x100;
const TIMER_OFF: usize = 0;
const DPC_OFF: usize = 0x40;
const BLOCK_SIZE: usize = 0x100;

static BLOCK: AtomicPtr<u8> = AtomicPtr::new(ptr::null_mut());
static CTX: AtomicPtr<WddmAdapterContext> = AtomicPtr::new(ptr::null_mut());
static RUNNING: AtomicBool = AtomicBool::new(false);
static TICKS: AtomicU32 = AtomicU32::new(0);

/// Runs at DIRQL via `DxgkCbSynchronizeExecution`.
unsafe extern "system" fn sync_notify(_context: Pvoid) -> u8 {
    let ctx = CTX.load(Ordering::Acquire);
    if ctx.is_null() {
        return 0;
    }
    // SAFETY: CTX was loaded and null-checked immediately above; the stored adapter context stays alive (owned by the adapter) for this callback
    let ctx = unsafe { &*ctx };
    let itype = ITYPE.load(Ordering::Acquire);
    // `DXGKARGCB_NOTIFY_INTERRUPT_DATA` is much larger than the 0x40 bytes of `DxgkArgCbNotifyInterruptData`
    // (the union has many arms and `Flags` follows it), and dxgkrnl reads `Flags` (ValidPhysicalAdapterMask).
    // A truncated stack copy let it read garbage: bugcheck 0x119 param1=6 (NULL PhysicalAdapterMask) in #138.
    // Use a zeroed 0x100-byte buffer. Union arm +0x08: DisplayOnlyVsync/CrtcVsync.VidPnTargetId; CrtcVsync also has
    // PhysicalAddress at +0x10 (dxgkrnl expects non-NULL) and PhysicalAdapterMask at +0x18 (0).
    let mut buf = [0u64; 32];
    buf[0] = u64::from(itype);
    buf[1] = u64::from(TARGET_ID);
    if itype == INTERRUPT_CRTC_VSYNC {
        buf[2] = 0x1000;
    }
    let data = buf.as_mut_ptr().cast::<DxgkArgCbNotifyInterruptData>();
    if let Some(notify) = ctx.dxgk_interface.dxgk_cb_notify_interrupt {
        // SAFETY: notify callback from the copied DXGKRNL_INTERFACE, Some-checked immediately above; data is the zeroed stack buffer built above
        unsafe { notify(ctx.dxgk_interface.device_handle, data) };
    }
    if let Some(queue) = ctx.dxgk_interface.dxgk_cb_queue_dpc {
        // SAFETY: queue-dpc callback from the copied DXGKRNL_INTERFACE, Some-checked immediately above
        unsafe { queue(ctx.dxgk_interface.device_handle) };
    }
    1
}

/// Timer DPC (DISPATCH_LEVEL).
unsafe extern "system" fn timer_dpc(_dpc: Pvoid, _ctx: Pvoid, _a1: Pvoid, _a2: Pvoid) {
    if !RUNNING.load(Ordering::Acquire) {
        return;
    }
    let ctx_raw = CTX.load(Ordering::Acquire);
    if ctx_raw.is_null() {
        return;
    }
    // SAFETY: CTX was loaded and null-checked immediately above; the stored adapter context stays alive (owned by the adapter) for this callback
    let ctx = unsafe { &*ctx_raw };
    if let Some(sync) = ctx.dxgk_interface.dxgk_cb_synchronize_execution {
        let mut ret = 0u8;
        // SAFETY: sync is dxgk_cb_synchronize_execution, Some-checked immediately above; sync_notify runs at DIRQL with this adapter's context
        unsafe {
            sync(
                ctx.dxgk_interface.device_handle,
                sync_notify,
                ptr::null_mut(),
                0,
                &mut ret,
            )
        };
        let n = TICKS.fetch_add(1, Ordering::Relaxed);
        if n < 3 || n % 600 == 0 {
            klog::record(b"KdVsync", u64::from(n), u64::from(ret), 0, 0);
        }
        // `[V]`-model vblank accounting at notify cadence
        // (present_gate::tick_vblank): advances the model scanline/vblank
        // state that `DxgkDdiGetScanLine` reads back. No HW touched; the
        // returned plan is intentionally dropped — real scanout kicks
        // belong to gate 5 (KMD lead). Under the adapter lock (DISPATCH_LEVEL
        // here, same as `dpc_routine`).
        {
            // SAFETY: ctx_raw was loaded and null-checked by the caller branch above; mutable access is under the state_lock acquired immediately below
            let ctxm = unsafe { &mut *ctx_raw };
            // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
            let _guard = unsafe { ctxm.state_lock.lock_at_dpc() };
            ctxm.present_gate.tick_vblank();
        }
    }
}

/// Starts (`enable`) or stops the 60 Hz display-only VSync timer for `ctx`.
/// # Safety
/// ctx is the live adapter context stored by the caller (null-checked by kmdod_control_interrupt); called at PASSIVE_LEVEL.
pub unsafe fn control(ctx: *mut WddmAdapterContext, enable: bool) {
    // SAFETY: per control_type's contract; ctx was validated by the caller (kmdod_control_interrupt)
    unsafe { control_type(ctx, enable, INTERRUPT_DISPLAYONLY_VSYNC) }
}

/// Starts or stops the 60 Hz software VSync timer delivering interrupt type `itype`.
/// Must be called at PASSIVE_LEVEL (stop flushes queued DPCs).
/// # Safety
/// Must be called at PASSIVE_LEVEL (stop flushes queued DPCs); ctx is validated by the caller.
pub unsafe fn control_type(ctx: *mut WddmAdapterContext, enable: bool, itype: u32) {
    klog::record(b"KdVsCtl", u64::from(enable), u64::from(itype), 0, 0);
    if enable {
        ITYPE.store(itype, Ordering::Release);
    }
    if enable {
        if RUNNING.load(Ordering::Acquire) {
            return;
        }
        let mut blk = BLOCK.load(Ordering::Acquire);
        if blk.is_null() {
            blk =
                // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
                unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, BLOCK_SIZE, NVWIN_POOL_TAG) }.cast();
            if blk.is_null() {
                return;
            }
            // SAFETY: blk is the non-null checked pool block immediately above; timer/DPC objects are initialized in place at fixed offsets
            unsafe {
                KeInitializeTimerEx(blk.add(TIMER_OFF).cast(), 0);
                KeInitializeDpc(blk.add(DPC_OFF).cast(), timer_dpc, ptr::null_mut());
            }
            BLOCK.store(blk, Ordering::Release);
        }
        CTX.store(ctx, Ordering::Release);
        RUNNING.store(true, Ordering::Release);
        // Relative due time (negative, 100 ns units) 16 ms, period 16 ms (~62 Hz), 1 ms tolerance.
        // SAFETY: timer/DPC objects were initialized in the checked pool block immediately above; PASSIVE_LEVEL set
        unsafe {
            KeSetCoalescableTimer(
                blk.add(TIMER_OFF).cast(),
                -160_000,
                16,
                1,
                blk.add(DPC_OFF).cast(),
            )
        };
    } else {
        stop();
    }
}

/// Cancels the timer and waits for a running DPC (called from `StopDevice`).
pub fn stop() {
    RUNNING.store(false, Ordering::Release);
    let blk = BLOCK.load(Ordering::Acquire);
    if !blk.is_null() {
        // SAFETY: blk was null-checked immediately above; cancel/flush operate on this driver's own timer block
        unsafe {
            KeCancelTimer(blk.add(TIMER_OFF).cast());
            KeFlushQueuedDpcs();
        }
    }
    CTX.store(ptr::null_mut(), Ordering::Release);
}

/// Frees the timer block (unload path; not used while the driver stays loaded).
#[allow(dead_code)]
pub fn free() {
    stop();
    let blk = BLOCK.swap(ptr::null_mut(), Ordering::AcqRel);
    if !blk.is_null() {
        // SAFETY: blk is this driver's timer block from ExAllocatePool2, freed exactly once on the unload path
        unsafe { ExFreePoolWithTag(blk.cast(), NVWIN_POOL_TAG) };
    }
}
