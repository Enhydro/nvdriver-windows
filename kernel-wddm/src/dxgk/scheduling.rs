//! Scheduling, hardware-queue, submit/preempt, and completion-poller DDIs.

use crate::dxgk::{
    ddi_count, notify_dma_completed_sync, notify_dma_preempted_sync, publish_tdr_dbg_mirrors,
    record_if_changed, tdr_outcome_status, umd_private, DxgkArgCreateHwQueue,
    DxgkArgPreemptCommand, DxgkArgSignalMonitoredFence, DxgkArgSubmitCommand,
    DxgkArgSubmitCommandToHwQueue, DxgkArgSubmitCommandVirtual, PendingD3dSub, WddmAdapterContext,
    WddmContextWrapper, WddmHwQueueWrapper,
};
use crate::klog;
use crate::nt::{
    ExAllocatePool2, ExFreePoolWithTag, Handle, KeDelayExecutionThread,
    KeQueryUnbiasedInterruptTime, KeWaitForSingleObject, NtStatusRaw, ObReferenceObjectByHandle,
    ObfDereferenceObject, PsCreateSystemThread, PsTerminateSystemThread, Pvoid, ZwClose,
    NVWIN_POOL_TAG, POOL_FLAG_NON_PAGED,
};
use core::mem::size_of;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use nv_win_abi::le::{u32_at, u64_at};
use nv_win_abi::NtStatus;
use nv_win_core::gpu::chip_arch::ArchFamily;

