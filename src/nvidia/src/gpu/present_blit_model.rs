//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` present-blit path (gate 6):
//! how a WARP/CPU-rendered system-memory desktop reaches the VRAM scanout
//! surface.
//!
//! Zero MMIO/I/O, zero heap, zero unchecked indexing. Two transport paths:
//!
//! - (a) BAR1/aperture CPU write-combine copy: the CPU streams the dirty
//!   pixels through the write-combining BAR1 mapping straight into VRAM.
//!   Lowest latency, no engine involved; bounded by BAR1 WC write bandwidth.
//! - (b) Copy-Engine DMA paging copy: the existing `engine_push_model` CE
//!   emitter plus the `vidmm_model` paging plan move the pixels; the copy
//!   completes under a fence and the flip is gated on that fence.
//!
//! Around both paths the module owns: dirty-rect tracking with bounded
//! coalescing, fence ordering vs flip (a flip names only a fully-copied
//! frame), linear <-> block-linear tiling math for scanouts that need it,
//! a throughput/latency budget check for 1080p60, partial-update merging,
//! and fail-closed failure/TDR behaviour (never present a half-copied
//! frame; exact rollback = keep the old frame, fail the fence).
//!
//! Clean-room open-source provenance (read-only):
//! - `open-gpu-kernel-modules/.../clc6b5.h` (CE copy methods, consumed via
//!   `engine_push_model` / `vidmm_model::CopyEngineDmaDesc::to_clc6b5_methods`).
//! - `open-gpu-kernel-modules/.../nvkms-evo4.c:1757-1787` + `evo_window.rs`
//!   `BlockLinear { log2_gob_height, pitch_blocks }` (block-linear surface
//!   descriptor fields only; the GOB swizzle below is UNVERIFIED against
//!   stock layout beyond bijectivity, proven by round-trip property tests).
//! - `linux-nouveau` GOB geometry (64-byte wide rows; height in rows from
//!   `log2_gob_height`): the swizzle is the standard Ampere 32bpp GOB
//!   packing restated from the descriptor fields, not a nouveau copy.
//!
//! Anything beyond the shapes above — live BAR1 WC store throughput, CE
//! engine scheduling weight, wall-clock TDR timeouts — is explicitly
//! UNVERIFIED and stays in the sim oracle.

#[cfg(test)]
mod tests;

use super::submit_model::{fence_lt, FenceWidth};
use super::vidmm_model::{CeAddrType, CePhysTarget, CopyEngineDmaDesc};

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// Maximum dirty rects per frame the coalescer tracks (bounded, no heap).
pub const MAX_DIRTY_RECTS: usize = 16;
/// Maximum blit ops per plan (one per coalesced rect, plus fence bookkeeping
/// headroom for the CE path's semaphore tail).
pub const MAX_BLIT_OPS: usize = MAX_DIRTY_RECTS + 2;

/// A blit surface: WARP-rendered sysmem source or VRAM scanout destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlitSurface {
    pub width_px: u32,
    pub height_px: u32,
    /// Linear row stride in bytes (pitch-linear surfaces).
    pub pitch_bytes: u32,
    /// Bytes per pixel; the model supports 1/2/4 (XRGB8888 = 4).
    pub bytes_per_pixel: u32,
}

impl BlitSurface {
    pub const fn row_bytes(self) -> Option<u64> {
        match (self.width_px as u64).checked_mul(self.bytes_per_pixel as u64) {
            Some(v) => Some(v),
            None => None,
        }
    }

    pub const fn frame_bytes(self) -> Option<u64> {
        match (self.pitch_bytes as u64).checked_mul(self.height_px as u64) {
            Some(v) => Some(v),
            None => None,
        }
    }
}

/// A dirty rectangle in pixels, half-open `[x, x+w) x [y, y+h)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DirtyRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl DirtyRect {
    pub const fn is_empty(self) -> bool {
        self.w == 0 || self.h == 0
    }

    /// Intersection with the surface bounds; `None` when fully outside.
    pub const fn clamp(self, bounds_w: u32, bounds_h: u32) -> Option<Self> {
        let x1 = if self.x > bounds_w { bounds_w } else { self.x };
        let y1 = if self.y > bounds_h { bounds_h } else { self.y };
        let x2 = self.x.saturating_add(self.w);
        let x2 = if x2 > bounds_w { bounds_w } else { x2 };
        let y2 = self.y.saturating_add(self.h);
        let y2 = if y2 > bounds_h { bounds_h } else { y2 };
        if x2 <= x1 || y2 <= y1 {
            return None;
        }
        Some(Self {
            x: x1,
            y: y1,
            w: x2 - x1,
            h: y2 - y1,
        })
    }

    const fn overlaps_or_touches(self, o: Self) -> bool {
        self.x <= o.x.saturating_add(o.w)
            && o.x <= self.x.saturating_add(self.w)
            && self.y <= o.y.saturating_add(o.h)
            && o.y <= self.y.saturating_add(self.h)
    }

    fn union(self, o: Self) -> Self {
        let x1 = if self.x < o.x { self.x } else { o.x };
        let y1 = if self.y < o.y { self.y } else { o.y };
        let x2 = self.x.saturating_add(self.w).max(o.x.saturating_add(o.w));
        let y2 = self.y.saturating_add(self.h).max(o.y.saturating_add(o.h));
        Self {
            x: x1,
            y: y1,
            w: x2.saturating_sub(x1),
            h: y2.saturating_sub(y1),
        }
    }
}

