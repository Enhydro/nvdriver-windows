//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` KMD-side validator for the
//! UMD<->KMD private submission contract (`nv_win_abi::umd_submit`).
//!
//! Clean-room provenance `[A]`: validated shapes come from
//! `src/common/abi/src/umd_submit.rs` (custom versioned + checksummed
//! envelopes) and the public Learn structures named there
//! (`D3DDDIARG_CREATEDEVICE`, `D3DDDIARG_CREATECONTEXT`,
//! `D3DDDIARG_CREATEALLOCATION`, `D3DDDICB_RENDER`, `D3DDDICB_PRESENT`,
//! `D3DKMT_SUBMITCOMMAND`, `D3DDDICB_QUERYADAPTERINFO`). No WDK headers,
//! no MMIO, no heap, no unchecked indexing, no panics.
//!
//! Seam: `submit_model` (fence/ring accounting) and `channel_alloc_model`
//! (channel + allocation ownership) call into this validator before
//! accepting a UMD submission; every rejection is fail-closed
//! (`SubmitAbiError`, never a panic, never a partial state update).

use nv_win_abi::umd_submit::{
    is_known_bind_flags, is_known_engine_type, is_known_format, UmdAllocHandle, UmdAllocPrivate,
    UmdCapsBlob, UmdDevicePrivate, UmdPatchEntry, UmdSubmitDesc, BIND_RENDER_TARGET,
    MAX_KNOWN_ALLOCS, MAX_SUBMIT_ALLOCS, MAX_SUBMIT_CMD_BYTES, MAX_SUBMIT_PATCHES,
    SUBMIT_ABI_VERSION, TILING_LINEAR, TILING_SWIZZLED, TILING_TILED, UMD_ALLOC_PRIVATE_MAGIC,
    UMD_CAPS_BLOB_MAGIC, UMD_DEVICE_PRIVATE_MAGIC, UMD_SUBMIT_DESC_MAGIC,
};
use nv_win_abi::{Wire, WireError};

/// Fail-closed rejection reasons for UMD submission inputs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubmitAbiError {
    /// `Wire` length mismatch on a fixed-size header.
    BadLength,
    BadMagic,
    BadVersion,
    BadChecksum,
    BadEngine,
    BadNode,
    BadDims,
    BadMips,
    BadFormat,
    BadBindFlags,
    BadTiling,
    ZeroSize,
    BadCapsSize,
    CapsTooSmall,
    CapsTooLarge,
    ZeroCmdLength,
    CmdTooLarge,
    CmdNotDwordMultiple,
    CmdVaUnaligned,
    CmdVaZero,
    FenceNotMonotonic,
    TooManyAllocs,
    TooManyPatches,
    CountMismatch,
    UnknownAllocHandle,
    ZeroHandle,
    BadHandleFlags,
    PatchOutOfRange,
    PatchUnaligned,
    PatchSlotOutOfRange,
    ReservedNonZero,
    BadPresentFlag,
    RenderTargetNeedsColorBind,
    DepthStencilNeedsDepthBind,
}

impl From<WireError> for SubmitAbiError {
    fn from(_: WireError) -> Self {
        Self::BadLength
    }
}

/// Maximum node ordinal accepted on this bring-up path (one adapter,
/// nodes `0..=7`, mirroring `submit_model::MAX_NODES`).
pub const MAX_NODE_ORDINAL: u32 = 7;

/// Maximum allocation surface extent (texels) per axis.
pub const MAX_SURFACE_EXTENT: u32 = 16384;

/// Maximum mip levels on one allocation.
pub const MAX_MIP_LEVELS: u32 = 16;

/// KMD-side per-context submission state: owned allocation handles,
/// last accepted fence, and the caps blob the UMD was quoted.
#[derive(Clone, Debug)]
pub struct SubmitValidator {
    handles: [u32; MAX_KNOWN_ALLOCS],
    handle_count: usize,
    last_fence: u32,
    has_last_fence: bool,
    caps: UmdCapsBlob,
}

impl SubmitValidator {
    /// Starts empty against the reference caps. Fails closed when the
    /// caps blob itself is invalid.
    pub fn new(caps: &UmdCapsBlob) -> Result<Self, SubmitAbiError> {
        validate_caps(caps)?;
        Ok(Self {
            handles: [0u32; MAX_KNOWN_ALLOCS],
            handle_count: 0,
            last_fence: 0,
            has_last_fence: false,
            caps: *caps,
        })
    }

    /// Reference-caps validator with no prior fence.
    pub fn with_reference_caps() -> Self {
        let caps = UmdCapsBlob::reference();
        Self {
            handles: [0u32; MAX_KNOWN_ALLOCS],
            handle_count: 0,
            last_fence: 0,
            has_last_fence: false,
            caps,
        }
    }

