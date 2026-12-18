//! Adapter lifecycle, power, display-release, and clock DDI implementations.

use crate::admin::{clear_active_adapter_ctx, destroy_admin_device, set_active_adapter_ctx};
use crate::dxgk::{
    display_hooks, fw_flip_timing, kmdod, notifier_bind, power_log, record_if_changed,
    start_hw_completion_poller, stop_hw_completion_poller, stop_trace, DxgkDeviceInfo,
    DxgkInterface, DxgkStartInfo, WddmAdapterContext, LIVE_ADAPTER_COUNT,
};
use crate::gsp_session::GspRuntimeSession;
use crate::hw_exec::HwExecManager;
use crate::klog;
use crate::nt::{
    DbgPrintEx, ExFreePoolWithTag, NtStatusRaw, Pvoid, UnicodeString, DPFLTR_ERROR_LEVEL,
    DPFLTR_IHVVIDEO_ID, NVWIN_POOL_TAG,
};
use crate::pci::{extract_all_bars_from_cm_resource_list, try_function_level_reset, MappedBar0};
use core::sync::atomic::{AtomicU64, Ordering};
use nv_win_abi::wddm::PciResourceBar;
use nv_win_abi::NtStatus;
use nv_win_core::gpu::MmioAccess;

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_start_device(
    miniport_device_context: Pvoid,
    dxgk_start_info: *const DxgkStartInfo,
    dxgk_interface: *const DxgkInterface,
    number_of_video_present_sources: *mut u32,
    number_of_children: *mut u32,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || dxgk_interface.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }

    // SAFETY: miniport_device_context is the context stored by AddDevice for this adapter; the pointer is validated at handler entry
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: dxgk_interface/dxgk_start_info are the loader-supplied START_DEVICE parameters valid for this call
    ctx.dxgk_interface = unsafe { *dxgk_interface };
    if !dxgk_start_info.is_null() {
        // SAFETY: dxgk_interface/dxgk_start_info are the loader-supplied START_DEVICE parameters valid for this call
        let si = unsafe { &*dxgk_start_info };
        ctx.adapter_luid =
            (u64::from(si.adapter_luid_high as u32) << 32) | u64::from(si.adapter_luid_low);
    }
    ctx.fences.reset();
    for f in &ctx.last_completed_fence {
        f.store(0, Ordering::Release);
    }
    ctx.d3d_q_head.store(0, Ordering::Release);
    ctx.d3d_q_tail.store(0, Ordering::Release);
    ctx.tdr_active.store(0, Ordering::Release);
    ctx.gsp_lock.store(0, Ordering::Release);
    ctx.rm_server.init_zeroed();
    // Fresh StartDevice session: no retained EDID/facts from a prior start.
    // IRQL: PASSIVE_LEVEL entry, brief DISPATCH spinlock hold around a
    // fixed-size store clear (no allocation/RPC under the lock).
    {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        ctx.display_state.reset_for_start();
    }

    // Query translated PCI BAR resources via `DXGKRNL_INTERFACE::DxgkCbGetDeviceInformation` (`+0x18`).
    let mut dev_info = DxgkDeviceInfo {
        miniport_device_context: core::ptr::null_mut(),
        physical_device_object: core::ptr::null_mut(),
        device_registry_path: UnicodeString::empty(),
        translated_resource_list: core::ptr::null(),
        system_memory_size: 0,
        highest_physical_address: 0,
        agp_aperture_base: 0,
        agp_aperture_size: 0,
        docking_state: 0,
        _pad: 0,
    };
    if let Some(get_info) = ctx.dxgk_interface.dxgk_cb_get_device_information {
        // SAFETY: device_handle comes from the dxgk_interface copied above; dev_info is stack storage for the query result
        let st = unsafe { get_info(ctx.dxgk_interface.device_handle, &mut dev_info) };
        klog::record(
            b"GetDevInf",
            u64::from(st as u32),
            dev_info.translated_resource_list as u64,
            0,
            0,
        );
        if st < 0 {
            return st;
        }
    }

    let (bar0, bar1, bar2) =
        // SAFETY: translated_resource_list is the validated CM resource list from the successful get_info query above
        unsafe { extract_all_bars_from_cm_resource_list(dev_info.translated_resource_list) };
    klog::record_u64x2(b"StartBAR0", bar0.physical_address, bar0.size);
    ctx.bar1_pa = bar1.physical_address;
    ctx.bar1_size = bar1.size;
    klog::record_u64x2(b"StartBAR1", bar1.physical_address, bar1.size);
    klog::record_u64x2(b"StartBAR2", bar2.physical_address, bar2.size);
    // SAFETY: format string is a compile-time constant and every argument is a plain integer
    unsafe {
        DbgPrintEx(
            DPFLTR_IHVVIDEO_ID,
            DPFLTR_ERROR_LEVEL,
            c"[nvdriver_wddm] StartDevice BAR0=0x%llx(0x%llx) BAR1=0x%llx(0x%llx) BAR2=0x%llx(0x%llx)\n"
                .as_ptr()
                .cast(),
            bar0.physical_address,
            bar0.size,
            bar1.physical_address,
            bar1.size,
            bar2.physical_address,
            bar2.size,
        );
    }
    // SAFETY: bar0 is the validated BAR resource extracted above; mapping failure takes the INSUFFICIENT_RESOURCES path
    let Some(mapped) = (unsafe { MappedBar0::map(bar0) }) else {
        return NtStatus::INSUFFICIENT_RESOURCES.raw();
    };
    ctx.bar0_map = mapped;

    let identity = match ctx
        .adapter
        .start_with_bars_mmio(bar0, bar1, bar2, &ctx.bar0_map)
    {
        Ok(id) => id,
        Err(nv_err) => {
            klog::record(b"ProbeErr", u64::from(nv_err.0), 0, 0, 0);
            // SAFETY: format string is a compile-time constant and every argument is a plain integer
            unsafe {
                DbgPrintEx(
                    DPFLTR_IHVVIDEO_ID,
                    DPFLTR_ERROR_LEVEL,
                    c"[nvdriver_wddm] StartDevice probe failed nv=0x%x\n"
                        .as_ptr()
                        .cast(),
                    nv_err.0,
                );
                ctx.bar0_map.unmap();
            }
            return NtStatus::from_nv_status(nv_err).raw();
        }
    };

    klog::record(
        b"ProbeOK",
        u64::from(identity.boot0),
        u64::from(identity.boot42),
        u64::from(identity.boot_id.chip_id),
        u64::from(identity.arch_family as u32),
    );

    // SAFETY: format string is a compile-time constant and every argument is a plain integer
    unsafe {
        DbgPrintEx(
            DPFLTR_IHVVIDEO_ID,
            DPFLTR_ERROR_LEVEL,
            c"[nvdriver_wddm] StartDevice probed boot0=0x%08x boot42=0x%08x chip_id=0x%x arch=%u\n"
                .as_ptr()
                .cast(),
            identity.boot0,
            identity.boot42,
            identity.boot_id.chip_id,
            identity.arch_family as u32,
        );
    }

    // Attempt live DriverStore GSP-RM boot (coherent DMA + FSP CoT + WPR2 + LibOS3 + R620 MCTP).
    // Pre-GSP GPUs or unstaged environments cleanly fall back to local RmServer mode.
    // Diagnostic, one-shot VBIOS ROM dump to \SystemRoot\Temp (PASSIVE_LEVEL), for every architecture
    // (not gated by the live-GSP check below). Remove once the VBIOS reader is part of the real boot path.
    // SAFETY: bar0_map is the live mapping installed above; called once during StartDevice
    unsafe { crate::vbios_dump::dump_vbios(&mut ctx.bar0_map, identity.boot42) };

    // Real PCI location (IoGetDeviceProperty) and hardware VRAM size, for RM/UMD/CPL identity reporting only
    // (the GSP boot below keeps using the CM resource-list bus number, unchanged).
    // SAFETY: physical_device_object is the live PDO stored at AddDevice
    match unsafe { crate::pci::query_pci_location(ctx.physical_device_object) } {
        Some((bus, dev, func)) => ctx.rm_server.set_pci_location(bus, dev, func),
        None => {}
    }
    if identity.arch_family == nv_win_core::gpu::chip_arch::ArchFamily::Ampere {
        use nv_win_core::rmapi::{
            default_probed_vram_bytes, ga102_fb_size_bytes, GA102_FB_SIZE_MIB_REG,
        };
        let raw = ctx.bar0_map.read32(GA102_FB_SIZE_MIB_REG);
        let (bytes, src) = match ga102_fb_size_bytes(raw) {
            Some(b) => (Some(b), 1u64),
            None => (default_probed_vram_bytes(Some(identity)), 2u64),
        };
        klog::record(b"FbSize", u64::from(raw), bytes.unwrap_or(0), src, 0);
        if let Some(b) = bytes {
            ctx.rm_server.set_probed_vram(b);
        }
    }

    // Ampere FWSEC-FRTS-only silicon probe (VFIO VM only; see HANDOFF). Skips itself when WPR2 is already up.
    if identity.arch_family == nv_win_core::gpu::chip_arch::ArchFamily::Ampere {
        let pci_bus = if !dev_info.translated_resource_list.is_null() {
            // SAFETY: the list pointer comes from the successful get_info query above and is only read here
            let rl = unsafe { &*dev_info.translated_resource_list };
            if rl.count > 0 {
                rl.list[0].bus_number
            } else {
                0
            }
        } else {
            0
        };
        // SAFETY: ctx/bars/pci_bus are this adapter's validated StartDevice state
        unsafe { ampere_boot_or_probe(ctx, (bar0, bar1, bar2), pci_bus) };
    }

    // Only architectures with a live boot path may enter the GSP boot + FLR/retry block. Others
    // (e.g. Ampere GA104) stay passive after the identity probe: no reset, no arch-specific MMIO.
    if !ctx.gsp_session.is_null() && identity.arch_family.live_gsp_boot_supported() {
        let mut sbr_restart_pending = false;
        if identity.arch_family == nv_win_core::gpu::chip_arch::ArchFamily::Blackwell2 {
            // Wait up to 6 seconds for FSP GFW/ROM boot to finish (`THERM_FSP_BOOT_COMPLETE == 0xff`).
            // Right after a PCIe Secondary Bus Reset, FSP temporarily holds `WPR2_LO=0, WPR2_HI=0x0e00`
            // until FSP boot completes and clears WPR2 to `0x7ffffe00..0x0`.
            let mut waited_ms: u32 = 0;
            let mut fsp_done = ctx
                .bar0_map
                .read32(nv_win_core::gpu::fsp::THERM_FSP_BOOT_COMPLETE);
            let wait_50ms: i64 = -500_000;
            while (fsp_done & 0xff) != nv_win_core::gpu::fsp::FSP_BOOT_SUCCESS && waited_ms < 6_000
            {
                // SAFETY: the LARGE_INTEGER timeout is stack storage initialized above; PASSIVE_LEVEL wait
                unsafe { crate::nt::KeDelayExecutionThread(0, 0, &wait_50ms) };
                waited_ms += 50;
                fsp_done = ctx
                    .bar0_map
                    .read32(nv_win_core::gpu::fsp::THERM_FSP_BOOT_COMPLETE);
            }
            let wpr_lo = ctx
                .bar0_map
                .read32(nv_win_core::gpu::gsp_boot::NV_PFB_PRI_MMU_WPR2_ADDR_LO);
            let wpr_hi = ctx
                .bar0_map
                .read32(nv_win_core::gpu::gsp_boot::NV_PFB_PRI_MMU_WPR2_ADDR_HI);
            klog::record(
                b"FspWait",
                u64::from(waited_ms),
                u64::from(fsp_done),
                u64::from(wpr_lo),
                u64::from(wpr_hi),
            );

            // If FSP boot is complete AND WPR2 is still latched from a prior abnormal GSP shutdown,
            // invoke Windows `pci.sys`'s sanctioned `GUID_DEVICE_RESET_INTERFACE_STANDARD` V2 reset
            // to clear WPR2 cleanly without rebooting the VM.
            if (fsp_done & 0xff) == nv_win_core::gpu::fsp::FSP_BOOT_SUCCESS
                && nv_win_core::gpu::gsp_boot::is_wpr2_up(&ctx.bar0_map)
            {
                klog::record(b"FlrTrig", u64::from(wpr_lo), u64::from(wpr_hi), 0, 0);
                // SAFETY: bar0_map is the live mapping installed above; it is unmapped exactly once on this path before any FLR/reset
                unsafe { ctx.bar0_map.unmap() };
                // SAFETY: per its # Safety contract (BAR0 unmapped, PASSIVE_LEVEL); physical_device_object is the live PDO
                let flr_st = unsafe { try_function_level_reset(ctx.physical_device_object) };
                if flr_st == crate::nt::STATUS_PENDING {
                    // Async `SecondaryBusReset` causes Windows PnP to immediately Stop/Remove/Start
                    // this device stack onto the freshly reset GPU; skip GSP boot on the dying instance.
                    klog::record(b"FlrPend", u64::from(flr_st as u32), 0, 0, 0);
                    sbr_restart_pending = true;
                } else {
                    let wait_250ms: i64 = -2_500_000;
                    // SAFETY: the LARGE_INTEGER timeout is stack storage initialized above; PASSIVE_LEVEL wait
                    unsafe { crate::nt::KeDelayExecutionThread(0, 0, &wait_250ms) };
                    // SAFETY: bar0 is the validated BAR resource extracted above; mapping failure takes the INSUFFICIENT_RESOURCES path
                    if let Some(remapped) = unsafe { MappedBar0::map(bar0) } {
                        ctx.bar0_map = remapped;
                        let mut post_ms: u32 = 0;
                        let mut post_fsp = ctx
                            .bar0_map
                            .read32(nv_win_core::gpu::fsp::THERM_FSP_BOOT_COMPLETE);
                        while (post_fsp & 0xff) != nv_win_core::gpu::fsp::FSP_BOOT_SUCCESS
                            && post_ms < 6_000
                        {
                            // SAFETY: the LARGE_INTEGER timeout is stack storage initialized above; PASSIVE_LEVEL wait
                            unsafe { crate::nt::KeDelayExecutionThread(0, 0, &wait_50ms) };
                            post_ms += 50;
                            post_fsp = ctx
                                .bar0_map
                                .read32(nv_win_core::gpu::fsp::THERM_FSP_BOOT_COMPLETE);
                        }
                        klog::record(
                            b"FlrPost",
                            u64::from(flr_st as u32),
                            u64::from(post_fsp),
                            u64::from(
                                ctx.bar0_map.read32(
                                    nv_win_core::gpu::gsp_boot::NV_PFB_PRI_MMU_WPR2_ADDR_LO,
                                ),
                            ),
                            u64::from(
                                ctx.bar0_map.read32(
                                    nv_win_core::gpu::gsp_boot::NV_PFB_PRI_MMU_WPR2_ADDR_HI,
                                ),
                            ),
                        );
                    }
                }
            }
        }
        if !sbr_restart_pending {
            let pci_bus = if !dev_info.translated_resource_list.is_null() {
                // SAFETY: the list pointer comes from the successful get_info query above and is only read here
                let rl = unsafe { &*dev_info.translated_resource_list };
                if rl.count > 0 {
                    rl.list[0].bus_number
                } else {
                    0
                }
            } else {
                0
            };
            if pci_bus != 0 {
                ctx.rm_server.set_gpu_id(pci_bus << 8);
            }
            // SAFETY: gsp_session is the live pool session allocated at AddDevice and non-null on the paths reaching here
            let gsp = unsafe { &mut *ctx.gsp_session };
            // SAFETY: per try_start_ampere's contract; gsp session, bar0_map and BARs are this adapter's validated StartDevice state
            let mut gsp_res = unsafe {
                gsp.try_start_live(&mut ctx.bar0_map, identity, bar0, bar1, bar2, pci_bus)
            };
            // If GSP boot failed (e.g. prior FECS/GR fault left GPU dirty even with WPR2 clear),
            // trigger sanctioned PCIe FLR/SBR via pci.sys and retry GSP boot once.
            if !gsp.ready && gsp_res.is_err() {
                klog::record(b"GspFlr", 1, 0, 0, 0);
                // SAFETY: bar0_map is the live mapping installed above; it is unmapped exactly once on this path before any FLR/reset
                unsafe { ctx.bar0_map.unmap() };
                // SAFETY: per its # Safety contract (BAR0 unmapped, PASSIVE_LEVEL); physical_device_object is the live PDO
                let flr_st = unsafe { try_function_level_reset(ctx.physical_device_object) };
                if flr_st == crate::nt::STATUS_PENDING {
                    klog::record(b"FlrPend", u64::from(flr_st as u32), 1, 0, 0);
                } else {
                    let wait_250ms: i64 = -2_500_000;
                    let wait_50ms: i64 = -500_000;
                    // SAFETY: the LARGE_INTEGER timeout is stack storage initialized above; PASSIVE_LEVEL wait
                    unsafe { crate::nt::KeDelayExecutionThread(0, 0, &wait_250ms) };
                    // SAFETY: bar0 is the validated BAR resource extracted above; mapping failure takes the INSUFFICIENT_RESOURCES path
                    if let Some(remapped) = unsafe { MappedBar0::map(bar0) } {
                        ctx.bar0_map = remapped;
                        let mut post_ms: u32 = 0;
                        while (ctx
                            .bar0_map
                            .read32(nv_win_core::gpu::fsp::THERM_FSP_BOOT_COMPLETE)
                            & 0xff)
                            != nv_win_core::gpu::fsp::FSP_BOOT_SUCCESS
                            && post_ms < 6_000
                        {
                            // SAFETY: the LARGE_INTEGER timeout is stack storage initialized above; PASSIVE_LEVEL wait
                            unsafe { crate::nt::KeDelayExecutionThread(0, 0, &wait_50ms) };
                            post_ms += 50;
                        }
                        // SAFETY: per try_start_ampere's contract; gsp session, bar0_map and BARs are this adapter's validated StartDevice state
                        gsp_res = unsafe {
                            gsp.try_start_live(
                                &mut ctx.bar0_map,
                                identity,
                                bar0,
                                bar1,
                                bar2,
                                pci_bus,
                            )
                        };
                    }
                }
            }
            if gsp.ready && gsp.static_info.fb_length != 0 {
                ctx.rm_server.set_probed_vram(gsp.static_info.fb_length);
            }
            // Ensure GB202 BAR1 is in PHYSICAL VID_MEM mode (base 0) so CPU BAR1 writes
            // (D3DKMTLock2 on Segment 1) land 1:1 at the exact VRAM offset mapped by GPU PTEs.
            let b1_lo_before = ctx.bar0_map.read32(0x00b8_0f60);
            if gsp.ready && b1_lo_before != u32::MAX && (b1_lo_before & 0x200) != 0 {
                ctx.bar0_map.write32(0x00b8_0f60, 0);
                ctx.bar0_map.write32(0x00b8_0f64, 0);
                let mut spins = 0u32;
                while (ctx.bar0_map.read32(0x00b8_0f60) & 0x3) != 0 && spins < 10_000 {
                    core::hint::spin_loop();
                    spins += 1;
                }
            }
            let b1_lo_after = ctx.bar0_map.read32(0x00b8_0f60);
            let (mut b1_orig, mut b1_rd) = (0u32, 0u32);
            if gsp.ready && bar1.physical_address != 0 {
                // SAFETY: physical address/size are this adapter's BAR1 window constants; the returned mapping is null-checked immediately below
                let p = unsafe {
                    crate::nt::MmMapIoSpaceEx(
                        bar1.physical_address + 0x0010_0000,
                        0x1000,
                        crate::nt::PAGE_READWRITE | crate::nt::PAGE_NOCACHE,
                    )
                };
                if !p.is_null() {
                    let u = p.cast::<u32>();
                    // SAFETY: u points into the 4 KiB mapping returned by MmMapIoSpaceEx immediately above (null-checked); the original value is restored below
                    b1_orig = unsafe { core::ptr::read_volatile(u) };
                    // SAFETY: u points into the 4 KiB mapping returned by MmMapIoSpaceEx immediately above (null-checked); the original value is restored below
                    unsafe { core::ptr::write_volatile(u, 0x1234_5678) };
                    // SAFETY: u points into the 4 KiB mapping returned by MmMapIoSpaceEx immediately above (null-checked); the original value is restored below
                    b1_rd = unsafe { core::ptr::read_volatile(u) };
                    // SAFETY: u points into the 4 KiB mapping returned by MmMapIoSpaceEx immediately above (null-checked); the original value is restored below
                    unsafe { core::ptr::write_volatile(u, b1_orig) };
                    // SAFETY: p is the mapping returned by MmMapIoSpaceEx above; unmapped exactly once after the probe writes are restored
                    unsafe { crate::nt::MmUnmapIoSpace(p, 0x1000) };
                }
            }
            klog::record(
                b"Bar1Cfg",
                u64::from(b1_lo_before),
                u64::from(b1_lo_after),
                u64::from(b1_orig),
                u64::from(b1_rd),
            );
            klog::record(
                b"GspDone",
                u64::from(gsp.ready),
                u64::from(gsp_res.err().map_or(0u32, |e| e.0)),
                u64::from(pci_bus),
                u64::from(b1_lo_after),
            );
            // SAFETY: format string is a compile-time constant and every argument is a plain integer
            unsafe {
                DbgPrintEx(
                    DPFLTR_IHVVIDEO_ID,
                    DPFLTR_ERROR_LEVEL,
                    c"[nvdriver_wddm] StartDevice GSP ready=%u res=0x%x\n"
                        .as_ptr()
                        .cast(),
                    u32::from(gsp.ready),
                    gsp_res.err().map_or(0u32, |e| e.0),
                );
            }
        }
    }

    // EDID retention publish (WI-1): validate the GSP-cached EDID bytes
    // PASSIVE before the lock, publish atomically under state_lock only on
    // full validation success (previous triple untouched on failure).
    // SAFETY: ctx/gsp_session are the live StartDevice state; the helper reads the
    // immutable post-boot cache and takes state_lock for the brief copy-in.
    unsafe { display_hooks::retain_edid_from_gsp(ctx) };
    set_active_adapter_ctx(ctx as *mut WddmAdapterContext);
    // SAFETY: ctx is the live adapter context; the poller thread holds its ctx reference until stopped
    unsafe { start_hw_completion_poller(ctx) };

    if !number_of_video_present_sources.is_null() {
        // SAFETY: out-pointer null-checked immediately above; dxgkrnl-owned scalar written once
        unsafe { *number_of_video_present_sources = 1 };
    }
    if !number_of_children.is_null() {
        // SAFETY: out-pointer null-checked immediately above; dxgkrnl-owned scalar written once
        unsafe { *number_of_children = 1 };
    }
    // SAFETY: called at StartDevice completion; flushes the initialized klog ring to the dump file
    unsafe { klog::flush_to_file() };
    NtStatus::SUCCESS.raw()
}