/// Coalesce dirty rects into a bounded set: clamp to the surface, drop
/// empties, greedily merge overlapping or edge-adjacent rects (bounding
/// box). Merging may enlarge coverage beyond the dirty set; that is only
/// correct under the conservative-dirty-tracking contract: the input must
/// be a SUPERSET of the frame's changed pixels (unmarked pixels are
/// identical in the source surface and the currently scanned-out frame),
/// which a persistent WARP back-buffer upholds. Deterministic in input
/// order; fails closed with `TooManyRects` when even full merging cannot
/// fit `MAX_DIRTY_RECTS` (the caller then falls back to one fullscreen
/// rect — an explicit, auditable step, never silent overrun).
pub fn coalesce_dirty_rects(
    rects: &[DirtyRect],
    bounds_w: u32,
    bounds_h: u32,
    out: &mut [DirtyRect; MAX_DIRTY_RECTS],
) -> Result<usize, BlitError> {
    let mut n = 0usize;
    let mut i = 0usize;
    while i < rects.len() {
        let r = match rects.get(i) {
            Some(r) => *r,
            None => break,
        };
        i += 1;
        let r = match r.clamp(bounds_w, bounds_h) {
            Some(r) => r,
            None => continue,
        };
        if r.is_empty() {
            continue;
        }
        // Merge into the first overlapping/touching slot; else append.
        let mut j = 0usize;
        let mut merged = false;
        while j < n {
            let slot = match out.get(j) {
                Some(s) => *s,
                None => break,
            };
            if slot.overlaps_or_touches(r) {
                let u = slot.union(r);
                match out.get_mut(j) {
                    Some(s) => *s = u,
                    None => return Err(BlitError::TooManyRects),
                }
                merged = true;
                break;
            }
            j += 1;
        }
        if !merged {
            let slot = out.get_mut(n).ok_or(BlitError::TooManyRects)?;
            *slot = r;
            n += 1;
        }
    }
    Ok(n)
}

// ---------------------------------------------------------------------------
// Tiling
// ---------------------------------------------------------------------------

/// Scanout tiling for the blit destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanTiling {
    PitchLinear,
    /// Block-linear: `pitch_blocks` 64-byte blocks per row,
    /// `log2_gob_height` rows per GOB stack (GOB = 64 B x 8 rows at 32bpp).
    BlockLinear {
        pitch_blocks: u16,
        log2_gob_height: u8,
    },
}

impl ScanTiling {
    /// GOB stack height in rows: `8 << (log2 - 3)` for `log2 >= 3`, where
    /// `log2 = 3` is one GOB (8 rows). Values below 3 are rejected by the
    /// offset math (fail closed: not a stock geometry).
    const fn gob_rows(self) -> Option<u32> {
        match self {
            Self::PitchLinear => Some(1),
            Self::BlockLinear {
                log2_gob_height, ..
            } => {
                if log2_gob_height < 3 || log2_gob_height > 8 {
                    return None;
                }
                Some(8u32 << (log2_gob_height - 3))
            }
        }
    }
}

/// Byte offset of pixel `(x, y)` in a tiled surface: linear pitch for
/// `PitchLinear`, GOB swizzle for `BlockLinear`. The swizzle packs 32bpp
/// pixels into 64-byte-wide, `gob_rows`-tall tiles in row-major tile order;
/// it is bijective over the surface (proven by round-trip property tests)
/// but its exact stock-silicon layout match is UNVERIFIED.
pub fn tiled_offset(
    tiling: ScanTiling,
    pitch: u64,
    bpp: u64,
    x: u64,
    y: u64,
) -> Result<u64, BlitError> {
    if bpp == 0 || bpp > 4 {
        return Err(BlitError::InvalidGeometry);
    }
    match tiling {
        ScanTiling::PitchLinear => {
            if pitch == 0 {
                return Err(BlitError::InvalidGeometry);
            }
            x.checked_mul(bpp)
                .and_then(|o| o.checked_add(y.checked_mul(pitch)?))
                .ok_or(BlitError::Overflow)
        }
        ScanTiling::BlockLinear {
            pitch_blocks,
            log2_gob_height,
        } => {
            if pitch_blocks == 0 {
                return Err(BlitError::InvalidGeometry);
            }
            let h = ScanTiling::BlockLinear {
                pitch_blocks,
                log2_gob_height,
            }
            .gob_rows()
            .ok_or(BlitError::InvalidGeometry)? as u64;
            let gob_w_bytes = 64u64;
            let x_gob = x
                .checked_mul(bpp)
                .and_then(|o| o.checked_div(gob_w_bytes))
                .ok_or(BlitError::InvalidGeometry)?;
            let x_in_gob = x
                .checked_mul(bpp)
                .and_then(|o| o.checked_rem(gob_w_bytes))
                .ok_or(BlitError::InvalidGeometry)?;
            let y_gob = y.checked_div(h).ok_or(BlitError::InvalidGeometry)?;
            let y_in_gob = y.checked_rem(h).ok_or(BlitError::InvalidGeometry)?;
            let tile_stride = gob_w_bytes.checked_mul(h).ok_or(BlitError::Overflow)?;
            let tiles_per_row = pitch_blocks as u64;
            y_gob
                .checked_mul(tiles_per_row)
                .and_then(|t| t.checked_add(x_gob))
                .and_then(|t| t.checked_mul(tile_stride))
                .and_then(|t| t.checked_add(y_in_gob.checked_mul(gob_w_bytes)?))
                .and_then(|t| t.checked_add(x_in_gob))
                .ok_or(BlitError::Overflow)
        }
    }
}

