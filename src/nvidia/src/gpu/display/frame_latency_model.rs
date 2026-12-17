//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` waitable-swapchain /
//! frame-latency slot accountant (P2 of the pacing plan).
//!
//! Public contract modeled `[D]` (Microsoft Learn, read 2026-12-16;
//! no proprietary NVIDIA code, headers, SDK, NVAPI, or binaries):
//! - `DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT` = 64
//!   ("DXGI_SWAP_CHAIN_FLAG"): creates the waitable object; the flag
//!   cannot be added or removed by `ResizeBuffers` (DXGI returns an
//!   error if set differently — "Reduce latency with DXGI 1.3 swap
//!   chains"); not supported in full-screen mode unless Direct3D 12.
//! - `IDXGISwapChain2::SetMaximumFrameLatency`: per-swapchain setting,
//!   default **1**; only valid with the waitable flag, otherwise
//!   `DXGI_ERROR_INVALID_CALL`; returns `DXGI_ERROR_DEVICE_REMOVED` if
//!   the device was removed. The swapchain page states no upper bound;
//!   the device-level `IDXGIDevice1` page documents 1..=16 (and 0
//!   resets the device default of 3). This model applies the 1..=16
//!   bound fail-closed to the swapchain setter and keeps the swapchain
//!   upper bound as OPEN-Q2 in the pacing plan until measured.
//! - `IDXGISwapChain2::GetFrameLatencyWaitableObject`: its handle
//!   signals when the adapter has finished presenting a new frame; the
//!   app waits before every frame, **including the first**, so the
//!   initial state must read "free". The waitable object behaves as a
//!   semaphore initialized to `MaxLatency` permits, released once per
//!   present removed from the present queue (documented Intel D3D12
//!   flip-model sample: "initialized to the Maximum Frame Latency, and
//!   signaled whenever a present is removed from the Present Queue";
//!   Microsoft Learn guide: wait before every frame including the
//!   first).
//!
//! KMD obligation honesty: the KMD does not create the handle and does
//! not drive it in this slice. Its only obligation is truthful, timely
//! flip completion. This model therefore advances only on an explicit
//! completion token from the real flip chain (`SlotCompletion::Presented`
//! = flip-chain `Flipped` from a hardware vblank) or an honest terminal
//! failure (`SlotCompletion::FailedHonest` / TDR or stop drain). There
//! is no timer, no synthetic vblank, and no fabricated fence: calling a
//! getter or a blocked wait never advances state.
//!
//! OPEN-Q2 (pacing plan): swapchain `SetMaximumFrameLatency` upper
//! bound is silent on the swapchain page; 1..=16 is applied fail-closed
//! from the device-level page. Changing latency on a live swapchain is
//! also not specified beyond the API accepting calls; this model
//! recomputes free permits from `max_latency - in_flight - reserved`
//! so it never over-signals a slot.
//!
//! Accounting identity pinned in tests/fuzz:
//! `submitted == completed + failed_frames + retired_frames + active`.
//! `Cancelled`/`Superseded` flip-chain retirements map to
//! `SlotCompletion::RetiredWithoutPresent`: they return exactly one slot
//! permit and never count as a present or a failure.
//!
//! Evidence `[A]` static contract; `[V]` host unit + fuzz tests only.
//! Shadow-only KMD accounting (no handle, no signaling); no caps change.

use super::flip_chain_model::CompletionKind;

/// `DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT` (`dxgi.h`,
/// public Learn enum page): 64 (`0x40`).
pub const DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT: u32 = 64;

/// `DXGK_PRESENTFLAGS.LinearToSrgb` bit (Microsoft Learn
/// `_DXGK_PRESENTFLAGS` / `DXGKARG_PRESENT`, d3dkmddi.h:
/// [learn.microsoft.com/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_presentflags](https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_presentflags)):
/// `0x40` (the seventh bit). This is a DXGK present-operation flag, not
/// a DXGI swap-chain creation flag; the same numeric value as
/// `DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT` is a different
/// namespace and must never be treated as waitable-swapchain evidence.
pub const DXGK_PRESENTFLAGS_LINEAR_TO_SRGB: u32 = 0x40;

/// What the KMD knows about a present's waitable-swapchain status.
///
/// OPEN input: no public KMD-visible signal exists. `DxgkDdiPresent`'s
/// `DXGKARG_PRESENT.Flags` is `DXGK_PRESENTFLAGS` (for example bit
/// `0x40` is `LinearToSrgb`), and it does not carry the swap chain's
/// `DXGI_SWAP_CHAIN_FLAG_*` creation flags. This defaults to `Unknown`
/// ("not waitable") and is never inferred from present flags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitableSwapchainFact {
    /// Explicitly confirmed waitable swapchain (no public KMD source
    /// exists today; reserved for a future measured/documented source).
    Confirmed,
    /// Explicitly observed as not waitable.
    NotWaitable,
    /// Not observable in the KMD DDI: treated as not waitable.
    Unknown,
}

