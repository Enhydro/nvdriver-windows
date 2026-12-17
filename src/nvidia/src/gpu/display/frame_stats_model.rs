//! Pure `DXGI_FRAME_STATISTICS` counters model (host-only, unwired).
//!
//! Derives a `DXGI_FRAME_STATISTICS`-shaped snapshot from caller-supplied
//! hardware-sourced counters (completed flips/presents, refresh/vblank
//! counts, last-sync QPC tick, and a mode-change epoch). No WDK/DXGI types
//! are used and this module never touches the GPU or a clock.
//!
//! Public contract `[D]` (Microsoft Learn, read-only):
//! - `DXGI_FRAME_STATISTICS` (`dxgi.h`):
//!   [learn.microsoft.com/windows/win32/api/dxgi/ns-dxgi-dxgi_frame_statistics](https://learn.microsoft.com/en-us/windows/win32/api/dxgi/ns-dxgi-dxgi_frame_statistics)
//!   - `PresentCount`: running total of images presented to the monitor
//!     since boot (windowed: since swapchain creation).
//!   - `PresentRefreshCount`: running total of v-blanks at which the last
//!     image was presented.
//!   - `SyncRefreshCount`: running total of v-blanks when the scheduler last
//!     sampled machine time (`QueryPerformanceCounter`).
//!   - `SyncQPCTime`: that QPC sample.
//!   - `SyncGPUTime`: reserved, always returns 0.
//! - `IDXGISwapChain::GetFrameStatistics`:
//!   [learn.microsoft.com/windows/win32/api/dxgi/nf-dxgi-idxgiswapchain-getframestatistics](https://learn.microsoft.com/en-us/windows/win32/api/dxgi/nf-dxgi-idxgiswapchain-getframestatistics)
//!   Statistics are unreliable in multi-monitor/overlapping-fullscreen
//!   scenarios; this model therefore promises only the per-snapshot contract,
//!   never per-output accuracy it cannot have.
//! - `DXGI_ERROR_FRAME_STATISTICS_DISJOINT` (`0x887A000B`):
//!   [learn.microsoft.com/windows/win32/direct3ddxgi/dxgi-error](https://learn.microsoft.com/en-us/windows/win32/direct3ddxgi/dxgi-error)
//!   An event interrupted gathering of presentation statistics. The first
//!   read and any read after a mode change are reported `disjoint = true` so
//!   the caller maps them to that error instead of trusting the counters.
//!
//! Honesty rules pinned by tests:
//! - Counters only reflect the supplied hardware inputs. There is no timer,
//!   synthetic source, or implicit increment in this module.
//! - Within one epoch the supplied `u64` counters must be monotonic; a
//!   backwards sample is refused fail-closed and leaves state unchanged.
//! - `SyncGPUTime` is always 0.
//!
//! OPEN OQ-P1 (`docs`/feature plan): the `UINT` wrap policy for the future
//! KMD seat is not ruled yet. This model implements the plan default: expose
//! the low 32 bits of each `u64` counter and report a disjoint read on the
//! wrap within an epoch (re-basing after that read), so a counter never
//! appears to move backwards without a discontinuity signal.

/// Reserved `DXGI_FRAME_STATISTICS.SyncGPUTime` value: always 0.
pub const SYNC_GPU_TIME: u64 = 0;

/// `DXGI_FRAME_STATISTICS` fields (no WDK/DXGI types; `LARGE_INTEGER`
/// payloads are carried as 64-bit values).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct FrameStats {
    pub present_count: u32,
    pub present_refresh_count: u32,
    pub sync_refresh_count: u32,
    pub sync_qpc_time: u64,
    pub sync_gpu_time: u64,
}

impl FrameStats {
    /// Zero-initialized statistics (`SyncGPUTime` is 0).
    pub const fn zeroed() -> Self {
        Self {
            present_count: 0,
            present_refresh_count: 0,
            sync_refresh_count: 0,
            sync_qpc_time: 0,
            sync_gpu_time: SYNC_GPU_TIME,
        }
    }
}

/// One caller-supplied, hardware-sourced observation. The model has no other
/// input source, so it cannot synthesize or advance a counter on its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameStatsInput {
    /// Monotonic mode-change epoch. Any change between reads marks the read
    /// disjoint and re-bases the counters.
    pub mode_epoch: u64,
    /// Running total of completed presents/flips (`u64` source space).
    pub present_count: u64,
    /// Refresh/vblank count at which the last image was presented.
    pub present_refresh_count: u64,
    /// Refresh/vblank count at the last scheduler QPC sample.
    pub sync_refresh_count: u64,
    /// QPC ticks sampled at that last vblank.
    pub sync_qpc_time: u64,
}

/// Result of one `GetFrameStatistics`-style read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameStatsSnapshot {
    /// Snapshot fields derived from the accepted input.
    pub stats: FrameStats,
    /// When true the caller must return `DXGI_ERROR_FRAME_STATISTICS_DISJOINT`
    /// (first read, mode change, or OQ-P1 32-bit counter wrap).
    pub disjoint: bool,
}

/// Fail-closed validation errors (state is left unchanged).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameStatsError {
    /// A counter or QPC value moved backwards within the same mode epoch.
    NonMonotonic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AcceptedSample {
    mode_epoch: u64,
    present_count: u64,
    present_refresh_count: u64,
    sync_refresh_count: u64,
    sync_qpc_time: u64,
}

impl AcceptedSample {
    const fn from_input(input: FrameStatsInput) -> Self {
        Self {
            mode_epoch: input.mode_epoch,
            present_count: input.present_count,
            present_refresh_count: input.present_refresh_count,
            sync_refresh_count: input.sync_refresh_count,
            sync_qpc_time: input.sync_qpc_time,
        }
    }