// ---------------------------------------------------------------------------
// Paths and budgets
// ---------------------------------------------------------------------------

/// Copy transport selected for one blit plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlitPath {
    /// CPU streaming stores through the write-combining BAR1 mapping.
    CpuWriteCombine,
    /// Copy-Engine DMA via the existing CE emitter + paging plan.
    CopyEngineDma,
}

/// Sustained-bandwidth budget. All rates are caller-supplied estimates for
/// the link in use; the 1080p60 defaults are UNVERIFIED stock numbers,
/// documented here so a KMD integrator replaces them with measured values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlitBudget {
    /// BAR1 write-combining streaming-store throughput, bytes/sec.
    pub bar1_wc_write_bw_bps: u64,
    /// Copy-engine DMA throughput, bytes/sec.
    pub ce_copy_bw_bps: u64,
    /// Frame time budget, microseconds (16666 for 60 Hz).
    pub frame_budget_us: u32,
    /// CPU path cap in bytes: larger blits always take the CE even when the
    /// WC budget would fit, to keep the CPU free for the compositor.
    /// UNVERIFIED tuning knob — measure per platform.
    pub cpu_max_bytes: u64,
}

impl BlitBudget {
    /// 1080p60 defaults: BAR1 WC ~2 GiB/s, CE ~80 GiB/s class link,
    /// 16666 us frame, CPU cap 256 KiB. UNVERIFIED estimates — replace with
    /// measured values.
    pub const fn default_1080p60() -> Self {
        Self {
            bar1_wc_write_bw_bps: 2 * 1024 * 1024 * 1024,
            ce_copy_bw_bps: 80 * 1024 * 1024 * 1024,
            frame_budget_us: 16666,
            cpu_max_bytes: 256 * 1024,
        }
    }

    /// Microseconds a `bytes`-byte copy costs at `bw_bps` (ceil).
    pub fn transfer_us(bytes: u64, bw_bps: u64) -> Option<u64> {
        if bw_bps == 0 {
            return None;
        }
        let num = bytes.checked_mul(1_000_000)?;
        Some(num.saturating_add(bw_bps - 1) / bw_bps)
    }

    /// Whether `bytes` fits the frame budget on the given path.
    pub fn fits(&self, bytes: u64, path: BlitPath) -> bool {
        let bw = match path {
            BlitPath::CpuWriteCombine => self.bar1_wc_write_bw_bps,
            BlitPath::CopyEngineDma => self.ce_copy_bw_bps,
        };
        match Self::transfer_us(bytes, bw) {
            Some(us) => us <= self.frame_budget_us as u64,
            None => false,
        }
    }
}

/// Bytes covered by coalesced rects at `bpp` (checked).
pub fn bytes_for_rects(rects: &[DirtyRect], bpp: u32) -> Option<u64> {
    let mut total = 0u64;
    let mut i = 0usize;
    while i < rects.len() {
        let r = *rects.get(i)?;
        let row = (r.w as u64).checked_mul(bpp as u64)?;
        let area = row.checked_mul(r.h as u64)?;
        total = total.checked_add(area)?;
        i += 1;
    }
    Some(total)
}

/// Path selection: CPU write-combine when the dirty bytes fit both the WC
/// frame budget and the CPU cap (lowest latency, no engine round-trip,
/// CPU left free); otherwise Copy-Engine DMA (throughput). Deterministic;
/// the caller may force CE by passing `force_ce = true` (recorded in the
/// plan for audit).
pub fn choose_blit_path(bytes: u64, budget: &BlitBudget, force_ce: bool) -> BlitPath {
    if force_ce {
        return BlitPath::CopyEngineDma;
    }
    if bytes <= budget.cpu_max_bytes && budget.fits(bytes, BlitPath::CpuWriteCombine) {
        BlitPath::CpuWriteCombine
    } else {
        BlitPath::CopyEngineDma
    }
}

