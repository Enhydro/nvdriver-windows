#![forbid(unsafe_code)]

//! Pure `#![no_std]` contract model for the remaining OPEN WDDM DDI
//! items from the SRC-2b MS Learn audit: hardware flip-queue VSync
//! interrupt targeting, synchronous flip cancellation, the flip-queue
//! log buffer, and the three handle-resolution callbacks.
//!
//! Sources (public only):
//! - Microsoft Learn WDK DDI docs (`MicrosoftDocs/windows-driver-docs-ddi`,
//!   CC BY 4.0), linked per item below.
//! - Microsoft Learn MS-ERREF "NTSTATUS Values" (CC BY 4.0) for
//!   `STATUS_INVALID_HANDLE = 0xC0000008`.
//! - Repo docs (`docs/FRAME_PACING_WIRING.md`,
//!   `docs/FLIP_COMPLETION_CONTRACT.md`) for existing P6/OQ-P6 context.
//!
//! No proprietary NVIDIA headers, binaries, SDKs, or decompiled output.
//! This module is pure model + host tests only: no kernel DDI wiring,
//! no caps/table changes, no numeric WDK struct layouts are baked.
//!
//! Pinned semantics:
//! - (e) `DXGKDDI_SETINTERRUPTTARGETPRESENTID` /
//!   `DXGKARG_SETINTERRUPTTARGETPRESENTID`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_setinterrupttargetpresentid>,
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-dxgkarg_setinterrupttargetpresentid>,
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/hardware-flip-queue>.
//!   Fields: `VidPnSourceId`, `LayerIndex`, `InterruptTargetPresentId`
//!   (ULONGLONG). `UINT64_MAX` = no VSync interrupt required;
//!   `0` = every interval; any other value = interrupt when currently
//!   scanned PresentId >= target. `ControlInterrupt{,2,3}` disable
//!   overrides the target while disabled, and the latest target is
//!   stored for re-enable. With multiple MPO planes, interrupt is
//!   raised if any plane requires it. The 2-stage disable calls
//!   `DXGK_VSYNC_DISABLE_KEEP_PHASE` (1) before the OS follow-up
//!   `DXGK_VSYNC_DISABLE_NO_PHASE` (2) (<https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ne-d3dkmddi-_dxgk_crtc_vsync_state>).
//! - (e) `DXGKDDI_CANCELFLIPS` / `DXGKARG_CANCELFLIPS` /
//!   `DXGK_CANCELFLIPS_PLANE`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_cancelflips>,
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-dxgkarg_cancelflips>,
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-dxgk_cancelflips_plane>.
//!   Fields: `DXGKARG_CANCELFLIPS { VidPnSourceId, PlaneCount,
//!   ppPlanes }`; `DXGK_CANCELFLIPS_PLANE { PresentIdCancelRequested,
//!   PresentIdCancelled, LayerIndex }`. Requested range is
//!   `[PresentIdCancelRequested, LastSubmittedPresentIdToDriver]`;
//!   `PresentIdCancelled` is 0 (none), equal to requested (all pending
//!   in the range cancelled), or greater (one or more could not be
//!   cancelled). The synchronously cancelled range must be continuous
//!   and, when nonzero, includes the last submitted present ID (no
//!   gaps). Interlocked multi-plane cancels must all choose the same
//!   outcome (don't cancel, or cancel synchronously).
//! - (f) `DXGKDDI_SETFLIPQUEUELOGBUFFER` /
//!   `DXGKARG_SETFLIPQUEUELOGBUFFER`, `DXGKDDI_UPDATEFLIPQUEUELOG` /
//!   `DXGKARG_UPDATEFLIPQUEUELOG`, `DXGK_FLIPQUEUE_LOG_ENTRY`,
//!   `DXGK_MULTIPLANE_OVERLAY_VSYNC_INFO3`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_setflipqueuelogbuffer>,
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-dxgkarg_setflipqueuelogbuffer>,
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-dxgk_flipqueue_log_entry>,
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-dxgk_multiplane_overlay_vsync_info3>,
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_updateflipqueuelog>,
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/display/hardware-flip-queue>.
//!   `SetFlipQueueLogBuffer` is PASSIVE_LEVEL; `LogBufferAddress == NULL`
//!   must return `STATUS_SUCCESS`. Fields: `VidPnSourceId`,
//!   `LayerIndex`, `NumberOfEntries`, `LogBufferAddress`. One
//!   `DXGK_FLIPQUEUE_LOG_ENTRY { PresentId, PresentTimestamp }` per
//!   completed or cancelled flip per plane per active source;
//!   `PresentTimestamp` is `DXGK_HWFLIPQUEUE_TIMESTAMP_CANCELLED` or a
//!   `> 0` QPC scanout start time. The log is circular: after
//!   `NumberOfEntries - 1` the next entry is `0`. `UpdateFlipQueueLog`
//!   (DIRQL) returns `FirstFreeFlipQueueLogEntryIndex` out of band;
//!   `CrtcVsyncWithMultiPlaneOverlay3` reports per-plane
//!   `DXGK_MULTIPLANE_OVERLAY_VSYNC_INFO3 { LayerIndex,
//!   FirstFreeFlipQueueLogEntryIndex }` and the OS reads the range of
//!   previously unreported PresentIds from the log.
//! - (h) `DXGKCB_GETHANDLEDATA` / `DXGKARGCB_GETHANDLEDATA`,
//!   `DXGKCB_GETHANDLEPARENT`, `DXGKCB_ENUMHANDLECHILDREN` /
//!   `DXGKARGCB_ENUMHANDLECHILDREN`, `DXGK_HANDLE_TYPE`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkcb_gethandledata>,
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkargcb_gethandledata>,
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkcb_gethandleparent>,
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkcb_enumhandlechildren>,
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkargcb_enumhandlechildren>,
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ne-d3dkmddi-dxgk_handle_type>.
//!   `DXGKARGCB_GETHANDLEDATA { hObject, Type, Flags }` (Flags
//!   `DeviceSpecific` bit 0 is valid only with `Type ==
//!   DXGK_HANDLE_ALLOCATION`). A NULL return from GetHandleData or
//!   GetHandleParent, or an unexpected NULL from EnumHandleChildren,
//!   requires the current DDI to fail with `STATUS_INVALID_HANDLE`.
//!   EnumHandleChildren returns NULL normally when `Index` exceeds the
//!   number of child allocations; `Index` is zero-based.
//!
//! ## OPEN (not provable from the fetched public pages; never guessed)
//! - (e) `DRIVER_INITIALIZATION_DATA` slot offsets/order for the WDDM
//!   3.0 DDIs (`SetInterruptTargetPresentId`, `CancelFlips`,
//!   `SetFlipQueueLogBuffer`, `UpdateFlipQueueLog`) and the full
//!   `DXGKARG_SETVIDPNSOURCEADDRESSWITHMULTIPLANEOVERLAY3` layout are
//!   not on the fetched Learn pages; kernel registration stays unwired.
//! - (e) Initial `InterruptTargetPresentId` before the first
//!   `SetInterruptTargetPresentId` call is not documented; the model
//!   treats an unset layer as not requesting an interrupt and reports
//!   it as unset rather than inventing a default.
//! - (e) HSync interrupt behavior (the arg page mentions VSync or
//!   HSync) has no separate documented page; only VSync is modeled.
//! - (e) Actual hardware scanned-PresentId source, DIRQL
//!   synchronization with `SetVidPnSourceAddress`/VSync, and the
//!   two-VSync-period delay/hardware phase enforcement of the 2-stage
//!   disable are hardware/kernel integration facts, not modeled.
//! - (e) PresentId 0 as `PresentIdCancelRequested` is ambiguous with
//!   the `PresentIdCancelled == 0` "none cancelled" sentinel; the model
//!   refuses that unrepresentable case instead of guessing.
//! - (e) Asynchronous cancellation reporting via the VSync interrupt
//!   mechanism does not define an explicit async result field on the
//!   fetched pages (and Windows 11 22H2 OS does not support async
//!   cancel); only the synchronous path is modeled.
//! - (f) Numeric value of `DXGK_HWFLIPQUEUE_TIMESTAMP_CANCELLED` is
//!   not shown on the fetched Learn page; modeled symbolically.
//! - (f) Initial `FirstFreeFlipQueueLogEntryIndex` after a fresh
//!   `SetFlipQueueLogBuffer` is not stated; the model starts at 0 and
//!   exposes the index for the caller.
//! - (f) `NumberOfEntries == 0` behavior is not stated; modeled as
//!   `BadCapacity` (valid model range is `1..=8`).
//! - (f) When exactly `NumberOfEntries` entries are written between two
//!   reports, the new `FirstFreeFlipQueueLogEntryIndex` equals the old
//!   one and cannot be distinguished from zero new entries by that
//!   field alone; the range helper returns an empty range for equal
//!   endpoints and this full-wrap ambiguity stays OPEN. More than
//!   `NumberOfEntries` writes between reports overwrite earlier entries
//!   in the circular buffer; FirstFree alone also cannot expose how many
//!   were overwritten (model range is the observable forward distance).
//! - (f) "Earliest of VSync interrupt handler for a flip that required
//!   an interrupt or explicit `UpdateFlipQueueLog`" is pinned as both
//!   reporting the current `FirstFreeFlipQueueLogEntryIndex`; actual
//!   hardware interrupt timing, allocation-failure
//!   `STATUS_NO_MEMORY`/`STATUS_NOT_IMPLEMENTED`, and multi-source
//!   active-display lifecycle remain kernel/hardware OPEN items.
//! - (h) Numeric `DXGK_HANDLE_TYPE` values, x64 arg struct sizes/offsets,
//!   and `DXGKRNL_INTERFACE` callback slot offsets are not printed on
//!   the fetched pages; the model uses symbolic types only.
//! - (h) Status for invalid `DeviceSpecific` + non-allocation `Type`
//!   combinations is not stated; the model returns a validation error
//!   without inventing an NTSTATUS.
//! - (h) `DXGKCB_ACQUIREHANDLEDATA`/`RELEASEHANDLEDATA` lifetime rules
//!   and all kernel DDI wiring are out of scope (pure-model only).

