//! Shared kernel context, wrappers, and helper types for the WDDM miniport.
//!
//! Moved from `dxgk.rs`; the facade re-exports preserve existing `crate::dxgk::*` paths.

use crate::dxgk::{kmdod, DxgkInterface};
use crate::gsp_session::GspRuntimeSession;
use crate::hw_exec::HwExecManager;
use crate::klog;
use crate::nt::{DeviceObject, Pvoid};
use crate::pci::MappedBar0;
use crate::sync::SpinLock;
use core::mem::offset_of;
use core::sync::atomic::{AtomicU32, Ordering};
use nv_win_core::fence_tracker::NodeFences;
use nv_win_core::gpu::display::DisplayEngine;
use nv_win_core::gpu::GpuAdapter;
use nv_win_core::rmapi::RmServer;
use nv_win_core::wddm_state::WddmState;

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
pub(in crate::dxgk) const fn fw_flip_timing(
) -> nv_win_core::gpu::display::flip_chain_model::FlipTiming {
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
pub(in crate::dxgk) struct WddmDeviceWrapper {
    pub(in crate::dxgk) adapter: *mut WddmAdapterContext,
    pub(in crate::dxgk) handle: u32,
}

/// NonPagedPool wrapper handed back to `dxgkrnl` as `hContext` from `DxgkDdiCreateContext`.
#[repr(C)]
pub(in crate::dxgk) struct WddmContextWrapper {
    pub(in crate::dxgk) adapter: *mut WddmAdapterContext,
    pub(in crate::dxgk) handle: u32,
    pub(in crate::dxgk) node_ordinal: u32,
}

/// NonPagedPool wrapper handed back to `dxgkrnl` as `hKmdProcess` from `DxgkDdiCreateProcess`.
#[repr(C)]
pub(in crate::dxgk) struct WddmProcessWrapper {
    pub(in crate::dxgk) adapter: *mut WddmAdapterContext,
    pub(in crate::dxgk) handle: u32,
}

/// NonPagedPool wrapper handed back to `dxgkrnl` as `hAllocation` from `DxgkDdiCreateAllocation`.
#[repr(C)]
pub(in crate::dxgk) struct WddmAllocationWrapper {
    pub(in crate::dxgk) adapter: *mut WddmAdapterContext,
    pub(in crate::dxgk) handle: u32,
    pub(in crate::dxgk) _pad: u32,
    pub(in crate::dxgk) size: u64,
    /// Standard-allocation geometry (0 for UMD-private allocations); used by `DxgkDdiDescribeAllocation`.
    pub(in crate::dxgk) width: u32,
    pub(in crate::dxgk) height: u32,
    pub(in crate::dxgk) format: u32,
    pub(in crate::dxgk) pitch: u32,
}

/// NonPagedPool wrapper handed back to `dxgkrnl` as `hHwQueue` from `DxgkDdiCreateHwQueue`.
#[repr(C)]
pub(in crate::dxgk) struct WddmHwQueueWrapper {
    pub(in crate::dxgk) adapter: *mut WddmAdapterContext,
    pub(in crate::dxgk) handle: u32,
}
