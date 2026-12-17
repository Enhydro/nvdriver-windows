//! Display store wirings extracted from the DDI file (Phase A).
//!
//! Mechanical helpers called by the `dxgk.rs` handlers: retained-EDID
//! descriptor serving (WI-1), GSP EDID retention publish (WI-1/3/4/7),
//! AlwaysConnected poll FSM tick (WI-7) and CommitVidPn store composition
//! (WI-9). All are store-only and caps-neutral; handlers keep the WDK DDI
//! signatures and status tables.

use super::{record_if_changed, WddmAdapterContext};
use crate::display_state::DisplayState;
use crate::klog;
use crate::nt::NtStatusRaw;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use nv_win_abi::NtStatus;
use nv_win_core::gpu::display::child_model::{ChildError, HotplugError, HpdSignal};

/// `STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA` (0xC01D0008, pinned in-tree).
const STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA: NtStatusRaw =
    NtStatus::MONITOR_NO_MORE_DESCRIPTOR_DATA.raw();

fn copy_descriptor_slice(src: &[u8], off: usize, copy_len: usize, out: &mut [u8]) -> NtStatusRaw {
    let end = match off.checked_add(copy_len) {
        Some(e) => e,
        None => return STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA,
    };
    let bytes = match src.get(off..end) {
        Some(b) if b.len() == copy_len => b,
        _ => return STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA,
    };
    out.fill(0);
    let dst = match out.get_mut(..copy_len) {
        Some(d) => d,
        None => return NtStatus::INVALID_PARAMETER.raw(),
    };
    dst.copy_from_slice(bytes);
    NtStatus::SUCCESS.raw()
}

/// Serves one descriptor slice from retained validated EDID (WI-1) or the
/// synthetic fallback when retention has no validated source.
///
/// IRQL: PASSIVE_LEVEL entry; the snapshot/query/copy runs under a brief
/// DISPATCH `state_lock` hold with no allocation, RPC, or wait. Copies are
/// bounds-checked (`get`), never unchecked indexing; `DescriptorExhausted`
/// maps to `STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA` (0xC01D0008).
#[inline(never)]
pub(in crate::dxgk) fn serve_device_descriptor(
    ctx: &WddmAdapterContext,
    connected: bool,
    off: usize,
    length: usize,
    out: &mut [u8],
) -> NtStatusRaw {
    // SAFETY: state_lock was initialized at AddDevice before first use; the
    // hold covers only snapshot + pure slice math + a bounded byte copy.
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    let (blocks, src) = ctx.display_state.retained_descriptor_source();
    if blocks != 0 {
        return match nv_win_core::gpu::display::child_model::query_descriptor(
            blocks, connected, off, length,
        ) {
            Ok(slice) => copy_descriptor_slice(src, off, slice.copy_len, out),
            Err(ChildError::DescriptorExhausted) => STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA,
            Err(_) => STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA,
        };
    }
    // No validated retention source: preserve the existing single-block
    // synthetic fallback behavior byte-for-byte.
    let fallback_valid =
        nv_win_core::gpu::display::dcb::validate_edid_block(&ctx.display.edid_block0);
    let (pseudo_blocks, fallback_src): (u8, &[u8]) = if fallback_valid {
        (1, ctx.display.edid_block0.as_slice())
    } else {
        (0, &[])
    };
    match nv_win_core::gpu::display::child_model::query_descriptor(
        pseudo_blocks,
        connected,
        off,
        length,
    ) {
        Ok(slice) => copy_descriptor_slice(fallback_src, off, slice.copy_len, out),
        Err(ChildError::DescriptorExhausted) => STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA,
        Err(_) => {
            if pseudo_blocks == 0 && off < ctx.display.edid_block0.len() {
                out.fill(0);
                match ctx.display.read_edid(off, out) {
                    Ok(_) => NtStatus::SUCCESS.raw(),
                    Err(e) => NtStatus::from_nv_status(e).raw(),
                }
            } else {
                STATUS_MONITOR_NO_MORE_DESCRIPTOR_DATA
            }
        }
    }
}

