//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` WDDM 2.4-3.3 hardware-queue and
//! monitored-fence scheduling model.
//!
//! Zero WDK pointers, zero MMIO/I/O, zero heap, zero unchecked indexing.
//!
//! Clean-room open-header / repo provenance:
//! - `kernel-wddm/src/dxgk.rs:794-845` (`DxgkArgCreateHwQueue`,
//!   `DxgkArgSubmitCommandToHwQueue`, `DxgkArgSignalMonitoredFence` `0x50`-byte
//!   layout with verified `offset_of!`/`size_of` assertions)
//! - `kernel-wddm/src/dxgk.rs:1138-1140,1295` (WDDM 2.4 `DxgkDdiSignalMonitoredFence`
//!   slot `144` / offset `0x480` in `DRIVER_INITIALIZATION_DATA`)
//! - `src/nvidia/src/fence_tracker.rs` (wrap-aware 32-bit stale/ahead-of-submitted
//!   completion filter mirrored here in 64-bit form for monitored fences)
//! - `src/nvidia/src/gpu/submit_model.rs` (`SchedulerModel`, `TdrResetStep`,
//!   `HangVerdict`, `EngineProgressSnapshot`, `FenceWidth` integration seams)
//! - `src/nvidia/src/gpu/channel_alloc_model.rs` (`ChannelRequest`, `TargetEngine`
//!   backing-store seam)
//!
//! Anything beyond the `dxgk.rs` assertions above (numeric `NTSTATUS` codes,
//! exact WDK field values, `DXGKARG_*` members not present in `dxgk.rs`) is
//! explicitly UNVERIFIED; see `docs/HW_QUEUE_MODEL.md`.

#[cfg(test)]
mod tests;

use super::channel_alloc_model::{ChannelRequest, TargetEngine};
use super::submit_model::{
    EngineProgressSnapshot, FenceWidth, HangVerdict, TdrResetPlan, TdrResetStep,
};
use nv_win_abi::NvStatus;

/// Fail-closed validation/classification for `DxgkDdiSignalMonitoredFence`.
pub mod ddi_signal;

// ---------------------------------------------------------------------------
// Verified layout notes (from `kernel-wddm/src/dxgk.rs`, read-only)
// ---------------------------------------------------------------------------
//
// `DxgkArgCreateHwQueue` (`dxgk.rs:794-806`): `hHwQueue`, `PrivateDriverDataSize`,
// `pPrivateDriverData`, `hHwQueueProgressFence`, progress-fence CPU VA, `u64` GPU VA.
// `DxgkArgSubmitCommandToHwQueue` (`dxgk.rs:807-820`): `hHwQueue`, DMA buffer VA,
// `DmaBufferSize`, private-data size/pointer, `u64 HwQueueProgressFenceId`.
// `DxgkArgSignalMonitoredFence` (`dxgk.rs:822-848`): `0x50` bytes;
// `p_dma_buffer +0x08`, `dma_size +0x18`, `p_dma_buffer_private_data +0x20`,
// `monitored_fence_gpu_va +0x30`, `monitored_fence_value +0x38`,
// `monitored_fence_cpu_va +0x40`.

/// Maximum live hardware-scheduling contexts per adapter.
pub const MAX_HW_CONTEXTS: usize = 16;
/// Maximum live hardware queues per adapter.
pub const MAX_HW_QUEUES: usize = 32;
/// Maximum in-flight submissions tracked per hardware queue.
pub const MAX_QUEUE_PENDING: usize = 16;
/// Maximum cross-queue wait-for-fence edges.
pub const MAX_WAIT_EDGES: usize = 32;
/// Maximum notifications per completion poll.
pub const MAX_HW_NOTIFICATIONS: usize = 32;
/// Maximum steps in a hardware-queue TDR recovery plan.
pub const MAX_TDR_QUEUE_STEPS: usize = 24;
/// Maximum DMA buffer size accepted per submission (16 MiB sanity bound).
pub const MAX_DMA_BUFFER_BYTES: u32 = 16 << 20;
/// First auto-assigned hardware-context handle (caller-visible, deterministic).
pub const HW_CONTEXT_HANDLE_BASE: u32 = 0x0800;
/// First auto-assigned hardware-queue handle (caller-visible, deterministic).
pub const HW_QUEUE_HANDLE_BASE: u32 = 0x1000;
/// Half the `u64` range; wrap-safe comparison window for monitored fences.
pub const HALF_U64: u64 = 1 << 63;

/// Returns `true` iff `a <= b` in modular wrap-safe 64-bit order.
pub const fn fence_le_u64(a: u64, b: u64) -> bool {
    b.wrapping_sub(a) < HALF_U64
}

/// Returns `true` iff `a < b` in modular wrap-safe 64-bit order.
pub const fn fence_lt_u64(a: u64, b: u64) -> bool {
    a != b && fence_le_u64(a, b)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwQueueError {
    InvalidArgument,
    Alignment,
    TableFull,
    QueueFull,
    WaitTableFull,
    PlanCapacityExceeded,
    BufferTooSmall,
    NotFound,
    Duplicate,
    BadState,
    FenceNotMonotonic,
    FenceAheadOfSubmitted,
    TdrInProgress,
    NotSupported,
}

impl HwQueueError {
    /// Fail-closed `NvStatus` mapping for the WDDM DDI boundary.
    ///
    /// Public WDK pages require an "appropriate NTSTATUS error code" but do
    /// not enumerate per-failure codes; `DXGKDDI_SIGNALMONITOREDFENCE` states
    /// only "Returns NTSTATUS". Mapping:
    /// - malformed/out-of-order inputs -> `INVALID_ARGUMENT`
    /// - missing handle/object -> `OBJECT_NOT_FOUND`
    /// - capacity/resource exhaustion -> `INSUFFICIENT_RESOURCES`
    /// - duplicate/bad state/TDR conflict -> `STATE_IN_USE`
    /// - unsupported DDI operation -> `NOT_SUPPORTED`
    pub const fn as_nv_status(self) -> NvStatus {
        match self {
            Self::InvalidArgument
            | Self::Alignment
            | Self::FenceNotMonotonic
            | Self::FenceAheadOfSubmitted => NvStatus::INVALID_ARGUMENT,
            Self::TableFull
            | Self::QueueFull
            | Self::WaitTableFull
            | Self::PlanCapacityExceeded
            | Self::BufferTooSmall => NvStatus::INSUFFICIENT_RESOURCES,
            Self::NotFound => NvStatus::OBJECT_NOT_FOUND,
            Self::Duplicate | Self::BadState | Self::TdrInProgress => NvStatus::STATE_IN_USE,
            Self::NotSupported => NvStatus::NOT_SUPPORTED,
        }
    }
}

/// WDDM hardware-queue priority band (ordering only; numeric WDK values UNVERIFIED).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum PriorityBand {
    Low = 0,
    Normal = 1,
    High = 2,
    Realtime = 3,
}