impl WaitableSwapchainFact {
    /// True only for an explicit `Confirmed` fact.
    pub const fn is_waitable(self) -> bool {
        matches!(self, Self::Confirmed)
    }
}

/// Map `DXGKARG_PRESENT.Flags` (`DXGK_PRESENTFLAGS`) to a waitable-swapchain
/// fact. Always `Unknown` (not waitable): present flags are a DXGK
/// operation bitfield (`LinearToSrgb` bit `0x40`), never DXGI swap-chain
/// creation flags, and no public KMD-visible waitable signal exists.
pub const fn waitable_swapchain_fact_from_present_flags(
    _present_flags: u32,
) -> WaitableSwapchainFact {
    WaitableSwapchainFact::Unknown
}

/// Default per-swapchain maximum frame latency for waitable swapchains
/// (`IDXGISwapChain2::SetMaximumFrameLatency` / DXGI 1.3 guide): 1.
pub const DEFAULT_MAX_FRAME_LATENCY: u32 = 1;

/// Fail-closed upper bound for `SetMaximumFrameLatency` (`[D]`
/// `IDXGIDevice1::SetMaximumFrameLatency` documents 1..=16; the
/// swapchain page is silent — OPEN-Q2, verify before removing the
/// bound).
pub const MAX_FRAME_LATENCY: u32 = 16;

/// Stable failure classes (NOT numeric HRESULTs; the KMD/runtime maps
/// them). Names in comments are the public DXGI error codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameLatencyError {
    /// Swapchain was created without the waitable flag:
    /// `SetMaximumFrameLatency` -> `DXGI_ERROR_INVALID_CALL`,
    /// `GetFrameLatencyWaitableObject` -> `NULL`.
    NotWaitableSwapChain,
    /// `MaxLatency` outside 1..=16 (0 and the silent swapchain upper
    /// bound are fail-closed; OPEN-Q2).
    InvalidMaxLatency,
    /// Waitable flag requested in full-screen mode for a non-D3D12
    /// render API (`DXGI_SWAP_CHAIN_FLAG` note).
    FullscreenUnsupported,
    /// `ResizeBuffers` tried to add or remove the waitable flag.
    FlagImmutable,
    /// Device removed / terminal honest drain: no further presents and
    /// waits fail honestly.
    DeviceRemoved,
    /// A success completion token arrived with nothing in flight; state
    /// is left unchanged (fail-closed invariant break).
    InvalidCompletion,
}

/// What an explicit flip-chain completion token reports to the model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlotCompletion {
    /// A real hardware-sourced flip completion (flip-chain `Flipped`):
    /// the oldest in-flight present leaves the queue and releases one
    /// waitable permit.
    Presented,
    /// Terminal honest failure (flip-chain `FailedHonest`, TDR/stop
    /// drain): must map to wait failure, never a signaled free slot.
    FailedHonest,
    /// Flip-chain `Cancelled`/`Superseded`: the token never became a
    /// present, so exactly one slot permit returns while `completed`,
    /// `failed_frames`, and `failed` stay unchanged.
    RetiredWithoutPresent,
}

/// Pure mapping from flip-chain terminal kinds (one-way dependency:
/// this module names `CompletionKind`; `flip_chain_model` never names
/// latency types). Every current kind maps to exactly one completion.
pub const fn slot_completion_for(kind: CompletionKind) -> Option<SlotCompletion> {
    match kind {
        CompletionKind::Flipped => Some(SlotCompletion::Presented),
        CompletionKind::FailedHonest => Some(SlotCompletion::FailedHonest),
        CompletionKind::Cancelled | CompletionKind::Superseded => {
            Some(SlotCompletion::RetiredWithoutPresent)
        }
    }
}

/// Result of a non-blocking waitable-object wait probe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitOutcome {
    /// Waitable object signaled; one permit was consumed.
    Signaled,
    /// No permit available yet: the wait blocks until a real completion
    /// releases one.
    WouldBlock,
    /// Terminal drain/device failure: the wait fails honestly and never
    /// returns a signaled slot.
    FailedHonest,
}

/// Result of offering a new present to the latency window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentAdmission {
    /// Frame queued; `submitted` advanced.
    Accepted,
    /// A frame is already in flight at `max_latency`: Present would
    /// block (or fail with `DXGI_ERROR_WAS_STILL_DRAWING` under
    /// `DXGI_PRESENT_DO_NOT_WAIT`, handled by the P3 decision model).
    WouldBlock,
    /// Terminal drain/device failure: present fails honestly.
    FailedHonest,
}