use crate::gpu::display::hw_flip_queue_model::MAX_HW_FLIP_QUEUE_ENTRIES;
use nv_win_abi::NtStatus;

/// Maximum modeled MPO layers / VidPn source planes.
pub const MAX_CONTRACT_LAYERS: usize = 4;
/// Maximum modeled flip-queue log capacity (fixed-storage model bound).
pub const MAX_FLIP_QUEUE_LOG_ENTRIES: usize = 8;
/// `UINT64_MAX` value of `InterruptTargetPresentId` (no VSync interrupt).
pub const INTERRUPT_TARGET_PRESENT_ID_NONE: u64 = u64::MAX;

/// `DXGK_CRTC_VSYNC_STATE` numeric values (Learn page):
/// ENABLE = 0, DISABLE_KEEP_PHASE = 1, DISABLE_NO_PHASE = 2.
pub const VSYNC_STATE_ENABLE: u32 = 0;
pub const VSYNC_STATE_DISABLE_KEEP_PHASE: u32 = 1;
pub const VSYNC_STATE_DISABLE_NO_PHASE: u32 = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VsyncTargetError {
    /// LayerIndex outside the modeled 0..MAX_CONTRACT_LAYERS range.
    BadLayerIndex,
}

/// Outcome of evaluating `SetInterruptTargetPresentId` + ControlInterrupt
/// for one VSync interval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VsyncTargetDecision {
    /// ControlInterrupt(,2,3) disabled VSync: stays disabled regardless of
    /// the stored target.
    SuppressedByControlInterrupt,
    /// Target is `UINT64_MAX`: no VSync interrupt required.
    NoInterruptTarget,
    /// Target is `0`: interrupt required every interval.
    EveryInterval,
    /// Nonzero finite target and scanned PresentId >= target.
    TargetReached,
    /// Nonzero finite target and scanned PresentId < target.
    TargetNotReached,
}

