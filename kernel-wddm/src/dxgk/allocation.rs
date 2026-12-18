//! Device, process, context, and allocation DDI implementations.

use crate::dxgk::{
    ddi_count, record_if_changed, umd_private, DxgkAllocationInfo, DxgkArgCreateAllocation,
    DxgkArgCreateContext, DxgkArgCreateDevice, DxgkArgCreateProcess, DxgkArgDescribeAllocation,
    DxgkArgDestroyAllocation, DxgkArgOpenAllocation, DxgkContextInfo, GspLockGuard,
    WddmAdapterContext, WddmAllocationWrapper, WddmContextWrapper, WddmDeviceWrapper,
    WddmProcessWrapper,
};
use crate::klog;
use crate::nt::{
    ExAllocatePool2, ExFreePoolWithTag, NtStatusRaw, Pvoid, NVWIN_POOL_TAG, POOL_FLAG_NON_PAGED,
};
use core::mem::size_of;
use core::sync::atomic::AtomicU64;
use nv_win_abi::le::{u32_at, u64_at};
use nv_win_abi::NtStatus;
use nv_win_core::gpu::chip_arch::ArchFamily;
use nv_win_core::wddm_state::{
    page_round_up_checked, validate_create_allocation_count, WddmAllocationDesc,
    MAX_WDDM_CREATE_ALLOCATION_COUNT,
};

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_create_device(
    miniport_device_context: Pvoid,
    args: *mut DxgkArgCreateDevice,
) -> NtStatusRaw {
    ddi_count(2);
    klog::record(b"DdiCrDev", 0, 0, 0, 0);
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    let adapter_ptr = miniport_device_context.cast::<WddmAdapterContext>();
    // SAFETY: adapter_ptr is miniport_device_context cast to the WddmAdapterContext stored by AddDevice (null-checked at handler entry)
    let ctx = unsafe { &mut *adapter_ptr };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &mut *args };
    let handle = match ctx.wddm_state.create_device(arg.flags) {
        Ok(h) => h,
        Err(nv_err) => return NtStatus::from_nv_status(nv_err).raw(),
    };
    // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
    let raw = unsafe {
        ExAllocatePool2(
            POOL_FLAG_NON_PAGED,
            size_of::<WddmDeviceWrapper>(),
            NVWIN_POOL_TAG,
        )
    };
    if raw.is_null() {
        let _ = ctx.wddm_state.destroy_device(handle);
        return NtStatus::INSUFFICIENT_RESOURCES.raw();
    }
    // SAFETY: raw is the non-null checked pool block immediately above; wrapper fields are initialized here before the handle is returned
    unsafe {
        let w = raw.cast::<WddmDeviceWrapper>();
        (*w).adapter = adapter_ptr;
        (*w).handle = handle;
        arg.h_device = raw;
    }
    klog::record(b"CreateDev", u64::from(handle), u64::from(arg.flags), 0, 0);
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_destroy_device(
    h_device: Pvoid,
) -> NtStatusRaw {
    if h_device.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: handle refers to a wrapper allocated by this driver at create time; validated at handler entry and freed exactly once on the destroy path
    let w = unsafe { &*h_device.cast::<WddmDeviceWrapper>() };
    if !w.adapter.is_null() {
        // SAFETY: wrapper back-pointer stored at creation time; points at this adapter's live context
        let ctx = unsafe { &mut *w.adapter };
        let _ = ctx.wddm_state.destroy_device(w.handle);
    }
    // SAFETY: matching ExAllocatePool2 wrapper/context block, freed exactly once here
    unsafe { ExFreePoolWithTag(h_device, NVWIN_POOL_TAG) };
    NtStatus::SUCCESS.raw()
}

/// d3d10warp allocation private data is 0x60 bytes; the byte size is dword index 6 (offset 0x18). `[O]` see HANDOFF 0a149.
const WARP_ALLOC_PRIV_MIN: u32 = 0x1c;
const WARP_ALLOC_PRIV_SIZE_DWORD: usize = 6;
/// Sanity cap for a WARP surface (1 GiB); larger values are ignored and fall back to one page.
const WARP_ALLOC_MAX_BYTES: u32 = 0x4000_0000;

/// F9 unwind for a partially-failed `DxgkDdiCreateAllocation`: destroys
/// every completed iteration in `created` (validator registration,
/// model entry, pool wrapper, in reverse order) plus the optional
/// in-flight model handle whose wrapper allocation failed. Entries in
/// `created` beyond the completed prefix are never touched: their
/// `h_allocation` fields were not yet written by this call.
///
/// IRQL: PASSIVE_LEVEL [D] (only called from the CreateAllocation DDI
/// failure exits below; the model destroys briefly raise to DISPATCH
/// under `state_lock`, exactly like the create path, and the pool
/// frees run at PASSIVE).
///
/// # Safety
/// `created` must be the prefix of the allocation-info array whose
/// iterations completed (each has `h_allocation` set to a wrapper this
/// call allocated and has not published on a success return).
#[inline(never)]
// SAFETY: `created`/`pending_handle` contract in the doc comment above.
unsafe fn unwind_create_allocation(
    ctx: &mut WddmAdapterContext,
    created: &mut [DxgkAllocationInfo],
    pending_handle: Option<u32>,
) {
    if let Some(handle) = pending_handle {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _ = ctx.wddm_state.destroy_allocation(handle);
    }
    for info in created.iter_mut().rev() {
        let raw = info.h_allocation;
        if raw.is_null() {
            continue;
        }
        info.h_allocation = core::ptr::null_mut();
        // SAFETY: raw is a wrapper allocated by this call and not yet published; the handle is read before the block is freed below
        let handle = unsafe { (*raw.cast::<WddmAllocationWrapper>()).handle };
        let _ = ctx.submit_validator.unregister_alloc(raw as usize as u32);
        {
            // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
            let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
            let _ = ctx.wddm_state.destroy_allocation(handle);
        }
        // SAFETY: matching ExAllocatePool2 wrapper block, freed exactly once here
        unsafe { ExFreePoolWithTag(raw, NVWIN_POOL_TAG) };
    }
}