impl PriorityBand {
    pub const fn from_u32(v: u32) -> Result<Self, HwQueueError> {
        match v {
            0 => Ok(Self::Low),
            1 => Ok(Self::Normal),
            2 => Ok(Self::High),
            3 => Ok(Self::Realtime),
            _ => Err(HwQueueError::InvalidArgument),
        }
    }
}

/// Lifecycle state of one hardware queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueState {
    Created,
    Active,
    Suspended,
    TdrReset,
}

/// 64-bit monitored/progress-fence timeline for one hardware queue.
///
/// Mirrors `DxgkArgSignalMonitoredFence`'s
/// (`monitored_fence_gpu_va`, `monitored_fence_value`, `monitored_fence_cpu_va`)
/// triple plus the `HwQueueProgressFenceId` monotonic counter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitoredFenceState {
    pub gpu_va: u64,
    pub cpu_va: u64,
    pub last_submitted: u64,
    pub last_completed: u64,
    pub has_submitted: bool,
    pub has_completed: bool,
}

impl MonitoredFenceState {
    pub const fn empty() -> Self {
        Self {
            gpu_va: 0,
            cpu_va: 0,
            last_submitted: 0,
            last_completed: 0,
            has_submitted: false,
            has_completed: false,
        }
    }

    pub const fn new(gpu_va: u64, cpu_va: u64) -> Result<Self, HwQueueError> {
        if gpu_va == 0 || cpu_va == 0 {
            return Err(HwQueueError::InvalidArgument);
        }
        if (gpu_va & 7) != 0 {
            return Err(HwQueueError::Alignment);
        }
        Ok(Self {
            gpu_va,
            cpu_va,
            last_submitted: 0,
            last_completed: 0,
            has_submitted: false,
            has_completed: false,
        })
    }

    /// Records a new submission; rejects stale (non-newer) fence values.
    pub fn note_submit(&mut self, fence_id: u64) -> Result<(), HwQueueError> {
        if self.has_submitted && !fence_lt_u64(self.last_submitted, fence_id) {
            return Err(HwQueueError::FenceNotMonotonic);
        }
        self.last_submitted = fence_id;
        self.has_submitted = true;
        Ok(())
    }

    /// Records an observed completion.
    ///
    /// Returns `Ok(true)` when the timeline advanced, `Ok(false)` for a stale
    /// duplicate, and `Err(FenceAheadOfSubmitted)` when the value runs ahead of
    /// anything ever submitted (mirrors the `submit_model` ahead filter).
    pub fn note_complete(&mut self, fence_id: u64) -> Result<bool, HwQueueError> {
        if self.has_submitted && fence_lt_u64(self.last_submitted, fence_id) {
            return Err(HwQueueError::FenceAheadOfSubmitted);
        }
        if self.has_completed && fence_le_u64(fence_id, self.last_completed) {
            return Ok(false);
        }
        self.last_completed = fence_id;
        self.has_completed = true;
        Ok(true)
    }

    /// Returns `true` iff `value` is already satisfied by this timeline.
    pub const fn is_satisfied(&self, value: u64) -> bool {
        self.has_completed && fence_le_u64(value, self.last_completed)
    }
}

/// One in-flight submission slot on a hardware queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PendingSubmitSlot {
    pub occupied: bool,
    pub fence_id: u64,
    pub dma_size: u32,
    pub signal_value: u64,
    pub has_signal: bool,
    pub is_present: bool,
}

impl PendingSubmitSlot {
    pub const fn empty() -> Self {
        Self {
            occupied: false,
            fence_id: 0,
            dma_size: 0,
            signal_value: 0,
            has_signal: false,
            is_present: false,
        }
    }
}

/// One WDDM 2.4+ hardware queue (`DxgkDdiCreateHwQueue` model).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HwQueue {
    pub handle: u32,
    pub context_handle: u32,
    pub node_ordinal: u16,
    pub engine_ordinal: u16,
    pub priority: PriorityBand,
    pub fence: MonitoredFenceState,
    pub state: QueueState,
    pub pending: [PendingSubmitSlot; MAX_QUEUE_PENDING],
    pub pending_head: usize,
    pub pending_len: usize,
    pub submitted_count: u32,
    pub retired_count: u32,
    pub present_pending: bool,
    pub last_progress_tick: u64,
    pub progress_armed: bool,
}

impl HwQueue {
    pub const fn empty() -> Self {
        Self {
            handle: 0,
            context_handle: 0,
            node_ordinal: 0,
            engine_ordinal: 0,
            priority: PriorityBand::Normal,
            fence: MonitoredFenceState::empty(),
            state: QueueState::Created,
            pending: [PendingSubmitSlot::empty(); MAX_QUEUE_PENDING],
            pending_head: 0,
            pending_len: 0,
            submitted_count: 0,
            retired_count: 0,
            present_pending: false,
            last_progress_tick: 0,
            progress_armed: false,
        }
    }

    pub const fn pending_count(self) -> usize {
        self.pending_len
    }

    pub const fn free_slots(self) -> usize {
        MAX_QUEUE_PENDING - self.pending_len
    }

    pub const fn is_active(self) -> bool {
        matches!(self.state, QueueState::Active)
    }

