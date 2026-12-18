//! Present / flip / VSYNC decision model (pure, heap-free, no WDK types).
//!
//! Extracts the KMD present contract buried in `kernel-wddm/src/dxgk.rs`
//! (`DdiPresent`, `DdiSetVidPnSourceAddress`, `DdiSetVidPnSourceVisibility`,
//! `DdiControlInterrupt[23]`, `DdiGetScanLine`, ISR/DPC paths) and
//! `kmdod/vsync.rs` into testable pure logic. The KMD keeps all WDK FFI,
//! BAR/MMIO, and callback wiring; this module decides *what* to do.
//!
//! WDK public-doc page names cited (no numeric values copied except where
//! noted; every other numeric WDK enum/status is UNVERIFIED and kept out of
//! the plan encoding): "DXGK_FLIPCAPS", "DXGKDDI_PRESENT",
//! "DXGK_INTERRUPT_CRTC_VSYNC" (documented type 3),
//! "DXGK_INTERRUPT_DISPLAYONLY_VSYNC", "DxgkCbNotifyInterrupt",
//! "DXGKDDI_DPC_ROUTINE", "DxgkDdiControlInterrupt2", "DxgkDdiGetScanLine",
//! "CheckMultiPlaneOverlaySupport3".
//!
//! Blink invariants from `docs/DWM_BLINK_ROOT_CAUSE.md` are explicit rules
//! below (never visible without an address; never drop VSYNC while enabled;
//! monotonic vblank across mode changes; latch only at vblank).

use super::gate5_rollback_model::{
    plan_budget_ms, simulate_rollback, ForwardStep, RollbackConfig, Terminal, UndoStep,
};
use crate::gpu::display::evo_channel_model::{IsoCtxDma, NotifierCtxDma};
use crate::gpu::display::evo_method_stream::{
    FlipBuildError, PresentBeginMode, WindowFlipRequest, WindowSemaphoreRelease, WindowStorage,
};
use crate::gpu::power_lifecycle_model::{self, LifecycleError, LifecycleEvent, LifecycleState};
use crate::gpu::stop_budget_model::STOP_BUDGET_MS;

/// Sources modeled (single source 0 in this miniport; room for one more).
pub const MAX_SOURCES: usize = 2;
/// Pending-flip queue depth per source (back-pressure beyond this).
pub const MAX_PENDING_FLIPS: usize = 3;
/// Ops per `PresentPlan` (small fixed array, no heap).
pub const MAX_PRESENT_OPS: usize = 12;

/// Documented interrupt kinds (WDK page names above; numeric values are the
/// two the repo already uses: 3 = CRTC_VSYNC documented, 5 = display-only
/// from `kmdod/vsync.rs` `[A]`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterruptKind {
    CrtcVsync,
    DisplayOnlyVsync,
}

impl InterruptKind {
    pub const fn wdk_type(&self) -> u32 {
        match self {
            Self::CrtcVsync => 3,
            Self::DisplayOnlyVsync => 5,
        }
    }
}

/// Pixel format for a flip (numeric `D3DDDIFORMAT` codes UNVERIFIED).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentFormat {
    /// WDDM DXGI `B8G8R8A8_UNORM`, encoded by NvDisplay as `A8R8G8B8`.
    B8G8R8A8,
    A8R8G8B8,
    X8R8G8B8,
    R8G8B8A8,
    A2R10G10B10,
    Fp16,
}

/// One queued flip request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipRequest {
    pub present_id: u64,
    pub address: u64,
    pub segment: u32,
    pub pitch_bytes: u32,
    pub format: PresentFormat,
}

/// Per-source scanout state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SourceState {
    pub visible: bool,
    pub programmed_address: u64,
    pub programmed_segment: u32,
    pub programmed_pitch: u32,
    pub programmed_format: PresentFormat,
    pub pending: [Option<FlipRequest>; MAX_PENDING_FLIPS],
    pub pending_len: usize,
    pub completed: [u64; MAX_PENDING_FLIPS],
    pub completed_len: usize,
    pub dropped_storm: u32,
}

impl Default for SourceState {
    fn default() -> Self {
        Self::new()
    }
}

impl SourceState {
    pub const fn new() -> Self {
        Self {
            visible: false,
            programmed_address: 0,
            programmed_segment: 0,
            programmed_pitch: 0,
            programmed_format: PresentFormat::X8R8G8B8,
            pending: [None; MAX_PENDING_FLIPS],
            pending_len: 0,
            completed: [0; MAX_PENDING_FLIPS],
            completed_len: 0,
            dropped_storm: 0,
        }
    }
}

/// What the KMD must answer for `QueryVidPnHWCapability` / MPO queries.
/// Single plane, no overlay — anything else is rejected, never advertised.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MpoCaps {
    pub max_planes: u8,
    pub supports_overlay: bool,
    pub supports_mpo3: bool,
    pub max_queued_flips: u8,
}

/// `D3DDDI_ID_ALL` sentinel for "all sources" in
/// `DXGKARG_COMMITVIDPN.AffectedVidPnSourceId` (public D3DDDI ID
/// convention: all-ones).
pub const D3DDDI_ID_ALL: u32 = u32::MAX;

/// Commit-time data for `DxgkDdiCommitVidPn`: whether the affected
/// source already has a latched nonzero scanout address. OBSERVABILITY
/// ONLY — per Microsoft Learn, `DxgkDdiCommitVidPn` validates the
/// VidPN topology (monitor connectivity under `D3DKMDT_MCC_ENFORCE`),
/// and `DxgkDdiSetVidPnSourceAddress` is only called afterwards with
/// primaries that fit the committed topology, so address readiness
/// must never gate the commit status. `D3DDDI_ID_ALL` resolves to
/// source 0 (this model's single-source wiring). Sources beyond the
/// table report false.
pub const fn commit_ready(sources: &[SourceState; MAX_SOURCES], affected: u32) -> bool {
    let id = if affected == D3DDDI_ID_ALL {
        0
    } else {
        affected
    };
    match id {
        0 => sources[0].programmed_address != 0,
        1 => sources[1].programmed_address != 0,
        _ => false,
    }
}

/// `DXGK_SETVIDPNSOURCEADDRESS_FLAGS` bits (d3dkmddi.h):
/// ModeChange=bit0, FlipImmediate=bit1, FlipOnNextVSync=bit2,
/// SharedPrimaryTransition=bit6.
pub const SETVIDPNSOURCEADDRESS_FLAG_MODE_CHANGE: u32 = 1 << 0;
pub const SETVIDPNSOURCEADDRESS_FLAG_FLIP_IMMEDIATE: u32 = 1 << 1;
pub const SETVIDPNSOURCEADDRESS_FLAG_FLIP_ON_NEXT_VSYNC: u32 = 1 << 2;
pub const SETVIDPNSOURCEADDRESS_FLAG_SHARED_PRIMARY_TRANSITION: u32 = 1 << 6;

/// Verdict for `DXGKARG_SETVIDPNSOURCEADDRESS.Flags` under the
/// gate-6 caps reality (orchestrator ruling M7): immediate flips
/// are modeled but DENIED and not advertised
/// (`DXGK_FLIPCAPS.FlipImmediateMmIo` bit3 stays 0; only
/// FlipOnVSyncMmIo/VsyncLocked is claimed). Shared-primary
/// transitions cannot be validated seamless pre-gate-5, which is
/// the documented `STATUS_INVALID_PARAMETER` refusal path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipFlagsVerdict {
    Accept,
    RefuseImmediate,
    RefuseSharedPrimary,
}

pub const fn flip_flags_verdict(flags: u32) -> FlipFlagsVerdict {
    if flags & SETVIDPNSOURCEADDRESS_FLAG_SHARED_PRIMARY_TRANSITION != 0 {
        FlipFlagsVerdict::RefuseSharedPrimary
    } else if flags & SETVIDPNSOURCEADDRESS_FLAG_FLIP_IMMEDIATE != 0 {
        FlipFlagsVerdict::RefuseImmediate
    } else {
        FlipFlagsVerdict::Accept
    }
}