    /// Registers one KMD allocation handle as owned by this context.
    /// Duplicate registration is idempotent; table overflow fails closed.
    pub fn register_alloc(&mut self, handle: u32) -> Result<(), SubmitAbiError> {
        if handle == 0 {
            return Err(SubmitAbiError::ZeroHandle);
        }
        if self.owns(handle) {
            return Ok(());
        }
        if self.handle_count >= MAX_KNOWN_ALLOCS {
            return Err(SubmitAbiError::TooManyAllocs);
        }
        match self.handles.get_mut(self.handle_count) {
            Some(slot) => {
                *slot = handle;
                self.handle_count += 1;
                Ok(())
            }
            None => Err(SubmitAbiError::TooManyAllocs),
        }
    }

    /// Removes one registered allocation handle (F9 unwind for a
    /// partially-failed `CreateAllocation`). Returns `false` when the
    /// handle was not registered, so callers may invoke it
    /// unconditionally for allocations that took the register path.
    pub fn unregister_alloc(&mut self, handle: u32) -> bool {
        if handle == 0 {
            return false;
        }
        let Some(live) = self.handles.get(..self.handle_count) else {
            return false;
        };
        let Some(pos) = live.iter().position(|&h| h == handle) else {
            return false;
        };
        self.handle_count -= 1;
        let last = self.handle_count;
        let tail = self.handles.get(last).copied().unwrap_or(0);
        if let Some(slot) = self.handles.get_mut(pos) {
            *slot = tail;
        }
        if let Some(slot) = self.handles.get_mut(last) {
            *slot = 0;
        }
        true
    }

    fn owns(&self, handle: u32) -> bool {
        self.handles
            .iter()
            .take(self.handle_count)
            .any(|known| *known == handle)
    }

    /// Validates a `CreateDevice` / `CreateContext` private-data header.
    pub fn validate_device(&self, dev: &UmdDevicePrivate) -> Result<(), SubmitAbiError> {
        if dev.magic != UMD_DEVICE_PRIVATE_MAGIC {
            return Err(SubmitAbiError::BadMagic);
        }
        if dev.version != SUBMIT_ABI_VERSION {
            return Err(SubmitAbiError::BadVersion);
        }
        if !dev.verify() {
            return Err(SubmitAbiError::BadChecksum);
        }
        if !is_known_engine_type(dev.engine_type) {
            return Err(SubmitAbiError::BadEngine);
        }
        if dev.node_ordinal > MAX_NODE_ORDINAL {
            return Err(SubmitAbiError::BadNode);
        }
        Ok(())
    }

    /// Validates one allocation surface descriptor.
    pub fn validate_alloc(&self, alloc: &UmdAllocPrivate) -> Result<(), SubmitAbiError> {
        if alloc.magic != UMD_ALLOC_PRIVATE_MAGIC {
            return Err(SubmitAbiError::BadMagic);
        }
        if alloc.version != SUBMIT_ABI_VERSION {
            return Err(SubmitAbiError::BadVersion);
        }
        if !alloc.verify() {
            return Err(SubmitAbiError::BadChecksum);
        }
        if alloc.width == 0 || alloc.height == 0 || alloc.depth == 0 {
            return Err(SubmitAbiError::BadDims);
        }
        if alloc.width > MAX_SURFACE_EXTENT
            || alloc.height > MAX_SURFACE_EXTENT
            || alloc.depth > MAX_SURFACE_EXTENT
        {
            return Err(SubmitAbiError::BadDims);
        }
        if alloc.mip_levels == 0 || alloc.mip_levels > MAX_MIP_LEVELS {
            return Err(SubmitAbiError::BadMips);
        }
        if !is_known_format(alloc.format) {
            return Err(SubmitAbiError::BadFormat);
        }
        if !is_known_bind_flags(alloc.bind_flags) {
            return Err(SubmitAbiError::BadBindFlags);
        }
        if alloc.tiling != TILING_LINEAR
            && alloc.tiling != TILING_TILED
            && alloc.tiling != TILING_SWIZZLED
        {
            return Err(SubmitAbiError::BadTiling);
        }
        if alloc.size_bytes() == 0 {
            return Err(SubmitAbiError::ZeroSize);
        }
        // A render-target binding needs a real color format; a zero
        // (`UNKNOWN`) format with `RENDER_TARGET` set fails closed.
        // Cross-checks only, no hardware access.
        if (alloc.bind_flags & BIND_RENDER_TARGET) != 0 && alloc.format == 0 {
            return Err(SubmitAbiError::RenderTargetNeedsColorBind);
        }
        Ok(())
    }

