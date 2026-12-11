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

#[cfg(test)]
#[path = "present_model/tests.rs"]
mod tests;