impl VsyncTargetDecision {
    /// Learn "Specifying VSync interrupt behavior": raise if any plane
    /// requires it; disabled ControlInterrupt overrides target.
    pub const fn raises_interrupt(self) -> bool {
        matches!(self, Self::EveryInterval | Self::TargetReached)
    }
}

/// Pure predicate for one plane/layer.
/// Learn DXGKARG_SETINTERRUPTTARGETPRESENTID:
/// `UINT64_MAX` => none; `0` => every interval; other => scanned >= target.
pub const fn classify_vsync_target(
    control_enabled: bool,
    target_present_id: u64,
    scanned_present_id: u64,
) -> VsyncTargetDecision {
    if !control_enabled {
        VsyncTargetDecision::SuppressedByControlInterrupt
    } else if target_present_id == INTERRUPT_TARGET_PRESENT_ID_NONE {
        VsyncTargetDecision::NoInterruptTarget
    } else if target_present_id == 0 {
        VsyncTargetDecision::EveryInterval
    } else if scanned_present_id >= target_present_id {
        VsyncTargetDecision::TargetReached
    } else {
        VsyncTargetDecision::TargetNotReached
    }
}

/// `DXGK_VSYNC_DISABLE_KEEP_PHASE` / `DXGK_VSYNC_DISABLE_NO_PHASE`
/// stage derived from `DXGK_CRTC_VSYNC_STATE` (0 returns None: enabled).
pub const fn vsync_disable_phase(crtc_vsync_state: u32) -> Option<VsyncDisablePhase> {
    match crtc_vsync_state {
        VSYNC_STATE_DISABLE_KEEP_PHASE => Some(VsyncDisablePhase::KeepPhase),
        VSYNC_STATE_DISABLE_NO_PHASE => Some(VsyncDisablePhase::NoPhase),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VsyncDisablePhase {
    /// Interrupts off, VSync phase kept for in-phase re-enable.
    KeepPhase,
    /// Interrupts off, VSync phase may be disabled (power saving).
    NoPhase,
}

/// Learn "2-Stage VSync disable with DxgkDdiSetInterruptTargetPresentId":
/// when a target change disables VSync on the last plane that kept it
/// enabled, KMD should disable VSync interrupts but keep the phase.
pub const fn target_disable_phase(
    any_plane_required_before: bool,
    any_plane_required_after: bool,
) -> Option<VsyncDisablePhase> {
    if any_plane_required_before && !any_plane_required_after {
        Some(VsyncDisablePhase::KeepPhase)
    } else {
        None
    }
}

/// Per-source, per-layer `InterruptTargetPresentId` state.
/// The latest target is retained across ControlInterrupt disable/enable
/// (Learn: KMD is required to store the latest interrupt target present
/// ID so it can be honored once VSync is enabled again).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VsyncInterruptTargetState {
    control_enabled: bool,
    targets: [Option<u64>; MAX_CONTRACT_LAYERS],
}

impl Default for VsyncInterruptTargetState {
    fn default() -> Self {
        Self::new()
    }
}

impl VsyncInterruptTargetState {
    pub const fn new() -> Self {
        Self {
            control_enabled: false,
            targets: [None; MAX_CONTRACT_LAYERS],
        }
    }

    /// ControlInterrupt{,2,3} enable/disable. Targets are preserved.
    pub fn control_interrupt(&mut self, enabled: bool) {
        self.control_enabled = enabled;
    }

    pub const fn control_enabled(&self) -> bool {
        self.control_enabled
    }

    /// `DXGKDDI_SETINTERRUPTTARGETPRESENTID` stores the latest target
    /// for (VidPnSourceId, LayerIndex); DIRQL synchronization is outside
    /// this pure model.
    pub fn set_target(
        &mut self,
        layer_index: u32,
        target_present_id: u64,
    ) -> Result<(), VsyncTargetError> {
        let layer = usize::try_from(layer_index).map_err(|_| VsyncTargetError::BadLayerIndex)?;
        let Some(slot) = self.targets.get_mut(layer) else {
            return Err(VsyncTargetError::BadLayerIndex);
        };
        *slot = Some(target_present_id);
        Ok(())
    }

    pub fn target(&self, layer_index: u32) -> Result<Option<u64>, VsyncTargetError> {
        let layer = usize::try_from(layer_index).map_err(|_| VsyncTargetError::BadLayerIndex)?;
        let Some(slot) = self.targets.get(layer) else {
            return Err(VsyncTargetError::BadLayerIndex);
        };
        Ok(*slot)
    }

    /// One plane's decision. An unset target (before the first
    /// SetInterruptTargetPresentId) returns `TargetNotReached` when
    /// enabled; that initial state is OPEN (see module docs).
    pub fn plane_decision(
        &self,
        layer_index: u32,
        scanned_present_id: u64,
    ) -> Result<VsyncTargetDecision, VsyncTargetError> {
        let Some(target_present_id) = self.target(layer_index)? else {
            if self.control_enabled {
                return Ok(VsyncTargetDecision::TargetNotReached);
            }
            return Ok(VsyncTargetDecision::SuppressedByControlInterrupt);
        };
        Ok(classify_vsync_target(
            self.control_enabled,
            target_present_id,
            scanned_present_id,
        ))
    }

    /// Multiple MPO planes: the VSync interrupt should be raised if any
    /// of the planes requires it (Learn "Specifying VSync interrupt
    /// behavior"). `scanned_present_ids[layer]` is ignored for layers
    /// with no stored target; target 0 wins as every-interval.
    pub fn any_plane_decision(
        &self,
        scanned_present_ids: &[u64; MAX_CONTRACT_LAYERS],
    ) -> VsyncTargetDecision {
        if !self.control_enabled {
            return VsyncTargetDecision::SuppressedByControlInterrupt;
        }
        let mut any_reached = false;
        let mut layer = 0usize;
        while layer < MAX_CONTRACT_LAYERS {
            if let Some(target) = self.targets.get(layer).copied().flatten() {
                if let Some(scanned) = scanned_present_ids.get(layer).copied() {
                    match classify_vsync_target(true, target, scanned) {
                        VsyncTargetDecision::EveryInterval => {
                            return VsyncTargetDecision::EveryInterval;
                        }
                        VsyncTargetDecision::TargetReached => any_reached = true,
                        _ => {}
                    }
                }
            }
            layer += 1;
        }
        if any_reached {
            VsyncTargetDecision::TargetReached
        } else {
            VsyncTargetDecision::TargetNotReached
        }
    }
}

// ---------------------------------------------------------------------------
// (e) Synchronous CancelFlips range + interlocked multi-plane rule
// ---------------------------------------------------------------------------

/// One PresentId in the requested cancel range `[PresentIdCancelRequested,
/// LastSubmittedPresentIdToDriver]`, with whether KMD can remove it
/// synchronously (not already sent to hardware / not displayed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CancelFlipPlaneEntry {
    pub present_id: u64,
    pub cancellable: bool,
}