// ---------------------------------------------------------------------------
// Plan, fences, failure
// ---------------------------------------------------------------------------

/// One blit operation per coalesced rect. Row expansion happens at lowering
/// time (the KMD/simulator iterates rows with the recorded pitches), so one
/// op covers a rect of any height without bounding rows by `MAX_BLIT_OPS`.
/// CPU copies name VA spans (the caller performs streaming stores through
/// the BAR1 mapping, striding in software); CE copies name physical bases
/// (lowered to one 1D descriptor per row by the existing emitter).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlitOp {
    CpuWcCopy {
        rect: DirtyRect,
        /// Source offset of the rect origin in the linear source surface.
        src_off: u64,
        /// Destination VA of the rect origin in the mapped scanout
        /// (linear destinations only).
        dst_va: u64,
        src_pitch: u64,
        dst_pitch: u64,
        /// Streaming-store unit the KMD must use (64 or 128).
        streaming_unit: u8,
    },
    CeDmaCopy {
        rect: DirtyRect,
        /// Surface-base physical addresses (rect origins resolve per row).
        src_pa: u64,
        dst_pa: u64,
        src_pitch: u64,
        /// Destination pitch units: bytes for linear, 64-byte blocks for
        /// block-linear (matches `ScanTiling`).
        dst_pitch_units: u64,
        tiling: ScanTiling,
        /// Coherency of each endpoint (drives the aperture/PCF the KMD
        /// programs: cached+snooped sysmem needs the D1 treatment).
        src_coherent: bool,
        dst_coherent: bool,
    },
    /// Fence the copy signals; the flip gate opens only after it retires.
    FenceSignal { fence_id: u64 },
}