/// Public WDK `DXGK_PRESENTFLAGS` form bits (docs accessed 2026-12-17):
/// `Blt` bit0, `ColorFill` bit1, `Flip` bit2; bits 0..=7 also carry
/// Blt/flip auxiliary flags (FlipWithNoWait, SrcColorKey, DstColorKey,
/// LinearToSrgb, Rotate). Stereo/MPO form bits (>=bit8) are not
/// supported by this single-plane seat and fail closed.
/// <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_presentflags>
pub const DXGK_PRESENTFLAG_BLT: u32 = 0x0000_0001;
pub const DXGK_PRESENTFLAG_COLOR_FILL: u32 = 0x0000_0002;
pub const DXGK_PRESENTFLAG_FLIP: u32 = 0x0000_0004;
const DXGK_PRESENTFLAGS_SUPPORTED_MASK: u32 = 0x0000_00ff;

/// `DXGK_PRESENT_SOURCE_INDEX` / `DXGK_PRESENT_DESTINATION_INDEX`
/// (public `DXGKARG_PRESENT` / `DXGK_ALLOCATIONLIST` docs: source is
/// `pAllocationList[1]`, destination is `pAllocationList[2]`, and the
/// `hDeviceSpecificAllocation` member of element 0 is always NULL).
/// <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgkarg_present>
/// <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/ns-d3dkmddi-_dxgk_allocationlist>
pub const DXGK_PRESENT_SOURCE_INDEX: usize = 1;
pub const DXGK_PRESENT_DESTINATION_INDEX: usize = 2;

/// Present form selected from `DXGKARG_PRESENT.Flags`
/// (`DXGK_PRESENTFLAGS`). Per public `DXGKDDI_PRESENT` semantics:
/// - `Blt`: source and destination are both non-NULL (source index 1,
///   destination index 2);
/// - `Flip`: source is non-NULL (index 1), destination is NULL (index 2);
/// - `ColorFill`: no source (index 1 is NULL), destination non-NULL
///   (index 2).
///
/// <https://learn.microsoft.com/en-us/windows-hardware/drivers/ddi/d3dkmddi/nc-d3dkmddi-dxgkddi_present>
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentForm {
    Blt,
    Flip,
    ColorFill,
}

impl PresentForm {
    /// Documented allocation-list element carrying the source handle.
    pub const fn source_index(self) -> usize {
        DXGK_PRESENT_SOURCE_INDEX
    }

    /// Documented allocation-list element carrying the destination handle.
    pub const fn destination_index(self) -> usize {
        DXGK_PRESENT_DESTINATION_INDEX
    }

    /// Whether the source element must be non-NULL for this form.
    pub const fn source_present(self) -> bool {
        !matches!(self, Self::ColorFill)
    }

    /// Whether the destination element must be non-NULL for this form.
    pub const fn destination_present(self) -> bool {
        !matches!(self, Self::Flip)
    }
}

/// Present-form classification/validation failures. Every variant is
/// fail-closed (the kernel consult must refuse to decode a source).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentFormError {
    NoFormFlag,
    AmbiguousFlags,
    UnsupportedFlags,
    MissingSource,
    UnexpectedSource,
    MissingDestination,
    UnexpectedDestination,
}

/// Classify the present form from `DXGKARG_PRESENT.Flags` only.
/// Refuses no-form/ambiguous and unsupported (stereo/MPO/reserved)
/// flag combinations; never guesses a source index from flags=0.
pub fn select_present_form(flags: u32) -> Result<PresentForm, PresentFormError> {
    if flags & !DXGK_PRESENTFLAGS_SUPPORTED_MASK != 0 {
        return Err(PresentFormError::UnsupportedFlags);
    }
    let form_bits =
        flags & (DXGK_PRESENTFLAG_BLT | DXGK_PRESENTFLAG_COLOR_FILL | DXGK_PRESENTFLAG_FLIP);
    if form_bits == DXGK_PRESENTFLAG_BLT {
        Ok(PresentForm::Blt)
    } else if form_bits == DXGK_PRESENTFLAG_FLIP {
        Ok(PresentForm::Flip)
    } else if form_bits == DXGK_PRESENTFLAG_COLOR_FILL {
        Ok(PresentForm::ColorFill)
    } else if form_bits == 0 {
        Err(PresentFormError::NoFormFlag)
    } else {
        Err(PresentFormError::AmbiguousFlags)
    }
}

/// Validate the documented source/destination handle presence for the
/// selected form (indices are always 1/2; element 0 never carries a
/// handle). Fail-closed on any mismatch.
pub fn validate_present_form_handles(
    form: PresentForm,
    source_handle: u64,
    destination_handle: u64,
) -> Result<(), PresentFormError> {
    if form.source_present() {
        if source_handle == 0 {
            return Err(PresentFormError::MissingSource);
        }
    } else if source_handle != 0 {
        return Err(PresentFormError::UnexpectedSource);
    }
    if form.destination_present() {
        if destination_handle == 0 {
            return Err(PresentFormError::MissingDestination);
        }
    } else if destination_handle != 0 {
        return Err(PresentFormError::UnexpectedDestination);
    }
    Ok(())
}

/// S5 QueryCurrentFence flip-fence observation tuple. Every recorded
/// changing field participates in change detection; equality is exact
/// tuple equality over all fields (no lossy key fold), so payload-only
/// changes can never be suppressed while the token fence is stable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipFenceObservation {
    pub flip_token_fence: u64,
    pub completed_present_id: u64,
    pub dma_completed_fence: u64,
    pub node_ordinal: u32,
}

impl FlipFenceObservation {
    pub const fn new(
        flip_token_fence: u64,
        completed_present_id: u64,
        dma_completed_fence: u64,
        node_ordinal: u32,
    ) -> Self {
        Self {
            flip_token_fence,
            completed_present_id,
            dma_completed_fence,
            node_ordinal,
        }
    }
}

/// Per-adapter change-only tracker for the S5 `QcfFlip` record. One
/// instance lives in each adapter's `VblankChainState` (never a
/// function-static shared across adapters), so independent adapters
/// cannot suppress each other's observations. First observation emits;
/// thereafter any change in any field emits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FlipFenceTracker {
    last: Option<FlipFenceObservation>,
}

impl Default for FlipFenceTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl FlipFenceTracker {
    pub const fn new() -> Self {
        Self { last: None }
    }

    pub const fn last(&self) -> Option<FlipFenceObservation> {
        self.last
    }

    /// Record `next`; returns `true` when this is the first observation
    /// or any field differs from the last observation.
    pub fn observe(&mut self, next: FlipFenceObservation) -> bool {
        if self.last == Some(next) {
            false
        } else {
            self.last = Some(next);
            true
        }
    }
}

pub const fn query_hw_caps() -> MpoCaps {
    MpoCaps {
        max_planes: 1,
        supports_overlay: false,
        supports_mpo3: false,
        max_queued_flips: 1,
    }
}

/// Stable error classes (NOT numeric NTSTATUS; the KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentError {
    BadSource,
    QueueFull,
    NullAddress,
    BadPitch,
    OverlayUnsupported,
    NotVisible,
}

/// Ordered ops the KMD performs for one present/vblank step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentOp {
    ProgramScanout { address: u64, pitch: u32 },
    NotifyVsync { target_id: u32, address: u64 },
    NotifyDpc,
    RetireFlip { present_id: u64 },
}

/// One step plan: fixed array + length, byte-encodable for determinism.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PresentPlan {
    pub ops: [Option<PresentOp>; MAX_PRESENT_OPS],
    pub len: usize,
}

impl PresentPlan {
    pub const fn empty() -> Self {
        Self {
            ops: [None; MAX_PRESENT_OPS],
            len: 0,
        }
    }

    pub fn push(&mut self, op: PresentOp) -> Result<(), PresentError> {
        if self.len >= MAX_PRESENT_OPS {
            return Err(PresentError::QueueFull);
        }
        match self.ops.get_mut(self.len) {
            Some(slot) => {
                *slot = Some(op);
                self.len += 1;
                Ok(())
            }
            None => Err(PresentError::QueueFull),
        }
    }
}