/// Per-plane synchronous cancel outcome. `NotCancelled` maps to
/// `PresentIdCancelled = 0`; `SynchronouslyCancelled` maps to
/// `PresentIdCancelled = present_id_cancelled`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlaneCancelVerdict {
    NotCancelled,
    SynchronouslyCancelled { present_id_cancelled: u64 },
}

impl PlaneCancelVerdict {
    /// `DXGK_CANCELFLIPS_PLANE.PresentIdCancelled` value.
    pub const fn present_id_cancelled_field(self) -> u64 {
        match self {
            Self::NotCancelled => 0,
            Self::SynchronouslyCancelled {
                present_id_cancelled,
            } => present_id_cancelled,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CancelFlipError {
    /// `LastSubmittedPresentIdToDriver < PresentIdCancelRequested`.
    InvalidRange,
    /// Entries must cover every consecutive PresentId in the requested
    /// range exactly once (no gaps), bounded by the model queue depth.
    NonContinuousRange,
    TooManyEntries,
    ArithmeticOverflow,
    /// Learn "Cancelling interlocked flips on multiple planes": all
    /// interlocked planes must have the same decision.
    InterlockedPlanesDisagree,
    /// `PresentIdCancelled == 0` means "none cancelled"; a cancel-all
    /// request starting at PresentId 0 is unrepresentable.
    ZeroPresentIdAmbiguous,
}

/// Compute synchronous cancel verdict for one plane per Learn example:
/// queue N, N+1, N+2, N+3, N+4; request N+2; N+2 cannot be cancelled,
/// N+3/N+4 can -> `PresentIdCancelled = N+3`. The cancelled range is
/// continuous and, when nonzero, includes the last submitted PresentId,
/// so we take the longest cancellable suffix of the requested range.
pub fn synchronous_cancel_verdict(
    requested_present_id: u64,
    last_submitted_present_id: u64,
    entries: &[CancelFlipPlaneEntry],
) -> Result<PlaneCancelVerdict, CancelFlipError> {
    if last_submitted_present_id < requested_present_id {
        return Err(CancelFlipError::InvalidRange);
    }
    if entries.is_empty() {
        return Err(CancelFlipError::NonContinuousRange);
    }
    if entries.len() > MAX_HW_FLIP_QUEUE_ENTRIES {
        return Err(CancelFlipError::TooManyEntries);
    }
    let expected_len = last_submitted_present_id
        .checked_sub(requested_present_id)
        .and_then(|distance| distance.checked_add(1))
        .ok_or(CancelFlipError::ArithmeticOverflow)?;
    let expected_len =
        usize::try_from(expected_len).map_err(|_| CancelFlipError::TooManyEntries)?;
    if expected_len != entries.len() {
        return Err(CancelFlipError::NonContinuousRange);
    }
    let mut index = 0usize;
    while index < entries.len() {
        let Some(entry) = entries.get(index) else {
            return Err(CancelFlipError::NonContinuousRange);
        };
        let expected = requested_present_id
            .checked_add(index as u64)
            .ok_or(CancelFlipError::ArithmeticOverflow)?;
        if entry.present_id != expected {
            return Err(CancelFlipError::NonContinuousRange);
        }
        index += 1;
    }
    // Find the start of the trailing all-cancellable suffix.
    let mut suffix_start = entries.len();
    let mut cursor = entries.len();
    while cursor > 0 {
        cursor -= 1;
        let Some(entry) = entries.get(cursor) else {
            return Err(CancelFlipError::NonContinuousRange);
        };
        if !entry.cancellable {
            break;
        }
        suffix_start = cursor;
    }
    if suffix_start == entries.len() {
        return Ok(PlaneCancelVerdict::NotCancelled);
    }
    let offset = u64::try_from(suffix_start).map_err(|_| CancelFlipError::ArithmeticOverflow)?;
    let cancelled = requested_present_id
        .checked_add(offset)
        .ok_or(CancelFlipError::ArithmeticOverflow)?;
    if cancelled == 0 {
        return Err(CancelFlipError::ZeroPresentIdAmbiguous);
    }
    Ok(PlaneCancelVerdict::SynchronouslyCancelled {
        present_id_cancelled: cancelled,
    })
}

/// Interlocked multi-plane cancel decision rule: every plane in the
/// interlocked request must either don't-cancel or all cancel
/// synchronously (not a mix).
pub fn require_interlocked_planes_agree(
    verdicts: &[PlaneCancelVerdict],
) -> Result<(), CancelFlipError> {
    let mut any_not_cancelled = false;
    let mut any_synchronously_cancelled = false;
    for verdict in verdicts {
        match verdict {
            PlaneCancelVerdict::NotCancelled => any_not_cancelled = true,
            PlaneCancelVerdict::SynchronouslyCancelled { .. } => any_synchronously_cancelled = true,
        }
    }
    if any_not_cancelled && any_synchronously_cancelled {
        Err(CancelFlipError::InterlockedPlanesDisagree)
    } else {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// (f) Flip queue log buffer lifecycle, one entry per flip, circular range
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipQueueLogError {
    Unbound,
    BadCapacity,
    BadLayerIndex,
    /// `PresentTimestamp` for a displayed flip must be `> 0`.
    InvalidScanoutTimestamp,
    UnresolvedEntryIndex,
    RangeIndexOutOfBounds,
    ArithmeticOverflow,
}

/// `DXGK_FLIPQUEUE_LOG_ENTRY.PresentTimestamp` semantics:
/// `CANCELLED` is `DXGK_HWFLIPQUEUE_TIMESTAMP_CANCELLED` (numeric value
/// OPEN); `ScanoutStart` is a QPC-unit value `> 0` when the flip started
/// being visible on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipQueueLogTimestamp {
    Cancelled,
    ScanoutStart { qpc_timestamp: u64 },
}

/// Pure mirror of `DXGK_FLIPQUEUE_LOG_ENTRY { PresentId,
/// PresentTimestamp }` (two ULONGLONG fields).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipQueueLogEntry {
    pub present_id: u64,
    pub timestamp: FlipQueueLogTimestamp,
}

impl FlipQueueLogEntry {
    pub const fn cancelled(present_id: u64) -> Self {
        Self {
            present_id,
            timestamp: FlipQueueLogTimestamp::Cancelled,
        }
    }

    /// Learn: PresentTimestamp "Value > 0" means scanout start time.
    pub const fn completed(present_id: u64, qpc_timestamp: u64) -> Result<Self, FlipQueueLogError> {
        if qpc_timestamp == 0 {
            return Err(FlipQueueLogError::InvalidScanoutTimestamp);
        }
        Ok(Self {
            present_id,
            timestamp: FlipQueueLogTimestamp::ScanoutStart { qpc_timestamp },
        })
    }
}

/// One completed or cancelled flip for a plane; exactly one log entry is
/// written per outcome.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipQueueLogOutcome {
    Completed { present_id: u64, qpc_timestamp: u64 },
    Cancelled { present_id: u64 },
}

/// Range of previously unreported PresentIds observed by the OS from a
/// `FirstFreeFlipQueueLogEntryIndex` transition (circular buffer).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipQueueLogRange {
    pub start_index: u32,
    pub entry_count: u32,
}

/// Circular range helper: start is `previous_first_free`, count is the
/// forward distance modulo `capacity` to `current_first_free`. Equal
/// endpoints yield an empty range (full-wrap ambiguity is OPEN).
pub fn flip_queue_log_range(
    capacity: usize,
    previous_first_free: usize,
    current_first_free: usize,
) -> Result<FlipQueueLogRange, FlipQueueLogError> {
    if capacity == 0 {
        return Err(FlipQueueLogError::BadCapacity);
    }
    if previous_first_free >= capacity || current_first_free >= capacity {
        return Err(FlipQueueLogError::RangeIndexOutOfBounds);
    }
    let start_index =
        u32::try_from(previous_first_free).map_err(|_| FlipQueueLogError::ArithmeticOverflow)?;
    if previous_first_free == current_first_free {
        return Ok(FlipQueueLogRange {
            start_index,
            entry_count: 0,
        });
    }
    let distance = if current_first_free > previous_first_free {
        current_first_free - previous_first_free
    } else {
        capacity - previous_first_free + current_first_free
    };
    let entry_count = u32::try_from(distance).map_err(|_| FlipQueueLogError::ArithmeticOverflow)?;
    Ok(FlipQueueLogRange {
        start_index,
        entry_count,
    })
}

/// `DXGK_MULTIPLANE_OVERLAY_VSYNC_INFO3` per-plane report plus the
/// `CrtcVsyncWithMultiPlaneOverlay3` source/target context. Learn fields:
/// `LayerIndex` (DWORD, zero-based top-to-bottom), `FirstFreeFlipQueueLogEntryIndex`
/// (ULONG, index after last written entry).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipQueueLogReport {
    pub vid_pn_source_id: u32,
    pub layer_index: u32,
    pub first_free_flip_queue_log_entry_index: u32,
    pub range: FlipQueueLogRange,
}

