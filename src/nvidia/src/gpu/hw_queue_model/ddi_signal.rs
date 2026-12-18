//! Pure fail-closed classification for `DxgkDdiSignalMonitoredFence`.
//!
//! Clean-room provenance (public Microsoft Learn pages):
//! - `DXGKDDI_SIGNALMONITOREDFENCE`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_signalmonitoredfence>
//!   describes the DDI as adding a GPU instruction to the DMA buffer that
//!   signals the monitored fence, and says the return value is `NTSTATUS`.
//! - `DXGKARG_SIGNALMONITOREDFENCE`:
//!   <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_signalmonitoredfence>
//!   describes `MonitoredFenceCpuVa` as the fence value location to update
//!   and `MonitoredFenceGpuVa` / `MonitoredFenceValue` as the GPU signal.
//!
//! This build has no GPU fence-signal instruction emitter, so a valid request
//! is refused with [`HwQueueError::NotSupported`]. Validation never publishes
//! the CPU VA, advances `SyncTimeline`, or enqueues a completion.

#[cfg(test)]
mod tests;

use super::{HwQueueError, MAX_DMA_BUFFER_BYTES};

/// Scalar fields of a `DXGKARG_SIGNALMONITOREDFENCE` request used by the
/// pure fail-closed classifier.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitoredFenceSignalRequest {
    /// GPU VA of the monitored fence to be signaled.
    pub fence_gpu_va: u64,
    /// Kernel-mode CPU VA of the monitored fence (currently signaled value).
    pub fence_cpu_va: u64,
    /// GPU VA of the DMA buffer receiving the signal instruction.
    pub dma_buffer_va: u64,
    /// DMA buffer size in bytes.
    pub dma_size: u32,
    /// Fence value requested to be signaled.
    pub fence_value: u64,
}

/// Validates a `DxgkDdiSignalMonitoredFence` request and fails closed.
///
/// Returns `InvalidArgument`/`Alignment` for malformed fields, otherwise
/// `NotSupported` because no ordered GPU signal instruction can be emitted
/// and completing the fence early would be false completion.
pub const fn validate_request(req: &MonitoredFenceSignalRequest) -> Result<(), HwQueueError> {
    let _ = req.fence_value;
    if req.fence_gpu_va == 0 || req.fence_cpu_va == 0 || req.dma_buffer_va == 0 {
        return Err(HwQueueError::InvalidArgument);
    }
    if (req.fence_gpu_va & 7) != 0 {
        return Err(HwQueueError::Alignment);
    }
    if req.dma_size == 0 || req.dma_size > MAX_DMA_BUFFER_BYTES {
        return Err(HwQueueError::InvalidArgument);
    }
    Err(HwQueueError::NotSupported)
}