/// True when the swapchain flags carry the waitable-object flag.
pub const fn has_waitable_object(flags: u32) -> bool {
    flags & DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT != 0
}

/// Validate swapchain creation for the waitable flag (`[D]`: not
/// supported full-screen unless Direct3D 12). No flag requested is
/// always valid here.
pub fn validate_waitable_creation(
    flags: u32,
    full_screen: bool,
    d3d12: bool,
) -> Result<(), FrameLatencyError> {
    if has_waitable_object(flags) && full_screen && !d3d12 {
        Err(FrameLatencyError::FullscreenUnsupported)
    } else {
        Ok(())
    }
}

/// Validate `ResizeBuffers` flags against the creating flags: the
/// waitable bit cannot be toggled (`[D]` DXGI 1.3 guide).
pub fn validate_resize_flags(
    created_flags: u32,
    resize_flags: u32,
) -> Result<(), FrameLatencyError> {
    if has_waitable_object(created_flags) != has_waitable_object(resize_flags) {
        Err(FrameLatencyError::FlagImmutable)
    } else {
        Ok(())
    }
}

/// Frames in flight (`submitted - completed`), or `None` when
/// `completed > submitted` (invariant break, fail-closed).
pub const fn in_flight(submitted: u64, completed: u64) -> Option<u64> {
    if submitted < completed {
        None
    } else {
        Some(submitted - completed)
    }
}

/// Pure slot predicate pinning the central waitable-object contract:
/// a slot is free iff fewer than `max_latency` frames are in flight.
/// Initial state `(0, 0, 1)` reads free (the app waits before the first
/// frame too). `max_latency == 0` and `completed > submitted` are
/// fail-closed `false`.
pub const fn slot_free(submitted: u64, completed: u64, max_latency: u32) -> bool {
    if max_latency == 0 {
        return false;
    }
    match in_flight(submitted, completed) {
        Some(n) => n < max_latency as u64,
        None => false,
    }
}

/// Stateful frame-latency / waitable-object accountant for one swapchain.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameLatencyModel {
    max_latency: u32,
    submitted: u64,
    completed: u64,
    /// Waitable-object semaphore permits currently available.
    permits: u32,
    /// Successful waits not yet paired with a submitted present.
    reserved: u32,
    failed: bool,
    failed_frames: u64,
    /// Cancelled/Superseded frames that never presented.
    retired_without_present: u64,
}

impl FrameLatencyModel {
    /// Create the accountant for a swapchain whose creation flags must
    /// include `DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT`.
    /// Per-swapchain max latency starts at the documented default 1 and
    /// the waitable object starts with one free permit (initial wait
    /// succeeds).
    pub fn new(flags: u32) -> Result<Self, FrameLatencyError> {
        if !has_waitable_object(flags) {
            return Err(FrameLatencyError::NotWaitableSwapChain);
        }
        Ok(Self {
            max_latency: DEFAULT_MAX_FRAME_LATENCY,
            submitted: 0,
            completed: 0,
            permits: DEFAULT_MAX_FRAME_LATENCY,
            reserved: 0,
            failed: false,
            failed_frames: 0,
            retired_without_present: 0,
        })
    }

    /// Current per-swapchain maximum frame latency (default 1).
    pub const fn max_latency(&self) -> u32 {
        self.max_latency
    }

    /// Total accepted presents since creation.
    pub const fn submitted(&self) -> u64 {
        self.submitted
    }

    /// Successful presented completions only (never failed frames).
    pub const fn completed(&self) -> u64 {
        self.completed
    }

    /// Available waitable-object permits (semaphore count).
    pub const fn permits(&self) -> u32 {
        self.permits
    }

    /// Successful waits not yet paired with a submitted present.
    pub const fn reserved(&self) -> u32 {
        self.reserved
    }

    /// True once an honest failure drain/token made the model terminal.
    pub const fn failed(&self) -> bool {
        self.failed
    }

    /// Frames retired by an honest failure drain/token.
    pub const fn failed_frames(&self) -> u64 {
        self.failed_frames
    }

    /// Frames retired without presenting (`Cancelled`/`Superseded`).
    pub const fn retired_frames(&self) -> u64 {
        self.retired_without_present
    }

    /// Remaining active (neither completed, failed, nor retired) frames.
    pub const fn active_in_flight(&self) -> u64 {
        self.submitted
            .saturating_sub(self.completed)
            .saturating_sub(self.failed_frames)
            .saturating_sub(self.retired_without_present)
    }

    /// Stateful slot predicate: free only while not failed and fewer than
    /// `max_latency` frames remain active.
    pub const fn slot_free(&self) -> bool {
        if self.failed || self.max_latency == 0 {
            return false;
        }
        self.active_in_flight() < self.max_latency as u64
    }