/// Per-(VidPnSourceId, LayerIndex) flip-queue log model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipQueueLogPlane {
    bound: bool,
    vid_pn_source_id: u32,
    layer_index: u32,
    capacity: usize,
    entries: [Option<FlipQueueLogEntry>; MAX_FLIP_QUEUE_LOG_ENTRIES],
    first_free: usize,
    reported_first_free: usize,
}

impl Default for FlipQueueLogPlane {
    fn default() -> Self {
        Self::new()
    }
}

impl FlipQueueLogPlane {
    pub const fn new() -> Self {
        Self {
            bound: false,
            vid_pn_source_id: 0,
            layer_index: 0,
            capacity: 0,
            entries: [None; MAX_FLIP_QUEUE_LOG_ENTRIES],
            first_free: 0,
            reported_first_free: 0,
        }
    }

    /// `DXGKDDI_SETFLIPQUEUELOGBUFFER` (PASSIVE_LEVEL). If
    /// `LogBufferAddress` is NULL the DDI must return STATUS_SUCCESS:
    /// `log_buffer_address_is_null == true` always yields `Ok(())` and
    /// clears the binding (OS is about to destroy the buffer). Non-NULL
    /// binds a circular buffer for `(VidPnSourceId, LayerIndex)`.
    /// Allocation failures (`STATUS_NO_MEMORY`) and unsupported
    /// (`STATUS_NOT_IMPLEMENTED`) are caller-side OPEN items.
    pub fn set_log_buffer(
        &mut self,
        vid_pn_source_id: u32,
        layer_index: u32,
        log_buffer_address_is_null: bool,
        number_of_entries: u32,
    ) -> Result<(), FlipQueueLogError> {
        if log_buffer_address_is_null {
            *self = Self::new();
            return Ok(());
        }
        let layer = usize::try_from(layer_index).map_err(|_| FlipQueueLogError::BadLayerIndex)?;
        if layer >= MAX_CONTRACT_LAYERS {
            return Err(FlipQueueLogError::BadLayerIndex);
        }
        let capacity =
            usize::try_from(number_of_entries).map_err(|_| FlipQueueLogError::BadCapacity)?;
        if capacity == 0 || capacity > MAX_FLIP_QUEUE_LOG_ENTRIES {
            return Err(FlipQueueLogError::BadCapacity);
        }
        self.bound = true;
        self.vid_pn_source_id = vid_pn_source_id;
        self.layer_index = layer_index;
        self.capacity = capacity;
        self.entries = [None; MAX_FLIP_QUEUE_LOG_ENTRIES];
        // OPEN: initial FirstFreeFlipQueueLogEntryIndex is not stated.
        self.first_free = 0;
        self.reported_first_free = 0;
        Ok(())
    }