impl BlitOp {
    /// Physical CE descriptors for one row of a `CeDmaCopy` op, written
    /// into the caller-provided `out` slice (returns the count). A linear
    /// row is one span; a block-linear row splits into one descriptor per
    /// 64-byte tile chunk, since tiles are not contiguous in memory.
    /// Rows are 0-based within the rect; out-of-range rows and non-CE ops
    /// yield zero descriptors. Fails closed with `DescBufferTooSmall` when
    /// `out` cannot hold the row's chunks (checked before writing any).
    /// `class_id` is the arch engine class (e.g. Ampere `0xC6B5`); `bpp`
    /// comes from the plan (one surface pair per plan).
    pub fn ce_row_descs(
        self,
        class_id: u32,
        bpp: u32,
        row: u32,
        out: &mut [CopyEngineDmaDesc],
    ) -> Result<usize, BlitError> {
        let (rect, src_pa, dst_pa, src_pitch, dst_pitch_units, tiling) = match self {
            Self::CeDmaCopy {
                rect,
                src_pa,
                dst_pa,
                src_pitch,
                dst_pitch_units,
                tiling,
                ..
            } => (rect, src_pa, dst_pa, src_pitch, dst_pitch_units, tiling),
            _ => return Ok(0),
        };
        if bpp == 0 || bpp > 4 || row >= rect.h {
            return Ok(0);
        }
        let bpp64 = bpp as u64;
        // Count chunks first so a short buffer fails before any write.
        // A linear row is one span; a block-linear row splits at 64-byte
        // tile boundaries (bpp divides 64, so chunks hold whole pixels).
        let mut tmp = 0u32;
        let mut need = 0usize;
        while tmp < rect.w {
            let step = match tiling {
                ScanTiling::PitchLinear => rect.w - tmp,
                ScanTiling::BlockLinear { .. } => {
                    let bx = (rect.x as u64 + tmp as u64)
                        .checked_mul(bpp64)
                        .ok_or(BlitError::Overflow)?;
                    let end_bx = (rect.x as u64 + rect.w as u64)
                        .checked_mul(bpp64)
                        .ok_or(BlitError::Overflow)?;
                    let chunk_end =
                        end_bx.min(bx.checked_add(64 - bx % 64).ok_or(BlitError::Overflow)?);
                    (chunk_end.checked_sub(bx).ok_or(BlitError::Overflow)? / bpp64) as u32
                }
            };
            if step == 0 {
                return Err(BlitError::Overflow);
            }
            tmp += step;
            need += 1;
        }
        if out.len() < need {
            return Err(BlitError::DescBufferTooSmall);
        }
        let mut n = 0usize;
        let mut emit = |dx: u32, dst_bx: u64, npix: u32| -> Result<(), BlitError> {
            let npix64 = npix as u64;
            let src_row_pa = src_pa
                .checked_add(
                    (rect.y as u64)
                        .checked_mul(src_pitch)
                        .ok_or(BlitError::Overflow)?,
                )
                .ok_or(BlitError::Overflow)?
                .checked_add(
                    (rect.x as u64)
                        .checked_mul(bpp64)
                        .ok_or(BlitError::Overflow)?,
                )
                .ok_or(BlitError::Overflow)?
                .checked_add(
                    (row as u64)
                        .checked_mul(src_pitch)
                        .ok_or(BlitError::Overflow)?,
                )
                .ok_or(BlitError::Overflow)?
                .checked_add((dx as u64).checked_mul(bpp64).ok_or(BlitError::Overflow)?)
                .ok_or(BlitError::Overflow)?;
            let dst_row_pa = match tiling {
                ScanTiling::PitchLinear => dst_pa
                    .checked_add(
                        (rect.y as u64)
                            .checked_mul(dst_pitch_units)
                            .ok_or(BlitError::Overflow)?,
                    )
                    .ok_or(BlitError::Overflow)?
                    .checked_add(
                        (rect.x as u64)
                            .checked_mul(bpp64)
                            .ok_or(BlitError::Overflow)?,
                    )
                    .ok_or(BlitError::Overflow)?
                    .checked_add(
                        (row as u64)
                            .checked_mul(dst_pitch_units)
                            .ok_or(BlitError::Overflow)?,
                    )
                    .ok_or(BlitError::Overflow)?,
                ScanTiling::BlockLinear { .. } => {
                    dst_pa.checked_add(dst_bx).ok_or(BlitError::Overflow)?
                }
            };
            let row_len = npix64.checked_mul(bpp64).ok_or(BlitError::Overflow)?;
            let slot = out.get_mut(n).ok_or(BlitError::DescBufferTooSmall)?;
            *slot = CopyEngineDmaDesc {
                class_id,
                src_addr: src_row_pa,
                src_type: CeAddrType::Physical,
                // WARP/system-memory source: the CE must address coherent
                // sysmem (`NVC6B5_SET_SRC_PHYS_MODE = 1`); the sim and the HW
                // both default an unset mode to LocalFb/VRAM (`0`), which
                // would alias a sysmem PA into VRAM.
                src_phys_target: Some(CePhysTarget::CoherentSysmem),
                dst_addr: dst_row_pa,
                dst_type: CeAddrType::Physical,
                dst_phys_target: None,
                size_bytes: row_len,
                fill_pattern: None,
                flush_sysmem: true,
            };
            n += 1;
            Ok(())
        };
        let mut dx = 0u32;
        while dx < rect.w {
            let (npix, dst_bx) = match tiling {
                ScanTiling::PitchLinear => (rect.w - dx, 0u64),
                ScanTiling::BlockLinear { .. } => {
                    let bx = (rect.x as u64 + dx as u64)
                        .checked_mul(bpp64)
                        .ok_or(BlitError::Overflow)?;
                    let end_bx = (rect.x as u64 + rect.w as u64)
                        .checked_mul(bpp64)
                        .ok_or(BlitError::Overflow)?;
                    let chunk_end =
                        end_bx.min(bx.checked_add(64 - bx % 64).ok_or(BlitError::Overflow)?);
                    let np = chunk_end.checked_sub(bx).ok_or(BlitError::Overflow)? / bpp64;
                    let off = tiled_offset(
                        tiling,
                        dst_pitch_units,
                        bpp64,
                        rect.x as u64 + dx as u64,
                        rect.y as u64 + row as u64,
                    )
                    .map_err(|_| BlitError::InvalidGeometry)?;
                    (np as u32, off)
                }
            };
            if npix == 0 {
                return Err(BlitError::Overflow);
            }
            emit(dx, dst_bx, npix)?;
            dx += npix;
        }
        Ok(n)
    }
}

/// Monotonic blit fence timeline (wrap-safe via `fence_lt`, 64-bit).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlitFenceState {
    pub last_submitted: u64,
    pub last_completed: u64,
    pub has_submitted: bool,
    pub has_completed: bool,
}

impl BlitFenceState {
    pub const fn empty() -> Self {
        Self {
            last_submitted: 0,
            last_completed: 0,
            has_submitted: false,
            has_completed: false,
        }
    }

    /// Record a submission; rejects fence-id reuse/reorder fail-closed.
    /// Every `u64` value is a legal id — including 0, which real timelines
    /// reach on wrap — so only ordering, never zero-ness, fails here.
    pub fn note_submitted(&mut self, fence_id: u64) -> Result<(), BlitError> {
        if self.has_submitted && !fence_lt(FenceWidth::Bits64, self.last_submitted, fence_id) {
            return Err(BlitError::FenceNotMonotonic);
        }
        self.last_submitted = fence_id;
        self.has_submitted = true;
        Ok(())
    }

    /// Record engine completion of `fence_id` (idempotent, monotonic).
    pub fn note_completed(&mut self, fence_id: u64) -> Result<(), BlitError> {
        if !self.has_submitted {
            return Err(BlitError::FenceNotMonotonic);
        }
        if !self.has_completed || fence_lt(FenceWidth::Bits64, self.last_completed, fence_id) {
            self.last_completed = fence_id;
            self.has_completed = true;
        }
        Ok(())
    }