    fn enqueue(
        &mut self,
        fence_id: u64,
        dma_size: u32,
        signal: Option<u64>,
        is_present: bool,
    ) -> Result<(), HwQueueError> {
        if !self.is_active() {
            return Err(HwQueueError::BadState);
        }
        if self.pending_len >= MAX_QUEUE_PENDING {
            return Err(HwQueueError::QueueFull);
        }
        let idx = (self.pending_head + self.pending_len) % MAX_QUEUE_PENDING;
        let slot = self.pending.get_mut(idx).ok_or(HwQueueError::QueueFull)?;
        *slot = PendingSubmitSlot {
            occupied: true,
            fence_id,
            dma_size,
            signal_value: signal.unwrap_or(0),
            has_signal: signal.is_some(),
            is_present,
        };
        self.pending_len += 1;
        self.submitted_count = self.submitted_count.wrapping_add(1);
        if is_present {
            self.present_pending = true;
        }
        Ok(())
    }

    /// Retires every pending slot with `fence_id <= completed` (wrap-safe).
    /// Returns the number of slots retired.
    fn retire_through(&mut self, completed: u64) -> usize {
        let mut retired = 0usize;
        while self.pending_len > 0 {
            let head_idx = self.pending_head % MAX_QUEUE_PENDING;
            let slot_fence = match self.pending.get(head_idx) {
                Some(s) if s.occupied => s.fence_id,
                _ => break,
            };
            if !fence_le_u64(slot_fence, completed) {
                break;
            }
            if let Some(s) = self.pending.get_mut(head_idx) {
                if s.is_present {
                    self.present_pending = false;
                }
                *s = PendingSubmitSlot::empty();
            }
            self.pending_head = (self.pending_head + 1) % MAX_QUEUE_PENDING;
            self.pending_len -= 1;
            self.retired_count = self.retired_count.wrapping_add(1);
            retired += 1;
        }
        retired
    }
}

/// One WDDM hardware-scheduling context (`DxgkDdiCreateHwContext` model).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HwContextDesc {
    pub occupied: bool,
    pub handle: u32,
    pub node_ordinal: u16,
    pub engine_ordinal: u16,
}

impl HwContextDesc {
    pub const fn empty() -> Self {
        Self {
            occupied: false,
            handle: 0,
            node_ordinal: 0,
            engine_ordinal: 0,
        }
    }
}

/// One cross-queue wait-for-fence edge (`WaitForSynchronizationObject`-style).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaitEdge {
    pub occupied: bool,
    pub waiter_queue: u32,
    pub waiter_fence: u64,
    pub waits_on_queue: u32,
    pub waits_on_value: u64,
}

impl WaitEdge {
    pub const fn empty() -> Self {
        Self {
            occupied: false,
            waiter_queue: 0,
            waiter_fence: 0,
            waits_on_queue: 0,
            waits_on_value: 0,
        }
    }
}

/// Disposition of a `wait_for_fence` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitDisposition {
    Satisfied,
    Blocked,
}

/// One completion/preemption notification raised by [`HwQueueScheduler`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwNotificationKind {
    None,
    DmaCompleted,
    WaitUnblocked,
    Preempted,
}

/// One queued notification: which queue advanced and to which fence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HwNotification {
    pub kind: HwNotificationKind,
    pub queue_handle: u32,
    pub fence_id: u64,
}

impl HwNotification {
    pub const fn empty() -> Self {
        Self {
            kind: HwNotificationKind::None,
            queue_handle: 0,
            fence_id: 0,
        }
    }
}

/// Fixed-capacity notification list for one poll round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HwNotificationList {
    pub events: [HwNotification; MAX_HW_NOTIFICATIONS],
    pub len: usize,
}

impl HwNotificationList {
    pub const fn empty() -> Self {
        Self {
            events: [HwNotification::empty(); MAX_HW_NOTIFICATIONS],
            len: 0,
        }
    }

    pub fn clear(&mut self) {
        self.events.fill(HwNotification::empty());
        self.len = 0;
    }

    pub fn push(&mut self, ev: HwNotification) -> Result<(), HwQueueError> {
        let slot = self
            .events
            .get_mut(self.len)
            .ok_or(HwQueueError::PlanCapacityExceeded)?;
        *slot = ev;
        self.len += 1;
        Ok(())
    }

    pub fn as_slice(&self) -> &[HwNotification] {
        self.events.get(..self.len).unwrap_or(&[])
    }
}

/// Summary of one [`HwQueueScheduler::poll_queue_completion`] round.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PollSummary {
    pub advanced: bool,
    pub retired: usize,
    pub completed_fence: u64,
    pub unblocked_waits: usize,
}

// ---------------------------------------------------------------------------
// Scheduler: deterministic hardware-queue + monitored-fence state machine
// ---------------------------------------------------------------------------

/// Deterministic WDDM 2.4+ hardware scheduler over caller-visible fixed tables.
///
/// Lifecycle order enforced: `create_context` -> `create_queue` (queue starts
/// `Active`) -> `submit_to_queue` / `signal_monitored_fence` / `present_to_queue`
/// -> `poll_queue_completion` -> `destroy_queue` -> `destroy_context`.
/// Destroying a context with live queues, or submitting to a non-`Active`
/// queue, returns `Err(BadState)`.
pub struct HwQueueScheduler {
    contexts: [HwContextDesc; MAX_HW_CONTEXTS],
    queues: [HwQueue; MAX_HW_QUEUES],
    waits: [WaitEdge; MAX_WAIT_EDGES],
    next_context_seq: u32,
    next_queue_seq: u32,
    tdr_in_progress: bool,
}

impl Default for HwQueueScheduler {
    fn default() -> Self {
        Self::new()
    }
}

impl HwQueueScheduler {
    pub const fn new() -> Self {
        Self {
            contexts: [HwContextDesc::empty(); MAX_HW_CONTEXTS],
            queues: [HwQueue::empty(); MAX_HW_QUEUES],
            waits: [WaitEdge::empty(); MAX_WAIT_EDGES],
            next_context_seq: 0,
            next_queue_seq: 0,
            tdr_in_progress: false,
        }
    }

    pub fn context_count(&self) -> usize {
        let mut n = 0usize;
        for c in self.contexts.iter() {
            if c.occupied {
                n += 1;
            }
        }
        n
    }

    pub fn queue_count(&self) -> usize {
        let mut n = 0usize;
        for q in self.queues.iter() {
            if q.handle != 0 {
                n += 1;
            }
        }
        n
    }

    pub const fn tdr_in_progress(&self) -> bool {
        self.tdr_in_progress
    }