/// `DxgkDdiCreateAllocation`. IRQL: PASSIVE_LEVEL [D].
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_create_allocation(
    miniport_device_context: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    ddi_count(8);
    klog::record(b"DdiCrAlloc", 0, 0, 0, 0);
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    let adapter_ptr = miniport_device_context.cast::<WddmAdapterContext>();
    // SAFETY: adapter_ptr is miniport_device_context cast to the WddmAdapterContext stored by AddDevice (null-checked at handler entry)
    let ctx = unsafe { &mut *adapter_ptr };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &mut *args.cast::<DxgkArgCreateAllocation>() };
    if arg.num_allocations == 0 || arg.p_allocation_info.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // F9: cap the count at the model allocation-table capacity before
    // forming the info slice; an over-cap call fails before creating
    // anything, so no unwind is needed on this exit.
    let count = match validate_create_allocation_count(arg.num_allocations) {
        Ok(count) => count,
        Err(status) => return NtStatus::from_nv_status(status).raw(),
    };
    // SAFETY: num_allocations > 0 and p_allocation_info non-null were checked immediately above; count is exactly arg.num_allocations
    let infos = unsafe { core::slice::from_raw_parts_mut(arg.p_allocation_info, count) };
    let mut first_handle: u32 = 0;
    // F9: completed-iteration prefix + in-flight model handle, used by
    // `unwind_create_allocation` on any mid-loop failure exit below.
    let mut completed: usize = 0;
    let mut pending_handle: Option<u32> = None;
    let mut failure: Option<NtStatusRaw> = None;

    for info in infos.iter_mut() {
        let mut alloc_size: u64 = 0x1000;
        let mut seg_pref: u32 = 1; // 1=VRAM, 2=SysMem, 3=VRAM|SysMem
        let mut is_nvdx = false;
        // dxgkrnl-created standard allocation (primary / shadow / staging / GDI): see `STD_ALLOC_MAGIC`.
        let mut std_geom: Option<(u32, u32, u32, u32, u32)> = None; // (kind, width, height, format, pitch)
                                                                    // UMD-private NVSA envelope (magic-gated; dormant for current
                                                                    // NVDX/std private data): fail closed on invalid envelopes.
        let mut umd_alloc_ok = false;
        if !info.p_private_driver_data.is_null() {
            match umd_private::inspect_alloc_private(
                &ctx.submit_validator,
                info.p_private_driver_data as usize,
                info.private_driver_data_size,
            ) {
                umd_private::EnvelopeVerdict::Valid(_) => {
                    umd_alloc_ok = true;
                }
                umd_private::EnvelopeVerdict::Invalid(code) => {
                    static UMDALLOC_BAD: AtomicU64 = AtomicU64::new(u64::MAX);
                    record_if_changed(&UMDALLOC_BAD, b"KdUmdBad", code, 2, code, 0, 0);
                    failure = Some(NtStatus::INVALID_PARAMETER.raw());
                    break;
                }
                umd_private::EnvelopeVerdict::NotEnvelope => {}
            }
        }
        if !info.p_private_driver_data.is_null()
            && info.private_driver_data_size == STD_ALLOC_PRIV_SIZE
        {
            let w =
                // SAFETY: private_driver_data_size == STD_ALLOC_PRIV_SIZE (8 dwords) checked immediately above
                unsafe { core::slice::from_raw_parts(info.p_private_driver_data.cast::<u32>(), 8) };
            if w[0] == STD_ALLOC_MAGIC {
                std_geom = Some((w[1], w[2], w[3], w[4], w[5]));
                // F4: both factors are u32 so the product cannot
                // overflow u64; the checked round + segment cap deny
                // oversized geometries instead of wrapping.
                match page_round_up_checked((u64::from(w[5]) * u64::from(w[3])).max(0x1000)) {
                    Ok(rounded) => alloc_size = rounded,
                    Err(status) => {
                        failure = Some(NtStatus::from_nv_status(status).raw());
                        break;
                    }
                }
            }
        }
        if !info.p_private_driver_data.is_null() && info.private_driver_data_size >= 0x120 {
            // SAFETY: private_driver_data_size >= 0x120 (and non-null pointer) checked immediately above; the slice length is exactly that size
            let pdata = unsafe {
                core::slice::from_raw_parts_mut(
                    info.p_private_driver_data.cast::<u8>(),
                    info.private_driver_data_size as usize,
                )
            };
            let magic = u32_at(pdata, 0).unwrap_or(0);
            if magic == nv_win_abi::wddm::NVL_ESC_SIGNATURE {
                let sub_magic = u32_at(pdata, 0x0c).unwrap_or(0);
                let hdr_flags = u32_at(pdata, 0x10).unwrap_or(0);
                // "NVDX" (D3D12/DXGI), "NVGL" (Vulkan/OpenGL), or "NV**" with hdr_flags==0x80
                // (`nvcuvid.dll` +0x6ecb VidMm-backed SysMem with pSystemMem==NULL).
                is_nvdx = sub_magic == 0x4e56_4458
                    || sub_magic == 0x4e56_474c
                    || (sub_magic == 0x4e56_2a2a && hdr_flags == 0x80);
                let sz_hi = u64_at(pdata, 0x116).unwrap_or(0);
                let sz_lo = u64_at(pdata, 0xce).unwrap_or(0);
                let is_nvgl = sub_magic == 0x4e56_474c;
                let sz_dx = if is_nvgl {
                    let s70 = u64::from(u32_at(pdata, 0x70).unwrap_or(0));
                    let s74 = u64::from(u32_at(pdata, 0x74).unwrap_or(0));
                    s70.max(s74)
                } else if is_nvdx {
                    let s30 = u64::from(u32_at(pdata, 0x30).unwrap_or(0));
                    let s112 = u64::from(u32_at(pdata, 0x112).unwrap_or(0));
                    s30.max(s112)
                } else {
                    0
                };
                let raw_sz = if sz_hi != 0 {
                    sz_hi
                } else if sz_lo != 0 {
                    sz_lo
                } else {
                    sz_dx
                };
                if raw_sz != 0 {
                    // F4: `raw_sz` is UMD-private-data-controlled; the
                    // previous `(raw_sz + 0xfff)` overflowed `u64` and
                    // bugchecked under `overflow-checks = true`.
                    match page_round_up_checked(raw_sz) {
                        Ok(rounded) => alloc_size = rounded,
                        Err(status) => {
                            failure = Some(NtStatus::from_nv_status(status).raw());
                            break;
                        }
                    }
                }
                // For chunked NVGL allocations (e.g. 72 MiB split into 32 MiB chunks via `sz_hi`),
                // `nvoglv64.dll` (`0xA7E207`) reads back `pdata[+0xCE]` to know how many bytes
                // this chunk satisfied and loops to allocate remaining chunks when `< total`.
                if is_nvdx && (sz_lo == 0 || (is_nvgl && sz_hi != 0 && sz_hi < sz_lo)) {
                    pdata[0xce..0xd6].copy_from_slice(&alloc_size.to_le_bytes());
                }
                seg_pref = u32_at(pdata, 0x72).unwrap_or(0);
            }
        }
        // NVIDIA UMD private-data segment preference (+0x72):
        //   0x01 / 0x03 = local VRAM (pSystemMem == NULL)
        //   0x02 / 0x40 = SysMem; NVDX with seg_pref==2 uses VidMm-backed SysMem (pSystemMem==NULL),
        //                 while CUDA / 0x40 uses ExistingSysMem (pSystemMem!=NULL).
        // Standard surfaces (primary/shadow/staging/GDI) go to the system-memory segment: `[VM]` #141 showed VidMm's
        // CPU lock of a CpuVisible VRAM allocation (`MapInCpuVisibleSegment` -> `VIDMM_GLOBAL::Rotate`) dereferences
        // a NULL per-allocation object we do not provide (bugcheck 0x7E). No scanout/GPU access of these yet.
        // Foreign (non-NVIDIA) allocation private data, e.g. WARP/d3d10warp (`PRAK` present block): the layout is not
        // decoded (`docs/UMD_D3D11_CONTRACT.md` §9), so never interpret it. Place it CPU-visible in the system segment
        // (VRAM CpuVisible hit the VidMm NULL-object bugcheck, see above), size from dxgkrnl's incoming value.
        let foreign_priv = std_geom.is_none()
            && !info.p_private_driver_data.is_null()
            && info.private_driver_data_size >= 4
            // SAFETY: foreign-priv guard immediately above checks non-null, size >= 4, and std_geom absent before this read
            && unsafe { core::ptr::read_unaligned(info.p_private_driver_data.cast::<u32>()) }
                != nv_win_abi::wddm::NVL_ESC_SIGNATURE;
        if foreign_priv {
            let pw = info.p_private_driver_data.cast::<u32>();
            // SAFETY: foreign-priv guard checks size >= 4 immediately above; n bounds the dword reads to the private-data extent
            let (d0, d1) = unsafe {
                let n = (info.private_driver_data_size as usize) / 4;
                (
                    core::ptr::read_unaligned(pw),
                    if n >= 2 {
                        core::ptr::read_unaligned(pw.add(1))
                    } else {
                        0
                    },
                )
            };
            if info.size != 0 {
                // F4: same checked round for the dxgkrnl-supplied size.
                match page_round_up_checked(info.size as u64) {
                    Ok(rounded) => alloc_size = rounded,
                    Err(status) => {
                        failure = Some(NtStatus::from_nv_status(status).raw());
                        break;
                    }
                }
            } else if info.private_driver_data_size >= WARP_ALLOC_PRIV_MIN {
                // [O] d3d10warp `UMDevice::AllocateKmMemory` private data (0x60 B, cdb on NtGdiDdDDICreateAllocation,
                // `docs/UMD_D3D11_CONTRACT.md` 9a): dword +0x18 is the allocation byte size (texture incl. mip chain /
                // array slices, or buffer bytes); +0x14 is the row pitch. dxgkrnl passes `info.size == 0`.
                let bytes =
                    // SAFETY: size >= WARP_ALLOC_PRIV_MIN (0x1c) checked immediately above covers dword index 6; pw points into that private data
                    unsafe { core::ptr::read_unaligned(pw.add(WARP_ALLOC_PRIV_SIZE_DWORD)) };
                if bytes != 0 && bytes <= WARP_ALLOC_MAX_BYTES {
                    // `bytes` is u32-capped above; checked round for uniformity (F4).
                    if let Ok(rounded) = page_round_up_checked(u64::from(bytes)) {
                        alloc_size = rounded;
                    }
                }
            }
            klog::record(
                b"ForeignAl",
                u64::from(info.private_driver_data_size),
                u64::from(d0) | (u64::from(d1) << 32),
                info.size as u64,
                alloc_size,
            );
        }
        let sysmem_only =
            std_geom.is_some() || foreign_priv || seg_pref == 2 || (seg_pref & 0x40) != 0;
        let existing_sysmem = !is_nvdx && std_geom.is_none() && !foreign_priv && sysmem_only;
        // Segment/alignment decision (real seg_pref + alloc_size from the
        // args/private data above): alignment class via
        // vram_vaspace_model, logged change-only (key excludes the
        // continuously varying alloc_size).
        {
            let align = nv_win_core::gpu::vram_vaspace_model::alignment_for_size(alloc_size);
            static ALLOCDEC_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
            let alloc_key = u64::from(seg_pref)
                | ((align.bytes() as u64) << 16)
                | ((sysmem_only as u64) << 40)
                | ((existing_sysmem as u64) << 41);
            record_if_changed(
                &ALLOCDEC_LAST,
                b"KdAllocD",
                alloc_key,
                u64::from(seg_pref),
                align.bytes(),
                alloc_size,
                u64::from(sysmem_only),
            );
        }
        let handle = {
            // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
            let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
            match ctx.wddm_state.create_allocation(&WddmAllocationDesc {
                device_handle: 0,
                size: alloc_size,
                alignment: 0x1000,
                prefer_vram: !sysmem_only,
                width: 0,
                height: 0,
                pitch: 0,
                format: 0,
            }) {
                Ok(entry) => entry.handle,
                Err(e) => {
                    failure = Some(NtStatus::from_nv_status(e).raw());
                    break;
                }
            }
        };
        if first_handle == 0 {
            first_handle = handle;
        }
        // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
        let raw = unsafe {
            ExAllocatePool2(
                POOL_FLAG_NON_PAGED,
                size_of::<WddmAllocationWrapper>(),
                NVWIN_POOL_TAG,
            )
        };
        if raw.is_null() {
            pending_handle = Some(handle);
            failure = Some(NtStatus::INSUFFICIENT_RESOURCES.raw());
            break;
        }
        // SAFETY: raw is the non-null checked pool block immediately above; wrapper fields are initialized here before the handle is returned
        unsafe {
            let w = raw.cast::<WddmAllocationWrapper>();
            (*w).adapter = adapter_ptr;
            (*w).handle = handle;
            (*w)._pad = 0;
            (*w).size = alloc_size;
            let (_, gw, gh, gf, gp) = std_geom.unwrap_or((0, 0, 0, 0, 0));
            (*w).width = gw;
            (*w).height = gh;
            (*w).format = gf;
            (*w).pitch = gp;
        }
        if let Some((kind, gw, gh, _, gp)) = std_geom {
            klog::record(
                b"StdCrAl",
                u64::from(kind),
                u64::from(gw),
                u64::from(gh),
                u64::from(gp),
            );
        }
        info.alignment = 0x1000;
        info.size = alloc_size as usize;
        info.pitch_aligned_size = 0;
        info.hinted_bank = 0;
        if sysmem_only {
            // Segment 2 = coherent SysMem Aperture (upgraded to implicit system memory Segment 0
            // by VidMm under WDDM 2.0 GpuMmuSupported), pinning user-mode pSystemMem via
            // ExistingSysMem (0x10) | Cached (0x4).
            info.preferred_segment = 2;
            info.supported_read_segment_set = 2; // bit 1 = Segment 2
            info.supported_write_segment_set = 2;
            info.eviction_segment_set = 0;
            // Standard surfaces: CpuVisible only (`[VM]` #142: VidMm `CreateOneAllocation` rejected CpuVisible|Cached
            // with line 0xBB5 for the CDD primary).
            info.flags = if std_geom.is_some() || foreign_priv {
                0x01
            } else if existing_sysmem {
                0x14
            } else {
                0x05
            }; // Cached | ExistingSysMem vs CpuVisible | Cached
        } else {
            // Segment 1 = local BAR1 VRAM (`CpuVisible | LocalBudgetGroup`).
            info.preferred_segment = 1;
            info.supported_read_segment_set = 1;
            info.supported_write_segment_set = 1;
            info.eviction_segment_set = 0;
            info.flags = 0x1; // CpuVisible
        }
        info.physical_adapter_index = 0;
        info.h_allocation = raw;
        if umd_alloc_ok {
            // Register the KMD handle (low 32 bits; UMD handles are u32
            // by contract) for later NVSB ownership checks.
            let _ = ctx.submit_validator.register_alloc(raw as usize as u32);
        }
        info.allocation_priority = 0x7800_0000; // D3DDDI_ALLOCATIONPRIORITY_NORMAL
        if seg_pref != 1 && seg_pref != 2 && seg_pref != 3 && seg_pref != 0x40 {
            klog::record(
                b"CreateAl",
                u64::from(handle),
                alloc_size,
                u64::from(seg_pref),
                u64::from(info.private_driver_data_size),
            );
        }
        completed += 1;
    }
    if let Some(status) = failure {
        // F9: destroy everything this call created before reporting
        // the failure; completed iterations live in `infos[..completed]`.
        // SAFETY: `completed` counts exactly the iterations that set `h_allocation` above; `pending_handle` is the model handle whose wrapper failed
        unsafe {
            unwind_create_allocation(ctx, &mut infos[..completed], pending_handle);
        }
        return status;
    }
    if (arg.flags & 1) != 0 && arg.h_resource.is_null() && first_handle != 0 {
        arg.h_resource = (0x5245_0000usize | (first_handle as usize)) as Pvoid;
    }
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_destroy_allocation(
    miniport_device_context: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args.cast::<DxgkArgDestroyAllocation>() };
    {
        static DESALL_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        let key = u64::from(arg.num_allocations) | ((arg.flags as u64) << 32);
        record_if_changed(
            &DESALL_LAST,
            b"KdDesAll",
            key,
            u64::from(arg.num_allocations),
            u64::from(arg.flags),
            0,
            0,
        );
    }
    if arg.num_allocations > 0 && !arg.p_allocation_list.is_null() {
        // SAFETY: num_allocations > 0 and the list pointer non-null were checked immediately above; length is exactly arg.num_allocations
        let list = unsafe {
            core::slice::from_raw_parts(arg.p_allocation_list, arg.num_allocations as usize)
        };
        for &h_alloc in list {
            if !h_alloc.is_null() {
                // SAFETY: handle refers to a wrapper allocated by this driver at create time; validated at handler entry and freed exactly once on the destroy path
                let w = unsafe { &*h_alloc.cast::<WddmAllocationWrapper>() };
                {
                    // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
                    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
                    let _ = ctx.wddm_state.destroy_allocation(w.handle);
                }
                // SAFETY: matching ExAllocatePool2 wrapper/context block, freed exactly once here
                unsafe { ExFreePoolWithTag(h_alloc, NVWIN_POOL_TAG) };
            }
        }
    }
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_describe_allocation(
    miniport_device_context: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &mut *args.cast::<DxgkArgDescribeAllocation>() };
    if !arg.h_allocation.is_null() {
        // SAFETY: handle refers to a wrapper allocated by this driver at create time; validated at handler entry and freed exactly once on the destroy path
        let w = unsafe { &*arg.h_allocation.cast::<WddmAllocationWrapper>() };
        if w.width != 0 {
            arg.width = w.width;
            arg.height = w.height;
            arg.format = w.format;
            arg.refresh_rate = [60, 1];
        }
    }
    if arg.width == 0 {
        arg.width = 1;
        arg.height = 1;
    }
    {
        static DESC_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        record_if_changed(
            &DESC_LAST,
            b"KdDescAl",
            arg.h_allocation as u64,
            arg.h_allocation as u64,
            u64::from(arg.width),
            u64::from(arg.height),
            u64::from(arg.format),
        );
    }
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiOpenAllocation`. IRQL: PASSIVE_LEVEL [D].
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_open_allocation(
    h_device: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    klog::record(b"DdiOpenAl", 0, 0, 0, 0);
    if h_device.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args.cast::<DxgkArgOpenAllocation>() };
    {
        static OPENALL_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        let key = u64::from(arg.num_allocations) | ((arg.flags as u64) << 32);
        record_if_changed(
            &OPENALL_LAST,
            b"KdOpenAl",
            key,
            u64::from(arg.num_allocations),
            u64::from(arg.flags),
            0,
            0,
        );
    }
    // F4/F9: same count bound as CreateAllocation — refuse to form an
    // unbounded slice from the caller-supplied count.
    if arg.num_allocations > MAX_WDDM_CREATE_ALLOCATION_COUNT {
        return NtStatus::INSUFFICIENT_RESOURCES.raw();
    }
    if arg.num_allocations > 0 && !arg.p_open_allocation.is_null() {
        // SAFETY: num_allocations > 0 and the list pointer non-null were checked immediately above; length is exactly arg.num_allocations, capped above
        let list = unsafe {
            core::slice::from_raw_parts_mut(arg.p_open_allocation, arg.num_allocations as usize)
        };
        for item in list.iter_mut() {
            item.h_device_specific_allocation =
                (0x4F50_0000_0000usize | (item.h_allocation as usize)) as Pvoid;
            if !item.p_private_driver_data.is_null() && item.private_driver_data_size >= 0x120 {
                // SAFETY: private_driver_data_size >= 0x120 (and non-null pointer) checked immediately above; the slice length is exactly that size
                let pdata = unsafe {
                    core::slice::from_raw_parts_mut(
                        item.p_private_driver_data.cast::<u8>(),
                        item.private_driver_data_size as usize,
                    )
                };
                let magic = u32_at(pdata, 0).unwrap_or(0);
                let sub_magic = u32_at(pdata, 0x0c).unwrap_or(0);
                if magic == nv_win_abi::wddm::NVL_ESC_SIGNATURE
                    && (sub_magic == 0x4e56_4458 || sub_magic == 0x4e56_474c)
                {
                    let sz_hi = u64_at(pdata, 0x116).unwrap_or(0);
                    let sz_lo = u64_at(pdata, 0xce).unwrap_or(0);
                    let s30 = u64::from(u32_at(pdata, 0x30).unwrap_or(0));
                    let s112 = u64::from(u32_at(pdata, 0x112).unwrap_or(0));
                    let raw = if sz_hi != 0 {
                        sz_hi
                    } else if sz_lo != 0 {
                        sz_lo
                    } else {
                        s30.max(s112)
                    };
                    // F4: checked round; an overflowing/oversized
                    // private-data size denies the whole open instead
                    // of wrapping (earlier items only received the
                    // deterministic derived handle value above).
                    match page_round_up_checked(raw) {
                        Ok(aligned) => pdata[0xce..0xd6].copy_from_slice(&aligned.to_le_bytes()),
                        Err(status) => return NtStatus::from_nv_status(status).raw(),
                    }
                }
            }
        }
    }
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_create_process(
    miniport_device_context: Pvoid,
    args: *mut DxgkArgCreateProcess,
) -> NtStatusRaw {
    klog::record(b"DdiCrProc", 0, 0, 0, 0);
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    let adapter_ptr = miniport_device_context.cast::<WddmAdapterContext>();
    // SAFETY: adapter_ptr is miniport_device_context cast to the WddmAdapterContext stored by AddDevice (null-checked at handler entry)
    let ctx = unsafe { &mut *adapter_ptr };
    let family = ctx
        .adapter
        .identity
        .map_or(ArchFamily::Blackwell2, |id| id.arch_family);
    let handle = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        match ctx.wddm_state.create_process(family) {
            Ok(h) => h,
            Err(e) => return NtStatus::from_nv_status(e).raw(),
        }
    };
    // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
    let raw = unsafe {
        ExAllocatePool2(
            POOL_FLAG_NON_PAGED,
            size_of::<WddmProcessWrapper>(),
            NVWIN_POOL_TAG,
        )
    };
    if raw.is_null() {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _ = ctx.wddm_state.destroy_process(handle);
        return NtStatus::INSUFFICIENT_RESOURCES.raw();
    }
    // SAFETY: raw is the non-null checked pool block immediately above; wrapper fields are initialized here before the handle is returned
    unsafe {
        let w = raw.cast::<WddmProcessWrapper>();
        (*w).adapter = adapter_ptr;
        (*w).handle = handle;
        (*args).h_kmd_process = raw;
    }
    klog::record(b"CreateProc", u64::from(handle), 0, 0, 0);
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_destroy_process(
    miniport_device_context: Pvoid,
    h_kmd_process: Pvoid,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || h_kmd_process.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: handle refers to a wrapper allocated by this driver at create time; validated at handler entry and freed exactly once on the destroy path
    let w = unsafe { &*h_kmd_process.cast::<WddmProcessWrapper>() };
    {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _ = ctx.wddm_state.destroy_process(w.handle);
    }
    // SAFETY: matching ExAllocatePool2 wrapper/context block, freed exactly once here
    unsafe { ExFreePoolWithTag(h_kmd_process, NVWIN_POOL_TAG) };
    NtStatus::SUCCESS.raw()
}

/// Private-data blob this driver attaches to dxgkrnl-created standard allocations (primary, shadow, staging,
/// GDI surface). Layout (little-endian u32): magic, standard type, width, height, format, pitch, source id, 0.
const STD_ALLOC_MAGIC: u32 = 0x4153_564e; // "NVSA"
const STD_ALLOC_PRIV_SIZE: u32 = 0x20;

fn std_alloc_bytes_per_pixel(format: u32) -> u32 {
    // D3DDDIFORMAT: 23 R5G6B5, 24 X1R5G5B5, 25 A1R5G5B5 (2 B); 113 A16B16G16R16F (8 B); 116 A32B32G32R32F (16 B).
    match format {
        23..=25 => 2,
        113 => 8,
        116 => 16,
        _ => 4,
    }
}

/// `DxgkDdiGetStandardAllocationDriverData` (`DXGKARG_GETSTANDARDALLOCATIONDRIVERDATA`: StandardAllocation +0x00,
/// create-data pointer +0x08, pAllocationPrivateDriverData +0x10, AllocationPrivateDriverDataSize +0x18,
/// pResourcePrivateDriverData +0x20, ResourcePrivateDriverDataSize +0x28 - pointer/size PAIRS; `[VM]` kd #140: the
/// inbox Basic Display driver wrote its 0x60 at +0x18 while our first guess wrote +0x10 and clobbered the pointer).
/// `[A]` kd (run #140):
/// `DXGDEVICE::CreateStandardAllocation` fails the CDD primary-surface creation when BOTH returned sizes are zero
/// (our old stub), so `DxgkDdiCreateAllocation` was never reached and CDD never presented.
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_get_standard_allocation_driver_data(
    miniport_device_context: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    let a = args.cast::<u8>();
    // SAFETY: args is the dxgkrnl-owned DXGKARG_GETSTANDARDALLOCATIONDRIVERDATA (null-checked at entry); the kind field is read unaligned at +0x00
    let kind = unsafe { a.cast::<u32>().read_unaligned() };
    // SAFETY: args fixed-layout create-data pointer field at +0x08 of the dxgkrnl-owned argument block (null-checked at entry)
    let data = unsafe { a.add(0x08).cast::<*mut u32>().read_unaligned() };
    // SAFETY: fixed-offset pointer field read unaligned from the dxgkrnl-owned argument block (null-checked at handler entry)
    let pdata = unsafe { a.add(0x10).cast::<*mut u32>().read_unaligned() };
    if !(1..=4).contains(&kind) || data.is_null() {
        klog::record(b"StdAlBad", u64::from(kind), data as u64, 0, 0);
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: data pointer was null-checked by the kind/data validation branch immediately above; create-data fields are read at fixed offsets
    let (width, height) = unsafe { (data.read_unaligned(), data.add(1).read_unaligned()) };
    // Format sits at +8 for shared primary / shadow / GDI surfaces; staging surfaces have none (4 B/px).
    let format = if kind == 3 {
        22
    } else {
        // SAFETY: data pointer was null-checked by the kind/data validation branch immediately above; create-data fields are read at fixed offsets
        unsafe { data.add(2).read_unaligned() }
    };
    let bpp = std_alloc_bytes_per_pixel(format);
    let pitch = (width.saturating_mul(bpp) + 0xff) & !0xff;
    // SAFETY: args is the dxgkrnl-owned argument block (null-checked at entry); the size fields at +0x18/+0x28 are the documented out-fields
    unsafe {
        a.add(0x18)
            .cast::<u32>()
            .write_unaligned(STD_ALLOC_PRIV_SIZE);
        a.add(0x28).cast::<u32>().write_unaligned(0);
    }
    if !pdata.is_null() {
        let src = if kind == 1 {
            // SAFETY: data pointer was null-checked by the kind/data validation branch immediately above; create-data fields are read at fixed offsets
            unsafe { data.add(5).read_unaligned() } // SHAREDPRIMARYSURFACE: VidPnSourceId after RefreshRate
        } else {
            0
        };
        // SAFETY: pdata is the caller-provided private-data buffer whose size this handler just wrote at +0x18; struct writes stay within STD_ALLOC_PRIV_SIZE
        unsafe {
            pdata.write_unaligned(STD_ALLOC_MAGIC);
            pdata.add(1).write_unaligned(kind);
            pdata.add(2).write_unaligned(width);
            pdata.add(3).write_unaligned(height);
            pdata.add(4).write_unaligned(format);
            pdata.add(5).write_unaligned(pitch);
            pdata.add(6).write_unaligned(src);
            pdata.add(7).write_unaligned(0);
            // Pitch is an output of the shadow (+0x0c), staging (+0x08) and GDI surface (+0x14) data.
            match kind {
                2 => data.add(3).write_unaligned(pitch),
                3 => data.add(2).write_unaligned(pitch),
                4 => data.add(5).write_unaligned(pitch),
                _ => {}
            }
        }
    }
    klog::record(
        b"StdAlloc",
        u64::from(kind),
        u64::from(width),
        u64::from(height),
        u64::from(format),
    );
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_create_context(
    h_device: Pvoid,
    args: *mut DxgkArgCreateContext,
) -> NtStatusRaw {
    ddi_count(3);
    klog::record(b"DdiCrCtx", 0, 0, 0, 0);
    if h_device.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: handle refers to a wrapper allocated by this driver at create time; validated at handler entry and freed exactly once on the destroy path
    let dev = unsafe { &*h_device.cast::<WddmDeviceWrapper>() };
    if dev.adapter.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: dev.adapter is the back-pointer stored in the device wrapper at creation time
    let ctx = unsafe { &mut *dev.adapter };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &mut *args };
    // UMD-private NVDU device envelope in context private data
    // (magic-gated; dormant for current NVDX blobs): fail closed
    // before any context state changes.
    if !arg.private_driver_data.is_null() {
        match umd_private::inspect_device_private(
            &ctx.submit_validator,
            arg.private_driver_data as usize,
            arg.private_driver_data_size,
        ) {
            umd_private::EnvelopeVerdict::Valid(ok) => {
                static UMDDEV_OK: AtomicU64 = AtomicU64::new(u64::MAX);
                let key = (ok.x as u64) | ((ok.kind) << 32);
                record_if_changed(&UMDDEV_OK, b"KdUmdDev", key, ok.kind, u64::from(ok.x), 0, 0);
            }
            umd_private::EnvelopeVerdict::Invalid(code) => {
                static UMDDEV_BAD: AtomicU64 = AtomicU64::new(u64::MAX);
                record_if_changed(&UMDDEV_BAD, b"KdUmdBad", code, 1, code, 0, 0);
                return NtStatus::INVALID_PARAMETER.raw();
            }
            umd_private::EnvelopeVerdict::NotEnvelope => {}
        }
    }
    {
        static CRCTXD_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        let node_valid =
            nv_win_core::gpu::submit_model::lookup_ampere_node(arg.node_ordinal as u16).is_some();
        let ctx_key = u64::from(arg.node_ordinal)
            | ((arg.engine_affinity as u64) << 16)
            | ((node_valid as u64) << 40);
        record_if_changed(
            &CRCTXD_LAST,
            b"KdCrCtxD",
            ctx_key,
            u64::from(arg.node_ordinal),
            u64::from(arg.engine_affinity),
            u64::from(node_valid),
            u64::from(arg.flags),
        );
    }
    let handle = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        match ctx
            .wddm_state
            .create_context(dev.handle, arg.node_ordinal, arg.engine_affinity)
        {
            Ok(h) => h,
            Err(nv_err) => return NtStatus::from_nv_status(nv_err).raw(),
        }
    };
    // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
    let raw = unsafe {
        ExAllocatePool2(
            POOL_FLAG_NON_PAGED,
            size_of::<WddmContextWrapper>(),
            NVWIN_POOL_TAG,
        )
    };
    if raw.is_null() {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _ = ctx.wddm_state.destroy_context(handle);
        return NtStatus::INSUFFICIENT_RESOURCES.raw();
    }
    let is_va = (arg.flags & 0x4) != 0;
    // SAFETY: raw is the non-null checked pool block immediately above; wrapper fields are initialized here before the handle is returned
    unsafe {
        let w = raw.cast::<WddmContextWrapper>();
        (*w).adapter = dev.adapter;
        (*w).handle = handle;
        (*w).node_ordinal = arg.node_ordinal;
        arg.h_context = raw;
        if !arg.private_driver_data.is_null() && arg.private_driver_data_size >= 0x0db4 {
            let pdata = core::slice::from_raw_parts_mut(
                arg.private_driver_data.cast::<u8>(),
                arg.private_driver_data_size as usize,
            );
            let magic = u32_at(pdata, 0).unwrap_or(0);
            let sub_magic = u32_at(pdata, 0x0c).unwrap_or(0);
            if magic == nv_win_abi::wddm::NVL_ESC_SIGNATURE && sub_magic == 0x4e56_4458 {
                pdata[0x0d70..0x0d74].copy_from_slice(&handle.to_le_bytes());
                pdata[0x0d74..0x0d78].copy_from_slice(&1u32.to_le_bytes());
                pdata[0x0d80..0x0d84].copy_from_slice(&1u32.to_le_bytes());
                pdata[0x0dac..0x0db0].copy_from_slice(&0x10000u32.to_le_bytes());
                pdata[0x0db0..0x0db4].copy_from_slice(&0x4000u32.to_le_bytes());
            }
        }
        // dxgkrnl's DXGCONTEXT::Initialize (non-hwsch path) calls VidMm to create the context's DMA buffer
        // resources and returns NO_MEMORY when it gets NULL (observed with kd: GdiContext|bit2 CDD context,
        // is_va-style zero sizes). Give every context the legacy values: DMA buffer in segment 2 (the
        // cache-coherent system aperture), allocation list, no patch list.
        let _ = is_va;
        arg.context_info = DxgkContextInfo {
            dma_buffer_size: 0x10000,
            dma_buffer_segment_set: 0x2,
            dma_buffer_private_data_size: 0x4000,
            allocation_list_size: 0x200,
            patch_location_list_size: 0,
            reserved: 0,
            caps: 1, // NoPatchingRequired
            paging_companion_node_id: 0,
        };
    }
    klog::record(
        b"CreateCtx",
        u64::from(handle),
        u64::from(arg.node_ordinal),
        u64::from(arg.flags),
        u64::from(arg.private_driver_data_size),
    );
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_destroy_context(
    h_context: Pvoid,
) -> NtStatusRaw {
    if h_context.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: handle refers to a wrapper allocated by this driver at create time; validated at handler entry and freed exactly once on the destroy path
    let w = unsafe { &*h_context.cast::<WddmContextWrapper>() };
    klog::record(
        b"DestrCtx",
        u64::from(w.handle),
        u64::from(w.node_ordinal),
        0,
        0,
    );
    if !w.adapter.is_null() {
        // SAFETY: wrapper back-pointer stored at creation time; points at this adapter's live context
        let ctx = unsafe { &mut *w.adapter };
        if !ctx.hw_exec.is_null() {
            let _gsp_guard = GspLockGuard::acquire(&ctx.gsp_lock);
            let gsp_opt = if ctx.gsp_session.is_null() {
                None
            } else {
                // SAFETY: gsp_session is the live pool session allocated at AddDevice and non-null on the paths reaching here
                Some(unsafe { &mut *ctx.gsp_session })
            };
            // SAFETY: ctx.hw_exec is this adapter's live pool manager, validated at handler entry
            unsafe { (*ctx.hw_exec).destroy_channel(gsp_opt, &mut ctx.bar0_map, w.handle) };
        }
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _ = ctx.wddm_state.destroy_context(w.handle);
    }
    // SAFETY: matching ExAllocatePool2 wrapper/context block, freed exactly once here
    unsafe { ExFreePoolWithTag(h_context, NVWIN_POOL_TAG) };
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiCloseAllocation`. IRQL: PASSIVE_LEVEL [D] (pageable).
/// Unbinds OpenAllocation's device-specific handles; ours are pure
/// functions of the allocation handle (no driver-side binding state
/// is created by `dxgk_ddi_open_allocation`), so there is nothing to
/// release — pool wrappers are freed at DestroyAllocation. The
/// pinned args are validated and logged change-only.
pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_close_allocation(
    _device: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: args non-null; DXGKARG_CLOSEALLOCATION is the pinned
    // 16-byte mirror; read_unaligned is alignment-safe.
    let parsed = unsafe {
        core::ptr::read_unaligned(args.cast::<nv_win_abi::wddm_args::DxgkArgCloseAllocation>())
    };
    static CLOSEAL_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    if parsed.num_allocations > 0 && parsed.open_handle_list == 0 {
        record_if_changed(
            &CLOSEAL_LAST,
            b"KdCloseAl",
            u64::from(parsed.num_allocations) | (1 << 40),
            u64::from(parsed.num_allocations),
            0,
            0,
            0,
        );
        return NtStatus::INVALID_PARAMETER.raw();
    }
    let first_nonzero = if parsed.num_allocations > 0 && parsed.open_handle_list != 0 {
        // SAFETY: count > 0 and list pointer non-null checked above;
        // list is a dxgkrnl-owned HANDLE array with that many entries.
        let first = unsafe { core::ptr::read_unaligned(parsed.open_handle_list as *const u64) };
        u64::from(first != 0)
    } else {
        0
    };
    let key = u64::from(parsed.num_allocations)
        | (first_nonzero << 32)
        | ((parsed.open_handle_list != 0) as u64) << 40;
    record_if_changed(
        &CLOSEAL_LAST,
        b"KdCloseAl",
        key,
        u64::from(parsed.num_allocations),
        first_nonzero,
        u64::from(parsed.open_handle_list != 0),
        0,
    );
    NtStatus::SUCCESS.raw()
}