// IRQL: PASSIVE_LEVEL (public WDK DxgkDdiStopDevice contract).
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_stop_device(
    miniport_device_context: Pvoid,
) -> NtStatusRaw {
    klog::record(b"StopDevice", 0, 0, 0, 0);
    // Bounded stop budget (docs/STOP_DEVICE_LATENCY.md): each phase below
    // is gated by stop_trace::proceed and emits one KdStopP line, so a slow
    // shutdown names its phase instead of hanging unbounded.
    let mut stop_budget = stop_trace::begin();
    kmdod::vsync::stop();
    stop_trace::mark(
        &stop_budget,
        nv_win_core::gpu::stop_budget_model::StopPhase::VsyncStop,
        stop_trace::CODE_OK,
    );
    if miniport_device_context.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    let ctx_ptr = miniport_device_context.cast::<WddmAdapterContext>();
    clear_active_adapter_ctx(ctx_ptr);
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *ctx_ptr };
    // R6: Stop clears the transient TDR poller pause gate.
    ctx.tdr_active.store(0, Ordering::Release);
    // `[V]`-model teardown sequencing (power_lifecycle_model::transition):
    // logs the quiesce + reverse-order teardown plan; the real teardown
    // below still executes. Model state is reset for the next StartDevice
    // at the end of this DDI. Computed under the adapter lock, logged
    // after it (klog takes its own lock).
    let (stop_from, stop_len, stop_gpu) = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        ctx.present_gate.note_stop()
    };
    klog::record(b"StopPlan", stop_from, stop_len, stop_gpu, 0);
    // Vblank drain seat (Stop): retire staged flips as cancellations and
    // disarm before the poller join. EN clear is de-init: unconditional
    // on Stop/TDR, never permit-gated, never sampled after note_stop
    // cleared permits (K3 ruling). Caveat: the EN write itself only
    // happens when a HardwareHead source is armed (stop_vblank/
    // control_vblank guard); with no head armed there is no EN bit set
    // to clear. Drain failure never changes NTSTATUS.
    // FLIP-4b: the clear runs under `state_lock` so the withdrawn
    // notifier VA is published-clear before any PASSIVE unmap; the
    // release seat itself runs below, after the poller join.
    {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        crate::vblank_chain::stop_vblank(&mut ctx.vblank_chain, &mut ctx.bar0_map, true);
    }
    // SAFETY: ctx is the null-checked live adapter context; the callee's # Safety contract (bounded join, no free on timeout) is upheld by the caller-side skip logic below
    let poller_stopped = unsafe { stop_hw_completion_poller(ctx) };
    stop_budget.set_poller_stopped(poller_stopped);
    stop_trace::mark(
        &stop_budget,
        nv_win_core::gpu::stop_budget_model::StopPhase::PollerJoin,
        if poller_stopped {
            stop_trace::CODE_OK
        } else {
            stop_trace::CODE_POLLER_TIMEOUT
        },
    );
    if !poller_stopped {
        // Poller may still dereference ctx/hw_exec/BAR0: skip every
        // teardown/free/unmap this call (leak-safe). The context stays
        // alive for dxgkrnl; a wedged poller is a hang to debug via the
        // KdStopP phase=1 c=2 line + KdNET, not a use-after-free.
        stop_trace::mark(
            &stop_budget,
            nv_win_core::gpu::stop_budget_model::StopPhase::Cleanup,
            stop_trace::CODE_SKIP_POLLER_ALIVE,
        );
        return NtStatus::SUCCESS.raw();
    }
    // FLIP-4b PASSIVE release seat (StopDevice, PASSIVE_LEVEL): the
    // lock-held clear above stashed any withdrawn notifier VA as
    // pending-release; take + unmap it now, outside `state_lock`. The
    // poller is joined and the vsync timer stopped at entry, and the
    // published VA is already 0, so no ISR/DPC/sampler can still read
    // the page (SRC-2b, `dxgk::notifier_bind` module note). Skipped on
    // the poller-alive early return above, matching every other unmap.
    notifier_bind::release_pending_notifier_record(&mut ctx.vblank_chain, &ctx.state_lock);
    // Leave ctx.fences intact until StartDevice resets it.
    for f in &ctx.last_completed_fence {
        f.store(0, Ordering::Release);
    }
    ctx.d3d_q_head.store(0, Ordering::Release);
    ctx.d3d_q_tail.store(0, Ordering::Release);
    if stop_trace::proceed(
        &mut stop_budget,
        nv_win_core::gpu::stop_budget_model::StopPhase::ChannelTeardown,
    ) {
        if !ctx.hw_exec.is_null() {
            let gsp_opt = if ctx.gsp_session.is_null() {
                None
            } else {
                // SAFETY: gsp_session was null-checked immediately above (is_null branch); live pool session for this adapter
                Some(unsafe { &mut *ctx.gsp_session })
            };
            // SAFETY: per teardown_and_free's # Safety contract; hw_exec non-null checked immediately above and gsp_opt/bar0_map are this adapter's live state (deadline-bounded stop variant)
            unsafe {
                HwExecManager::teardown_and_free(
                    ctx.hw_exec,
                    gsp_opt,
                    &mut ctx.bar0_map,
                    stop_budget.deadline_ms(),
                )
            };
            ctx.hw_exec = core::ptr::null_mut();
        }
        stop_trace::mark(
            &stop_budget,
            nv_win_core::gpu::stop_budget_model::StopPhase::ChannelTeardown,
            stop_trace::CODE_OK,
        );
    } else {
        // Budget blown: abandon (leak) the manager and its DMA without
        // freeing either; a live GSP may still reference the DMA buffers.
        // Nulling matches the post-teardown state StartDevice expects.
        ctx.hw_exec = core::ptr::null_mut();
    }
    if stop_trace::proceed(
        &mut stop_budget,
        nv_win_core::gpu::stop_budget_model::StopPhase::GspStop,
    ) {
        if !ctx.gsp_session.is_null() {
            // SAFETY: gsp_session null-checked immediately above; ctx-owned live session, deadline armed for stop_live's bounded waits and cleared right after
            unsafe {
                (*ctx.gsp_session).rpc_deadline_us =
                    stop_budget.deadline_ms().saturating_mul(1_000);
                (*ctx.gsp_session).stop_live(&mut ctx.bar0_map);
                (*ctx.gsp_session).rpc_deadline_us = 0;
            };
        }
        stop_trace::mark(
            &stop_budget,
            nv_win_core::gpu::stop_budget_model::StopPhase::GspStop,
            stop_trace::CODE_OK,
        );
    } else {
        // Budget blown: GSP DMA stays pinned (never freed); abandon the
        // session pointer exactly as after a completed stop_live.
        ctx.gsp_session = core::ptr::null_mut();
    }
    if stop_trace::proceed(
        &mut stop_budget,
        nv_win_core::gpu::stop_budget_model::StopPhase::Cleanup,
    ) {
        ctx.adapter.stop();
        // SAFETY: bar0_map is the live mapping installed at StartDevice; unmapped exactly once on this teardown path
        unsafe { ctx.bar0_map.unmap() };
        stop_trace::mark(
            &stop_budget,
            nv_win_core::gpu::stop_budget_model::StopPhase::Cleanup,
            stop_trace::CODE_OK,
        );
    }
    // Fresh model state for the next StartDevice (per-boot hw kick count
    // is preserved across the restart inside the gate).
    {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        ctx.present_gate.reset_for_restart();
    }
    // SAFETY: called at StartDevice completion milestones; flushes the initialized klog ring to the dump file
    unsafe { klog::flush_to_file() };
    NtStatus::SUCCESS.raw()
}

