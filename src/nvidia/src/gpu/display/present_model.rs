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
        let mut plan = PresentPlan::empty();
        // Advance first so every enabled tick notifies exactly once.
        self.tick = self.tick.saturating_add(1);
        self.vblank = self.vblank.wrapping_add(1);
        let target = self.target_id;
        let enabled = self.vsync_enabled;
        let s = self.source_mut(id)?;
        // Retire at most one flip per vblank (interlock).
        if s.pending_len > 0 {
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

#[cfg(test)]
#[path = "present_model/tests.rs"]
mod tests;