    /// `IDXGISwapChain2::SetMaximumFrameLatency`. Default 1; validates
    /// `1..=MAX_FRAME_LATENCY` fail-closed (OPEN-Q2). Recomputes free
    /// permits from `max_latency - in_flight - reserved`, so it never
    /// over-signals a slot.
    pub fn set_maximum_frame_latency(&mut self, max_latency: u32) -> Result<(), FrameLatencyError> {
        if self.failed {
            return Err(FrameLatencyError::DeviceRemoved);
        }
        if !(1..=MAX_FRAME_LATENCY).contains(&max_latency) {
            return Err(FrameLatencyError::InvalidMaxLatency);
        }
        self.max_latency = max_latency;
        let in_flight = u32::try_from(self.active_in_flight()).unwrap_or(u32::MAX);
        let committed = in_flight.saturating_add(self.reserved);
        self.permits = max_latency.saturating_sub(committed);
        Ok(())
    }

    /// Offer a present frame to the latency window. Blocking itself is
    /// the P3/queue layer's decision; this method reports `WouldBlock`
    /// without mutating state when `max_latency` frames are in flight.
    pub fn note_present_submitted(&mut self) -> PresentAdmission {
        if self.failed {
            return PresentAdmission::FailedHonest;
        }
        if self.active_in_flight() >= u64::from(self.max_latency) {
            return PresentAdmission::WouldBlock;
        }
        if self.reserved > 0 {
            self.reserved -= 1;
        } else {
            // Present without a preceding wait consumes the slot permit
            // it skipped so `permits + in_flight + reserved` stays the
            // latency budget.
            self.permits = self.permits.saturating_sub(1);
        }
        self.submitted = self.submitted.saturating_add(1);
        PresentAdmission::Accepted
    }

    /// Consume one waitable-object permit if currently signaled (the
    /// app's pre-frame `WaitForSingleObjectEx`). Repeated waits consume
    /// permits up to `max_latency` and then block until completions
    /// release more, matching the documented semaphore semantics.
    pub fn try_wait(&mut self) -> WaitOutcome {
        if self.failed {
            return WaitOutcome::FailedHonest;
        }
        if self.permits == 0 {
            return WaitOutcome::WouldBlock;
        }
        self.permits -= 1;
        self.reserved = self.reserved.saturating_add(1);
        WaitOutcome::Signaled
    }

    /// Feed one explicit flip-chain completion token. A successful
    /// completion retires the oldest in-flight frame and releases one
    /// permit; `FailedHonest` makes the wait path fail rather than
    /// signaling a free slot.
    pub fn on_completion(&mut self, completion: SlotCompletion) -> Result<(), FrameLatencyError> {
        if self.failed {
            return Err(FrameLatencyError::DeviceRemoved);
        }
        if self.active_in_flight() == 0 {
            return Err(FrameLatencyError::InvalidCompletion);
        }
        match completion {
            SlotCompletion::Presented => {
                self.completed = self.completed.saturating_add(1);
                let in_flight = u32::try_from(self.active_in_flight()).unwrap_or(u32::MAX);
                let committed = in_flight.saturating_add(self.reserved);
                self.permits = self.max_latency.saturating_sub(committed);
                Ok(())
            }
            SlotCompletion::FailedHonest => {
                let active = self.active_in_flight();
                self.failed_frames = self.failed_frames.saturating_add(active);
                self.failed = true;
                self.permits = 0;
                self.reserved = 0;
                Ok(())
            }
            SlotCompletion::RetiredWithoutPresent => {
                self.retired_without_present = self.retired_without_present.saturating_add(1);
                let in_flight = u32::try_from(self.active_in_flight()).unwrap_or(u32::MAX);
                let committed = in_flight.saturating_add(self.reserved);
                self.permits = self.max_latency.saturating_sub(committed);
                Ok(())
            }
        }
    }

    /// TDR/stop drain: every active in-flight frame is closed as
    /// `FailedHonest`, all permits/latency are withdrawn, and every wait
    /// reports failure — a drained swapchain never presents a
    /// permanently-signaled free slot. Returns the number of frames
    /// failed by this call (0 if already terminal).
    pub fn drain_failed_honest(&mut self) -> u32 {
        if self.failed {
            return 0;
        }
        let active = self.active_in_flight();
        self.failed_frames = self.failed_frames.saturating_add(active);
        self.failed = true;
        self.permits = 0;
        self.reserved = 0;
        u32::try_from(active).unwrap_or(u32::MAX)
    }
}

#[cfg(test)]
#[path = "frame_latency_model/tests.rs"]
mod tests;