// IRQL: PASSIVE_LEVEL (public WDK DxgkDdiRemoveDevice contract).
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_remove_device(
    miniport_device_context: Pvoid,
) -> NtStatusRaw {
    klog::record(b"RemoveDevice", 0, 0, 0, 0);
    // Display-only vsync timer: stop it here too (was only stopped in
    // StopDevice). On the remove-without-stop path the timer DPC would
    // otherwise dereference the adapter context freed below (CTX atomic
    // still points at it). Idempotent no-op when never started / already
    // stopped. See docs/STOP_DEVICE_LATENCY.md (B5 race audit R-D).
    kmdod::vsync::stop();
    // SAFETY: called at teardown milestones; flushes the initialized klog ring to the dump file
    unsafe { klog::flush_to_file() };
    if miniport_device_context.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    let ctx_ptr = miniport_device_context.cast::<WddmAdapterContext>();
    clear_active_adapter_ctx(ctx_ptr);
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *ctx_ptr };
    // R6: Remove clears the transient TDR poller pause gate.
    ctx.tdr_active.store(0, Ordering::Release);
    // Vblank drain seat (Remove, K1): retire staged flips and disarm
    // before the poller join/free below, matching the Surprise seat.
    // permit=false: no MMIO on the remove path (device may be gone);
    // EN clear unconditional applies to Stop/TDR only (K3 ruling).
    // FLIP-4b: clear under `state_lock` (stash pending-release); the
    // PASSIVE unmap runs below after the poller join, before the free.
    {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        crate::vblank_chain::stop_vblank(&mut ctx.vblank_chain, &mut ctx.bar0_map, false);
    }
    // Bounded stop budget, same phases as StopDevice (the vsync timer is
    // stopped above, before the budget begins, like StopDevice phase 0).
    let mut stop_budget = stop_trace::begin();
    // SAFETY: ctx is the null-checked live adapter context; the callee's # Safety contract (bounded join, no free on timeout) is upheld by the caller-side skip logic below
    let poller_stopped = unsafe { stop_hw_completion_poller(ctx) };
    stop_budget.set_poller_stopped(poller_stopped);
    stop_trace::mark(
        &stop_budget,
        nv_win_core::gpu::stop_budget_model::StopPhase::PollerJoin,
        if poller_stopped {
            stop_trace::CODE_OK
        } else {
            stop_trace::CODE_POLLER_TIMEOUT
        },
    );
    if !poller_stopped {
        // Poller may still dereference ctx: do NOT free the context (or
        // unmap/free under it) on this call — leak-safe degraded path.
        stop_trace::mark(
            &stop_budget,
            nv_win_core::gpu::stop_budget_model::StopPhase::Cleanup,
            stop_trace::CODE_SKIP_POLLER_ALIVE,
        );
        return NtStatus::SUCCESS.raw();
    }
    // FLIP-4b PASSIVE release seat (RemoveDevice, PASSIVE_LEVEL):
    // take + unmap the pending-release notifier VA outside
    // `state_lock`, after the poller join and before the context free
    // below (the pending VA lives in the context). SRC-2b basis as at
    // the StopDevice seat; skipped on the poller-alive early return.
    notifier_bind::release_pending_notifier_record(&mut ctx.vblank_chain, &ctx.state_lock);
    if stop_trace::proceed(
        &mut stop_budget,
        nv_win_core::gpu::stop_budget_model::StopPhase::ChannelTeardown,
    ) {
        if !ctx.hw_exec.is_null() {
            // SAFETY: per teardown_and_free's # Safety contract; hw_exec non-null checked immediately above (deadline-bounded stop variant, no GSP session)
            unsafe {
                HwExecManager::teardown_and_free(
                    ctx.hw_exec,
                    None,
                    &mut ctx.bar0_map,
                    stop_budget.deadline_ms(),
                )
            };
            ctx.hw_exec = core::ptr::null_mut();
        }
        stop_trace::mark(
            &stop_budget,
            nv_win_core::gpu::stop_budget_model::StopPhase::ChannelTeardown,
            stop_trace::CODE_OK,
        );
    } else {
        ctx.hw_exec = core::ptr::null_mut();
    }
    if stop_trace::proceed(
        &mut stop_budget,
        nv_win_core::gpu::stop_budget_model::StopPhase::GspStop,
    ) {
        if !ctx.gsp_session.is_null() {
            // SAFETY: gsp_session non-null checked immediately above; destroyed exactly once here and nulled right after
            unsafe { GspRuntimeSession::destroy(ctx.gsp_session) };
            ctx.gsp_session = core::ptr::null_mut();
        }
        stop_trace::mark(
            &stop_budget,
            nv_win_core::gpu::stop_budget_model::StopPhase::GspStop,
            stop_trace::CODE_OK,
        );
    } else {
        ctx.gsp_session = core::ptr::null_mut();
    }
    if stop_trace::proceed(
        &mut stop_budget,
        nv_win_core::gpu::stop_budget_model::StopPhase::Cleanup,
    ) {
        ctx.adapter.remove();
        // SAFETY: bar0_map is the live mapping installed at StartDevice; unmapped exactly once on this teardown path
        unsafe { ctx.bar0_map.unmap() };
        stop_trace::mark(
            &stop_budget,
            nv_win_core::gpu::stop_budget_model::StopPhase::Cleanup,
            stop_trace::CODE_OK,
        );
    }
    // SAFETY: miniport_device_context is the AddDevice pool allocation for this adapter, freed exactly once here at RemoveDevice
    unsafe { ExFreePoolWithTag(miniport_device_context, NVWIN_POOL_TAG) };
    if LIVE_ADAPTER_COUNT.fetch_sub(1, Ordering::AcqRel) == 1 {
        // SAFETY: called at RemoveDevice after adapter teardown; destroys the singleton admin device
        unsafe { destroy_admin_device() };
    }
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_set_power_state(
    miniport_device_context: Pvoid,
    hardware_uid: u32,
    device_power_state: u32,
    action_type: u32,
) -> NtStatusRaw {
    let decision =
        power_log::decode_and_log_set_power(action_type, hardware_uid, device_power_state);
    if miniport_device_context.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // `[V]`-model power sequencing (power_lifecycle_model::transition):
    // D0/D3 completions are synchronous in this DDI, so the intermediate
    // state is completed immediately and the merged plan logged. D1/D2
    // have no model event (UNVERIFIED) and stay with `wddm_state` only.
    if let Some(plan) = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        ctx.present_gate.note_power(decision)
    } {
        power_log::log_power_plan(&plan);
    }
    // Vblank power seats (G6): D3 (PowerDeviceD3=4) drains as Stop; D0 (1)
    // installs a fresh chain. Drain never blocks the transition.
    if device_power_state == 4 {
        // EN clear unconditional (de-init, K3 ruling; D3 is stop-like).
        // FLIP-4b §298: clear under `state_lock` (the readiness/pending
        // mutation domain); PASSIVE drain below, outside the lock.
        {
            // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
            let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
            crate::vblank_chain::stop_vblank(&mut ctx.vblank_chain, &mut ctx.bar0_map, true);
        }
        // FLIP-4b PASSIVE release seat (SetPowerState D3, PASSIVE_LEVEL
        // per the public DxgkDdiSetPowerState contract): take + unmap
        // the pending-release VA outside `state_lock` now, so the D0
        // fresh-chain init below can never zero a live stash (the
        // §298 D3->D0 leak). SRC-2b basis as at the StopDevice seat.
        notifier_bind::release_pending_notifier_record(&mut ctx.vblank_chain, &ctx.state_lock);
    } else if device_power_state == 1 {
        // FLIP-4b §298: drain any remaining pending-release VA at
        // PASSIVE BEFORE init_in_place rewrites (zeroes) the chain
        // fields — covers a stash deferred past D3 (e.g. surprise
        // stop drained here instead of at Remove). Idempotent no-op
        // when D3 already drained.
        notifier_bind::release_pending_notifier_record(&mut ctx.vblank_chain, &ctx.state_lock);
        // Fresh chain at D0 (plain-data state: overwrite in place).
        // SAFETY: ctx.vblank_chain holds expired plain-data state with no
        // Drop obligations; init_in_place rewrites every field.
        unsafe {
            crate::vblank_chain::VblankChainState::init_in_place(
                core::ptr::addr_of_mut!((*ctx).vblank_chain),
                0,
                4,
                fw_flip_timing(),
            );
        }
    }
    NtStatus::from_nv_status(ctx.wddm_state.set_power_state(device_power_state)).raw()
}