    /// Validates a submission header plus its trailing handle/patch lists.
    /// On success the fence advances; on any error no state changes.
    pub fn validate_submit(
        &mut self,
        desc: &UmdSubmitDesc,
        allocs: &[UmdAllocHandle],
        patches: &[UmdPatchEntry],
    ) -> Result<(), SubmitAbiError> {
        if desc.magic != UMD_SUBMIT_DESC_MAGIC {
            return Err(SubmitAbiError::BadMagic);
        }
        if desc.version != SUBMIT_ABI_VERSION {
            return Err(SubmitAbiError::BadVersion);
        }
        if !desc.verify() {
            return Err(SubmitAbiError::BadChecksum);
        }
        if desc.reserved != 0 {
            return Err(SubmitAbiError::ReservedNonZero);
        }
        if desc.flags > 1 {
            return Err(SubmitAbiError::BadPresentFlag);
        }
        if desc.cmd_len == 0 {
            return Err(SubmitAbiError::ZeroCmdLength);
        }
        if desc.cmd_len > self.caps.max_cmd_bytes || desc.cmd_len > MAX_SUBMIT_CMD_BYTES {
            return Err(SubmitAbiError::CmdTooLarge);
        }
        if desc.cmd_len & 3 != 0 {
            return Err(SubmitAbiError::CmdNotDwordMultiple);
        }
        if desc.cmd_gpu_va == 0 {
            return Err(SubmitAbiError::CmdVaZero);
        }
        if desc.cmd_gpu_va & 3 != 0 {
            return Err(SubmitAbiError::CmdVaUnaligned);
        }
        // Fence must advance strictly: replayed or reordered submits fail.
        if self.has_last_fence {
            if desc.fence_value <= self.last_fence {
                return Err(SubmitAbiError::FenceNotMonotonic);
            }
        } else if desc.fence_value == 0 {
            return Err(SubmitAbiError::FenceNotMonotonic);
        }
        if desc.alloc_count as usize > MAX_SUBMIT_ALLOCS || desc.alloc_count > self.caps.max_allocs
        {
            return Err(SubmitAbiError::TooManyAllocs);
        }
        if desc.patch_count as usize > MAX_SUBMIT_PATCHES
            || desc.patch_count > self.caps.max_patches
        {
            return Err(SubmitAbiError::TooManyPatches);
        }
        if desc.alloc_count as usize != allocs.len() {
            return Err(SubmitAbiError::CountMismatch);
        }
        if desc.patch_count as usize != patches.len() {
            return Err(SubmitAbiError::CountMismatch);
        }
        let mut i = 0;
        while i < allocs.len() {
            let entry = match allocs.get(i) {
                Some(e) => *e,
                None => return Err(SubmitAbiError::CountMismatch),
            };
            if entry.handle == 0 {
                return Err(SubmitAbiError::ZeroHandle);
            }
            if entry.flags & !1 != 0 {
                return Err(SubmitAbiError::BadHandleFlags);
            }
            if !self.owns(entry.handle) {
                return Err(SubmitAbiError::UnknownAllocHandle);
            }
            i += 1;
        }
        let mut p = 0;
        while p < patches.len() {
            let entry = match patches.get(p) {
                Some(e) => *e,
                None => return Err(SubmitAbiError::CountMismatch),
            };
            if (entry.alloc_slot as usize) >= allocs.len() {
                return Err(SubmitAbiError::PatchSlotOutOfRange);
            }
            if entry.patch_offset & 3 != 0 {
                return Err(SubmitAbiError::PatchUnaligned);
            }
            let end = (entry.patch_offset as u64)
                .checked_add(8)
                .ok_or(SubmitAbiError::PatchOutOfRange)?;
            if end > desc.cmd_len as u64 {
                return Err(SubmitAbiError::PatchOutOfRange);
            }
            p += 1;
        }
        self.last_fence = desc.fence_value;
        self.has_last_fence = true;
        Ok(())
    }

    /// Last accepted fence value, or `None` before the first submission.
    pub fn last_fence(&self) -> Option<u32> {
        if self.has_last_fence {
            Some(self.last_fence)
        } else {
            None
        }
    }
}