    const fn to_stats(self) -> FrameStats {
        FrameStats {
            present_count: self.present_count as u32,
            present_refresh_count: self.present_refresh_count as u32,
            sync_refresh_count: self.sync_refresh_count as u32,
            sync_qpc_time: self.sync_qpc_time,
            sync_gpu_time: SYNC_GPU_TIME,
        }
    }

    const fn is_monotonic_after(self, prev: Self) -> bool {
        self.present_count >= prev.present_count
            && self.present_refresh_count >= prev.present_refresh_count
            && self.sync_refresh_count >= prev.sync_refresh_count
            && self.sync_qpc_time >= prev.sync_qpc_time
    }

    /// OQ-P1 default: exposing the low 32 bits across a UINT wrap is a
    /// discontinuity, not a normal backwards sample.
    const fn wraps_u32_after(self, prev: Self) -> bool {
        (self.present_count as u32) < (prev.present_count as u32)
            || (self.present_refresh_count as u32) < (prev.present_refresh_count as u32)
            || (self.sync_refresh_count as u32) < (prev.sync_refresh_count as u32)
    }
}

/// Pure per-swapchain/per-output frame-statistics model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameStatsModel {
    last: Option<AcceptedSample>,
}

impl Default for FrameStatsModel {
    fn default() -> Self {
        Self::new()
    }
}

impl FrameStatsModel {
    /// Fresh model: the first snapshot is always disjoint.
    pub const fn new() -> Self {
        Self { last: None }
    }

    /// Accept one hardware-sourced sample and produce a statistics snapshot.
    ///
    /// - First read: `disjoint = true`.
    /// - `mode_epoch` changed: `disjoint = true`, counters re-based (the new
    ///   epoch may reset counters to any value).
    /// - Same epoch: counters/QPC must be non-decreasing or `Err(NonMonotonic)`
    ///   is returned and the previous baseline is kept.
    /// - Same epoch with a `u32` output wrap: `disjoint = true` (OQ-P1
    ///   default), then re-based for subsequent reads.
    pub fn snapshot(
        &mut self,
        input: FrameStatsInput,
    ) -> Result<FrameStatsSnapshot, FrameStatsError> {
        let next = AcceptedSample::from_input(input);
        let stats = next.to_stats();

        let disjoint = match self.last {
            None => true,
            Some(prev) if prev.mode_epoch != next.mode_epoch => true,
            Some(prev) => {
                if !next.is_monotonic_after(prev) {
                    return Err(FrameStatsError::NonMonotonic);
                }
                next.wraps_u32_after(prev)
            }
        };

        self.last = Some(next);
        Ok(FrameStatsSnapshot { stats, disjoint })
    }
}

/// Hardware-sourced feed for [`FrameStatsModel`] (P1, spec §3.2).
///
/// Every field is caller-supplied evidence; the feed has no clock and never
/// increments a counter on its own. `note_flipped` records one real flip-chain
/// `Flipped` completion (the only production source is
/// `on_hardware_vblank`), and `note_sync_sample` records one scheduler QPC
/// sample. Each stream is independently monotonic: a backwards value is
/// refused fail-closed (`Err(FrameStatsError::NonMonotonic)`) and leaves the
/// feed unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct StatsFeed {
    /// Flipped completions only (`Flipped`, never `Cancelled`/`FailedHonest`).
    committed_presents: u64,
    /// Hardware refresh count at the last `Flipped` completion.
    last_present_refresh: u64,
    /// Hardware refresh count at the last QPC sample.
    sync_refresh: u64,
    /// QPC ticks at that sample.
    last_sync_qpc: u64,
}

impl StatsFeed {
    /// Fresh feed: zero presents, zero samples.
    pub const fn new() -> Self {
        Self {
            committed_presents: 0,
            last_present_refresh: 0,
            sync_refresh: 0,
            last_sync_qpc: 0,
        }
    }

    /// One `Flipped` completion at hardware refresh count `refresh_count`.
    ///
    /// Does not touch the sync fields. A backwards refresh count is refused
    /// and leaves the feed unchanged.
    pub fn note_flipped(&mut self, refresh_count: u64) -> Result<(), FrameStatsError> {
        if refresh_count < self.last_present_refresh {
            return Err(FrameStatsError::NonMonotonic);
        }
        self.committed_presents = self.committed_presents.saturating_add(1);
        self.last_present_refresh = refresh_count;
        Ok(())
    }

    /// Scheduler QPC sample at hardware refresh `refresh_count`.
    ///
    /// Does not touch the present fields. A backwards refresh count or QPC
    /// value is refused and leaves the feed unchanged.
    pub fn note_sync_sample(
        &mut self,
        refresh_count: u64,
        qpc_time: u64,
    ) -> Result<(), FrameStatsError> {
        if refresh_count < self.sync_refresh || qpc_time < self.last_sync_qpc {
            return Err(FrameStatsError::NonMonotonic);
        }
        self.sync_refresh = refresh_count;
        self.last_sync_qpc = qpc_time;
        Ok(())
    }

    /// Number of committed `Flipped` presents observed by this feed.
    pub const fn committed_presents(&self) -> u64 {
        self.committed_presents
    }

    /// Pure copy of the current feed values stamped with `mode_epoch`.
    pub const fn input(&self, mode_epoch: u64) -> FrameStatsInput {
        FrameStatsInput {
            mode_epoch,
            present_count: self.committed_presents,
            present_refresh_count: self.last_present_refresh,
            sync_refresh_count: self.sync_refresh,
            sync_qpc_time: self.last_sync_qpc,
        }
    }
}

#[cfg(test)]
#[path = "frame_stats_model/tests.rs"]
mod tests;