// IRQL: any level up to HIGH_LEVEL (WDK: can be called at any IRQL; body is empty) [D].
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_reset_device(
    _miniport_device_context: Pvoid,
) {
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_stop_device_and_release_post_display_ownership(
    miniport_device_context: Pvoid,
    _target_id: u32,
    display_info: Pvoid,
) -> NtStatusRaw {
    if !display_info.is_null() {
        // SAFETY: dxgkrnl-owned output buffer for this DDI (fixed documented size 0x28; null-checked at handler entry)
        let out = unsafe { core::slice::from_raw_parts_mut(display_info.cast::<u8>(), 0x28) };
        for b in out.iter_mut() {
            *b = core::hint::black_box(0);
        }
    }
    // SAFETY: per stop_device's contract; called from the unload path for this adapter's live context
    unsafe { dxgk_ddi_stop_device(miniport_device_context) }
}

// IRQL: any level up to HIGH_LEVEL (WDK: can be called at any IRQL; body is a pure NOT_SUPPORTED return) [D].
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_system_display_enable(
    _miniport_device_context: Pvoid,
    _target_id: u32,
    _flags: Pvoid,
    _width: *mut u32,
    _height: *mut u32,
    _color_format: *mut u32,
) -> NtStatusRaw {
    NtStatus::NOT_SUPPORTED.raw()
}

// IRQL: any level up to HIGH_LEVEL (WDK: can be called at any IRQL; body is empty) [D].
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_system_display_write(
    _miniport_device_context: Pvoid,
    _source: Pvoid,
    _source_width: u32,
    _source_height: u32,
    _source_stride: u32,
    _pos_x: u32,
    _pos_y: u32,
) {
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_notify_surprise_removal(
    miniport_device_context: Pvoid,
    _removal_type: u32,
) -> NtStatusRaw {
    if !miniport_device_context.is_null() {
        // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
        let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
        // `[V]`-model surprise-removal sequencing: the emitted plan must
        // contain zero GPU-touching steps (invariant); the count is logged
        // as proof. Computed under the adapter lock, logged after it.
        let (plan_len, gpu_steps) = {
            // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
            let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
            ctx.present_gate.note_surprise()
        };
        klog::record(b"SrpPlan", plan_len, gpu_steps, 0, 0);
        // Vblank drain seat (surprise removal): permit=false — never touch
        // MMIO on a surprise-removed device; software drain/disarm only.
        // FLIP-4b §298: clear under `state_lock` like every other
        // stop_vblank seat (readiness/pending domain). NO unmap here:
        // the device is surprise-removed, so the stash stays pending
        // for the Remove/Stop PASSIVE release seat (or the D0 drain).
        {
            // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
            let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
            crate::vblank_chain::stop_vblank(&mut ctx.vblank_chain, &mut ctx.bar0_map, false);
        }
        clear_active_adapter_ctx(miniport_device_context.cast::<WddmAdapterContext>());
    }
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiExchangePreStartInfo`. IRQL: PASSIVE_LEVEL [D] (always
/// called at PASSIVE; pageable where possible). Deny-safe output:
/// both documented capabilities are claimed FALSE — this driver
/// does not preserve the firmware boot display across StartDevice
/// (that promise belongs to the gate-5 executor) and does not
/// maintain a CPU VA mapping of the UEFI framebuffer during
/// startup. The Input word is preserved verbatim.
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_exchange_pre_start_info(
    _adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: args non-null; DXGK_PRE_START_INFO is the pinned
    // 8-byte mirror; read_unaligned is alignment-safe.
    let mut parsed = unsafe {
        core::ptr::read_unaligned(args.cast::<nv_win_abi::wddm_args::DxgkPreStartInfo>())
    };
    let in_word = parsed.input;
    parsed.output = 0;
    // SAFETY: same non-null pinned arg block as the read above.
    unsafe {
        core::ptr::write_unaligned(
            args.cast::<nv_win_abi::wddm_args::DxgkPreStartInfo>(),
            parsed,
        )
    };
    static PREST_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    record_if_changed(
        &PREST_LAST,
        b"KdPreSt",
        u64::from(in_word & 0xffff),
        u64::from(in_word),
        0,
        0,
        0,
    );
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_calibrate_gpu_clock(
    adapter: Pvoid,
    _node_ordinal: u32,
    _engine_ordinal: u32,
    clock_calibration: Pvoid,
) -> NtStatusRaw {
    if adapter.is_null() || clock_calibration.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    use nv_win_core::gpu::MmioAccess;
    // SAFETY: adapter is this adapter's WddmAdapterContext pointer from the dxgkrnl DDI call (null-checked at handler entry)
    let ctx = unsafe { &*adapter.cast::<WddmAdapterContext>() };
    // Read real 64-bit GPU PTIMER nanosecond counter (NV_PTIMER_TIME_1 0x9410 / TIME_0 0x9400).
    let hi = u64::from(ctx.bar0_map.read32(0x9410));
    let lo = u64::from(ctx.bar0_map.read32(0x9400));
    let gpu_ns = (hi << 32) | lo;
    // SAFETY: clock_calibration output buffer is null-checked at entry above; fixed documented size is 24 bytes
    let out = unsafe { core::slice::from_raw_parts_mut(clock_calibration.cast::<u8>(), 24) };
    // DXGKARG_CALIBRATEGPUCLOCK: +0x00 GpuClockCounter, +0x08 CpuClockCounter, +0x10 Flags
    out[0..8].copy_from_slice(&gpu_ns.to_le_bytes());
    out[8..16].copy_from_slice(&gpu_ns.to_le_bytes());
    out[16..24].copy_from_slice(&0u64.to_le_bytes());
    NtStatus::SUCCESS.raw()
}

// IRQL: any level up to HIGH_LEVEL (empty no-op; touches no memory) [A].
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_set_stable_power_state(
    _adapter: Pvoid,
    _args: Pvoid,
) {
}

/// Ampere stage-one boot (FWSEC-FRTS + Booter Load + GSP RISC-V start) when the three firmware files are staged;
/// otherwise (no hardware touched) the FRTS-only probe. Separate non-inlined function to keep `DriverEntry`'s frame small.
#[inline(never)]
/// # Safety
/// ctx/bars/pci_bus are this adapter's validated StartDevice state (live BAR mapping and probed identity).
unsafe fn ampere_boot_or_probe(
    ctx: &mut WddmAdapterContext,
    bars: (PciResourceBar, PciResourceBar, PciResourceBar),
    pci_bus: u32,
) {
    let mut frts_only = ctx.gsp_session.is_null();
    if !frts_only {
        // SAFETY: gsp_session is the live pool session allocated at AddDevice and non-null on the paths reaching here
        let gsp = unsafe { &mut *ctx.gsp_session };
        // SAFETY: per try_start_live's contract; gsp session, bar0_map and BARs are this adapter's validated StartDevice state
        let r = unsafe {
            gsp.try_start_ampere(
                &mut ctx.bar0_map,
                bars.0,
                bars.1,
                bars.2,
                pci_bus,
                &ctx.present_gate,
            )
        };
        frts_only = r == Err(crate::gsp_session::AmpereBootError::NoFirmware);
    }
    if frts_only {
        // SAFETY: per probe_frts's contract; bar0_map is the live mapping installed at StartDevice
        unsafe { crate::ga10x_frts::probe_frts(&mut ctx.bar0_map) };
    }
}
