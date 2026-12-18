//! ISR, DPC, control-interrupt v1, and DMA sync-notify helpers for the WDDM miniport.

use crate::dxgk::{ddi_count, DxgkArgCbNotifyInterruptData, DxgkInterface, WddmAdapterContext};
use crate::klog;
use crate::nt::{NtStatusRaw, Pvoid};
use core::sync::atomic::Ordering;
use nv_win_abi::NtStatus;
use nv_win_core::fence_tracker::{NodeFences, NODES as FENCE_NODES};

#[repr(C)]
struct SyncNotifyCtx {
    /// Fence state of the adapter this notification belongs to.
    fences: *const NodeFences,
    dxgk_interface: *const DxgkInterface,
    data: DxgkArgCbNotifyInterruptData,
}

unsafe extern "system" fn sync_notify_dma_completed(context: Pvoid) -> u8 {
    if context.is_null() {
        return 0;
    }
    // SAFETY: context is this driver's SyncNotifyCtx passed to DxgkCbSynchronizeExecution (null-checked immediately above); it stays alive until the callback returns
    let s = unsafe { &mut *context.cast::<SyncNotifyCtx>() };
    if s.data.interrupt_type == 1 {
        let node = s.data.node_ordinal as usize;
        let fence = s.data.submission_fence_id;
        // SAFETY: s.fences is the frozen NodeFences pointer stored in this driver's SyncNotifyCtx at submission time
        let fences = unsafe { &*s.fences };
        if !fences.accept_completion(node, fence) {
            return 0;
        }
    } else if s.data.interrupt_type == 2 {
        // DXGK_INTERRUPT_DMA_PREEMPTED:
        // +0x08 submission_fence_id = PreemptionFenceId
        // +0x0c node_ordinal        = LastCompletedFenceId
        // +0x10 engine_ordinal      = NodeOrdinal
        let node = s.data.engine_ordinal as usize;
        if node < FENCE_NODES {
            // SAFETY: s.fences is the frozen NodeFences pointer stored in this driver's SyncNotifyCtx at submission time
            s.data.node_ordinal = unsafe { &*s.fences }.last_notified(node);
        }
    }
    // SAFETY: s.dxgk_interface is the interface pointer stored in this driver's SyncNotifyCtx at submission time
    let iface = unsafe { &*s.dxgk_interface };
    if let Some(notify) = iface.dxgk_cb_notify_interrupt {
        // SAFETY: per the dxgk interface contract; iface was dereferenced from this driver's SyncNotifyCtx immediately above
        unsafe { notify(iface.device_handle, &s.data) };
    }
    if let Some(queue_dpc) = iface.dxgk_cb_queue_dpc {
        // SAFETY: per the dxgk interface contract; iface was dereferenced from this driver's SyncNotifyCtx immediately above
        let _ = unsafe { queue_dpc(iface.device_handle) };
    }
    1
}

/// Safely reports `DXGK_INTERRUPT_DMA_COMPLETED` + queues DPC at device DIRQL via
/// `DxgkCbSynchronizeExecution`. Must NOT hold `ctx.state_lock`.
#[inline(never)]
/// # Safety
/// ctx is this adapter's live context; the fence/channel state was validated by the caller poller loop before notification.
pub(in crate::dxgk) unsafe fn notify_dma_completed_sync(
    ctx: &WddmAdapterContext,
    fence_id: u32,
    node_ordinal: u32,
    engine_ordinal: u32,
) {
    if ctx
        .fences
        .is_stale_completion(node_ordinal as usize, fence_id)
    {
        return;
    }
    if (node_ordinal as usize) < ctx.last_completed_fence.len() {
        ctx.last_completed_fence[node_ordinal as usize].fetch_max(fence_id, Ordering::Release);
    }
    let Some(sync_exec) = ctx.dxgk_interface.dxgk_cb_synchronize_execution else {
        return;
    };
    let mut payload = SyncNotifyCtx {
        fences: &ctx.fences,
        dxgk_interface: &ctx.dxgk_interface,
        data: DxgkArgCbNotifyInterruptData {
            interrupt_type: 1, // DXGK_INTERRUPT_DMA_COMPLETED
            _pad0: 0,
            submission_fence_id: fence_id,
            node_ordinal,
            engine_ordinal,
            _pad1: 0,
            payload_tail: [0; 5],
        },
    };
    let mut ret: u8 = 0;
    // G6 seat 5-pre (C-3): bracket the DMA notify so the ISR defers any
    // CRTC_VSYNC notify until DMA completions have been reported first.
    crate::vblank_chain::note_dma_pending(&ctx.vblank_chain, 1);
    // SAFETY: sync_exec is the dxgk_cb_synchronize_execution callback from the copied DXGKRNL_INTERFACE obtained above; payload is stack SyncNotifyCtx storage kept alive until the callback returns
    unsafe {
        let _ = sync_exec(
            ctx.dxgk_interface.device_handle,
            sync_notify_dma_completed,
            (&mut payload as *mut SyncNotifyCtx).cast(),
            0,
            &mut ret,
        );
    }
    crate::vblank_chain::note_dma_pending(&ctx.vblank_chain, 0);
}