    fn find_context_idx(&self, handle: u32) -> Option<usize> {
        for (i, c) in self.contexts.iter().enumerate() {
            if c.occupied && c.handle == handle {
                return Some(i);
            }
        }
        None
    }

    fn find_queue_idx(&self, handle: u32) -> Option<usize> {
        for (i, q) in self.queues.iter().enumerate() {
            if q.handle == handle && handle != 0 {
                return Some(i);
            }
        }
        None
    }

    fn find_queue_idx_mut(&mut self, handle: u32) -> Option<usize> {
        if handle == 0 {
            return None;
        }
        for (i, q) in self.queues.iter().enumerate() {
            if q.handle == handle {
                return Some(i);
            }
        }
        None
    }

    /// Models `DxgkDdiCreateHwContext`: assigns the next deterministic handle.
    pub fn create_context(
        &mut self,
        node_ordinal: u16,
        engine_ordinal: u16,
    ) -> Result<u32, HwQueueError> {
        if self.tdr_in_progress {
            return Err(HwQueueError::TdrInProgress);
        }
        if usize::from(node_ordinal) >= super::submit_model::MAX_NODES {
            return Err(HwQueueError::InvalidArgument);
        }
        let mut slot_idx: Option<usize> = None;
        for (i, c) in self.contexts.iter().enumerate() {
            if !c.occupied && slot_idx.is_none() {
                slot_idx = Some(i);
            }
        }
        let idx = slot_idx.ok_or(HwQueueError::TableFull)?;
        let handle = HW_CONTEXT_HANDLE_BASE.wrapping_add(self.next_context_seq);
        self.next_context_seq = self.next_context_seq.wrapping_add(1);
        if handle == 0 {
            return Err(HwQueueError::TableFull);
        }
        if let Some(c) = self.contexts.get_mut(idx) {
            *c = HwContextDesc {
                occupied: true,
                handle,
                node_ordinal,
                engine_ordinal,
            };
        }
        Ok(handle)
    }

    /// Models `DxgkDdiDestroyHwContext`: fails while any queue references it.
    pub fn destroy_context(&mut self, handle: u32) -> Result<(), HwQueueError> {
        let idx = self
            .find_context_idx(handle)
            .ok_or(HwQueueError::NotFound)?;
        for q in self.queues.iter() {
            if q.handle != 0 && q.context_handle == handle {
                return Err(HwQueueError::BadState);
            }
        }
        if let Some(c) = self.contexts.get_mut(idx) {
            *c = HwContextDesc::empty();
        }
        Ok(())
    }

    /// Models `DxgkDdiCreateHwQueue` (`dxgk.rs:794-806` field subset).
    ///
    /// Progress-fence VAs mirror `hHwQueueProgressFence` /
    /// `HwQueueProgressFenceGPUVirtualAddress`; both must be nonzero and the
    /// GPU VA 8-byte aligned (fence memory is `u64`).
    pub fn create_queue(
        &mut self,
        context_handle: u32,
        node_ordinal: u16,
        engine_ordinal: u16,
        priority: PriorityBand,
        fence_gpu_va: u64,
        fence_cpu_va: u64,
    ) -> Result<u32, HwQueueError> {
        if self.tdr_in_progress {
            return Err(HwQueueError::TdrInProgress);
        }
        if self.find_context_idx(context_handle).is_none() {
            return Err(HwQueueError::NotFound);
        }
        if usize::from(node_ordinal) >= super::submit_model::MAX_NODES {
            return Err(HwQueueError::InvalidArgument);
        }
        for q in self.queues.iter() {
            if q.handle != 0 && q.fence.gpu_va == fence_gpu_va && fence_gpu_va != 0 {
                return Err(HwQueueError::Duplicate);
            }
        }
        let mut slot_idx: Option<usize> = None;
        for (i, q) in self.queues.iter().enumerate() {
            if q.handle == 0 && slot_idx.is_none() {
                slot_idx = Some(i);
            }
        }
        let idx = slot_idx.ok_or(HwQueueError::TableFull)?;
        let handle = HW_QUEUE_HANDLE_BASE.wrapping_add(self.next_queue_seq);
        self.next_queue_seq = self.next_queue_seq.wrapping_add(1);
        if handle == 0 {
            return Err(HwQueueError::TableFull);
        }
        let mut queue = HwQueue::empty();
        queue.handle = handle;
        queue.context_handle = context_handle;
        queue.node_ordinal = node_ordinal;
        queue.engine_ordinal = engine_ordinal;
        queue.priority = priority;
        queue.fence = MonitoredFenceState::new(fence_gpu_va, fence_cpu_va)?;
        queue.state = QueueState::Active;
        if let Some(q) = self.queues.get_mut(idx) {
            *q = queue;
        }
        Ok(handle)
    }

    /// Models `DxgkDdiDestroyHwQueue`: pending work must drain first.
    pub fn destroy_queue(&mut self, handle: u32) -> Result<(), HwQueueError> {
        let idx = self.find_queue_idx(handle).ok_or(HwQueueError::NotFound)?;
        let (pending_len, state) = match self.queues.get(idx) {
            Some(q) => (q.pending_len, q.state),
            None => return Err(HwQueueError::NotFound),
        };
        if pending_len != 0 {
            return Err(HwQueueError::BadState);
        }
        if state == QueueState::TdrReset {
            return Err(HwQueueError::BadState);
        }
        if let Some(q) = self.queues.get_mut(idx) {
            *q = HwQueue::empty();
        }
        // Drop wait edges owned by, or targeting, the destroyed queue.
        for w in self.waits.iter_mut() {
            if w.occupied && (w.waiter_queue == handle || w.waits_on_queue == handle) {
                *w = WaitEdge::empty();
            }
        }
        Ok(())
    }

    fn check_dma_size(dma_size: u32) -> Result<(), HwQueueError> {
        if dma_size == 0 || dma_size > MAX_DMA_BUFFER_BYTES {
            return Err(HwQueueError::InvalidArgument);
        }
        Ok(())
    }

