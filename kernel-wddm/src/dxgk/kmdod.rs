//! Display-only (`KMDDOD`) registration for the Ampere bring-up: Windows renders with its own software renderer and
//! hands the miniport a bitmap per frame (`DxgkDdiPresentDisplayOnly`) that is copied into the scanout surface.
//!
//! `[A]` Registration handshake from `displib.lib!DxgkInitializeDisplayOnlyDriver` (WDK 10.0.26100.0): identical to
//! `DxgkInitialize` except the internal IOCTL is `0x230043` (not `0x23003f`/`0x230047`) and the init table is the
//! `KMDDOD_INITIALIZATION_DATA` of `dispmprt.h` (`Version` + 41 DDI pointers). Struct layouts come from the WDK headers
//! (compiled with clang-cl on the debugger VM: `sizeof(DXGK_DRIVERCAPS)=592`, `WDDMVersion@336`,
//! `sizeof(DXGKARG_PRESENT_DISPLAYONLY)=64`, `pSource@16`, `sizeof(D3DKMDT_VIDPN_SOURCE_MODE)=48`,
//! `sizeof(D3DKMDT_VIDPN_TARGET_MODE)=80`, `sizeof(D3DKMDT_MONITOR_SOURCE_MODE)=96`, `sizeof(D3DKMDT_VIDEO_SIGNAL_INFO)=64`).

pub mod pacing;
pub mod present_gate;
pub(super) mod vidpn;
pub mod vsync;

use super::{
    dxgk_ddi_add_device, dxgk_ddi_dispatch_io_request, dxgk_ddi_dpc_routine, dxgk_ddi_escape,
    dxgk_ddi_interrupt_routine, dxgk_ddi_query_child_relations, dxgk_ddi_query_child_status,
    dxgk_ddi_query_device_descriptor, dxgk_ddi_remove_device, dxgk_ddi_reset_device,
    dxgk_ddi_set_power_state, dxgk_ddi_start_device, dxgk_ddi_stop_device, dxgk_ddi_unload,
    DxgkArgQueryAdapterInfo,
};
use crate::klog;
use crate::nt::{
    DriverObject, ExAllocatePool2, ExFreePoolWithTag, Pvoid, UnicodeString, NVWIN_POOL_TAG,
    POOL_FLAG_NON_PAGED,
};
use core::mem::size_of;
use nv_win_abi::NtStatus;

/// Internal IOCTL that returns `dxgkrnl!DxgkInitializeDisplayOnlyDriver` (`displib` `0x230043`).
pub const IOCTL_DXGK_INITIALIZE_DISPLAY_ONLY: u32 = 0x0023_0043;
/// `DXGKDDI_INTERFACE_VERSION_WDDM2_6` (accepted by displib's version list).
// kd (#53): dxgkrnl!DpiFdoStartAdapter stops the device with r14=0xC0000059 (REVISION_MISMATCH) - suspect interface
// version (WDDM2_6) vs DRIVERCAPS.WDDMVersion (v1). #54 registers with the Windows 8 interface version (0x300e).
const KMDDOD_VERSION: u32 = 0x300e;
const DDI_COUNT: usize = 41;

/// `KMDDOD_INITIALIZATION_DATA`: `Version`, then 41 pointer-sized DDI entries (unused ones stay null).
#[repr(C)]
pub struct KmdodInitializationData {
    pub version: u32,
    pub _pad: u32,
    pub ddi: [Pvoid; DDI_COUNT],
}

const _: () = assert!(size_of::<KmdodInitializationData>() == 8 + DDI_COUNT * 8);