    pub const fn is_bound(&self) -> bool {
        self.bound
    }

    fn append(&mut self, entry: FlipQueueLogEntry) -> Result<(), FlipQueueLogError> {
        if !self.bound || self.capacity == 0 || self.capacity > MAX_FLIP_QUEUE_LOG_ENTRIES {
            return Err(FlipQueueLogError::Unbound);
        }
        let Some(slot) = self.entries.get_mut(self.first_free) else {
            return Err(FlipQueueLogError::UnresolvedEntryIndex);
        };
        *slot = Some(entry);
        let next = self
            .first_free
            .checked_add(1)
            .ok_or(FlipQueueLogError::ArithmeticOverflow)?;
        self.first_free = if next == self.capacity { 0 } else { next };
        Ok(())
    }

    /// Write exactly one `DXGK_FLIPQUEUE_LOG_ENTRY` for a completed or
    /// cancelled flip. Learn: KMD must write information for each
    /// completed or cancelled flip for a given MPO plane for each active
    /// VidPnSource. Cancelled entries use the CANCELLED timestamp
    /// (learn hardware-flip-queue "Multiple flips with an expired
    /// TargetFlipTime" also marks superseded expired flips cancelled).
    pub fn record_flip(&mut self, outcome: FlipQueueLogOutcome) -> Result<(), FlipQueueLogError> {
        match outcome {
            FlipQueueLogOutcome::Completed {
                present_id,
                qpc_timestamp,
            } => {
                let entry = FlipQueueLogEntry::completed(present_id, qpc_timestamp)?;
                self.append(entry)
            }
            FlipQueueLogOutcome::Cancelled { present_id } => {
                self.append(FlipQueueLogEntry::cancelled(present_id))
            }
        }
    }