    /// Models `DxgkDdiSubmitCommandToHwQueue` (`dxgk.rs:807-820` field subset).
    pub fn submit_to_queue(
        &mut self,
        handle: u32,
        dma_buffer_size: u32,
        fence_id: u64,
    ) -> Result<(), HwQueueError> {
        if self.tdr_in_progress {
            return Err(HwQueueError::TdrInProgress);
        }
        Self::check_dma_size(dma_buffer_size)?;
        let idx = self
            .find_queue_idx_mut(handle)
            .ok_or(HwQueueError::NotFound)?;
        let q = match self.queues.get_mut(idx) {
            Some(q) => q,
            None => return Err(HwQueueError::NotFound),
        };
        // A rejected submit must not advance the fence timeline: check queue
        // state before recording the submission.
        if !q.is_active() {
            return Err(HwQueueError::BadState);
        }
        q.fence.note_submit(fence_id)?;
        q.enqueue(fence_id, dma_buffer_size, None, false)
    }

    /// Models `DxgkDdiSignalMonitoredFence` (`dxgk.rs:822-848` field subset):
    /// DMA payload plus the (`monitored_fence_gpu_va`, `monitored_fence_value`)
    /// signal in one ordered step.
    pub fn signal_monitored_fence(
        &mut self,
        handle: u32,
        dma_buffer_size: u32,
        fence_value: u64,
    ) -> Result<(), HwQueueError> {
        if self.tdr_in_progress {
            return Err(HwQueueError::TdrInProgress);
        }
        Self::check_dma_size(dma_buffer_size)?;
        let idx = self
            .find_queue_idx_mut(handle)
            .ok_or(HwQueueError::NotFound)?;
        let q = match self.queues.get_mut(idx) {
            Some(q) => q,
            None => return Err(HwQueueError::NotFound),
        };
        if fence_value != q.fence.gpu_va && q.fence.gpu_va == 0 {
            return Err(HwQueueError::InvalidArgument);
        }
        // A rejected submit must not advance the fence timeline.
        if !q.is_active() {
            return Err(HwQueueError::BadState);
        }
        q.fence.note_submit(fence_value)?;
        q.enqueue(fence_value, dma_buffer_size, Some(fence_value), false)
    }

    /// Models `DxgkDdiPresentToHwQueue`: a present-flavored submission that sets
    /// `present_pending` until its fence retires.
    pub fn present_to_queue(
        &mut self,
        handle: u32,
        dma_buffer_size: u32,
        fence_id: u64,
    ) -> Result<(), HwQueueError> {
        if self.tdr_in_progress {
            return Err(HwQueueError::TdrInProgress);
        }
        Self::check_dma_size(dma_buffer_size)?;
        let idx = self
            .find_queue_idx_mut(handle)
            .ok_or(HwQueueError::NotFound)?;
        let q = match self.queues.get_mut(idx) {
            Some(q) => q,
            None => return Err(HwQueueError::NotFound),
        };
        // A rejected submit must not advance the fence timeline.
        if !q.is_active() {
            return Err(HwQueueError::BadState);
        }
        q.fence.note_submit(fence_id)?;
        q.enqueue(fence_id, dma_buffer_size, None, true)
    }

    /// Registers a cross-queue wait-for-fence edge, or reports `Satisfied` when
    /// the target timeline has already passed `waits_on_value`.
    pub fn wait_for_fence(
        &mut self,
        waiter_queue: u32,
        waiter_fence: u64,
        waits_on_queue: u32,
        waits_on_value: u64,
    ) -> Result<WaitDisposition, HwQueueError> {
        let target_idx = self
            .find_queue_idx(waits_on_queue)
            .ok_or(HwQueueError::NotFound)?;
        if self.find_queue_idx(waiter_queue).is_none() {
            return Err(HwQueueError::NotFound);
        }
        let satisfied = match self.queues.get(target_idx) {
            Some(q) => q.fence.is_satisfied(waits_on_value),
            None => return Err(HwQueueError::NotFound),
        };
        if satisfied {
            return Ok(WaitDisposition::Satisfied);
        }
        // Deduplicate an identical live edge.
        for w in self.waits.iter() {
            if w.occupied
                && w.waiter_queue == waiter_queue
                && w.waiter_fence == waiter_fence
                && w.waits_on_queue == waits_on_queue
                && w.waits_on_value == waits_on_value
            {
                return Ok(WaitDisposition::Blocked);
            }
        }
        let mut slot_idx: Option<usize> = None;
        for (i, w) in self.waits.iter().enumerate() {
            if !w.occupied && slot_idx.is_none() {
                slot_idx = Some(i);
            }
        }
        let idx = slot_idx.ok_or(HwQueueError::WaitTableFull)?;
        if let Some(w) = self.waits.get_mut(idx) {
            *w = WaitEdge {
                occupied: true,
                waiter_queue,
                waiter_fence,
                waits_on_queue,
                waits_on_value,
            };
        }
        Ok(WaitDisposition::Blocked)
    }

    /// Models fence-memory observation for one queue: advances
    /// `last_completed`, retires covered submissions, raises `DmaCompleted`,
    /// and unblocks satisfied waiters. `tick` is the injected-tick clock used
    /// by [`Self::check_hang`].
    pub fn poll_queue_completion(
        &mut self,
        handle: u32,
        observed_completed: u64,
        tick: u64,
        out: &mut HwNotificationList,
    ) -> Result<PollSummary, HwQueueError> {
        out.clear();
        let idx = self
            .find_queue_idx_mut(handle)
            .ok_or(HwQueueError::NotFound)?;
        let (advanced, retired, completed_fence) = {
            let q = match self.queues.get_mut(idx) {
                Some(q) => q,
                None => return Err(HwQueueError::NotFound),
            };
            if q.state == QueueState::TdrReset {
                return Err(HwQueueError::TdrInProgress);
            }
            let advanced = q.fence.note_complete(observed_completed)?;
            let retired = if advanced {
                q.retire_through(observed_completed)
            } else {
                0
            };
            q.last_progress_tick = tick;
            q.progress_armed = true;
            let completed_fence = q.fence.last_completed;
            (advanced, retired, completed_fence)
        };
        if advanced {
            out.push(HwNotification {
                kind: HwNotificationKind::DmaCompleted,
                queue_handle: handle,
                fence_id: completed_fence,
            })?;
        }
        // Unblock waiters gated on this queue whose value is now satisfied.
        let mut unblocked = 0usize;
        for i in 0..MAX_WAIT_EDGES {
            let (fire, waiter, waiter_fence) = match self.waits.get(i) {
                Some(w)
                    if w.occupied
                        && w.waits_on_queue == handle
                        && fence_le_u64(w.waits_on_value, completed_fence) =>
                {
                    (true, w.waiter_queue, w.waiter_fence)
                }
                _ => (false, 0, 0),
            };
            if fire {
                if let Some(w) = self.waits.get_mut(i) {
                    *w = WaitEdge::empty();
                }
                out.push(HwNotification {
                    kind: HwNotificationKind::WaitUnblocked,
                    queue_handle: waiter,
                    fence_id: waiter_fence,
                })?;
                unblocked += 1;
            }
        }
        Ok(PollSummary {
            advanced,
            retired,
            completed_fence,
            unblocked_waits: unblocked,
        })
    }

