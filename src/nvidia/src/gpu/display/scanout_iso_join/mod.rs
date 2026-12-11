#![forbid(unsafe_code)]

//! Join of [`ScanoutBacking`](../scanout_backing.rs) (VidMm pinned VRAM +
//! arch GMMU video-aperture mapping + session residency) with G5-5
//! [`ScanoutAlloc`](../../../vram_vaspace_model.rs) (placement + geometry +
//! residency) and G5-1 [`IsoCtxDma`](../../../evo_channel_model.rs)
//! (whole-VRAM ISO context DMA), targeting GA104 (Ampere, v2 GMMU, C67E
//! `SET_OFFSET` path).
//!
//! Pure `#![no_std]`, heap-free, zero MMIO. The join verifies once, at bind
//! time, that the three records describe the *same* surface: same physical
//! backing, same pitch, ISO range containment with the 1024-byte offset
//! contract, the VRAM aperture (D1-consistent: the ISO engine reads VRAM,
//! so the incoherent-sysmem trap from `GATE5_READINESS_REVIEW.md` D1 —
//! `pbTargetAperture` 2 instead of `PHYS_PCI_COHERENT` 3 on a CPU-cached
//! snooped buffer — cannot arise here), and residency in both the alloc
//! record and the DDI session. It returns the exact ISO programming
//! payloads (`offset >> 8`, `pitch >> 6`) that `program_iso_params`
//! (`present_model.rs:541-561`) pins down.
//!
//! Blackwell's CA7E `SET_SURFACE_ADDRESS` path is out of scope: there is no
//! context DMA there, so this join only covers the Ampere/C67E ISO path.

use super::evo_channel_model::{IsoCtxDma, DMA_ACCESS_RDWR, DMA_TARGET_VRAM};
use super::present_model::ScanoutSession;
use super::scanout_backing::{ScanoutBacking, SCANOUT_PITCH_ALIGN};
use crate::gpu::vram_vaspace_model::{AllocError, ScanoutAlloc};

/// Verified ISO programming for one scanout surface: the values the KMD
/// writes to `SET_CONTEXT_DMA_ISO` (handle), `SET_OFFSET` (`offset_units =
/// byte offset >> 8`) and `SET_PLANAR_STORAGE` (`pitch_units = pitch >> 6`),
/// all restated from `nvkms-evo3.c:3734-3750` via `program_iso_params`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IsoScanoutBinding {
    pub iso_handle: u32,
    pub gpu_va: u64,
    pub offset_units: u32,
    pub pitch_units: u32,
}

/// Join failures. Every variant fails closed; only an eviction report
/// (`NotResident`) is retryable, and it surfaces through `ScanoutSession`,
/// never here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IsoJoinError {
    VaMismatch,
    SizeMismatch,
    PitchMismatch,
    BadTarget,
    BadAccess,
    OutOfRange,
    Misaligned,
    NotResident,
    SessionNotResident,
}

impl From<AllocError> for IsoJoinError {
    fn from(e: AllocError) -> Self {
        match e {
            AllocError::InvalidAlignment => Self::Misaligned,
            AllocError::OutOfRange => Self::OutOfRange,
            _ => Self::Misaligned,
        }
    }
}

/// Bind a resident scanout surface to its ISO context DMA. Checks, in
/// order: the backing names the same physical bytes as the alloc record;
/// the pitch matches on both records and satisfies the 64-byte ISO rule;
/// the ISO descriptor targets VRAM with read/write access (D1-consistent:
/// VRAM is device memory, so no CPU-cache coherency aperture applies);
/// the surface lies inside `[iso.start, iso.limit]` with a 1024-byte
/// aligned sub-2^40 offset; and both the alloc record and the DDI session
/// report resident.
pub fn bind_iso_scanout(
    alloc: &ScanoutAlloc,
    iso: &IsoCtxDma,
    backing: &ScanoutBacking,
    session: &ScanoutSession,
    source_id: u32,
) -> Result<IsoScanoutBinding, IsoJoinError> {
    if backing.gpu_va == 0 {
        return Err(IsoJoinError::VaMismatch);
    }
    if alloc.base != backing.pa {
        return Err(IsoJoinError::VaMismatch);
    }
    if backing.size_bytes > alloc.size {
        return Err(IsoJoinError::SizeMismatch);
    }
    if alloc.geometry.pitch_bytes != backing.pitch_bytes {
        return Err(IsoJoinError::PitchMismatch);
    }
    if backing.pitch_bytes & (SCANOUT_PITCH_ALIGN - 1) != 0 {
        return Err(IsoJoinError::PitchMismatch);
    }
    if iso.target != DMA_TARGET_VRAM {
        // GART/sysmem ISO would need the D1 coherency treatment
        // (`PHYS_PCI_COHERENT`); scanout stays in VRAM instead.
        return Err(IsoJoinError::BadTarget);
    }
    if iso.access != DMA_ACCESS_RDWR {
        return Err(IsoJoinError::BadAccess);
    }
    // 1024-byte aligned sub-2^40 offset inside the ISO range.
    let offset = alloc.iso_offset_from(iso.start)?;
    if alloc.base.checked_add(alloc.size).is_none() {
        return Err(IsoJoinError::OutOfRange);
    }
    if alloc.base < iso.start || alloc.base + alloc.size - 1 > iso.limit {
        return Err(IsoJoinError::OutOfRange);
    }
    if !alloc.is_resident() {
        return Err(IsoJoinError::NotResident);
    }
    if !session.is_resident(source_id) {
        return Err(IsoJoinError::SessionNotResident);
    }
    let offset_units = (offset >> 8) as u32;
    if (offset_units as u64) << 8 != offset {
        return Err(IsoJoinError::OutOfRange);
    }
    Ok(IsoScanoutBinding {
        iso_handle: iso.handle,
        gpu_va: backing.gpu_va,
        offset_units,
        pitch_units: backing.pitch_bytes >> 6,
    })
}

#[cfg(test)]
mod tests;