/// `DxgkDdiQueryDependentEngineGroup`. IRQL: PASSIVE_LEVEL [D].
/// Contract [D]: must return STATUS_SUCCESS; the mask is a
/// ULONGLONG including the reset node itself. The previous u32
/// write truncated the mask field and left its upper half
/// untouched; now the full u64 verdict from
/// `submit_model::dependent_node_mask` is written.
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_query_dependent_engine_group(
    _miniport_device_context: Pvoid,
    p_args: Pvoid,
) -> NtStatusRaw {
    if !p_args.is_null() {
        // SAFETY: p_args non-null; DXGKARG_QUERYDEPENDENTENGINEGROUP
        // prefix (NodeOrdinal@+0, EngineOrdinal@+4, mask@+8) is
        // documented [D]; unaligned accesses are alignment-safe.
        let (node, engine) = unsafe {
            (
                core::ptr::read_unaligned(p_args.cast::<u32>()),
                core::ptr::read_unaligned(p_args.cast::<u8>().add(4).cast::<u32>()),
            )
        };
        let mask = nv_win_core::gpu::submit_model::dependent_node_mask(node);
        // SAFETY: same non-null documented block as the reads above;
        // the u64 write covers exactly the mask field at +8.
        unsafe { core::ptr::write_unaligned(p_args.cast::<u8>().add(8).cast::<u64>(), mask) };
        klog::record(b"DdiQDEG", u64::from(node), u64::from(engine), mask, 0);
    }
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiRender`. IRQL: PASSIVE_LEVEL [D]. Contract [D]: before
/// returning, the driver must set `pDmaBuffer` to the next empty
/// byte after the last byte written (or one past the buffer if no
/// space). The previous handler returned SUCCESS having written
/// nothing and advanced nothing, so a Render-path present computed
/// a zero-length DMA buffer. Now emits the same 16-byte NOP sled
/// as the Present CDD path (`advance_dma_nop` precedent) when the
/// buffer has room, and advances `pDmaBuffer` by 16.
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_render(
    h_context: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if h_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // Layout: pinned 112-byte DXGKARG_RENDER mirror in nv_win_abi::wddm_args
    // (pDmaBuffer@+16/DmaSize@+24 asserted there [D]).
    let parsed = {
        // SAFETY: args non-null (checked above); read_unaligned is alignment-safe.
        unsafe { core::ptr::read_unaligned(args.cast::<nv_win_abi::wddm_args::DxgkArgRender>()) }
    };
    let mut advanced = 0u64;
    if parsed.dma_buffer != 0 && parsed.dma_size >= 16 {
        let dma = parsed.dma_buffer as *mut u8;
        // SAFETY: dma_buffer non-null, dma_size >= 16 checked
        // above; write stays in-buffer, pointer field at pinned +16.
        unsafe {
            core::ptr::write_bytes(dma, 0, 16);
            core::ptr::write_unaligned(
                args.cast::<u8>().add(16).cast::<u64>(),
                parsed.dma_buffer + 16,
            );
        }
        advanced = 1;
    }
    klog::record(
        b"DdiRender",
        u64::from(parsed.dma_size),
        advanced,
        u64::from(parsed.command_length),
        0,
    );
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiPresentToHwQueue`. IRQL: PASSIVE_LEVEL [D]. Honest
/// refusal (G6-8): the previous SUCCESS claimed "successfully
/// copied the content" [D] while dropping the present and its
/// fence unsignalled. STATUS_NOT_SUPPORTED is not in the
/// documented return table (noted in ACTIVATION_FAILURE_AUDIT.md);
/// it is chosen over a fake copy so the failure is visible to
/// dxgkrnl/DWM instead of a silent black frame or a fence wait.
/// `CreateHwQueue`/submit-to-queue are unchanged.
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_present_to_hw_queue(
    h_hw_queue: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if h_hw_queue.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // Diagnostic (P-Pi-05 audit): record the first calls so a guest
    // klog shows whether DWM/WARP presents take this path at all.
    static PRES_HWQ_LOG: AtomicU32 = AtomicU32::new(0);
    if PRES_HWQ_LOG.fetch_add(1, Ordering::Relaxed) < 6 {
        // Layout of DXGKARG_PRESENTTOHWQUEUE is not mirrored in nv-win-abi;
        // best-effort unaligned u64 reads of the first 0x20 bytes, diagnostics only.
        // SAFETY: `args` is non-null (checked above) and dxgkrnl-owned.
        let q = |o: usize| unsafe { args.cast::<u8>().add(o).cast::<u64>().read_unaligned() };
        klog::record(b"PresHwQ", q(0x00), q(0x08), q(0x10), q(0x18));
    }
    NtStatus::NOT_SUPPORTED.raw()
}

/// Dedicated PASSIVE_LEVEL kernel thread that polls asynchronous GPU channel semaphores
/// and notifies `dxgkrnl` via `DxgkCbNotifyInterrupt(DXGK_INTERRUPT_DMA_COMPLETED)` as soon
/// as hardware completes each submission. Keeps `DxgkDdiSubmitCommandVirtual` non-blocking
/// so `GR0` and `COPY0` can pipeline concurrently without deadlocking `dxgmms2`.
/// IRQL: PASSIVE_LEVEL (dedicated kernel poller thread; waits with KeDelayExecutionThread).
unsafe extern "system" fn hw_completion_poller(start_ctx: Pvoid) {
    if start_ctx.is_null() {
        // SAFETY: terminal exit of this driver's own poller thread; never returns
        unsafe { PsTerminateSystemThread(0) };
        return;
    }
    // SAFETY: pointer was validated at handler entry and the object stays valid for this call
    let ctx = unsafe { &mut *(start_ctx.cast::<WddmAdapterContext>()) };
    while ctx.poller_stop.load(Ordering::Acquire) == 0 {
        // R6: transient TDR pause gate — skip notify/submit polling
        // while ResetFromTimeout runs; Restart/Stop/Remove clear it.
        if ctx.tdr_active.load(Ordering::Acquire) != 0 {
            let interval: i64 = -10_000;
            // SAFETY: the LARGE_INTEGER timeout is stack storage initialized above; PASSIVE_LEVEL wait
            unsafe { KeDelayExecutionThread(0, 0, &interval) };
            continue;
        }
        let mut any_pending = false;
        if !ctx.hw_exec.is_null() {
            // SAFETY: pointer was validated at handler entry and the object stays valid for this call
            let hw = unsafe { &*ctx.hw_exec };
            hw.poller_epoch.fetch_add(1, Ordering::AcqRel);
            // SAFETY: kernel API contract: safe to call on any thread at this IRQL; the result is only compared arithmetically
            let now_us = unsafe { KeQueryUnbiasedInterruptTime() / 10 };
            for ch in hw.channels.iter() {
                let sem_va = ch.sem_cpu_va.load(Ordering::Acquire);
                if sem_va == 0 {
                    continue;
                }
                let sub = ch.submitted_fence.load(Ordering::Acquire);
                let not = ch.notified_fence.load(Ordering::Acquire);
                if sub != not && sub.wrapping_sub(not) < 0x8000_0000 {
                    any_pending = true;
                    // SAFETY: semaphore VA comes from the live channel state (nonzero checked by the caller branch); volatile fence read
                    let cur = unsafe { core::ptr::read_volatile(sem_va as *const u64) } as u32;
                    let mut all_sibs_done = true;
                    let mut s = 0usize;
                    while s < ch.siblings.len() {
                        let target_s = ch.siblings[s].submitted_fence.load(Ordering::Acquire);
                        if target_s != 0 {
                            let sv = ch.siblings[s].sem_cpu_va.load(Ordering::Acquire);
                            if sv != 0 {
                                let cs =
                                    // SAFETY: semaphore VA comes from the live channel state (nonzero checked by the caller branch); volatile fence read
                                    unsafe { core::ptr::read_volatile(sv as *const u64) } as u32;
                                if cs.wrapping_sub(target_s) >= 0x8000_0000 {
                                    all_sibs_done = false;
                                    break;
                                }
                            }
                        }
                        s += 1;
                    }
                    if cur != not && cur.wrapping_sub(not) < 0x8000_0000 && all_sibs_done {
                        let done = if cur.wrapping_sub(sub) < 0x8000_0000 {
                            sub
                        } else {
                            cur
                        };
                        if ctx.tdr_active.load(Ordering::Acquire) == 0
                            && ch
                                .notified_fence
                                .compare_exchange(not, done, Ordering::AcqRel, Ordering::Acquire)
                                .is_ok()
                        {
                            if done == sub {
                                ch.stall_fence.store(0, Ordering::Release);
                            }
                            let eng = ch.engine_ordinal.load(Ordering::Acquire);
                            // SAFETY: per notify_dma_completed_sync's contract; ctx/channel/fence state validated by the poller loop above
                            unsafe { notify_dma_completed_sync(ctx, done, ch.node_ordinal, eng) };
                        }
                    } else {
                        let since = ch.pending_since_us.load(Ordering::Acquire);
                        if now_us.saturating_sub(since) > 500_000
                            && ch.hung_logged.swap(1, Ordering::AcqRel) == 0
                        {
                            klog::record(
                                b"HwHung",
                                u64::from(ch.node_ordinal),
                                u64::from(sub),
                                u64::from(cur),
                                u64::from(ch.stall_fence.load(Ordering::Acquire)),
                            );
                            klog::record_u64x2(
                                b"HwSgp",
                                ch.stall_gp0.load(Ordering::Acquire),
                                ch.stall_gp1.load(Ordering::Acquire),
                            );
                            klog::record_u64x2(
                                b"HwHgp0",
                                ch.last_gp0.load(Ordering::Acquire),
                                ch.last_gp1.load(Ordering::Acquire),
                            );
                            klog::record_u64x2(
                                b"HwHgp1",
                                ch.last_gp2.load(Ordering::Acquire),
                                ch.pb0_ring_base
                                    | (u64::from(ch.stall_gp_count.load(Ordering::Acquire)) << 48),
                            );
                            let s0_sub = ch.siblings[0].submitted_fence.load(Ordering::Acquire);
                            let s0_va = ch.siblings[0].sem_cpu_va.load(Ordering::Acquire);
                            let s0_cur = if s0_va != 0 {
                                // SAFETY: semaphore VA comes from the live channel state (nonzero checked by the caller branch); volatile fence read
                                (unsafe { core::ptr::read_volatile(s0_va as *const u64) }) as u32
                            } else {
                                0
                            };
                            let s1_sub = ch.siblings[1].submitted_fence.load(Ordering::Acquire);
                            let s1_va = ch.siblings[1].sem_cpu_va.load(Ordering::Acquire);
                            let s1_cur = if s1_va != 0 {
                                // SAFETY: semaphore VA comes from the live channel state (nonzero checked by the caller branch); volatile fence read
                                (unsafe { core::ptr::read_volatile(s1_va as *const u64) }) as u32
                            } else {
                                0
                            };
                            klog::record(
                                b"HwHsib",
                                u64::from(s0_sub),
                                u64::from(s0_cur),
                                u64::from(s1_sub),
                                u64::from(s1_cur),
                            );
                            // Walk live 6-level Ver3 page table for faulting VA 0x0000_0002_0282_7000
                            // (PD4[0]->PD3[0]->PD2[0]->PD1[16]->PD0[20]->PT[39])!
                            let rd_phys_u64 = |pa: u64, qidx: usize| -> u64 {
                                if pa == 0 || (pa & 0xfff) != 0 {
                                    return 0xdead_0000;
                                }
                                // SAFETY: physical address/size are this adapter's BAR1 window constants; the returned mapping is null-checked immediately below
                                let p = unsafe {
                                    crate::nt::MmMapIoSpaceEx(pa, 0x1000, crate::nt::PAGE_READWRITE)
                                };
                                if p.is_null() {
                                    return 0xdead_0001;
                                }
                                let v =
                                    // SAFETY: p is the mapping returned by MmMapIoSpaceEx above (null-checked by the caller branch); qidx is the bounded queue index
                                    unsafe { core::ptr::read_volatile(p.cast::<u64>().add(qidx)) };
                                // SAFETY: p is the mapping returned by MmMapIoSpaceEx above; unmapped exactly once after the probe reads
                                unsafe { crate::nt::MmUnmapIoSpace(p, 0x1000) };
                                v
                            };
                            let va_i = ch.vaspace_idx;
                            if va_i < hw.vaspaces.len() {
                                let pd2_pa = hw.vaspaces[va_i].root_pd2_pa;
                                let pd2_0 = rd_phys_u64(pd2_pa, 0);
                                let pd1_pa = pd2_0 & 0x000f_ffff_ffff_f000;
                                let pd1_16 = rd_phys_u64(pd1_pa, 16);
                                let pd0_pa = pd1_16 & 0x000f_ffff_ffff_f000;
                                let pd0_20_lo = rd_phys_u64(pd0_pa, 20 * 2);
                                let pd0_20_hi = rd_phys_u64(pd0_pa, 20 * 2 + 1);
                                let pt_pa = pd0_20_hi & 0x000f_ffff_ffff_f000;
                                let pt_39 = rd_phys_u64(pt_pa, 39);
                                klog::record_u64x2(b"Wlk0", pd2_pa, pd2_0);
                                klog::record_u64x2(b"Wlk1", pd1_16, pd0_20_hi);
                                klog::record_u64x2(b"Wlk2", pd0_20_lo, pt_39);
                            }
                        }
                    }
                }
            }
        }
        // Drain any D3D12 submissions queued from DISPATCH_LEVEL and submit them to the GPU.
        while !ctx.hw_exec.is_null() {
            if ctx.tdr_active.load(Ordering::Acquire) != 0 {
                break;
            }
            let head = ctx.d3d_q_head.load(Ordering::Acquire);
            let tail = ctx.d3d_q_tail.load(Ordering::Acquire);
            if head == tail {
                break;
            }
            let item = ctx.d3d_q[(head & 63) as usize];
            any_pending = true;
            // SAFETY: kernel API contract: safe to call on any thread at this IRQL; the result is only compared arithmetically
            let poll_now_us = unsafe { KeQueryUnbiasedInterruptTime() / 10 };
            if poll_now_us.saturating_sub(item.enqueued_us) < 100 {
                break;
            }
            let already_aborted = ctx
                .fences
                .is_stale_completion(item.node_ord as usize, item.fence_id);
            if !already_aborted {
                // SAFETY: pointer was validated at handler entry and the object stays valid for this call
                let hw = unsafe { &mut *ctx.hw_exec };
                let done_now = if let Some(ch_idx) = hw.find_channel(item.ch) {
                    // SAFETY: per submit_d3d_async's contract; hw/bar0_map/channel state validated by the poller loop above
                    unsafe {
                        hw.submit_d3d_async(
                            &mut ctx.bar0_map,
                            ch_idx,
                            item.gp_va,
                            item.gp_count,
                            item.sub_gp_va,
                            item.sub_gp_count,
                            item.fence_id,
                            item.eng_ord,
                            ctx.bar1_pa,
                            ctx.bar1_size,
                        )
                    }
                } else {
                    true
                };
                if done_now && ctx.tdr_active.load(Ordering::Acquire) == 0 {
                    // SAFETY: per notify_dma_completed_sync's contract; ctx/channel/fence state validated by the poller loop above
                    unsafe {
                        notify_dma_completed_sync(ctx, item.fence_id, item.node_ord, item.eng_ord)
                    };
                }
            }
            ctx.d3d_q_head
                .store(head.wrapping_add(1), Ordering::Release);
        }
        // Poll every 100 us while work is in flight, 1 ms when idle.
        let interval: i64 = if any_pending { -1_000 } else { -10_000 };
        // SAFETY: the LARGE_INTEGER timeout is stack storage initialized above; PASSIVE_LEVEL wait
        unsafe { KeDelayExecutionThread(0, 0, &interval) };
    }
    // SAFETY: terminal exit of this driver's own poller thread; never returns
    unsafe { PsTerminateSystemThread(0) };
}

/// # Safety
/// ctx is this adapter's live context; the poller thread holds its reference until stop_hw_completion_poller joins it.
pub(in crate::dxgk) unsafe fn start_hw_completion_poller(ctx: &mut WddmAdapterContext) {
    if !ctx.poller_thread.is_null() {
        return;
    }
    ctx.poller_stop.store(0, Ordering::Release);
    let mut th: Handle = core::ptr::null_mut();
    // SAFETY: th is stack handle storage initialized to null immediately above; the start routine and context are this driver's poller entry and the live adapter context
    let st = unsafe {
        PsCreateSystemThread(
            &mut th,
            0x001F_03FF, // THREAD_ALL_ACCESS
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            core::ptr::null_mut(),
            hw_completion_poller,
            (ctx as *mut WddmAdapterContext).cast(),
        )
    };
    if st >= 0 && !th.is_null() {
        let mut obj: Pvoid = core::ptr::null_mut();
        // SAFETY: th is the thread handle from PsCreateSystemThread immediately above (success checked); the referenced object is stored for the stop path
        let rst = unsafe {
            ObReferenceObjectByHandle(
                th,
                0x0010_0000, // SYNCHRONIZE
                core::ptr::null_mut(),
                0, // KernelMode
                &mut obj,
                core::ptr::null_mut(),
            )
        };
        // SAFETY: th is the poller thread handle created immediately above; closed exactly once after the join wait
        let _ = unsafe { ZwClose(th) };
        if rst >= 0 && !obj.is_null() {
            ctx.poller_thread = obj;
        }
    }
}

/// IRQL: PASSIVE_LEVEL (called only from `StopDevice`/`RemoveDevice`).
/// Bounded poller join (was a NULL-timeout infinite wait): returns true
/// only when the thread is confirmed exited. On timeout the thread-object
/// reference is intentionally kept (never dereferenced) because the
/// poller may still dereference `ctx`; callers must skip teardown/free.
/// # Safety
/// `ctx` must be the live, null-checked adapter context (the same pointer
/// handed to the poller at start).
pub(in crate::dxgk) unsafe fn stop_hw_completion_poller(ctx: &mut WddmAdapterContext) -> bool {
    if ctx.poller_thread.is_null() {
        return true;
    }
    ctx.poller_stop.store(1, Ordering::Release);
    let timeout_100ns = nv_win_core::gpu::stop_budget_model::timeout_100ns_from_ms(
        nv_win_core::gpu::stop_budget_model::POLLER_JOIN_TIMEOUT_MS,
    );
    // SAFETY: poller_thread is a referenced thread object (ObReferenceObjectByHandle at start); timeout_100ns is a valid stack relative timeout; wait_mode KernelMode non-alertable at PASSIVE_LEVEL
    let st = unsafe { KeWaitForSingleObject(ctx.poller_thread, 0, 0, 0, &timeout_100ns) };
    if nv_win_core::gpu::stop_budget_model::join_timed_out(st) {
        return false;
    }
    // SAFETY: the join above confirmed the thread exited, so releasing the start-time reference cannot race a poller dereference of ctx
    unsafe { ObfDereferenceObject(ctx.poller_thread) };
    ctx.poller_thread = core::ptr::null_mut();
    true
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_create_hw_queue(
    h_context: Pvoid,
    args: *mut DxgkArgCreateHwQueue,
) -> NtStatusRaw {
    if h_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: handle refers to a wrapper allocated by this driver at create time; validated at handler entry and freed exactly once on the destroy path
    let cw = unsafe { &*h_context.cast::<WddmContextWrapper>() };
    if cw.adapter.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: wrapper back-pointer stored at creation time; points at this adapter's live context
    let ctx = unsafe { &mut *cw.adapter };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &mut *args };
    let handle = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        match ctx
            .wddm_state
            .create_hw_queue(cw.handle, arg.hw_queue_progress_fence_gpu_va)
        {
            Ok(h) => h,
            Err(e) => return NtStatus::from_nv_status(e).raw(),
        }
    };
    // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
    let raw = unsafe {
        ExAllocatePool2(
            POOL_FLAG_NON_PAGED,
            size_of::<WddmHwQueueWrapper>(),
            NVWIN_POOL_TAG,
        )
    };
    if raw.is_null() {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _ = ctx.wddm_state.destroy_hw_queue(handle);
        return NtStatus::INSUFFICIENT_RESOURCES.raw();
    }
    // SAFETY: raw is the non-null checked pool block immediately above; wrapper fields are initialized here before the handle is returned
    unsafe {
        let w = raw.cast::<WddmHwQueueWrapper>();
        (*w).adapter = cw.adapter;
        (*w).handle = handle;
        arg.h_hw_queue = raw;
    }
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_destroy_hw_queue(
    h_hw_queue: Pvoid,
) -> NtStatusRaw {
    if h_hw_queue.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: handle refers to a wrapper allocated by this driver at create time; validated at handler entry and freed exactly once on the destroy path
    let w = unsafe { &*h_hw_queue.cast::<WddmHwQueueWrapper>() };
    if !w.adapter.is_null() {
        // SAFETY: wrapper back-pointer stored at creation time; points at this adapter's live context
        let ctx = unsafe { &mut *w.adapter };
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _ = ctx.wddm_state.destroy_hw_queue(w.handle);
    }
    // SAFETY: matching ExAllocatePool2 wrapper/context block, freed exactly once here
    unsafe { ExFreePoolWithTag(h_hw_queue, NVWIN_POOL_TAG) };
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_submit_command_to_hw_queue(
    miniport_device_context: Pvoid,
    args: *const DxgkArgSubmitCommandToHwQueue,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    let hwq_h = if arg.h_hw_queue.is_null() {
        0
    } else {
        // SAFETY: handle refers to a wrapper allocated by this driver at create time; validated at handler entry and freed exactly once on the destroy path
        unsafe { (*arg.h_hw_queue.cast::<WddmHwQueueWrapper>()).handle }
    };
    let family = ctx
        .adapter
        .identity
        .map_or(ArchFamily::Blackwell2, |id| id.arch_family);
    // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    let res = ctx.wddm_state.submit_gpfifo_work(
        family,
        hwq_h,
        0,
        arg.dma_buffer_virtual_address,
        arg.dma_buffer_size,
        arg.hw_queue_progress_fence_id as u32,
        arg.hw_queue_progress_fence_id,
        true,
        Some(&mut ctx.bar0_map),
    );
    match res {
        Ok(_) => NtStatus::SUCCESS.raw(),
        Err(e) => NtStatus::from_nv_status(e).raw(),
    }
}

/// `DxgkDdiSignalMonitoredFence`. IRQL: PASSIVE_LEVEL [D] (WDK page;
/// zero-level for RenderGdi/PresentBlt).
///
/// Public Learn contract
/// (<https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_signalmonitoredfence>
/// and `DXGKARG_SIGNALMONITOREDFENCE`): the DDI adds a GPU instruction to
/// signal the monitored fence to the DMA buffer, the CPU VA is the
/// currently-signaled value, and the return value is `NTSTATUS`. This build
/// has no GPU fence-signal instruction emitter, so the path fails closed:
/// malformed requests return their validation error, valid requests return
/// `STATUS_NOT_SUPPORTED`, and the handler never publishes the CPU VA,
/// advances `SyncTimeline`, or enqueues a completion.
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_signal_monitored_fence(
    h_context: Pvoid,
    args: *mut DxgkArgSignalMonitoredFence,
) -> NtStatusRaw {
    if h_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: handle refers to a wrapper allocated by this driver at create time; validated at handler entry and freed exactly once on the destroy path
    let cw = unsafe { &*h_context.cast::<WddmContextWrapper>() };
    if cw.adapter.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: wrapper back-pointer stored at creation time; points at this adapter's live context
    let ctx = unsafe { &*cw.adapter };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    let result = ctx.wddm_state.signal_monitored_fence_ddi(
        arg.monitored_fence_gpu_va,
        arg.monitored_fence_cpu_va as usize as u64,
        arg.dma_buffer_gpu_va,
        arg.dma_size,
        arg.monitored_fence_value,
    );
    match result {
        Ok(()) => NtStatus::SUCCESS.raw(),
        Err(e) => NtStatus::from_nv_status(e.as_nv_status()).raw(),
    }
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_submit_command(
    miniport_device_context: Pvoid,
    args: *const DxgkArgSubmitCommand,
) -> NtStatusRaw {
    ddi_count(1);
    klog::record(b"DdiSubmit", 0, 0, 0, 0);
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    let fence_id = arg.submission_fence_id;
    let node_ord = arg.node_ordinal;
    let eng_ord = arg.engine_ordinal;
    // UMD-private NVSB submission envelope in DMA-buffer private data
    // (magic-gated): validated against the registered-handle table
    // before any fence state changes; invalid envelopes fail closed.
    if !arg.dma_buffer_private_data.is_null() {
        match umd_private::inspect_submit_private(
            &mut ctx.submit_validator,
            arg.dma_buffer_private_data as usize,
            arg.dma_buffer_private_data_size,
        ) {
            umd_private::EnvelopeVerdict::Valid(ok) => {
                static UMDSUB_OK: AtomicU64 = AtomicU64::new(u64::MAX);
                let key = (ok.x as u64) | ((ok.y as u64) << 16);
                record_if_changed(
                    &UMDSUB_OK,
                    b"KdUmdSub",
                    key,
                    u64::from(ok.x),
                    u64::from(ok.y),
                    0,
                    0,
                );
            }
            umd_private::EnvelopeVerdict::Invalid(code) => {
                static UMDSUB_BAD: AtomicU64 = AtomicU64::new(u64::MAX);
                record_if_changed(&UMDSUB_BAD, b"KdUmdBad", code, 3, code, 0, 0);
                return NtStatus::INVALID_PARAMETER.raw();
            }
            umd_private::EnvelopeVerdict::NotEnvelope => {}
        }
    }
    {
        static SUBMITD_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        let node_valid =
            nv_win_core::gpu::submit_model::lookup_ampere_node(node_ord as u16).is_some();
        let submit_key =
            u64::from(node_ord) | ((eng_ord as u64) << 16) | ((node_valid as u64) << 40);
        record_if_changed(
            &SUBMITD_LAST,
            b"KdSubmitD",
            submit_key,
            u64::from(node_ord),
            u64::from(eng_ord),
            u64::from(node_valid),
            u64::from(arg.dma_buffer_segment_id),
        );
    }
    ctx.fences.note_submitted(node_ord as usize, fence_id);
    klog::record(
        b"Submit",
        u64::from(fence_id),
        u64::from(node_ord),
        u64::from(arg.dma_buffer_size),
        u64::from(arg.flags),
    );
    {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _ = ctx.wddm_state.submit_command(0, fence_id, false);
    }
    // Paging buffer work (CPU-virtual page table updates) already completed in BuildPagingBuffer;
    // notify completion at DIRQL so paging node fences never stall.
    // SAFETY: per notify_dma_completed_sync's contract; ctx/channel/fence state validated by the poller loop above
    unsafe { notify_dma_completed_sync(ctx, fence_id, node_ord, eng_ord) };
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_submit_command_virtual(
    miniport_device_context: Pvoid,
    args: *const DxgkArgSubmitCommandVirtual,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    let ch = if arg.h_context.is_null() {
        0
    } else {
        // SAFETY: handle refers to a wrapper allocated by this driver at create time; validated at handler entry and freed exactly once on the destroy path
        unsafe { (*arg.h_context.cast::<WddmContextWrapper>()).handle }
    };
    let fence_id = arg.submission_fence_id;
    let node_ord = arg.node_ordinal;
    let eng_ord = arg.engine_ordinal;
    ctx.fences.note_submitted(node_ord as usize, fence_id);

    // Decode pre-encoded 64-bit Blackwell GPFIFO entries from nvcuda64.dll's NVDA private data.
    // CRITICAL: use `dma_buffer_umd_private_data_size` (actual UMD payload copied by dxgkrnl),
    // NOT `dma_buffer_private_data_size` (full reusable 0x400 kernel buffer with stale tail bytes!).
    let mut gp_entries = [0u64; 64];
    let mut gp_count = 0usize;
    let mut gp_overflow = false;
    let mut d3d_gp_va = 0u64;
    let mut d3d_gp_count = 0u32;
    let mut d3d_sub_gp_va = 0u64;
    let mut d3d_sub_gp_count = 0u32;
    let umd_priv_sz = if arg.dma_buffer_umd_private_data_size != 0 {
        arg.dma_buffer_umd_private_data_size
            .min(arg.dma_buffer_private_data_size)
    } else {
        arg.dma_buffer_private_data_size
    };
    if !arg.dma_buffer_private_data.is_null() && umd_priv_sz >= 0x10 {
        // SAFETY: dma_buffer_private_data non-null with umd_priv_sz >= 0x10 checked immediately above; the slice length is exactly umd_priv_sz
        let pdata = unsafe {
            core::slice::from_raw_parts(
                arg.dma_buffer_private_data.cast::<u8>(),
                umd_priv_sz as usize,
            )
        };
        let magic = u32_at(pdata, 0).unwrap_or(0);
        if magic == nv_win_abi::wddm::NVL_ESC_SIGNATURE {
            let off = u32_at(pdata, 0x0c).unwrap_or(0) as usize;
            if (off == 0x30 || off == 0x354) && off + 8 <= pdata.len() {
                // CUDA nvcuda64.dll NVDA private data: raw 64-bit GPFIFO entries at [off..].
                let mut pos = off;
                while pos + 8 <= pdata.len() {
                    let entry = u64_at(pdata, pos).unwrap_or(0);
                    if entry != 0 {
                        if gp_count < gp_entries.len() {
                            gp_entries[gp_count] = entry;
                            gp_count += 1;
                        } else {
                            gp_overflow = true;
                        }
                    }
                    pos += 8;
                }
            }
            if gp_count == 0 && (off == 0x180 || off == 0x354) {
                // D3D12 nvwgf2umx.dll NVDA private data: GPU-resident GPFIFO array at pdata[0x20], count at pdata[0x18].
                let h18 = if pdata.len() >= 0x1c {
                    u32_at(pdata, 0x18).unwrap_or(0)
                } else {
                    0
                };
                let h20 = if pdata.len() >= 0x28 {
                    u64_at(pdata, 0x20).unwrap_or(0)
                } else {
                    0
                };
                if h18 > 0 && h20 != 0 {
                    d3d_gp_va = h20;
                    d3d_gp_count = h18;
                    if node_ord == 3 && pdata.len() >= 0x290 {
                        let sub_n = u32_at(pdata, 0x274).unwrap_or(0);
                        let sub_cnt = u32_at(pdata, 0x284).unwrap_or(0);
                        let sub_off = u64_at(pdata, 0x288).unwrap_or(0);
                        if sub_n >= 2 && sub_cnt > 0 && sub_off != 0 {
                            d3d_sub_gp_count = sub_cnt;
                            d3d_sub_gp_va = h20.wrapping_add(sub_off);
                            klog::record_u64x2(
                                b"D3dSub",
                                (u64::from(fence_id) << 32) | u64::from(sub_cnt),
                                d3d_sub_gp_va,
                            );
                        }
                    }
                }
            } else if gp_count == 0 {
                // Unknown/D3D11/DWM NVDA layout: log and complete cleanly without slamming
                // non-GPFIFO metadata into the GB202 host engine.
                klog::record(
                    b"SubOth",
                    u64::from(ch),
                    (u64::from(node_ord) << 32) | u64::from(fence_id),
                    off as u64,
                    u64::from(umd_priv_sz),
                );
            }
        }
    }
    if gp_overflow {
        klog::record(
            b"SubGp",
            u64::from(ch),
            (u64::from(node_ord) << 32) | u64::from(fence_id),
            gp_count as u64,
            u64::from(gp_overflow),
        );
    }
    if gp_count > 0 {
        // Synchronous GB202 TLB + L2 flush right before doorbell ring so freshly written PTEs/pushbuffers are visible.
        crate::hw_exec::flush_tlb_gb202(&mut ctx.bar0_map);
    }

    let mut completed_now = true;
    let q_non_empty =
        ctx.d3d_q_head.load(Ordering::Acquire) != ctx.d3d_q_tail.load(Ordering::Acquire);
    if !ctx.hw_exec.is_null() && (d3d_gp_count > 0 || (gp_count == 0 && q_non_empty)) {
        let head = ctx.d3d_q_head.load(Ordering::Acquire);
        let tail = ctx.d3d_q_tail.load(Ordering::Acquire);
        if tail.wrapping_sub(head) < 64 {
            ctx.d3d_q[(tail & 63) as usize] = PendingD3dSub {
                ch,
                node_ord,
                eng_ord,
                fence_id,
                gp_va: d3d_gp_va,
                gp_count: d3d_gp_count,
                sub_gp_count: d3d_sub_gp_count,
                sub_gp_va: d3d_sub_gp_va,
                // SAFETY: kernel API contract: safe to call on any thread at this IRQL; the result is only compared arithmetically
                enqueued_us: unsafe { KeQueryUnbiasedInterruptTime() / 10 },
            };
            ctx.d3d_q_tail
                .store(tail.wrapping_add(1), Ordering::Release);
            completed_now = false;
        }
    } else if !ctx.hw_exec.is_null() {
        // SAFETY: ctx.hw_exec is this adapter's live pool manager (non-null checked by the caller branch above)
        let hw = unsafe { &mut *ctx.hw_exec };
        if let Some(ch_idx) = hw.find_channel(ch) {
            let in_flight = hw.channels[ch_idx].submitted_fence.load(Ordering::Acquire)
                > hw.channels[ch_idx].notified_fence.load(Ordering::Acquire);
            if gp_count > 0 || in_flight {
                // SAFETY: per submit_async's contract; hw/bar0_map/channel state validated by the caller branch above
                completed_now = unsafe {
                    hw.submit_async(
                        &mut ctx.bar0_map,
                        ch_idx,
                        &gp_entries[..gp_count],
                        fence_id,
                        eng_ord,
                        200,
                    )
                };
            }
        } else {
            static NOCH_LOG: AtomicU32 = AtomicU32::new(0);
            if NOCH_LOG.fetch_add(1, Ordering::Relaxed) < 6 {
                klog::record(
                    b"HwNoCh",
                    u64::from(ch),
                    u64::from(node_ord),
                    u64::from(fence_id),
                    0,
                );
            }
        }
    }

    {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _ = ctx.wddm_state.submit_command(ch, fence_id, true);
    }
    // Fast path: notify completion immediately if hardware already finished within 200 us;
    // otherwise the background completion poller notifies DIRQL as soon as sem_dma advances.
    if completed_now {
        // SAFETY: per notify_dma_completed_sync's contract; ctx/channel/fence state validated by the poller loop above
        unsafe { notify_dma_completed_sync(ctx, fence_id, node_ord, eng_ord) };
    }
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiPreemptCommand`. IRQL: DISPATCH_LEVEL, nonpageable [D]
/// (any non-success return bugchecks `0x119` p1=`0x2` [D], so every
/// path including null arguments returns SUCCESS via the pure decision).
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_preempt_command(
    miniport_device_context: Pvoid,
    args: *const DxgkArgPreemptCommand,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        klog::record(b"Preempt", 0, 0, 0, 0);
        let decision =
            nv_win_core::tdr_recovery::preempt_command_decision(false, false, 0, false, 0);
        return tdr_outcome_status(decision.outcome).raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    let fence = arg.preemption_fence_id;
    let node_ord = arg.node_ordinal;
    let eng_ord = arg.engine_ordinal;
    klog::record(
        b"Preempt",
        u64::from(fence),
        u64::from(node_ord),
        u64::from(eng_ord),
        u64::from(arg.flags),
    );
    {
        static PREEMPTD_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        let pre_valid =
            nv_win_core::gpu::submit_model::lookup_ampere_node(node_ord as u16).is_some();
        let pre_key = u64::from(node_ord) | ((eng_ord as u64) << 16) | ((pre_valid as u64) << 40);
        record_if_changed(
            &PREEMPTD_LAST,
            b"KdPreemD",
            pre_key,
            u64::from(node_ord),
            u64::from(eng_ord),
            u64::from(pre_valid),
            u64::from(arg.flags),
        );
    }
    let (decision, last_done) = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let last_notified = ctx.fences.last_notified(node_ord as usize);
        let last_submitted = ctx.fences.last_submitted(node_ord as usize);
        let work_pending = !nv_win_core::fence_tracker::is_stale(last_notified, last_submitted);
        let decision = nv_win_core::tdr_recovery::preempt_command_decision(
            true,
            true,
            fence,
            work_pending,
            last_notified,
        );
        if let nv_win_core::tdr_recovery::PreemptAction::SubmitPreempt {
            preemption_fence_id,
        } = decision.action
        {
            let _ = ctx.wddm_state.preempt_command(preemption_fence_id);
        }
        // R5: refresh the lock-free CollectDbgInfo mirrors.
        publish_tdr_dbg_mirrors(ctx);
        (decision, last_notified)
    };
    if decision.notify_dma_preempted {
        // SAFETY: per notify_dma_preempted_sync's contract; ctx/fence state validated by the caller sync-exec path above
        unsafe { notify_dma_preempted_sync(ctx, fence, node_ord, eng_ord, last_done) };
    }
    tdr_outcome_status(decision.outcome).raw()
}

/// `DxgkDdiCancelCommand`. IRQL: PASSIVE_LEVEL [D]. The scheduler
/// calls this only because we advertise `CancelCommandAware` in
/// `DXGK_VIDSCHCAPS`; returning any error bugchecks 0x119 [D], so
/// SUCCESS is mandatory. Cleanup is honest-null: this KMD allocates
/// no per-DMA-packet driver-private resources keyed by the cancelled
/// buffer (submissions execute synchronously), so there is nothing
/// to release — the change-only log is the evidence. Only the
/// documented prefix offsets are read (full trailing layout OPEN:
/// the Learn syntax omits the Flags member its hContext text names).
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_cancel_command(
    _adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if args.is_null() {
        return NtStatus::SUCCESS.raw();
    }
    // SAFETY: args non-null; prefix offsets pinned by the
    // DXGKARG_CANCELCOMMAND syntax [D]; unaligned reads are safe.
    let (hctx, dma_size, sub_start, sub_end, priv_size) = unsafe {
        (
            core::ptr::read_unaligned(args.cast::<u64>()),
            core::ptr::read_unaligned(args.cast::<u8>().add(16).cast::<u32>()),
            core::ptr::read_unaligned(args.cast::<u8>().add(20).cast::<u32>()),
            core::ptr::read_unaligned(args.cast::<u8>().add(24).cast::<u32>()),
            core::ptr::read_unaligned(args.cast::<u8>().add(40).cast::<u32>()),
        )
    };
    static CANCEL_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let key = (hctx != 0) as u64
        | ((dma_size as u64) << 8)
        | (((sub_end.saturating_sub(sub_start)) as u64) << 40);
    record_if_changed(
        &CANCEL_LAST,
        b"KdCancel",
        key,
        u64::from(hctx != 0),
        u64::from(dma_size),
        u64::from(priv_size),
        u64::from(sub_end.saturating_sub(sub_start)),
    );
    NtStatus::SUCCESS.raw()
}