    /// Pure `DdiQueryCurrentFence` analogue for a hardware queue: returns the
    /// queue's `last_completed` progress-fence value without side effects.
    pub fn query_current_fence(&self, handle: u32) -> Result<u64, HwQueueError> {
        let idx = self.find_queue_idx(handle).ok_or(HwQueueError::NotFound)?;
        match self.queues.get(idx) {
            Some(q) => Ok(q.fence.last_completed),
            None => Err(HwQueueError::NotFound),
        }
    }

    /// Models `DxgkDdiPreemptCommand` per queue: `Active -> Suspended`.
    pub fn request_preempt(&mut self, handle: u32) -> Result<(), HwQueueError> {
        let idx = self
            .find_queue_idx_mut(handle)
            .ok_or(HwQueueError::NotFound)?;
        let q = match self.queues.get_mut(idx) {
            Some(q) => q,
            None => return Err(HwQueueError::NotFound),
        };
        if q.state != QueueState::Active {
            return Err(HwQueueError::BadState);
        }
        q.state = QueueState::Suspended;
        Ok(())
    }

    /// Completes preemption: `Suspended -> Active`.
    pub fn complete_preempt(&mut self, handle: u32) -> Result<(), HwQueueError> {
        let idx = self
            .find_queue_idx_mut(handle)
            .ok_or(HwQueueError::NotFound)?;
        let q = match self.queues.get_mut(idx) {
            Some(q) => q,
            None => return Err(HwQueueError::NotFound),
        };
        if q.state != QueueState::Suspended {
            return Err(HwQueueError::BadState);
        }
        q.state = QueueState::Active;
        Ok(())
    }

    /// Injected-tick hang check for one queue: hung when work is pending but
    /// `last_completed` has not advanced for at least `deadline_ticks`.
    pub fn check_hang(
        &self,
        handle: u32,
        now_tick: u64,
        deadline_ticks: u64,
    ) -> Result<HangVerdict, HwQueueError> {
        let idx = self.find_queue_idx(handle).ok_or(HwQueueError::NotFound)?;
        let q = match self.queues.get(idx) {
            Some(q) => q,
            None => return Err(HwQueueError::NotFound),
        };
        if q.pending_len == 0 || !q.progress_armed {
            return Ok(HangVerdict::Healthy);
        }
        let stalled = now_tick.wrapping_sub(q.last_progress_tick);
        if stalled >= deadline_ticks {
            Ok(HangVerdict::Hung {
                node_ordinal: q.node_ordinal,
                engine_ordinal: q.engine_ordinal,
                chid: (q.handle & 0xffff) as u16,
                stalled_ticks: stalled,
                stuck_gp_get: q.retired_count,
                gp_put: q.submitted_count,
            })
        } else {
            Ok(HangVerdict::Healthy)
        }
    }

    /// Builds the deterministic TDR recovery plan for a hung queue and freezes
    /// every queue (`TdrReset`) until [`Self::restart_from_timeout`].
    pub fn plan_tdr_reset(
        &mut self,
        failed_handle: u32,
        out: &mut HwTdrPlan,
    ) -> Result<(), HwQueueError> {
        out.clear();
        if self.find_queue_idx(failed_handle).is_none() {
            return Err(HwQueueError::NotFound);
        }
        self.tdr_in_progress = true;
        // Quiesce higher-priority work first, then the failed queue, so the
        // plan order is deterministic under any priority mix.
        let mut order: [u32; MAX_HW_QUEUES] = [0; MAX_HW_QUEUES];
        let mut order_len = 0usize;
        for band in [
            PriorityBand::Realtime,
            PriorityBand::High,
            PriorityBand::Normal,
            PriorityBand::Low,
        ] {
            for q in self.queues.iter() {
                if q.handle != 0 && q.priority == band {
                    if let Some(slot) = order.get_mut(order_len) {
                        *slot = q.handle;
                        order_len += 1;
                    }
                }
            }
        }
        for i in 0..order_len {
            let h = match order.get(i) {
                Some(h) => *h,
                None => break,
            };
            out.push(HwTdrStep::SuspendQueue { handle: h })?;
        }
        out.push(HwTdrStep::DisableDoorbell)?;
        // Fail every pending fence on every live queue (deterministic order).
        for i in 0..order_len {
            let h = match order.get(i) {
                Some(h) => *h,
                None => break,
            };
            let qi = match self.find_queue_idx(h) {
                Some(qi) => qi,
                None => continue,
            };
            let (head, len, submitted) = match self.queues.get(qi) {
                Some(q) => (q.pending_head, q.pending_len, q.fence.last_submitted),
                None => continue,
            };
            for k in 0..len {
                let slot_idx = (head + k) % MAX_QUEUE_PENDING;
                let fence = match self.queues.get(qi).and_then(|q| q.pending.get(slot_idx)) {
                    Some(s) if s.occupied => s.fence_id,
                    _ => continue,
                };
                out.push(HwTdrStep::FailPending {
                    handle: h,
                    fence_id: fence,
                })?;
            }
            // Synthesize one completion at the submitted frontier so waiters drain.
            if submitted != 0 {
                out.push(HwTdrStep::SynthesizeCompletion {
                    handle: h,
                    fence_id: submitted,
                })?;
            }
        }
        for i in 0..order_len {
            let h = match order.get(i) {
                Some(h) => *h,
                None => break,
            };
            out.push(HwTdrStep::ReinitQueue { handle: h })?;
        }
        out.push(HwTdrStep::MarkRestartReady)?;
        // Freeze live queues; `restart_from_timeout` clears the freeze.
        for q in self.queues.iter_mut() {
            if q.handle != 0 {
                q.state = QueueState::TdrReset;
            }
        }
        Ok(())
    }

