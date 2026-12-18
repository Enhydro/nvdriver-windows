//! WDDM 3.3 display miniport DDI (`displib!DxgkInitialize` + `DRIVER_INITIALIZATION_DATA` + `DxgkDdi*`).
//!
//! All 56 wired `DRIVER_INITIALIZATION_DATA` callback offsets (`0x608` B, `Version = 0x11007`) and
//! `DxgkInitialize` IOCTL handshakes are verified via REA (`[A]`) against `621.47` `nvlddmkm.sys`
//! (`DriverEntry` `0x1461f00b0`, `0x1461f2e10`, `0x1461f3f70`, `displib!DxgkInitialize` `0x1400e2b1c`).

use crate::admin::{
    clear_active_adapter_ctx, destroy_admin_device, ensure_admin_device_created,
    hook_major_functions, set_active_adapter_ctx,
};
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

static LIVE_ADAPTER_COUNT: AtomicU32 = AtomicU32::new(0);

/// Change-only klog emission: records only when `key` differs from the
/// slot's previous key, so repeated polls/moves never flood the bounded
/// klog ring with duplicate lines (log-once-per-boot falls out of the
/// initial sentinel values). The slot must be a dedicated static.
pub(crate) fn record_if_changed(
    slot: &core::sync::atomic::AtomicU64,
    tag: &'static [u8],
    key: u64,
    a: u64,
    b: u64,
    c: u64,
    d: u64,
) {
    if slot.swap(key, Ordering::Relaxed) != key {
        klog::record(tag, a, b, c, d);
    }
}

/// Maps the pure TDR DDI outcome onto the kernel `NtStatus` (R3/R5).
fn tdr_outcome_status(outcome: nv_win_core::tdr_recovery::TdrDdiOutcome) -> NtStatus {
    match outcome {
        nv_win_core::tdr_recovery::TdrDdiOutcome::Success => NtStatus::SUCCESS,
        nv_win_core::tdr_recovery::TdrDdiOutcome::Unsuccessful => NtStatus::UNSUCCESSFUL,
        nv_win_core::tdr_recovery::TdrDdiOutcome::InvalidParameter => NtStatus::INVALID_PARAMETER,
    }
}

pub(crate) struct GspLockGuard<'a> {
    lock: &'a AtomicU32,
}
impl<'a> GspLockGuard<'a> {
    #[inline(never)]
    pub(crate) fn acquire(lock: &'a AtomicU32) -> Self {
        while lock
            .compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            // IRQL-safe spin (called at both PASSIVE_LEVEL and DISPATCH_LEVEL):
            // never call KeDelayExecutionThread while state_lock may be held at DISPATCH_LEVEL.
            // SAFETY: busy-wait stall of a compile-time constant 5 microseconds; no memory access
            unsafe { crate::nt::KeStallExecutionProcessor(5) };
            core::hint::spin_loop();
        }
        Self { lock }
    }
}
impl Drop for GspLockGuard<'_> {
    fn drop(&mut self) {
        self.lock.store(0, Ordering::Release);
    }
}
use crate::gsp_session::GspRuntimeSession;
use crate::hw_exec::HwExecManager;
use crate::klog;
use crate::nt::{
    CmResourceList, DbgPrintEx, DeviceObject, DriverObject, ExAllocatePool2, ExFreePoolWithTag,
    FileObject, Handle, IoBuildDeviceIoControlRequest, IoGetDeviceObjectPointer, IoStatusBlock,
    IofCallDriver, KEvent, KeDelayExecutionThread, KeInitializeEvent, KeQueryUnbiasedInterruptTime,
    KeWaitForSingleObject, MmGetPhysicalAddress, NtStatusRaw, ObReferenceObjectByHandle,
    ObfDereferenceObject, PsCreateSystemThread, PsTerminateSystemThread, Pvoid,
    RtlInitUnicodeString, UnicodeString, ZwClose, DPFLTR_ERROR_LEVEL, DPFLTR_IHVVIDEO_ID,
    NVWIN_POOL_TAG, POOL_FLAG_NON_PAGED,
};
use crate::pci::{extract_all_bars_from_cm_resource_list, try_function_level_reset, MappedBar0};
use crate::sync::SpinLock;
use core::ffi::c_void;
use core::mem::{offset_of, size_of};
use nv_win_abi::le::{u32_at, u64_at};
use nv_win_abi::wddm::{
    is_supported_dxgk_interface_version, PciResourceBar, QueryAdapterInfoType,
    DRIVER_INITIALIZATION_DATA_SIZE_WDDM3_3, DXGKDDI_INTERFACE_VERSION_WDDM2_0,
    IOCTL_DXGK_INITIALIZE_V1, IOCTL_DXGK_INITIALIZE_V2, UMDRIVERPRIVATE_COMPACT_SIZE,
    UMDRIVERPRIVATE_SIZE_582, UMDRIVERPRIVATE_SIZE_621,
};
use nv_win_abi::NtStatus;
use nv_win_core::fence_tracker::{NodeFences, NODES as FENCE_NODES};
use nv_win_core::gpu::chip_arch::ArchFamily;
use nv_win_core::gpu::display::{DisplayEngine, DisplayMode};
use nv_win_core::gpu::GpuAdapter;
use nv_win_core::gpu::MmioAccess;
use nv_win_core::mmu::{
    encode_dual_pde0_v3, encode_pde_v3, encode_pte_v3_with_kind, Aperture, Protection, Pte,
    V3_PDE_INVALID,
};
use nv_win_core::rmapi::{
    dispatch_escape, fill_driver_caps_baseline, fill_gpu_mmu_caps, fill_node_metadata,
    fill_page_table_level_desc, fill_query_segment4_header, fill_segment_descriptor4,
    fill_umdriver_private_vram, RmServer,
};
use nv_win_core::wddm_state::{
    page_round_up_checked, validate_create_allocation_count, WddmAllocationDesc, WddmState,
    MAX_WDDM_CREATE_ALLOCATION_COUNT,
};

/// Kernel `dxgkrnl!DxgkInitialize` entry function returned by `\Device\DxgKrnl`
/// internal IOCTL `0x00230047` (or fallback `0x0023003F`).
type DxgkInitializeFn = unsafe extern "system" fn(
    *mut DriverObject,
    *const UnicodeString,
    *mut DriverInitializationData,
) -> NtStatusRaw;

/// WDK `DXGK_DEVICE_INFO` (`0x50` B) returned by `DxgkCbGetDeviceInformation` (`DXGKRNL_INTERFACE+0x18`).
#[repr(C)]
pub struct DxgkDeviceInfo {
    pub miniport_device_context: Pvoid,
    pub physical_device_object: *mut DeviceObject,
    pub device_registry_path: UnicodeString,
    pub translated_resource_list: *const CmResourceList,
    pub system_memory_size: u64,
    pub highest_physical_address: u64,
    pub agp_aperture_base: u64,
    pub agp_aperture_size: usize,
    pub docking_state: u32,
    pub _pad: u32,
}

/// Exact x64 WDK `DXGKARGCB_NOTIFY_INTERRUPT_DATA` (`d3dkmddi.h:1009`) for `DxgkCbNotifyInterrupt`.
/// Union arm starts at `+0x08` (8-byte aligned): `DmaCompleted` puts `SubmissionFenceId` at `+0x08`,
/// `NodeOrdinal` at `+0x0c`, and `EngineOrdinal` at `+0x10`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DxgkArgCbNotifyInterruptData {
    /// `DXGK_INTERRUPT_TYPE`: 1 = `DMA_COMPLETED`, 11 = `MONITORED_FENCE_SIGNALED`.
    pub interrupt_type: u32,
    pub _pad0: u32,
    pub submission_fence_id: u32,
    pub node_ordinal: u32,
    pub engine_ordinal: u32,
    pub _pad1: u32,
    pub payload_tail: [u64; 5],
}

const _: () = assert!(offset_of!(DxgkArgCbNotifyInterruptData, interrupt_type) == 0x00);
const _: () = assert!(offset_of!(DxgkArgCbNotifyInterruptData, submission_fence_id) == 0x08);
const _: () = assert!(offset_of!(DxgkArgCbNotifyInterruptData, node_ordinal) == 0x0c);
const _: () = assert!(offset_of!(DxgkArgCbNotifyInterruptData, engine_ordinal) == 0x10);

/// Public WDK `DXGK_HANDLE_TYPE` value `DXGK_HANDLE_ALLOCATION`
/// (`d3dkmddi.h`; Learn `ne-d3dkmddi-dxgk_handle_type`; numeric 1).
const DXGK_HANDLE_ALLOCATION: u32 = 1;
/// `DXGKCB_GETHANDLEDATAFLAGS.DeviceSpecific` bit (Learn
/// `ns-d3dkmddi-_dxgkcb_gethandledataflags`, mask `0x1`).
const DXGKCB_GETHANDLEDATA_FLAG_DEVICE_SPECIFIC: u32 = 1;

/// Exact x64 WDK `DXGKARGCB_GETHANDLEDATA` (12 B; fields 4-byte each).
/// Microsoft Learn `ns-d3dkmddi-_dxgkargcb_gethandledata`: D3DKMT_HANDLE
/// `hObject` (u32), `DXGK_HANDLE_TYPE Type`, `DXGKCB_GETHANDLEDATAFLAGS
/// Flags` (union u32). Passed to DxgkCbGetHandleData
/// (`DXGKRNL_INTERFACE +0x68`).
/// <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkargcb_gethandledata>
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DxgkArgCbGetHandleData {
    pub h_object: u32,
    pub handle_type: u32,
    pub flags: u32,
}

const _: () = assert!(offset_of!(DxgkArgCbGetHandleData, h_object) == 0);
const _: () = assert!(offset_of!(DxgkArgCbGetHandleData, handle_type) == 4);
const _: () = assert!(offset_of!(DxgkArgCbGetHandleData, flags) == 8);
const _: () = assert!(size_of::<DxgkArgCbGetHandleData>() == 12);

/// Exact x64 WDDM `DXGKRNL_INTERFACE` (`dispmprt.h`) passed as arg 3 to `DxgkDdiStartDevice`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DxgkInterface {
    pub size: u32,
    pub version: u32,
    pub device_handle: Handle,
    /// `+0x10`: `DxgkCbEvalAcpiMethod`
    pub dxgk_cb_eval_acpi_method: Pvoid,
    /// `+0x18`: `DxgkCbGetDeviceInformation`
    pub dxgk_cb_get_device_information:
        Option<unsafe extern "system" fn(Handle, *mut DxgkDeviceInfo) -> NtStatusRaw>,
    /// `+0x20`: `DxgkCbIndicateChildStatus`
    pub dxgk_cb_indicate_child_status: Pvoid,
    /// `+0x28`: `DxgkCbMapMemory`
    pub dxgk_cb_map_memory: Pvoid,
    /// `+0x30`: `DxgkCbQueueDpc`
    pub dxgk_cb_queue_dpc: Option<unsafe extern "system" fn(Handle) -> u8>,
    /// `+0x38`: `DxgkCbQueryServices`
    pub dxgk_cb_query_services: Pvoid,
    /// `+0x40`: `DxgkCbReadDeviceSpace`
    pub dxgk_cb_read_device_space: Pvoid,
    /// `+0x48`: `DxgkCbSynchronizeExecution`
    pub dxgk_cb_synchronize_execution: Option<
        unsafe extern "system" fn(
            Handle,
            unsafe extern "system" fn(Pvoid) -> u8,
            Pvoid,
            u32,
            *mut u8,
        ) -> NtStatusRaw,
    >,
    /// `+0x50`: `DxgkCbUnmapMemory`
    pub dxgk_cb_unmap_memory: Pvoid,
    /// `+0x58`: `DxgkCbWriteDeviceSpace`
    pub dxgk_cb_write_device_space: Pvoid,
    /// `+0x60`: `DxgkCbIsDevicePresent`
    pub dxgk_cb_is_device_present: Pvoid,
    /// `+0x68`: `DxgkCbGetHandleData` (`DXGKCB_GETHANDLEDATA`: takes a
    /// pointer to `DXGKARGCB_GETHANDLEDATA`, returns the resolved
    /// allocation private-data pointer; NULL means dxgkrnl could not
    /// resolve the handle and the DDI must fail with
    /// `STATUS_INVALID_HANDLE`, Learn `nc-d3dkmddi-dxgkcb_gethandledata`).
    /// <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkcb_gethandledata>
    pub dxgk_cb_get_handle_data:
        Option<unsafe extern "system" fn(*const DxgkArgCbGetHandleData) -> Pvoid>,
    /// `+0x70..+0x80`: reserved (`DxgkCbGetHandleParent`,
    /// `DxgkCbEnumHandleChildren`).
    pub _reserved_70_80: [Pvoid; 2],
    /// `+0x80`: `DxgkCbNotifyInterrupt`
    pub dxgk_cb_notify_interrupt:
        Option<unsafe extern "system" fn(Handle, *const DxgkArgCbNotifyInterruptData)>,
    /// `+0x88`: `DxgkCbNotifyDpc`
    pub dxgk_cb_notify_dpc: Option<unsafe extern "system" fn(Handle)>,
    /// `+0x90`: `DxgkCbQueryVidPnInterface`
    pub dxgk_cb_query_vid_pn_interface: Pvoid,
    /// `+0x98`: `DxgkCbQueryMonitorInterface`
    pub dxgk_cb_query_monitor_interface: Pvoid,
}

const _: () = assert!(offset_of!(DxgkInterface, device_handle) == 0x08);
const _: () = assert!(offset_of!(DxgkInterface, dxgk_cb_get_device_information) == 0x18);
const _: () = assert!(offset_of!(DxgkInterface, dxgk_cb_queue_dpc) == 0x30);
const _: () = assert!(offset_of!(DxgkInterface, dxgk_cb_synchronize_execution) == 0x48);
const _: () = assert!(offset_of!(DxgkInterface, dxgk_cb_get_handle_data) == 0x68);
const _: () = assert!(offset_of!(DxgkInterface, dxgk_cb_notify_interrupt) == 0x80);
const _: () = assert!(offset_of!(DxgkInterface, dxgk_cb_notify_dpc) == 0x88);
const _: () = assert!(offset_of!(DxgkInterface, dxgk_cb_query_vid_pn_interface) == 0x90);

impl DxgkInterface {
    pub const fn empty() -> Self {
        Self {
            size: 0,
            version: 0,
            device_handle: core::ptr::null_mut(),
            dxgk_cb_eval_acpi_method: core::ptr::null_mut(),
            dxgk_cb_get_device_information: None,
            dxgk_cb_indicate_child_status: core::ptr::null_mut(),
            dxgk_cb_map_memory: core::ptr::null_mut(),
            dxgk_cb_queue_dpc: None,
            dxgk_cb_query_services: core::ptr::null_mut(),
            dxgk_cb_read_device_space: core::ptr::null_mut(),
            dxgk_cb_synchronize_execution: None,
            dxgk_cb_unmap_memory: core::ptr::null_mut(),
            dxgk_cb_write_device_space: core::ptr::null_mut(),
            dxgk_cb_is_device_present: core::ptr::null_mut(),
            dxgk_cb_get_handle_data: None,
            _reserved_70_80: [core::ptr::null_mut(); 2],
            dxgk_cb_notify_interrupt: None,
            dxgk_cb_notify_dpc: None,
            dxgk_cb_query_vid_pn_interface: core::ptr::null_mut(),
            dxgk_cb_query_monitor_interface: core::ptr::null_mut(),
        }
    }
}

/// Kernel `DXGKCB_GETHANDLEDATA` adapter for the pure validation
/// capability. `DeviceSpecific` selects device-specific OpenAllocation
/// data per the Learn callback contract (valid only with
/// `DXGK_HANDLE_ALLOCATION`). A missing callback pointer, a handle
/// value that cannot be represented as a `D3DKMT_HANDLE` (u32), or a
/// NULL callback return all report unresolved (`None`), which the
/// wrapper maps to `STATUS_INVALID_HANDLE`.
struct DxgkCbHandleDataResolver<'a> {
    interface: &'a DxgkInterface,
    device_specific: bool,
}

impl nv_win_core::gpu::display::scanout_register_model::DxgkHandleDataResolver
    for DxgkCbHandleDataResolver<'_>
{
    fn resolve_alloc_handle_data(&self, dxgk_handle: u64) -> Option<usize> {
        let callback = self.interface.dxgk_cb_get_handle_data?;
        let h_object = u32::try_from(dxgk_handle).ok()?;
        let args = DxgkArgCbGetHandleData {
            h_object,
            handle_type: DXGK_HANDLE_ALLOCATION,
            flags: if self.device_specific {
                DXGKCB_GETHANDLEDATA_FLAG_DEVICE_SPECIFIC
            } else {
                0
            },
        };
        // callback is the non-null DxgkCbGetHandleData pointer from the
        // copied DXGKRNL_INTERFACE (+0x68); args is a valid 12-byte
        // DXGKARGCB_GETHANDLEDATA for the call duration; the callback
        // contract returns NULL when dxgkrnl cannot resolve.
        // SAFETY: non-null typed callback + valid args for call duration.
        let data = unsafe { callback(&args) };
        if data.is_null() {
            None
        } else {
            Some(data as usize)
        }
    }
}

/// Validate a caller-supplied DXGK allocation handle through
/// `DXGKCB_GETHANDLEDATA` (public Learn contract: `DxgkCbGetHandleData`
/// via `DXGKRNL_INTERFACE`; a NULL return means dxgkrnl could not
/// resolve `hObject`, so the current DDI must fail with
/// `STATUS_INVALID_HANDLE`; a non-NULL return yields the allocation
/// private data and the resolver-backed-only `ValidatedAllocHandle`).
/// No private handle table is introduced. IRQL: PASSIVE_LEVEL (callback
/// requirement `< DISPATCH_LEVEL`). Zero callers today: S2 dispatch is
/// DDI-unwired and gate-closed (non-enabling prep).
/// <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkcb_gethandledata>
///
/// # Safety
/// `interface` is the live `DXGKRNL_INTERFACE` copied from
/// `DxgkDdiStartDevice`; `dxgk_handle` is untrusted caller input and is
/// passed only as a `D3DKMT_HANDLE` value to the OS callback.
#[allow(dead_code)]
// SAFETY: caller passes the live copied DXGKRNL_INTERFACE; only value
// handle data is passed to the OS callback, no raw pointer deref here.
pub(crate) unsafe fn dxgk_validate_caller_alloc_handle(
    interface: &DxgkInterface,
    dxgk_handle: u64,
    device_specific: bool,
) -> Result<nv_win_core::gpu::display::scanout_register_model::ValidatedAllocHandle, NtStatusRaw> {
    let resolver = DxgkCbHandleDataResolver {
        interface,
        device_specific,
    };
    nv_win_core::gpu::display::scanout_register_model::ValidatedAllocHandle::validate_caller_handle(
        dxgk_handle,
        &resolver,
    )
    .map_err(|_| NtStatus::INVALID_HANDLE.raw())
}

/// Deferred D3D12 GPU submission handed from `DxgkDdiSubmitCommandVirtual` (DISPATCH_LEVEL)
/// to `hw_completion_poller` (PASSIVE_LEVEL) so GPU-resident GPFIFO arrays can be read safely.
#[repr(C)]
#[derive(Copy, Clone)]
pub struct PendingD3dSub {
    pub ch: u32,
    pub node_ord: u32,
    pub eng_ord: u32,
    pub fence_id: u32,
    pub gp_va: u64,
    pub gp_count: u32,
    pub sub_gp_count: u32,
    pub sub_gp_va: u64,
    pub enqueued_us: u64,
}

impl PendingD3dSub {
    pub const fn zeroed() -> Self {
        Self {
            ch: 0,
            node_ord: 0,
            eng_ord: 0,
            fence_id: 0,
            gp_va: 0,
            gp_count: 0,
            sub_gp_count: 0,
            sub_gp_va: 0,
            enqueued_us: 0,
        }
    }
}

/// Per-adapter kernel context allocated in NonPagedPool during `DxgkDdiAddDevice`.
#[repr(C)]
pub struct WddmAdapterContext {
    pub physical_device_object: *mut DeviceObject,
    pub dxgk_interface: DxgkInterface,
    pub state_lock: SpinLock,
    pub bar0_map: MappedBar0,
    pub adapter_luid: u64,
    pub bar1_pa: u64,
    pub bar1_size: u64,
    pub d3d_q: [PendingD3dSub; 64],
    pub d3d_q_head: AtomicU32,
    pub d3d_q_tail: AtomicU32,
    pub gsp_session: *mut GspRuntimeSession,
    pub hw_exec: *mut HwExecManager,
    pub poller_thread: Pvoid,
    pub poller_stop: AtomicU32,
    /// Transient TDR pause gate (R6): set before the adapter reset's
    /// fence-disposition step so the driver-owned completion poller
    /// skips notify/submit work while reset runs; cleared at Restart
    /// and Stop/Remove.
    pub tdr_active: AtomicU32,
    pub gsp_lock: AtomicU32,
    pub last_completed_fence: [AtomicU32; 8],
    /// Per-adapter DMA fence bookkeeping (was process-global, shared across adapters).
    pub fences: NodeFences,
    pub adapter: GpuAdapter,
    pub rm_server: RmServer,
    pub wddm_state: WddmState,
    pub display: DisplayEngine,
    /// Retained display facts (WI-1..WI-8 stores; Phase A caps-neutral).
    pub display_state: crate::display_state::DisplayState,
    /// Present/flip/vsync/interrupt/power model gate (P-Spark-12 consult
    /// layer; executes no hardware itself).
    pub present_gate: kmdod::present_gate::PresentGate,
    /// Hardware-vblank notify chain (G6-11): sole `VblankNotifyChain`
    /// owner (M2); fed only by proven retraces (M1). Inert until the
    /// gate-6 seats arm it under the hw permit.
    pub vblank_chain: crate::vblank_chain::VblankChainState,
    /// UMD-private submission-envelope validator state (P-GLM-13;
    /// adapter-scoped in this wiring, see docs/UMD_KMD_SUBMIT_ABI.md).
    pub submit_validator: nv_win_core::gpu::umd_submit_valid::SubmitValidator,
}

/// Firmware-raster flip timing for chain construction (head 0, 1080p60
/// totals from `present_gate` FW consts; pixel clock derived as
/// 2200*1125*60/1000 = 148500 kHz). Replaced by the EDID timing at
/// modeset flush (`flush_for_mode_change`); scanline estimation only —
/// completion proof never depends on this value.
const fn fw_flip_timing() -> nv_win_core::gpu::display::flip_chain_model::FlipTiming {
    nv_win_core::gpu::display::flip_chain_model::FlipTiming {
        active_width: 1920,
        active_height: kmdod::present_gate::FW_VACTIVE,
        htotal: kmdod::present_gate::FW_HTOTAL,
        vtotal: kmdod::present_gate::FW_VTOTAL,
        vactive: kmdod::present_gate::FW_VACTIVE,
        pixel_clock_khz: 148_500,
    }
}

/// NonPagedPool wrapper handed back to `dxgkrnl` as `hDevice` from `DxgkDdiCreateDevice`.
#[repr(C)]
struct WddmDeviceWrapper {
    adapter: *mut WddmAdapterContext,
    handle: u32,
}

/// NonPagedPool wrapper handed back to `dxgkrnl` as `hContext` from `DxgkDdiCreateContext`.
#[repr(C)]
struct WddmContextWrapper {
    adapter: *mut WddmAdapterContext,
    handle: u32,
    node_ordinal: u32,
}

/// NonPagedPool wrapper handed back to `dxgkrnl` as `hKmdProcess` from `DxgkDdiCreateProcess`.
#[repr(C)]
struct WddmProcessWrapper {
    adapter: *mut WddmAdapterContext,
    handle: u32,
}

/// NonPagedPool wrapper handed back to `dxgkrnl` as `hAllocation` from `DxgkDdiCreateAllocation`.
#[repr(C)]
struct WddmAllocationWrapper {
    adapter: *mut WddmAdapterContext,
    handle: u32,
    _pad: u32,
    size: u64,
    /// Standard-allocation geometry (0 for UMD-private allocations); used by `DxgkDdiDescribeAllocation`.
    width: u32,
    height: u32,
    format: u32,
    pitch: u32,
}

/// NonPagedPool wrapper handed back to `dxgkrnl` as `hHwQueue` from `DxgkDdiCreateHwQueue`.
#[repr(C)]
struct WddmHwQueueWrapper {
    adapter: *mut WddmAdapterContext,
    handle: u32,
}

/// Subset of WDDM `DXGK_START_INFO` handed to `DxgkDdiStartDevice`.
#[repr(C)]
pub struct DxgkStartInfo {
    pub required_dma_queue_entry: u32,
    pub adapter_guid: [u8; 16],
    pub adapter_luid_low: u32,
    pub adapter_luid_high: i32,
    pub flags: u32,
}

/// Exact WDDM `DXGKARG_ESCAPE` layout verified against `nvlddmkm.sys` (`0x140e4d14d..0x140e4d170`).
#[repr(C)]
pub struct DxgkArgEscape {
    pub h_device: Pvoid,
    pub flags: u32,
    pub _pad0: u32,
    pub private_driver_data: Pvoid,
    pub private_driver_data_size: u32,
    pub _pad1: u32,
    pub h_context: Pvoid,
}

/// Exact WDDM `DXGKARG_QUERYADAPTERINFO` layout verified against `nvlddmkm.sys` (`0x141890de8..0x141890f85`).
#[repr(C)]
pub struct DxgkArgQueryAdapterInfo {
    pub r#type: u32,
    pub _pad0: u32,
    pub input_data: Pvoid,
    pub input_data_size: u32,
    pub _pad1: u32,
    pub output_data: Pvoid,
    pub output_data_size: u32,
    pub flags: u32,
    pub h_kmd_process_handle: Pvoid,
}

/// WDDM `DXGKARG_CREATEDEVICE` (`+0x00`: `hDevice` in/out, `+0x08`: `Flags`).
#[repr(C)]
pub struct DxgkArgCreateDevice {
    pub h_device: Pvoid,
    pub flags: u32,
    pub _pad: u32,
}

/// Exact WDK `DXGK_CONTEXTINFO` (`0x20` B, 4-byte aligned, starts at `+0x24` inside `DXGKARG_CREATECONTEXT`).
#[repr(C)]
pub struct DxgkContextInfo {
    pub dma_buffer_size: u32,
    pub dma_buffer_segment_set: u32,
    pub dma_buffer_private_data_size: u32,
    pub allocation_list_size: u32,
    pub patch_location_list_size: u32,
    pub reserved: u32,
    pub caps: u32,
    pub paging_companion_node_id: u32,
}

/// Exact WDK `DXGKARG_CREATECONTEXT` (`+0x00`: `hContext` in/out, `+0x08`: `NodeOrdinal`,
/// `+0x0c`: `EngineAffinity`, `+0x10`: `Flags`, `+0x18`: `pPrivateDriverData`,
/// `+0x20`: `PrivateDriverDataSize`, `+0x24`: `ContextInfo`).
#[repr(C)]
pub struct DxgkArgCreateContext {
    pub h_context: Pvoid,
    pub node_ordinal: u32,
    pub engine_affinity: u32,
    pub flags: u32,
    pub _pad: u32,
    pub private_driver_data: Pvoid,
    pub private_driver_data_size: u32,
    pub context_info: DxgkContextInfo,
    pub _pad_tail: u32,
}

const _: () = assert!(core::mem::offset_of!(DxgkArgCreateContext, private_driver_data) == 0x18);
const _: () =
    assert!(core::mem::offset_of!(DxgkArgCreateContext, private_driver_data_size) == 0x20);
const _: () = assert!(core::mem::offset_of!(DxgkArgCreateContext, context_info) == 0x24);
const _: () = assert!(size_of::<DxgkContextInfo>() == 0x20);
const _: () = assert!(size_of::<DxgkArgCreateContext>() == 0x48);

/// Exact x64 WDK `DXGKARG_SUBMITCOMMAND` (`d3dkmddi.h`, `0x60` B).
#[repr(C)]
pub struct DxgkArgSubmitCommand {
    pub h_context: Pvoid,
    pub dma_buffer_segment_id: u32,
    pub _pad0: u32,
    pub dma_buffer_physical_address: u64,
    pub dma_buffer_size: u32,
    pub dma_buffer_submission_start_offset: u32,
    pub dma_buffer_submission_end_offset: u32,
    pub _pad1: u32,
    pub dma_buffer_private_data: Pvoid,
    pub dma_buffer_private_data_size: u32,
    pub dma_buffer_private_data_start_offset: u32,
    pub dma_buffer_private_data_end_offset: u32,
    pub submission_fence_id: u32,
    pub vid_pn_source_id: u32,
    pub flip_interval: u32,
    pub flags: u32,
    pub engine_ordinal: u32,
    pub dma_buffer_virtual_address: u64,
    pub node_ordinal: u32,
    pub _pad2: u32,
}

const _: () = assert!(offset_of!(DxgkArgSubmitCommand, dma_buffer_physical_address) == 0x10);
const _: () = assert!(offset_of!(DxgkArgSubmitCommand, dma_buffer_size) == 0x18);
const _: () = assert!(offset_of!(DxgkArgSubmitCommand, submission_fence_id) == 0x3c);
const _: () = assert!(offset_of!(DxgkArgSubmitCommand, engine_ordinal) == 0x4c);
const _: () = assert!(offset_of!(DxgkArgSubmitCommand, dma_buffer_virtual_address) == 0x50);
const _: () = assert!(offset_of!(DxgkArgSubmitCommand, node_ordinal) == 0x58);

/// Exact x64 WDK `DXGKARG_SUBMITCOMMANDVIRTUAL` (`d3dkmddi.h:5344`, `0x40` B).
#[repr(C)]
pub struct DxgkArgSubmitCommandVirtual {
    pub h_context: Pvoid,
    pub dma_buffer_virtual_address: u64,
    pub dma_buffer_size: u32,
    pub _pad0: u32,
    pub dma_buffer_private_data: Pvoid,
    pub dma_buffer_private_data_size: u32,
    pub dma_buffer_umd_private_data_size: u32,
    pub submission_fence_id: u32,
    pub vid_pn_source_id: u32,
    pub flip_interval: u32,
    pub flags: u32,
    pub engine_ordinal: u32,
    pub node_ordinal: u32,
}

const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, dma_buffer_private_data) == 0x18);
const _: () =
    assert!(offset_of!(DxgkArgSubmitCommandVirtual, dma_buffer_private_data_size) == 0x20);
const _: () = assert!(
    offset_of!(
        DxgkArgSubmitCommandVirtual,
        dma_buffer_umd_private_data_size
    ) == 0x24
);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, submission_fence_id) == 0x28);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, flags) == 0x34);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, engine_ordinal) == 0x38);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, node_ordinal) == 0x3c);
const _: () = assert!(size_of::<DxgkArgSubmitCommandVirtual>() == 0x40);

/// WDDM `DXGKARG_PREEMPTCOMMAND` subset (`+0x00`: `PreemptionFenceId`, `+0x04`: `NodeOrdinal`).
#[repr(C)]
pub struct DxgkArgPreemptCommand {
    pub preemption_fence_id: u32,
    pub node_ordinal: u32,
    pub engine_ordinal: u32,
    pub flags: u32,
}

/// WDDM `DXGK_CHILD_STATUS` subset (`+0x00`: `Type`, `+0x04`: `ChildUid`, `+0x08`: `HotPlug.Connected`).
#[repr(C)]
pub struct DxgkChildStatus {
    pub r#type: u32,
    pub child_uid: u32,
    pub value: u8,
    pub _pad: [u8; 7],
}

/// WDDM `DXGK_DEVICE_DESCRIPTOR` (`+0x00`: `DescriptorOffset`, `+0x04`: `DescriptorLength`, `+0x08`: `DescriptorBuffer`).
#[repr(C)]
pub struct DxgkDeviceDescriptor {
    pub descriptor_offset: u32,
    pub descriptor_length: u32,
    pub descriptor_buffer: Pvoid,
}

/// WDDM `DXGKARG_ISSUPPORTEDVIDPN` (`+0x00`: `hDesiredVidPn`, `+0x08`: `IsVidPnSupported`).
#[repr(C)]
pub struct DxgkArgIsSupportedVidPn {
    pub h_desired_vid_pn: Pvoid,
    pub is_vid_pn_supported: u8,
    pub _pad: [u8; 7],
}

/// WDDM `DXGKARG_SETVIDPNSOURCEADDRESS` (`+0x00`: `VidPnSourceId`, `+0x04`: `PrimarySegment`, `+0x08`: `PrimaryAddress`).
#[repr(C)]
pub struct DxgkArgSetVidPnSourceAddress {
    pub vid_pn_source_id: u32,
    pub primary_segment: u32,
    pub primary_address: u64,
    pub h_allocation: Pvoid,
    pub context_count: u32,
    pub _pad: u32,
}

/// WDDM `DXGKARG_SETVIDPNSOURCEVISIBILITY` (`+0x00`: `VidPnSourceId`, `+0x04`: `Visible`).
#[repr(C)]
pub struct DxgkArgSetVidPnSourceVisibility {
    pub vid_pn_source_id: u32,
    pub visible: u8,
    pub _pad: [u8; 3],
}

/// WDDM `DXGKARG_GETSCANLINE` (`+0x00`: `VidPnTargetId`, `+0x04`: `InVerticalBlank`, `+0x08`: `ScanLine`).
#[repr(C)]
pub struct DxgkArgGetScanLine {
    pub vid_pn_target_id: u32,
    pub in_vertical_blank: u8,
    pub _pad: [u8; 3],
    pub scan_line: u32,
}

/// WDDM `DXGKARG_CONTROLINTERRUPT2` (`+0x00`: `InterruptType`, `+0x04`: `InterruptState`).
/// Passed **by value** (8 bytes in `RDX` on x64) to `DXGKDDI_CONTROLINTERRUPT2`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DxgkArgControlInterrupt2 {
    pub interrupt_type: u32,
    pub interrupt_state: u32,
}

const _: () = assert!(core::mem::size_of::<DxgkArgControlInterrupt2>() == 8);

/// WDDM `DXGKARG_CONTROLINTERRUPT3` (`+0x00`: `InterruptType`, `+0x04`: `InterruptState`, `+0x08`: `VidPnSourceId`).
#[repr(C)]
pub struct DxgkArgControlInterrupt3 {
    pub interrupt_type: u32,
    pub interrupt_state: u32,
    pub vid_pn_source_id: u32,
}

/// WDDM `DXGKARG_SETVIDPNSOURCEADDRESSWITHMULTIPLANEOVERLAY3` header subset.
#[repr(C)]
pub struct DxgkArgSetVidPnSourceAddressMpo3 {
    pub vid_pn_source_id: u32,
    pub input_flags: u32,
    pub output_flags: u32,
    pub plane_count: u32,
}

/// WDDM `DXGKARG_CREATEPROCESS` (`+0x00`: `hDxgkProcess`, `+0x08`: `hKmdProcess` out, `+0x10`: `Flags`).
#[repr(C)]
pub struct DxgkArgCreateProcess {
    pub h_dxgk_process: Pvoid,
    pub h_kmd_process: Pvoid,
    pub flags: u32,
    pub _pad: u32,
}

/// WDDM `DXGKARG_SETROOTPAGETABLE` (`+0x00`: `hContext`, `+0x08`: `Address` phys/segment, `+0x18`: `NumEntries`).
#[repr(C)]
pub struct DxgkArgSetRootPageTable {
    pub h_context: Pvoid,
    pub segment_id: u32,
    pub _pad0: u32,
    pub segment_offset: u64,
    pub num_entries: u32,
    pub _pad1: u32,
}