/// Validates a quoted caps blob (magic, version, size, checksum, ranges).
pub fn validate_caps(caps: &UmdCapsBlob) -> Result<(), SubmitAbiError> {
    if caps.magic != UMD_CAPS_BLOB_MAGIC {
        return Err(SubmitAbiError::BadMagic);
    }
    if caps.version != SUBMIT_ABI_VERSION {
        return Err(SubmitAbiError::BadVersion);
    }
    if caps.struct_size as usize != UmdCapsBlob::SIZE {
        return Err(SubmitAbiError::BadCapsSize);
    }
    if !caps.verify() {
        return Err(SubmitAbiError::BadChecksum);
    }
    if caps.max_allocs == 0 || caps.max_patches == 0 || caps.max_cmd_bytes < 4 {
        return Err(SubmitAbiError::CapsTooSmall);
    }
    if caps.max_allocs as usize > MAX_SUBMIT_ALLOCS
        || caps.max_patches as usize > MAX_SUBMIT_PATCHES
        || caps.max_cmd_bytes > MAX_SUBMIT_CMD_BYTES
    {
        return Err(SubmitAbiError::CapsTooLarge);
    }
    if caps.max_cmd_bytes & 3 != 0 {
        return Err(SubmitAbiError::CapsTooSmall);
    }
    Ok(())
}

/// Byte-slice entry point for the whole submission: decodes one header of
/// exactly `UmdSubmitDesc::SIZE` bytes plus trailing handle/patch arrays
/// packed as `allocs_bytes ++ patches_bytes`. Every truncation, overflow,
/// or count mismatch fails closed with `Err`; arbitrary bytes never panic.
pub fn validate_submit_bytes(
    state: &mut SubmitValidator,
    header: &[u8],
    allocs_bytes: &[u8],
    patches_bytes: &[u8],
) -> Result<(), SubmitAbiError> {
    let desc = UmdSubmitDesc::decode(header)?;
    if (desc.alloc_count as usize)
        .checked_mul(UmdAllocHandle::SIZE)
        .is_none_or(|need| need != allocs_bytes.len())
    {
        return Err(SubmitAbiError::CountMismatch);
    }
    if (desc.patch_count as usize)
        .checked_mul(UmdPatchEntry::SIZE)
        .is_none_or(|need| need != patches_bytes.len())
    {
        return Err(SubmitAbiError::CountMismatch);
    }
    let n_allocs = desc.alloc_count as usize;
    let n_patches = desc.patch_count as usize;
    if n_allocs > MAX_SUBMIT_ALLOCS || n_patches > MAX_SUBMIT_PATCHES {
        return Err(SubmitAbiError::CountMismatch);
    }
    let mut allocs = [UmdAllocHandle {
        handle: 0,
        flags: 0,
    }; MAX_SUBMIT_ALLOCS];
    let mut patches = [UmdPatchEntry {
        patch_offset: 0,
        alloc_slot: 0,
    }; MAX_SUBMIT_PATCHES];
    // Lengths were verified above (`count * SIZE == len`), so each exact
    // chunk maps to exactly one trailing entry; iterator-only, no indexing.
    let (alloc_chunks, alloc_rest) = allocs_bytes.as_chunks::<{ UmdAllocHandle::SIZE }>();
    let (patch_chunks, patch_rest) = patches_bytes.as_chunks::<{ UmdPatchEntry::SIZE }>();
    if !alloc_rest.is_empty() || !patch_rest.is_empty() {
        return Err(SubmitAbiError::CountMismatch);
    }
    let mut filled_allocs = 0;
    for (slot, chunk) in allocs.iter_mut().zip(alloc_chunks) {
        *slot = UmdAllocHandle::decode(chunk)?;
        filled_allocs += 1;
    }
    if filled_allocs != n_allocs {
        return Err(SubmitAbiError::CountMismatch);
    }
    let mut filled_patches = 0;
    for (slot, chunk) in patches.iter_mut().zip(patch_chunks) {
        *slot = UmdPatchEntry::decode(chunk)?;
        filled_patches += 1;
    }
    if filled_patches != n_patches {
        return Err(SubmitAbiError::CountMismatch);
    }
    let alloc_slice = match allocs.get(..n_allocs) {
        Some(s) => s,
        None => return Err(SubmitAbiError::CountMismatch),
    };
    let patch_slice = match patches.get(..n_patches) {
        Some(s) => s,
        None => return Err(SubmitAbiError::CountMismatch),
    };
    state.validate_submit(&desc, alloc_slice, patch_slice)
}

/// Byte-slice entry points for single headers (fuzz targets: no panic on
/// any input; only exact-size, well-formed, well-checksummed blobs pass).
pub fn validate_device_bytes(state: &SubmitValidator, bytes: &[u8]) -> Result<(), SubmitAbiError> {
    let dev = UmdDevicePrivate::decode(bytes)?;
    state.validate_device(&dev)
}

/// Byte-slice entry point for one allocation descriptor.
pub fn validate_alloc_bytes(state: &SubmitValidator, bytes: &[u8]) -> Result<(), SubmitAbiError> {
    let alloc = UmdAllocPrivate::decode(bytes)?;
    state.validate_alloc(&alloc)
}

#[cfg(test)]
mod tests;