    /// Read one entry in the currently bound buffer.
    pub fn entry_at(&self, index: u32) -> Result<Option<FlipQueueLogEntry>, FlipQueueLogError> {
        if !self.bound {
            return Err(FlipQueueLogError::Unbound);
        }
        let index = usize::try_from(index).map_err(|_| FlipQueueLogError::UnresolvedEntryIndex)?;
        if index >= self.capacity {
            return Err(FlipQueueLogError::UnresolvedEntryIndex);
        }
        self.entries
            .get(index)
            .copied()
            .ok_or(FlipQueueLogError::UnresolvedEntryIndex)
    }

    pub fn first_free_index(&self) -> Result<u32, FlipQueueLogError> {
        if !self.bound {
            return Err(FlipQueueLogError::Unbound);
        }
        u32::try_from(self.first_free).map_err(|_| FlipQueueLogError::ArithmeticOverflow)
    }

    /// `DXGKDDI_UPDATEFLIPQUEUELOG`: DIRQL explicit request returning
    /// `FirstFreeFlipQueueLogEntryIndex` out of band (status is always
    /// SUCCESS; log semantics are unchanged). Only reads the index.
    pub fn update_flip_queue_log(&self) -> Result<u32, FlipQueueLogError> {
        self.first_free_index()
    }