/// The presenter: per-source state + VSYNC gate + monotonic vblank.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Presenter {
    pub sources: [SourceState; MAX_SOURCES],
    pub vsync_enabled: bool,
    pub interrupt: InterruptKind,
    pub target_id: u32,
    pub vblank: u32,
    pub tick: u64,
    /// Live timing for scanline math (from `mode_list.rs` totals).
    pub htotal: u32,
    pub vtotal: u32,
    pub vactive: u32,
}

impl Presenter {
    pub const fn new(target_id: u32, htotal: u32, vtotal: u32, vactive: u32) -> Self {
        Self {
            sources: [SourceState::new(), SourceState::new()],
            vsync_enabled: false,
            interrupt: InterruptKind::CrtcVsync,
            target_id,
            vblank: 0,
            tick: 0,
            htotal,
            vtotal,
            vactive,
        }
    }

    fn source_mut(&mut self, id: u32) -> Result<&mut SourceState, PresentError> {
        let idx = id as usize;
        if idx >= MAX_SOURCES {
            return Err(PresentError::BadSource);
        }
        match self.sources.get_mut(idx) {
            Some(s) => Ok(s),
            None => Err(PresentError::BadSource),
        }
    }

    /// Latch the scanout address handed over by
    /// `DxgkDdiSetVidPnSourceAddress` bookkeeping. This is metadata
    /// only (no hardware is programmed here); it is what makes a later
    /// `set_visibility(true)` and `commit_ready` pass the blink rule.
    /// Address 0 clears the latch (nothing programmed).
    pub fn latch_address(
        &mut self,
        id: u32,
        segment: u32,
        address: u64,
    ) -> Result<(), PresentError> {
        let s = self.source_mut(id)?;
        s.programmed_address = address;
        s.programmed_segment = segment;
        Ok(())
    }

    /// Blink rule 1 helper: visible requires a programmed nonzero address.
    /// Returns the invariant violation as `Err`, never silently reports.
    pub fn set_visibility(&mut self, id: u32, visible: bool) -> Result<(), PresentError> {
        let s = self.source_mut(id)?;
        if visible && s.programmed_address == 0 {
            return Err(PresentError::NullAddress);
        }
        s.visible = visible;
        Ok(())
    }

    /// Queue a flip. Validates pitch/address; back-pressure when full.
    /// MPO rule: plane counts above 1 are rejected here (`OverlayUnsupported`).
    pub fn request_flip(
        &mut self,
        id: u32,
        req: FlipRequest,
        plane_count: u32,
    ) -> Result<(), PresentError> {
        if plane_count > 1 {
            return Err(PresentError::OverlayUnsupported);
        }
        if req.address == 0 {
            return Err(PresentError::NullAddress);
        }
        if req.pitch_bytes == 0 || !req.pitch_bytes.is_multiple_of(4) {
            return Err(PresentError::BadPitch);
        }
        let s = self.source_mut(id)?;
        if s.pending_len >= MAX_PENDING_FLIPS {
            s.dropped_storm = s.dropped_storm.saturating_add(1);
            return Err(PresentError::QueueFull);
        }
        match s.pending.get_mut(s.pending_len) {
            Some(slot) => {
                *slot = Some(req);
                s.pending_len += 1;
                Ok(())
            }
            None => Err(PresentError::QueueFull),
        }
    }

    pub fn control_interrupt(&mut self, kind: InterruptKind, enable: bool) {
        self.interrupt = kind;
        self.vsync_enabled = enable;
    }

    /// Mode change: retime scanout math, keep queue + monotonic vblank.
    /// Blink rule 3: `vblank` is never reset here.
    pub fn retime(&mut self, htotal: u32, vtotal: u32, vactive: u32) {
        if htotal > 0 {
            self.htotal = htotal;
        }
        if vtotal > 0 {
            self.vtotal = vtotal;
            self.vactive = vactive.min(vtotal);
        }
    }

    /// Scanline for the current tick: `(line, in_vblank)`.
    /// Wraps at `vtotal`; `in_vblank` when `line >= vactive`.
    pub fn scanline(&self) -> (u32, bool) {
        if self.vtotal == 0 {
            return (0, false);
        }
        let line = (self.tick % self.vtotal as u64) as u32;
        (line, line >= self.vactive)
    }

    /// One vblank step: latch at most one pending flip (FIFO), advance the
    /// monotonic counter, and build the KMD op plan. Blink rules enforced:
    /// latch only here (never in `request_flip`); completion only on latch;
    /// VSYNC notification whenever enabled (never dropped while enabled).
    pub fn on_vblank(&mut self, id: u32) -> Result<PresentPlan, PresentError> {
        self.on_vblank_gated(id, true)
    }

    /// `on_vblank` with a residency latch gate (G5-5). When `latch_allowed`
    /// is false (backing allocation not resident) the tick/vblank still
    /// advance and enabled VSYNC notifies still emit — the head keeps
    /// scanning the last latched surface — but no flip latches, no scanout
    /// programs, no completion retires, and the queue is preserved for the
    /// next vblank.
    pub fn on_vblank_gated(
        &mut self,
        id: u32,
        latch_allowed: bool,
    ) -> Result<PresentPlan, PresentError> {
        let mut plan = PresentPlan::empty();
        // Advance first so every enabled tick notifies exactly once.
        self.tick = self.tick.saturating_add(1);
        self.vblank = self.vblank.wrapping_add(1);
        let target = self.target_id;
        let enabled = self.vsync_enabled;
        let s = self.source_mut(id)?;
        // Retire at most one flip per vblank (interlock).
        if latch_allowed && s.pending_len > 0 {
            match s.pending[0] {
                Some(req) => {
                    // Shift the queue left by one.
                    let mut i = 1;
                    while i < s.pending_len {
                        match (s.pending.get(i), s.pending.get(i - 1)) {
                            (Some(&v), Some(_)) => {
                                if let Some(dst) = s.pending.get_mut(i - 1) {
                                    *dst = v;
                                }
                            }
                            _ => break,
                        }
                        i += 1;
                    }
                    if let Some(last) = s.pending.get_mut(s.pending_len - 1) {
                        *last = None;
                    }
                    s.pending_len -= 1;
                    s.programmed_address = req.address;
                    s.programmed_segment = req.segment;
                    s.programmed_pitch = req.pitch_bytes;
                    s.programmed_format = req.format;
                    plan.push(PresentOp::ProgramScanout {
                        address: req.address,
                        pitch: req.pitch_bytes,
                    })?;
                    // Completion list (fixed capacity, oldest-first).
                    if s.completed_len < MAX_PENDING_FLIPS {
                        if let Some(slot) = s.completed.get_mut(s.completed_len) {
                            *slot = req.present_id;
                            s.completed_len += 1;
                        }
                    }
                    plan.push(PresentOp::RetireFlip {
                        present_id: req.present_id,
                    })?;
                }
                None => return Err(PresentError::QueueFull),
            }
        }
        if enabled {
            plan.push(PresentOp::NotifyVsync {
                target_id: target,
                address: s.programmed_address,
            })?;
            plan.push(PresentOp::NotifyDpc)?;
        }
        Ok(plan)
    }

    /// Drain one completion id (FIFO). `None` when empty.
    pub fn take_completion(&mut self, id: u32) -> Option<u64> {
        let s = match self.source_mut(id) {
            Ok(s) => s,
            Err(_) => return None,
        };
        if s.completed_len == 0 {
            return None;
        }
        let out = s.completed[0];
        let mut i = 1;
        while i < s.completed_len {
            if let (Some(&v), Some(_)) = (s.completed.get(i), s.completed.first()) {
                if let Some(dst) = s.completed.get_mut(i - 1) {
                    *dst = v;
                }
            }
            i += 1;
        }
        s.completed_len -= 1;
        Some(out)
    }
}