/// Slot of each DDI in `KMDDOD_INITIALIZATION_DATA` (field order of `dispmprt.h`).
mod slot {
    pub const ADD_DEVICE: usize = 0;
    pub const START_DEVICE: usize = 1;
    pub const STOP_DEVICE: usize = 2;
    pub const REMOVE_DEVICE: usize = 3;
    pub const DISPATCH_IO_REQUEST: usize = 4;
    pub const INTERRUPT_ROUTINE: usize = 5;
    pub const DPC_ROUTINE: usize = 6;
    pub const QUERY_CHILD_RELATIONS: usize = 7;
    pub const QUERY_CHILD_STATUS: usize = 8;
    pub const QUERY_DEVICE_DESCRIPTOR: usize = 9;
    pub const SET_POWER_STATE: usize = 10;
    pub const NOTIFY_ACPI_EVENT: usize = 11;
    pub const RESET_DEVICE: usize = 12;
    pub const UNLOAD: usize = 13;
    pub const QUERY_INTERFACE: usize = 14;
    pub const CONTROL_ETW_LOGGING: usize = 15;
    pub const QUERY_ADAPTER_INFO: usize = 16;
    pub const SET_PALETTE: usize = 17;
    pub const SET_POINTER_POSITION: usize = 18;
    pub const SET_POINTER_SHAPE: usize = 19;
    pub const ESCAPE: usize = 20;
    pub const COLLECT_DBG_INFO: usize = 21;
    pub const IS_SUPPORTED_VIDPN: usize = 22;
    pub const RECOMMEND_FUNCTIONAL_VIDPN: usize = 23;
    pub const ENUM_VIDPN_COFUNC_MODALITY: usize = 24;
    pub const SET_VIDPN_SOURCE_VISIBILITY: usize = 25;
    pub const COMMIT_VIDPN: usize = 26;
    pub const UPDATE_ACTIVE_VIDPN_PRESENT_PATH: usize = 27;
    pub const RECOMMEND_MONITOR_MODES: usize = 28;
    pub const GET_SCAN_LINE: usize = 29;
    pub const QUERY_VIDPN_HW_CAPABILITY: usize = 30;
    pub const PRESENT_DISPLAY_ONLY: usize = 31;
    pub const STOP_DEVICE_AND_RELEASE_POST_DISPLAY_OWNERSHIP: usize = 32;
    pub const SYSTEM_DISPLAY_ENABLE: usize = 33;
    pub const SYSTEM_DISPLAY_WRITE: usize = 34;
    pub const GET_CHILD_CONTAINER_ID: usize = 35;
    pub const CONTROL_INTERRUPT: usize = 36;
    pub const SET_POWER_COMPONENT_FSTATE: usize = 37;
    pub const POWER_RUNTIME_CONTROL_REQUEST: usize = 38;
    pub const NOTIFY_SURPRISE_REMOVAL: usize = 39;
    pub const POWER_RUNTIME_SET_DEVICE_HANDLE: usize = 40;
}

/// Any DDI we do not implement yet: answers `STATUS_NOT_SUPPORTED` whatever its (<= 4 register) arguments are.
unsafe extern "system" fn ddi_not_supported(_a: Pvoid, _b: Pvoid, _c: Pvoid, _d: Pvoid) -> i32 {
    NtStatus::NOT_SUPPORTED.raw()
}