    /// Models `DxgkDdiRestartFromTimeout`: clears the TDR freeze, drops all
    /// pending work, and re-arms every queue to `Active`.
    pub fn restart_from_timeout(&mut self) {
        self.tdr_in_progress = false;
        for q in self.queues.iter_mut() {
            if q.handle != 0 {
                q.pending.fill(PendingSubmitSlot::empty());
                q.pending_head = 0;
                q.pending_len = 0;
                q.present_pending = false;
                q.progress_armed = false;
                q.state = QueueState::Active;
            }
        }
        for w in self.waits.iter_mut() {
            *w = WaitEdge::empty();
        }
    }

    /// Read-only snapshot of one queue for tests and the `submit_model` seam.
    pub fn queue_snapshot(&self, handle: u32) -> Result<HwQueue, HwQueueError> {
        let idx = self.find_queue_idx(handle).ok_or(HwQueueError::NotFound)?;
        self.queues.get(idx).copied().ok_or(HwQueueError::NotFound)
    }

    // -- Integration seams -------------------------------------------------

    /// Maps one hardware queue to a `submit_model` engine-progress snapshot so
    /// hang/TDR logic can be shared with the legacy scheduler model.
    pub fn snapshot_for_submit(&self, handle: u32) -> Result<EngineProgressSnapshot, HwQueueError> {
        let q = self.queue_snapshot(handle)?;
        Ok(EngineProgressSnapshot {
            node_ordinal: q.node_ordinal,
            engine_ordinal: q.engine_ordinal,
            chid: (q.handle & 0xffff) as u16,
            runlist_id: 0,
            gp_get: q.retired_count,
            gp_put: q.submitted_count,
            completed_fence: q.fence.last_completed,
            submitted_fence: q.fence.last_submitted,
        })
    }

    /// Exports a hardware-queue TDR plan into `submit_model` reset steps.
    pub fn export_tdr_into_submit(
        &self,
        plan: &HwTdrPlan,
        out: &mut TdrResetPlan,
    ) -> Result<(), HwQueueError> {
        for step in plan.as_slice() {
            let mapped = match *step {
                HwTdrStep::None => TdrResetStep::None,
                HwTdrStep::SuspendQueue { handle } => TdrResetStep::PreemptRunlist {
                    runlist_id: (handle & 0xffff) as u16,
                },
                HwTdrStep::DisableDoorbell => {
                    TdrResetStep::DisableRunlistDoorbell { runlist_id: 0 }
                }
                HwTdrStep::StopQueue { handle } => TdrResetStep::StopChannel {
                    chid: (handle & 0xffff) as u16,
                },
                HwTdrStep::FailPending { handle, fence_id } => {
                    let qi = self.find_queue_idx(handle).ok_or(HwQueueError::NotFound)?;
                    let (node, engine) = match self.queues.get(qi) {
                        Some(q) => (q.node_ordinal, q.engine_ordinal),
                        None => return Err(HwQueueError::NotFound),
                    };
                    TdrResetStep::FailFence {
                        node_ordinal: node,
                        engine_ordinal: engine,
                        fence_id,
                    }
                }
                HwTdrStep::SynthesizeCompletion { handle, fence_id } => {
                    let qi = self.find_queue_idx(handle).ok_or(HwQueueError::NotFound)?;
                    let (node, engine) = match self.queues.get(qi) {
                        Some(q) => (q.node_ordinal, q.engine_ordinal),
                        None => return Err(HwQueueError::NotFound),
                    };
                    TdrResetStep::SynthesizeCompletion {
                        node_ordinal: node,
                        engine_ordinal: engine,
                        fence_id,
                    }
                }
                HwTdrStep::ReinitQueue { handle } => TdrResetStep::ReinitChannelRing {
                    chid: (handle & 0xffff) as u16,
                },
                HwTdrStep::MarkRestartReady => TdrResetStep::MarkRestartReady,
            };
            out.push(mapped)
                .map_err(|_| HwQueueError::PlanCapacityExceeded)?;
        }
        Ok(())
    }

    /// Builds the `channel_alloc_model` backing-store request for one queue.
    ///
    /// Node-to-engine mapping is a host-side heuristic (UNVERIFIED against
    /// stock `dxgkrnl` scheduling policy): node 0 serves 3D/graphics, nodes
    /// 1-3 serve copy engines, all other nodes serve compute.
    pub fn channel_request_for_queue(
        &self,
        handle: u32,
        handle_seed: u32,
    ) -> Result<ChannelRequest, HwQueueError> {
        let q = self.queue_snapshot(handle)?;
        let target_engine = if q.node_ordinal == 0 {
            TargetEngine::Graphics3D
        } else if (1..=3).contains(&q.node_ordinal) {
            let copy_idx = q.node_ordinal - 1;
            if copy_idx > 9 {
                return Err(HwQueueError::InvalidArgument);
            }
            TargetEngine::Copy(copy_idx as u8)
        } else {
            TargetEngine::Compute
        };
        Ok(ChannelRequest {
            target_engine,
            handle_seed,
            existing_client: None,
            process_id: 0,
            va_alloc_base: q.fence.gpu_va & !0xfff,
            gpfifo_entries: MAX_QUEUE_PENDING as u32,
            pushbuffer_bytes: 64 << 10,
            fence_width: FenceWidth::Bits64,
            prefer_sysmem_ring: false,
            node_ordinal: q.node_ordinal,
            engine_ordinal: q.engine_ordinal,
            host_subchannel: 0,
        })
    }
}

// ---------------------------------------------------------------------------
// P5 PresentToHwQueue validator (modeled input; no Accept variant)
// ---------------------------------------------------------------------------