/// Stable byte encoding of a plan (determinism checks).
pub fn encode_plan(plan: &PresentPlan, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < plan.len {
        let op = match plan.ops.get(i) {
            Some(Some(o)) => *o,
            _ => break,
        };
        let (tag, a_lo, a_hi, b) = op_code(&op);
        pos = push_u32(out, pos, tag);
        pos = push_u32(out, pos, a_lo);
        pos = push_u32(out, pos, a_hi);
        pos = push_u32(out, pos, b);
        i += 1;
    }
    pos
}

fn op_code(op: &PresentOp) -> (u32, u32, u32, u32) {
    match *op {
        PresentOp::ProgramScanout { address, pitch } => {
            (1, address as u32, (address >> 32) as u32, pitch)
        }
        PresentOp::NotifyVsync { target_id, address } => {
            (2, target_id, address as u32, (address >> 32) as u32)
        }
        PresentOp::NotifyDpc => (3, 0, 0, 0),
        PresentOp::RetireFlip { present_id } => {
            (4, present_id as u32, (present_id >> 32) as u32, 0)
        }
    }
}

fn push_u32(out: &mut [u8], pos: usize, v: u32) -> usize {
    if pos.saturating_add(4) > out.len() {
        return pos;
    }
    match out.get_mut(pos..pos + 4) {
        Some(slot) => {
            let b = v.to_le_bytes();
            slot[0] = b[0];
            slot[1] = b[1];
            slot[2] = b[2];
            slot[3] = b[3];
            pos + 4
        }
        None => pos,
    }
}

// ---------------------------------------------------------------------------
// Scanout DDI-order session (G5-5)
// ---------------------------------------------------------------------------

/// Session-level errors. `Present` reuses the existing blink-rule classes
/// so the kernel's exhaustive `PresentError` match is untouched;
/// `NotResident` is the fail-closed residency gate (retryable once VidMm
/// makes the backing allocation resident again).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanoutError {
    Present(PresentError),
    NotResident,
    IncompatibleSurface,
}

impl From<PresentError> for ScanoutError {
    fn from(err: PresentError) -> Self {
        Self::Present(err)
    }
}

const NVC67E_SET_PARAMS_FORMAT_X8R8G8B8: u32 = 0xe6; // clc67e.h:145

/// `NVC67E_SET_PARAMS_FORMAT_*` values [A] (`clc67e.h:138-152`):
/// WDDM B8G8R8A8/A8R8G8B8 = 0xCF, X8R8G8B8 = 0xE6, A8B8G8R8 = 0xD5,
/// A2R10G10B10 = 0xDF, RF16_GF16_BF16_AF16 = 0xCA. The header values are facts; correct
/// on-screen color for each WDDM primary is UNVERIFIED until a VM run.
/// Binding record for one registered scanout buffer at the C4
/// ProgramFlip seat: ISO ctxdma + release-semaphore descriptors
/// and the registered pitch. Supplied by the C3 registration
/// seat; the flip seat never invents any field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProgramFlipBinding {
    pub iso_dma: IsoCtxDma,
    pub semaphore_dma: NotifierCtxDma,
    pub semaphore_offset_dwords: u8,
    pub pitch_bytes: u32,
    /// Active scanout dimensions from the committed mode.
    pub width: u16,
    pub height: u16,
    /// DMA-object-relative surface offset + byte size (registration).
    pub surface_offset: u64,
    pub surface_bytes: u64,
    /// Window instance programmed by this flip.
    pub window: u8,
    /// Registered source identity (F-A12). The kernel seat is
    /// single-source today: only source 0 registrations validate.
    pub source_id: u8,
    /// Registered VRAM segment identity (F-A12).
    pub segment: u32,
    /// Registered surface format (F-A12; modeset and flip program
    /// the identical `SET_PARAMS_FORMAT_*` code via
    /// [`nv_params_format`]).
    pub format: PresentFormat,
}

impl ProgramFlipBinding {
    /// Build a C4 binding from explicit registration inputs. Every field
    /// is a separate `Option` and any `None` refuses (`None`); zero is a
    /// legal value for `semaphore_offset_dwords`, `surface_offset`,
    /// `window`, and `source_id`. Supplied values are copied verbatim:
    /// this never invents an ISO/semaphore/surface field, calls
    /// `IsoCtxDma::whole_vram`/`NotifierCtxDma::for_slot`, or derives
    /// `surface_offset` from an address. Identity validation stays at the
    /// seat (`binding_identity_matches`), not here.
    #[allow(clippy::too_many_arguments)]
    pub const fn from_registration(
        iso_dma: Option<IsoCtxDma>,
        semaphore_dma: Option<NotifierCtxDma>,
        semaphore_offset_dwords: Option<u8>,
        pitch_bytes: Option<u32>,
        width: Option<u16>,
        height: Option<u16>,
        surface_offset: Option<u64>,
        surface_bytes: Option<u64>,
        window: Option<u8>,
        source_id: Option<u8>,
        segment: Option<u32>,
        format: Option<PresentFormat>,
    ) -> Option<Self> {
        match (
            iso_dma,
            semaphore_dma,
            semaphore_offset_dwords,
            pitch_bytes,
            width,
            height,
            surface_offset,
            surface_bytes,
            window,
            source_id,
            segment,
            format,
        ) {
            (
                Some(iso_dma),
                Some(semaphore_dma),
                Some(semaphore_offset_dwords),
                Some(pitch_bytes),
                Some(width),
                Some(height),
                Some(surface_offset),
                Some(surface_bytes),
                Some(window),
                Some(source_id),
                Some(segment),
                Some(format),
            ) => Some(Self {
                iso_dma,
                semaphore_dma,
                semaphore_offset_dwords,
                pitch_bytes,
                width,
                height,
                surface_offset,
                surface_bytes,
                window,
                source_id,
                segment,
                format,
            }),
            _ => None,
        }
    }
}

/// Errors from [`program_flip_request`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramFlipBuildError {
    /// `PresentBeginMode::Immediate` — denied at the translator
    /// (gate 6 is VsyncLocked only, ruling M7).
    Immediate,
    /// Request pitch differs from the registered binding pitch.
    PitchMismatch,
    /// The pure stream builder rejected the request.
    Builder(FlipBuildError),
}

/// F-A12 identity mismatches, checked in declaration order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlipIdentityError {
    /// Registration source is not the seat's single source (0).
    SourceMismatch,
    /// Submission segment differs from the registered segment.
    SegmentMismatch,
    /// Submission format differs from the registered format.
    FormatMismatch,
}

/// Validate a ProgramFlip submission's identity against the
/// registration record before any encode (F-A12). `source_id` is
/// registration-side only until multi-source kernel wiring lands:
/// the single-source seat contract requires the registered source
/// to be 0. Segment/format come from the live submission.
pub fn binding_identity_matches(
    binding: &ProgramFlipBinding,
    segment: u32,
    format: PresentFormat,
) -> Result<(), FlipIdentityError> {
    if binding.source_id != 0 {
        return Err(FlipIdentityError::SourceMismatch);
    }
    if binding.segment != segment {
        return Err(FlipIdentityError::SegmentMismatch);
    }
    if binding.format != format {
        return Err(FlipIdentityError::FormatMismatch);
    }
    Ok(())
}