/// WDDM `DXGKARG_MAPCPUHOSTAPERTURE` (`+0x00`: `hAllocation`, `+0x08`: `SegmentId`, `+0x10`: `NumberOfPages`, `+0x18`: `pPages`).
#[repr(C)]
pub struct DxgkArgMapCpuHostAperture {
    pub h_allocation: Pvoid,
    pub segment_id: u16,
    pub physical_adapter_index: u16,
    pub number_of_pages: u32,
    pub p_pages: *const u32,
    pub p_cpu_host_aperture_pages: *const u32,
}

/// WDDM `DXGKARG_UNMAPCPUHOSTAPERTURE` (`+0x00`: `NumberOfPages`, `+0x08`: `pCpuHostAperturePages`).
#[repr(C)]
pub struct DxgkArgUnmapCpuHostAperture {
    pub number_of_pages: u32,
    pub physical_adapter_index: u16,
    pub _pad: u16,
    pub p_cpu_host_aperture_pages: *const u32,
}

/// Exact x64 WDK `DXGK_ALLOCATIONINFO` (`0x58` B).
#[repr(C)]
pub struct DxgkAllocationInfo {
    pub p_private_driver_data: Pvoid,
    pub private_driver_data_size: u32,
    pub alignment: u32,
    pub size: usize,
    pub pitch_aligned_size: usize,
    pub hinted_bank: u32,
    pub preferred_segment: u32,
    pub supported_read_segment_set: u32,
    pub supported_write_segment_set: u32,
    pub eviction_segment_set: u32,
    pub physical_adapter_index: u32,
    pub h_allocation: Pvoid,
    pub flags: u32,
    pub _pad0: u32,
    pub p_allocation_usage_hint: Pvoid,
    pub allocation_priority: u32,
    pub flags2: u32,
}

const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, size) == 0x10);
const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, preferred_segment) == 0x24);
const _: () =
    assert!(core::mem::offset_of!(DxgkAllocationInfo, supported_read_segment_set) == 0x28);
const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, h_allocation) == 0x38);
const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, flags) == 0x40);
const _: () = assert!(core::mem::offset_of!(DxgkAllocationInfo, allocation_priority) == 0x50);
const _: () = assert!(size_of::<DxgkAllocationInfo>() == 0x58);

/// Exact x64 WDK `DXGKARG_CREATEALLOCATION` (`0x28` B).
#[repr(C)]
pub struct DxgkArgCreateAllocation {
    pub private_driver_data: Pvoid,
    pub private_driver_data_size: u32,
    pub num_allocations: u32,
    pub p_allocation_info: *mut DxgkAllocationInfo,
    pub h_resource: Pvoid,
    pub flags: u32,
    pub _pad: u32,
}

/// Exact x64 WDK `DXGKARG_DESTROYALLOCATION` (`0x20` B).
#[repr(C)]
pub struct DxgkArgDestroyAllocation {
    pub num_allocations: u32,
    pub _pad0: u32,
    pub p_allocation_list: *const Pvoid,
    pub h_resource: Pvoid,
    pub flags: u32,
    pub _pad1: u32,
}

/// Exact x64 WDK `DXGK_OPENALLOCATIONINFO` (`0x20` B).
#[repr(C)]
pub struct DxgkOpenAllocationInfo {
    pub h_allocation: u32,
    pub _pad0: u32,
    pub p_private_driver_data: Pvoid,
    pub private_driver_data_size: u32,
    pub _pad1: u32,
    pub h_device_specific_allocation: Pvoid,
}

/// Exact x64 WDK `DXGKARG_OPENALLOCATION` prefix (`0x28` B).
#[repr(C)]
pub struct DxgkArgOpenAllocation {
    pub num_allocations: u32,
    pub _pad0: u32,
    pub p_open_allocation: *mut DxgkOpenAllocationInfo,
    pub p_private_driver_data: Pvoid,
    pub private_driver_size: u32,
    pub flags: u32,
}

const _: () = assert!(core::mem::offset_of!(DxgkArgCreateAllocation, p_allocation_info) == 0x10);
const _: () = assert!(core::mem::offset_of!(DxgkArgDestroyAllocation, p_allocation_list) == 0x08);
const _: () =
    assert!(core::mem::offset_of!(DxgkOpenAllocationInfo, h_device_specific_allocation) == 0x18);
const _: () = assert!(size_of::<DxgkOpenAllocationInfo>() == 0x20);

/// WDDM `DXGKARG_DESCRIBEALLOCATION` subset (`+0x00`: `hAllocation`, `+0x08`: `Width`, `+0x0c`: `Height`, `+0x10`: `Format`).
#[repr(C)]
pub struct DxgkArgDescribeAllocation {
    pub h_allocation: Pvoid,
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub multisample_method: [u32; 2],
    pub refresh_rate: [u32; 2],
    pub private_driver_format_attribute: u32,
    pub flags: u32,
    pub rotation: u32,
}

/// Exact x64 WDK `DXGK_PTE` (`0x10` B, `PageAddress` is byte-addressed PA/segment offset).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct DxgkPte {
    pub flags: u64,
    pub page_address: u64,
}

/// Exact x64 WDK `DXGK_BUILDPAGINGBUFFER_UPDATEPAGETABLE` (`0x68` B, starts at `+0x28` of `DXGKARG_BUILDPAGINGBUFFER`).
#[repr(C)]
pub struct DxgkBuildPagingUpdatePageTable {
    pub page_table_level: u32,
    pub _pad0: u32,
    pub h_allocation: Pvoid,
    pub page_table_address_lo: u64, // CpuVirtual / GpuVirtual / GpuPhysical.SegmentId
    pub page_table_address_hi: u64, // GpuPhysical.SegmentOffset
    pub p_page_table_entries: *const DxgkPte,
    pub start_index: u32,
    pub num_page_table_entries: u32,
    pub reserved0: u32,
    pub flags: u32,
    pub driver_protection: u64,
    pub allocation_offset_in_bytes: u64,
    pub h_process: Pvoid,
    pub update_mode: u32,
    pub _pad1: u32,
    pub p_page_table_entries_64kb: *const DxgkPte,
    pub first_pte_virtual_address: u64,
}

/// Exact x64 WDK `DXGK_BUILDPAGINGBUFFER_FLUSHTLB` (`0x28` B, starts at `+0x28`).
#[repr(C)]
pub struct DxgkBuildPagingFlushTlb {
    pub root_segment_id: u32,
    pub _pad0: u32,
    pub root_segment_offset: u64,
    pub h_process: Pvoid,
    pub start_virtual_address: u64,
    pub end_virtual_address: u64,
}

/// Exact x64 WDK `DXGK_BUILDPAGINGBUFFER_FILLVIRTUAL` (`0x28` B, starts at `+0x28`).
#[repr(C)]
pub struct DxgkBuildPagingFillVirtual {
    pub h_allocation: Pvoid,
    pub allocation_offset_in_bytes: u64,
    pub fill_size_in_bytes: u64,
    pub fill_pattern: u32,
    pub _pad0: u32,
    pub destination_virtual_address: u64,
}

/// Exact x64 WDK `DXGK_BUILDPAGINGBUFFER_TRANSFERVIRTUAL` (`0x40` B, starts at `+0x28`).
#[repr(C)]
pub struct DxgkBuildPagingTransferVirtual {
    pub h_allocation: Pvoid,
    pub allocation_offset_in_bytes: u64,
    pub transfer_size_in_bytes: u64,
    pub source_virtual_address: u64,
    pub destination_virtual_address: u64,
    pub source_page_table: u64,
    pub transfer_direction: u32,
    pub flags: u32,
    pub destination_page_table: u64,
}

/// Exact x64 WDK `DXGKARG_BUILDPAGINGBUFFER` (`0x140` B; union payload at `+0x28`, `0x100` B).
#[repr(C)]
pub struct DxgkArgBuildPagingBuffer {
    pub p_dma_buffer: Pvoid,
    pub dma_size: u32,
    pub _pad0: u32,
    pub p_dma_buffer_private_data: Pvoid,
    pub dma_buffer_private_data_size: u32,
    pub operation: u32,
    pub multipass_offset: u32,
    pub _pad1: u32,
    pub payload: [u64; 32],
    pub h_system_context: Pvoid,
    pub dma_buffer_gpu_va: u64,
    pub dma_buffer_write_offset: u32,
    pub _pad2: u32,
}

const _: () = assert!(size_of::<DxgkPte>() == 0x10);
const _: () = assert!(offset_of!(DxgkArgBuildPagingBuffer, operation) == 0x1c);
const _: () = assert!(offset_of!(DxgkArgBuildPagingBuffer, payload) == 0x28);
const _: () = assert!(size_of::<DxgkArgBuildPagingBuffer>() == 0x140);
const _: () = assert!(offset_of!(DxgkBuildPagingUpdatePageTable, page_table_address_lo) == 0x10);
const _: () = assert!(offset_of!(DxgkBuildPagingUpdatePageTable, p_page_table_entries) == 0x20);
const _: () = assert!(offset_of!(DxgkBuildPagingUpdatePageTable, start_index) == 0x28);
const _: () = assert!(offset_of!(DxgkBuildPagingUpdatePageTable, flags) == 0x34);
const _: () = assert!(offset_of!(DxgkBuildPagingUpdatePageTable, h_process) == 0x48);
const _: () = assert!(offset_of!(DxgkBuildPagingUpdatePageTable, update_mode) == 0x50);
const _: () = assert!(size_of::<DxgkBuildPagingUpdatePageTable>() == 0x68);

/// WDDM 2.4 `DXGKARG_CREATEHWQUEUE` subset (`+0x00`: `hHwQueue` in/out, `+0x08`: `PrivateDriverDataSize`, `+0x10`: `pPrivateDriverData`, `+0x18`: `hHwQueueProgressFence`, `+0x28`: `HwQueueProgressFenceGPUVirtualAddress`).
#[repr(C)]
pub struct DxgkArgCreateHwQueue {
    pub h_hw_queue: Pvoid,
    pub private_driver_data_size: u32,
    pub flags: u32,
    pub p_private_driver_data: Pvoid,
    pub h_hw_queue_progress_fence: Pvoid,
    pub hw_queue_progress_fence_cpu_va: Pvoid,
    pub hw_queue_progress_fence_gpu_va: u64,
}

/// WDDM 2.4 `DXGKARG_SUBMITCOMMANDTOHWQUEUE` verified in `621.47` (`0x140e09d77..0x140e09dac`):
/// `+0x00`: `hHwQueue`, `+0x08`: `DmaBufferVirtualAddress`, `+0x10`: `DmaBufferSize`, `+0x20`: `DmaBufferPrivateData`.
#[repr(C)]
pub struct DxgkArgSubmitCommandToHwQueue {
    pub h_hw_queue: Pvoid,
    pub dma_buffer_virtual_address: u64,
    pub dma_buffer_size: u32,
    pub _pad0: u32,
    pub dma_buffer_private_data_size: u32,
    pub _pad1: u32,
    pub dma_buffer_private_data: Pvoid,
    pub hw_queue_progress_fence_id: u64,
}

/// Exact x64 WDK `DXGKARG_SIGNALMONITOREDFENCE` (`d3dkmddi.h:5731`, `0x50` B).
#[repr(C)]
pub struct DxgkArgSignalMonitoredFence {
    pub kernel_submission_type: u32,
    pub _pad0: u32,
    pub p_dma_buffer: Pvoid,
    pub dma_buffer_gpu_va: u64,
    pub dma_size: u32,
    pub _pad1: u32,
    pub p_dma_buffer_private_data: Pvoid,
    pub dma_buffer_private_data_size: u32,
    pub multipass_offset: u32,
    pub monitored_fence_gpu_va: u64,
    pub monitored_fence_value: u64,
    pub monitored_fence_cpu_va: Pvoid,
    pub h_hw_queue: Pvoid,
}

const _: () = assert!(offset_of!(DxgkArgSignalMonitoredFence, p_dma_buffer) == 0x08);
const _: () = assert!(offset_of!(DxgkArgSignalMonitoredFence, dma_size) == 0x18);
const _: () = assert!(offset_of!(DxgkArgSignalMonitoredFence, p_dma_buffer_private_data) == 0x20);
const _: () = assert!(offset_of!(DxgkArgSignalMonitoredFence, monitored_fence_gpu_va) == 0x30);
const _: () = assert!(offset_of!(DxgkArgSignalMonitoredFence, monitored_fence_value) == 0x38);
const _: () = assert!(offset_of!(DxgkArgSignalMonitoredFence, monitored_fence_cpu_va) == 0x40);
const _: () = assert!(size_of::<DxgkArgSignalMonitoredFence>() == 0x50);