    /// The flip for `copy_fence` may latch only after that fence retired
    /// (wrap-safe: retired means `last_completed` is at-or-past the fence
    /// in submission order). Until then the compositor must keep presenting
    /// the previous frame.
    pub const fn flip_allowed(&self, copy_fence: u64) -> bool {
        if !self.has_submitted || !self.has_completed {
            return false;
        }
        !fence_lt(FenceWidth::Bits64, self.last_completed, copy_fence)
    }
}

/// Ordered blit plan: per-rect copies in surface order, then one fence.
/// The flip for `fence_id` may latch only after that fence retires — never
/// a half-copied frame.
pub struct BlitPlan {
    pub ops: [BlitOp; MAX_BLIT_OPS],
    pub len: usize,
    pub path: BlitPath,
    pub fence_id: u64,
    pub force_ce: bool,
    pub bytes_per_pixel: u32,
}

impl BlitPlan {
    pub const fn empty() -> Self {
        Self {
            ops: [BlitOp::FenceSignal { fence_id: 0 }; MAX_BLIT_OPS],
            len: 0,
            path: BlitPath::CpuWriteCombine,
            fence_id: 0,
            force_ce: false,
            bytes_per_pixel: 4,
        }
    }

    fn push(&mut self, op: BlitOp) -> Result<(), BlitError> {
        let slot = self.ops.get_mut(self.len).ok_or(BlitError::TooManyRects)?;
        *slot = op;
        self.len += 1;
        Ok(())
    }

    pub fn ops_slice(&self) -> &[BlitOp] {
        self.ops.get(..self.len).unwrap_or(&[])
    }
}

/// Copy endpoints backing one plan: sysmem source VA/PA plus the mapped
/// scanout VA and its VRAM physical base.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlitEndpoints {
    pub src_sysmem_va: u64,
    pub src_sysmem_pa: u64,
    pub dst_scanout_va: u64,
    pub dst_scanout_pa: u64,
}

/// Build the blit plan: coalesce `dirty` against the surface, pick the path
/// from the byte count (block-linear destinations always take the CE), and
/// emit one op per rect plus the closing fence. Source is always linear
/// pitch; the destination follows `dst_tiling`/`dst_pitch`. Fails closed on
/// geometry, overflow, budget, or rect-capacity errors before emitting
/// anything; a zero fence id is rejected (the KMD must name a real fence).
#[allow(clippy::too_many_arguments)]
pub fn plan_blit(
    src: &BlitSurface,
    dst_tiling: ScanTiling,
    dst_pitch: u64,
    endpoints: &BlitEndpoints,
    dirty: &[DirtyRect],
    budget: &BlitBudget,
    force_ce: bool,
    fence_id: u64,
    out: &mut BlitPlan,
) -> Result<(), BlitError> {
    if src.bytes_per_pixel == 0
        || src.bytes_per_pixel > 4
        || src.pitch_bytes == 0
        || src.width_px == 0
        || src.height_px == 0
    {
        return Err(BlitError::InvalidGeometry);
    }
    if fence_id == 0 {
        return Err(BlitError::InvalidFence);
    }
    let mut rects = [DirtyRect {
        x: 0,
        y: 0,
        w: 0,
        h: 0,
    }; MAX_DIRTY_RECTS];
    let n = coalesce_dirty_rects(dirty, src.width_px, src.height_px, &mut rects)?;
    if n == 0 {
        return Err(BlitError::NothingToDo);
    }
    let bytes = bytes_for_rects(rects.get(..n).unwrap_or(&[]), src.bytes_per_pixel)
        .ok_or(BlitError::Overflow)?;
    let needs_tiling = !matches!(dst_tiling, ScanTiling::PitchLinear);
    let path = if needs_tiling || force_ce {
        BlitPath::CopyEngineDma
    } else {
        choose_blit_path(bytes, budget, false)
    };
    if !budget.fits(bytes, path) {
        return Err(BlitError::BudgetExceeded);
    }
    *out = BlitPlan::empty();
    out.path = path;
    out.fence_id = fence_id;
    out.force_ce = force_ce;
    out.bytes_per_pixel = src.bytes_per_pixel;
    let mut i = 0usize;
    while i < n {
        let r = match rects.get(i) {
            Some(r) => *r,
            None => break,
        };
        i += 1;
        // Source is linear pitch.
        let src_off = (r.y as u64)
            .checked_mul(src.pitch_bytes as u64)
            .and_then(|o| o.checked_add((r.x as u64).checked_mul(src.bytes_per_pixel as u64)?))
            .ok_or(BlitError::Overflow)?;
        match path {
            BlitPath::CpuWriteCombine => {
                // CPU executors stride both sides in software, so one op
                // covers a rect of any height. CPU requires a linear
                // destination (a WC stream cannot practically emit tiled
                // layouts); block-linear always takes the CE path instead.
                if !matches!(dst_tiling, ScanTiling::PitchLinear) {
                    return Err(BlitError::CpuTilingUnsupported);
                }
                let dst_va = endpoints
                    .dst_scanout_va
                    .checked_add(tiled_offset(
                        dst_tiling,
                        dst_pitch,
                        src.bytes_per_pixel as u64,
                        r.x as u64,
                        r.y as u64,
                    )?)
                    .ok_or(BlitError::Overflow)?;
                out.push(BlitOp::CpuWcCopy {
                    rect: r,
                    src_off,
                    dst_va,
                    src_pitch: src.pitch_bytes as u64,
                    dst_pitch,
                    streaming_unit: 64,
                })?;
            }
            BlitPath::CopyEngineDma => {
                out.push(BlitOp::CeDmaCopy {
                    rect: r,
                    src_pa: endpoints.src_sysmem_pa,
                    dst_pa: endpoints.dst_scanout_pa,
                    src_pitch: src.pitch_bytes as u64,
                    dst_pitch_units: dst_pitch,
                    tiling: dst_tiling,
                    src_coherent: true,
                    dst_coherent: false,
                })?;
            }
        }
    }
    out.push(BlitOp::FenceSignal { fence_id })?;
    Ok(())
}