/// WDDM 2.4+ `DXGKARG_CREATEHWCONTEXT` (`0x28` B) for Hardware-Accelerated GPU Scheduling (HAGS).
#[repr(C)]
struct DxgkArgCreateHwContext {
    pub h_hw_context: Pvoid,
    pub node_ordinal: u32,
    pub engine_affinity: u32,
    pub flags: u32,
    pub private_driver_data_size: u32,
    pub p_private_driver_data: Pvoid,
    pub context_info_flags: u32,
    pub _pad: u32,
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_create_hw_context(
    device: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if device.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: handle refers to a wrapper allocated by this driver at create time; validated at handler entry and freed exactly once on the destroy path
    let dev = unsafe { &*device.cast::<WddmDeviceWrapper>() };
    if dev.adapter.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: dev.adapter is the back-pointer stored in the device wrapper at creation time
    let ctx = unsafe { &mut *dev.adapter };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &mut *args.cast::<DxgkArgCreateHwContext>() };
    let handle = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        match ctx
            .wddm_state
            .create_context(dev.handle, arg.node_ordinal, arg.engine_affinity)
        {
            Ok(h) => h,
            Err(e) => return NtStatus::from_nv_status(e).raw(),
        }
    };
    // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
    let raw = unsafe {
        ExAllocatePool2(
            POOL_FLAG_NON_PAGED,
            size_of::<WddmContextWrapper>(),
            NVWIN_POOL_TAG,
        )
    };
    if raw.is_null() {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _ = ctx.wddm_state.destroy_context(handle);
        return NtStatus::INSUFFICIENT_RESOURCES.raw();
    }
    // SAFETY: raw is the fresh pool allocation null-checked immediately above; the three fields written are the wrapper's leading fields, initialized before publication in arg.h_hw_context
    unsafe {
        let cw = raw.cast::<WddmContextWrapper>();
        (*cw).adapter = dev.adapter;
        (*cw).handle = handle;
        (*cw).node_ordinal = arg.node_ordinal;
    }
    arg.h_hw_context = raw;
    klog::record(
        b"CrHwCtx",
        u64::from(handle),
        u64::from(arg.node_ordinal),
        u64::from(arg.flags),
        0,
    );
    NtStatus::SUCCESS.raw()
}

pub(in crate::dxgk) unsafe extern "system" fn dxgk_ddi_destroy_hw_context(
    h_hw_context: Pvoid,
) -> NtStatusRaw {
    if h_hw_context.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: handle refers to a wrapper allocated by this driver at create time; validated at handler entry and freed exactly once on the destroy path
    let cw = unsafe { &*h_hw_context.cast::<WddmContextWrapper>() };
    if !cw.adapter.is_null() {
        // SAFETY: wrapper back-pointer stored at creation time; points at this adapter's live context
        let ctx = unsafe { &mut *cw.adapter };
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _ = ctx.wddm_state.destroy_context(cw.handle);
    }
    // SAFETY: matching ExAllocatePool2 wrapper/context block, freed exactly once here
    unsafe { ExFreePoolWithTag(h_hw_context, NVWIN_POOL_TAG) };
    NtStatus::SUCCESS.raw()
}