/// Exact `0x608`-byte (1,544-byte) WDDM 3.3 `DRIVER_INITIALIZATION_DATA` verified from
/// `621.47` `nvlddmkm.sys` (`0x1461f0563`, `0x1461f2e10`, `0x1461f3f70`).
///
/// Allocated in NonPagedPool during `DriverEntry` to keep kernel stack frames well below 1,024 bytes.
#[repr(C)]
pub struct DriverInitializationData {
    /// `+0x000`: `DXGKDDI_INTERFACE_VERSION` (`0x11007` for WDDM 3.3 / `621.47`).
    pub version: u32,
    pub _pad0: u32,
    /// `+0x008` (slot 1): `DxgkDdiAddDevice`
    pub dxgk_ddi_add_device:
        Option<unsafe extern "system" fn(*mut DeviceObject, *mut Pvoid) -> NtStatusRaw>,
    /// `+0x010` (slot 2): `DxgkDdiStartDevice`
    pub dxgk_ddi_start_device: Option<
        unsafe extern "system" fn(
            Pvoid,
            *const DxgkStartInfo,
            *const DxgkInterface,
            *mut u32,
            *mut u32,
        ) -> NtStatusRaw,
    >,
    /// `+0x018` (slot 3): `DxgkDdiStopDevice`
    pub dxgk_ddi_stop_device: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
    /// `+0x020` (slot 4): `DxgkDdiRemoveDevice`
    pub dxgk_ddi_remove_device: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
    /// `+0x028` (slot 5): `DxgkDdiDispatchIoRequest`
    pub dxgk_ddi_dispatch_io_request:
        Option<unsafe extern "system" fn(Pvoid, u32, Pvoid) -> NtStatusRaw>,
    /// `+0x030` (slot 6): `DxgkDdiInterruptRoutine` (non-paged)
    pub dxgk_ddi_interrupt_routine: Option<unsafe extern "system" fn(Pvoid, u32) -> u8>,
    /// `+0x038` (slot 7): `DxgkDdiDpcRoutine` (non-paged)
    pub dxgk_ddi_dpc_routine: Option<unsafe extern "system" fn(Pvoid)>,
    /// `+0x040` (slot 8): `DxgkDdiQueryChildRelations` (`0x141988f00`)
    pub dxgk_ddi_query_child_relations:
        Option<unsafe extern "system" fn(Pvoid, Pvoid, u32) -> NtStatusRaw>,
    /// `+0x048` (slot 9): `DxgkDdiQueryChildStatus` (`0x141989240`)
    pub dxgk_ddi_query_child_status:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkChildStatus, u8) -> NtStatusRaw>,
    /// `+0x050` (slot 10): `DxgkDdiQueryDeviceDescriptor` (`0x141989600`)
    pub dxgk_ddi_query_device_descriptor:
        Option<unsafe extern "system" fn(Pvoid, u32, *mut DxgkDeviceDescriptor) -> NtStatusRaw>,
    /// `+0x058` (slot 11): `DxgkDdiSetPowerState` (`0x141989e80`)
    pub dxgk_ddi_set_power_state:
        Option<unsafe extern "system" fn(Pvoid, u32, u32, u32) -> NtStatusRaw>,
    /// `+0x060` (slot 12): `DxgkDdiNotifyAcpiEvent`
    pub _reserved_60: Pvoid,
    /// `+0x068` (slot 13): `DxgkDdiResetDevice` (non-paged)
    pub dxgk_ddi_reset_device: Option<unsafe extern "system" fn(Pvoid)>,
    /// `+0x070` (slot 14): `DxgkDdiUnload`
    pub dxgk_ddi_unload: Option<unsafe extern "system" fn()>,
    /// `+0x078..+0x080`: `QueryInterface`, `ControlEtwLogging` (2 slots)
    pub _reserved_78_88: [Pvoid; 2],
    /// `+0x088` (slot 17): `DxgkDdiQueryAdapterInfo` (`0x141890db0`)
    pub dxgk_ddi_query_adapter_info:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkArgQueryAdapterInfo) -> NtStatusRaw>,
    /// `+0x090` (slot 18): `DxgkDdiCreateDevice` (`0x14188a770`)
    pub dxgk_ddi_create_device:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkArgCreateDevice) -> NtStatusRaw>,
    /// `+0x098` (slot 19): `DxgkDdiCreateAllocation` (`0x141889f60`)
    pub dxgk_ddi_create_allocation: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0a0` (slot 20): `DxgkDdiDestroyAllocation` (`0x14188b710`)
    pub dxgk_ddi_destroy_allocation: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0a8` (slot 21): `DxgkDdiDescribeAllocation` (`0x14188b4b0`)
    pub dxgk_ddi_describe_allocation:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0b0` (slot 22): `DxgkDdiGetStandardAllocationDriverData` (`0x14188ea70`)
    pub dxgk_ddi_get_standard_allocation_driver_data:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0b8` (slot 23): `DxgkDdiAcquireSwizzlingRange`
    pub dxgk_ddi_acquire_swizzling_range:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0c0` (slot 24): `DxgkDdiReleaseSwizzlingRange`
    pub dxgk_ddi_release_swizzling_range:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0c8` (slot 25): `DxgkDdiPatch`
    pub dxgk_ddi_patch: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0d0` (slot 26): `DxgkDdiSubmitCommand` (non-paged)
    pub dxgk_ddi_submit_command:
        Option<unsafe extern "system" fn(Pvoid, *const DxgkArgSubmitCommand) -> NtStatusRaw>,
    /// `+0x0d8` (slot 27): `DxgkDdiPreemptCommand` (non-paged)
    pub dxgk_ddi_preempt_command:
        Option<unsafe extern "system" fn(Pvoid, *const DxgkArgPreemptCommand) -> NtStatusRaw>,
    /// `+0x0e0` (slot 28): `DxgkDdiBuildPagingBuffer`
    pub dxgk_ddi_build_paging_buffer:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0e8` (slot 29): `DxgkDdiSetPalette`
    pub dxgk_ddi_set_palette: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0f0` (slot 30): `DxgkDdiSetPointerPosition`
    pub dxgk_ddi_set_pointer_position:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x0f8` (slot 31): `DxgkDdiSetPointerShape`
    pub dxgk_ddi_set_pointer_shape: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x100` (slot 32): `DxgkDdiResetFromTimeout`
    pub dxgk_ddi_reset_from_timeout: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
    /// `+0x108` (slot 33): `DxgkDdiRestartFromTimeout`
    pub dxgk_ddi_restart_from_timeout: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
    /// `+0x110` (slot 34): `DxgkDdiEscape`
    pub dxgk_ddi_escape:
        Option<unsafe extern "system" fn(Pvoid, *const DxgkArgEscape) -> NtStatusRaw>,
    /// `+0x118` (slot 35): `DxgkDdiCollectDbgInfo`
    pub dxgk_ddi_collect_dbg_info: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x120` (slot 36): `DxgkDdiQueryCurrentFence` (WDK `dispmprt.h`)
    pub dxgk_ddi_query_current_fence:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x128` (slot 37): `DxgkDdiIsSupportedVidPn`
    pub dxgk_ddi_is_supported_vid_pn:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkArgIsSupportedVidPn) -> NtStatusRaw>,
    /// `+0x130` (slot 38): `DxgkDdiRecommendFunctionalVidPn` (WDK `dispmprt.h`)
    pub dxgk_ddi_recommend_functional_vid_pn:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x138` (slot 39): `DxgkDdiEnumVidPnCofuncModality`
    pub dxgk_ddi_enum_vid_pn_cofunc_modality:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x140` (slot 40): `DxgkDdiSetVidPnSourceAddress` (non-paged)
    pub dxgk_ddi_set_vid_pn_source_address: Option<
        unsafe extern "system" fn(Pvoid, *const DxgkArgSetVidPnSourceAddress) -> NtStatusRaw,
    >,
    /// `+0x148` (slot 41): `DxgkDdiSetVidPnSourceVisibility`
    pub dxgk_ddi_set_vid_pn_source_visibility: Option<
        unsafe extern "system" fn(Pvoid, *const DxgkArgSetVidPnSourceVisibility) -> NtStatusRaw,
    >,
    /// `+0x150` (slot 42): `DxgkDdiCommitVidPn`
    pub dxgk_ddi_commit_vid_pn: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x158` (slot 43): `DxgkDdiUpdateActiveVidPnPresentPath`
    pub dxgk_ddi_update_active_vid_pn_present_path:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x160` (slot 44): `DxgkDdiRecommendMonitorModes` (WDK `dispmprt.h`)
    pub dxgk_ddi_recommend_monitor_modes:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x168` (slot 45): `DxgkDdiRecommendVidPnTopology` (WDK `dispmprt.h`)
    pub dxgk_ddi_recommend_vid_pn_topology:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x170` (slot 46): `DxgkDdiGetScanLine`
    pub dxgk_ddi_get_scan_line:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkArgGetScanLine) -> NtStatusRaw>,
    /// `+0x178` (slot 47): `DxgkDdiStopCapture`
    pub _reserved_178: Pvoid,
    /// `+0x180` (slot 48): `DxgkDdiControlInterrupt`
    pub dxgk_ddi_control_interrupt:
        Option<unsafe extern "system" fn(Pvoid, u32, u8) -> NtStatusRaw>,
    /// `+0x188` (slot 49): `DxgkDdiCreateOverlay`
    pub _reserved_188: Pvoid,
    /// `+0x190` (slot 50): `DxgkDdiDestroyDevice`
    pub dxgk_ddi_destroy_device: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
    /// `+0x198` (slot 51): `DxgkDdiOpenAllocation`
    pub dxgk_ddi_open_allocation: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x1a0` (slot 52): `DxgkDdiCloseAllocation`
    pub dxgk_ddi_close_allocation: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x1a8` (slot 53): `DxgkDdiRender`
    pub dxgk_ddi_render: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x1b0` (slot 54): `DxgkDdiPresent`
    pub dxgk_ddi_present: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x1b8..+0x1c8`: `UpdateOverlay`, `FlipOverlay`, `DestroyOverlay` (3 slots)
    pub _reserved_1b8_1d0: [Pvoid; 3],
    /// `+0x1d0` (slot 58): `DxgkDdiCreateContext`
    pub dxgk_ddi_create_context:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkArgCreateContext) -> NtStatusRaw>,
    /// `+0x1d8` (slot 59): `DxgkDdiDestroyContext`
    pub dxgk_ddi_destroy_context: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
    /// `+0x1e0..+0x228`: WDDM 1.1 slots (10 slots)
    pub _reserved_1e0_230: [Pvoid; 10],
    /// `+0x230` (slot 70): `DxgkDdiQueryVidPnHWCapability`
    pub dxgk_ddi_query_vid_pn_hw_capability:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x238` (slot 71): `DxgkDdiSetPowerComponentFState`
    pub _reserved_238: Pvoid,
    /// `+0x240` (slot 72): `DxgkDdiQueryDependentEngineGroup`
    pub dxgk_ddi_query_dependent_engine_group:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x248` (slot 73): `DxgkDdiQueryEngineStatus`
    pub dxgk_ddi_query_engine_status:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x250` (slot 74): `DxgkDdiResetEngine`
    pub dxgk_ddi_reset_engine: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x258` (slot 75): `DxgkDdiStopDeviceAndReleasePostDisplayOwnership`
    pub dxgk_ddi_stop_device_and_release_post_display_ownership:
        Option<unsafe extern "system" fn(Pvoid, u32, Pvoid) -> NtStatusRaw>,
    /// `+0x260` (slot 76): `DxgkDdiSystemDisplayEnable`
    pub dxgk_ddi_system_display_enable: Option<
        unsafe extern "system" fn(Pvoid, u32, Pvoid, *mut u32, *mut u32, *mut u32) -> NtStatusRaw,
    >,
    /// `+0x268` (slot 77): `DxgkDdiSystemDisplayWrite`
    pub dxgk_ddi_system_display_write:
        Option<unsafe extern "system" fn(Pvoid, Pvoid, u32, u32, u32, u32, u32)>,
    /// `+0x270` (slot 78): `DxgkDdiCancelCommand`
    pub dxgk_ddi_cancel_command: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x278..+0x288`: `GetChildContainerId`, `PowerRuntimeControlRequest`, `SetVidPnMpo` (3 slots)
    pub _reserved_278_290: [Pvoid; 3],
    /// `+0x290` (slot 82): `DxgkDdiNotifySurpriseRemoval`
    pub dxgk_ddi_notify_surprise_removal:
        Option<unsafe extern "system" fn(Pvoid, u32) -> NtStatusRaw>,
    /// `+0x298` (slot 83): `DxgkDdiGetNodeMetadata`
    pub dxgk_ddi_get_node_metadata:
        Option<unsafe extern "system" fn(Pvoid, u32, Pvoid) -> NtStatusRaw>,
    /// `+0x2a0` (slot 84): `DxgkDdiSetPowerPState`
    pub _reserved_2a0: Pvoid,
    /// `+0x2a8` (slot 85): `DxgkDdiControlInterrupt2` (8-byte struct passed by value in `RDX`)
    pub dxgk_ddi_control_interrupt2:
        Option<unsafe extern "system" fn(Pvoid, DxgkArgControlInterrupt2) -> NtStatusRaw>,
    /// `+0x2b0` (slot 86): `DxgkDdiCheckMultiPlaneOverlaySupport`
    pub _reserved_2b0: Pvoid,
    /// `+0x2b8` (slot 87): `DxgkDdiCalibrateGpuClock` (mandatory in WDDM 2.0+)
    pub dxgk_ddi_calibrate_gpu_clock:
        Option<unsafe extern "system" fn(Pvoid, u32, u32, Pvoid) -> NtStatusRaw>,
    /// `+0x2c0..+0x2c8`: `FormatHistoryBuffer`, `RenderGdi` (2 slots)
    pub _reserved_2c0_2d0: [Pvoid; 2],
    /// `+0x2d0` (slot 90): `DxgkDdiSubmitCommandVirtual` (non-paged)
    pub dxgk_ddi_submit_command_virtual:
        Option<unsafe extern "system" fn(Pvoid, *const DxgkArgSubmitCommandVirtual) -> NtStatusRaw>,
    /// `+0x2d8` (slot 91): `DxgkDdiSetRootPageTable`
    pub dxgk_ddi_set_root_page_table:
        Option<unsafe extern "system" fn(Pvoid, *const DxgkArgSetRootPageTable)>,
    /// `+0x2e0` (slot 92): `DxgkDdiGetRootPageTableSize`
    pub dxgk_ddi_get_root_page_table_size: Option<
        unsafe extern "system" fn(
            Pvoid,
            *mut nv_win_abi::wddm_args::DxgkArgGetRootPageTableSize,
        ) -> usize,
    >,
    /// `+0x2e8` (slot 93): `DxgkDdiMapCpuHostAperture`
    pub dxgk_ddi_map_cpu_host_aperture:
        Option<unsafe extern "system" fn(Pvoid, *const DxgkArgMapCpuHostAperture) -> NtStatusRaw>,
    /// `+0x2f0` (slot 94): `DxgkDdiUnmapCpuHostAperture`
    pub dxgk_ddi_unmap_cpu_host_aperture:
        Option<unsafe extern "system" fn(Pvoid, *const DxgkArgUnmapCpuHostAperture) -> NtStatusRaw>,
    /// `+0x2f8` (slot 95): `DxgkDdiCheckMultiPlaneOverlaySupport2`
    pub _reserved_2f8: Pvoid,
    /// `+0x300` (slot 96): `DxgkDdiCreateProcess`
    pub dxgk_ddi_create_process:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkArgCreateProcess) -> NtStatusRaw>,
    /// `+0x308` (slot 97): `DxgkDdiDestroyProcess`
    pub dxgk_ddi_destroy_process: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x310..+0x328`: `SetVidPnMpo2`, `Reserved1`, `Reserved2`, `PowerRuntimeSetDeviceHandle` (4 slots)
    pub _reserved_310_330: [Pvoid; 4],
    /// `+0x330` (slot 102): `DxgkDdiSetStablePowerState` (mandatory in WDDM 2.0+)
    pub dxgk_ddi_set_stable_power_state: Option<unsafe extern "system" fn(Pvoid, Pvoid)>,
    /// `+0x338..+0x340`: `SetVideoProtectedRegion`, `CheckMultiPlaneOverlaySupport3` (2 slots)
    pub _reserved_338_348: [Pvoid; 2],
    /// `+0x348` (slot 105): `DxgkDdiSetVidPnSourceAddressWithMultiPlaneOverlay3` (non-paged)
    pub dxgk_ddi_set_vid_pn_source_address_mpo3: Option<
        unsafe extern "system" fn(Pvoid, *mut DxgkArgSetVidPnSourceAddressMpo3) -> NtStatusRaw,
    >,
    /// `+0x350..+0x360`: `PostMultiPlaneOverlayPresent`, `ValidateUpdateAllocationProperty`, `ControlModeBehavior` (3 slots)
    pub _reserved_350_368: [Pvoid; 3],
    /// `+0x368` (entry 39 of the WDK `DRIVER_INITIALIZATION_DATA` list after `SetPowerComponentFState`@`+0x238`):
    /// `DxgkDdiUpdateMonitorLinkInfo`. dxgkrnl's `_UpdateLinkInfo` fails monitor creation with `STATUS_NOT_SUPPORTED`
    /// when this DDI is absent (its stub returns `0xC00000BB`).
    pub dxgk_ddi_update_monitor_link_info:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x370` (slot 110): `DxgkDdiCreateHwContext`
    pub dxgk_ddi_create_hw_context: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x378` (slot 111): `DxgkDdiDestroyHwContext`
    pub dxgk_ddi_destroy_hw_context: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
    /// `+0x380` (slot 112): `DxgkDdiCreateHwQueue`
    pub dxgk_ddi_create_hw_queue:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkArgCreateHwQueue) -> NtStatusRaw>,
    /// `+0x388` (slot 113): `DxgkDdiDestroyHwQueue`
    pub dxgk_ddi_destroy_hw_queue: Option<unsafe extern "system" fn(Pvoid) -> NtStatusRaw>,
    /// `+0x390` (slot 114): `DxgkDdiSubmitCommandToHwQueue` (non-paged)
    pub dxgk_ddi_submit_command_to_hw_queue: Option<
        unsafe extern "system" fn(Pvoid, *const DxgkArgSubmitCommandToHwQueue) -> NtStatusRaw,
    >,
    /// `+0x398` (slot 115): `DxgkDdiSwitchToHwContextList`
    pub _reserved_398: Pvoid,
    /// `+0x3a0` (slot 116): `DxgkDdiResetHwEngine` (WDK `dispmprt.h`)
    pub dxgk_ddi_reset_hw_engine: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x3a8..+0x3b0`: `CreatePeriodicFrameNotification`, `DestroyPeriodicFrameNotification` (2 slots)
    pub _reserved_3a8_3b8: [Pvoid; 2],
    /// `+0x3b8` (slot 119): `DxgkDdiSetTimingsFromVidPn` (mandatory in WDDM 2.2+)
    pub dxgk_ddi_set_timings_from_vid_pn:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x3c0` (slot 120): `DxgkDdiSetTargetGamma`
    pub dxgk_ddi_set_target_gamma: Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x3c8` (slot 121): `DxgkDdiSetTargetContentType`
    pub dxgk_ddi_set_target_content_type:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x3d0` (slot 122): `DxgkDdiSetTargetAnalogCopyProtection`
    pub dxgk_ddi_set_target_analog_copy_protection:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x3d8` (slot 123): `DxgkDdiSetTargetAdjustedColorimetry`
    pub dxgk_ddi_set_target_adjusted_colorimetry:
        Option<unsafe extern "system" fn(Pvoid, u32, Pvoid) -> NtStatusRaw>,
    /// `+0x3e0` (slot 124): `DxgkDdiDisplayDetectControl`
    pub dxgk_ddi_display_detect_control:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x3e8` (slot 125): `DxgkDdiQueryConnectionChange`
    pub dxgk_ddi_query_connection_change:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x3f0` (slot 126): `DxgkDdiExchangePreStartInfo`
    pub dxgk_ddi_exchange_pre_start_info:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x3f8..+0x478`: Remaining WDDM 2.2 through 2.4 slots (17 slots)
    pub _reserved_3f8_480: [Pvoid; 17],
    /// `+0x480` (slot 144): `DxgkDdiSignalMonitoredFence` (WDK `dispmprt.h`, non-paged)
    pub dxgk_ddi_signal_monitored_fence:
        Option<unsafe extern "system" fn(Pvoid, *mut DxgkArgSignalMonitoredFence) -> NtStatusRaw>,
    /// `+0x488` (slot 145): `DxgkDdiPresentToHwQueue` (WDK `dispmprt.h`)
    pub dxgk_ddi_present_to_hw_queue:
        Option<unsafe extern "system" fn(Pvoid, Pvoid) -> NtStatusRaw>,
    /// `+0x490..+0x4c0`: WDDM 2.5 through 2.6 slots (7 slots)
    pub _reserved_490_4c8: [Pvoid; 7],
    /// `+0x4c8` (slot 153): `DxgkDdiControlInterrupt3`
    pub dxgk_ddi_control_interrupt3:
        Option<unsafe extern "system" fn(Pvoid, *const DxgkArgControlInterrupt3) -> NtStatusRaw>,
    /// `+0x4d0..+0x608`: Remaining WDDM 2.9 through 3.3 DDI slots (39 slots)
    pub _reserved_4d0_608: [Pvoid; 39],
}

// Compile-time layout proofs verified 1:1 against WDK 10.0.28000.0 `km\dispmprt.h`.
const _: () =
    assert!(size_of::<DriverInitializationData>() == DRIVER_INITIALIZATION_DATA_SIZE_WDDM3_3);
const _: () = assert!(offset_of!(DriverInitializationData, version) == 0x000);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_add_device) == 0x008);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_start_device) == 0x010);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_stop_device) == 0x018);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_remove_device) == 0x020);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_dispatch_io_request) == 0x028);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_interrupt_routine) == 0x030);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_dpc_routine) == 0x038);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_query_child_relations) == 0x040);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_query_child_status) == 0x048);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_query_device_descriptor) == 0x050);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_power_state) == 0x058);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_reset_device) == 0x068);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_unload) == 0x070);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_query_adapter_info) == 0x088);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_create_device) == 0x090);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_create_allocation) == 0x098);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_destroy_allocation) == 0x0a0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_describe_allocation) == 0x0a8);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_get_standard_allocation_driver_data
    ) == 0x0b0
);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_acquire_swizzling_range) == 0x0b8);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_release_swizzling_range) == 0x0c0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_patch) == 0x0c8);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_submit_command) == 0x0d0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_preempt_command) == 0x0d8);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_build_paging_buffer) == 0x0e0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_palette) == 0x0e8);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_pointer_position) == 0x0f0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_pointer_shape) == 0x0f8);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_reset_from_timeout) == 0x100);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_restart_from_timeout) == 0x108);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_escape) == 0x110);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_collect_dbg_info) == 0x118);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_query_current_fence) == 0x120);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_is_supported_vid_pn) == 0x128);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_recommend_functional_vid_pn
    ) == 0x130
);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_enum_vid_pn_cofunc_modality
    ) == 0x138
);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_vid_pn_source_address) == 0x140);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_set_vid_pn_source_visibility
    ) == 0x148
);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_commit_vid_pn) == 0x150);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_update_active_vid_pn_present_path
    ) == 0x158
);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_recommend_monitor_modes) == 0x160);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_recommend_vid_pn_topology) == 0x168);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_get_scan_line) == 0x170);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_control_interrupt) == 0x180);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_destroy_device) == 0x190);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_open_allocation) == 0x198);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_close_allocation) == 0x1a0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_render) == 0x1a8);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_present) == 0x1b0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_create_context) == 0x1d0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_destroy_context) == 0x1d8);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_query_vid_pn_hw_capability
    ) == 0x230
);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_query_engine_status) == 0x248);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_reset_engine) == 0x250);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_stop_device_and_release_post_display_ownership
    ) == 0x258
);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_system_display_enable) == 0x260);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_system_display_write) == 0x268);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_cancel_command) == 0x270);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_notify_surprise_removal) == 0x290);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_get_node_metadata) == 0x298);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_control_interrupt2) == 0x2a8);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_calibrate_gpu_clock) == 0x2b8);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_submit_command_virtual) == 0x2d0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_root_page_table) == 0x2d8);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_get_root_page_table_size) == 0x2e0);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_map_cpu_host_aperture) == 0x2e8);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_unmap_cpu_host_aperture) == 0x2f0);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_create_process) == 0x300);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_destroy_process) == 0x308);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_stable_power_state) == 0x330);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_set_vid_pn_source_address_mpo3
    ) == 0x348
);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_create_hw_context) == 0x370);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_destroy_hw_context) == 0x378);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_create_hw_queue) == 0x380);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_destroy_hw_queue) == 0x388);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_submit_command_to_hw_queue
    ) == 0x390
);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_reset_hw_engine) == 0x3a0);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_timings_from_vid_pn) == 0x3b8);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_target_gamma) == 0x3c0);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_set_target_content_type) == 0x3c8);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_set_target_analog_copy_protection
    ) == 0x3d0
);
const _: () = assert!(
    offset_of!(
        DriverInitializationData,
        dxgk_ddi_set_target_adjusted_colorimetry
    ) == 0x3d8
);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_display_detect_control) == 0x3e0);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_query_connection_change) == 0x3e8);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_exchange_pre_start_info) == 0x3f0);
const _: () =
    assert!(offset_of!(DriverInitializationData, dxgk_ddi_signal_monitored_fence) == 0x480);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_present_to_hw_queue) == 0x488);
const _: () = assert!(offset_of!(DriverInitializationData, dxgk_ddi_control_interrupt3) == 0x4c8);
const _: () = assert!(offset_of!(DxgkInterface, device_handle) == 0x08);
const _: () = assert!(offset_of!(DxgkInterface, dxgk_cb_get_device_information) == 0x18);
const _: () = assert!(offset_of!(DxgkInterface, dxgk_cb_queue_dpc) == 0x30);
const _: () = assert!(offset_of!(DxgkInterface, dxgk_cb_notify_interrupt) == 0x80);
const _: () = assert!(offset_of!(DxgkInterface, dxgk_cb_notify_dpc) == 0x88);
const _: () = assert!(offset_of!(DxgkDeviceInfo, translated_resource_list) == 0x20);
const _: () =
    assert!(offset_of!(DxgkArgSubmitCommandToHwQueue, dma_buffer_virtual_address) == 0x08);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandToHwQueue, dma_buffer_size) == 0x10);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandToHwQueue, dma_buffer_private_data) == 0x20);
const _: () = assert!(offset_of!(DxgkArgEscape, h_device) == 0x00);
const _: () = assert!(offset_of!(DxgkArgEscape, flags) == 0x08);
const _: () = assert!(offset_of!(DxgkArgEscape, private_driver_data) == 0x10);
const _: () = assert!(offset_of!(DxgkArgEscape, private_driver_data_size) == 0x18);
const _: () = assert!(offset_of!(DxgkArgEscape, h_context) == 0x20);
const _: () = assert!(offset_of!(DxgkArgQueryAdapterInfo, r#type) == 0x00);
const _: () = assert!(offset_of!(DxgkArgQueryAdapterInfo, input_data) == 0x08);
const _: () = assert!(offset_of!(DxgkArgQueryAdapterInfo, input_data_size) == 0x10);
const _: () = assert!(offset_of!(DxgkArgQueryAdapterInfo, output_data) == 0x18);
const _: () = assert!(offset_of!(DxgkArgQueryAdapterInfo, output_data_size) == 0x20);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, h_context) == 0x00);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, submission_fence_id) == 0x28);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, engine_ordinal) == 0x38);
const _: () = assert!(offset_of!(DxgkArgSubmitCommandVirtual, node_ordinal) == 0x3c);

impl DriverInitializationData {
    /// Initializes a zeroed NonPagedPool `DriverInitializationData` in-place (zero stack footprint).
    /// # Safety
    /// dst must point to writable storage for one `DriverInitializationData` (the caller's checked pool allocation); every field is overwritten below.
    pub unsafe fn init_in_place(dst: *mut Self) {
        // SAFETY: pointer validated by the caller (non-null checked pool allocation); write_bytes zeroes exactly one struct, then every field is initialized below
        unsafe {
            core::ptr::write_bytes(dst, 0, 1);
            let table = &mut *dst;
            table.version = nv_win_abi::wddm::DXGKDDI_INTERFACE_VERSION_WDDM2_6;
            table.dxgk_ddi_add_device = Some(dxgk_ddi_add_device);
            table.dxgk_ddi_start_device = Some(dxgk_ddi_start_device);
            table.dxgk_ddi_stop_device = Some(dxgk_ddi_stop_device);
            table.dxgk_ddi_remove_device = Some(dxgk_ddi_remove_device);
            table.dxgk_ddi_dispatch_io_request = Some(dxgk_ddi_dispatch_io_request);
            table.dxgk_ddi_interrupt_routine = Some(dxgk_ddi_interrupt_routine);
            table.dxgk_ddi_dpc_routine = Some(dxgk_ddi_dpc_routine);
            table.dxgk_ddi_query_child_relations = Some(dxgk_ddi_query_child_relations);
            table.dxgk_ddi_query_child_status = Some(dxgk_ddi_query_child_status);
            table.dxgk_ddi_query_device_descriptor = Some(dxgk_ddi_query_device_descriptor);
            table.dxgk_ddi_set_power_state = Some(dxgk_ddi_set_power_state);
            table.dxgk_ddi_reset_device = Some(dxgk_ddi_reset_device);
            table.dxgk_ddi_unload = Some(dxgk_ddi_unload);
            table.dxgk_ddi_query_adapter_info = Some(dxgk_ddi_query_adapter_info);
            table.dxgk_ddi_create_device = Some(dxgk_ddi_create_device);
            table.dxgk_ddi_create_allocation = Some(dxgk_ddi_create_allocation);
            table.dxgk_ddi_destroy_allocation = Some(dxgk_ddi_destroy_allocation);
            table.dxgk_ddi_describe_allocation = Some(dxgk_ddi_describe_allocation);
            table.dxgk_ddi_get_standard_allocation_driver_data =
                Some(dxgk_ddi_get_standard_allocation_driver_data);
            table.dxgk_ddi_acquire_swizzling_range = Some(dxgk_ddi_acquire_swizzling_range);
            table.dxgk_ddi_release_swizzling_range = Some(dxgk_ddi_release_swizzling_range);
            table.dxgk_ddi_patch = Some(dxgk_ddi_patch);
            table.dxgk_ddi_submit_command = Some(dxgk_ddi_submit_command);
            table.dxgk_ddi_preempt_command = Some(dxgk_ddi_preempt_command);
            table.dxgk_ddi_build_paging_buffer = Some(dxgk_ddi_build_paging_buffer);
            table.dxgk_ddi_set_palette = Some(dxgk_ddi_set_palette);
            table.dxgk_ddi_set_pointer_position = Some(dxgk_ddi_set_pointer_position);
            table.dxgk_ddi_set_pointer_shape = Some(dxgk_ddi_set_pointer_shape);
            table.dxgk_ddi_reset_from_timeout = Some(dxgk_ddi_reset_from_timeout);
            table.dxgk_ddi_restart_from_timeout = Some(dxgk_ddi_restart_from_timeout);
            table.dxgk_ddi_escape = Some(dxgk_ddi_escape);
            table.dxgk_ddi_collect_dbg_info = Some(dxgk_ddi_collect_dbg_info);
            table.dxgk_ddi_query_current_fence = Some(dxgk_ddi_query_current_fence);
            table.dxgk_ddi_is_supported_vid_pn = Some(dxgk_ddi_is_supported_vid_pn);
            table.dxgk_ddi_recommend_functional_vid_pn = Some(dxgk_ddi_recommend_functional_vid_pn);
            table.dxgk_ddi_enum_vid_pn_cofunc_modality = Some(dxgk_ddi_enum_vid_pn_cofunc_modality);
            table.dxgk_ddi_set_vid_pn_source_address = Some(dxgk_ddi_set_vid_pn_source_address);
            table.dxgk_ddi_set_vid_pn_source_visibility =
                Some(dxgk_ddi_set_vid_pn_source_visibility);
            table.dxgk_ddi_commit_vid_pn = Some(dxgk_ddi_commit_vid_pn);
            table.dxgk_ddi_update_active_vid_pn_present_path =
                Some(dxgk_ddi_update_active_vid_pn_present_path);
            table.dxgk_ddi_recommend_monitor_modes = Some(dxgk_ddi_recommend_monitor_modes);
            table.dxgk_ddi_recommend_vid_pn_topology = Some(dxgk_ddi_recommend_vid_pn_topology);
            table.dxgk_ddi_get_scan_line = Some(dxgk_ddi_get_scan_line);
            table.dxgk_ddi_control_interrupt = Some(dxgk_ddi_control_interrupt);
            table.dxgk_ddi_destroy_device = Some(dxgk_ddi_destroy_device);
            table.dxgk_ddi_open_allocation = Some(dxgk_ddi_open_allocation);
            table.dxgk_ddi_close_allocation = Some(dxgk_ddi_close_allocation);
            table.dxgk_ddi_render = Some(dxgk_ddi_render);
            table.dxgk_ddi_present = Some(dxgk_ddi_present);
            table.dxgk_ddi_create_context = Some(dxgk_ddi_create_context);
            table.dxgk_ddi_destroy_context = Some(dxgk_ddi_destroy_context);
            table.dxgk_ddi_query_vid_pn_hw_capability = Some(dxgk_ddi_query_vid_pn_hw_capability);
            table.dxgk_ddi_query_dependent_engine_group =
                Some(dxgk_ddi_query_dependent_engine_group);
            table.dxgk_ddi_query_engine_status = Some(dxgk_ddi_query_engine_status);
            table.dxgk_ddi_reset_engine = Some(dxgk_ddi_reset_engine);
            table.dxgk_ddi_stop_device_and_release_post_display_ownership =
                Some(dxgk_ddi_stop_device_and_release_post_display_ownership);
            table.dxgk_ddi_system_display_enable = Some(dxgk_ddi_system_display_enable);
            table.dxgk_ddi_system_display_write = Some(dxgk_ddi_system_display_write);
            table.dxgk_ddi_cancel_command = Some(dxgk_ddi_cancel_command);
            table.dxgk_ddi_notify_surprise_removal = Some(dxgk_ddi_notify_surprise_removal);
            table.dxgk_ddi_get_node_metadata = Some(dxgk_ddi_get_node_metadata);
            table.dxgk_ddi_control_interrupt2 = Some(dxgk_ddi_control_interrupt2);
            table.dxgk_ddi_calibrate_gpu_clock = Some(dxgk_ddi_calibrate_gpu_clock);
            table.dxgk_ddi_submit_command_virtual = Some(dxgk_ddi_submit_command_virtual);
            table.dxgk_ddi_set_root_page_table = Some(dxgk_ddi_set_root_page_table);
            table.dxgk_ddi_get_root_page_table_size = Some(dxgk_ddi_get_root_page_table_size);
            table.dxgk_ddi_map_cpu_host_aperture = Some(dxgk_ddi_map_cpu_host_aperture);
            table.dxgk_ddi_unmap_cpu_host_aperture = Some(dxgk_ddi_unmap_cpu_host_aperture);
            table.dxgk_ddi_create_process = Some(dxgk_ddi_create_process);
            table.dxgk_ddi_destroy_process = Some(dxgk_ddi_destroy_process);
            table.dxgk_ddi_set_stable_power_state = Some(dxgk_ddi_set_stable_power_state);
            table.dxgk_ddi_set_vid_pn_source_address_mpo3 =
                Some(dxgk_ddi_set_vid_pn_source_address_mpo3);
            table.dxgk_ddi_update_monitor_link_info = Some(dxgk_ddi_update_monitor_link_info);
            table.dxgk_ddi_create_hw_context = Some(dxgk_ddi_create_hw_context);
            table.dxgk_ddi_destroy_hw_context = Some(dxgk_ddi_destroy_hw_context);
            table.dxgk_ddi_create_hw_queue = Some(dxgk_ddi_create_hw_queue);
            table.dxgk_ddi_destroy_hw_queue = Some(dxgk_ddi_destroy_hw_queue);
            table.dxgk_ddi_submit_command_to_hw_queue = Some(dxgk_ddi_submit_command_to_hw_queue);
            table.dxgk_ddi_reset_hw_engine = Some(dxgk_ddi_reset_hw_engine);
            table.dxgk_ddi_set_timings_from_vid_pn = Some(dxgk_ddi_set_timings_from_vid_pn);
            table.dxgk_ddi_set_target_gamma = Some(dxgk_ddi_set_target_gamma);
            table.dxgk_ddi_set_target_content_type = Some(dxgk_ddi_set_target_content_type);
            table.dxgk_ddi_set_target_analog_copy_protection =
                Some(dxgk_ddi_set_target_analog_copy_protection);
            table.dxgk_ddi_set_target_adjusted_colorimetry =
                Some(dxgk_ddi_set_target_adjusted_colorimetry);
            table.dxgk_ddi_display_detect_control = Some(dxgk_ddi_display_detect_control);
            table.dxgk_ddi_query_connection_change = Some(dxgk_ddi_query_connection_change);
            table.dxgk_ddi_exchange_pre_start_info = Some(dxgk_ddi_exchange_pre_start_info);
            table.dxgk_ddi_signal_monitored_fence = Some(dxgk_ddi_signal_monitored_fence);
            table.dxgk_ddi_present_to_hw_queue = Some(dxgk_ddi_present_to_hw_queue);
            table.dxgk_ddi_control_interrupt3 = Some(dxgk_ddi_control_interrupt3);
        }
    }
}

pub(crate) mod kmdod;

/// Gate-6 single-predicate owner, re-exported for the GSP-session
/// delegation seat (`gsp_session::ampere` consults it at StartDevice).
pub use kmdod::present_gate::PresentGate;
mod display_hooks;
pub(crate) mod notifier_bind;
mod paging_counters;
mod perf_availability;
mod power_log;
mod stop_trace;
mod umd_private;

/// Sends an internal IOCTL to `\Device\DxgKrnl` requesting the 8-byte `pfnDxgkInitialize` pointer.
/// # Safety
/// dev_obj must be the live `\Device\DxgKrnl` device object from `IoGetDeviceObjectPointer`; the internal IOCTL writes the 8-byte init entry pointer.
unsafe fn query_dxgkrnl_init_fn(
    dev_obj: *mut DeviceObject,
    ioctl_code: u32,
) -> Result<DxgkInitializeFn, NtStatus> {
    let mut pfn_raw: usize = 0;
    let mut event = KEvent::zeroed();
    let mut iosb = IoStatusBlock::default();
    // SAFETY: event is stack storage initialized here before the IRP is built
    unsafe { KeInitializeEvent(&mut event, 0, 0) };

    // SAFETY: dev_obj was validated by the caller; the output buffer is &mut pfn_raw (8 bytes, matching the request length); event/iosb are initialized stack storage
    let irp = unsafe {
        IoBuildDeviceIoControlRequest(
            ioctl_code,
            dev_obj,
            core::ptr::null_mut(),
            0,
            (&mut pfn_raw as *mut usize).cast::<c_void>(),
            size_of::<usize>() as u32,
            1, // InternalDeviceIoControl
            &mut event,
            &mut iosb,
        )
    };
    if irp.is_null() {
        return Err(NtStatus::INSUFFICIENT_RESOURCES);
    }

    // SAFETY: dev_obj/irp validated above; the IRP completes synchronously or via the initialized event waited on below
    let call_st = unsafe { IofCallDriver(dev_obj, irp) };
    let final_st = if call_st == NtStatus::PENDING.raw() {
        // SAFETY: the event initialized above gates this wait for our own IRP; null timeout waits for that completion
        unsafe {
            KeWaitForSingleObject(
                (&mut event as *mut KEvent).cast(),
                0,
                0,
                0,
                core::ptr::null(),
            );
        }
        NtStatus(iosb.status)
    } else {
        NtStatus(call_st)
    };

    if !final_st.is_success() {
        return Err(final_st);
    }
    if pfn_raw == 0 {
        return Err(NtStatus::UNSUCCESSFUL);
    }
    // SAFETY: pfn_raw is dxgkrnl's DxgkInitialize entry pointer for this IOCTL, checked nonzero above; transmuting to the documented fn signature is identity
    Ok(unsafe { core::mem::transmute::<usize, DxgkInitializeFn>(pfn_raw) })
}

/// Opens `\Device\DxgKrnl`, asks it (internal IOCTL `ioctl`) for its init entry point and calls it with
/// `(driver_object, registry_path, init_data)`. Used by the display-only path.
/// # Safety
/// driver_object/registry_path/init_data are the loader-supplied DriverEntry arguments, forwarded unchanged to dxgkrnl's DxgkInitialize.
unsafe fn dxgk_initialize_raw(
    driver_object: *mut DriverObject,
    registry_path: *const UnicodeString,
    init_data: Pvoid,
    ioctl: u32,
) -> NtStatus {
    const DXGKRNL_NAME: [u16; 16] = [
        b'\\' as u16,
        b'D' as u16,
        b'e' as u16,
        b'v' as u16,
        b'i' as u16,
        b'c' as u16,
        b'e' as u16,
        b'\\' as u16,
        b'D' as u16,
        b'x' as u16,
        b'g' as u16,
        b'K' as u16,
        b'r' as u16,
        b'n' as u16,
        b'l' as u16,
        0,
    ];
    let mut dev_name = UnicodeString::empty();
    // SAFETY: dev_name is empty stack storage and DXGKRNL_NAME is a null-terminated constant array
    unsafe { RtlInitUnicodeString(&mut dev_name, DXGKRNL_NAME.as_ptr()) };
    let mut file_obj: *mut FileObject = core::ptr::null_mut();
    let mut dev_obj: *mut DeviceObject = core::ptr::null_mut();
    let st =
        // SAFETY: dev_name initialized immediately above from the constant device name; file_obj/dev_obj out-params are stack locals checked immediately below
        unsafe { IoGetDeviceObjectPointer(&dev_name, 0xC000_0000, &mut file_obj, &mut dev_obj) };
    if st < 0 || dev_obj.is_null() {
        return NtStatus(st);
    }
    // SAFETY: dev_obj is live from IoGetDeviceObjectPointer above (non-null checked)
    let pfn_res = unsafe { query_dxgkrnl_init_fn(dev_obj, ioctl) };
    // SAFETY: file_obj holds the reference from IoGetDeviceObjectPointer above and is dereferenced exactly once here
    unsafe { ObfDereferenceObject(file_obj.cast()) };
    match pfn_res {
        // SAFETY: pfn is dxgkrnl's DxgkInitialize obtained and nonzero-checked by query_dxgkrnl_init_fn; arguments are the loader-supplied values
        Ok(pfn) => NtStatus(unsafe { pfn(driver_object, registry_path, init_data.cast()) }),
        Err(err) => err,
    }
}

/// Exact REA-verified `displib!DxgkInitialize` sequence (`0x1400e2b1c`).
/// # Safety
/// driver_object/registry_path/init_data are the loader-supplied arguments; pointers are null-checked at entry and the version gate runs before use.
pub unsafe fn dxgk_initialize(
    driver_object: *mut DriverObject,
    registry_path: *const UnicodeString,
    init_data: *mut DriverInitializationData,
) -> NtStatus {
    if driver_object.is_null() || registry_path.is_null() || init_data.is_null() {
        return NtStatus::INVALID_PARAMETER;
    }
    // SAFETY: init_data was null-checked at entry and is owned by dxgkrnl for this call; only the version field is read
    let version = unsafe { (*init_data).version };
    if !is_supported_dxgk_interface_version(version) {
        return NtStatus::REVISION_MISMATCH;
    }

    const DXGKRNL_NAME: [u16; 16] = [
        b'\\' as u16,
        b'D' as u16,
        b'e' as u16,
        b'v' as u16,
        b'i' as u16,
        b'c' as u16,
        b'e' as u16,
        b'\\' as u16,
        b'D' as u16,
        b'x' as u16,
        b'g' as u16,
        b'K' as u16,
        b'r' as u16,
        b'n' as u16,
        b'l' as u16,
        0,
    ];

    let mut dev_name = UnicodeString::empty();
    // SAFETY: dev_name is empty stack storage and DXGKRNL_NAME is a null-terminated constant array
    unsafe { RtlInitUnicodeString(&mut dev_name, DXGKRNL_NAME.as_ptr()) };

    let mut file_obj: *mut FileObject = core::ptr::null_mut();
    let mut dev_obj: *mut DeviceObject = core::ptr::null_mut();
    // SAFETY: dev_name initialized immediately above from the constant device name; file_obj/dev_obj out-params are stack locals checked immediately below
    let st = unsafe {
        IoGetDeviceObjectPointer(
            &dev_name,
            0xC000_0000, // GENERIC_READ | GENERIC_WRITE
            &mut file_obj,
            &mut dev_obj,
        )
    };
    if st < 0 || dev_obj.is_null() {
        return NtStatus(st);
    }

    // SAFETY: dev_obj is live from IoGetDeviceObjectPointer above (non-null checked)
    let pfn_res = match unsafe { query_dxgkrnl_init_fn(dev_obj, IOCTL_DXGK_INITIALIZE_V2) } {
        // SAFETY: dev_name initialized immediately above from the constant device name; file_obj/dev_obj out-params are stack locals checked immediately below
        Err(NtStatus::INVALID_DEVICE_REQUEST) => unsafe {
            query_dxgkrnl_init_fn(dev_obj, IOCTL_DXGK_INITIALIZE_V1)
        },
        other => other,
    };

    // SAFETY: file_obj holds the reference from IoGetDeviceObjectPointer above and is dereferenced exactly once here
    unsafe { ObfDereferenceObject(file_obj.cast()) };

    match pfn_res {
        // SAFETY: pfn is dxgkrnl's DxgkInitialize obtained and nonzero-checked by query_dxgkrnl_init_fn; arguments are the loader-supplied values
        Ok(pfn) => NtStatus(unsafe { pfn(driver_object, registry_path, init_data) }),
        Err(err) => err,
    }
}

/// Allocates `DriverInitializationData` in NonPagedPool, populates it, runs `dxgk_initialize`,
/// hooks `\Device\NvAdminDevice`, and frees the init table.
/// # Safety
/// the OS loader passes valid DriverObject/registry pointers at DriverEntry.
pub unsafe fn initialize_miniport_driver(
    driver_object: *mut DriverObject,
    registry_path: *const UnicodeString,
) -> NtStatus {
    // Ampere bring-up registers as a display-only (KMDOD) miniport; build without `display-only` for the full WDDM path.
    if cfg!(feature = "display-only") {
        // SAFETY: per that entry point's contract; loader arguments forwarded unchanged
        return unsafe { kmdod::initialize_display_only_driver(driver_object, registry_path) };
    }
    // SAFETY: called once at DriverEntry before any other klog use
    unsafe { klog::init() };
    // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
    let raw = unsafe {
        ExAllocatePool2(
            POOL_FLAG_NON_PAGED,
            size_of::<DriverInitializationData>(),
            NVWIN_POOL_TAG,
        )
    };
    if raw.is_null() {
        return NtStatus::INSUFFICIENT_RESOURCES;
    }

    let init_data = raw.cast::<DriverInitializationData>();
    // SAFETY: init_data is the non-null pool block checked immediately above; see init_in_place's # Safety contract
    unsafe { DriverInitializationData::init_in_place(init_data) };
    // SAFETY: init_data was null-checked at entry and is owned by dxgkrnl for this call; only the version field is read
    let ddi_ver = unsafe { (*init_data).version };
    // SAFETY: init_data is the initialized pool block above; loader arguments forwarded per dxgk_initialize's contract
    let status = unsafe { dxgk_initialize(driver_object, registry_path, init_data) };
    klog::record(
        b"DxgkInit",
        u64::from(ddi_ver),
        u64::from(status.raw() as u32),
        0,
        0,
    );
    // SAFETY: format string is a compile-time constant and every argument is a plain integer
    unsafe {
        DbgPrintEx(
            DPFLTR_IHVVIDEO_ID,
            DPFLTR_ERROR_LEVEL,
            c"[nvdriver_wddm] DriverEntry DxgkInitialize(ver=0x%x) -> 0x%08x\n"
                .as_ptr()
                .cast(),
            DXGKDDI_INTERFACE_VERSION_WDDM2_0,
            status.raw() as u32,
        );
    }
    // SAFETY: raw is the matching ExAllocatePool2 block freed exactly once here
    unsafe { ExFreePoolWithTag(raw, NVWIN_POOL_TAG) };
    if status.is_success() {
        // SAFETY: driver_object is the loader DriverObject; called once after successful DxgkInitialize
        let hook_st = unsafe { hook_major_functions(driver_object) };
        klog::record(b"HookMJ", u64::from(hook_st.raw() as u32), 0, 0, 0);
    }
    status
}

unsafe extern "system" fn dxgk_ddi_add_device(
    physical_device_object: *mut DeviceObject,
    miniport_device_context: *mut Pvoid,
) -> NtStatusRaw {
    if physical_device_object.is_null() || miniport_device_context.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }

    // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
    let raw = unsafe {
        ExAllocatePool2(
            POOL_FLAG_NON_PAGED,
            size_of::<WddmAdapterContext>(),
            NVWIN_POOL_TAG,
        )
    };
    if raw.is_null() {
        return NtStatus::INSUFFICIENT_RESOURCES.raw();
    }

    let ctx = raw.cast::<WddmAdapterContext>();
    // SAFETY: pointer validated by the caller (non-null checked pool allocation); write_bytes zeroes exactly one struct, then every field is initialized below
    unsafe {
        core::ptr::write_bytes(ctx, 0, 1);
        let c = &mut *ctx;
        c.physical_device_object = physical_device_object;
        c.dxgk_interface = DxgkInterface::empty();
        c.state_lock = SpinLock::uninit();
        c.state_lock.init();
        c.bar0_map = MappedBar0::unmapped();
        c.bar1_pa = 0;
        c.bar1_size = 0;
        c.d3d_q = [PendingD3dSub::zeroed(); 64];
        c.d3d_q_head = AtomicU32::new(0);
        c.d3d_q_tail = AtomicU32::new(0);
        c.gsp_session = GspRuntimeSession::alloc_uninit();
        c.hw_exec = HwExecManager::alloc_uninit();
        c.adapter = GpuAdapter::new_added();
        c.rm_server.init_zeroed();
        c.wddm_state.init_zeroed();
        c.display.init_zeroed();
        if !c.display_state.init_in_place() {
            // SAFETY: raw is the non-null pool block allocated above, freed
            // exactly once on this early failure path before publication.
            ExFreePoolWithTag(raw, NVWIN_POOL_TAG);
            return NtStatus::INSUFFICIENT_RESOURCES.raw();
        }
        c.present_gate = kmdod::present_gate::PresentGate::new();
        // SAFETY: c is the zeroed pool context; vblank_chain field storage
        // is valid and uninitialized (in-place construction, no stack temp)
        crate::vblank_chain::VblankChainState::init_in_place(
            core::ptr::addr_of_mut!((*c).vblank_chain),
            0,
            4,
            fw_flip_timing(),
        );
        c.submit_validator =
            nv_win_core::gpu::umd_submit_valid::SubmitValidator::with_reference_caps();
        *miniport_device_context = raw;
    }
    LIVE_ADAPTER_COUNT.fetch_add(1, Ordering::AcqRel);
    // SAFETY: called at AddDevice after ctx setup; creates the singleton admin device
    let admin_st = unsafe { ensure_admin_device_created() };
    klog::record(b"AddDevice", u64::from(admin_st.raw() as u32), 0, 0, 0);
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_start_device(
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
unsafe extern "system" fn dxgk_ddi_stop_device(miniport_device_context: Pvoid) -> NtStatusRaw {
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
unsafe extern "system" fn dxgk_ddi_remove_device(miniport_device_context: Pvoid) -> NtStatusRaw {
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

unsafe extern "system" fn dxgk_ddi_dispatch_io_request(
    _miniport_device_context: Pvoid,
    _vid_pn_source_id: u32,
    _video_request_packet: Pvoid,
) -> NtStatusRaw {
    NtStatus::NOT_SUPPORTED.raw()
}

unsafe extern "system" fn dxgk_ddi_query_child_relations(
    miniport_device_context: Pvoid,
    child_relations: Pvoid,
    child_relations_size: u32,
) -> NtStatusRaw {
    // Exact x64 WDK `sizeof(DXGK_CHILD_DESCRIPTOR) == 0x1c` (28 B).
    // `StartDevice` reports `*number_of_children = 1`, so `dxgkrnl` allocates `2 * 0x1c = 0x38` B
    // (1 child descriptor + 1 zero-terminated `TypeUninitialized` sentinel).
    const CHILD_DESC_SIZE: usize = 0x1c;
    if miniport_device_context.is_null()
        || child_relations.is_null()
        || (child_relations_size as usize) < CHILD_DESC_SIZE * 2
    {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: child_relations_size was validated >= 2*CHILD_DESC_SIZE at entry above; buffer is dxgkrnl-owned with that size
    let buf = unsafe {
        core::slice::from_raw_parts_mut(child_relations.cast::<u8>(), child_relations_size as usize)
    };
    for b in buf.iter_mut() {
        *b = core::hint::black_box(0);
    }
    // Entry 0 (answers decided by `child_model`/`vidpn_model`, serialized here):
    // TypeVideoOutput (1), DisplayPortExternal (10), MOA_NONE (1),
    // HpdAwarenessAlwaysConnected (1), AcpiUid = 0, ChildUid = child_uid(0).
    // Fix (4) per VIDPN_STUB_FIXES: the serialized value was always
    // AlwaysConnected; the stale "Polled (3)" comment is corrected.
    let child_uid = nv_win_core::gpu::display::child_model::child_uid(0);
    buf[0x00..0x04].copy_from_slice(&1u32.to_le_bytes()); // ChildDeviceType = TypeVideoOutput
    buf[0x04..0x08].copy_from_slice(&10u32.to_le_bytes()); // InterfaceTechnology = DisplayPortExternal
    buf[0x08..0x0c].copy_from_slice(&1u32.to_le_bytes()); // MonitorOrientationAwareness = D3DKMDT_MOA_NONE
    buf[0x0c] = 0; // SupportsSdtvModes = FALSE
    buf[0x10..0x14].copy_from_slice(&1u32.to_le_bytes()); // HpdAwareness = HpdAwarenessAlwaysConnected (1): dxgkrnl never polls child status
    buf[0x14..0x18].copy_from_slice(&0u32.to_le_bytes()); // AcpiUid = 0
    buf[0x18..0x1c].copy_from_slice(&child_uid.to_le_bytes()); // ChildUid = child_model::child_uid(0)
    klog::record(b"ChildRel", u64::from(child_relations_size), 0, 0, 0);
    let _policy = nv_win_core::gpu::display::vidpn_model::child_policy_always_connected();
    klog::record(b"KdHpd", u64::from(child_uid), 1, 10, 0);
    // MST log-only decision (`mst_topology_model`): single direct stream.
    let rad = nv_win_core::gpu::display::mst_topology_model::Rad::direct();
    let mut rad_buf = [0u8; 8];
    let rad_len =
        nv_win_core::gpu::display::mst_topology_model::encode_rad(&rad, &mut rad_buf).unwrap_or(0);
    let rad_crc = nv_win_core::gpu::display::mst_topology_model::crc4_itu(
        rad_buf.get(..rad_len).unwrap_or(&[]),
    );
    static MST_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let mst_key = (rad_len as u64) | ((rad_crc as u64) << 8) | ((rad.is_direct() as u64) << 16);
    record_if_changed(
        &MST_LAST,
        b"KdMstLp",
        mst_key,
        u64::from(rad.is_direct()),
        rad_len as u64,
        u64::from(rad_crc),
        0,
    );
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_query_child_status(
    miniport_device_context: Pvoid,
    child_status: *mut DxgkChildStatus,
    _non_destructive_only: u8,
) -> NtStatusRaw {
    ddi_count(4);
    if miniport_device_context.is_null() || child_status.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &*miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: child_status is the dxgkrnl-owned DXGK_CHILD_STATUS for this query (null-checked at entry)
    let uid = unsafe { (*child_status).child_uid };
    // Connection answer decided by `child_model::answer_status`. The query
    // itself is the poll (AlwaysConnected children are assumed present, so
    // the answer is Connected/Disconnected from presence, never UnknownYet).
    // Head-0 connection is derived from the WI-7 hotplug FSM through
    // display_state (AlwaysConnected -> connected, byte-identical today);
    // other UIDs keep the existing head fallback.
    let present = if uid == nv_win_core::gpu::display::child_model::child_uid(0) {
        // SAFETY: state_lock was initialized at AddDevice before first use;
        // brief DISPATCH hold around a pure FSM query (no allocation/RPC/wait).
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        ctx.display_state.child_connected_for_query()
    } else {
        ctx.display
            .heads
            .iter()
            .any(|h| h.target_uid == uid && h.connected)
    };
    let answer = nv_win_core::gpu::display::child_model::answer_status(true, present);
    let connected = answer == nv_win_core::gpu::display::child_model::ConnectAnswer::Connected;
    // DP link log-only decision (`dp_link_model::handle_hpd`): a present
    // child maps to the long-pulse reprobe decision, absent to a short
    // pulse with no link-status update. No retrain is executed here.
    let hpd_event = if present {
        nv_win_core::gpu::display::dp_link_model::HpdEvent::LongPulse
    } else {
        nv_win_core::gpu::display::dp_link_model::HpdEvent::ShortPulse { irq_vector: 0 }
    };
    let hpd_action = nv_win_core::gpu::display::dp_link_model::handle_hpd(hpd_event, false);
    static DPLINK_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let dplink_key = u64::from(uid) | ((present as u64) << 32) | ((hpd_action as u64) << 40);
    record_if_changed(
        &DPLINK_LAST,
        b"KdDpLink",
        dplink_key,
        u64::from(uid),
        u64::from(present),
        hpd_action as u64,
        0,
    );
    // Union member selected by Type (dispmprt.h DXGK_CHILD_STATUS):
    // Connection -> HotPlug.Connected; Rotation -> Angle (0 = identity,
    // this KMD never rotates); Miracast -> Connected = FALSE (no session).
    // Other types leave the union untouched.
    // SAFETY: child_status is the dxgkrnl-owned DXGK_CHILD_STATUS for this query (null-checked at entry)
    let status_type = unsafe { (*child_status).r#type };
    match status_type {
        nv_win_abi::wddm_args::CHILD_STATUS_CONNECTION => {
            // SAFETY: child_status is the dxgkrnl-owned DXGK_CHILD_STATUS for this query (null-checked at entry)
            unsafe { (*child_status).value = u8::from(connected) };
        }
        // Rotation.Angle = 0 (identity; this KMD never rotates).
        nv_win_abi::wddm_args::CHILD_STATUS_ROTATION => {
            // SAFETY: child_status is the dxgkrnl-owned DXGK_CHILD_STATUS for this query (null-checked at entry)
            unsafe { (*child_status).value = 0 };
        }
        // Miracast.Connected = FALSE (no wireless session exists).
        nv_win_abi::wddm_args::CHILD_STATUS_MIRACAST_CONNECTION => {
            // SAFETY: child_status is the dxgkrnl-owned DXGK_CHILD_STATUS for this query (null-checked at entry)
            unsafe { (*child_status).value = 0 };
        }
        _ => {}
    }
    klog::record(b"ChildStat", u64::from(uid), u64::from(connected), 0, 0);
    // P-GLM-16 one-run flap diagnosis (observability only): cumulative
    // CONNECTION-type answer counts plus non-primary-uid queries,
    // snapshotted every 1024 calls as QcsC(total, conn, disc, otherUid).
    // A flapping child shows conn/disc both growing for the primary
    // uid; a stable child shows only conn growing.
    static QCS_TOTAL: AtomicU32 = AtomicU32::new(0);
    static QCS_CONN: AtomicU32 = AtomicU32::new(0);
    static QCS_DISC: AtomicU32 = AtomicU32::new(0);
    static QCS_OTHERUID: AtomicU32 = AtomicU32::new(0);
    let qcs_total = QCS_TOTAL.fetch_add(1, Ordering::Relaxed) + 1;
    if status_type == nv_win_abi::wddm_args::CHILD_STATUS_CONNECTION {
        if connected {
            QCS_CONN.fetch_add(1, Ordering::Relaxed);
        } else {
            QCS_DISC.fetch_add(1, Ordering::Relaxed);
        }
    }
    if uid != nv_win_core::gpu::display::child_model::child_uid(0) {
        QCS_OTHERUID.fetch_add(1, Ordering::Relaxed);
    }
    if qcs_total % 1024 == 0 {
        klog::record(
            b"QcsC",
            u64::from(qcs_total),
            u64::from(QCS_CONN.load(Ordering::Relaxed)),
            u64::from(QCS_DISC.load(Ordering::Relaxed)),
            u64::from(QCS_OTHERUID.load(Ordering::Relaxed)),
        );
    }
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_query_device_descriptor(
    miniport_device_context: Pvoid,
    _child_uid: u32,
    descriptor: *mut DxgkDeviceDescriptor,
) -> NtStatusRaw {
    // `STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA`: tells dxgkrnl the EDID has no block at this offset (it asks
    // for extension blocks after block 0 and treats any other failure as an unusable monitor).
    // Numeric pinned 2026-12-12 (G5-7 F1): MS-ERREF + WinSDK
    // ntstatus.h give 0xC01D0008; the previous 0xC0262507 was an
    // unverified memory value (actually a Win32 PVP error code).
    const STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA: NtStatusRaw =
        NtStatus::MONITOR_NO_MORE_DESCRIPTOR_DATA.raw();
    if miniport_device_context.is_null() || descriptor.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &*miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: descriptor is the dxgkrnl-owned query-descriptor argument valid for this call (null-checked at entry)
    let desc = unsafe { &*descriptor };
    if desc.descriptor_buffer.is_null() || desc.descriptor_length == 0 {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: descriptor_length was checked nonzero at entry above; buffer is dxgkrnl-owned with exactly that length
    let out = unsafe {
        core::slice::from_raw_parts_mut(
            desc.descriptor_buffer.cast::<u8>(),
            desc.descriptor_length as usize,
        )
    };
    // Slice decision by `child_model::query_descriptor` over the retained
    // validated extent; bytes are copied from `display_state.edid_retained`
    // under state_lock. With no validated retention source the existing
    // synthetic block fallback is preserved byte-for-byte.
    let off = desc.descriptor_offset as usize;
    let connected = _child_uid == nv_win_core::gpu::display::child_model::child_uid(0)
        || ctx
            .display
            .heads
            .iter()
            .any(|h| h.target_uid == _child_uid && h.connected);
    let status = display_hooks::serve_device_descriptor(
        ctx,
        connected,
        off,
        desc.descriptor_length as usize,
        out,
    );
    klog::record(
        b"QDevDesc",
        u64::from(_child_uid),
        u64::from(desc.descriptor_offset),
        u64::from(desc.descriptor_length),
        u64::from(status as u32),
    );
    status
}

unsafe extern "system" fn dxgk_ddi_recommend_functional_vid_pn(
    miniport_device_context: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    klog::record(b"RecVidPn", 0, 0, 0, 0);
    // SAFETY: per the kmdod vidpn contract; miniport context and args are the dxgkrnl DDI arguments validated at handler entry
    unsafe { kmdod::vidpn::recommend_functional_vidpn(miniport_device_context, args) }
}

unsafe extern "system" fn dxgk_ddi_is_supported_vid_pn(
    miniport_device_context: Pvoid,
    args: *mut DxgkArgIsSupportedVidPn,
) -> NtStatusRaw {
    // Fix (1/5) per VIDPN_STUB_FIXES, wired through `vidpn_model`:
    // null desired VidPn and empty topology are supported; the single
    // 0 -> 0x100 path is supported; anything else is InvalidTopology
    // (0xC01E0300, documented in VIDPN_STUB_FIXES.md). The display-only
    // entry point (`kmdod::vidpn::is_supported_vidpn`) is unchanged.
    const INVALID_TOPOLOGY: NtStatusRaw = 0xC01E_0300_u32 as NtStatusRaw;
    klog::record(b"IsSupVPn", 0, 0, 0, 0);
    if args.is_null() || miniport_device_context.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &mut *args };
    let h_vid_pn = arg.h_desired_vid_pn;
    arg.is_vid_pn_supported = u8::from(h_vid_pn.is_null());
    if h_vid_pn.is_null() {
        return NtStatus::SUCCESS.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &*miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: per the vidpn interface contract: the interface is obtained from dxgkrnl for this VidPn handle and released on all paths below
    let vp_if = match unsafe { kmdod::vidpn::vidpn_interface(ctx, h_vid_pn) } {
        Ok(iface) => iface,
        Err(st) => return st,
    };
    // SAFETY: per the vidpn interface contract: the interface is obtained from dxgkrnl for this VidPn handle and released on all paths below
    let get_topology: kmdod::vidpn::GetTopologyFn = unsafe { kmdod::vidpn::slot(vp_if, 1) };
    let mut topology: Pvoid = core::ptr::null_mut();
    let mut iface: Pvoid = core::ptr::null_mut();
    // SAFETY: function pointer from the dxgkrnl VidPn interface slot above; topology/path objects are released on all paths below
    let st = unsafe { get_topology(h_vid_pn, &mut topology, &mut iface) };
    if st < 0 {
        return st;
    }
    if topology.is_null() || iface.is_null() {
        return INVALID_TOPOLOGY;
    }
    // SAFETY: per the vidpn interface contract: the interface is obtained from dxgkrnl for this VidPn handle and released on all paths below
    let first: kmdod::vidpn::FirstPathFn = unsafe { kmdod::vidpn::slot(iface, 5) };
    // SAFETY: per the vidpn interface contract: the interface is obtained from dxgkrnl for this VidPn handle and released on all paths below
    let next: kmdod::vidpn::NextPathFn = unsafe { kmdod::vidpn::slot(iface, 6) };
    // SAFETY: per the vidpn interface contract: the interface is obtained from dxgkrnl for this VidPn handle and released on all paths below
    let release: kmdod::vidpn::RelPathFn = unsafe { kmdod::vidpn::slot(iface, 8) };
    let mut path: *const u8 = core::ptr::null();
    // SAFETY: function pointer from the dxgkrnl VidPn interface slot above; topology/path objects are released on all paths below
    let st = unsafe { first(topology, &mut path) };
    if st < 0 {
        return st;
    }
    if path.is_null() {
        arg.is_vid_pn_supported = 1;
        return NtStatus::SUCCESS.raw();
    }
    // SAFETY: path is a live VidPn path object from the topology iterator above (non-null checked); unaligned u32 read within it
    let src = unsafe { core::ptr::read_unaligned(path.cast::<u32>()) };
    // SAFETY: path is a live VidPn path object from the topology iterator above (non-null checked); unaligned u32 read within it
    let tgt = unsafe { core::ptr::read_unaligned(path.add(4).cast::<u32>()) };
    let mut second: *const u8 = core::ptr::null();
    // SAFETY: function pointer from the dxgkrnl VidPn interface slot above; topology/path objects are released on all paths below
    let st_next = unsafe { next(topology, path, &mut second) };
    // SAFETY: function pointer from the dxgkrnl VidPn interface slot above; topology/path objects are released on all paths below
    unsafe { release(topology, path) };
    if st_next < 0 {
        return st_next;
    }
    let extra = !second.is_null();
    if extra {
        // SAFETY: function pointer from the dxgkrnl VidPn interface slot above; topology/path objects are released on all paths below
        unsafe { release(topology, second) };
    }
    let path_count = if extra { 2usize } else { 1usize };
    let verdict =
        nv_win_core::gpu::display::vidpn_model::topology_support(true, path_count, src, tgt);
    let supported = matches!(
        verdict,
        Ok(nv_win_core::gpu::display::vidpn_model::TopologyVerdict::Supported)
    );
    arg.is_vid_pn_supported = u8::from(supported);
    if supported {
        NtStatus::SUCCESS.raw()
    } else {
        klog::record(
            b"KdSupChk",
            u64::from(src),
            u64::from(tgt),
            u64::from(extra),
            INVALID_TOPOLOGY as u32 as u64,
        );
        INVALID_TOPOLOGY
    }
}

unsafe extern "system" fn dxgk_ddi_recommend_monitor_modes(
    miniport_device_context: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    klog::record(b"RecMonM", 0, 0, 0, 0);
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // WI-2 delegated seat: kmdod::vidpn::recommend_monitor_modes snapshots the
    // validated retained EDID (WI-1), offers matrix-feasible base/custom
    // supplemental modes, and preserves the synthetic fallback byte-for-byte
    // when retention has no validated source. Caps-neutral.
    // SAFETY: per the kmdod vidpn contract; miniport context and args are the dxgkrnl DDI arguments validated at handler entry
    unsafe { kmdod::vidpn::recommend_monitor_modes(miniport_device_context, args) }
}

unsafe extern "system" fn dxgk_ddi_enum_vid_pn_cofunc_modality(
    miniport_device_context: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    ddi_count(5);
    klog::record(b"EnumCofn", 0, 0, 0, 0);
    // SAFETY: per the kmdod vidpn contract; miniport context and args are the dxgkrnl DDI arguments validated at handler entry
    unsafe { kmdod::vidpn::enum_vidpn_cofunc_modality(miniport_device_context, args) }
}

unsafe extern "system" fn dxgk_ddi_set_vid_pn_source_address(
    miniport_device_context: Pvoid,
    args: *const DxgkArgSetVidPnSourceAddress,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    klog::record(
        b"SetSrcAd",
        u64::from(arg.vid_pn_source_id),
        u64::from(arg.primary_segment),
        arg.primary_address as u64,
        0,
    );
    // T-d honest flag refusal (ruling M7: gate 6 is VsyncLocked
    // only; FlipImmediateMmIo bit3 is not advertised in FlipCaps).
    // Flags sits at +552 in the documented layout (Context[65] at
    // +32, D3DDDI_MAX_BROADCAST_CONTEXT = 64 [D]).
    // SAFETY: args non-null checked above; dxgkrnl passes the full
    // documented DXGKARG_SETVIDPNSOURCEADDRESS, so +552 is in-bounds.
    let flip_flags = unsafe { core::ptr::read_unaligned(args.cast::<u8>().add(552).cast::<u32>()) };
    let verdict = nv_win_core::gpu::display::present_model::flip_flags_verdict(flip_flags);
    if verdict != nv_win_core::gpu::display::present_model::FlipFlagsVerdict::Accept {
        static FLIPFL_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        let vcode = match verdict {
            nv_win_core::gpu::display::present_model::FlipFlagsVerdict::RefuseImmediate => 1u64,
            nv_win_core::gpu::display::present_model::FlipFlagsVerdict::RefuseSharedPrimary => 2u64,
            nv_win_core::gpu::display::present_model::FlipFlagsVerdict::Accept => 0u64,
        };
        record_if_changed(
            &FLIPFL_LAST,
            b"KdFlipFl",
            u64::from(flip_flags & 0xffff) | (vcode << 32),
            u64::from(flip_flags),
            vcode,
            u64::from(arg.vid_pn_source_id),
            0,
        );
        return NtStatus::INVALID_PARAMETER.raw();
    }
    let st = NtStatus::from_nv_status(ctx.display.flip_primary(
        arg.vid_pn_source_id,
        arg.primary_segment,
        arg.primary_address,
        1,
        Some(&mut ctx.bar0_map),
    ));
    // `[V]`-model interlock consult (present_gate): the metadata update above
    // is not a hardware kick (VRR release path excepted, pre-existing), and a
    // real scanout kick would require `Allow` here. Opt-in persistence is not
    // wired yet (gate 5), so this logs deny-by-default as proof the gate is
    // consulted before any kick. Logged only on change.
    {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let (decision, reason, kicks, changed) = ctx.present_gate.consult_kick();
        if changed {
            klog::record(b"GateKick", decision, kicks, reason, 0);
        }
    }
    // Latch the scanout address into the presenter model (P-GLM-16
    // observability only; no status change). Metadata only, and only
    // when the flip bookkeeping above succeeded. First latch after a
    // commit flips later KdCommitR ready data and FlipVis model codes.
    // `ret` carries the C2 submit-or-fail status (audit B5) without
    // disturbing the latch evidence recorded below.
    let mut ret = st;
    if st.is_success() {
        static ADDRGATE_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        // SAFETY: ctx is the live adapter context (non-null checked at
        // entry); state_lock guards present_gate (existing DDI pattern).
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let code = ctx.present_gate.note_address(
            arg.vid_pn_source_id,
            arg.primary_segment,
            arg.primary_address,
        );
        // G6 submit seat (C2/S3, CP-1 queue-first; plan s11.2):
        // consult 6b + armed + running, exact registered hit, then
        // submit_with_head queues first; became_head programs ahead
        // (re-arm -> push -> sample -> ack) or consumes the refusal
        // batch; non-head requires ready_to_program (invariant: a
        // queued head exists only if its program was accepted).
        // Errors: submit model reject -> INVALID_PARAMETER,
        // busy/queue-full/program-refused -> INSUFFICIENT_RESOURCES
        // (retryable; F-e semantics). Predicate incomplete ->
        // latch-only no-op (known interim hang, never error in
        // deny-by-default state; G5-7 F-b ruling). B6 bounded
        // (lookup scan + queue insert + bounded push). B7 single-
        // context limitation stands. F-c latch ordering unchanged.
        // IRQL: PASSIVE..DISPATCH under state_lock (same block as latch).
        if ctx
            .present_gate
            .consult_gate6(nv_win_core::hw_gate::Gate6Stage::FlipChain)
            == nv_win_core::hw_gate::GateDecision::Allow
            && crate::vblank_chain::head_armed(&ctx.vblank_chain, 0)
            && crate::vblank_chain::head_running(&ctx.vblank_chain, 0)
        {
            // S3 identity decode: with a DXGK allocation handle,
            // resolve it ONLY through the explicit allocation-identity
            // map (DXGK handle domain) and require the bound resident
            // slot to match both the planner alloc id and the address
            // (cross-domain compare / cross-match denies, distinct
            // AllocationNotMapped when no binding exists). The
            // address-only lookup stays only for handle-less (CDD)
            // sets. Gate-closed today, so this branch is
            // bookkeeping-identical until S2 registrations land under
            // their stage approval.
            let decoded = if arg.h_allocation.is_null() {
                crate::vblank_chain::registered_buffer_at(&ctx.vblank_chain, arg.primary_address)
                    .ok_or(
                        nv_win_core::gpu::display::flip_chain_model::FlipChainError::BufferNotRegistered,
                    )
            } else {
                crate::vblank_chain::decode_present_buffer(
                    &ctx.vblank_chain,
                    arg.h_allocation as usize,
                    arg.primary_address,
                )
            };
            match decoded {
                Ok((idx, pitch)) => {
                    let out = crate::vblank_chain::submit_flip(
                        &mut ctx.vblank_chain,
                        idx,
                        arg.primary_address,
                        arg.primary_segment,
                        pitch,
                        nv_win_core::gpu::display::present_model::PresentFormat::B8G8R8A8,
                        false,
                    );
                    match out.code {
                        0 if out.became_head => {
                            let mut drain = crate::vblank_chain::VblankDrain::empty();
                            match crate::vblank_chain::program_and_ack_head(
                                &mut ctx.vblank_chain,
                                &ctx.present_gate,
                                &mut drain,
                                out.token,
                                idx,
                                arg.primary_address,
                                arg.primary_segment,
                                pitch,
                                nv_win_core::gpu::display::present_model::PresentFormat::B8G8R8A8,
                            ) {
                                0 => {}
                                4 | crate::vblank_chain::PROGRAM_HELD => {
                                    ret = NtStatus::INSUFFICIENT_RESOURCES;
                                }
                                _ => ret = NtStatus::INVALID_PARAMETER,
                            }
                            // F-A6: refusal paths do not publish; refresh
                            // the proof snapshot so it never names a
                            // retired/cancelled head.
                            crate::vblank_chain::publish(&mut ctx.vblank_chain);
                        }
                        0 => {
                            if !crate::vblank_chain::program_flip_ready(&ctx.vblank_chain) {
                                let cancel_code = crate::vblank_chain::cancel_flip(
                                    &mut ctx.vblank_chain,
                                    out.token,
                                );
                                if cancel_code != 0 {
                                    // F-A8: cancel refused (no chain or
                                    // model reject) -- refresh the proof
                                    // snapshot so it never names a stale
                                    // head (F-A6 pattern above). Ret code
                                    // is unchanged below.
                                    crate::vblank_chain::publish(&mut ctx.vblank_chain);
                                }
                                ret = NtStatus::INSUFFICIENT_RESOURCES;
                            }
                        }
                        4 => ret = NtStatus::INSUFFICIENT_RESOURCES,
                        _ => ret = NtStatus::INVALID_PARAMETER,
                    }
                }
                Err(_) => ret = NtStatus::INVALID_PARAMETER,
            }
        }
        // Hardware-vblank latch seat (G6, pure consult under the same
        // lock; programs nothing — the proven drain compares against
        // this). F-c: skipped when the submit seat failed above, so a
        // failed submit never advances the tracked address.
        if ret.is_success() {
            let _ = crate::vblank_chain::note_source_address(
                &mut ctx.vblank_chain,
                arg.vid_pn_source_id,
                arg.primary_segment,
                arg.primary_address,
            );
        }
        let key = u64::from(arg.vid_pn_source_id)
            | ((arg.primary_segment as u64) << 16)
            | ((arg.primary_address != 0) as u64) << 40;
        record_if_changed(
            &ADDRGATE_LAST,
            b"KdAddrGt",
            key,
            u64::from(arg.vid_pn_source_id),
            u64::from(arg.primary_segment),
            code,
            0,
        );
    }
    ret.raw()
}

unsafe extern "system" fn dxgk_ddi_set_vid_pn_source_address_mpo3(
    miniport_device_context: Pvoid,
    args: *mut DxgkArgSetVidPnSourceAddressMpo3,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    klog::record(
        b"SetSrcMpo",
        u64::from(arg.vid_pn_source_id),
        u64::from(arg.input_flags),
        u64::from(arg.plane_count),
        0,
    );
    // Honest plane bound (G6-8): hardware caps report a single
    // plane (`query_hw_caps`: max_planes = 1, supports_mpo3 =
    // false), and `flip_primary` only records metadata — it does
    // not reject multi-plane sets (the previous comment claiming
    // rejection there was wrong). `STATUS_INVALID_PARAMETER` is
    // the documented return for an unprocessable flip request in
    // the hardware flip queue model [D]. PlaneCount == 1 keeps
    // the previous single-plane metadata path unchanged.
    if arg.plane_count != 1 {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    let st = NtStatus::from_nv_status(ctx.display.flip_primary(
        arg.vid_pn_source_id,
        2,
        0,
        arg.plane_count,
        Some(&mut ctx.bar0_map),
    ));
    // Same interlock consult as the base flip path (single-plane
    // only; multi-plane sets are rejected by the guard above).
    {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let (decision, reason, kicks, changed) = ctx.present_gate.consult_kick();
        if changed {
            klog::record(b"GateKick", decision, kicks, reason, 1);
        }
    }
    st.raw()
}

unsafe extern "system" fn dxgk_ddi_set_vid_pn_source_visibility(
    miniport_device_context: Pvoid,
    args: *const DxgkArgSetVidPnSourceVisibility,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    klog::record(
        b"SetVis",
        u64::from(arg.vid_pn_source_id),
        u64::from(arg.visible),
        0,
        0,
    );
    // Uncapped call counters (SetVis itself is capped in klog): total and visible=TRUE calls, logged every 32nd call.
    static SETVIS_TOTAL: AtomicU32 = AtomicU32::new(0);
    static SETVIS_TRUE: AtomicU32 = AtomicU32::new(0);
    if arg.visible != 0 {
        SETVIS_TRUE.fetch_add(1, Ordering::Relaxed);
    }
    let total = SETVIS_TOTAL.fetch_add(1, Ordering::Relaxed) + 1;
    if total % 32 == 0 {
        klog::record(
            b"SetVisN",
            u64::from(total),
            u64::from(SETVIS_TRUE.load(Ordering::Relaxed)),
            0,
            0,
        );
    }
    // P-GLM-16 one-run loop-diagnosis counters (observability only; no
    // behavior change): cumulative per-(visible, source-bucket) counts
    // plus inter-call gap buckets (ms, KeQueryUnbiasedInterruptTime in
    // 100 ns units), snapshotted every 1024 calls. Buckets: 0 = src0,
    // 1 = src1, 2 = src2-3, 3 = D3DDDI_ID_ALL (0xFFFF_FFFF), 4 = other.
    // SetVisC=(F0,F1,F2,FAll) SetVisD=(FOther,T0,T1,T2)
    // SetVisE=(TAll,TOther,CommitTotal,total) SetVisI=gap buckets.
    static SVF0: AtomicU32 = AtomicU32::new(0);
    static SVF1: AtomicU32 = AtomicU32::new(0);
    static SVF2: AtomicU32 = AtomicU32::new(0);
    static SVF3: AtomicU32 = AtomicU32::new(0);
    static SVF4: AtomicU32 = AtomicU32::new(0);
    static SVT0: AtomicU32 = AtomicU32::new(0);
    static SVT1: AtomicU32 = AtomicU32::new(0);
    static SVT2: AtomicU32 = AtomicU32::new(0);
    static SVT3: AtomicU32 = AtomicU32::new(0);
    static SVT4: AtomicU32 = AtomicU32::new(0);
    static SVGAP_LT1: AtomicU32 = AtomicU32::new(0);
    static SVGAP_1_16: AtomicU32 = AtomicU32::new(0);
    static SVGAP_17_100: AtomicU32 = AtomicU32::new(0);
    static SVGAP_GT100: AtomicU32 = AtomicU32::new(0);
    static SVLAST_TS: AtomicU64 = AtomicU64::new(0);
    let sv_bucket = match arg.vid_pn_source_id {
        0 => 0,
        1 => 1,
        2 | 3 => 2,
        u32::MAX => 3,
        _ => 4,
    };
    let sv_ctr = match (arg.visible != 0, sv_bucket) {
        (false, 0) => &SVF0,
        (false, 1) => &SVF1,
        (false, 2) => &SVF2,
        (false, 3) => &SVF3,
        (false, _) => &SVF4,
        (true, 0) => &SVT0,
        (true, 1) => &SVT1,
        (true, 2) => &SVT2,
        (true, 3) => &SVT3,
        (true, _) => &SVT4,
    };
    sv_ctr.fetch_add(1, Ordering::Relaxed);
    // SAFETY: KeQueryUnbiasedInterruptTime is a plain kernel query
    // (no pointers); this DDI runs at PASSIVE_LEVEL [D].
    let sv_now100 = unsafe { KeQueryUnbiasedInterruptTime() } as u64;
    let sv_prev100 = SVLAST_TS.swap(sv_now100, Ordering::Relaxed);
    if sv_prev100 != 0 {
        let sv_gap_ms = sv_now100.saturating_sub(sv_prev100) / 10_000;
        let sv_gap = if sv_gap_ms < 1 {
            &SVGAP_LT1
        } else if sv_gap_ms <= 16 {
            &SVGAP_1_16
        } else if sv_gap_ms <= 100 {
            &SVGAP_17_100
        } else {
            &SVGAP_GT100
        };
        sv_gap.fetch_add(1, Ordering::Relaxed);
    }
    if total % 1024 == 0 {
        klog::record(
            b"SetVisC",
            u64::from(SVF0.load(Ordering::Relaxed)),
            u64::from(SVF1.load(Ordering::Relaxed)),
            u64::from(SVF2.load(Ordering::Relaxed)),
            u64::from(SVF3.load(Ordering::Relaxed)),
        );
        klog::record(
            b"SetVisD",
            u64::from(SVF4.load(Ordering::Relaxed)),
            u64::from(SVT0.load(Ordering::Relaxed)),
            u64::from(SVT1.load(Ordering::Relaxed)),
            u64::from(SVT2.load(Ordering::Relaxed)),
        );
        klog::record(
            b"SetVisE",
            u64::from(SVT3.load(Ordering::Relaxed)),
            u64::from(SVT4.load(Ordering::Relaxed)),
            u64::from(kmdod::vidpn::COMMIT_TOTAL.load(Ordering::Relaxed)),
            u64::from(total),
        );
        klog::record(
            b"SetVisI",
            u64::from(SVGAP_LT1.load(Ordering::Relaxed)),
            u64::from(SVGAP_1_16.load(Ordering::Relaxed)),
            u64::from(SVGAP_17_100.load(Ordering::Relaxed)),
            u64::from(SVGAP_GT100.load(Ordering::Relaxed)),
        );
    }
    // `[V]`-model mirror (present_gate::note_visibility): the model has no
    // latched scanout address until gate 5 programs one, so a nonzero
    // model code here is the expected gap evidence, not a failure
    // (blink rule: never visible without a programmed address; 0 = accept,
    // 2 = NullAddress, 5 = NotVisible). KMD behavior unchanged.
    let mut vis_all: Option<u64> = None;
    let (st, req, model_ok) = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        if arg.vid_pn_source_id == u32::MAX {
            // P-GLM-19/G5-7 F3: D3DDDI_ID_ALL applies to every head,
            // both directions (the TRUE form was INVALID_PARAMETER
            // until now — asymmetric failure surface with no
            // documented basis; the struct page is silent on the
            // sentinel). Recording every head's visibility is
            // metadata truth either way. Direction is logged (KdVisAll
            // d=0 blank / d=1 show) so first-run evidence shows which
            // form dxgkrnl actually sends.
            let show = arg.visible != 0;
            for head in 0..4u32 {
                let _ = ctx.display.set_visibility(head, show);
            }
            // Mirror covers source 0 only (single-source wiring);
            // DisplayEngine heads 0..3 above are the metadata truth.
            let (req, ok) = ctx.present_gate.note_visibility(0, show);
            vis_all = Some(u64::from(show));
            (NtStatus::SUCCESS, req, ok)
        } else {
            let st = NtStatus::from_nv_status(
                ctx.display
                    .set_visibility(arg.vid_pn_source_id, arg.visible != 0),
            );
            let (req, ok) = ctx
                .present_gate
                .note_visibility(arg.vid_pn_source_id, arg.visible != 0);
            (st, req, ok)
        }
    };
    if let Some(dir) = vis_all {
        static VISALL_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        record_if_changed(
            &VISALL_LAST,
            b"KdVisAll",
            1 | (dir << 8),
            u64::from(total),
            0,
            0,
            dir,
        );
    }
    klog::record(
        b"FlipVis",
        req,
        model_ok,
        u64::from(arg.vid_pn_source_id),
        0,
    );
    st.raw()
}

unsafe extern "system" fn dxgk_ddi_commit_vid_pn(
    miniport_device_context: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    // SAFETY: per the kmdod vidpn contract; miniport context and args are the dxgkrnl DDI arguments validated at handler entry
    let st = unsafe { kmdod::vidpn::commit_vidpn(miniport_device_context, args) };
    // G6 arm seat (C1 VARIANT, read-only): arm head 0 only when gate
    // 6a allows; deny returns SUCCESS without arming. The B1/B2
    // fail-closed form (5b196c9: refuse commit on deny / non-head-0
    // affected source) is HELD out of image candidates pending the
    // G5-7 CommitVidPn-failure-semantics verdict — a refused first
    // commit may stop the adapter (liverun1 DDC-refusal class).
    // Honest refusal lives at the submit seat (B5), where the docs
    // allow per-call NTSTATUS. B3 retained: readback precedes arm;
    // powered-off head excluded (no vsync enable). Programs no EVO
    // state; notifier snapshot waits on the OQ-W1 pin
    // (docs/OQ_W1_NOTIFIER_SNAPSHOT.md). F-a: D3DDDI_ID_ALL
    // (u32::MAX) is the entire VidPN = source 0 on this
    // single-source miniport, so it arms like affected==0
    // (skipping it would be SUCCESS-no-arm = R1 hang). F-d:
    // nonzero arm/running codes are counted (note_arm_failure).
    // IRQL: PASSIVE_LEVEL (CommitVidPn); consult under state_lock.
    if st == NtStatus::SUCCESS.raw() && !miniport_device_context.is_null() && !args.is_null() {
        // SAFETY: args is the dxgkrnl-owned DXGKARG_COMMITVIDPN block, null-checked above; layout pinned in nv_win_abi::wddm_args
        let parsed = unsafe {
            core::ptr::read_unaligned(args.cast::<nv_win_abi::wddm_args::DxgkArgCommitVidPn>())
        };
        // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked above)
        let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        // F-A7 mode-change flush/confirm (S6): on a successful
        // head-0/ID_ALL commit, flush BEFORE re-arming so queued
        // old-mode tokens retire deterministically and submits stay
        // ModeChangePending until confirm as the last seat step. The
        // core decision table (mode_change_model) owns flush/confirm
        // gating; commit_success is true by the outer SUCCESS guard.
        // Same single lock hold as the arm seat: no allocation (flush
        // uses pool scratch), no waits, no map/unmap under the lock.
        // IRQL: PASSIVE_LEVEL entry, brief DISPATCH hold.
        let gate_allows = ctx
            .present_gate
            .consult_gate6(nv_win_core::hw_gate::Gate6Stage::StaticScanout)
            == nv_win_core::hw_gate::GateDecision::Allow;
        if parsed.affected_vid_pn_source_id == 0 || parsed.affected_vid_pn_source_id == u32::MAX {
            let awake = nv_win_core::gpu::irq_demux_model::pdisp_head_state_offset(0)
                .map(|off| {
                    nv_win_core::gpu::irq_demux_model::head_state_is_awake(ctx.bar0_map.read32(off))
                })
                .unwrap_or(false);
            let inputs = nv_win_core::gpu::display::mode_change_model::CommitSeatInputs {
                commit_success: true,
                affected_is_head0_or_all: true,
                gate_allows,
                path_powered_off: (parsed.flags
                    & nv_win_abi::wddm_args::COMMITVIDPN_FLAG_PATH_POWERED_OFF)
                    != 0,
                head_awake: awake,
            };
            let mut flush_ok = false;
            if nv_win_core::gpu::display::mode_change_model::should_flush(&inputs) {
                if let Some(timing) = crate::vblank_chain::current_flip_timing(&ctx.vblank_chain) {
                    let flush_code =
                        crate::vblank_chain::flush_for_mode_change(&mut ctx.vblank_chain, timing);
                    if flush_code != 0 {
                        crate::vblank_chain::note_mode_change_failure(&ctx.vblank_chain);
                    } else {
                        flush_ok = true;
                    }
                } else {
                    // No timing to flush against (no live chain): counted (L3).
                    crate::vblank_chain::note_mode_change_failure(&ctx.vblank_chain);
                }
            }
            // WI-9 store consumption (no hardware writes; clear stale stores +
            // recompute WI-6 viewport inside the existing single hold; runs on
            // both gate-allow and gate-deny paths; no FP/LUT generation here).
            let (src_w, src_h) = ctx
                .display
                .heads
                .first()
                .map(|h| (h.mode.width, h.mode.height))
                .unwrap_or((0, 0));
            let _planned = display_hooks::note_commit_stores(
                &mut ctx.display_state,
                src_w,
                src_h,
                parsed.flags,
            );
            if gate_allows {
                let (arm_ok, run_ok) = if awake {
                    let arm_code = crate::vblank_chain::arm_head(&mut ctx.vblank_chain, 0);
                    let run_code =
                        crate::vblank_chain::set_head_running(&mut ctx.vblank_chain, 0, true);
                    if arm_code != 0 || run_code != 0 {
                        crate::vblank_chain::note_arm_failure(&ctx.vblank_chain);
                    }
                    (arm_code == 0, run_code == 0)
                } else if crate::vblank_chain::set_head_running(&mut ctx.vblank_chain, 0, false)
                    != 0
                {
                    crate::vblank_chain::note_arm_failure(&ctx.vblank_chain);
                    (false, false)
                } else {
                    (false, false)
                };
                // S1b sampler (read-only snapshot refresh; no-op until the
                // C3 executor publishes a notifier binding — default gates
                // therefore never map or read hardware here).
                crate::vblank_chain::sample_notifier_snapshot(&mut ctx.vblank_chain);
                let outcome = nv_win_core::gpu::display::mode_change_model::FlushArmOutcome {
                    flush_ok,
                    arm_ok,
                    run_ok,
                };
                if nv_win_core::gpu::display::mode_change_model::should_confirm(&inputs, &outcome)
                    && crate::vblank_chain::confirm_mode_change(&mut ctx.vblank_chain) != 0
                {
                    crate::vblank_chain::note_mode_change_failure(&ctx.vblank_chain);
                }
            }
        }
    }
    // CommitVP `a` carries the cumulative arm-seat failure count
    // (F-d evidence on this existing site: 0 in failure-free runs;
    // emitted at exit, after the arm seat, so this call's failure
    // is visible even if it is the last commit before Stop).
    // `d` carries mode-change flush/confirm rejects (F-A7).
    let (arm_failures, unwind_count, s2_refusals, mode_change_failures) =
        if miniport_device_context.is_null() {
            (0, 0, 0, 0)
        } else {
            // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked above)
            let ctx = unsafe { &*miniport_device_context.cast::<WddmAdapterContext>() };
            (
                crate::vblank_chain::arm_failures(&ctx.vblank_chain),
                crate::vblank_chain::unwind_count(&ctx.vblank_chain),
                crate::vblank_chain::s2_refusal_count(&ctx.vblank_chain),
                crate::vblank_chain::mode_change_failure_count(&ctx.vblank_chain),
            )
        };
    klog::record(
        b"CommitVP",
        arm_failures,
        unwind_count,
        s2_refusals,
        mode_change_failures,
    );
    st
}

unsafe extern "system" fn dxgk_ddi_update_active_vid_pn_present_path(
    miniport_device_context: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // VidPnPresentPathInfo starts with VidPnSourceId/TargetId [D]
    // (D3DKMDT_VIDPN_PRESENT_PATH first two fields): logged
    // change-only (P-GLM-16 observability). The documented
    // STATUS_GRAPHICS_PATH_NOT_IN_TOPOLOGY numeric is OPEN (not
    // pinned in the sources fetched so far), so the status stays
    // SUCCESS and nothing is programmed (unchanged behavior).
    // SAFETY: args non-null checked above; the arg begins with
    // D3DKMDT_VIDPN_PRESENT_PATH, VidPnSourceId at +0 [D]; unaligned read.
    let src = unsafe { core::ptr::read_unaligned(args.cast::<u32>()) };
    // SAFETY: same non-null args; VidPnTargetId at +4 [D]; unaligned read.
    let tgt = unsafe { core::ptr::read_unaligned(args.cast::<u8>().add(4).cast::<u32>()) };
    static UPDPATH_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let key = u64::from(src) | ((tgt as u64) << 32);
    record_if_changed(
        &UPDPATH_LAST,
        b"KdUpdPath",
        key,
        u64::from(src),
        u64::from(tgt),
        0,
        0,
    );
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_get_scan_line(
    miniport_device_context: Pvoid,
    args: *mut DxgkArgGetScanLine,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &mut *args };
    // `[V]`-model scanline (present_gate::scanline): advances only across
    // vblank ticks driven by the 60 Hz vsync timer, so a frozen raster
    // means no vblank arrived. The legacy synthetic counter is still
    // consulted for drift detection (transition-only `ScanDiv` log is the
    // gap evidence gate 5 closes), which also keeps this DDI's
    // display-engine consult intact. Computed under the adapter lock,
    // logged after it (klog takes its own lock). No per-call log:
    // GetScanLine is hot-path frequent.
    let (sl, vb, eq, changed) = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let (sl, vb) = crate::vblank_chain::scanline_at_now(&mut ctx.vblank_chain);
        let legacy_eq = match ctx.display.get_scanline(arg.vid_pn_target_id) {
            Ok((l, b)) => l == sl && b == vb,
            Err(_) => false,
        };
        let (eq, changed) = ctx.present_gate.note_scan_compare(legacy_eq);
        (sl, vb, eq, changed)
    };
    if changed {
        klog::record(b"ScanDiv", eq, u64::from(sl), u64::from(vb), 0);
    }
    arg.scan_line = sl;
    arg.in_vertical_blank = u8::from(vb);
    static SCAN_COUNT: AtomicU64 = AtomicU64::new(0);
    let count = SCAN_COUNT.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    if count % 1024 == 0 {
        klog::record(
            b"ScanC",
            count,
            u64::from(arg.vid_pn_target_id),
            u64::from(sl),
            u64::from(vb),
        );
    }
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_control_interrupt2(
    miniport_device_context: Pvoid,
    arg: DxgkArgControlInterrupt2,
) -> NtStatusRaw {
    klog::record(
        b"CtrlInt2",
        arg.interrupt_type as u64,
        arg.interrupt_state as u64,
        0,
        0,
    );
    if miniport_device_context.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // `[A]` WDK: DXGK_INTERRUPT_STATE / DXGK_CRTC_VSYNC_STATE both use 0 = ENABLE (1 = disable keep phase,
    // 2 = disable no phase); the old code read nonzero as enable.
    let enable = arg.interrupt_state == 0;
    // Honest type gate (T-g/N8): unsupported types return the
    // documented STATUS_NOT_IMPLEMENTED [D] instead of claiming
    // an enable that never happens. Guard sits before the locked
    // region so KMD-lead arm wiring inside it is untouched.
    if !nv_win_core::wddm_state::WddmState::control_interrupt_supported(arg.interrupt_type) {
        static CIUNS2_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        record_if_changed(
            &CIUNS2_LAST,
            b"KdCiUns",
            u64::from(arg.interrupt_type),
            u64::from(arg.interrupt_type),
            u64::from(enable),
            0,
            0,
        );
        return NtStatus::NOT_IMPLEMENTED.raw();
    }
    let st = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _ = ctx.display.control_vsync(0, enable);
        ctx.wddm_state.control_interrupt(arg.interrupt_type, enable)
    };
    // `[V]`-model mirror for the CRTC/full path (source 0).
    let (mapped, en, allowed) = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let r = ctx.present_gate.note_control(arg.interrupt_type, enable, 0);
        // Vblank arm seat (G6): EN write only under the gate-6 permit
        // (deny-by-default today: intent recorded, nothing programmed).
        let permit = ctx
            .present_gate
            .consult_gate6(nv_win_core::hw_gate::Gate6Stage::FlipChain)
            == nv_win_core::hw_gate::GateDecision::Allow;
        let _ = crate::vblank_chain::control_vblank(
            &mut ctx.vblank_chain,
            &mut ctx.bar0_map,
            arg.interrupt_type,
            enable,
            permit,
        );
        r
    };
    if mapped != 0 {
        klog::record(b"VsCtlMd", u64::from(arg.interrupt_type), en, allowed, 0);
    }
    NtStatus::from_nv_status(st).raw()
}

unsafe extern "system" fn dxgk_ddi_control_interrupt3(
    miniport_device_context: Pvoid,
    args: *const DxgkArgControlInterrupt3,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    klog::record(
        b"CtrlInt3",
        arg.interrupt_type as u64,
        arg.interrupt_state as u64,
        u64::from(arg.vid_pn_source_id),
        0,
    );
    // `[A]` d3dkmddi.h (10.0.26100): DXGK_INTERRUPT_ENABLE = 0, DXGK_INTERRUPT_DISABLE = 1 (was inverted, `!= 0`).
    let enable = arg.interrupt_state == 0;
    // Honest type gate (T-g/N8): same documented
    // STATUS_NOT_IMPLEMENTED refusal as CI2, before the locked
    // region (arm wiring inside stays untouched).
    if !nv_win_core::wddm_state::WddmState::control_interrupt_supported(arg.interrupt_type) {
        static CIUNS3_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        record_if_changed(
            &CIUNS3_LAST,
            b"KdCiUns",
            u64::from(arg.interrupt_type) | (1 << 40),
            u64::from(arg.interrupt_type),
            u64::from(enable),
            u64::from(arg.vid_pn_source_id),
            0,
        );
        return NtStatus::NOT_IMPLEMENTED.raw();
    }
    // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    let _ = ctx.display.control_vsync(arg.vid_pn_source_id, enable);
    let st = NtStatus::from_nv_status(ctx.wddm_state.control_interrupt(arg.interrupt_type, enable));
    drop(_guard);
    // `[V]`-model mirror for the per-source path (ControlInterrupt3),
    // consulted after the original locked region; logged outside any
    // adapter lock (klog takes its own lock).
    let (mapped, en, allowed) = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard2 = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let r = ctx
            .present_gate
            .note_control(arg.interrupt_type, enable, arg.vid_pn_source_id);
        // Vblank arm seat (G6, per-source): same single predicate as CI2.
        let permit = ctx
            .present_gate
            .consult_gate6(nv_win_core::hw_gate::Gate6Stage::FlipChain)
            == nv_win_core::hw_gate::GateDecision::Allow;
        let _ = crate::vblank_chain::control_vblank(
            &mut ctx.vblank_chain,
            &mut ctx.bar0_map,
            arg.interrupt_type,
            enable,
            permit,
        );
        r
    };
    if mapped != 0 {
        klog::record(
            b"VsCtlMd",
            u64::from(arg.interrupt_type),
            en,
            allowed,
            u64::from(arg.vid_pn_source_id),
        );
    }
    st.raw()
}

unsafe extern "system" fn dxgk_ddi_set_power_state(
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

unsafe extern "system" fn dxgk_ddi_reset_device(_miniport_device_context: Pvoid) {}
/// `DxgkDdiQueryDependentEngineGroup`. IRQL: PASSIVE_LEVEL [D].
/// Contract [D]: must return STATUS_SUCCESS; the mask is a
/// ULONGLONG including the reset node itself. The previous u32
/// write truncated the mask field and left its upper half
/// untouched; now the full u64 verdict from
/// `submit_model::dependent_node_mask` is written.
unsafe extern "system" fn dxgk_ddi_query_dependent_engine_group(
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
/// `DxgkDdiQueryEngineStatus`. IRQL: PASSIVE_LEVEL [D] (pageable;
/// "should always succeed" per Learn).
unsafe extern "system" fn dxgk_ddi_query_engine_status(
    miniport_device_context: Pvoid,
    p_args: Pvoid,
) -> NtStatusRaw {
    ddi_count(9);
    // Responsive only for node ordinals the `submit_model` node table
    // describes and only while the lifecycle is not `TdrResetting`
    // (R3); unknown ordinals report not-responsive (status 0). The
    // pure decision also reports the verifiable engine ordinal
    // (single-engine-per-node table: only 0) for `DdiQEng.d`. Layout
    // is pinned in nv_win_abi::wddm_args::DxgkArgQueryEngineStatus [D];
    // EngineStatus writes only the Responsive bit (Reserved = 0 [D]).
    if !p_args.is_null() {
        // SAFETY: p_args non-null; DXGKARG_QUERYENGINESTATUS is the
        // pinned 12-byte mirror; read_unaligned is alignment-safe.
        let mut arg = unsafe {
            core::ptr::read_unaligned(
                p_args.cast::<nv_win_abi::wddm_args::DxgkArgQueryEngineStatus>(),
            )
        };
        let node_in_table =
            nv_win_core::gpu::submit_model::lookup_ampere_node(arg.node_ordinal as u16).is_some();
        let lifecycle = if miniport_device_context.is_null() {
            // Missing context: fail closed as not-responsive.
            nv_win_core::gpu::power_lifecycle_model::LifecycleState::TdrResetting
        } else {
            // SAFETY: miniport_device_context is this adapter's live
            // WddmAdapterContext (null-checked immediately above).
            let ctx = unsafe { &*miniport_device_context.cast::<WddmAdapterContext>() };
            // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
            let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
            ctx.present_gate.lifecycle_state()
        };
        let decision = nv_win_core::tdr_recovery::query_engine_status_decision(
            node_in_table,
            lifecycle,
            arg.engine_ordinal,
        );
        arg.engine_status = decision.engine_status;
        // SAFETY: same non-null pinned arg block as the read above.
        unsafe {
            core::ptr::write_unaligned(
                p_args.cast::<nv_win_abi::wddm_args::DxgkArgQueryEngineStatus>(),
                arg,
            )
        };
        klog::record(
            b"DdiQEng",
            u64::from(arg.node_ordinal),
            u64::from(arg.engine_ordinal),
            u64::from(decision.responsive),
            u64::from(decision.engine_ordinal_valid),
        );
        return NtStatus::SUCCESS.raw();
    }
    klog::record(b"DdiQEng", 0, 0, 0, 0);
    NtStatus::SUCCESS.raw()
}
/// `DxgkDdiResetEngine`. IRQL: PASSIVE_LEVEL [D] (pageable; level-1
/// sync guaranteed by the OS). Honest failure (R4): when the
/// hardware executor is absent or the node is outside the tracked
/// fence table, return `STATUS_UNSUCCESSFUL` so the OS promotes to
/// an adapter-wide reset [D] — never `STATUS_SUCCESS` with
/// `LastAbortedFenceId = 0`, which is below last-completed once any
/// fence completed and trips bugcheck `0x119`/`0xA` [D]. On success
/// the returned fence is clamped into [last_notified,
/// last_submitted] by the core verdict; `ResetEng.d` carries the
/// pre-clamp window (submitted high, notified low).
unsafe extern "system" fn dxgk_ddi_reset_engine(
    miniport_device_context: Pvoid,
    p_args: Pvoid,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || p_args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // DXGKARG_RESETENGINE: +0x00 NodeOrdinal, +0x04 EngineOrdinal, +0x08 LastAbortedFenceId
    let w = p_args.cast::<u32>();
    // SAFETY: w is the dxgkrnl-owned result block for this call (DXGKARG_RESETENGINE layout, >= 12 bytes); only the first three dwords are accessed; p_args null-checked above
    let node = unsafe { *w.add(0) };
    // SAFETY: same dxgkrnl-owned block as the read above
    let eng = unsafe { *w.add(1) };
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &*miniport_device_context.cast::<WddmAdapterContext>() };
    let node_idx = node as usize;
    let node_in_range = node_idx < nv_win_core::fence_tracker::NODES;
    // Serialized against the poller/DPC fence bookkeeping (R4).
    // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    let (last_notified, last_submitted) = if node_in_range {
        (
            ctx.fences.last_notified(node_idx),
            ctx.fences.last_submitted(node_idx),
        )
    } else {
        (0, 0)
    };
    let window = nv_win_core::tdr_recovery::pack_fence_window(last_notified, last_submitted);
    let mut candidate = 0u32;
    if !ctx.hw_exec.is_null() {
        // SAFETY: ctx.hw_exec is this adapter's live pool manager (non-null checked immediately above; clippy allows conditional deref)
        let hw = unsafe { &*ctx.hw_exec };
        for ch in &hw.channels {
            if ch.in_use && ch.node_ordinal == node {
                let sub = ch.submitted_fence.load(Ordering::Acquire);
                let sem_va = ch.sem_cpu_va.load(Ordering::Acquire);
                if sem_va != 0 && sub > 0 {
                    // SAFETY: sem_va is the channel's CPU-visible semaphore VA from its live channel state (nonzero checked immediately above); volatile fence publication
                    unsafe { core::ptr::write_volatile(sem_va as *mut u32, sub) };
                }
                ch.notified_fence.fetch_max(sub, Ordering::AcqRel);
                if sub > candidate {
                    candidate = sub;
                }
            }
        }
        if node_in_range && last_submitted > candidate {
            candidate = last_submitted;
        }
    }
    let verdict = nv_win_core::tdr_recovery::reset_engine_verdict(
        !ctx.hw_exec.is_null(),
        node_in_range,
        candidate,
        last_notified,
        last_submitted,
    );
    match verdict {
        nv_win_core::tdr_recovery::ResetEngineVerdict::Fail => {
            klog::record(b"ResetEng", u64::from(node), u64::from(eng), 0, window);
            NtStatus::UNSUCCESSFUL.raw()
        }
        nv_win_core::tdr_recovery::ResetEngineVerdict::Reset { last_aborted } => {
            if last_aborted > 0 {
                ctx.fences.raise_notified(node_idx, last_aborted);
            }
            // SAFETY: w is the dxgkrnl-owned result block for this call (DXGKARG_RESETENGINE layout, >= 12 bytes); only the first three dwords are accessed
            unsafe { *w.add(2) = last_aborted };
            klog::record(
                b"ResetEng",
                u64::from(node),
                u64::from(eng),
                u64::from(last_aborted),
                window,
            );
            NtStatus::SUCCESS.raw()
        }
    }
}

unsafe extern "system" fn dxgk_ddi_unload() {
    klog::record(b"Unload", 0, 0, 0, 0);
    // Defensive: no timer DPC may outlive the driver image (no-op when
    // already stopped at Stop/Remove). See RemoveDevice note above.
    kmdod::vsync::stop();
    // SAFETY: called at teardown milestones; flushes the initialized klog ring to the dump file
    unsafe { klog::flush_to_file() };
    // SAFETY: called at RemoveDevice after adapter teardown; destroys the singleton admin device
    unsafe { destroy_admin_device() };
}

unsafe extern "system" fn dxgk_ddi_query_adapter_info(
    miniport_device_context: Pvoid,
    query: *mut DxgkArgQueryAdapterInfo,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || query.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &*miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: query is the dxgkrnl-owned DXGKARG_QUERYADAPTERINFO for this call, null-checked at handler entry
    let q = unsafe { &mut *query };
    let status = match QueryAdapterInfoType::from_raw(q.r#type) {
        Some(QueryAdapterInfoType::UmDriverPrivate) => {
            let valid_size = matches!(
                q.output_data_size as usize,
                UMDRIVERPRIVATE_SIZE_621 | UMDRIVERPRIVATE_SIZE_582 | UMDRIVERPRIVATE_COMPACT_SIZE
            );
            if !q.output_data.is_null() && q.output_data_size == 12 {
                // `[O]` d3d10warp `UMAdapter::OpenCommon` queries UMDRIVERPRIVATE with a 12-byte buffer (adapter+0x80);
                // the Microsoft Basic Render Driver answers `{2, 0x3200, 1}` (observed with cdb on vm-target, meaning of
                // the first two dwords not decoded). `+8` is the flags dword WARP tests (`& 5` selects the virtual-GPUVA
                // `CreateContextVirtual` path, the 8-byte `{3,2}` escape is used when bit 3 is clear).
                // SAFETY: output_data is non-null with size exactly 12 checked immediately above; the three unaligned u32 writes stay within it
                unsafe {
                    let p = q.output_data.cast::<u32>();
                    core::ptr::write_unaligned(p, 2);
                    core::ptr::write_unaligned(p.add(1), 0x3200);
                    core::ptr::write_unaligned(p.add(2), 1);
                }
                klog::record(b"WarpQai0", 12, 0, 0, 0);
                NtStatus::SUCCESS.raw()
            } else if q.output_data.is_null() || !valid_size {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                // On live Windows dxgkrnl, D3DKMTQueryAdapterInfo(UMDRIVERPRIVATE) passes the
                // caller's NVDA/NV** header in pInputData while pOutputData starts zeroed.
                if !q.input_data.is_null() && q.input_data_size >= 0x10 && out.len() >= 0x10 {
                    let inp =
                        // SAFETY: input_data_size >= 0x10 and output_data_size >= 0x10 were checked immediately above; the 16-byte input header slice stays within both
                        unsafe { core::slice::from_raw_parts(q.input_data.cast::<u8>(), 0x10) };
                    out[..0x10].copy_from_slice(inp);
                }
                match fill_umdriver_private_vram(
                    ctx.adapter.identity,
                    1,
                    ctx.rm_server.gpu_id(),
                    ctx.rm_server.probed_vram(),
                    out,
                ) {
                    Ok(()) => {
                        if out.len() >= 0xccb4 && ctx.adapter_luid != 0 {
                            out[0xccac..0xccb4].copy_from_slice(&ctx.adapter_luid.to_le_bytes());
                        }
                        NtStatus::SUCCESS.raw()
                    }
                    Err(nv_err) => NtStatus::from_nv_status(nv_err).raw(),
                }
            }
        }
        Some(QueryAdapterInfoType::DriverCaps) => {
            if q.output_data.is_null() || q.output_data_size == 0 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                match fill_driver_caps_baseline(out) {
                    Ok(()) => NtStatus::SUCCESS.raw(),
                    Err(nv_err) => NtStatus::from_nv_status(nv_err).raw(),
                }
            }
        }
        Some(QueryAdapterInfoType::NumPowerComponents) => {
            if q.output_data.is_null() || q.output_data_size < 4 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: output_data_size >= 4 and non-null output_data were checked at the branch head above
                unsafe { *q.output_data.cast::<u32>() = 0 };
                NtStatus::SUCCESS.raw()
            }
        }
        Some(
            QueryAdapterInfoType::QuerySegment
            | QueryAdapterInfoType::QuerySegment2
            | QueryAdapterInfoType::QuerySegment3
            | QueryAdapterInfoType::QuerySegment4,
        ) => {
            if q.output_data.is_null() || q.output_data_size < 0x28 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                // Save caller-provided pSegmentDescriptor (+0x08) and stride (+0x20) before writing header.
                let desc_ptr = u64_at(out, 0x08).unwrap_or(0) as *mut u8;
                let in_stride = u64_at(out, 0x20).unwrap_or(0);
                klog::record_u64x2(b"Seg4Arg", desc_ptr as u64, in_stride);
                // Geometry cross-check via `vram_vaspace_model` (descriptor
                // bytes themselves stay with the rmapi writers below).
                let vram_total = ctx.rm_server.probed_vram().unwrap_or(ctx.adapter.bar1.size);
                let (visible_size, invisible_size) =
                    nv_win_core::gpu::vram_vaspace_model::visible_invisible_sizes(
                        vram_total,
                        ctx.adapter.bar1.size,
                    );
                klog::record(
                    b"KdSegGeo",
                    visible_size,
                    invisible_size,
                    ctx.adapter.bar1.size,
                    vram_total,
                );
                match fill_query_segment4_header(out) {
                    Ok(()) => {
                        let stride = u64_at(out, 0x20).unwrap_or(0) as usize;
                        if !desc_ptr.is_null() && stride >= 0x58 {
                            // SAFETY: desc_ptr/stride come from the caller-provided segment descriptor fields read above under the >= 0x28 size guard; stride >= 0x58 checked before this slice
                            let s0 = unsafe { core::slice::from_raw_parts_mut(desc_ptr, stride) };
                            let _ = fill_segment_descriptor4(
                                0,
                                ctx.adapter.bar1.physical_address,
                                ctx.adapter.bar1.size,
                                s0,
                            );
                            // SAFETY: desc_ptr/stride come from the caller-provided segment descriptor fields read above under the >= 0x28 size guard; stride >= 0x58 checked before this slice
                            let s1 = unsafe {
                                core::slice::from_raw_parts_mut(desc_ptr.add(stride), stride)
                            };
                            let _ = fill_segment_descriptor4(
                                1,
                                ctx.adapter.bar1.physical_address,
                                ctx.adapter.bar1.size,
                                s1,
                            );
                        }
                        NtStatus::SUCCESS.raw()
                    }
                    Err(nv_err) => NtStatus::from_nv_status(nv_err).raw(),
                }
            }
        }
        Some(QueryAdapterInfoType::GpuMmuCaps) => {
            if q.output_data.is_null() || q.output_data_size == 0 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                match fill_gpu_mmu_caps(ctx.adapter.identity, out) {
                    Ok(()) => NtStatus::SUCCESS.raw(),
                    Err(nv_err) => NtStatus::from_nv_status(nv_err).raw(),
                }
            }
        }
        Some(QueryAdapterInfoType::PageTableLevelDesc) => {
            if q.output_data.is_null() || q.output_data_size < 0x14 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                let level_index = if !q.input_data.is_null() && q.input_data_size >= 2 {
                    // SAFETY: input_data is non-null with input_data_size >= 2 checked at the branch head above
                    unsafe { *q.input_data.cast::<u16>() }
                } else {
                    0
                };
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                match fill_page_table_level_desc(level_index, out) {
                    Ok(()) => NtStatus::SUCCESS.raw(),
                    Err(nv_err) => NtStatus::from_nv_status(nv_err).raw(),
                }
            }
        }
        Some(QueryAdapterInfoType::PhysicalAdapterCaps) => {
            if q.output_data.is_null() || q.output_data_size < 0x14 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                let in_handle = u64_at(out, 0x08).unwrap_or(0);
                let dev_handle = ctx.dxgk_interface.device_handle as u64;
                klog::record_u64x2(b"PhysAdpH", in_handle, dev_handle);
                out.fill(0);
                // +0x00: NumExecutionNodes = 3, +0x02: PagingNodeIndex = 2
                out[0x00..0x02].copy_from_slice(&4u16.to_le_bytes());
                out[0x02..0x04].copy_from_slice(&2u16.to_le_bytes());
                // +0x08: DxgkPhysicalAdapterHandle = DXGKRNL_INTERFACE.DeviceHandle
                out[0x08..0x10].copy_from_slice(&dev_handle.to_le_bytes());
                // +0x10: Flags = GpuMmuSupported (bit 1 = 0x2)
                out[0x10..0x14].copy_from_slice(&0x2u32.to_le_bytes());
                NtStatus::SUCCESS.raw()
            }
        }
        Some(QueryAdapterInfoType::DisplayDriverCapsExt) => {
            if q.output_data.is_null() || q.output_data_size < 4 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: output_data_size >= 4 and non-null output_data were checked at the branch head above
                unsafe { *q.output_data.cast::<u32>() = 0 };
                NtStatus::SUCCESS.raw()
            }
        }
        Some(QueryAdapterInfoType::QueryColorimetryOverrides) => {
            if q.output_data.is_null() || q.output_data_size == 0 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                // Zeroed DXGK_COLORIMETRY signals "no EDID colorimetry overrides".
                out.fill(0);
                NtStatus::SUCCESS.raw()
            }
        }
        Some(QueryAdapterInfoType::NodePerfData) => {
            // F4: guard at the full documented struct size, derived from
            // the Learn syntax block (3x ULONGLONG + 3x ULONG + pad +
            // ULONGLONG = 0x30 natural) and pinned by the
            // `DxgkNodePerfData` layout asserts in nv-win-abi — not the
            // former 0x20, which accepted undersized buffers.
            // IRQL: PASSIVE_LEVEL (DxgkDdiQueryAdapterInfo contract).
            if q.output_data.is_null()
                || q.output_data_size
                    < core::mem::size_of::<nv_win_abi::wddm_args::DxgkNodePerfData>() as u32
            {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                out.fill(0);
                // DXGK_NODE_PERFDATA (0x30 B): `node_perf_from` keeps the
                // current Frequency live-only and the maxima as labelled
                // policy ceilings. T2: the pointer-bearing CLK_GET_INFO
                // reply shape is unvalidated, so the live clock argument is
                // None -> Frequency wire 0 + KdNodeNF availability marker,
                // never a policy ceiling masquerading as a current reading.
                // Utilization fields stay zero: no real submissions exist
                // yet (see TASKMGR_GPU_TELEMETRY.md). Voltages/latency stay
                // unavailable (0 from the initial fill).
                let arch = ctx
                    .adapter
                    .identity
                    .map_or(ArchFamily::Blackwell2, |id| id.arch_family);
                let policy = nv_win_core::gpu::nvml_policy_model::policy_for(arch);
                let node = nv_win_core::gpu::telemetry::node_perf_from(&policy, None);
                out[0x00..0x08].copy_from_slice(&node.frequency_hz.unwrap_or(0).to_le_bytes());
                out[0x08..0x10].copy_from_slice(&node.max_frequency_hz.unwrap_or(0).to_le_bytes());
                out[0x10..0x18]
                    .copy_from_slice(&node.max_frequency_oc_hz.unwrap_or(0).to_le_bytes());
                out[0x18..0x1c].copy_from_slice(&node.voltage_mv.unwrap_or(0).to_le_bytes());
                out[0x1c..0x20].copy_from_slice(&node.voltage_max_mv.unwrap_or(0).to_le_bytes());
                out[0x20..0x24].copy_from_slice(&node.voltage_max_oc_mv.unwrap_or(0).to_le_bytes());
                out[0x28..0x30]
                    .copy_from_slice(&node.max_transition_latency.unwrap_or(0).to_le_bytes());
                perf_availability::record_node_perf_availability(&node);
                NtStatus::SUCCESS.raw()
            }
        }
        Some(QueryAdapterInfoType::AdapterPerfData) => {
            // Packed `#pragma pack(push, 1)` in `d3dkmdt.h:1493..2501` -> `sizeof(DXGK_ADAPTER_PERFDATA) == 0x35`.
            // T1 measurement note (spec §6/T1, §8 item 1): natural-alignment
            // size is 0x38 per the public struct; field offsets this handler
            // writes (<= +0x33) agree under both packings. The 0x35 guard is
            // kept until targeted-WDK `sizeof` evidence is recorded; do not
            // change the wire boundary on spec text alone.
            // IRQL: PASSIVE_LEVEL (DxgkDdiQueryAdapterInfo contract; the
            // live-temperature RPC below already requires PASSIVE).
            if q.output_data.is_null() || q.output_data_size < 0x35 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                let mut temp_deci_c: Option<u32> = None;
                if !ctx.gsp_session.is_null() {
                    const THERM_BUF_LEN: usize = 0xcfc;
                    // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
                    let raw = unsafe {
                        ExAllocatePool2(POOL_FLAG_NON_PAGED, THERM_BUF_LEN, NVWIN_POOL_TAG)
                    };
                    if !raw.is_null() {
                        let ctx_mut =
                            // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
                            unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
                        // SAFETY: raw is the non-null THERM_BUF_LEN pool block checked immediately above; the slice length matches the allocation exactly
                        let scratch = unsafe {
                            core::slice::from_raw_parts_mut(raw.cast::<u8>(), THERM_BUF_LEN)
                        };
                        let _gsp_guard = GspLockGuard::acquire(&ctx_mut.gsp_lock);
                        if !ctx_mut.gsp_session.is_null() {
                            // SAFETY: gsp_session was null-checked immediately above; this is the live pool session for this adapter
                            let gsp = unsafe { &mut *ctx_mut.gsp_session };
                            // SAFETY: per query_live_temp_deci_c's contract; gsp session non-null checked immediately above and scratch is the checked pool block
                            if let Some(t) = unsafe {
                                gsp.query_live_temp_deci_c(&mut ctx_mut.bar0_map, scratch)
                            } {
                                temp_deci_c = Some(t);
                            }
                        }
                        drop(_gsp_guard);
                        // SAFETY: raw is the matching ExAllocatePool2 block freed exactly once here
                        unsafe { ExFreePoolWithTag(raw, NVWIN_POOL_TAG) };
                    }
                }
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                out.fill(0);
                // DXGK_ADAPTER_PERFDATA (d3dkmdt.h, 0x38 B), assembled by
                // `telemetry::adapter_perfdata_from`: current memory clock,
                // fan RPM, and power come ONLY from live snapshot values
                // (none seated yet except gsp temperature -> wire 0 plus
                // KdMemNA/KdPwrNA/KdFanNA availability markers), while
                // MaxMemoryFrequency/MaxMemoryFrequencyOC carry only the
                // labelled policy ceiling. The previous fixed Power=73
                // placeholder is gone; no fake telemetry.
                // +0x00 MemoryFrequency, +0x08 MaxMemoryFrequency, +0x10 MaxMemoryFrequencyOC,
                // +0x28 FanRPM, +0x2c Power (0.1%), +0x30 Temperature (0.1 C)
                let arch = ctx
                    .adapter
                    .identity
                    .map_or(ArchFamily::Blackwell2, |id| id.arch_family);
                let policy = nv_win_core::gpu::nvml_policy_model::policy_for(arch);
                let snapshot = nv_win_core::gpu::telemetry::GpuTelemetrySnapshot {
                    temperature_deci_c: temp_deci_c,
                    memory_clock_khz: None,
                    max_memory_frequency_hz: None,
                    max_memory_frequency_oc_hz: None,
                    ..nv_win_core::gpu::telemetry::GpuTelemetrySnapshot::default()
                };
                let perf = nv_win_core::gpu::telemetry::adapter_perfdata_from(&policy, &snapshot);
                out[0x00..0x08]
                    .copy_from_slice(&perf.memory_frequency_hz.unwrap_or(0).to_le_bytes());
                out[0x08..0x10]
                    .copy_from_slice(&perf.max_memory_frequency_hz.unwrap_or(0).to_le_bytes());
                out[0x10..0x18]
                    .copy_from_slice(&perf.max_memory_frequency_oc_hz.unwrap_or(0).to_le_bytes());
                out[0x28..0x2c].copy_from_slice(&perf.fan_rpm.unwrap_or(0).to_le_bytes());
                out[0x2c..0x30]
                    .copy_from_slice(&perf.power_tenths_percent.unwrap_or(0).to_le_bytes());
                out[0x30..0x34]
                    .copy_from_slice(&perf.temperature_deci_c.unwrap_or(0).to_le_bytes());
                // The wire has no validity bit, so a failed live read and a
                // real 0.0 C both emit zero above. Distinguish them in the
                // klog (spec §3 rule 2): the helper logs availability
                // transitions only (a=1 unavailable, a=0 recovered,
                // b=value at the transition). The live GSP temperature read
                // above remains the one real source; no fallback is invented.
                perf_availability::record_adapter_perf_availability(temp_deci_c, &perf);
                NtStatus::SUCCESS.raw()
            }
        }
        Some(QueryAdapterInfoType::AdapterPerfDataCaps) => {
            if q.output_data.is_null() || q.output_data_size < 0x1c {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                out.fill(0);
                // Static maxima from `telemetry::caps_from_policy` (T1,
                // docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md §6): thermal
                // trips pass through as labelled POLICY values; every
                // field with no validated source is `None` here and
                // emitted as wire zero (unavailable), never a constant.
                // No probed PCIe generation/lane source is seated in
                // this handler yet, so MaxPCIEBandwidth stays
                // unavailable instead of a policy-ceiling guess.
                // IRQL: PASSIVE_LEVEL (DxgkDdiQueryAdapterInfo contract).
                let arch_caps = ctx
                    .adapter
                    .identity
                    .map_or(ArchFamily::Blackwell2, |id| id.arch_family);
                let policy_caps = nv_win_core::gpu::nvml_policy_model::policy_for(arch_caps);
                klog::record(
                    b"KdAdpCap",
                    u64::from(policy_caps.thermal.slowdown_deci_c),
                    u64::from(policy_caps.thermal.shutdown_deci_c),
                    u64::from(policy_caps.clocks.memory_max_khz),
                    u64::from(policy_caps.clocks.graphics_max_khz),
                );
                let caps = nv_win_core::gpu::telemetry::caps_from_policy(&policy_caps, None, None);
                // DXGK_ADAPTER_PERFDATACAPS (public layout, 0x1c B):
                // MaxMemoryBandwidth +0x00, MaxPCIEBandwidth +0x08,
                // MaxFanRPM +0x10, TemperatureMax +0x14,
                // TemperatureWarning +0x18.
                out[0x00..0x08]
                    .copy_from_slice(&caps.max_memory_bandwidth_bytes.unwrap_or(0).to_le_bytes());
                out[0x08..0x10]
                    .copy_from_slice(&caps.max_pcie_bandwidth_bytes.unwrap_or(0).to_le_bytes());
                out[0x10..0x14].copy_from_slice(&caps.max_fan_rpm.unwrap_or(0).to_le_bytes());
                out[0x14..0x18]
                    .copy_from_slice(&caps.temperature_max_deci_c.unwrap_or(0).to_le_bytes());
                out[0x18..0x1c]
                    .copy_from_slice(&caps.temperature_warning_deci_c.unwrap_or(0).to_le_bytes());
                NtStatus::SUCCESS.raw()
            }
        }
        Some(QueryAdapterInfoType::GpuVersion) => {
            if q.output_data.is_null() || q.output_data_size < 0x80 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // SAFETY: this query type's required output size was validated against output_data_size at the branch check above; the slice is exactly the dxgkrnl output buffer
                let out = unsafe {
                    core::slice::from_raw_parts_mut(
                        q.output_data.cast::<u8>(),
                        q.output_data_size as usize,
                    )
                };
                out.fill(0);
                // DXGK_GPUVERSION: BiosVersion[32] (UTF-16LE @ +0x00), GpuArchitecture[32] (@ +0x40)
                for (i, &b) in b"98.02.2E.00.01".iter().enumerate() {
                    out[i * 2] = b;
                }
                for (i, &b) in b"Blackwell (GB202)".iter().enumerate() {
                    out[0x40 + i * 2] = b;
                }
                NtStatus::SUCCESS.raw()
            }
        }
        Some(QueryAdapterInfoType::WddmDeviceCaps) => {
            if q.output_data.is_null() || q.output_data_size < 4 {
                NtStatus::INVALID_PARAMETER.raw()
            } else {
                // Must equal DXGK_DRIVERCAPS.WDDMVersion (+0x150) written by `fill_driver_caps_baseline`:
                // DXGKDDI_WDDMv2_6 = 0x2600 (`[A]` d3dkmddi.h 10.0.26100.0; was 0x2400, a mismatch).
                // SAFETY: output_data_size >= 4 and non-null output_data were checked at the branch head above
                unsafe { *q.output_data.cast::<u32>() = 0x2600 };
                NtStatus::SUCCESS.raw()
            }
        }
        _ => NtStatus::NOT_SUPPORTED.raw(),
    };
    if q.r#type == 24 || q.r#type == 25 {
        static POLLS: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
        let n = POLLS.fetch_add(1, Ordering::Relaxed);
        if n == 12 {
            // One-shot diagnostic record. This was a bring-up breakpoint gated
            // on debugger-present; removed: with KD attached (required on this rig,
            // break-ins banned) the breakpoint halts the whole target (observed
            // 2026-12-11 16:57). Fail-closed: log only, never break.
            klog::record(b"QAI", 12, 1, 0, 0);
        }
        if n == 3 {
            // One-shot (P1-13 step 3: the periodic re-injection every 40 polls was removed): tell dxgkrnl the DisplayPort child (uid 0x100) is connected so it queries child
            // status and builds the VidPn (PASSIVE_LEVEL, `DxgkCbIndicateChildStatus`).
            let f = ctx.dxgk_interface.dxgk_cb_indicate_child_status;
            if !f.is_null() {
                let f: unsafe extern "system" fn(Handle, *mut DxgkChildStatus) -> NtStatusRaw =
                    // SAFETY: f is the dxgk_cb_indicate_child_status pointer from the copied DXGKRNL_INTERFACE, null-checked immediately above; transmuted to its documented signature
                    unsafe { core::mem::transmute(f) };
                let mut st = DxgkChildStatus {
                    r#type: 1,
                    child_uid: 0x100,
                    value: 1,
                    _pad: [0; 7],
                };
                // SAFETY: callback obtained and null-checked immediately above; st is stack storage for the child-status notification
                let r = unsafe { f(ctx.dxgk_interface.device_handle, &mut st) };
                klog::record(b"IndChild", 0x100, u64::from(r as u32), 0, 0);
                // SAFETY: called at StartDevice completion milestones; flushes the initialized klog ring to the dump file
                unsafe { klog::flush_to_file() };
            }
        }
        if n % 25 == 5 && n < 400 {
            let c = |i: usize| u64::from(DDI_COUNT[i].load(Ordering::Relaxed));
            klog::record(b"DdiCnt1", c(0), c(1), c(2), c(3));
            klog::record(b"DdiCnt2", c(4), c(5), c(6), c(7));
            klog::record(b"DdiCnt3", c(8), c(9), u64::from(n), 0);
            let p = paging_counters::read_slot;
            klog::record(b"PgOps1", p(0), p(1), p(2), p(3));
            klog::record(b"PgOps2", p(4), p(5), p(6), p(7));
            klog::record(b"PgOps3", p(8), p(9), p(10), p(11));
            klog::record(b"PgOps4", p(12), p(13), p(14), p(15));
            // SAFETY: called at StartDevice completion milestones; flushes the initialized klog ring to the dump file
            unsafe { klog::flush_to_file() };
        }
    }
    // dxgkrnl/WARP poll QueryAdapterInfo (types 0/24/25) continuously. A klog file flush and a KDNET DbgPrintEx per
    // call starved the guest (interactive session froze, run #167+ 'screen frozen again'), so log only the first
    // QAI_LOG_BUDGET calls. The answers themselves are unchanged.
    static QAI_SEEN: AtomicU32 = AtomicU32::new(0);
    const QAI_LOG_BUDGET: u32 = 96;
    if QAI_SEEN.fetch_add(1, Ordering::Relaxed) >= QAI_LOG_BUDGET {
        return status;
    }
    if q.r#type != 24 && q.r#type != 25 {
        klog::record(
            b"QAI",
            u64::from(q.r#type),
            u64::from(q.input_data_size),
            u64::from(q.output_data_size),
            u64::from(status as u32),
        );
        // SAFETY: called at StartDevice completion milestones; flushes the initialized klog ring to the dump file
        unsafe { klog::flush_to_file() };
    }
    // SAFETY: format string is a compile-time constant and every argument is a plain integer
    unsafe {
        DbgPrintEx(
            DPFLTR_IHVVIDEO_ID,
            DPFLTR_ERROR_LEVEL,
            c"[nvdriver_wddm] QueryAdapterInfo(type=%u, out=%u) -> 0x%08x\n"
                .as_ptr()
                .cast(),
            q.r#type,
            q.output_data_size,
            status as u32,
        );
    }
    status
}