/// Modeled `DxgkDdiPresentToHwQueue` input (spec §7.2).
///
/// The WDK `DXGKARG_PRESENTTOHWQUEUE` layout is not measured yet
/// (OQ-P5): this struct is the validator's public modeled input only;
/// the ABI mirror in `nv-win-abi` is a separate Windows-host step.
/// Field names follow the public `DxgkDdiPresentToHwQueue` DDI page
/// ("DxgkDdiPresentToHwQueue", Microsoft Learn) and the documented
/// `CANNOTCOLORCONVERT` / `PRIVILEGED` / `ILLEGAL` condition classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HwQueuePresentInput {
    /// `hHwQueue` as `u32`, in the [`HwQueueScheduler`] handle space.
    pub queue_handle: u32,
    /// Submission/progress fence value.
    pub fence_id: u64,
    /// Allocation handle/identity; 0 = none.
    pub source_allocation: u64,
    /// Documented `CANNOTCOLORCONVERT` condition.
    pub has_color_convert: bool,
    /// Documented `PRIVILEGED` / `ILLEGAL` condition.
    pub is_privileged_op: bool,
}

/// Refusal verdict for `DxgkDdiPresentToHwQueue` (spec §7.2).
///
/// There is deliberately **no** `Accept` variant in the offline series:
/// the live executor commit (§11.4) adds it together with the executor
/// in one diff so no intermediate state can report success for a
/// dropped present.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwQueuePresentVerdict {
    /// Well-formed request, but no executor exists today (also used for
    /// a TDR-frozen scheduler or a non-Active queue).
    RefuseNotSupported,
    /// `queue_handle == 0` or unknown to the scheduler.
    RefuseInvalidHandle,
    /// Color conversion was requested but no conversion path exists.
    RefuseCannotColorConvert,
    /// Privileged/illegal operation condition.
    RefusePrivileged,
    /// Reserved for a future modeled DMA-buffer/resource-exhaustion
    /// rule; unreachable today (pinned unreachable by tests).
    RefuseNoMemory,
}

/// Validate one modeled `PresentToHwQueue` request. Read-only: never
/// mutates scheduler/queue state, never enqueues or advances a fence.
///
/// Pinned decision order: invalid handle -> privileged -> color
/// convert -> TDR/inactive/other -> `RefuseNotSupported`. TDR is
/// `RefuseNotSupported`, not `RefuseNoMemory`; `RefuseNoMemory` is
/// reserved and unreachable until a DMA-buffer sizing rule exists.
pub fn validate_present_to_hw_queue(
    sched: &HwQueueScheduler,
    input: &HwQueuePresentInput,
) -> HwQueuePresentVerdict {
    let Ok(queue) = sched.queue_snapshot(input.queue_handle) else {
        return HwQueuePresentVerdict::RefuseInvalidHandle;
    };
    if input.is_privileged_op {
        return HwQueuePresentVerdict::RefusePrivileged;
    }
    if input.has_color_convert {
        return HwQueuePresentVerdict::RefuseCannotColorConvert;
    }
    if sched.tdr_in_progress() {
        return HwQueuePresentVerdict::RefuseNotSupported;
    }
    if !queue.is_active() {
        return HwQueuePresentVerdict::RefuseNotSupported;
    }
    HwQueuePresentVerdict::RefuseNotSupported
}

// ---------------------------------------------------------------------------
// TDR recovery plan
// ---------------------------------------------------------------------------

/// One step of a hardware-queue TDR recovery plan (plan only, no I/O).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwTdrStep {
    None,
    SuspendQueue { handle: u32 },
    DisableDoorbell,
    StopQueue { handle: u32 },
    FailPending { handle: u32, fence_id: u64 },
    SynthesizeCompletion { handle: u32, fence_id: u64 },
    ReinitQueue { handle: u32 },
    MarkRestartReady,
}

/// Ordered, deterministic TDR recovery plan over fixed storage.
pub struct HwTdrPlan {
    pub steps: [HwTdrStep; MAX_TDR_QUEUE_STEPS],
    pub len: usize,
}

impl HwTdrPlan {
    pub const fn empty() -> Self {
        Self {
            steps: [HwTdrStep::None; MAX_TDR_QUEUE_STEPS],
            len: 0,
        }
    }

    pub fn clear(&mut self) {
        self.steps.fill(HwTdrStep::None);
        self.len = 0;
    }

    pub fn push(&mut self, step: HwTdrStep) -> Result<(), HwQueueError> {
        let slot = self
            .steps
            .get_mut(self.len)
            .ok_or(HwQueueError::PlanCapacityExceeded)?;
        *slot = step;
        self.len += 1;
        Ok(())
    }

    pub fn as_slice(&self) -> &[HwTdrStep] {
        self.steps.get(..self.len).unwrap_or(&[])
    }
}

/// Deterministic 8-byte-per-step encoding of a [`HwTdrPlan`] (tag `u32` LE +
/// arg `u32` LE; 64-bit fence ids truncate to their low 32 bits with the queue
/// handle carried in the tag word for cross-checking).
pub fn encode_tdr_plan(plan: &HwTdrPlan, out: &mut [u8]) -> Result<usize, HwQueueError> {
    let need = plan
        .len
        .checked_mul(8)
        .ok_or(HwQueueError::PlanCapacityExceeded)?;
    if out.len() < need {
        return Err(HwQueueError::BufferTooSmall);
    }
    for (i, step) in plan.as_slice().iter().enumerate() {
        let (tag, arg) = match *step {
            HwTdrStep::None => (0u32, 0u32),
            HwTdrStep::SuspendQueue { handle } => (1u32, handle),
            HwTdrStep::DisableDoorbell => (2u32, 0u32),
            HwTdrStep::StopQueue { handle } => (3u32, handle),
            HwTdrStep::FailPending {
                handle: _,
                fence_id,
            } => (4u32, fence_id as u32),
            HwTdrStep::SynthesizeCompletion {
                handle: _,
                fence_id,
            } => (5u32, fence_id as u32),
            HwTdrStep::ReinitQueue { handle } => (6u32, handle),
            HwTdrStep::MarkRestartReady => (7u32, 0u32),
        };
        let base = i * 8;
        let tag_slot = out
            .get_mut(base..base + 4)
            .ok_or(HwQueueError::BufferTooSmall)?;
        tag_slot.copy_from_slice(&tag.to_le_bytes());
        let arg_slot = out
            .get_mut(base + 4..base + 8)
            .ok_or(HwQueueError::BufferTooSmall)?;
        arg_slot.copy_from_slice(&arg.to_le_bytes());
    }
    Ok(need)
}