#[inline(never)]
/// # Safety
/// ctx is this adapter's live context; the fence/channel state was validated by the caller sync-exec callback path.
/// IRQL: DIRQL (called from the dxgkrnl synchronize-execution callback; must not sleep or take pageable locks).
pub(in crate::dxgk) unsafe fn notify_dma_preempted_sync(
    ctx: &WddmAdapterContext,
    preemption_fence_id: u32,
    node_ordinal: u32,
    engine_ordinal: u32,
    last_completed_fence_id: u32,
) {
    let Some(sync_exec) = ctx.dxgk_interface.dxgk_cb_synchronize_execution else {
        return;
    };
    let mut payload = SyncNotifyCtx {
        fences: &ctx.fences,
        dxgk_interface: &ctx.dxgk_interface,
        data: DxgkArgCbNotifyInterruptData {
            interrupt_type: 2, // DXGK_INTERRUPT_DMA_PREEMPTED
            _pad0: 0,
            // WDK DmaPreempted layout: +0x08 PreemptionFenceId, +0x0C LastCompletedFenceId,
            // +0x10 NodeOrdinal, +0x14 EngineOrdinal.
            submission_fence_id: preemption_fence_id,
            node_ordinal: last_completed_fence_id,
            engine_ordinal: node_ordinal,
            _pad1: engine_ordinal,
            payload_tail: [0; 5],
        },
    };
    let mut ret: u8 = 0;
    // SAFETY: sync_exec is the dxgk_cb_synchronize_execution callback from the copied DXGKRNL_INTERFACE obtained above; payload is stack SyncNotifyCtx storage kept alive until the callback returns
    unsafe {
        let _ = sync_exec(
            ctx.dxgk_interface.device_handle,
            sync_notify_dma_completed,
            (&mut payload as *mut SyncNotifyCtx).cast(),
            0,
            &mut ret,
        );
    }
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_control_interrupt(
    miniport_device_context: Pvoid,
    interrupt_type: u32,
    enable: u8,
) -> NtStatusRaw {
    klog::record(
        b"CtrlInt",
        u64::from(interrupt_type),
        u64::from(enable),
        0,
        0,
    );
    if miniport_device_context.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    let st = NtStatus::from_nv_status(
        ctx.wddm_state
            .control_interrupt(interrupt_type, enable != 0),
    );
    // `[V]`-model mirror (present_gate::note_control): vsync-kind enables
    // tracked for the scanline/vblank model; other kinds stay with
    // `wddm_state` only. Computed under the adapter lock, logged after it
    // (klog takes its own lock).
    let (mapped, en, allowed) = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        ctx.present_gate
            .note_control(interrupt_type, enable != 0, 0)
    };
    if mapped != 0 {
        klog::record(b"VsCtlMd", u64::from(interrupt_type), en, allowed, 0);
    }
    st.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_interrupt_routine(
    miniport_device_context: Pvoid,
    _message_number: u32,
) -> u8 {
    ddi_count(6);
    if miniport_device_context.is_null() {
        return 0;
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by
    // AddDevice for this adapter (null-checked above).
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // G6 ISR seat (DIRQL, lock-free): dismisses decoded PDISP heads, admits
    // proven retraces, issues CRTC_VSYNC NotifyInterrupt + QueueDpc, and
    // returns TRUE only after the dismiss (C-1/C-2/C-5). Never takes
    // `state_lock` here: doing so races the DISPATCH_LEVEL lock and can
    // trigger BUGCHECK 0x119 (the DMA serialization discipline below is
    // unchanged — DMA_COMPLETED still flows only through
    // `notify_dma_completed_sync`).
    crate::vblank_chain::isr_claim_and_notify(
        &ctx.vblank_chain,
        &mut ctx.bar0_map,
        &ctx.dxgk_interface,
    )
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_dpc_routine(miniport_device_context: Pvoid) {
    ddi_count(7);
    if miniport_device_context.is_null() {
        return;
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    let drain = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_at_dpc() };
        if !ctx.gsp_session.is_null() {
            // SAFETY: gsp_session is the live pool session allocated at AddDevice and non-null on the paths reaching here
            let gsp = unsafe { &mut *ctx.gsp_session };
            if gsp.ready {
                let _ = gsp.msgq_used(&ctx.bar0_map);
            }
        }
        ctx.wddm_state.record_dpc_completed();
        // G6 DPC seat 5a: replay proven entries through the owned chain
        // (sole authority) and collect notifies; flip-chain mutation here.
        crate::vblank_chain::drain_to_notify(&mut ctx.vblank_chain, &ctx.present_gate)
    };
    // G6 DPC seat 5b: emit deferred CRTC notifies after unlock (DMA-notify
    // ordering via the dma_pending bracket), then existing NotifyDpc below.
    crate::vblank_chain::emit_drain_notifies(ctx, &drain);
    if let Some(notify_dpc) = ctx.dxgk_interface.dxgk_cb_notify_dpc {
        // SAFETY: per notify_dpc's contract; device_handle comes from the copied DXGKRNL_INTERFACE
        unsafe { notify_dpc(ctx.dxgk_interface.device_handle) };
    }
}
