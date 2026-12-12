#![forbid(unsafe_code)]

//! Pinned VRAM + GMMU backing for a display scanout surface (gate 5).
//!
//! Pure `#![no_std]`, heap-free composition of [`VidMmModel`] (allocation,
//! pinning, eviction) with [`ScanoutSession`] (DDI-order residency gate,
//! G5-5). The ISO context DMA that feeds EVO scanout reads the surface from
//! VRAM, so the backing store must be a *resident, pinned, non-evictable*
//! VRAM allocation, 4 KiB VA-aligned, GMMU-mapped with the video aperture,
//! and sized/pitched per the ISO contract in `program_iso_params`
//! (`present_model.rs`): 1024-byte-aligned offset below 2^40, 64-byte-aligned
//! pitch with units in `1..=0x1fff` covering the row.
//!
//! The GMMU map/unmap itself stays caller-owned (the caller picks the
//! arch-native builder: v1/v2/v3): this module takes the mapping as
//! `mapper` / `unmapper` seams and verifies the contract around them
//! (presence, aperture intent, alignment, residency handshake). Nothing here
//! touches MMIO or hardware.

use super::present_model::{PresentFormat, ScanoutError, ScanoutSession};
use crate::gpu::vidmm_model::{AllocRequest, PagingPlan, SegmentKind, VidMmError, VidMmModel};
use crate::gpu::vram_vaspace_model::{ScanoutGeometry, ScanoutLayout};

/// Scanout surface geometry limits restated from `program_iso_params`
/// (`present_model.rs:541-561`).
pub const SCANOUT_PITCH_ALIGN: u32 = 64;
pub const SCANOUT_PITCH_UNITS_MAX: u32 = 0x1fff;
/// ISO offset granularity: surfaces sit at 1024-byte multiples of the ISO
/// context-DMA base (`offset >> 8` units of 4 bytes... 256 dwords; the
/// alignment itself is 1024 bytes).
pub const SCANOUT_OFFSET_ALIGN: u64 = 1024;
/// GMMU page granularity required of the backing VA.
pub const SCANOUT_VA_ALIGN: u64 = 4096;

/// Mapper seam errors (the caller implements these over its arch GMMU
/// builder; the module only classifies outcomes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MapError {
    Misaligned,
    OutOfRange,
    Overlap,
}

/// Scanout backing failures. Every variant fails closed; only
/// `Session(ScanoutError::NotResident)`-adjacent paths are retryable, and
/// those surface through `ScanoutSession`, never here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanoutBackingError {
    InvalidPitch,
    InvalidSize,
    MisalignedVa,
    VidMm(VidMmError),
    Map(MapError),
    Session(ScanoutError),
}

impl From<VidMmError> for ScanoutBackingError {
    fn from(e: VidMmError) -> Self {
        Self::VidMm(e)
    }
}

impl From<ScanoutError> for ScanoutBackingError {
    fn from(e: ScanoutError) -> Self {
        Self::Session(e)
    }
}

/// A resident scanout backing store: pinned VRAM + GMMU mapping + session
/// residency, all three verified present together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScanoutBacking {
    pub alloc_id: u64,
    pub gpu_va: u64,
    pub pa: u64,
    pub size_bytes: u64,
    pub pitch_bytes: u32,
    /// Pixel format of the registered surface. The S2 registration
    /// pin is `B8G8R8A8` until allocation-desc format decode lands.
    pub format: PresentFormat,
}

/// Validate pitch/size against the ISO contract before allocating anything.
/// Pitch must be 64-byte aligned with units `1..=0x1fff` covering the row
/// (`width_px * 4` for 32-bit pixels); the allocation must hold the whole
/// frame (`pitch * height`) at 4 KiB granularity.
pub fn validate_scanout_layout(
    pitch_bytes: u32,
    width_px: u16,
    height_px: u16,
    size_bytes: u64,
) -> Result<(), ScanoutBackingError> {
    if width_px == 0 || height_px == 0 {
        return Err(ScanoutBackingError::InvalidSize);
    }
    if pitch_bytes & (SCANOUT_PITCH_ALIGN - 1) != 0 {
        return Err(ScanoutBackingError::InvalidPitch);
    }
    let units = pitch_bytes >> 6;
    if units == 0 || units > SCANOUT_PITCH_UNITS_MAX {
        return Err(ScanoutBackingError::InvalidPitch);
    }
    let geometry = ScanoutGeometry {
        width: width_px as u32,
        height: height_px as u32,
        bytes_per_pixel: 4,
        pitch_bytes,
        layout: ScanoutLayout::Pitch,
    };
    if geometry.validate().is_err() {
        // After the zero-dimension and pitch-unit checks above, the only
        // reachable shared failure is a pitch short of `width * 4`.
        return Err(ScanoutBackingError::InvalidPitch);
    }
    if size_bytes == 0 || size_bytes & (SCANOUT_VA_ALIGN - 1) != 0 {
        return Err(ScanoutBackingError::InvalidSize);
    }
    let frame = (pitch_bytes as u64)
        .checked_mul(height_px as u64)
        .ok_or(ScanoutBackingError::InvalidSize)?;
    if size_bytes < frame {
        return Err(ScanoutBackingError::InvalidSize);
    }
    Ok(())
}