/// Build + validate the pure flip request for one ProgramFlip.
/// Returns the request and the expected `SET_PARAMS_FORMAT_*`
/// code derived from the registration format (single-source via
/// [`nv_params_format`]); the seat validates the emitted stream
/// word against this code before any push (fail-closed while
/// the builder hardcodes the X8 code).
pub fn program_flip_request(
    format: PresentFormat,
    pitch_bytes: u32,
    binding: &ProgramFlipBinding,
    begin_mode: PresentBeginMode,
    release_value: u32,
) -> Result<(WindowFlipRequest, u32), ProgramFlipBuildError> {
    let (width, height) = (binding.width, binding.height);
    let (surface_offset, surface_bytes, window) = (
        binding.surface_offset,
        binding.surface_bytes,
        binding.window,
    );
    if begin_mode == PresentBeginMode::Immediate {
        return Err(ProgramFlipBuildError::Immediate);
    }
    if pitch_bytes != binding.pitch_bytes {
        return Err(ProgramFlipBuildError::PitchMismatch);
    }
    // Validate through the pure builder first (reject-before-write
    // semantics stay in one place); the emitted SET_PARAMS word is
    // checked by the seat against this same derived code.
    let request = WindowFlipRequest {
        window,
        width,
        height,
        iso_dma: binding.iso_dma,
        surface_offset,
        surface_bytes,
        pitch_bytes,
        storage: WindowStorage::Pitch,
        present_interval: 1,
        begin_mode,
        release: WindowSemaphoreRelease {
            dma: binding.semaphore_dma,
            offset_dwords: binding.semaphore_offset_dwords,
            value: release_value,
        },
    };
    let format_code = nv_params_format(format);
    crate::gpu::display::evo_method_stream::build_window_flip_stream(&request, format_code)
        .map_err(ProgramFlipBuildError::Builder)?;
    Ok((request, format_code))
}

pub const fn nv_params_format(format: PresentFormat) -> u32 {
    match format {
        PresentFormat::B8G8R8A8 => 0xcf,
        PresentFormat::A8R8G8B8 => 0xcf,
        PresentFormat::X8R8G8B8 => NVC67E_SET_PARAMS_FORMAT_X8R8G8B8,
        PresentFormat::R8G8B8A8 => 0xd5,
        PresentFormat::A2R10G10B10 => 0xdf,
        PresentFormat::Fp16 => 0xca,
    }
}

/// Resolved pre-Blackwell (C3-C7, incl. GA104/C67E) window ISO programming:
/// the `SET_CONTEXT_DMA_ISO` handle plus the `SET_OFFSET` payload
/// (`offset >> 8`), the `SET_PLANAR_STORAGE` payload (`pitch >> 6`), and
/// the `SET_PARAMS` format word [A] (`nvkms-evo3.c:3734-3750`,
/// `nvkms-evo3.c:3930-3941`, `nvkms-utils.h:182-187`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IsoProgram {
    pub ctx_dma: u32,
    pub offset_units: u32,
    pub pitch_units: u32,
    pub format: u32,
}

impl IsoProgram {
    /// Check an encoded program against the same geometry and format contract
    /// used to resolve its dwords.
    pub fn matches_surface(self, width: u16, format: PresentFormat) -> bool {
        let Some(pitch_bytes) = self.pitch_units.checked_mul(64) else {
            return false;
        };
        program_iso_params(
            self.ctx_dma,
            u64::from(self.offset_units) << 8,
            pitch_bytes,
            width,
            format,
        ) == Ok(self)
    }
}

/// Resolve a pitch-linear scanout from a resident allocation and an allocated
/// ISO context's inclusive DMA range (handle/start/limit).
pub fn program_iso_for_scanout(
    allocation: &crate::gpu::vram_vaspace_model::ScanoutAlloc,
    dma: &super::evo_channel_model::IsoCtxDma,
    format: PresentFormat,
) -> Result<IsoProgram, ScanoutError> {
    use crate::gpu::vram_vaspace_model::{scanout_frame_bytes, ScanoutLayout};

    if !allocation.is_programmable() {
        return Err(ScanoutError::NotResident);
    }
    if dma.handle == 0
        || dma.target != super::evo_channel_model::DMA_TARGET_VRAM
        || dma.access != super::evo_channel_model::DMA_ACCESS_RDWR
        || dma.start > dma.limit
    {
        return Err(PresentError::NullAddress.into());
    }
    let geometry = allocation.geometry;
    if geometry.layout != ScanoutLayout::Pitch
        || geometry.bytes_per_pixel != iso_bytes_per_pixel(format)
    {
        return Err(ScanoutError::IncompatibleSurface);
    }
    let width = u16::try_from(geometry.width).map_err(|_| ScanoutError::IncompatibleSurface)?;
    let offset = allocation
        .iso_offset_from(dma.start)
        .map_err(|_| PresentError::NullAddress)?;
    let frame_bytes =
        scanout_frame_bytes(geometry).map_err(|_| ScanoutError::IncompatibleSurface)?;
    if frame_bytes > allocation.size
        || allocation
            .base
            .checked_add(frame_bytes - 1)
            .is_none_or(|end| end > dma.limit)
    {
        return Err(PresentError::NullAddress.into());
    }
    program_iso_params(dma.handle, offset, geometry.pitch_bytes, width, format)
}

fn iso_bytes_per_pixel(format: PresentFormat) -> u32 {
    match format {
        PresentFormat::B8G8R8A8 => 4,
        PresentFormat::Fp16 => 8, // clc67e.h:152, RF16_GF16_BF16_AF16
        _ => 4,
    }
}

/// Validates one ISO surface programming against the [A] offset/pitch
/// contract: nonzero context-DMA handle (0 disables the window per
/// `EvoFlipC3Common`, never programs it), 1024-byte-aligned offset below
/// 2^40, 64-byte-aligned pitch with units in 1..=0x1fff covering the row.
/// A zero byte offset with a nonzero handle is legal (surface at the
/// context-DMA base).
pub fn program_iso_params(
    ctx_dma: u32,
    offset_bytes: u64,
    pitch_bytes: u32,
    width: u16,
    format: PresentFormat,
) -> Result<IsoProgram, ScanoutError> {
    if ctx_dma == 0 {
        return Err(ScanoutError::Present(PresentError::NullAddress));
    }
    if !offset_bytes.is_multiple_of(1024) || offset_bytes >> 40 != 0 {
        return Err(ScanoutError::Present(PresentError::NullAddress));
    }
    let pitch_units = pitch_bytes >> 6;
    if pitch_bytes & 0x3f != 0 || pitch_units == 0 || pitch_units > 0x1fff {
        return Err(ScanoutError::Present(PresentError::BadPitch));
    }
    if pitch_bytes < u32::from(width) * iso_bytes_per_pixel(format) {
        return Err(ScanoutError::Present(PresentError::BadPitch));
    }
    Ok(IsoProgram {
        ctx_dma,
        offset_units: (offset_bytes >> 8) as u32,
        pitch_units,
        format: nv_params_format(format),
    })
}

/// Lifecycle tying the WDDM DDI order to the flip/vblank mechanics.
///
/// Contract facts [D] (Microsoft Learn, via `docs/SETVIS_LOOP_ANALYSIS.md`):
/// dxgkrnl calls `CommitVidPn` before `SetVidPnSourceAddress`; the commit
/// validates topology (monitor connectivity under `D3DKMDT_MCC_ENFORCE`),
/// never a flip address; `SetVidPnSourceVisibility` carries only
/// `VidPnSourceId` + `Visible`, and VSYNC must keep generating while
/// invisible. Session rules derived from that contract:
///
/// - Commit is topology bookkeeping and is never gated on an address.
/// - Address/flip/visible-TRUE program nothing until the backing
///   allocation is resident (`NotResident`, retryable).
/// - Visible-FALSE is an idempotent sink that always succeeds, so a
///   dxgkrnl blank-retry loop terminates instead of wedging on our status.
/// - `D3DDDI_ID_ALL` resolves to source 0 (single-source wiring, same as
///   `commit_ready`); whether dxgkrnl sends it to visibility/address DDIs
///   is UNVERIFIED (guest-bucket test pending).
/// - Teardown restores the exact fresh state (address cleared, invisible,
///   queues drained, flags cleared).
/// - TDR reset (`tdr_reset`) discards in-flight flips/completions (they can
///   never complete) but preserves the latched address, visibility, commit,
///   and residency: the head keeps scanning the last latched frame until
///   the rollback blank/teardown runs. The session never frees; frees
///   belong to the rollback plan after channel teardown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanoutSession {
    pub presenter: Presenter,
    committed: [bool; MAX_SOURCES],
    resident: [bool; MAX_SOURCES],
}