    /// Produce the `DXGK_MULTIPLANE_OVERLAY_VSYNC_INFO3` report for the
    /// plane: returns current `FirstFreeFlipQueueLogEntryIndex` and the
    /// range of entries newly written since the previous report.
    pub fn vsync_info3_report(&mut self) -> Result<FlipQueueLogReport, FlipQueueLogError> {
        if !self.bound {
            return Err(FlipQueueLogError::Unbound);
        }
        let range = flip_queue_log_range(self.capacity, self.reported_first_free, self.first_free)?;
        let first_free =
            u32::try_from(self.first_free).map_err(|_| FlipQueueLogError::ArithmeticOverflow)?;
        self.reported_first_free = self.first_free;
        Ok(FlipQueueLogReport {
            vid_pn_source_id: self.vid_pn_source_id,
            layer_index: self.layer_index,
            first_free_flip_queue_log_entry_index: first_free,
            range,
        })
    }
}

// ---------------------------------------------------------------------------
// (h) Handle resolution callbacks: NULL => STATUS_INVALID_HANDLE
// ---------------------------------------------------------------------------

/// `DXGK_HANDLE_TYPE` symbolic values (Learn order: ALLOCATION then
/// RESOURCE; numeric encodings are OPEN and not baked here).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DxgkHandleType {
    Allocation,
    Resource,
}

/// Pure mirror of `DXGKARGCB_GETHANDLEDATA { hObject, Type, Flags }`.
/// `Flags.DeviceSpecific` (bit 0) is valid only when `Type` is
/// `DXGK_HANDLE_ALLOCATION` (Learn DXGKCB_GETHANDLEDATA remarks).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandleDataRequest {
    pub h_object: u32,
    pub handle_type: DxgkHandleType,
    pub device_specific: bool,
}

impl HandleDataRequest {
    pub const fn new(h_object: u32, handle_type: DxgkHandleType, device_specific: bool) -> Self {
        Self {
            h_object,
            handle_type,
            device_specific,
        }
    }

    pub const fn validate(&self) -> Result<(), HandleContractError> {
        if self.device_specific && !matches!(self.handle_type, DxgkHandleType::Allocation) {
            Err(HandleContractError::DeviceSpecificRequiresAllocation)
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleContractError {
    DeviceSpecificRequiresAllocation,
}

/// Result of one handle callback resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleResolution<T> {
    Resolved(T),
    /// `DXGKCB_ENUMHANDLECHILDREN` returned NULL because `Index` exceeds
    /// the number of child allocations: expected end of enumeration,
    /// not an invalid-handle failure.
    EnumerationEnd,
    /// NULL where resolution was expected: fail current DDI with
    /// `STATUS_INVALID_HANDLE` (`NtStatus::INVALID_HANDLE`).
    InvalidHandle,
}

impl<T> HandleResolution<T> {
    /// DDI status required by the callback's Learn page. Resolved and
    /// expected enumeration end are not failures (SUCCESS is the
    /// non-failure marker); unexpected NULL is STATUS_INVALID_HANDLE.
    pub const fn ddi_status(&self) -> NtStatus {
        match self {
            Self::Resolved(_) | Self::EnumerationEnd => NtStatus::SUCCESS,
            Self::InvalidHandle => NtStatus::INVALID_HANDLE,
        }
    }
}

/// `DXGKCB_GETHANDLEDATA` returns private data pointer; NULL =>
/// `STATUS_INVALID_HANDLE`.
pub fn resolve_handle_data(returned_private_data: Option<usize>) -> HandleResolution<usize> {
    match returned_private_data {
        Some(pointer) => HandleResolution::Resolved(pointer),
        None => HandleResolution::InvalidHandle,
    }
}

/// Validate the request flags then resolve `DXGKCB_GETHANDLEDATA`.
pub fn resolve_handle_data_request(
    request: &HandleDataRequest,
    returned_private_data: Option<usize>,
) -> Result<HandleResolution<usize>, HandleContractError> {
    request.validate()?;
    Ok(resolve_handle_data(returned_private_data))
}

/// `DXGKCB_GETHANDLEPARENT` returns the parent resource handle; NULL =>
/// `STATUS_INVALID_HANDLE`.
pub fn resolve_handle_parent(returned_parent_handle: Option<u32>) -> HandleResolution<u32> {
    match returned_parent_handle {
        Some(parent) => HandleResolution::Resolved(parent),
        None => HandleResolution::InvalidHandle,
    }
}

/// `DXGKCB_ENUMHANDLECHILDREN` with zero-based `Index`:
/// - non-NULL child handle => Resolved;
/// - NULL with `Index >= child_count` => expected EnumerationEnd;
/// - NULL with `Index < child_count` (unexpected; parent invalid or
///   lifetime issue) => InvalidHandle => STATUS_INVALID_HANDLE.
pub fn resolve_enum_handle_children(
    index: u32,
    child_count: u32,
    returned_child_handle: Option<u32>,
) -> HandleResolution<u32> {
    match returned_child_handle {
        Some(child) => HandleResolution::Resolved(child),
        None if index >= child_count => HandleResolution::EnumerationEnd,
        None => HandleResolution::InvalidHandle,
    }
}

#[cfg(test)]
#[path = "wddm_ddi_contracts_model/tests.rs"]
mod tests;