/// Back a scanout surface: validate the ISO layout, allocate pinned
/// non-evictable VRAM (no system fallback — the ISO engine reads VRAM),
/// GMMU-map it with the video aperture via `mapper`, and mark the session
/// source resident. `gpu_va` must be nonzero and 4 KiB-aligned; the surface
/// offset relative to the ISO context-DMA base must be 1024-byte aligned
/// (caller-resolved; asserted here from `gpu_va - iso_base`).
///
/// `mapper` performs the arch-native GMMU map `(gpu_va, pa, size_bytes)`
/// with the video aperture; any mapper failure frees the allocation again
/// so no pinned-but-unmapped VRAM leaks.
#[allow(clippy::too_many_arguments)]
pub fn back_scanout_surface(
    vidmm: &mut VidMmModel,
    session: &mut ScanoutSession,
    source_id: u32,
    alloc_id: u64,
    gpu_va: u64,
    iso_base: u64,
    pitch_bytes: u32,
    width_px: u16,
    height_px: u16,
    size_bytes: u64,
    format: PresentFormat,
    paging_plan: &mut PagingPlan,
    mapper: &mut dyn FnMut(u64, u64, u64) -> Result<(), MapError>,
) -> Result<ScanoutBacking, ScanoutBackingError> {
    validate_scanout_layout(pitch_bytes, width_px, height_px, size_bytes)?;
    if gpu_va == 0 || gpu_va & (SCANOUT_VA_ALIGN - 1) != 0 {
        return Err(ScanoutBackingError::MisalignedVa);
    }
    let offset = gpu_va
        .checked_sub(iso_base)
        .ok_or(ScanoutBackingError::MisalignedVa)?;
    if offset & (SCANOUT_OFFSET_ALIGN - 1) != 0 || offset >> 40 != 0 {
        return Err(ScanoutBackingError::MisalignedVa);
    }
    let record = vidmm.allocate(
        AllocRequest {
            alloc_id,
            size_bytes,
            alignment: SCANOUT_VA_ALIGN,
            preferred_segment: SegmentKind::Vram,
            pinned: true,
            evictable: false,
            gpu_va,
        },
        false,
        paging_plan,
    )?;
    let seg = vidmm
        .segment_config(SegmentKind::Vram)
        .map_err(ScanoutBackingError::VidMm)?;
    let pa = seg
        .base_pa
        .checked_add(record.offset)
        .ok_or(ScanoutBackingError::InvalidSize)?;
    if let Err(e) = mapper(gpu_va, pa, size_bytes) {
        let _ = vidmm.free(alloc_id);
        return Err(ScanoutBackingError::Map(e));
    }
    session.note_resident(source_id, true)?;
    Ok(ScanoutBacking {
        alloc_id,
        gpu_va,
        pa,
        size_bytes,
        pitch_bytes,
        format,
    })
}

/// Tear down a scanout backing store: GMMU-unmap via `unmapper`, free the
/// VRAM allocation, and clear session residency (in that order, so no flip
/// can name the VA after the unmap).
pub fn release_scanout_surface(
    vidmm: &mut VidMmModel,
    session: &mut ScanoutSession,
    source_id: u32,
    backing: &ScanoutBacking,
    unmapper: &mut dyn FnMut(u64, u64) -> Result<(), MapError>,
) -> Result<(), ScanoutBackingError> {
    unmapper(backing.gpu_va, backing.size_bytes).map_err(ScanoutBackingError::Map)?;
    vidmm.free(backing.alloc_id)?;
    session.note_resident(source_id, false)?;
    Ok(())
}

/// Prove the backing is eviction-proof: pinned, non-evictable, and currently
/// marked resident in both models.
pub fn is_scanout_resident(
    vidmm: &VidMmModel,
    session: &ScanoutSession,
    source_id: u32,
    alloc_id: u64,
) -> bool {
    if !session.is_resident(source_id) {
        return false;
    }
    match vidmm.allocation(alloc_id) {
        Some(rec) => rec.in_use && rec.pinned && !rec.evictable && rec.resident,
        None => false,
    }
}

#[cfg(test)]
mod tests;