/// Recovery for a failed blit op: the fence fails, the old frame stays, and
/// the flip gate stays closed. There is deliberately no partial state to
/// roll back — copies never latch until the fence retires, so a mid-plan
/// failure cannot have presented a half-copied frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlitRecovery {
    pub failed_fence: u64,
    pub failed_op_index: usize,
    pub keep_old_frame: bool,
}

pub const fn rollback_blit(plan: &BlitPlan, failed_op_index: usize) -> BlitRecovery {
    BlitRecovery {
        failed_fence: plan.fence_id,
        failed_op_index,
        keep_old_frame: true,
    }
}

/// Hang detector: ticks since submit without completion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlitProgress {
    pub submitted_tick: u64,
    pub last_seen_completed: u64,
}

pub const fn check_blit_hang(
    progress: BlitProgress,
    state: &BlitFenceState,
    now_tick: u64,
    timeout_ticks: u64,
) -> Result<(), BlitError> {
    if state.last_completed != progress.last_seen_completed {
        return Ok(());
    }
    match now_tick.checked_sub(progress.submitted_tick) {
        Some(elapsed) if elapsed >= timeout_ticks => Err(BlitError::TdrHung),
        _ => Ok(()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlitError {
    InvalidGeometry,
    CpuTilingUnsupported,
    InvalidFence,
    DescBufferTooSmall,
    FenceNotMonotonic,
    NothingToDo,
    TooManyRects,
    RectOutOfBounds,
    BudgetExceeded,
    Overflow,
    CopyFailed,
    TdrHung,
}

// ---------------------------------------------------------------------------
// CE-side write-path comparison and fence-gated sequence
// ---------------------------------------------------------------------------

/// Sentinel for an unusable bandwidth estimate (zero rate).
pub const WRITE_PATH_ESTIMATE_UNKNOWN: u64 = u64::MAX;

/// One transport estimate for the same byte count. `transfer_us` is a
/// pure arithmetic estimate from caller-supplied bandwidth; it is not a
/// measured stock number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WritePathEstimate {
    pub path: BlitPath,
    pub transfer_us: u64,
    pub fits_budget: bool,
}

/// Estimate both transports for `bytes` under `budget`. The rates are
/// caller-supplied estimates (the 1080p60 defaults are documented as
/// UNVERIFIED in `BlitBudget`); this function invents no hardware number.
pub fn estimate_write_paths(bytes: u64, budget: &BlitBudget) -> [WritePathEstimate; 2] {
    [
        WritePathEstimate {
            path: BlitPath::CpuWriteCombine,
            transfer_us: BlitBudget::transfer_us(bytes, budget.bar1_wc_write_bw_bps)
                .unwrap_or(WRITE_PATH_ESTIMATE_UNKNOWN),
            fits_budget: budget.fits(bytes, BlitPath::CpuWriteCombine),
        },
        WritePathEstimate {
            path: BlitPath::CopyEngineDma,
            transfer_us: BlitBudget::transfer_us(bytes, budget.ce_copy_bw_bps)
                .unwrap_or(WRITE_PATH_ESTIMATE_UNKNOWN),
            fits_budget: budget.fits(bytes, BlitPath::CopyEngineDma),
        },
    ]
}

/// Ordered write step for the fence-gated sequence. The contract is
/// copy ops -> dirty flush -> fence submit -> fence retire -> flip
/// program; only the last step may release a flip to the presenter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteStep {
    Copy,
    DirtyFlush,
    FenceSubmit,
    FenceRetire,
    FlipProgram,
}

/// State of one surface-write sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteSequenceState {
    Copying,
    DirtyFlushed,
    FencePending,
    FenceRetired,
    FlipProgrammed,
    Failed(WriteStep),
}