impl ScanoutSession {
    pub const fn new(target_id: u32, htotal: u32, vtotal: u32, vactive: u32) -> Self {
        Self {
            presenter: Presenter::new(target_id, htotal, vtotal, vactive),
            committed: [false; MAX_SOURCES],
            resident: [false; MAX_SOURCES],
        }
    }

    fn resolve(id: u32) -> Result<usize, ScanoutError> {
        let id = if id == D3DDDI_ID_ALL { 0 } else { id };
        let idx = id as usize;
        if idx >= MAX_SOURCES {
            return Err(ScanoutError::Present(PresentError::BadSource));
        }
        Ok(idx)
    }

    fn flag_at(flags: &[bool; MAX_SOURCES], idx: usize) -> bool {
        match flags.get(idx) {
            Some(v) => *v,
            None => false,
        }
    }

    /// Commit flag for one source (`D3DDDI_ID_ALL` resolves to source 0;
    /// out-of-range ids report false).
    pub fn is_committed(&self, id: u32) -> bool {
        match Self::resolve(id) {
            Ok(idx) => Self::flag_at(&self.committed, idx),
            Err(_) => false,
        }
    }

    /// Residency flag for one source (same id resolution as `is_committed`).
    pub fn is_resident(&self, id: u32) -> bool {
        match Self::resolve(id) {
            Ok(idx) => Self::flag_at(&self.resident, idx),
            Err(_) => false,
        }
    }

    /// `DxgkDdiCommitVidPn`: records the committed topology. Never gated on
    /// a latched address (gating would deadlock a clean boot, since the
    /// first address can only arrive after a commit). Idempotent.
    pub fn commit(&mut self, id: u32) -> Result<(), ScanoutError> {
        let idx = Self::resolve(id)?;
        match self.committed.get_mut(idx) {
            Some(slot) => {
                *slot = true;
                Ok(())
            }
            None => Err(ScanoutError::Present(PresentError::BadSource)),
        }
    }

    /// VidMm residency report for the source's backing allocation. The KMD
    /// drives this from paging/eviction; the session consults it before
    /// programming any address or latching any flip.
    pub fn note_resident(&mut self, id: u32, resident: bool) -> Result<(), ScanoutError> {
        let idx = Self::resolve(id)?;
        match self.resident.get_mut(idx) {
            Some(slot) => {
                *slot = resident;
                Ok(())
            }
            None => Err(ScanoutError::Present(PresentError::BadSource)),
        }
    }

    /// `DxgkDdiSetVidPnSourceAddress` bookkeeping: records the flip address
    /// only while the backing allocation is resident. Fail-closed on
    /// residency (retryable after VidMm pages the allocation in), never
    /// gated on commit state. Address 0 clears the latch.
    pub fn set_address(&mut self, id: u32, segment: u32, address: u64) -> Result<(), ScanoutError> {
        let idx = Self::resolve(id)?;
        if !Self::flag_at(&self.resident, idx) {
            return Err(ScanoutError::NotResident);
        }
        self.presenter.latch_address(idx as u32, segment, address)?;
        Ok(())
    }

    /// Current latched scanout address for one source (`None` when no
    /// nonzero address is latched). Read-only bookkeeping accessor.
    pub fn latched_address(&self, id: u32) -> Option<u64> {
        let idx = Self::resolve(id).ok()?;
        let source = self.presenter.sources.get(idx)?;
        if source.programmed_address == 0 {
            None
        } else {
            Some(source.programmed_address)
        }
    }

    /// Visibility flag for one source (the invariant is visible implies
    /// a nonzero latched address).
    pub fn is_visible(&self, id: u32) -> bool {
        match Self::resolve(id) {
            Ok(idx) => self
                .presenter
                .sources
                .get(idx)
                .map(|s| s.visible)
                .unwrap_or(false),
            Err(_) => false,
        }
    }

    /// S2 teardown: clear the latched address when it names the
    /// unregistered buffer and force the source invisible, so the head
    /// never keeps a stale address for a freed surface. Returns whether
    /// the address matched. The kernel blanks/drains first; this is the
    /// core fail-closed backstop, not a substitute for the DDI blank.
    pub fn clear_latched_address(&mut self, id: u32, address: u64) -> Result<bool, ScanoutError> {
        let idx = Self::resolve(id)?;
        match self.presenter.sources.get_mut(idx) {
            Some(source) => {
                if source.programmed_address != address {
                    return Ok(false);
                }
                source.programmed_address = 0;
                source.programmed_segment = 0;
                source.visible = false;
                Ok(true)
            }
            None => Err(ScanoutError::Present(PresentError::BadSource)),
        }
    }

    /// `DxgkDdiSetVidPnSourceVisibility`: FALSE always succeeds and is an
    /// idempotent sink (blanking terminates; repeats are no-ops). TRUE
    /// needs a resident backing allocation plus a latched nonzero address.
    pub fn set_visibility(&mut self, id: u32, visible: bool) -> Result<(), ScanoutError> {
        let idx = Self::resolve(id)?;
        if !visible {
            self.presenter.set_visibility(idx as u32, false)?;
            return Ok(());
        }
        if !Self::flag_at(&self.resident, idx) {
            return Err(ScanoutError::NotResident);
        }
        self.presenter.set_visibility(idx as u32, true)?;
        Ok(())
    }

    /// Present/flip queueing: validated and queued only while resident, so
    /// no queued flip can name a non-resident backing store.
    pub fn queue_flip(
        &mut self,
        id: u32,
        req: FlipRequest,
        plane_count: u32,
    ) -> Result<(), ScanoutError> {
        let idx = Self::resolve(id)?;
        if !Self::flag_at(&self.resident, idx) {
            return Err(ScanoutError::NotResident);
        }
        self.presenter.request_flip(idx as u32, req, plane_count)?;
        Ok(())
    }

    /// Vblank tick: the counter always advances (and enabled VSYNC still
    /// notifies, since the head keeps scanning while invisible [D]), but
    /// the flip latch runs only while resident. Completion therefore still
    /// implies a hardware latch of a resident surface.
    pub fn vblank(&mut self, id: u32) -> Result<PresentPlan, ScanoutError> {
        let idx = Self::resolve(id)?;
        let plan = self
            .presenter
            .on_vblank_gated(idx as u32, Self::flag_at(&self.resident, idx))?;
        Ok(plan)
    }

    /// Stop/uncommit path: restores the exact fresh source state (address
    /// cleared, invisible, queues drained, flags cleared) so the next
    /// commit starts clean. Idempotent.
    pub fn teardown(&mut self, id: u32) -> Result<(), ScanoutError> {
        let idx = Self::resolve(id)?;
        match self.presenter.sources.get_mut(idx) {
            Some(slot) => *slot = SourceState::new(),
            None => return Err(ScanoutError::Present(PresentError::BadSource)),
        }
        match self.committed.get_mut(idx) {
            Some(slot) => *slot = false,
            None => return Err(ScanoutError::Present(PresentError::BadSource)),
        }
        match self.resident.get_mut(idx) {
            Some(slot) => {
                *slot = false;
                Ok(())
            }
            None => Err(ScanoutError::Present(PresentError::BadSource)),
        }
    }

    /// TDR/reset path (`DxgkDdiResetFromTimeout`, lifecycle
    /// `TdrResetting`): in-flight flips can never complete, so the pending
    /// queue and the completion list are discarded (dropped flips counted
    /// in `dropped_storm`); the latched address, visibility, commit, and
    /// residency flags are preserved — the head keeps scanning the last
    /// latched frame until the rollback blank/teardown runs (see
    /// `GATE5_ROLLBACK.md`: disarm → blank → channel teardown → frees;
    /// the session never frees). Idempotent.
    pub fn tdr_reset(&mut self, id: u32) -> Result<(), ScanoutError> {
        let idx = Self::resolve(id)?;
        match self.presenter.sources.get_mut(idx) {
            Some(s) => {
                s.dropped_storm = s.dropped_storm.saturating_add(s.pending_len as u32);
                s.pending = [None; MAX_PENDING_FLIPS];
                s.pending_len = 0;
                s.completed = [0; MAX_PENDING_FLIPS];
                s.completed_len = 0;
                Ok(())
            }
            None => Err(ScanoutError::Present(PresentError::BadSource)),
        }
    }