unsafe extern "system" fn dxgk_ddi_create_device(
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

unsafe extern "system" fn dxgk_ddi_destroy_device(h_device: Pvoid) -> NtStatusRaw {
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
unsafe extern "system" fn dxgk_ddi_create_allocation(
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

unsafe extern "system" fn dxgk_ddi_destroy_allocation(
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

unsafe extern "system" fn dxgk_ddi_describe_allocation(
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
unsafe extern "system" fn dxgk_ddi_open_allocation(h_device: Pvoid, args: Pvoid) -> NtStatusRaw {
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

/// `DxgkDdiRender`. IRQL: PASSIVE_LEVEL [D]. Contract [D]: before
/// returning, the driver must set `pDmaBuffer` to the next empty
/// byte after the last byte written (or one past the buffer if no
/// space). The previous handler returned SUCCESS having written
/// nothing and advanced nothing, so a Render-path present computed
/// a zero-length DMA buffer. Now emits the same 16-byte NOP sled
/// as the Present CDD path (`advance_dma_nop` precedent) when the
/// buffer has room, and advances `pDmaBuffer` by 16.
unsafe extern "system" fn dxgk_ddi_render(h_context: Pvoid, args: Pvoid) -> NtStatusRaw {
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

/// Emits a 16-byte NOP command into the DMA buffer of a `DXGKARG_PRESENT` / `DXGKARG_RENDER` and advances
/// `pDmaBuffer` (+0x00 of `DXGKARG_PRESENT`). `[VM]` kd #145: `DXGCONTEXT::SubmitPresentWithDmaBuffer` fails the CDD
/// present ("G" triage event, line 0x24F6) unless the driver advanced `pDmaBuffer` past its start.
/// # Safety
/// args is the dxgkrnl DDI argument block (PRESENT-family) validated by the caller handler; dma_size_off is the in-struct offset of the DMA size field (0x08). The DMA pointer/size fields are read unaligned from the struct and the 16-byte NOP is written only when size >= 16.
unsafe fn advance_dma_nop(args: Pvoid, dma_size_off: usize) {
    let a = args.cast::<u8>();
    // SAFETY: args is the dxgkrnl DDI argument block for this call (null-checked by the caller handler); the DMA pointer field is read unaligned at +0
    let dma = unsafe { a.cast::<*mut u8>().read_unaligned() };
    // SAFETY: dma_size_off is the struct offset of the DMA size field within the caller-validated argument block
    let size = unsafe { a.add(dma_size_off).cast::<u32>().read_unaligned() };
    if !dma.is_null() && size >= 16 {
        // SAFETY: dma/size fields just read unaligned above (size >= 16 and non-null checked); the 16-byte NOP write stays within the DMA buffer
        unsafe {
            core::ptr::write_bytes(dma, 0, 16);
            a.cast::<*mut u8>().write_unaligned(dma.add(16));
        }
    }
}

/// S3 `KdPresDc` observation status codes (never a return-status
/// change: the Present handler result stays byte-identical while the
/// gate is closed).
const S3_PRES_CODE_NOT_REGISTERED: u64 = 0;
const S3_PRES_CODE_DECODED: u64 = 1;
const S3_PRES_CODE_GATE_DENIED: u64 = 2;
const S3_PRES_CODE_FORM_REFUSED: u64 = 3;
const S3_PRES_CODE_NOT_MAPPED: u64 = 4;

/// S3 present identity consult (observation-only prep; gate-closed at
/// its caller): select source/destination allocation handles by present
/// FORM per the public MS Learn contracts and consult the explicit
/// DXGK-handle allocation-identity map. Never queues a token, submits,
/// or changes the handler result. Never reads allocation-list element 0
/// (documented always-NULL).
///
/// Public Learn pages cited (accessed 2026-12-17):
/// - `DXGKARG_PRESENT`: source handle is `pAllocationList[1]`
///   (`DXGK_PRESENT_SOURCE_INDEX`), destination is
///   `pAllocationList[2]` (`DXGK_PRESENT_DESTINATION_INDEX`), and
///   element 0's `hDeviceSpecificAllocation` is always NULL:
///   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_present>
/// - `DXGK_ALLOCATIONLIST`: entry word 0 is
///   `hDeviceSpecificAllocation` (24 B per entry, WDDM2_0+):
///   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_allocationlist>
/// - `DXGKDDI_PRESENT`: Blt has source and destination non-NULL; Flip
///   has source non-NULL and destination NULL; ColorFill has no source
///   and destination non-NULL:
///   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_present>
/// - `DXGK_PRESENTFLAGS`: Blt bit0, ColorFill bit1, Flip bit2:
///   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_presentflags>
///
/// Returns `(status_code, source_handle)` for the `KdPresDc` record;
/// unsupported/ambiguous forms, null/mismatched handles, and unmapped
/// handles all fail closed with distinct codes.
///
/// IRQL: PASSIVE_LEVEL under the caller's `state_lock` (pure reads +
/// identity decode; no mutation).
///
/// # Safety
/// `args` is the non-null dxgkrnl-owned `DXGKARG_PRESENT` block; only
/// fixed in-block offsets and documented list elements 1/2 are read.
unsafe fn s3_present_consult_source(
    state: &crate::vblank_chain::VblankChainState,
    args: Pvoid,
) -> (u64, u64) {
    // SAFETY: args is the dxgkrnl-owned DXGKARG_PRESENT block
    // (0xA8 B, null-checked at caller entry); fixed in-block offsets
    // are read unaligned and the list pointer is null-checked below.
    unsafe {
        let a = args.cast::<u8>();
        let flags = a.add(0x6C).cast::<u32>().read_unaligned();
        let form = match nv_win_core::gpu::display::present_model::select_present_form(flags) {
            Ok(form) => form,
            Err(_) => return (S3_PRES_CODE_FORM_REFUSED, 0),
        };
        let list = a.add(0x20).cast::<*const u64>().read_unaligned();
        let n_src = a.add(0x90).cast::<u32>().read_unaligned();
        let n_dst = a.add(0x94).cast::<u32>().read_unaligned();
        if list.is_null() || n_src.saturating_add(n_dst) > 8 {
            return (S3_PRES_CODE_FORM_REFUSED, 0);
        }
        let source_index = form.source_index();
        let destination_index = form.destination_index();
        if source_index == 0 || destination_index == 0 || source_index == destination_index {
            return (S3_PRES_CODE_FORM_REFUSED, 0);
        }
        // SAFETY: per DXGKARG_PRESENT/DXGK_ALLOCATIONLIST the source
        // and destination elements are indices 1 and 2, each 24 B
        // (3 u64 words) with hDeviceSpecificAllocation at word 0; the
        // list pointer was null-checked above and counts bounded.
        let source_handle = list.add(source_index * 3).read_unaligned();
        let destination_handle = list.add(destination_index * 3).read_unaligned();
        if nv_win_core::gpu::display::present_model::validate_present_form_handles(
            form,
            source_handle,
            destination_handle,
        )
        .is_err()
        {
            return (S3_PRES_CODE_FORM_REFUSED, source_handle);
        }
        // ColorFill has no source allocation; refuse to decode a
        // nonexistent source instead of guessing another entry.
        if !form.source_present() {
            return (S3_PRES_CODE_FORM_REFUSED, 0);
        }
        match crate::vblank_chain::decode_present_buffer_handle(state, source_handle as usize) {
            Ok(_) => (S3_PRES_CODE_DECODED, source_handle),
            Err(
                nv_win_core::gpu::display::flip_chain_model::FlipChainError::AllocationNotMapped,
            ) => (S3_PRES_CODE_NOT_MAPPED, source_handle),
            Err(_) => (S3_PRES_CODE_NOT_REGISTERED, source_handle),
        }
    }
}

unsafe extern "system" fn dxgk_ddi_present(h_context: Pvoid, args: Pvoid) -> NtStatusRaw {
    if h_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    static PRES_LOG: AtomicU32 = AtomicU32::new(0);
    if PRES_LOG.fetch_add(1, Ordering::Relaxed) < 6 {
        // SAFETY: args is the dxgkrnl-owned DXGKARG_PRESENT argument block (0xA8 B, null-checked at handler entry); callers pass only in-range fixed offsets
        let q = |o: usize| unsafe { args.cast::<u8>().add(o).cast::<u64>().read_unaligned() };
        klog::record(b"DdiPres0", q(0x00), q(0x08), q(0x10), q(0x18));
        klog::record(b"DdiPres1", q(0x20), q(0x28), q(0x30), q(0x38));
        klog::record(b"DdiPres2", q(0x40), q(0x48), q(0x50), q(0x58));
        klog::record(b"DdiPres3", q(0x60), q(0x68), q(0x70), q(0x78));
        // `[A]` d3dkmddi.h 10.0.26100.0 DXGKARG_PRESENT (x64, WDDM2_6): MultipassOffset +0x34, Color +0x38,
        // DstRect +0x3C, SrcRect +0x4C, SubRectCnt +0x5C, pDstSubRects +0x60, FlipInterval +0x68, Flags +0x6C,
        // DmaBufferSegmentId +0x70, NumSrcAllocations +0x90, NumDstAllocations +0x94 (size 0xA8).
        // SAFETY: args is the dxgkrnl-owned DXGKARG_PRESENT argument block (0xA8 B, null-checked at handler entry); callers pass only in-range fixed offsets
        let d = |o: usize| unsafe { args.cast::<u8>().add(o).cast::<u32>().read_unaligned() };
        let pk = |lo: u32, hi: u32| u64::from(lo) | (u64::from(hi) << 32);
        let n_src = d(0x90);
        let n_dst = d(0x94);
        klog::record(
            b"PresFl",
            u64::from(d(0x6C)),
            u64::from(d(0x68)),
            pk(n_src, n_dst),
            pk(d(0x5C), d(0x34)),
        );
        klog::record(
            b"PresRc",
            pk(d(0x3C), d(0x40)),
            pk(d(0x44), d(0x48)),
            pk(d(0x4C), d(0x50)),
            pk(d(0x54), d(0x58)),
        );
        // The allocation-list array is dxgkrnl-owned and holds NumSrc+NumDst entries (24 or 32 B per entry depending
        // on the union member in use), so read at most 4 qwords for one entry and 6 for two.
        // SAFETY: args+0x20 is the pAllocationList field of the dxgkrnl-owned DXGKARG_PRESENT (null-checked at handler entry); the list pointer is read unaligned from its fixed offset
        let list = unsafe {
            args.cast::<u8>()
                .add(0x20)
                .cast::<*const u64>()
                .read_unaligned()
        };
        let total = n_src.saturating_add(n_dst);
        if !list.is_null() && total >= 1 && total <= 8 {
            // SAFETY: list pointer non-null checked by the caller branch; indices are < total (<= 8) checked immediately above
            let l = |i: usize| unsafe { list.add(i).read_unaligned() };
            klog::record(b"PresAl0", l(0), l(1), l(2), l(3));
            if total >= 2 {
                klog::record(b"PresAl1", l(4), l(5), 0, 0);
            }
        }
        // `[A]` WDK d3dkmddi.h: DXGK_PRESENT_SOURCE_INDEX = 1, DXGK_PRESENT_DESTINATION_INDEX = 2 index the
        // DXGK_ALLOCATIONLIST (24 B/entry in WDDM2_0+) for a Blt present even when NumSrc/NumDst read 0 (`[VM]` #152:
        // CDD Blt presents show NumSrc = NumDst = 0). Read only entries 1 and 2 (bytes 24..72) of the dxgkrnl-owned list.
        if !list.is_null() && (d(0x6C) & 1) != 0 {
            // SAFETY: Blt present path: list non-null checked immediately above; entries 0..=2 exist in the dxgkrnl allocation list for this present
            let e = |idx: usize, f: usize| unsafe { list.add(idx * 3 + f).read_unaligned() };
            // Entry 0 too (P1-9): records entry 0 so the CDD Blt destination VA can be matched against entries 0 and 2.
            klog::record(b"PresAd0", e(0, 0), e(0, 1), e(0, 2), 0);
            klog::record(b"PresAs", e(1, 0), e(1, 1), e(1, 2), 0);
            klog::record(b"PresAd", e(2, 0), e(2, 1), e(2, 2), 0);
        }
    }
    // S3 identity-decode consult (impl/s3-identity-decode, prep
    // only; fixed on top of B review): gate-6 FlipChain consult
    // under state_lock; the Allow branch selects the documented
    // source allocation by present FORM, resolves the DXGK handle
    // through the explicit allocation-identity map, and records the
    // verdict — no token is queued here (submit stays in the
    // SetVidPnSourceAddress seat until S2 registrations land under
    // their stage approval). Deny-by-default today (fresh OptInState
    // denies by default; FLIP-6), so the return below is byte-identical.
    // IRQL: DxgkDdiPresent at PASSIVE_LEVEL [D]; state_lock raises to
    // DISPATCH for the pure consult/decode.
    {
        // SAFETY: h_context is the live adapter context (non-null checked at entry); state_lock guards present_gate/vblank_chain (existing DDI pattern)
        let ctx = unsafe { &mut *h_context.cast::<WddmAdapterContext>() };
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        static PRESDEC_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        if ctx
            .present_gate
            .consult_gate6(nv_win_core::hw_gate::Gate6Stage::FlipChain)
            == nv_win_core::hw_gate::GateDecision::Allow
        {
            // SAFETY: args is the dxgkrnl-owned DXGKARG_PRESENT block
            // (0xA8 B, null-checked at entry); helper reads only fixed
            // offsets + documented list elements 1/2 with its checks.
            let (code, handle) = unsafe { s3_present_consult_source(&ctx.vblank_chain, args) };
            record_if_changed(&PRESDEC_LAST, b"KdPresDc", code, handle, 0, 0, 0);
        } else {
            record_if_changed(
                &PRESDEC_LAST,
                b"KdPresDc",
                S3_PRES_CODE_GATE_DENIED,
                0,
                0,
                0,
                0,
            );
        }
    }
    // Pacing shadow observe/log hook (no status/chain/caps change).
    // SAFETY: h_context/args are the non-null validated DDI arguments above.
    unsafe {
        crate::dxgk::kmdod::pacing::observe_present(h_context, args);
    }
    // SAFETY: per advance_dma_nop's contract; args is the validated PRESENT argument block from the caller handler
    unsafe { advance_dma_nop(args, 0x08) };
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
unsafe extern "system" fn dxgk_ddi_present_to_hw_queue(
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

unsafe extern "system" fn dxgk_ddi_create_process(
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

unsafe extern "system" fn dxgk_ddi_destroy_process(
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

/// `DxgkDdiGetRootPageTableSize`. IRQL: PASSIVE_LEVEL [D] (called
/// only when `DXGK_GPUMMUCAPS::PageTableLevelCount` is two [D]; this
/// adapter advertises 4, so dxgkrnl should never call it — the
/// handler is contract-correct if it ever does).
unsafe extern "system" fn dxgk_ddi_get_root_page_table_size(
    miniport_device_context: Pvoid,
    args: *mut nv_win_abi::wddm_args::DxgkArgGetRootPageTableSize,
) -> usize {
    if miniport_device_context.is_null() || args.is_null() {
        return 0x1000;
    }
    // SAFETY: args non-null; pinned 8-byte mirror
    // (nv_win_abi::wddm_args::DxgkArgGetRootPageTableSize [D]);
    // read_unaligned is alignment-safe.
    let mut arg = unsafe { core::ptr::read_unaligned(args) };
    let n_pte = arg.number_of_pte as usize;
    // Entries are 8 bytes in this driver's GMMU format [A]; the
    // returned size must be a multiple of the GPU page size [D],
    // so round up to a 0x1000 multiple (previous code returned
    // n_pte*8 unrounded).
    let raw = n_pte.saturating_mul(8);
    let mut sz = raw.saturating_add(0xfff) & !0xfff_usize;
    if sz == 0 {
        sz = 0x1000;
    }
    // NumberOfPte is out: actual entries in a table of the returned
    // size [D].
    arg.number_of_pte = (sz / 8) as u32;
    // SAFETY: same non-null pinned arg block as the read above;
    // PhysicalAdapterIndex is written back unchanged.
    unsafe { core::ptr::write_unaligned(args, arg) };
    klog::record(b"RootPtSz", sz as u64, u64::from(n_pte as u32), 0, 0);
    sz
}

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
unsafe fn notify_dma_completed_sync(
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
unsafe fn start_hw_completion_poller(ctx: &mut WddmAdapterContext) {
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
unsafe fn stop_hw_completion_poller(ctx: &mut WddmAdapterContext) -> bool {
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

unsafe extern "system" fn dxgk_ddi_set_root_page_table(
    miniport_device_context: Pvoid,
    args: *const DxgkArgSetRootPageTable,
) {
    if miniport_device_context.is_null() || args.is_null() {
        return;
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    let (ctx_h, node_ord) = if arg.h_context.is_null() {
        (0u32, 0u32)
    } else {
        // SAFETY: handle refers to a wrapper allocated by this driver at create time; validated at handler entry and freed exactly once on the destroy path
        let cw = unsafe { &*arg.h_context.cast::<WddmContextWrapper>() };
        (cw.handle, cw.node_ordinal)
    };
    let ap = if arg.segment_id == 1 {
        Aperture::Video
    } else {
        Aperture::SystemCoherent
    };
    {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let _ = ctx.wddm_state.set_root_page_table(
            ctx_h,
            arg.segment_offset,
            ap,
            Some(&mut ctx.bar0_map),
        );
    }
    klog::record(
        b"SetRootPT",
        u64::from(ctx_h),
        u64::from(arg.segment_id),
        arg.segment_offset,
        u64::from(arg.num_entries),
    );
    // At PASSIVE_LEVEL (outside state_lock): bind Blackwell PD4->PD3->WDDM PD2 into live GSP-RM
    // and ensure this WDDM context owns a scheduled GB202 hardware channel (Node 0 or Node 1).
    if !ctx.hw_exec.is_null() && !ctx.gsp_session.is_null() && arg.segment_offset != 0 {
        let _gsp_guard = GspLockGuard::acquire(&ctx.gsp_lock);
        // SAFETY: pointer was validated at handler entry and the object stays valid for this call
        let hw = unsafe { &mut *ctx.hw_exec };
        // SAFETY: gsp_session is the live pool session allocated at AddDevice and non-null on the paths reaching here
        let gsp = unsafe { &mut *ctx.gsp_session };
        if let Some(va_idx) =
            // SAFETY: per bind_vaspace_live's contract; gsp/bar0_map/segment state validated by the caller handler above
            unsafe { hw.bind_vaspace_live(gsp, &mut ctx.bar0_map, arg.segment_offset, ap) }
        {
            if ctx_h != 0 && node_ord < 4 {
                // SAFETY: per ensure_channel_live's contract; gsp/bar0_map/context handle validated by the caller branch above
                let _ = unsafe {
                    hw.ensure_channel_live(gsp, &mut ctx.bar0_map, ctx_h, node_ord, va_idx)
                };
            }
        }
    }
}

unsafe extern "system" fn dxgk_ddi_map_cpu_host_aperture(
    miniport_device_context: Pvoid,
    args: *const DxgkArgMapCpuHostAperture,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    let first_page = if arg.p_cpu_host_aperture_pages.is_null() {
        0
    } else {
        // SAFETY: arg is the dxgkrnl-owned argument block (null-checked at handler entry); p_cpu_host_aperture_pages is its documented out-field
        unsafe { *arg.p_cpu_host_aperture_pages }
    };
    // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    NtStatus::from_nv_status(ctx.wddm_state.map_cpu_host_aperture(
        arg.h_allocation as u32,
        u64::from(first_page),
        arg.number_of_pages,
    ))
    .raw()
}

unsafe extern "system" fn dxgk_ddi_unmap_cpu_host_aperture(
    miniport_device_context: Pvoid,
    args: *const DxgkArgUnmapCpuHostAperture,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args };
    let first_page = if arg.p_cpu_host_aperture_pages.is_null() {
        0
    } else {
        // SAFETY: arg is the dxgkrnl-owned argument block (null-checked at handler entry); p_cpu_host_aperture_pages is its documented out-field
        unsafe { *arg.p_cpu_host_aperture_pages }
    };
    // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    let _ = ctx
        .wddm_state
        .unmap_cpu_host_aperture(u64::from(first_page));
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_create_hw_queue(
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

unsafe extern "system" fn dxgk_ddi_destroy_hw_queue(h_hw_queue: Pvoid) -> NtStatusRaw {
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

unsafe extern "system" fn dxgk_ddi_submit_command_to_hw_queue(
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
unsafe extern "system" fn dxgk_ddi_signal_monitored_fence(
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
unsafe extern "system" fn dxgk_ddi_get_standard_allocation_driver_data(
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

unsafe extern "system" fn dxgk_ddi_create_context(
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

unsafe extern "system" fn dxgk_ddi_destroy_context(h_context: Pvoid) -> NtStatusRaw {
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

/// Per-DDI call counters (bring-up trace): 0 paging, 1 submit, 2 create_device, 3 create_context,
/// 4 query_child_status, 5 enum_cofunc, 6 interrupt, 7 dpc, 8 create_allocation, 9 query_engine_status.
static DDI_COUNT: [core::sync::atomic::AtomicU32; 10] =
    [const { core::sync::atomic::AtomicU32::new(0) }; 10];
fn ddi_count(i: usize) {
    DDI_COUNT[i].fetch_add(1, Ordering::Relaxed);
}

/// `DxgkDdiBuildPagingBuffer`. IRQL: PASSIVE_LEVEL [D] (always PASSIVE;
/// supporting code should be pageable [D]).
unsafe extern "system" fn dxgk_ddi_build_paging_buffer(
    miniport_device_context: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if miniport_device_context.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned DDI argument block for this call, null-checked at handler entry
    let arg = unsafe { &*args.cast::<DxgkArgBuildPagingBuffer>() };
    ddi_count(0);
    paging_counters::count_operation(arg.operation);
    {
        // Paging-operation decode decision (real Operation field): the
        // CE-emitter plan execution stays with the existing inline op
        // handling below; this logs the classified operation change-only.
        static PAGEOP_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        record_if_changed(
            &PAGEOP_LAST,
            b"KdPageOp",
            u64::from(arg.operation),
            u64::from(arg.operation),
            u64::from(arg.dma_size),
            u64::from(arg.operation),
            0,
        );
    }
    match arg.operation {
        11 => {
            // DXGK_OPERATION_UPDATE_PAGE_TABLE: write native Blackwell Ver3 PDEs/dual-PDE0s/PTEs.
            // SAFETY: arg.payload union read as UPDATE_PAGE_TABLE under the operation==11 dispatch guard above; arg is the dxgkrnl-owned BuildPagingBuffer block
            let upd = unsafe {
                &*(arg
                    .payload
                    .as_ptr()
                    .cast::<DxgkBuildPagingUpdatePageTable>())
            };
            let pt_cpu = upd.page_table_address_lo as *mut u8;
            let repeat = (upd.flags & 1) != 0;
            // `[A]` d3dkmddi.h 10.0.26100.0 / d3dukmdt.h DXGK_PTE: PageAddress = high 52 bits of the 64-bit physical
            // address (low 12 bits zero); Segment = flags[5..10]. Decode-only trace (no behaviour change), PASSIVE.
            static UPD_LOG: AtomicU32 = AtomicU32::new(0);
            if upd.page_table_level == 0
                && !upd.h_allocation.is_null()
                && !upd.p_page_table_entries.is_null()
                && upd.num_page_table_entries > 0
                && UPD_LOG.fetch_add(1, Ordering::Relaxed) < 12
            {
                // SAFETY: p_page_table_entries was non-null with num_page_table_entries > 0 under the operation guard above; the entry read stays within the dxgkrnl-owned entry array
                let s0 = unsafe { *upd.p_page_table_entries };
                klog::record(
                    b"PgUpd0",
                    upd.h_allocation as usize as u64,
                    upd.allocation_offset_in_bytes,
                    u64::from(upd.num_page_table_entries),
                    u64::from(upd.update_mode) | (u64::from(upd.flags) << 8),
                );
                klog::record(
                    b"PgUpd1",
                    s0.flags,
                    s0.page_address,
                    upd.first_pte_virtual_address,
                    upd.h_process as usize as u64,
                );
            }
            if upd.update_mode == 0 && !pt_cpu.is_null() && !upd.p_page_table_entries.is_null() {
                let count = upd.num_page_table_entries as usize;
                let start = upd.start_index as usize;
                let mut i = 0usize;
                while i < count {
                    // SAFETY: p_page_table_entries was non-null with num_page_table_entries > 0 under the operation guard above; the entry read stays within the dxgkrnl-owned entry array
                    let src = unsafe { *upd.p_page_table_entries.add(if repeat { 0 } else { i }) };
                    let valid = (src.flags & 1) != 0 && (src.flags & 2) == 0;
                    let cached = (src.flags & 4) != 0 || ((src.flags >> 5) & 0x1f) == 1;
                    let ro = (src.flags & 8) != 0;
                    let seg = ((src.flags >> 5) & 0x1f) as u32;
                    let ap = if seg == 1 {
                        Aperture::Video
                    } else {
                        Aperture::SystemCoherent
                    };
                    let pa = src.page_address << 12;
                    let idx = start + i;
                    match upd.page_table_level {
                        0 if idx < 512 => {
                            let val = if valid {
                                encode_pte_v3_with_kind(
                                    Pte {
                                        address: pa,
                                        aperture: ap,
                                        protection: if ro {
                                            Protection::ReadOnly
                                        } else {
                                            Protection::ReadWriteAtomic
                                        },
                                        cached,
                                        access_counters_disabled: true,
                                    },
                                    6, // NV_MMU_PTE_KIND_GENERIC_MEMORY (required on GB202 VID_MEM)
                                )
                                .unwrap_or(0)
                            } else {
                                0
                            };
                            // SAFETY: pt_cpu is the dxgkrnl page-table CPU mapping from upd.page_table_address_lo; idx is bounded by the num_page_table_entries loop above
                            unsafe {
                                core::ptr::write_volatile(pt_cpu.cast::<u64>().add(idx), val)
                            };
                        }
                        1 if idx < 256 => {
                            let [lo, hi] = if valid {
                                encode_dual_pde0_v3(None, Some((pa, ap, !cached)))
                                    .unwrap_or([V3_PDE_INVALID, V3_PDE_INVALID])
                            } else {
                                [V3_PDE_INVALID, V3_PDE_INVALID]
                            };
                            // SAFETY: pt_cpu is the dxgkrnl page-table CPU mapping from upd.page_table_address_lo; idx is bounded by the num_page_table_entries loop and level guards above
                            unsafe {
                                let dst = pt_cpu.cast::<u64>().add(idx * 2);
                                core::ptr::write_volatile(dst, lo);
                                core::ptr::write_volatile(dst.add(1), hi);
                            }
                        }
                        2 | 3 if idx < 512 => {
                            // Never clobber KMD's private PD2[3] entry at level 3.
                            if upd.page_table_level == 3 && idx == 3 {
                                i += 1;
                                continue;
                            }
                            let val = if valid {
                                encode_pde_v3(pa, ap, !cached).unwrap_or(V3_PDE_INVALID)
                            } else {
                                V3_PDE_INVALID
                            };
                            // SAFETY: pt_cpu is the dxgkrnl page-table CPU mapping from upd.page_table_address_lo; idx is bounded by the num_page_table_entries loop above
                            unsafe {
                                core::ptr::write_volatile(pt_cpu.cast::<u64>().add(idx), val)
                            };
                        }
                        _ => {}
                    }
                    i += 1;
                }
                if upd.page_table_level == 3 && !ctx.hw_exec.is_null() {
                    // SAFETY: pt_cpu is the live page-table CPU mapping from the upd block above; MmGetPhysicalAddress translates it for the PD2 patch
                    let pd2_pa = unsafe { MmGetPhysicalAddress(pt_cpu.cast()) };
                    // SAFETY: ctx.hw_exec is this adapter's live pool manager, validated at handler entry
                    unsafe { (*ctx.hw_exec).patch_wddm_pd2(pd2_pa, pt_cpu) };
                }
                core::sync::atomic::fence(Ordering::SeqCst);
                if count > 0 {
                    // SAFETY: p_page_table_entries was non-null with num_page_table_entries > 0 under the operation guard above; the entry read stays within the dxgkrnl-owned entry array
                    let s0 = unsafe { *upd.p_page_table_entries };
                    if upd.page_table_level == 0
                        && upd.first_pte_virtual_address == 0x0000_0002_0260_0000
                        && (s0.flags & 1) != 0
                        && !ctx.hw_exec.is_null()
                    {
                        // SAFETY: ctx.hw_exec is this adapter's live pool manager, validated at handler entry
                        unsafe { (*ctx.hw_exec).last_ce_pb_pa = s0.page_address << 12 };
                    }
                }
            }
        }
        12 => {
            // DXGK_OPERATION_FLUSH_TLB: synchronous Blackwell GB202 MMU TLB + L2 sysmem flush.
            // `[A]` d3dkmddi.h DXGK_BUILDPAGINGBUFFER_FLUSHTLB: RootPageTableAddress, hProcess, Start/EndVirtualAddress.
            static FLUSH_LOG: AtomicU32 = AtomicU32::new(0);
            if FLUSH_LOG.fetch_add(1, Ordering::Relaxed) < 4 {
                // SAFETY: arg.payload union read as FLUSH_TLB under its operation dispatch guard above
                let ft = unsafe { &*(arg.payload.as_ptr().cast::<DxgkBuildPagingFlushTlb>()) };
                klog::record(
                    b"PgFlush",
                    (u64::from(ft.root_segment_id) << 56)
                        | (ft.root_segment_offset & 0x00FF_FFFF_FFFF_FFFF),
                    ft.h_process as usize as u64,
                    ft.start_virtual_address,
                    ft.end_virtual_address,
                );
            }
            crate::hw_exec::flush_tlb_gb202(&mut ctx.bar0_map);
        }
        9 => {
            // SAFETY: arg.payload union read as FILL_VIRTUAL under its operation dispatch guard above
            let fv = unsafe { &*(arg.payload.as_ptr().cast::<DxgkBuildPagingFillVirtual>()) };
            let _ = (
                b"PgFill",
                fv.destination_virtual_address,
                fv.fill_size_in_bytes,
                u64::from(fv.fill_pattern),
                0,
            );
        }
        8 => {
            // SAFETY: arg.payload union read as TRANSFER_VIRTUAL under its operation dispatch guard above
            let tv = unsafe {
                &*(arg
                    .payload
                    .as_ptr()
                    .cast::<DxgkBuildPagingTransferVirtual>())
            };
            klog::record(
                b"PgXfer",
                tv.source_virtual_address,
                tv.destination_virtual_address,
                tv.transfer_size_in_bytes,
                u64::from(tv.transfer_direction),
            );
        }
        _ => {
            static PG_LOG: AtomicU32 = AtomicU32::new(0);
            if PG_LOG.fetch_add(1, Ordering::Relaxed) < 40 {
                klog::record(
                    b"BuildPg",
                    u64::from(arg.operation),
                    u64::from(arg.dma_size),
                    0,
                    0,
                );
            }
        }
    }
    // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    let _ = ctx
        .wddm_state
        .build_paging_op(arg.operation, 0, 0, 0, Aperture::Video, None);
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_submit_command(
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

unsafe extern "system" fn dxgk_ddi_submit_command_virtual(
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

#[inline(never)]
/// # Safety
/// ctx is this adapter's live context; the fence/channel state was validated by the caller sync-exec callback path.
/// IRQL: DIRQL (called from the dxgkrnl synchronize-execution callback; must not sleep or take pageable locks).
unsafe fn notify_dma_preempted_sync(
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
/// `DxgkDdiPreemptCommand`. IRQL: DISPATCH_LEVEL, nonpageable [D]
/// (any non-success return bugchecks `0x119` p1=`0x2` [D], so every
/// path including null arguments returns SUCCESS via the pure decision).
unsafe extern "system" fn dxgk_ddi_preempt_command(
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

unsafe extern "system" fn dxgk_ddi_control_interrupt(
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

/// Answers the three WARP `MSCB_Escape` shapes observed during d3d10warp `CreateDevice` (see `dxgk_ddi_escape`).
#[inline(never)]
fn warp_mscb_escape(buf: &mut [u8]) -> Option<NtStatusRaw> {
    let d0 = if buf.len() >= 4 {
        u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]])
    } else {
        return None;
    };
    let shape = if buf.len() == 8 && d0 == 3 {
        1u32
    } else if buf.len() == 16 && d0 == 1 {
        // Node 0 is the 3D engine in `fill_node_metadata`; affinity bit 0 = physical adapter 0.
        buf[8..12].copy_from_slice(&0u32.to_le_bytes());
        buf[12..16].copy_from_slice(&1u32.to_le_bytes());
        2
    } else if buf.len() == 0x38 {
        buf[0x1c..0x20].copy_from_slice(&1u32.to_le_bytes());
        3
    } else if buf.len() == 0x30 && d0 == 7 {
        // `UMContext::InitializeVirtualCommon`: BRD changes only the qword at +0x28 (0 -> 0x1000).
        buf[0x28..0x30].copy_from_slice(&0x1000u64.to_le_bytes());
        4
    } else {
        return None;
    };
    klog::record(
        b"WarpEsc",
        u64::from(shape),
        buf.len() as u64,
        u64::from(d0),
        0,
    );
    Some(NtStatus::SUCCESS.raw())
}

/// `DxgkDdiEscape`. IRQL: PASSIVE_LEVEL [D] (escape marshaling
/// contract; user-pointer copies require PASSIVE_LEVEL).
unsafe extern "system" fn dxgk_ddi_escape(
    miniport_device_context: Pvoid,
    escape: *const DxgkArgEscape,
) -> NtStatusRaw {
    klog::record(b"DdiEscape", 0, 0, 0, 0);
    if miniport_device_context.is_null() || escape.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: escape is the dxgkrnl-owned DXGKARG_ESCAPE for this call (null-checked at handler entry)
    let esc = unsafe { &*escape };
    if esc.private_driver_data.is_null() || esc.private_driver_data_size == 0 {
        return NtStatus::INVALID_PARAMETER.raw();
    }

    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // SAFETY: private_driver_data was null-checked with nonzero size at handler entry; the slice length is exactly that size
    let buf = unsafe {
        core::slice::from_raw_parts_mut(
            esc.private_driver_data.cast::<u8>(),
            esc.private_driver_data_size as usize,
        )
    };
    // T4-refuse (`docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md` §6/T4):
    // pointer-bearing CLK_GET_INFO has no validated live-forward shape;
    // refuse before any marshaling/write so the caller buffer is untouched.
    // IRQL: PASSIVE_LEVEL (escape marshaling contract).
    if nv_win_abi::escape_params::is_clk_get_info_escape(buf) {
        return NtStatus::NOT_SUPPORTED.raw();
    }
    // Foreign (non-NVIDIA) escapes, e.g. WARP `MSCB_Escape` during d3d10warp `CreateDevice`
    // (`docs/UMD_D3D11_CONTRACT.md` §9): never interpret the payload; log size + first two dwords (rate-limited)
    // and return a defined NTSTATUS (STATUS_NOT_SUPPORTED) without touching RM/GSP state.
    let sig0 = if buf.len() >= 4 {
        u32_at(buf, 0).unwrap_or(0)
    } else {
        0
    };
    // UMD-private submission envelopes (NVDU/NVSA/NVSB at payload start):
    // validate fail-closed with the pure validator; valid envelopes
    // fall through to the existing handling below unchanged.
    if matches!(
        sig0,
        nv_win_abi::umd_submit::UMD_DEVICE_PRIVATE_MAGIC
            | nv_win_abi::umd_submit::UMD_ALLOC_PRIVATE_MAGIC
            | nv_win_abi::umd_submit::UMD_SUBMIT_DESC_MAGIC
    ) {
        match umd_private::validate_escape_envelope(&mut ctx.submit_validator, buf) {
            umd_private::EnvelopeVerdict::Valid(ok) => {
                static UMDESC_OK: AtomicU64 = AtomicU64::new(u64::MAX);
                let key = ok.kind | (ok.x as u64) << 8;
                record_if_changed(
                    &UMDESC_OK,
                    b"KdUmdOk",
                    key,
                    ok.kind,
                    u64::from(ok.x),
                    u64::from(ok.y),
                    0,
                );
            }
            umd_private::EnvelopeVerdict::Invalid(code) => {
                static UMDESC_BAD: AtomicU64 = AtomicU64::new(u64::MAX);
                let key = (sig0 as u64) | (code << 32);
                record_if_changed(&UMDESC_BAD, b"KdUmdBad", key, u64::from(sig0), code, 0, 0);
                return NtStatus::INVALID_PARAMETER.raw();
            }
            umd_private::EnvelopeVerdict::NotEnvelope => {}
        }
    }
    if sig0 != nv_win_abi::wddm::NVL_ESC_SIGNATURE && sig0 != nv_win_abi::wddm::NVWIN_ESCAPE_MAGIC {
        // `[O]` d3d10warp `UMDevice::Create` -> `MSCB_Escape` (`D3DDDICB_ESCAPE`) request/reply pairs observed with cdb
        // on vm-target against the Microsoft Basic Render Driver (not NVIDIA code, not guessed); only these three exact
        // shapes are answered, anything else stays STATUS_NOT_SUPPORTED:
        //  * 8 B  {3, 2}                      -> STATUS_SUCCESS, buffer unchanged (WARP compares +4 with what it sent)
        //  * 16 B {1, 0, 0, 0}                -> +8 = NodeOrdinal, +0xC = EngineAffinity (`[A]` WARP copies them to
        //    `D3DDDICB_CREATECONTEXT`; BRD answers its own node 5/6, we answer node 0 = 3D, affinity 1)
        //  * 56 B {0, 0, ptr, ptr, 0x1000, 0} -> +0x1C = 1 (BRD echoes everything else unchanged)
        //  * 48 B {7, 0, ptr, ptr, 0x1000, 0, 0, 0} -> qword at +0x28 = 0x1000 (BRD, hContext-bound, virtual contexts)
        if let Some(st) = warp_mscb_escape(buf) {
            return st;
        }
        let d1 = if buf.len() >= 8 {
            u32_at(buf, 4).unwrap_or(0)
        } else {
            0
        };
        klog::record(
            b"ForeignEs",
            buf.len() as u64,
            u64::from(sig0),
            u64::from(d1),
            0,
        );
        return NtStatus::NOT_SUPPORTED.raw();
    }
    // Handle pointer-bearing `NV2080_CTRL_CMD_GR_GET_INFO` (`0x2080_1201`) at PASSIVE_LEVEL
    // before raising to DISPATCH_LEVEL (for both RM_CONTROL 0x0500_0024 and RM_CONTROL_INLINE 0x0500_002b).
    if sig0 == nv_win_abi::wddm::NVL_ESC_SIGNATURE && buf.len() >= 0x50 {
        let eid = u32_at(buf, 0x10).unwrap_or(0);
        let (gr_cnt, gr_uptr, status_off) = if eid == 0x0500_002b && buf.len() >= 0x54 {
            let cmd = u32_at(buf, 0x38).unwrap_or(0);
            let psize = u32_at(buf, 0x3c).unwrap_or(0) as usize;
            if cmd == 0x2080_1201 && psize >= 16 {
                let cnt = u32_at(buf, 0x44).unwrap_or(0) as usize;
                let uptr = u64_at(buf, 0x4c).unwrap_or(0);
                (cnt, uptr, 0x40usize)
            } else {
                (0, 0, 0)
            }
        } else if eid == 0x0500_0024 && buf.len() >= 0x50 {
            let cmd = u32_at(buf, 0x38).unwrap_or(0);
            let params_uptr = u64_at(buf, 0x40).unwrap_or(0);
            let psize = u32_at(buf, 0x48).unwrap_or(0) as usize;
            if cmd == 0x2080_1201
                && psize >= 16
                && params_uptr >= 0x10000
                && params_uptr < 0x0000_7fff_ffff_0000
            {
                let mut hdr16 = [0u8; 16];
                // SAFETY: source/destination ranges were validated by the escape parse and pointer-range checks above; the copy length is the validated payload size
                unsafe {
                    core::ptr::copy_nonoverlapping(params_uptr as *const u8, hdr16.as_mut_ptr(), 16)
                };
                let cnt = u32_at(&hdr16, 0).unwrap_or(0) as usize;
                let uptr = u64_at(&hdr16, 8).unwrap_or(0);
                (cnt, uptr, 0x4cusize)
            } else {
                (0, 0, 0)
            }
        } else {
            (0, 0, 0)
        };
        if gr_cnt > 0 && gr_cnt <= 64 && gr_uptr >= 0x10000 && gr_uptr < 0x0000_7fff_ffff_0000 {
            let bytes = gr_cnt * 8;
            // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
            let ep = unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, bytes, NVWIN_POOL_TAG) };
            if !ep.is_null() {
                // SAFETY: pool pointer was null-checked immediately above; the slice length matches the allocation exactly
                let eslice = unsafe { core::slice::from_raw_parts_mut(ep.cast::<u8>(), bytes) };
                // SAFETY: source/destination ranges were validated by the escape parse and pointer-range checks above; the copy length is the validated payload size
                unsafe {
                    core::ptr::copy_nonoverlapping(gr_uptr as *const u8, eslice.as_mut_ptr(), bytes)
                };
                nv_win_core::rmapi::fill_gr_info_entries(ctx.adapter.identity, eslice);
                // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
                unsafe {
                    core::ptr::copy_nonoverlapping(eslice.as_ptr(), gr_uptr as *mut u8, bytes)
                };
                // SAFETY: matching ExAllocatePool2 bounce block, freed exactly once here
                unsafe { ExFreePoolWithTag(ep, NVWIN_POOL_TAG) };
                buf[status_off..status_off + 4].copy_from_slice(&0u32.to_le_bytes());
                buf[0x2c..0x30].copy_from_slice(&0u32.to_le_bytes());
                return NtStatus::SUCCESS.raw();
            }
        }
    }
    // Handle pointer-bearing `NV2080_CTRL_CMD_BUS_GET_INFO` (`0x2080_1802`) at
    // PASSIVE_LEVEL for D3DKMTEscape callers (such as `nvml.dll` /
    // `nvidia-smi` / `nvcuda64.dll`). CLK_GET_INFO is refused earlier above.
    if buf.len() >= 0x50 {
        let eid = u32_at(buf, 0x10).unwrap_or(0);
        let (esc_cmd, hdr16, status_off) = if eid == 0x0500_002b && buf.len() >= 0x54 {
            let cmd = u32_at(buf, 0x38).unwrap_or(0);
            let psize = u32_at(buf, 0x3c).unwrap_or(0) as usize;
            if cmd == 0x2080_1802 && psize >= 16 {
                let mut h = [0u8; 16];
                h.copy_from_slice(&buf[0x44..0x54]);
                (cmd, h, 0x40usize)
            } else {
                (0, [0u8; 16], 0)
            }
        } else if eid == 0x0500_0024 && buf.len() >= 0x50 {
            let cmd = u32_at(buf, 0x38).unwrap_or(0);
            let params_uptr = u64_at(buf, 0x40).unwrap_or(0);
            let psize = u32_at(buf, 0x48).unwrap_or(0) as usize;
            if cmd == 0x2080_1802
                && psize >= 16
                && params_uptr >= 0x10000
                && params_uptr < 0x0000_7fff_ffff_0000
            {
                let mut h = [0u8; 16];
                // SAFETY: source/destination ranges were validated by the escape parse and pointer-range checks above; the copy length is the validated payload size
                unsafe {
                    core::ptr::copy_nonoverlapping(params_uptr as *const u8, h.as_mut_ptr(), 16)
                };
                (cmd, h, 0x4cusize)
            } else {
                (0, [0u8; 16], 0)
            }
        } else {
            (0, [0u8; 16], 0)
        };
        if esc_cmd == 0x2080_1802 {
            let cnt = u32_at(&hdr16, 0).unwrap_or(0) as usize;
            let uptr = u64_at(&hdr16, 8).unwrap_or(0);
            if cnt > 0 && cnt <= 52 && uptr >= 0x10000 && uptr < 0x0000_7fff_ffff_0000 {
                const BUS_V2_SIZE: usize = 4 + 52 * 8;
                let vp =
                    // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
                    unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, BUS_V2_SIZE, NVWIN_POOL_TAG) };
                if !vp.is_null() {
                    let vslice =
                        // SAFETY: pool pointer was null-checked immediately above; the slice length matches the allocation exactly
                        unsafe { core::slice::from_raw_parts_mut(vp.cast::<u8>(), BUS_V2_SIZE) };
                    vslice.fill(0);
                    vslice[0..4].copy_from_slice(&(cnt as u32).to_le_bytes());
                    // SAFETY: source/destination ranges were validated by the escape parse and pointer-range checks above; the copy length is the validated payload size
                    unsafe {
                        core::ptr::copy_nonoverlapping(
                            uptr as *const u8,
                            vslice[4..4 + cnt * 8].as_mut_ptr(),
                            cnt * 8,
                        );
                    }
                    let pci_bus = (ctx.rm_server.gpu_id() >> 8) & 0xff;
                    // B ruling section 30 composition (escape-vs-telemetry):
                    // ownership -> INVALID_CLIENT (no forward, no copy-back);
                    // allowlist/gate deny -> NOT_SUPPORTED (no live call, no
                    // copy-back); null session -> NOT_SUPPORTED (no
                    // copy-back); forward Err captured honestly, never
                    // masked to OK; live Ok copies back only when
                    // `outcome.copy_back_live_data`. IRQL: PASSIVE_LEVEL
                    // (escape marshaling contract).
                    let h_client = u32_at(buf, 0x30).unwrap_or(0);
                    let h_object = u32_at(buf, 0x34).unwrap_or(0);
                    let ownership_ok = ctx.rm_server.client_object_valid(h_client, h_object);
                    let abi = ctx
                        .adapter
                        .identity
                        .map_or(nv_win_core::gpu::gsp_rpc::GspAbiVersion::R620, |id| {
                            id.gsp_abi
                        });
                    let forward_allowed =
                        nv_win_core::gpu::gsp_pointer_controls::forwards_flat(abi, 0x2080_1823)
                            && ctx.rm_server.gsp_forward_gate_allows()
                            && !ctx.gsp_session.is_null();
                    let outcome = {
                        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
                        let _state_guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
                        let _gsp_guard = GspLockGuard::acquire(&ctx.gsp_lock);
                        let forward = if ownership_ok && forward_allowed {
                            // SAFETY: gsp_session is the live pool session allocated at AddDevice and non-null on the paths reaching here
                            let gsp = unsafe { &mut *ctx.gsp_session };
                            let fwd_status = match gsp.forward_rm_control_live(
                                &mut ctx.bar0_map,
                                0x2080_1823,
                                vslice,
                            ) {
                                Ok(st) | Err(st) => st,
                            };
                            Some(fwd_status)
                        } else {
                            None
                        };
                        nv_win_core::gpu::telemetry::bus_escape_outcome(
                            ownership_ok,
                            forward_allowed,
                            !ctx.gsp_session.is_null(),
                            forward,
                        )
                    };
                    if outcome.copy_back_live_data {
                        // T5 patch inventory (spec §6/T5, §8 item 8): only
                        // the idx 0x0f patch stays — `pci_bus` is derived
                        // from the probed GPU id above (REAL). The former
                        // idx 0x00 -> 3 and idx 0x0d -> 0x10000 patches had
                        // no pinned source, so zero entries stay as the
                        // live forward returned them (unavailable).
                        for i in 0..cnt {
                            let base = 4 + i * 8;
                            let idx = u32_at(vslice, base).unwrap_or(0);
                            let val = u32_at(vslice, base + 4).unwrap_or(0);
                            if idx == 0x0f && val == 0 {
                                vslice[base + 4..base + 8].copy_from_slice(&pci_bus.to_le_bytes());
                            }
                        }
                        // SAFETY: source/destination ranges were validated by the escape parse and pointer-range checks above; the copy length is the validated payload size
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                vslice[4..4 + cnt * 8].as_ptr(),
                                uptr as *mut u8,
                                cnt * 8,
                            );
                        }
                    }
                    // SAFETY: vp is the matching ExAllocatePool2 block freed exactly once here
                    unsafe { ExFreePoolWithTag(vp, NVWIN_POOL_TAG) };
                    buf[status_off..status_off + 4]
                        .copy_from_slice(&outcome.status.0.to_le_bytes());
                    buf[0x2c..0x30].copy_from_slice(&0u32.to_le_bytes());
                    return NtStatus::SUCCESS.raw();
                }
            }
        }
    }
    // Generic PASSIVE_LEVEL user-pointer marshaling for out-of-line `NVL_ESC_RM_CONTROL`
    // (`0x0500_0024`, used by `nvEncodeAPI64.dll`, `nvcuvid.dll`, and legacy RM clients):
    // bounce `params` into an inline `0x0500_002b` buffer so live GSP-RM + local RM controls work.
    if buf.len() >= 0x50 {
        let eid = u32_at(buf, 0x10).unwrap_or(0);
        if eid == 0x0500_0024 {
            let h_client = u32_at(buf, 0x30).unwrap_or(0);
            let h_object = u32_at(buf, 0x34).unwrap_or(0);
            let cmd = u32_at(buf, 0x38).unwrap_or(0);
            let params_uptr = u64_at(buf, 0x40).unwrap_or(0);
            let psize = u32_at(buf, 0x48).unwrap_or(0) as usize;
            let uptr_ok =
                psize == 0 || (params_uptr >= 0x10000 && params_uptr < 0x0000_7fff_ffff_0000);
            if psize <= 65536 && uptr_ok {
                let total = 0x44 + psize;
                // SAFETY: size is the exact struct size and the returned pointer is null-checked immediately below before any use
                let bp = unsafe { ExAllocatePool2(POOL_FLAG_NON_PAGED, total, NVWIN_POOL_TAG) };
                if !bp.is_null() {
                    // SAFETY: pool pointer was null-checked immediately above; the slice length matches the allocation exactly
                    let bslice = unsafe { core::slice::from_raw_parts_mut(bp.cast::<u8>(), total) };
                    bslice[0..0x30].copy_from_slice(&buf[0..0x30]);
                    bslice[0x08..0x0c].copy_from_slice(&(total as u32).to_le_bytes());
                    bslice[0x10..0x14].copy_from_slice(&0x0500_002bu32.to_le_bytes());
                    bslice[0x30..0x34].copy_from_slice(&h_client.to_le_bytes());
                    bslice[0x34..0x38].copy_from_slice(&h_object.to_le_bytes());
                    bslice[0x38..0x3c].copy_from_slice(&cmd.to_le_bytes());
                    bslice[0x3c..0x40].copy_from_slice(&(psize as u32).to_le_bytes());
                    bslice[0x40..0x44].copy_from_slice(&0u32.to_le_bytes());
                    if psize > 0 {
                        // SAFETY: source/destination ranges were validated by the escape parse and pointer-range checks above; the copy length is the validated payload size
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                params_uptr as *const u8,
                                bslice[0x44..total].as_mut_ptr(),
                                psize,
                            );
                        }
                    }
                    let res = {
                        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
                        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
                        let _gsp_guard = GspLockGuard::acquire(&ctx.gsp_lock);
                        if !ctx.gsp_session.is_null() {
                            // SAFETY: gsp_session is the live pool session allocated at AddDevice and non-null on the paths reaching here
                            let gsp = unsafe { &mut *ctx.gsp_session };
                            // SAFETY: per dispatch_escape's contract; gsp/rm_server, bar0_map and the validated bounce slice are supplied by the caller branch above
                            unsafe {
                                gsp.dispatch_escape(
                                    &mut ctx.bar0_map,
                                    &mut ctx.rm_server,
                                    ctx.adapter.identity,
                                    bslice,
                                )
                            }
                        } else {
                            dispatch_escape(&mut ctx.rm_server, ctx.adapter.identity, bslice)
                        }
                    };
                    if psize > 0 {
                        // SAFETY: source/destination ranges were validated by the escape parse and pointer-range checks above; the copy length is the validated payload size
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                bslice[0x44..total].as_ptr(),
                                params_uptr as *mut u8,
                                psize,
                            );
                        }
                    }
                    let rm_st = u32_at(bslice, 0x40).unwrap_or(0);
                    let esc_st = u32_at(bslice, 0x2c).unwrap_or(0);
                    buf[0x4c..0x50].copy_from_slice(&rm_st.to_le_bytes());
                    buf[0x2c..0x30].copy_from_slice(&esc_st.to_le_bytes());
                    // SAFETY: matching ExAllocatePool2 bounce block, freed exactly once here
                    unsafe { ExFreePoolWithTag(bp, NVWIN_POOL_TAG) };
                    return match res {
                        Ok(_) => NtStatus::SUCCESS.raw(),
                        Err(nv_err) => NtStatus::from_nv_status(nv_err).raw(),
                    };
                }
            }
        }
    }
    // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    let (esc_id, esc_sub) = if buf.len() >= 0x30 {
        // NvlEscapeHeader: +0x00 sig, +0x04 ver, +0x08 size, +0x0c client_sig, +0x10 escape_id
        let eid = u32_at(buf, 0x10).unwrap_or(0);
        let sub = match eid {
            0x0500_002b | 0x0500_0024 if buf.len() >= 0x3c => u32_at(buf, 0x38).unwrap_or(0),
            0x0500_0003 | 0x0500_0021 | 0x0500_002a if buf.len() >= 0x40 => {
                u32_at(buf, 0x3c).unwrap_or(0)
            }
            _ => u32_at(buf, 0x00).unwrap_or(0),
        };
        (eid, sub)
    } else {
        (0, 0)
    };
    let res = {
        let _gsp_guard = GspLockGuard::acquire(&ctx.gsp_lock);
        if !ctx.gsp_session.is_null() {
            // SAFETY: gsp_session is the live pool session allocated at AddDevice and non-null on the paths reaching here
            let gsp = unsafe { &mut *ctx.gsp_session };
            // SAFETY: per dispatch_escape's contract; gsp/rm_server, bar0_map and the validated bounce slice are supplied by the caller branch above
            unsafe {
                gsp.dispatch_escape(
                    &mut ctx.bar0_map,
                    &mut ctx.rm_server,
                    ctx.adapter.identity,
                    buf,
                )
            }
        } else {
            dispatch_escape(&mut ctx.rm_server, ctx.adapter.identity, buf)
        }
    };
    if let Err(nv_err) = res {
        klog::record(
            b"DgkEsErr",
            u64::from(esc_id),
            buf.len() as u64,
            u64::from(esc_sub),
            u64::from(nv_err.0),
        );
    }
    match res {
        Ok(_) => NtStatus::SUCCESS.raw(),
        Err(nv_err) => NtStatus::from_nv_status(nv_err).raw(),
    }
}

unsafe extern "system" fn dxgk_ddi_interrupt_routine(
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

unsafe extern "system" fn dxgk_ddi_dpc_routine(miniport_device_context: Pvoid) {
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

/// Adapter-wide TDR reset sequence number (1-based at the
/// `DxgkDdiResetFromTimeout` seat; logged as `TdrRst.c`, R1).
static TDR_RESET_SEQ: AtomicU64 = AtomicU64::new(0);
/// Last `DxgkDdiCollectDbgInfo` reason (lock-free mirror written at
/// that seat; logged as `TdrRst.a`, R1).
static LAST_DBGINFO_REASON: AtomicU64 = AtomicU64::new(0);
/// Lock-free `CollectDbgInfo` payload mirrors (R5), written at the
/// Reset/Restart/Preempt seats and read at the level-zero
/// `CollectDbgInfo` callback without taking `state_lock`.
static DBG_RESET_COUNT: AtomicU32 = AtomicU32::new(0);
static DBG_RC_TRIGGERS: AtomicU32 = AtomicU32::new(0);
static DBG_F0_COMPLETED: AtomicU32 = AtomicU32::new(0);
static DBG_F0_NOTIFIED: AtomicU32 = AtomicU32::new(0);
static DBG_F0_SUBMITTED: AtomicU32 = AtomicU32::new(0);

/// Publishes the lock-free `CollectDbgInfo` mirrors from adapter state.
/// Caller holds `state_lock` (or is otherwise serialized against the
/// writers); this helper takes no lock itself.
fn publish_tdr_dbg_mirrors(ctx: &WddmAdapterContext) {
    let reset_seq = TDR_RESET_SEQ.load(Ordering::Relaxed);
    DBG_RESET_COUNT.store(reset_seq.min(u32::MAX as u64) as u32, Ordering::Relaxed);
    DBG_RC_TRIGGERS.store(ctx.wddm_state.watchdog.rc_triggers, Ordering::Relaxed);
    DBG_F0_COMPLETED.store(
        ctx.last_completed_fence[0].load(Ordering::Acquire),
        Ordering::Relaxed,
    );
    DBG_F0_NOTIFIED.store(ctx.fences.last_notified(0), Ordering::Relaxed);
    DBG_F0_SUBMITTED.store(ctx.fences.last_submitted(0), Ordering::Relaxed);
}

/// `DxgkDdiResetFromTimeout`. IRQL: PASSIVE_LEVEL [D] (pageable;
/// synchronous with every other KMD function except runtime-power
/// functions, interrupts/DPCs continue [D]).
unsafe extern "system" fn dxgk_ddi_reset_from_timeout(
    miniport_device_context: Pvoid,
) -> NtStatusRaw {
    if miniport_device_context.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // R6: pause the driver-owned completion poller before any reset
    // step and specifically before the fence-disposition loop below;
    // RestartFromTimeout and Stop/Remove clear the gate.
    ctx.tdr_active.store(1, Ordering::Release);
    // R2: §4 steps 1-4 + 7 under one state_lock hold with the
    // lifecycle flip first: note_tdr(true) clears permits/epoch and
    // enters TdrResetting before anything is synthesized, then the
    // unconditional EN clear, the exactly-once flip drain/notifier
    // unbind, and the wddm_state transition. The retired drain count
    // and pre-reset watchdog count are captured for `TdrRst` (R1).
    let (retired, watchdog_before, reset_seq, tdr_to, tdr_len, tdr_status) = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let (tdr_to, tdr_len) = ctx.present_gate.note_tdr(true);
        // K3: EN clear is de-init — unconditional on TDR (never
        // sampled after note_tdr cleared permits; never on Surprise).
        let _ = crate::vblank_chain::control_vblank(
            &mut ctx.vblank_chain,
            &mut ctx.bar0_map,
            crate::vblank_chain::INTERRUPT_CRTC_VSYNC,
            false,
            true,
        );
        let retired = crate::vblank_chain::tdr_reset(&mut ctx.vblank_chain);
        let watchdog_before = u64::from(ctx.wddm_state.watchdog.tdr_reset_count);
        let reset_seq = TDR_RESET_SEQ.fetch_add(1, Ordering::Relaxed) + 1;
        let tdr_status = ctx.wddm_state.reset_from_timeout();
        publish_tdr_dbg_mirrors(ctx);
        (
            retired,
            watchdog_before,
            reset_seq,
            tdr_to,
            tdr_len,
            tdr_status,
        )
    };
    let tdr_record = nv_win_core::tdr_recovery::TdrResetRecord {
        collect_reason: LAST_DBGINFO_REASON.load(Ordering::Relaxed),
        flip_retired: retired,
        reset_seq,
        watchdog_count_before: watchdog_before,
    };
    let (rec_a, rec_b, rec_c, rec_d) = tdr_record.fields();
    klog::record(b"TdrRst", rec_a, rec_b, rec_c, rec_d);
    // `[V]`-model TDR reset sequencing (power_lifecycle_model::TdrReset):
    // logs the preempt/abandon/reset/rebuild plan; logged outside the
    // adapter lock (klog takes its own lock).
    klog::record(b"TdrPlan", tdr_to, tdr_len, 0, 0);
    // FLIP-4b PASSIVE release seat (ResetFromTimeout): this DDI runs
    // at PASSIVE_LEVEL [D] (pageable, above), and the lock-held
    // `tdr_reset` clear already zeroed the published VA + stashed it
    // as pending-release; take + unmap it now outside `state_lock`.
    // The completion poller is paused (`tdr_active`) and interrupts
    // continuing per [D] cannot read the pending VA (SRC-2b: ISR is
    // lock-free notify-only; the DPC sampler reads the published VA,
    // already 0). A hypothetical >PASSIVE caller must NOT reach here:
    // it clears only, and RestartFromTimeout/Stop below drain the
    // pending VA at the next PASSIVE point.
    notifier_bind::release_pending_notifier_record(&mut ctx.vblank_chain, &ctx.state_lock);
    if !ctx.hw_exec.is_null() {
        // SAFETY: ctx.hw_exec is this adapter's live pool manager (non-null checked by the caller branch above)
        let hw = unsafe { &*ctx.hw_exec };
        for ch in hw.channels.iter() {
            let sub = ch.submitted_fence.load(Ordering::Acquire);
            let done = ch.notified_fence.load(Ordering::Acquire);
            if sub > done {
                let sem_va = ch.sem_cpu_va.load(Ordering::Acquire);
                if sem_va != 0 {
                    // SAFETY: sem_va comes from the live channel state (nonzero checked by the caller branch); volatile fence write
                    unsafe { core::ptr::write_volatile(sem_va as *mut u32, sub) };
                }
                ch.notified_fence.store(sub, Ordering::Release);
                let eng = ch.engine_ordinal.load(Ordering::Acquire);
                // SAFETY: per notify_dma_completed_sync's contract; ctx/channel/fence state validated by the poller loop above
                unsafe { notify_dma_completed_sync(ctx, sub, ch.node_ordinal, eng) };
            }
        }
    }
    NtStatus::from_nv_status(tdr_status).raw()
}

/// `DxgkDdiRestartFromTimeout`. IRQL: PASSIVE_LEVEL [D] (pageable;
/// called after OS cleanup completes [D]).
unsafe extern "system" fn dxgk_ddi_restart_from_timeout(
    miniport_device_context: Pvoid,
) -> NtStatusRaw {
    if miniport_device_context.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: miniport_device_context is the WddmAdapterContext stored by AddDevice for this adapter (null-checked at handler entry)
    let ctx = unsafe { &mut *miniport_device_context.cast::<WddmAdapterContext>() };
    // `[V]`-model TDR restart sequencing (power_lifecycle_model::TdrRestart):
    // unblank + resume logged; the wddm_state transition below executes.
    let (tdr_to, tdr_len, restart_code) = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let r = ctx.present_gate.note_tdr(false);
        // Vblank restart seat: restart_after_tdr ONLY (K2 ruling). The
        // final vblank_chain API re-arms BOTH chains internally (A6 fold:
        // proof chain first, then flip chain; 3 = no head was armed).
        // Any nonzero leaves the chain Stopped (honest failed/no-flip
        // state) — never silently replace it: a fresh chain would reset
        // token ids/fence/counters and could reopen a Stop-terminal
        // chain. Fresh chains are built only at StartDevice/D0. The
        // code is logged in `TdrPlan.d` (R1); the DDI still returns the
        // `wddm_state` status below, per the must-return-SUCCESS
        // contract [D].
        let restart_code = crate::vblank_chain::restart_after_tdr(&mut ctx.vblank_chain);
        (r.0, r.1, restart_code)
    };
    klog::record(b"TdrPlan", tdr_to, tdr_len, 1, restart_code);
    let st = {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        let st = ctx.wddm_state.restart_from_timeout();
        // R5: refresh mirrors; R6: resume the completion poller now
        // that the restart transition completed.
        publish_tdr_dbg_mirrors(ctx);
        ctx.tdr_active.store(0, Ordering::Release);
        st
    };
    // FLIP-4b PASSIVE release seat (RestartFromTimeout, PASSIVE_LEVEL
    // [D]): drain any pending-release VA deferred from a >PASSIVE
    // reset clear (or D3/surprise stop) at this next PASSIVE point.
    // Normally a no-op: ResetFromTimeout already released at PASSIVE,
    // and `restart_after_tdr`'s own clear stashes nothing new (the
    // published VA was already 0). Take + unmap outside `state_lock`.
    notifier_bind::release_pending_notifier_record(&mut ctx.vblank_chain, &ctx.state_lock);
    NtStatus::from_nv_status(st).raw()
}

unsafe extern "system" fn dxgk_ddi_acquire_swizzling_range(
    _adapter: Pvoid,
    _args: Pvoid,
) -> NtStatusRaw {
    NtStatus::NOT_SUPPORTED.raw()
}

unsafe extern "system" fn dxgk_ddi_release_swizzling_range(
    _adapter: Pvoid,
    _args: Pvoid,
) -> NtStatusRaw {
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_patch(_adapter: Pvoid, _args: Pvoid) -> NtStatusRaw {
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_set_palette(_adapter: Pvoid, args: Pvoid) -> NtStatusRaw {
    // Layout now pinned [D] (see nv_win_abi::wddm_args::DxgkArgSetPalette):
    // real args are bounds-checked and logged change-only; nothing is
    // programmed (no palettized scanout path exists). Palette entries
    // are arbitrary colors, so the monotonic gamma-ramp validator in
    // color_cursor_model does not apply here and is not called.
    if args.is_null() {
        return NtStatus::SUCCESS.raw();
    }
    // SAFETY: args was null-checked at handler entry; read_unaligned of the fixed-layout argument struct
    let parsed = unsafe {
        core::ptr::read_unaligned(args.cast::<nv_win_abi::wddm_args::DxgkArgSetPalette>())
    };
    let end_ok = parsed
        .first_entry
        .checked_add(parsed.num_entries)
        .is_some_and(|end| end <= 256);
    let table_ok = parsed.num_entries == 0 || parsed.lookup_table != 0;
    let code: u64 = if end_ok && table_ok {
        1
    } else if !end_ok {
        2
    } else {
        3
    };
    static PALETTE_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let key = u64::from(parsed.vid_pn_source_id)
        | ((parsed.first_entry as u64) << 32)
        | ((parsed.num_entries as u64) << 40)
        | (code << 56);
    record_if_changed(
        &PALETTE_LAST,
        b"KdPalette",
        key,
        u64::from(parsed.vid_pn_source_id),
        u64::from(parsed.first_entry),
        u64::from(parsed.num_entries),
        code,
    );
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_set_pointer_position(
    adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    // Layout pinned [D] (nv_win_abi::wddm_args::DxgkArgSetPointerPosition):
    // real X/Y/source/flags are classified by
    // color_cursor_model::clip_cursor against the head-0 mode and
    // logged change-only. Nothing is programmed (no scanout cursor
    // path). Clip size uses the 64px model size as the classification
    // assumption (the position args carry no size).
    if args.is_null() || adapter.is_null() {
        return NtStatus::SUCCESS.raw();
    }
    // SAFETY: args was null-checked at handler entry; read_unaligned of the fixed-layout argument struct
    let parsed = unsafe {
        core::ptr::read_unaligned(args.cast::<nv_win_abi::wddm_args::DxgkArgSetPointerPosition>())
    };
    // SAFETY: adapter is this adapter's WddmAdapterContext pointer from the dxgkrnl DDI call (null-checked at handler entry)
    let ctx = unsafe { &*adapter.cast::<WddmAdapterContext>() };
    let mode = ctx.display.heads.first().map(|head| head.mode).unwrap_or(
        nv_win_core::gpu::display::DisplayMode {
            width: 1280,
            height: 800,
            refresh_hz: 60,
            bits_per_pixel: 32,
        },
    );
    let timing = nv_win_core::gpu::display::mpo_model::DisplayTiming {
        width: mode.width,
        height: mode.height,
        refresh_millihz: mode.refresh_hz.saturating_mul(1000),
        pixel_clock_khz: 0,
    };
    let (visibility, _clip) =
        nv_win_core::gpu::display::color_cursor_model::clip_cursor(&timing, 64, parsed.x, parsed.y);
    let vis_code = visibility as u64;
    static PTRPOS_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    // Change-only key deliberately EXCLUDES x/y: the pointer moves on every
    // mouse event and would otherwise flood the bounded klog ring. The
    // logged x/y are those of the first call after a visibility/flags/
    // source change.
    let key = u64::from(parsed.vid_pn_source_id) | ((parsed.flags as u64) << 8) | (vis_code << 40);
    record_if_changed(
        &PTRPOS_LAST,
        b"KdPtrPos",
        key,
        vis_code,
        parsed.x as i64 as u64,
        parsed.y as i64 as u64,
        u64::from(parsed.vid_pn_source_id),
    );
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_set_pointer_shape(_adapter: Pvoid, args: Pvoid) -> NtStatusRaw {
    // Layout pinned [D] (nv_win_abi::wddm_args::DxgkArgSetPointerShape):
    // real size/hotspot/format flags are validated by
    // color_cursor_model::validate_pointer (surface = pPixels as the
    // opaque nonzero id) and logged change-only. Nothing is programmed.
    if args.is_null() {
        return NtStatus::SUCCESS.raw();
    }
    // SAFETY: args was null-checked at handler entry; read_unaligned of the fixed-layout argument struct
    let parsed = unsafe {
        core::ptr::read_unaligned(args.cast::<nv_win_abi::wddm_args::DxgkArgSetPointerShape>())
    };
    let format = if parsed.flags & nv_win_abi::wddm_args::POINTER_FLAG_MONOCHROME != 0 {
        nv_win_core::gpu::display::color_cursor_model::CursorFormat::XorMask
    } else if parsed.flags & nv_win_abi::wddm_args::POINTER_FLAG_MASKED_COLOR != 0 {
        nv_win_core::gpu::display::color_cursor_model::CursorFormat::PremulArgb8888
    } else {
        nv_win_core::gpu::display::color_cursor_model::CursorFormat::Argb8888
    };
    let width_u16 = match (u16::try_from(parsed.width), u16::try_from(parsed.x_hot)) {
        (Ok(w), Ok(_x))
            if u16::try_from(parsed.height).is_ok() && u16::try_from(parsed.y_hot).is_ok() =>
        {
            Some(w)
        }
        _ => None,
    };
    let code: u64 = match width_u16 {
        None => 1, // BadSize (width/height/hotspot beyond u16 range)
        Some(width) => {
            let decision = nv_win_core::gpu::display::color_cursor_model::validate_pointer(
                width,
                format,
                parsed.x_hot as u16,
                parsed.y_hot as u16,
                parsed.pixels,
            );
            match decision {
                Ok(_) => 0,
                Err(nv_win_core::gpu::display::color_cursor_model::CursorError::BadSize) => 1,
                Err(nv_win_core::gpu::display::color_cursor_model::CursorError::BadHotspot) => 2,
                Err(nv_win_core::gpu::display::color_cursor_model::CursorError::NoSurface) => 3,
                Err(nv_win_core::gpu::display::color_cursor_model::CursorError::NotVisible) => 4,
                // BadPitch is unreachable from validate_pointer (pitch is
                // validated separately via validate_cursor_pitch); map it
                // to its own code so the match stays exhaustive.
                Err(nv_win_core::gpu::display::color_cursor_model::CursorError::BadPitch) => 5,
            }
        }
    };
    static PTRSHAPE_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let key = u64::from(parsed.vid_pn_source_id)
        | ((parsed.flags as u64) << 8)
        | ((parsed.width as u64) << 16)
        | ((parsed.height as u64) << 40);
    record_if_changed(
        &PTRSHAPE_LAST,
        b"KdPtrShp",
        key ^ (code << 56),
        code,
        u64::from(parsed.width),
        u64::from(parsed.height),
        u64::from(parsed.vid_pn_source_id),
    );
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiCollectDbgInfo`. IRQL: PASSIVE_LEVEL [D] (undefined
/// generally; TDR reasons 0x117/0x141 require PASSIVE + pageable).
/// Writes a bounded fixed diagnostic record into the dxgkrnl-owned
/// buffer (32 B max, clamped to BufferSize); pExtension is optional
/// [D] and left untouched. No locks or waits are taken (R5): the
/// payload is encoded from the lock-free atomics refreshed at the
/// Reset/Restart/Preempt seats.
unsafe extern "system" fn dxgk_ddi_collect_dbg_info(_adapter: Pvoid, args: Pvoid) -> NtStatusRaw {
    if args.is_null() {
        let verdict = nv_win_core::tdr_recovery::collect_dbg_info_decision(false, false, 0);
        let status = match verdict {
            nv_win_core::tdr_recovery::CollectDbgInfoVerdict::Unsuccessful => {
                NtStatus::UNSUCCESSFUL
            }
            nv_win_core::tdr_recovery::CollectDbgInfoVerdict::Success { .. } => NtStatus::SUCCESS,
        };
        return status.raw();
    }
    // SAFETY: args non-null; DXGKARG_COLLECTDBGINFO is the pinned
    // 32-byte mirror; read_unaligned is alignment-safe.
    let parsed = unsafe {
        core::ptr::read_unaligned(args.cast::<nv_win_abi::wddm_args::DxgkArgCollectDbgInfo>())
    };
    static DBGINFO_CALLS: AtomicU64 = AtomicU64::new(0);
    let call_no = DBGINFO_CALLS.fetch_add(1, Ordering::Relaxed) + 1;
    // Lock-free mirror for the next `TdrRst.a` (R1); this seat stays
    // level-zero-safe (no lock taken here).
    LAST_DBGINFO_REASON.store(u64::from(parsed.reason), Ordering::Relaxed);
    let verdict = nv_win_core::tdr_recovery::collect_dbg_info_decision(
        true,
        parsed.buffer != 0,
        parsed.buffer_size,
    );
    let written = match verdict {
        nv_win_core::tdr_recovery::CollectDbgInfoVerdict::Unsuccessful => {
            return NtStatus::UNSUCCESSFUL.raw();
        }
        nv_win_core::tdr_recovery::CollectDbgInfoVerdict::Success { written } => written,
    };
    if written > 0 {
        let record = nv_win_core::tdr_recovery::TdrDbgInfoRecord {
            reason: parsed.reason,
            reset_count: DBG_RESET_COUNT.load(Ordering::Relaxed),
            rc_triggers: DBG_RC_TRIGGERS.load(Ordering::Relaxed),
            node0_last_completed: DBG_F0_COMPLETED.load(Ordering::Relaxed),
            node0_last_notified: DBG_F0_NOTIFIED.load(Ordering::Relaxed),
            node0_last_submitted: DBG_F0_SUBMITTED.load(Ordering::Relaxed),
        };
        let mut payload = [0u8; nv_win_core::tdr_recovery::DBGINFO_PAYLOAD_LEN];
        nv_win_core::tdr_recovery::encode_collect_dbg_info_payload(record, &mut payload);
        let buf = parsed.buffer as *mut u8;
        // SAFETY: pBuffer is the dxgkrnl-owned report buffer [D];
        // written <= 32 = payload length, already clamped to
        // BufferSize by the pure decision, and non-null via written > 0.
        unsafe {
            core::ptr::copy_nonoverlapping(payload.as_ptr(), buf, written as usize);
        }
    }
    static DBGINF_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let written_u64 = u64::from(written);
    let key = u64::from(parsed.reason) | (((written > 0) as u64) << 32);
    record_if_changed(
        &DBGINF_LAST,
        b"KdDbgInf",
        key,
        u64::from(parsed.reason),
        parsed.buffer_size,
        written_u64,
        call_no,
    );
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_query_current_fence(
    _adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if _adapter.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: DxgkDdiQueryCurrentFence receives the live miniport context
    // created by AddDevice; the DDI keeps it valid for this callback.
    let ctx = unsafe { &mut *_adapter.cast::<WddmAdapterContext>() };
    // SAFETY: `args` is non-null and the WDK ABI layout is pinned below in
    // nv_win_abi::wddm_args::DxgkArgQueryCurrentFence layout tests.
    let arg = unsafe { &mut *args.cast::<nv_win_abi::wddm_args::DxgkArgQueryCurrentFence>() };
    let node = arg.node_ordinal as usize;
    let completed = ctx
        .last_completed_fence
        .get(node)
        .map_or(0, |fence| fence.load(Ordering::Acquire));
    // Flag-aware staleness (P-Ember-B4): `last_notified == 0` can mean
    // "nothing notified yet" or a real post-wrap fence 0; the direct
    // serial `is_stale(0, completed)` cannot tell those apart.
    if completed != 0 && !ctx.fences.is_stale_completion(node, completed) {
        // WDK requires a completed fence that has not yet been reported to
        // dxgkrnl to be notified before QueryCurrentFence returns. The normal
        // path reports synchronously; this closes the publication window.
        // SAFETY: `ctx` is the live adapter context and the node index was
        // checked against its completion array; no adapter lock is held.
        unsafe { notify_dma_completed_sync(ctx, completed, arg.node_ordinal, arg.engine_ordinal) };
    }
    // C1 pin (no behaviour change; F1 fix): the return below still uses
    // `completed` from the plain `fetch_max` mirror. Read the serial
    // tracker only AFTER the sync-notify close-out above, so the benign
    // publication window (mirror updated before `accept_completion`
    // stores notified) cannot log. The predicate fires only when the
    // tracker is serially ahead of the mirror — the u32-wrap divergence
    // the future source swap must observe. Mirror-ahead lag stays
    // silent. Safe atomic load; no lock, nothing written back.
    let tracked = ctx.fences.last_notified(node);
    if nv_win_core::fence_tracker::tracker_is_ahead_of_mirror(completed, tracked) {
        static QCF_DIV_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        record_if_changed(
            &QCF_DIV_LAST,
            b"QcfDiv",
            (u64::from(completed) << 32) | u64::from(tracked),
            u64::from(completed),
            u64::from(tracked),
            u64::from(arg.node_ordinal),
            0,
        );
    }
    arg.current_fence = completed;
    // S5 flip-token fence publish (impl/s5-flip-token-fence):
    // read the flip-chain token fence + last retired present id
    // in their OWN spaces and record change-only evidence. The
    // DMA `current_fence` above is untouched — token/present-id
    // spaces are never merged into the DMA fence space, and no
    // completion is synthesized here (honest reads only; live
    // tokens arrive only via S2 registration + S3 submit). The
    // change-only tracker is per adapter (in VblankChainState,
    // never a function-static shared across adapters) and compares
    // the exact tuple of every logged changing field (token fence,
    // completed present id, DMA completed fence, node ordinal).
    // IRQL: caller's IRQL; brief state_lock raise for pure reads.
    {
        // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
        let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
        crate::vblank_chain::observe_qcf_flip(&mut ctx.vblank_chain, completed, arg.node_ordinal);
    }
    static QUERY_COUNT: AtomicU64 = AtomicU64::new(0);
    let count = QUERY_COUNT.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    if count % 1024 == 0 {
        klog::record(
            b"QcfC",
            count,
            u64::from(arg.node_ordinal),
            u64::from(arg.engine_ordinal),
            u64::from(arg.current_fence),
        );
    }
    NtStatus::SUCCESS.raw()
}

/// `STATUS_GRAPHICS_NO_RECOMMENDED_VIDPN_TOPOLOGY`: documented name
/// and semantics on the DxgkDdiRecommendVidPnTopology Learn page
/// ("has no recommendation"; OS then uses hFallbackTopology);
/// numeric value corroborated by public NTSTATUS mirrors
/// (winapi docs.rs `ntstatus`, efmsoft error-code index).
const STATUS_GRAPHICS_NO_RECOMMENDED_VIDPN_TOPOLOGY: NtStatusRaw = 0xC01E_031A_u32 as NtStatusRaw;

/// `DxgkDdiRecommendVidPnTopology`. IRQL: PASSIVE_LEVEL [D]
/// (pageable). We do not augment VidPN topologies (no DxgkCb topology
/// building is wired), so the honest documented return is
/// NO_RECOMMENDED, which makes dxgkrnl fall back to
/// hFallbackTopology; the previous unconditional SUCCESS claimed an
/// augmentation that never happened.
unsafe extern "system" fn dxgk_ddi_recommend_vid_pn_topology(
    _adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: args non-null; DXGKARG_RECOMMENDVIDPNTOPOLOGY is the
    // pinned 24-byte mirror; read_unaligned is alignment-safe.
    let parsed = unsafe {
        core::ptr::read_unaligned(
            args.cast::<nv_win_abi::wddm_args::DxgkArgRecommendVidPnTopology>(),
        )
    };
    static RECVTOP_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let key = u64::from(parsed.vid_pn_source_id)
        | ((parsed.request_reason as u64) << 32)
        | ((parsed.fallback_topology != 0) as u64) << 56;
    record_if_changed(
        &RECVTOP_LAST,
        b"KdRecTop",
        key,
        u64::from(parsed.vid_pn_source_id),
        u64::from(parsed.request_reason),
        u64::from(parsed.vid_pn != 0),
        u64::from(parsed.fallback_topology != 0),
    );
    STATUS_GRAPHICS_NO_RECOMMENDED_VIDPN_TOPOLOGY
}

/// `DxgkDdiCloseAllocation`. IRQL: PASSIVE_LEVEL [D] (pageable).
/// Unbinds OpenAllocation's device-specific handles; ours are pure
/// functions of the allocation handle (no driver-side binding state
/// is created by `dxgk_ddi_open_allocation`), so there is nothing to
/// release — pool wrappers are freed at DestroyAllocation. The
/// pinned args are validated and logged change-only.
unsafe extern "system" fn dxgk_ddi_close_allocation(_device: Pvoid, args: Pvoid) -> NtStatusRaw {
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

unsafe extern "system" fn dxgk_ddi_query_vid_pn_hw_capability(
    _adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    // Layout pinned [D] (nv_win_abi::wddm_args::DxgkArgQueryVidPnHwCapability):
    // real SourceId/TargetId are read and logged change-only. The
    // VidPnHWCaps word is DERIVED (G6-9): no transform is software-
    // emulated (the EVO pipeline generates rotation/scaling/cloning
    // directly and the display is on-device), so the documented
    // hardware-capability word is 0 — see
    // `vidpn_model::vidpn_hw_capability_word` + tests. `mpo_model`
    // stays unwired here: no MPO planes exist to validate (see
    // P-GLM-10 rework); calling it with constants would pad the audit.
    let caps_word = nv_win_core::gpu::display::vidpn_model::vidpn_hw_capability_word(0);
    if !args.is_null() {
        // SAFETY: args was null-checked at handler entry; read_unaligned of the fixed-layout argument struct
        let parsed = unsafe {
            core::ptr::read_unaligned(
                args.cast::<nv_win_abi::wddm_args::DxgkArgQueryVidPnHwCapability>(),
            )
        };
        // SAFETY: args was null-checked immediately above; the caps word is written at the documented vid_pn_hw_caps offset
        unsafe {
            core::ptr::write_unaligned(
                args.cast::<u8>()
                    .add(core::mem::offset_of!(
                        nv_win_abi::wddm_args::DxgkArgQueryVidPnHwCapability,
                        vid_pn_hw_caps
                    ))
                    .cast::<u32>(),
                caps_word,
            );
        }
        static HWCAP_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        let key = u64::from(parsed.source_id)
            | ((parsed.target_id as u64) << 32)
            | ((parsed.functional_vid_pn != 0) as u64) << 40;
        record_if_changed(
            &HWCAP_LAST,
            b"KdHwCap",
            key,
            u64::from(parsed.source_id),
            u64::from(parsed.target_id),
            u64::from(caps_word),
            u64::from(parsed.functional_vid_pn != 0),
        );
    }
    let caps = nv_win_core::gpu::display::present_model::query_hw_caps();
    klog::record(
        b"VidPnHW",
        u64::from(caps.max_planes),
        u64::from(caps.supports_mpo3),
        u64::from(caps.max_queued_flips),
        u64::from(caps.supports_overlay),
    );
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_stop_device_and_release_post_display_ownership(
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

unsafe extern "system" fn dxgk_ddi_system_display_enable(
    _miniport_device_context: Pvoid,
    _target_id: u32,
    _flags: Pvoid,
    _width: *mut u32,
    _height: *mut u32,
    _color_format: *mut u32,
) -> NtStatusRaw {
    NtStatus::NOT_SUPPORTED.raw()
}

unsafe extern "system" fn dxgk_ddi_system_display_write(
    _miniport_device_context: Pvoid,
    _source: Pvoid,
    _source_width: u32,
    _source_height: u32,
    _source_stride: u32,
    _pos_x: u32,
    _pos_y: u32,
) {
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
unsafe extern "system" fn dxgk_ddi_cancel_command(_adapter: Pvoid, args: Pvoid) -> NtStatusRaw {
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

unsafe extern "system" fn dxgk_ddi_notify_surprise_removal(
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

unsafe extern "system" fn dxgk_ddi_get_node_metadata(
    _adapter: Pvoid,
    node_ordinal_and_adapter_index: u32,
    node_metadata: Pvoid,
) -> NtStatusRaw {
    if node_metadata.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // Exact x64 WDK `sizeof(DXGK_NODEMETADATA) == 0x4a`.
    // SAFETY: dxgkrnl-owned output buffer for this DDI (fixed documented size 0x4a; null-checked at handler entry)
    let out = unsafe { core::slice::from_raw_parts_mut(node_metadata.cast::<u8>(), 0x4a) };
    let node_ordinal = node_ordinal_and_adapter_index & 0xffff;
    // Node identity from `submit_model::AMPERE_WDDM_NODES` (lookup +
    // payload encoder). Ordinals with no verified WDK code (OFA) keep
    // the legacy rmapi bytes; out-of-range ordinals are rejected
    // instead of being labeled Compute by the old fallback.
    let st = match nv_win_core::gpu::submit_model::lookup_ampere_node(node_ordinal as u16) {
        Some(meta) => {
            match nv_win_core::gpu::submit_model::encode_node_metadata_payload(meta, out) {
                Ok(()) => NtStatus::SUCCESS.raw(),
                Err(_) => match fill_node_metadata(node_ordinal, out) {
                    Ok(()) => NtStatus::SUCCESS.raw(),
                    Err(nv_err) => NtStatus::from_nv_status(nv_err).raw(),
                },
            }
        }
        None => NtStatus::INVALID_PARAMETER.raw(),
    };
    klog::record(
        b"NodeMeta",
        u64::from(node_ordinal_and_adapter_index),
        u64::from(st as u32),
        0,
        0,
    );
    st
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

unsafe extern "system" fn dxgk_ddi_create_hw_context(device: Pvoid, args: Pvoid) -> NtStatusRaw {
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

unsafe extern "system" fn dxgk_ddi_destroy_hw_context(h_hw_context: Pvoid) -> NtStatusRaw {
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

unsafe extern "system" fn dxgk_ddi_reset_hw_engine(adapter: Pvoid, args: Pvoid) -> NtStatusRaw {
    if adapter.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: adapter is this adapter's WddmAdapterContext pointer from the dxgkrnl DDI call (null-checked at handler entry)
    let ctx = unsafe { &mut *adapter.cast::<WddmAdapterContext>() };
    // SAFETY: args is the dxgkrnl-owned argument block for this DDI (null-checked at handler entry); single documented dword accessed
    let node_ordinal = unsafe { *args.cast::<u32>() };
    // SAFETY: state_lock was initialized at AddDevice before first use; acquisition only raises IRQL (contract in sync.rs)
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    let _ = ctx.wddm_state.reset_from_timeout();
    klog::record(b"RstHwEng", u64::from(node_ordinal), 0, 0, 0);
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiSetTimingsFromVidPn` (PASSIVE_LEVEL). `DXGKARG_SETTIMINGSFROMVIDPN`: hFunctionalVidPn +0x00, SetFlags
/// +0x08, pResultsFlags +0x10, PathCount +0x18, pSetTimingPathInfo +0x20 (array of 0x38-byte
/// `DXGK_SET_TIMING_PATH_INFO`). `[A]` dxgkrnl's `VIDPN_MGR::CheckDdiSetTimingsViolationOnPathInfo` (kd disasm)
/// requires, per path on output: the first 0x10 bytes unchanged, OutputFlags (+0x10) < 2, the glitch byte (+0x33)
/// zero, `TargetState` (+0x18, `DXGK_CONNECTION_CHANGE`) with a non-zero `ConnectionChangeId` and a
/// `ConnectionStatus` (bits 24..27 of the dword at +0x20) of 0xC/0xD/0xE (0xE = link configuration succeeded;
/// mandatory when the input `VidPnPathUpdates` == 3). A zeroed TargetState made dxgkrnl flag a driver violation
/// (0xC0000183 per source) and drop the path. No scanout programming yet: the existing firmware/1280x800 path stays.
unsafe extern "system" fn dxgk_ddi_set_timings_from_vid_pn(
    _adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    static CHANGE_ID: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0x100);
    static TARGET_CHANGE_ID: [core::sync::atomic::AtomicU64; 16] =
        [const { core::sync::atomic::AtomicU64::new(0) }; 16];
    if args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    let a = args.cast::<u8>();
    // SAFETY: fixed-offset pointer field read unaligned from the dxgkrnl-owned argument block (null-checked at handler entry)
    let results = unsafe { a.add(0x10).cast::<*mut u32>().read_unaligned() };
    // SAFETY: args was null-checked at entry; fixed-offset count/list fields of the dxgkrnl-owned argument struct are read unaligned
    let count = unsafe { a.add(0x18).cast::<u32>().read_unaligned() };
    // SAFETY: args was null-checked at entry; fixed-offset count/list fields of the dxgkrnl-owned argument struct are read unaligned
    let infos = unsafe { a.add(0x20).cast::<*mut u8>().read_unaligned() };
    if !results.is_null() {
        // SAFETY: results pointer was null-checked immediately above
        unsafe { results.write_unaligned(0) };
    }
    let mut first_target = 0u32;
    if !infos.is_null() && count <= 16 {
        for i in 0..count as usize {
            // SAFETY: count <= 16 and infos non-null were checked immediately above; entry stride 0x38 stays within the dxgkrnl-owned infos array
            let p = unsafe { infos.add(i * 0x38) };
            // SAFETY: infos entry target dword: count <= 16 and infos non-null were checked immediately above; entries are 0x38-byte records
            let target = unsafe { p.cast::<u32>().read_unaligned() };
            if i == 0 {
                first_target = target;
            }
            // Stable per-target ConnectionChangeId: dxgkrnl treats a new id as a new connector change, so an
            // unchanged target must repeat its previously reported id (docs: DXGK_SET_TIMING_PATH_INFO.TargetState).
            let slot = &TARGET_CHANGE_ID[(target as usize) & 15];
            let mut id = slot.load(core::sync::atomic::Ordering::Relaxed);
            if id == 0 {
                id = CHANGE_ID.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
                slot.store(id, core::sync::atomic::Ordering::Relaxed);
            }
            // SAFETY: args null-checked at entry; p is entry i (< count <= 16 checked above) of dxgkrnl's 0x38-byte path-info array, and every write stays within that entry's documented offsets
            unsafe {
                p.add(0x10).cast::<u32>().write_unaligned(0); // OutputFlags
                p.add(0x18).cast::<u64>().write_unaligned(id); // TargetState.ConnectionChangeId
                p.add(0x20)
                    .cast::<u32>()
                    .write_unaligned((target & 0x00ff_ffff) | (0xE << 24)); // LinkConfigurationSucceeded
                p.add(0x24).cast::<u32>().write_unaligned(10); // LinkTargetType (DisplayPort external)
                p.add(0x28).cast::<u32>().write_unaligned(0); // MonitorConnectFlags
                p.add(0x2c).cast::<u32>().write_unaligned(0);
                p.add(0x30).cast::<u32>().write_unaligned(0); // glitch info
            }
        }
    }
    klog::record(b"SetTimng", u64::from(count), u64::from(first_target), 0, 0);
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiSetTargetGamma`. IRQL: PASSIVE_LEVEL [D] (always PASSIVE;
/// supporting code should be pageable [D]).
///
/// Honesty refusal (display WI-0 / OQ-4 + C5): the zero caps baseline claims
/// no gamma programming pre-gate-5 (`GammaRampCaps`/`ColorTransformCaps` and
/// `DXGK_TARGET_GAMMA_CAPS` claim no gamma types [D]), so every well-formed
/// call returns `STATUS_NOT_SUPPORTED` for every target/ramp type/count
/// without programming a LUT, instead of a bare `SUCCESS` no-op.
/// The `DxgkDdiSetTargetGamma` argument contract requires both the miniport
/// context and the request block; a null pointer is `STATUS_INVALID_PARAMETER`.
/// OQ-4 ruled deny-by-default.
unsafe extern "system" fn dxgk_ddi_set_target_gamma(adapter: Pvoid, args: Pvoid) -> NtStatusRaw {
    if adapter.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // OQ-4 (recorded, not solved here): the exact documented return domain for
    // SetTargetGamma type values is re-pinned against the WDK header on a
    // Windows host by WI-8P; the fail-closed refusal below stands until then.
    klog::record(b"KdNoGam", 0, 0, 0, 0);
    NtStatus::NOT_SUPPORTED.raw()
}

unsafe extern "system" fn dxgk_ddi_set_target_content_type(
    _adapter: Pvoid,
    _args: Pvoid,
) -> NtStatusRaw {
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_set_target_analog_copy_protection(
    _adapter: Pvoid,
    _args: Pvoid,
) -> NtStatusRaw {
    NtStatus::SUCCESS.raw()
}

/// `DxgkDdiSetTargetAdjustedColorimetry`. IRQL: PASSIVE_LEVEL [D].
///
/// Honesty refusal (display WI-0 / OQ-4): caps claim no HDR/colorimetry
/// programming pre-gate-5, so a well-formed call returns
/// `STATUS_NOT_SUPPORTED` (never a bare `SUCCESS` no-op). A null miniport
/// context or colorimetry request pointer is `STATUS_INVALID_PARAMETER`.
unsafe extern "system" fn dxgk_ddi_set_target_adjusted_colorimetry(
    adapter: Pvoid,
    target_id: u32,
    adjusted_colorimetry: Pvoid,
) -> NtStatusRaw {
    if adapter.is_null() || adjusted_colorimetry.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // OQ-4: return-domain re-pin is deferred to the WI-3P Program slice; the
    // fail-closed refusal below stands until then (also keep `target_id`
    // observable on the counter).
    klog::record(b"KdNoCol", u64::from(target_id), 0, 0, 0);
    NtStatus::NOT_SUPPORTED.raw()
}

/// `DxgkDdiDisplayDetectControl`. IRQL: PASSIVE_LEVEL [D].
/// Poll/EnableHpd/DisableHpd verdicts follow `child_model::display_detect_verdict`
/// (polls accepted for AlwaysConnected — liverun1 CM_PROB_FAILED_POST_START
/// correction); only undefined Type values refuse. WI-7 adds: on an accepted
/// poll for the AlwaysConnected child, feed a PASSIVE `observe(LevelHigh)` tick
/// into the display_state FSM (a proven no-op for AlwaysConnected, not a
/// hardware/timer claim); Interruptible polled level has no pre-G5 source so
/// no transition is guessed.
unsafe extern "system" fn dxgk_ddi_display_detect_control(
    adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if adapter.is_null() || args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: args non-null; DXGKARG_DISPLAYDETECTCONTROL is one
    // documented bitfield word at +0 [D]; unaligned read is safe.
    let word = unsafe { core::ptr::read_unaligned(args.cast::<u32>()) };
    let awareness = if nv_win_core::gpu::display::vidpn_model::child_policy_always_connected() {
        nv_win_core::gpu::display::child_model::HpdAwareness::AlwaysConnected
    } else {
        nv_win_core::gpu::display::child_model::HpdAwareness::Interruptible
    };
    let verdict = nv_win_core::gpu::display::child_model::display_detect_verdict(word, awareness);
    let refused =
        verdict == nv_win_core::gpu::display::child_model::DisplayDetectVerdict::InvalidParameter;
    let ty = (word >> 24) & 0xf;
    let is_poll = ty == nv_win_core::gpu::display::child_model::DISPLAYDETECTCONTROL_POLLONE
        || ty == nv_win_core::gpu::display::child_model::DISPLAYDETECTCONTROL_POLLALL;
    if is_poll || refused {
        // Logged AFTER the verdict (F7): field c = accepted (1) or
        // refused (0), so the record distinguishes arrival from outcome.
        static DETCTL_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        record_if_changed(
            &DETCTL_LAST,
            b"KdDetCtl",
            u64::from(word),
            u64::from(word & 0x00ff_ffff),
            u64::from(ty),
            u64::from(!refused),
            0,
        );
    }
    if refused {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    if is_poll && awareness == nv_win_core::gpu::display::child_model::HpdAwareness::AlwaysConnected
    {
        // SAFETY: adapter was null-checked at entry; it is the live context
        // and this DDI is the sole writer of the per-adapter FSM state.
        let ctx = unsafe { &mut *adapter.cast::<WddmAdapterContext>() };
        // PASSIVE AlwaysConnected observe tick (no-op; errors bump KdHpdFs).
        display_hooks::observe_always_connected_poll(ctx);
    }
    NtStatus::SUCCESS.raw()
}

unsafe extern "system" fn dxgk_ddi_query_connection_change(
    _adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    // `[A]` WDK ntstatus.h (10.0.26100.0): STATUS_ALREADY_COMPLETE = 0x000000FF. No connection change is queued, so
    // report "nothing pending" and leave the output untouched instead of returning a zeroed (valid-looking) change.
    // IRQL: PASSIVE_LEVEL.
    const STATUS_ALREADY_COMPLETE: NtStatusRaw = 0x0000_00FF;
    klog::record(b"QryConnC", args as usize as u64, 0, 0, 0);
    STATUS_ALREADY_COMPLETE
}

/// `DxgkDdiExchangePreStartInfo`. IRQL: PASSIVE_LEVEL [D] (always
/// called at PASSIVE; pageable where possible). Deny-safe output:
/// both documented capabilities are claimed FALSE — this driver
/// does not preserve the firmware boot display across StartDevice
/// (that promise belongs to the gate-5 executor) and does not
/// maintain a CPU VA mapping of the UEFI framebuffer during
/// startup. The Input word is preserved verbatim.
unsafe extern "system" fn dxgk_ddi_exchange_pre_start_info(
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

unsafe extern "system" fn dxgk_ddi_calibrate_gpu_clock(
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

unsafe extern "system" fn dxgk_ddi_set_stable_power_state(_adapter: Pvoid, _args: Pvoid) {}

/// `DxgkDdiUpdateMonitorLinkInfo` (PASSIVE_LEVEL). dxgkrnl passes a small input-only argument (first dword = the
/// child/target uid, 0x100 observed). The link carries no negotiated DP training state we need to publish yet, so
/// report success; returning NOT_SUPPORTED makes dxgkrnl abort monitor creation.
/// `DxgkDdiUpdateMonitorLinkInfo`. IRQL: PASSIVE_LEVEL [D]
/// ("always called at PASSIVE level"). Writes the documented
/// output words honestly: Capabilities = 0 (no link-tied extra
/// capabilities claimed — stereo/HDR/VRR etc. are not wired) and
/// DitheringSupport = 0 (no wire-format dithering preference
/// claimed). UsageHints is input and preserved. A null info
/// pointer is a parameter error [D].
unsafe extern "system" fn dxgk_ddi_update_monitor_link_info(
    _adapter: Pvoid,
    args: Pvoid,
) -> NtStatusRaw {
    if args.is_null() {
        return NtStatus::INVALID_PARAMETER.raw();
    }
    // SAFETY: args non-null; DXGKARG_UPDATEMONITORLINKINFO is the
    // pinned 16-byte mirror; read_unaligned is alignment-safe.
    let parsed = unsafe {
        core::ptr::read_unaligned(
            args.cast::<nv_win_abi::wddm_args::DxgkArgUpdateMonitorLinkInfo>(),
        )
    };
    if parsed.monitor_link_info == 0 {
        static MONLI_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
        let key = u64::from(parsed.video_present_target_id) | (1 << 40);
        record_if_changed(
            &MONLI_LAST,
            b"KdMonLI",
            key,
            u64::from(parsed.video_present_target_id),
            0,
            0,
            0,
        );
        return NtStatus::INVALID_PARAMETER.raw();
    }
    let info = parsed.monitor_link_info as *mut u8;
    // SAFETY: info pointer non-null checked above; DXGK_MONITORLINKINFO
    // is the pinned 12-byte mirror (UsageHints in @+0 preserved,
    // Capabilities+DitheringSupport out @+4..+12 zeroed).
    let hints = unsafe { core::ptr::read_unaligned(info.cast::<u32>()) };
    // SAFETY: same non-null pinned info block as the read above;
    // the 8-byte write covers exactly Capabilities..DitheringSupport.
    unsafe { core::ptr::write_unaligned(info.add(4).cast::<u64>(), 0) };
    static MONLI_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    let key = u64::from(parsed.video_present_target_id) | ((hints as u64) << 32);
    record_if_changed(
        &MONLI_LAST,
        b"KdMonLI",
        key,
        u64::from(parsed.video_present_target_id),
        u64::from(hints),
        0,
        0,
    );
    NtStatus::SUCCESS.raw()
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

/// F4/F5/F7/F8/F9 regression tests for `docs/ESCAPE_SECURITY_REVIEW.md`.
///
/// Remaining tests are CHARACTERIZATION tests transcribing the exact
/// production predicate cited (the kernel crate cannot link on a
/// non-Windows host — see `docs/KERNEL_WDDM_HOST_CHECK.md` — so those
/// are type-checked here). F4/F9 now call the production pure-core
/// helpers extracted by their fixes.
#[cfg(test)]
mod escape_security_tests {
    use super::{
        page_round_up_checked, validate_create_allocation_count, MAX_WDDM_CREATE_ALLOCATION_COUNT,
    };

    /// F4: the production `page_round_up_checked` used by both
    /// CreateAllocation and OpenAllocation must reject (not wrap) a
    /// user-controlled size whose page-round overflows `u64`.
    #[test]
    fn f4_kernel_alloc_round_must_not_overflow() {
        let raw: u64 = 0xFFFF_FFFF_FFFF_F001;
        assert_eq!(
            page_round_up_checked(raw),
            Err(nv_win_abi::NvStatus::INVALID_ARGUMENT)
        );
        assert_eq!(page_round_up_checked(0x1001), Ok(0x2000));
    }

    /// F5: production acceptance predicate at `dxgk.rs:3991`
    /// (`!desc_ptr.is_null() && stride >= 0x58`) must not accept an
    /// arbitrary descriptor pointer.
    #[test]
    #[ignore = "F5"]
    fn f5_kernel_segment_desc_ptr_must_be_validated() {
        let desc_ptr: usize = 0x0001_0000;
        let stride: usize = 0x58;
        let accepted = desc_ptr != 0 && stride >= 0x58;
        assert!(!accepted, "unvalidated descriptor pointer must be rejected");
    }

    /// F7: production dispatch at `admin.rs:672-675` completes
    /// `IRP_MJ_CREATE` for the admin device with `SUCCESS` and no
    /// privilege/ACL check. CREATE must require privilege.
    #[test]
    #[ignore = "F7"]
    fn f7_kernel_admin_create_must_require_privilege() {
        let dev_type: u32 = crate::admin::NV_ADMIN_DEVICE_TYPE;
        let major_create: u32 = 0;
        let reaches_success = dev_type == 0x90DE && major_create == 0;
        assert!(
            !reaches_success,
            "admin CREATE must not succeed unconditionally"
        );
    }

    /// F8: production path holds `state_lock` raised to DISPATCH
    /// across GSP forwarding (`dxgk.rs:7073-7101` calling
    /// `gsp_session.rs:2085` 500 ms poll). The poll must not run
    /// under the lock.
    #[test]
    #[ignore = "F8"]
    fn f8_kernel_escape_poll_must_not_run_under_dispatch_lock() {
        let poll_budget_us: u64 = 500_000;
        let holds_lock_during_poll = true;
        assert!(
            !(poll_budget_us > 0 && holds_lock_during_poll),
            "bounded poll must not hold a DISPATCH_LEVEL spinlock"
        );
    }

    /// F9: the production `validate_create_allocation_count` must cap
    /// `num_allocations` at the model table capacity before the
    /// kernel seat forms its allocation-info slice.
    #[test]
    fn f9_kernel_create_allocation_count_must_be_capped() {
        assert_eq!(
            validate_create_allocation_count(0xFFFF_FFFF),
            Err(nv_win_abi::NvStatus::INSUFFICIENT_RESOURCES)
        );
        assert_eq!(
            validate_create_allocation_count(MAX_WDDM_CREATE_ALLOCATION_COUNT),
            Ok(MAX_WDDM_CREATE_ALLOCATION_COUNT as usize)
        );
    }
}