/// Fail-closed sequence errors; no path returns an "allowed" signal
/// after a step failure.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteSequenceError {
    NoCopies,
    InvalidFence,
    CopiesIncomplete,
    DirtyNotFlushed,
    FenceNotSubmitted,
    FlipBeforeFence,
    WrongStep,
    Failed(WriteStep),
}

/// Pure fence-gated order for one `BlitPlan`: all copy ops complete, the
/// dirty flush commits, the fence is submitted and retired, and only then
/// may the flip be programmed. The presenter caller must gate its
/// `submit_present` on `flip_allowed()`/`program_flip()`; a failed or
/// aborted sequence keeps the old frame and never signals a flip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WriteSequence {
    path: BlitPath,
    fence_id: u64,
    copy_total: usize,
    copy_done: usize,
    state: WriteSequenceState,
}

impl WriteSequence {
    /// Start a sequence from a non-empty plan with a real fence.
    pub fn begin(plan: &BlitPlan) -> Result<Self, WriteSequenceError> {
        if plan.fence_id == 0 {
            return Err(WriteSequenceError::InvalidFence);
        }
        let mut copy_total = 0usize;
        for op in plan.ops_slice() {
            match op {
                BlitOp::CpuWcCopy { .. } | BlitOp::CeDmaCopy { .. } => copy_total += 1,
                BlitOp::FenceSignal { .. } => {}
            }
        }
        if copy_total == 0 {
            return Err(WriteSequenceError::NoCopies);
        }
        Ok(Self {
            path: plan.path,
            fence_id: plan.fence_id,
            copy_total,
            copy_done: 0,
            state: WriteSequenceState::Copying,
        })
    }

    pub const fn path(&self) -> BlitPath {
        self.path
    }

    pub const fn fence_id(&self) -> u64 {
        self.fence_id
    }

    pub const fn copy_total(&self) -> usize {
        self.copy_total
    }

    pub const fn copy_done(&self) -> usize {
        self.copy_done
    }

    pub const fn state(&self) -> WriteSequenceState {
        self.state
    }

    /// True only when the fence retired and the flip has not yet been
    /// programmed. The caller must not submit a present before this.
    pub const fn flip_allowed(&self) -> bool {
        matches!(self.state, WriteSequenceState::FenceRetired)
    }

    fn failed(&self) -> Option<WriteSequenceError> {
        match self.state {
            WriteSequenceState::Failed(step) => Some(WriteSequenceError::Failed(step)),
            _ => None,
        }
    }

    /// Mark one copy op complete; bounded by the plan's copy count.
    pub fn note_copy_complete(&mut self) -> Result<(), WriteSequenceError> {
        if let Some(err) = self.failed() {
            return Err(err);
        }
        if self.state != WriteSequenceState::Copying || self.copy_done >= self.copy_total {
            return Err(WriteSequenceError::WrongStep);
        }
        self.copy_done += 1;
        Ok(())
    }

    /// Commit the dirty-rect flush; only legal after every copy op.
    pub fn flush_dirty(&mut self) -> Result<(), WriteSequenceError> {
        if let Some(err) = self.failed() {
            return Err(err);
        }
        if self.state != WriteSequenceState::Copying || self.copy_done != self.copy_total {
            return Err(WriteSequenceError::CopiesIncomplete);
        }
        self.state = WriteSequenceState::DirtyFlushed;
        Ok(())
    }

    /// Submit the closing fence; only legal after the dirty flush.
    pub fn submit_fence(&mut self) -> Result<(), WriteSequenceError> {
        if let Some(err) = self.failed() {
            return Err(err);
        }
        if self.state != WriteSequenceState::DirtyFlushed {
            return Err(if self.state == WriteSequenceState::Copying {
                WriteSequenceError::DirtyNotFlushed
            } else {
                WriteSequenceError::WrongStep
            });
        }
        self.state = WriteSequenceState::FencePending;
        Ok(())
    }

    /// Record fence retirement; only legal after submission.
    pub fn note_fence_complete(&mut self) -> Result<(), WriteSequenceError> {
        if let Some(err) = self.failed() {
            return Err(err);
        }
        if self.state != WriteSequenceState::FencePending {
            return Err(WriteSequenceError::FenceNotSubmitted);
        }
        self.state = WriteSequenceState::FenceRetired;
        Ok(())
    }

    /// Program the flip; only legal after the fence retires. This is the
    /// sole transition that permits the presenter to submit the new frame.
    pub fn program_flip(&mut self) -> Result<(), WriteSequenceError> {
        if let Some(err) = self.failed() {
            return Err(err);
        }
        if self.state != WriteSequenceState::FenceRetired {
            return Err(WriteSequenceError::FlipBeforeFence);
        }
        self.state = WriteSequenceState::FlipProgrammed;
        Ok(())
    }

    /// Fail the sequence at `step`; every later action returns
    /// `Failed(step)` and the flip stays closed.
    pub const fn abort(&mut self, step: WriteStep) {
        self.state = WriteSequenceState::Failed(step);
    }
}