    /// Terminal-consistency predicate for the ordering-permutation
    /// property test: visible implies a latched nonzero address (the
    /// original blink rule), and both fixed queues stay within bounds.
    /// Eviction while visible is a legal transient — the head keeps
    /// scanning the last latched frame — so residency is enforced at the
    /// programming points (address/flip/latch), not in this predicate.
    /// Out-of-range ids report false.
    pub fn check_invariants(&self, id: u32) -> bool {
        let idx = match Self::resolve(id) {
            Ok(idx) => idx,
            Err(_) => return false,
        };
        let s = match self.presenter.sources.get(idx) {
            Some(s) => s,
            None => return false,
        };
        if s.visible && s.programmed_address == 0 {
            return false;
        }
        if s.pending_len > MAX_PENDING_FLIPS || s.completed_len > MAX_PENDING_FLIPS {
            return false;
        }
        true
    }
}

// ---------------------------------------------------------------------------
// Scanout power/TDR join (G5-5d)
// ---------------------------------------------------------------------------

/// System sleep kinds sharing the D3 scanout path. All three map device
/// power to D3 through `DxgkDdiSetPowerState`; any deeper firmware
/// differences (re-POST needs, VRAM retention) are UNVERIFIED, so the
/// model pins uniform mechanics for all three (property-tested).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SleepKind {
    D3Hot,
    S3,
    S4,
}

/// Join-level errors. `Scanout`/`Lifecycle` wrap the two machines' own
/// classes; `BudgetExhausted` reports a blown transition allowance AFTER
/// the CPU-local subset ran (mirrors `StopBudget` skip semantics: the KMD
/// skips the remaining GPU steps but keeps the local state);
/// `SessionDirty` fails a precondition before anything mutates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanoutPowerError {
    Scanout(ScanoutError),
    Lifecycle(LifecycleError),
    BudgetExhausted,
    SessionDirty,
}

impl From<ScanoutError> for ScanoutPowerError {
    fn from(err: ScanoutError) -> Self {
        Self::Scanout(err)
    }
}

impl From<LifecycleError> for ScanoutPowerError {
    fn from(err: LifecycleError) -> Self {
        Self::Lifecycle(err)
    }
}

/// Session action a modeset failure requires: nothing before the surface
/// is pinned (but the session must already be unlatched and invisible),
/// full teardown once scanout state may exist.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModesetSessionAction {
    None,
    Teardown,
}

/// Outcome of a fail-mid-modeset join step: what the session did, what the
/// rollback model reports, and what the undo plan cost.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModesetFailOutcome {
    pub action: ModesetSessionAction,
    pub terminal: Terminal,
    pub spent_ms: u64,
    pub gate_returns_deny: bool,
}

/// Mirrored allowance for a full scanout suspend/stop teardown: mask +
/// blank + quiesce + channel teardown + pushbuffer release + the three ISO
/// frees + root caps. Values come from `UndoStep::budget_ms` (rollback
/// per-step bounds) via this `const fn`, so they cannot drift; they are
/// conservative allowances, NOT measured power-transition costs
/// (UNVERIFIED). The property proven is that every transition fits its
/// allowance and fails closed past it.
const fn full_teardown_cost_ms() -> u64 {
    UndoStep::MaskInterrupts.budget_ms()
        + UndoStep::BlankHead.budget_ms()
        + UndoStep::ProveQuiesce.budget_ms()
        + UndoStep::TeardownEvoChannels.budget_ms()
        + UndoStep::ReleasePushBuffers.budget_ms()
        + UndoStep::FreeSurfacePin.budget_ms()
        + UndoStep::FreeNotifierDma.budget_ms()
        + UndoStep::FreeIsoCtxdma.budget_ms()
        + UndoStep::FreeRootCaps.budget_ms()
}

/// Mirrored allowance for TDR reset entry (mask + quiesce before the engine
/// reset; restart re-bringup is budgeted by its own forward path).
const fn tdr_reset_cost_ms() -> u64 {
    UndoStep::MaskInterrupts.budget_ms() + UndoStep::ProveQuiesce.budget_ms()
}

/// Mirrored allowance for TDR restart (symmetric unblank bound; resume is
/// CPU-local).
const fn tdr_restart_cost_ms() -> u64 {
    UndoStep::BlankHead.budget_ms()
}

/// Join of the DDI-order scanout session with adapter power/lifecycle:
/// every power/TDR/stop event drives BOTH the lifecycle machine (the same
/// `power_lifecycle_model::transition` plans the KMD logs) and the
/// per-source session, so no event can strand a "visible" source on dead
/// hardware, queue a flip across a state loss, or spend past its allowance.
/// Lifecycle starts at `RunningD0` (post-StartDevice; pre-start bring-up
/// is out of scope, same as `PresentGate`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanoutPower {
    pub session: ScanoutSession,
    pub lifecycle: LifecycleState,
    remaining_ms: u64,
}

impl ScanoutPower {
    pub const fn new(
        target_id: u32,
        htotal: u32,
        vtotal: u32,
        vactive: u32,
        allowance_ms: u64,
    ) -> Self {
        Self {
            session: ScanoutSession::new(target_id, htotal, vtotal, vactive),
            lifecycle: LifecycleState::RunningD0,
            remaining_ms: allowance_ms,
        }
    }

    /// Fresh join with the default 5 s stop budget (`STOP_BUDGET_MS`).
    pub const fn with_default_budget(
        target_id: u32,
        htotal: u32,
        vtotal: u32,
        vactive: u32,
    ) -> Self {
        Self::new(target_id, htotal, vtotal, vactive, STOP_BUDGET_MS)
    }

    pub const fn remaining_ms(&self) -> u64 {
        self.remaining_ms
    }

    fn spend(&mut self, cost_ms: u64) -> Result<(), ScanoutPowerError> {
        if cost_ms > self.remaining_ms {
            return Err(ScanoutPowerError::BudgetExhausted);
        }
        self.remaining_ms -= cost_ms;
        Ok(())
    }

    fn require_running(&self) -> Result<(), ScanoutPowerError> {
        if self.lifecycle == LifecycleState::RunningD0 {
            Ok(())
        } else {
            Err(ScanoutPowerError::Lifecycle(LifecycleError::BadTransition))
        }
    }

    fn teardown_all(&mut self) -> Result<(), ScanoutPowerError> {
        let mut id = 0u32;
        while (id as usize) < MAX_SOURCES {
            self.session.teardown(id)?;
            id += 1;
        }
        Ok(())
    }

    fn tdr_reset_all(&mut self) -> Result<(), ScanoutPowerError> {
        let mut id = 0u32;
        while (id as usize) < MAX_SOURCES {
            self.session.tdr_reset(id)?;
            id += 1;
        }
        Ok(())
    }

    // -- Gated DDI mirrors: programming entries need RunningD0; blanking,
    // -- residency reports, and teardown work in every lifecycle state.
    pub fn commit(&mut self, id: u32) -> Result<(), ScanoutPowerError> {
        self.require_running()?;
        self.session.commit(id)?;
        Ok(())
    }

    pub fn set_address(
        &mut self,
        id: u32,
        segment: u32,
        address: u64,
    ) -> Result<(), ScanoutPowerError> {
        self.require_running()?;
        self.session.set_address(id, segment, address)?;
        Ok(())
    }

    pub fn queue_flip(
        &mut self,
        id: u32,
        req: FlipRequest,
        plane_count: u32,
    ) -> Result<(), ScanoutPowerError> {
        self.require_running()?;
        self.session.queue_flip(id, req, plane_count)?;
        Ok(())
    }

    pub fn set_visibility(&mut self, id: u32, visible: bool) -> Result<(), ScanoutPowerError> {
        if visible {
            self.require_running()?;
        }
        self.session.set_visibility(id, visible)?;
        Ok(())
    }