/// Copies the validated GSP-cached EDID bytes into adapter retention.
///
/// IRQL: PASSIVE_LEVEL. Validation/copy to a stack-local candidate happens
/// before `state_lock`; only the fixed-size publication runs under the brief
/// DISPATCH hold. A failed validation leaves the previous retention triple
/// authoritative (write-ahead pattern); the caller resets retention at start.
#[inline(never)]
/// # Safety
/// ctx is this adapter's live context; gsp_session is its live null or pool
/// session pointer from AddDevice and the post-boot EDID cache is immutable.
pub(in crate::dxgk) unsafe fn retain_edid_from_gsp(ctx: &mut WddmAdapterContext) {
    let gsp = ctx.gsp_session;
    if gsp.is_null() {
        return;
    }
    // SAFETY: gsp is the adapter's pool session pointer null-checked above; the
    // EDID cache fields are read at PASSIVE after GSP boot completed.
    let (valid, src): (bool, &[u8]) = unsafe {
        let session = &*gsp;
        (session.edid_valid, session.edid.as_slice())
    };
    if !valid {
        return;
    }
    let mut candidate = [0u8; crate::display_state::RETAINED_EDID_BYTES];
    let blocks =
        match crate::display_state::DisplayState::prepare_edid_candidate(src, &mut candidate) {
            Some(b) => b,
            None => return,
        };
    // SAFETY: state_lock was initialized at AddDevice before first use; this is
    // a brief fixed-size copy under DISPATCH with no allocation/RPC/wait.
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    ctx.display_state.publish_prepared_edid(&candidate, blocks);
}

/// Feeds one PASSIVE `observe(LevelHigh)` tick for an accepted poll of the
/// AlwaysConnected child (WI-7). A proven no-op for AlwaysConnected (no
/// hardware/timer claim); FSM errors leave state unchanged and bump `KdHpdFs`.
///
/// IRQL: PASSIVE_LEVEL; brief DISPATCH `state_lock` hold, no allocation.
pub(in crate::dxgk) fn observe_always_connected_poll(ctx: &mut WddmAdapterContext) {
    static HOTPLUG_TICK: AtomicU32 = AtomicU32::new(0);
    let now = HOTPLUG_TICK
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |t| {
            Some(t.saturating_add(1))
        })
        .unwrap_or(u32::MAX);
    // SAFETY: state_lock initialized at AddDevice; brief DISPATCH hold around
    // a pure FSM observation (no allocation/RPC/wait).
    let _guard = unsafe { ctx.state_lock.lock_raise_to_dpc() };
    if let Err(e) = ctx.display_state.observe_hotplug(HpdSignal::LevelHigh, now) {
        let code = match e {
            HotplugError::ZeroDebounce => 1u64,
            HotplugError::TimeWentBackwards => 2,
            HotplugError::GenerationExhausted => 3,
            HotplugError::StaleEdidGeneration => 4,
            HotplugError::NotConnected => 5,
            HotplugError::InvalidState => 6,
        };
        klog::record(b"KdHpdFs", code, u64::from(now), 0, 0);
    }
}

/// WI-9 CommitVidPn store consumption (inside the handler's existing single
/// `state_lock` hold): clear stale viewport/gamma stores and recompute the
/// WI-6 viewport plan from source mode and retained target native. Powered-off
/// skips planning; no FP/LUT generation here; `KdNoInt` logs the integer/
/// AspectFit fallback once per state change. Returns whether a plan was stored.
///
/// IRQL: PASSIVE_LEVEL entry (caller holds `state_lock`); pure integer math.
pub(in crate::dxgk) fn note_commit_stores(
    display_state: &mut DisplayState,
    source_width: u32,
    source_height: u32,
    flags: u32,
) -> bool {
    let powered_off = (flags & nv_win_abi::wddm_args::COMMITVIDPN_FLAG_PATH_POWERED_OFF) != 0;
    let planned = display_state.commit_stores_for_mode(source_width, source_height, powered_off);
    static NOINT_LAST: AtomicU64 = AtomicU64::new(u64::MAX);
    record_if_changed(
        &NOINT_LAST,
        b"KdNoInt",
        u64::from(planned),
        u64::from(source_width),
        u64::from(source_height),
        u64::from(powered_off),
        u64::from(planned),
    );
    planned
}