/// `DxgkDdiQueryAdapterInfo` for a display-only miniport: `DXGKQAITYPE_DRIVERCAPS` only (`WDDMVersion = v1`,
/// everything else zero, like the WDK `MSBDD` sample); other types are unsupported.
unsafe extern "system" fn kmdod_query_adapter_info(
    _ctx: Pvoid,
    query: *mut DxgkArgQueryAdapterInfo,
) -> i32 {
    if query.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: query is the dxgkrnl-owned DXGKARG_QUERYADAPTERINFO for this call, null-checked at handler entry
    let q = unsafe { &mut *query };
    klog::record(
        b"KdQai",
        u64::from(q.r#type),
        u64::from(q.output_data_size),
        0,
        0,
    );
    // SAFETY: called at StartDevice completion milestones; flushes the initialized klog ring to the dump file
    unsafe { klog::flush_to_file() };
    const DRIVERCAPS: u32 = 1;
    const CAPS_SIZE: usize = 592;
    const WDDM_VERSION_OFFSET: usize = 336;
    const DXGKDDI_WDDMV1: u32 = 0x1000;
    if q.r#type != DRIVERCAPS {
        // Experiment (#52): answer other types with zeroed output and SUCCESS instead of NOT_SUPPORTED.
        if !q.output_data.is_null() && q.output_data_size != 0 {
            // SAFETY: output_data non-null with nonzero size checked immediately above; the zero-fill length is exactly output_data_size
            unsafe {
                core::ptr::write_bytes(q.output_data.cast::<u8>(), 0, q.output_data_size as usize)
            };
        }
        return NtStatus::SUCCESS.raw();
    }
    if q.output_data.is_null() || (q.output_data_size as usize) < WDDM_VERSION_OFFSET + 4 {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    let n = (q.output_data_size as usize).min(CAPS_SIZE);
    // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
    let out = unsafe { core::slice::from_raw_parts_mut(q.output_data.cast::<u8>(), n) };
    out.fill(0);
    out[0..8].copy_from_slice(&u64::MAX.to_le_bytes()); // HighestAcceptableAddress
                                                        // Field offsets measured with clang-cl against the WDK headers (WDDM2_6): MaxAllocationListSlotId@8,
                                                        // MaxPointerWidth@0x18, MaxPointerHeight@0x1c, PointerCaps@0x20, GpuEngineTopology.NbAsymetricProcessingNodes@0x4c.
                                                        // Values follow the WDK MSBDD sample.
    out[0x08..0x0c].copy_from_slice(&16u32.to_le_bytes());
    out[0x18..0x1c].copy_from_slice(&64u32.to_le_bytes());
    out[0x1c..0x20].copy_from_slice(&64u32.to_le_bytes());
    out[0x20..0x24].copy_from_slice(&3u32.to_le_bytes()); // Monochrome | Color
    out[0x4c..0x50].copy_from_slice(&1u32.to_le_bytes());
    out[WDDM_VERSION_OFFSET..WDDM_VERSION_OFFSET + 4]
        .copy_from_slice(&DXGKDDI_WDDMV1.to_le_bytes());
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiSetPalette` / `DxgkDdiSetPointerPosition` (MSBDD-style no-ops). `[A]` kd (#55): `dxgkrnl!ADAPTER_DISPLAY::CreateDisplayCore`
/// treats a display-only driver whose internal table lacks SetPalette/SetPointerPosition/SetPointerShape
/// (adapter+0x228/0x230/0x238) as "no display core" and then rejects the VidPn DDIs with `STATUS_REVISION_MISMATCH`.
unsafe extern "system" fn kmdod_noop_success(_ctx: Pvoid, _args: Pvoid) -> i32 {
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiSetPointerShape`: hardware cursor not supported (software cursor), like MSBDD.
unsafe extern "system" fn kmdod_set_pointer_shape(_ctx: Pvoid, _args: Pvoid) -> i32 {
    NtStatus::NOT_SUPPORTED.raw()
}

/// `DxgkDdiControlInterrupt(hAdapter, InterruptType, EnableInterrupt)`: only `DXGK_INTERRUPT_DISPLAYONLY_VSYNC` is
/// served (software 60 Hz timer, see `vsync.rs`); everything else is accepted and ignored.
unsafe extern "system" fn kmdod_control_interrupt(ctx: Pvoid, kind: u32, enable: u8) -> i32 {
    klog::record(b"KdCtlInt", u64::from(kind), u64::from(enable), 0, 0);
    if kind == vsync::INTERRUPT_DISPLAYONLY_VSYNC && !ctx.is_null() {
        // SAFETY: per vsync::control's contract; ctx was null-checked immediately above and is this adapter's live context
        unsafe { vsync::control(ctx.cast(), enable != 0) };
    }
    NtStatus::SUCCESS.raw()
}

/// Builds the `KMDDOD_INITIALIZATION_DATA` table in place (zero stack footprint).
/// # Safety
/// dst must point to writable storage for one KmdodInitializationData (the caller's checked pool allocation); every slot is overwritten below.
unsafe fn init_table(dst: *mut KmdodInitializationData) {
    // SAFETY: pointer validated by the caller (non-null checked pool allocation); write_bytes zeroes exactly one struct, then every field is initialized below
    unsafe {
        core::ptr::write_bytes(dst, 0, 1);
        let t = &mut *dst;
        t.version = KMDDOD_VERSION;
        t.ddi[slot::ADD_DEVICE] = dxgk_ddi_add_device as usize as Pvoid;
        t.ddi[slot::START_DEVICE] = dxgk_ddi_start_device as usize as Pvoid;
        t.ddi[slot::STOP_DEVICE] = dxgk_ddi_stop_device as usize as Pvoid;
        t.ddi[slot::REMOVE_DEVICE] = dxgk_ddi_remove_device as usize as Pvoid;
        t.ddi[slot::DISPATCH_IO_REQUEST] = dxgk_ddi_dispatch_io_request as usize as Pvoid;
        t.ddi[slot::INTERRUPT_ROUTINE] = dxgk_ddi_interrupt_routine as usize as Pvoid;
        t.ddi[slot::DPC_ROUTINE] = dxgk_ddi_dpc_routine as usize as Pvoid;
        t.ddi[slot::QUERY_CHILD_RELATIONS] = dxgk_ddi_query_child_relations as usize as Pvoid;
        t.ddi[slot::QUERY_CHILD_STATUS] = dxgk_ddi_query_child_status as usize as Pvoid;
        t.ddi[slot::QUERY_DEVICE_DESCRIPTOR] = dxgk_ddi_query_device_descriptor as usize as Pvoid;
        t.ddi[slot::SET_POWER_STATE] = dxgk_ddi_set_power_state as usize as Pvoid;
        t.ddi[slot::RESET_DEVICE] = dxgk_ddi_reset_device as usize as Pvoid;
        t.ddi[slot::UNLOAD] = dxgk_ddi_unload as usize as Pvoid;
        t.ddi[slot::QUERY_ADAPTER_INFO] = kmdod_query_adapter_info as usize as Pvoid;
        t.ddi[slot::SET_PALETTE] = kmdod_noop_success as usize as Pvoid;
        t.ddi[slot::SET_POINTER_POSITION] = kmdod_noop_success as usize as Pvoid;
        t.ddi[slot::SET_POINTER_SHAPE] = kmdod_set_pointer_shape as usize as Pvoid;
        t.ddi[slot::ESCAPE] = dxgk_ddi_escape as usize as Pvoid;
        t.ddi[slot::IS_SUPPORTED_VIDPN] = vidpn::is_supported_vidpn as usize as Pvoid;
        t.ddi[slot::RECOMMEND_FUNCTIONAL_VIDPN] =
            vidpn::recommend_functional_vidpn as usize as Pvoid;
        t.ddi[slot::ENUM_VIDPN_COFUNC_MODALITY] =
            vidpn::enum_vidpn_cofunc_modality as usize as Pvoid;
        t.ddi[slot::SET_VIDPN_SOURCE_VISIBILITY] = vidpn::vidpn_accept as usize as Pvoid;
        t.ddi[slot::COMMIT_VIDPN] = vidpn::commit_vidpn as usize as Pvoid;
        t.ddi[slot::UPDATE_ACTIVE_VIDPN_PRESENT_PATH] = vidpn::vidpn_accept as usize as Pvoid;
        t.ddi[slot::RECOMMEND_MONITOR_MODES] = vidpn::recommend_monitor_modes as usize as Pvoid;
        t.ddi[slot::GET_SCAN_LINE] = ddi_not_supported as usize as Pvoid;
        t.ddi[slot::QUERY_VIDPN_HW_CAPABILITY] = ddi_not_supported as usize as Pvoid;
        t.ddi[slot::PRESENT_DISPLAY_ONLY] = vidpn::present_display_only as usize as Pvoid;
        t.ddi[slot::STOP_DEVICE_AND_RELEASE_POST_DISPLAY_OWNERSHIP] =
            ddi_not_supported as usize as Pvoid;
        t.ddi[slot::SYSTEM_DISPLAY_ENABLE] = ddi_not_supported as usize as Pvoid;
        t.ddi[slot::SYSTEM_DISPLAY_WRITE] = ddi_not_supported as usize as Pvoid;
        t.ddi[slot::CONTROL_INTERRUPT] = kmdod_control_interrupt as usize as Pvoid;
    }
}

/// `DriverEntry` path of a display-only miniport: allocate + fill the table, ask `\Device\DxgKrnl` for
/// `DxgkInitializeDisplayOnlyDriver` and call it.
/// # Safety
/// the OS loader passes valid DriverObject/registry pointers at DriverEntry.
pub unsafe fn initialize_display_only_driver(
    driver_object: *mut DriverObject,
    registry_path: *const UnicodeString,
) -> NtStatus {
    // SAFETY: called once at DriverEntry before any other klog use
    unsafe { klog::init() };
    // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
    let raw = unsafe {
        ExAllocatePool2(
            POOL_FLAG_NON_PAGED,
            size_of::<KmdodInitializationData>(),
            NVWIN_POOL_TAG,
        )
    };
    if raw.is_null() {
        return NtStatus::INSUFFICIENT_RESOURCES;
    }
    let table = raw.cast::<KmdodInitializationData>();
    // SAFETY: per init_table's # Safety contract; table is the non-null checked pool block immediately above
    unsafe { init_table(table) };
    klog::record(
        b"KdFn1",
        vidpn::commit_vidpn as usize as u64,
        ddi_not_supported as usize as u64,
        kmdod_control_interrupt as usize as u64,
        kmdod_query_adapter_info as usize as u64,
    );
    klog::record(
        b"KdFn2",
        dxgk_ddi_escape as usize as u64,
        dxgk_ddi_set_power_state as usize as u64,
        dxgk_ddi_unload as usize as u64,
        dxgk_ddi_query_child_status as usize as u64,
    );
    // SAFETY: per dxgk_initialize_raw's contract; loader arguments forwarded and raw is the checked pool block
    let status = unsafe {
        super::dxgk_initialize_raw(
            driver_object,
            registry_path,
            raw,
            IOCTL_DXGK_INITIALIZE_DISPLAY_ONLY,
        )
    };
    klog::record(
        b"KdInit",
        u64::from(KMDDOD_VERSION),
        u64::from(status.raw() as u32),
        0,
        0,
    );
    // SAFETY: raw is the matching ExAllocatePool2 block freed exactly once here
    unsafe { ExFreePoolWithTag(raw, NVWIN_POOL_TAG) };
    if status.is_success() {
        // SAFETY: driver_object is the loader DriverObject; called once after successful DxgkInitialize
        let hook_st = unsafe { super::hook_major_functions(driver_object) };
        klog::record(b"HookMJ", u64::from(hook_st.raw() as u32), 0, 0, 0);
    }
    status
}