    /// Vblank tick: refused outside RunningD0 (no ISR runs while the
    /// adapter sleeps or resets, so no latch, completion, or notify may
    /// be produced there).
    pub fn vblank(&mut self, id: u32) -> Result<PresentPlan, ScanoutPowerError> {
        self.require_running()?;
        Ok(self.session.vblank(id)?)
    }

    pub fn note_resident(&mut self, id: u32, resident: bool) -> Result<(), ScanoutPowerError> {
        self.session.note_resident(id, resident)?;
        Ok(())
    }

    pub fn teardown(&mut self, id: u32) -> Result<(), ScanoutPowerError> {
        self.session.teardown(id)?;
        Ok(())
    }

    /// Sleep to D3/S3/S4 (`DxgkDdiSetPowerState`): lifecycle runs
    /// SetPowerD3 + PowerComplete merged (synchronous DDI, like
    /// `note_power`); the session drains in-flight flips/completions,
    /// drops residency (VRAM must be re-paged on wake), and PRESERVES the
    /// scanout intent (commit, latched address, visibility) for the resume
    /// re-drive. All three sleep kinds share these mechanics.
    pub fn sleep(&mut self, kind: SleepKind) -> Result<(), ScanoutPowerError> {
        let _ = kind;
        let (mid, _) =
            power_lifecycle_model::transition(self.lifecycle, LifecycleEvent::SetPowerD3)?;
        let (to, _) = power_lifecycle_model::transition(mid, LifecycleEvent::PowerComplete)?;
        self.lifecycle = to;
        let mut id = 0u32;
        while (id as usize) < MAX_SOURCES {
            self.session.tdr_reset(id)?;
            self.session.note_resident(id, false)?;
            id += 1;
        }
        self.spend(full_teardown_cost_ms())
    }

    /// Wake to D0: fails closed with `SessionDirty` if anything queued
    /// while asleep (nothing may submit outside RunningD0); otherwise the
    /// lifecycle resumes and the preserved intent waits for re-residency
    /// before any latch (enforced by the session rules). Wake itself
    /// spends nothing: the re-bringup is budgeted by its own forward path.
    pub fn wake(&mut self) -> Result<(), ScanoutPowerError> {
        let mut id = 0u32;
        while (id as usize) < MAX_SOURCES {
            let pending = match self.session.presenter.sources.get(id as usize) {
                Some(s) => s.pending_len,
                None => 0,
            };
            if pending > 0 {
                return Err(ScanoutPowerError::SessionDirty);
            }
            id += 1;
        }
        let (mid, _) =
            power_lifecycle_model::transition(self.lifecycle, LifecycleEvent::SetPowerD0)?;
        let (to, _) = power_lifecycle_model::transition(mid, LifecycleEvent::PowerComplete)?;
        self.lifecycle = to;
        Ok(())
    }

    /// TDR reset entry (`DxgkDdiResetFromTimeout`): lifecycle to
    /// `TdrResetting`; every source drops in-flight flips but keeps its
    /// latched scanout so the head shows the last good frame (never
    /// garbage) until rollback blanks it.
    pub fn reset_from_timeout(&mut self) -> Result<(), ScanoutPowerError> {
        let (to, _) = power_lifecycle_model::transition(self.lifecycle, LifecycleEvent::TdrReset)?;
        self.lifecycle = to;
        self.tdr_reset_all()?;
        self.spend(tdr_reset_cost_ms())
    }

    /// TDR restart (`DxgkDdiRestartFromTimeout`): lifecycle back to
    /// RunningD0; the session tears down explicitly because restart
    /// re-runs the forward sequence from scratch — a stale latch must
    /// never feed the new chain.
    pub fn restart_from_timeout(&mut self) -> Result<(), ScanoutPowerError> {
        let (to, _) =
            power_lifecycle_model::transition(self.lifecycle, LifecycleEvent::TdrRestart)?;
        self.lifecycle = to;
        self.teardown_all()?;
        self.spend(tdr_restart_cost_ms())
    }

    /// `DxgkDdiStopDevice` (synchronous stop + complete merged): lifecycle
    /// to Stopped; every source torn down.
    pub fn stop_device(&mut self) -> Result<(), ScanoutPowerError> {
        let (mid, _) =
            power_lifecycle_model::transition(self.lifecycle, LifecycleEvent::StopDevice)?;
        let (to, _) = power_lifecycle_model::transition(mid, LifecycleEvent::StopComplete)?;
        self.lifecycle = to;
        self.teardown_all()?;
        self.spend(full_teardown_cost_ms())
    }

    /// `DxgkDdiRemoveDevice` / surprise removal: wins from any live state;
    /// the surprise plan has zero GPU steps and the session teardown is
    /// CPU-local, so removal spends nothing.
    pub fn remove_device(&mut self) -> Result<(), ScanoutPowerError> {
        let (to, _) =
            power_lifecycle_model::transition(self.lifecycle, LifecycleEvent::SurpriseRemoval)?;
        self.lifecycle = to;
        self.teardown_all()
    }

    /// Fail-mid-modeset join: the forward sequence failed AT `failed`
    /// (prefix below it completed). Runs the rollback model's own undo
    /// planner + clean simulator (single source of truth for order,
    /// budget, terminal, and gate state) and applies the session-side
    /// requirement: nothing when the surface was never pinned (but the
    /// session must already be unlatched, invisible, and queue-free or
    /// `SessionDirty` fails before anything mutates), full teardown once
    /// scanout state may exist. The local session action always runs;
    /// `BudgetExhausted` then tells the KMD to skip the remaining GPU
    /// undo steps. BasicDisplay-safe = session unlatched+invisible (or
    /// fresh) with a Clean terminal and the gate back to DENY.
    pub fn fail_modeset_at(
        &mut self,
        failed: ForwardStep,
        id: u32,
    ) -> Result<ModesetFailOutcome, ScanoutPowerError> {
        let idx = failed.index();
        let prefix: u16 = if idx == 0 { 0 } else { (1u16 << idx) - 1 };
        self.fail_modeset_with_mask(prefix, failed, id)
    }

    /// Mask-explicit variant for producers whose completed prefix is not
    /// a contiguous `ForwardStep` prefix (the e2e ladder's mask omits the
    /// `SinkPowerD0` bit its AUX probe never sets). The rollback side is
    /// delegated unchanged (`simulate_rollback` + `plan_budget_ms` on the
    /// caller's exact mask); the session action keys on the
    /// `AllocIsoResources` bit: unpinned masks need an already-clean
    /// session, pinned masks tear down.
    pub fn fail_modeset_with_mask(
        &mut self,
        completed_mask: u16,
        failed: ForwardStep,
        id: u32,
    ) -> Result<ModesetFailOutcome, ScanoutPowerError> {
        let _ = failed;
        let report = simulate_rollback(completed_mask, None, &RollbackConfig::clean());
        let spent = plan_budget_ms(&report.plan);
        let outcome = |action| ModesetFailOutcome {
            action,
            terminal: report.terminal,
            spent_ms: spent,
            gate_returns_deny: report.gate_returns_deny,
        };
        if completed_mask & ForwardStep::AllocIsoResources.bit() == 0 {
            let src_idx = if id == D3DDDI_ID_ALL { 0 } else { id as usize };
            let clean = match self.session.presenter.sources.get(src_idx) {
                Some(s) => {
                    s.programmed_address == 0
                        && !s.visible
                        && s.pending_len == 0
                        && s.completed_len == 0
                }
                None => false,
            };
            if !clean {
                return Err(ScanoutPowerError::SessionDirty);
            }
            self.spend(spent)?;
            Ok(outcome(ModesetSessionAction::None))
        } else {
            self.session.teardown(id)?;
            self.spend(spent)?;
            Ok(outcome(ModesetSessionAction::Teardown))
        }
    }
}

#[cfg(test)]
#[path = "present_model/tests.rs"]
mod tests;
