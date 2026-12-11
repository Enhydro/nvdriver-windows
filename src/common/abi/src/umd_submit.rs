//! Clean-room UMD<->KMD private submission contract (`#![no_std]`, `#![forbid(unsafe_code)]`).
//!
//! Wire structs for the private-driver-data and escape payloads the pure-Rust
//! UMD needs to create devices/contexts, describe allocations, and submit
//! NVCS command buffers through the WDDM kernel miniport. Nothing here
//! touches hardware, WDK pointers, or the GPU; codecs never dereference
//! caller addresses.
//!
//! Provenance `[D]` (public Microsoft Learn documentation, cited by struct
//! name only; no text or tables copied):
//! - `D3DDDIARG_CREATEDEVICE` (Learn: D3DDDIARG_CREATEDEVICE structure)
//! - `D3DDDIARG_CREATECONTEXT` (Learn: D3DDDIARG_CREATECONTEXT structure)
//! - `D3DDDIARG_CREATEALLOCATION` / `D3DKMT_CREATEALLOCATION`
//!   (Learn: D3DDDIARG_CREATEALLOCATION structure, D3DKMTCreateAllocation function)
//! - `D3DDDICB_RENDER` / `D3DDDICB_PRESENT` / `D3DKMT_SUBMITCOMMAND`
//!   (Learn: D3DDDICB_RENDER structure, D3DKMTSubmitCommand function)
//! - `D3DDDICB_QUERYADAPTERINFO` (Learn: D3DDDICB_QUERYADAPTERINFO structure)
//! - `DXGI_FORMAT` (Learn: DXGI_FORMAT enumeration)
//! - `D3D10_DDI_RESOURCE_BIND_FLAG` (Learn: D3D10_DDI_RESOURCE_BIND_FLAG enumeration)
//!
//! Layouts that mirror a public WDDM struct say so per field. Layouts with
//! no public counterpart (`NVDU` / `NVSA` / `NVSB` / `NVSC` envelopes) are
//! custom, explicitly versioned (`version == 1`), and checksummed (FNV-1a
//! over every byte before the trailing checksum word). Numeric WDK
//! discriminants transcribed here (`DXGI_FORMAT`, bind-flag bits, engine
//! types) follow the public docs above and are **UNVERIFIED** against the
//! WDK headers; the KMD validator treats out-of-range values as
//! fail-closed errors.

use crate::{check, checked_read, le, Wire, WireError};

/// FNV-1a 32-bit checksum over `prefix` (every envelope byte before its
/// trailing checksum word). Public so the KMD-side validator in
/// `src/nvidia` shares the exact function. `no_std`, panic-free.
pub fn checksum_of(prefix: &[u8]) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in prefix {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// Envelope version carried by every custom struct below.
pub const SUBMIT_ABI_VERSION: u32 = 1;

/// Magic words (ASCII, little-endian).
pub const UMD_DEVICE_PRIVATE_MAGIC: u32 = 0x5544_564e; // `NVDU`
pub const UMD_ALLOC_PRIVATE_MAGIC: u32 = 0x4153_564e; // `NVSA`
pub const UMD_SUBMIT_DESC_MAGIC: u32 = 0x4253_564e; // `NVSB`
pub const UMD_CAPS_BLOB_MAGIC: u32 = 0x4353_564e; // `NVSC`

/// Engine-type subset shared with `submit_model` Ampere node metadata
/// (`DXGK_ENGINE_TYPE`-shaped values; **UNVERIFIED** against WDK headers).
pub const ENGINE_TYPE_3D: u32 = 1;
pub const ENGINE_TYPE_VIDEO_DECODE: u32 = 2;
pub const ENGINE_TYPE_VIDEO_ENCODE: u32 = 3;
pub const ENGINE_TYPE_COPY: u32 = 5;
pub const ENGINE_TYPE_COMPUTE: u32 = 7;

/// Returns true for a known engine-type discriminant.
pub const fn is_known_engine_type(engine: u32) -> bool {
    matches!(
        engine,
        ENGINE_TYPE_3D
            | ENGINE_TYPE_VIDEO_DECODE
            | ENGINE_TYPE_VIDEO_ENCODE
            | ENGINE_TYPE_COPY
            | ENGINE_TYPE_COMPUTE
    )
}

/// `DXGI_FORMAT` subset for allocation surfaces (Learn: DXGI_FORMAT
/// enumeration; **UNVERIFIED** against the WDK headers).
pub const FORMAT_UNKNOWN: u32 = 0;
pub const FORMAT_R8G8B8A8_UNORM: u32 = 28;
pub const FORMAT_B8G8R8A8_UNORM: u32 = 87;

/// Returns true for a transcribable surface format.
pub const fn is_known_format(format: u32) -> bool {
    matches!(
        format,
        FORMAT_UNKNOWN | FORMAT_R8G8B8A8_UNORM | FORMAT_B8G8R8A8_UNORM
    )
}

/// `D3D10_DDI_RESOURCE_BIND_FLAG` bits (Learn:
/// D3D10_DDI_RESOURCE_BIND_FLAG enumeration; **UNVERIFIED**).
pub const BIND_VERTEX_BUFFER: u32 = 0x1;
pub const BIND_INDEX_BUFFER: u32 = 0x2;
pub const BIND_CONSTANT_BUFFER: u32 = 0x4;
pub const BIND_SHADER_RESOURCE: u32 = 0x8;
pub const BIND_STREAM_OUTPUT: u32 = 0x10;
pub const BIND_RENDER_TARGET: u32 = 0x20;
pub const BIND_DEPTH_STENCIL: u32 = 0x40;
const BIND_KNOWN_MASK: u32 = 0x7f;

/// Returns true when `flags` sets only known bind bits and at least one bit.
pub const fn is_known_bind_flags(flags: u32) -> bool {
    flags != 0 && (flags & !BIND_KNOWN_MASK) == 0
}

/// Custom tiling hint (no public counterpart; versioned, not WDK-derived).
pub const TILING_LINEAR: u32 = 0;
pub const TILING_TILED: u32 = 1;
pub const TILING_SWIZZLED: u32 = 2;

/// Size caps shared by the UMD builder and the KMD validator.
pub const MAX_SUBMIT_ALLOCS: usize = 16;
pub const MAX_SUBMIT_PATCHES: usize = 32;
pub const MAX_SUBMIT_CMD_BYTES: u32 = 4 * 1024 * 1024;
pub const MAX_KNOWN_ALLOCS: usize = 64;

/// Bounds-checked `u32` store for `encode` impls.
fn put_u32(bytes: &mut [u8], off: usize, v: u32, expected: usize) -> Result<(), WireError> {
    let actual = bytes.len();
    let error = || WireError::Length { expected, actual };
    let end = off.checked_add(4).ok_or_else(error)?;
    let dst = bytes.get_mut(off..end).ok_or_else(error)?;
    dst.copy_from_slice(&v.to_le_bytes());
    Ok(())
}

/// Bounds-checked `u64` store for `encode` impls.
fn put_u64(bytes: &mut [u8], off: usize, v: u64, expected: usize) -> Result<(), WireError> {
    let actual = bytes.len();
    let error = || WireError::Length { expected, actual };
    let end = off.checked_add(8).ok_or_else(error)?;
    let dst = bytes.get_mut(off..end).ok_or_else(error)?;
    dst.copy_from_slice(&v.to_le_bytes());
    Ok(())
}

/// `CreateDevice` / `CreateContext` private driver data (`0x18` B).
///
/// Custom envelope (no one-to-one public struct; shaped by the fields
/// `D3DDDIARG_CREATEDEVICE` / `D3DDDIARG_CREATECONTEXT` carry: node
/// ordinal, engine, private-data pointer/size).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct UmdDevicePrivate {
    pub magic: u32,        // +0x00: `NVDU`
    pub version: u32,      // +0x04: `SUBMIT_ABI_VERSION`
    pub node_ordinal: u32, // +0x08: WDDM node ordinal the context runs on
    pub engine_type: u32,  // +0x0c: `ENGINE_TYPE_*`
    pub caps_flags: u32,   // +0x10: opaque UMD capability bits
    pub checksum: u32,     // +0x14: FNV-1a over bytes `0x00..0x14`
}

impl UmdDevicePrivate {
    /// UMD-side builder: fills magic/version and stamps the checksum.
    pub fn build(node_ordinal: u32, engine_type: u32, caps_flags: u32) -> Self {
        let mut v = Self {
            magic: UMD_DEVICE_PRIVATE_MAGIC,
            version: SUBMIT_ABI_VERSION,
            node_ordinal,
            engine_type,
            caps_flags,
            checksum: 0,
        };
        let mut buf = [0u8; Self::SIZE];
        // Encoding cannot fail on a stack buffer of exactly `SIZE`.
        let _ = v.encode_without_checksum(&mut buf);
        v.checksum = checksum_of(&buf[..Self::SIZE - 4]);
        v
    }

    fn encode_without_checksum(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_u32(bytes, 0x00, self.magic, Self::SIZE)?;
        put_u32(bytes, 0x04, self.version, Self::SIZE)?;
        put_u32(bytes, 0x08, self.node_ordinal, Self::SIZE)?;
        put_u32(bytes, 0x0c, self.engine_type, Self::SIZE)?;
        put_u32(bytes, 0x10, self.caps_flags, Self::SIZE)?;
        put_u32(bytes, 0x14, self.checksum, Self::SIZE)?;
        Ok(())
    }

    /// True when magic, version, and checksum all match.
    pub fn verify(&self) -> bool {
        if self.magic != UMD_DEVICE_PRIVATE_MAGIC || self.version != SUBMIT_ABI_VERSION {
            return false;
        }
        let mut wire = [0u8; Self::SIZE];
        if self.encode_without_checksum(&mut wire).is_err() {
            return false;
        }
        checksum_of(&wire[..Self::SIZE - 4]) == self.checksum
    }
}

impl Wire for UmdDevicePrivate {
    const SIZE: usize = 0x18;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            magic: checked_read(le::u32_at(bytes, 0x00), bytes, Self::SIZE)?,
            version: checked_read(le::u32_at(bytes, 0x04), bytes, Self::SIZE)?,
            node_ordinal: checked_read(le::u32_at(bytes, 0x08), bytes, Self::SIZE)?,
            engine_type: checked_read(le::u32_at(bytes, 0x0c), bytes, Self::SIZE)?,
            caps_flags: checked_read(le::u32_at(bytes, 0x10), bytes, Self::SIZE)?,
            checksum: checked_read(le::u32_at(bytes, 0x14), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        self.encode_without_checksum(bytes)
    }
}

/// Allocation surface descriptor (`0x30` B).
///
/// Custom envelope carrying the fields `D3DDDIARG_CREATEALLOCATION` /
/// `D3DKMT_CREATEALLOCATION` describe (surface dimensions, mip count,
/// format, bind flags) plus a tiling hint and an explicit byte size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct UmdAllocPrivate {
    pub magic: u32,      // +0x00: `NVSA`
    pub version: u32,    // +0x04: `SUBMIT_ABI_VERSION`
    pub width: u32,      // +0x08: texels, must be non-zero
    pub height: u32,     // +0x0c: texels, must be non-zero
    pub depth: u32,      // +0x10: slices, must be non-zero
    pub mip_levels: u32, // +0x14: 1..=16
    pub format: u32,     // +0x18: `FORMAT_*`
    pub bind_flags: u32, // +0x1c: `BIND_*` bits
    pub tiling: u32,     // +0x20: `TILING_*`
    pub size_lo: u32,    // +0x24: byte size low word
    pub size_hi: u32,    // +0x28: byte size high word
    pub checksum: u32,   // +0x2c: FNV-1a over bytes `0x00..0x2c`
}

/// Builder parameters for [`UmdAllocPrivate::build`] (one struct argument
/// keeps the constructor under the argument-count lint).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UmdAllocParams {
    pub width: u32,
    pub height: u32,
    pub depth: u32,
    pub mip_levels: u32,
    pub format: u32,
    pub bind_flags: u32,
    pub tiling: u32,
    pub size_bytes: u64,
}

impl UmdAllocPrivate {
    /// UMD-side builder: fills magic/version and stamps the checksum.
    /// Returns `None` when `size_bytes` is zero (fail-closed at build).
    pub fn build(p: UmdAllocParams) -> Option<Self> {
        if p.size_bytes == 0 {
            return None;
        }
        let mut v = Self {
            magic: UMD_ALLOC_PRIVATE_MAGIC,
            version: SUBMIT_ABI_VERSION,
            width: p.width,
            height: p.height,
            depth: p.depth,
            mip_levels: p.mip_levels,
            format: p.format,
            bind_flags: p.bind_flags,
            tiling: p.tiling,
            size_lo: p.size_bytes as u32,
            size_hi: (p.size_bytes >> 32) as u32,
            checksum: 0,
        };
        let mut buf = [0u8; Self::SIZE];
        if v.encode_without_checksum(&mut buf).is_err() {
            return None;
        }
        v.checksum = checksum_of(&buf[..Self::SIZE - 4]);
        Some(v)
    }

    /// Reassembled byte size.
    pub fn size_bytes(&self) -> u64 {
        (u64::from(self.size_hi) << 32) | u64::from(self.size_lo)
    }

    fn encode_without_checksum(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_u32(bytes, 0x00, self.magic, Self::SIZE)?;
        put_u32(bytes, 0x04, self.version, Self::SIZE)?;
        put_u32(bytes, 0x08, self.width, Self::SIZE)?;
        put_u32(bytes, 0x0c, self.height, Self::SIZE)?;
        put_u32(bytes, 0x10, self.depth, Self::SIZE)?;
        put_u32(bytes, 0x14, self.mip_levels, Self::SIZE)?;
        put_u32(bytes, 0x18, self.format, Self::SIZE)?;
        put_u32(bytes, 0x1c, self.bind_flags, Self::SIZE)?;
        put_u32(bytes, 0x20, self.tiling, Self::SIZE)?;
        put_u32(bytes, 0x24, self.size_lo, Self::SIZE)?;
        put_u32(bytes, 0x28, self.size_hi, Self::SIZE)?;
        put_u32(bytes, 0x2c, self.checksum, Self::SIZE)?;
        Ok(())
    }

    /// True when magic, version, and checksum all match.
    pub fn verify(&self) -> bool {
        if self.magic != UMD_ALLOC_PRIVATE_MAGIC || self.version != SUBMIT_ABI_VERSION {
            return false;
        }
        let mut wire = [0u8; Self::SIZE];
        if self.encode_without_checksum(&mut wire).is_err() {
            return false;
        }
        checksum_of(&wire[..Self::SIZE - 4]) == self.checksum
    }
}

impl Wire for UmdAllocPrivate {
    const SIZE: usize = 0x30;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        let rd = |o: usize| checked_read(le::u32_at(bytes, o), bytes, Self::SIZE);
        Ok(Self {
            magic: rd(0x00)?,
            version: rd(0x04)?,
            width: rd(0x08)?,
            height: rd(0x0c)?,
            depth: rd(0x10)?,
            mip_levels: rd(0x14)?,
            format: rd(0x18)?,
            bind_flags: rd(0x1c)?,
            tiling: rd(0x20)?,
            size_lo: rd(0x24)?,
            size_hi: rd(0x28)?,
            checksum: rd(0x2c)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        self.encode_without_checksum(bytes)
    }
}

/// Render/present command-buffer submission descriptor (`0x28` B).
///
/// Custom envelope carrying the fields `D3DDDICB_RENDER` /
/// `D3DKMT_SUBMITCOMMAND` describe (command-buffer address/length,
/// dependent allocation list, patch-location list) plus a fence value
/// and a checksum. The variable-length allocation-handle and patch
/// lists travel as trailing `UmdAllocHandle` / `UmdPatchEntry` arrays,
/// counted by `alloc_count` / `patch_count`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct UmdSubmitDesc {
    pub magic: u32,       // +0x00: `NVSB`
    pub version: u32,     // +0x04: `SUBMIT_ABI_VERSION`
    pub cmd_gpu_va: u64,  // +0x08: NVCS buffer GPU virtual address
    pub cmd_len: u32,     // +0x10: NVCS buffer length in bytes
    pub fence_value: u32, // +0x14: strictly monotonic per context
    pub alloc_count: u32, // +0x18: trailing `UmdAllocHandle` entries
    pub patch_count: u32, // +0x1c: trailing `UmdPatchEntry` entries
    pub flags: u32,       // +0x20: bit 0 = present (flip), must be 0..=1
    pub reserved: u32,    // +0x24: must be zero
    pub checksum: u32,    // +0x28: FNV-1a over bytes `0x00..0x28`
}

impl UmdSubmitDesc {
    /// UMD-side builder: fills magic/version and stamps the checksum.
    pub fn build(
        cmd_gpu_va: u64,
        cmd_len: u32,
        fence_value: u32,
        alloc_count: u32,
        patch_count: u32,
        flags: u32,
    ) -> Self {
        let mut v = Self {
            magic: UMD_SUBMIT_DESC_MAGIC,
            version: SUBMIT_ABI_VERSION,
            cmd_gpu_va,
            cmd_len,
            fence_value,
            alloc_count,
            patch_count,
            flags,
            reserved: 0,
            checksum: 0,
        };
        let mut buf = [0u8; Self::SIZE];
        let _ = v.encode_without_checksum(&mut buf);
        v.checksum = checksum_of(&buf[..Self::SIZE - 4]);
        v
    }

    fn encode_without_checksum(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_u32(bytes, 0x00, self.magic, Self::SIZE)?;
        put_u32(bytes, 0x04, self.version, Self::SIZE)?;
        put_u64(bytes, 0x08, self.cmd_gpu_va, Self::SIZE)?;
        put_u32(bytes, 0x10, self.cmd_len, Self::SIZE)?;
        put_u32(bytes, 0x14, self.fence_value, Self::SIZE)?;
        put_u32(bytes, 0x18, self.alloc_count, Self::SIZE)?;
        put_u32(bytes, 0x1c, self.patch_count, Self::SIZE)?;
        put_u32(bytes, 0x20, self.flags, Self::SIZE)?;
        put_u32(bytes, 0x24, self.reserved, Self::SIZE)?;
        put_u32(bytes, 0x28, self.checksum, Self::SIZE)?;
        Ok(())
    }

    /// True when magic, version, and checksum all match.
    pub fn verify(&self) -> bool {
        if self.magic != UMD_SUBMIT_DESC_MAGIC || self.version != SUBMIT_ABI_VERSION {
            return false;
        }
        let mut wire = [0u8; Self::SIZE];
        if self.encode_without_checksum(&mut wire).is_err() {
            return false;
        }
        checksum_of(&wire[..Self::SIZE - 4]) == self.checksum
    }
}

impl Wire for UmdSubmitDesc {
    const SIZE: usize = 0x2c;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        let rd = |o: usize| checked_read(le::u32_at(bytes, o), bytes, Self::SIZE);
        Ok(Self {
            magic: rd(0x00)?,
            version: rd(0x04)?,
            cmd_gpu_va: checked_read(le::u64_at(bytes, 0x08), bytes, Self::SIZE)?,
            cmd_len: rd(0x10)?,
            fence_value: rd(0x14)?,
            alloc_count: rd(0x18)?,
            patch_count: rd(0x1c)?,
            flags: rd(0x20)?,
            reserved: rd(0x24)?,
            checksum: rd(0x28)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        self.encode_without_checksum(bytes)
    }
}

/// One dependent allocation handle in a submission's trailing list (`8` B).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct UmdAllocHandle {
    pub handle: u32, // +0x00: KMD allocation handle
    pub flags: u32,  // +0x04: bit 0 = write access; bits 1..=31 reserved zero
}

impl Wire for UmdAllocHandle {
    const SIZE: usize = 8;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            handle: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)?,
            flags: checked_read(le::u32_at(bytes, 4), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_u32(bytes, 0, self.handle, Self::SIZE)?;
        put_u32(bytes, 4, self.flags, Self::SIZE)?;
        Ok(())
    }
}

/// One patch location in a submission's trailing list (`8` B): the KMD
/// writes the GPU address of `alloc_slot` at `patch_offset` in the NVCS
/// buffer before queueing it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct UmdPatchEntry {
    pub patch_offset: u32, // +0x00: byte offset into the NVCS buffer
    pub alloc_slot: u32,   // +0x04: index into the trailing handle list
}

impl Wire for UmdPatchEntry {
    const SIZE: usize = 8;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        Ok(Self {
            patch_offset: checked_read(le::u32_at(bytes, 0), bytes, Self::SIZE)?,
            alloc_slot: checked_read(le::u32_at(bytes, 4), bytes, Self::SIZE)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_u32(bytes, 0, self.patch_offset, Self::SIZE)?;
        put_u32(bytes, 4, self.alloc_slot, Self::SIZE)?;
        Ok(())
    }
}

/// Versioned capability blob the UMD queries through a
/// `D3DDDICB_QUERYADAPTERINFO`-style escape (`0x20` B).
///
/// Mirrors the shape of a `QueryAdapterInfo` reply (type + private-data
/// size + payload) reduced to fixed fields the host tests can assert.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct UmdCapsBlob {
    pub magic: u32,         // +0x00: `NVSC`
    pub version: u32,       // +0x04: `SUBMIT_ABI_VERSION`
    pub struct_size: u32,   // +0x08: must equal `Self::SIZE`
    pub caps_flags: u32,    // +0x0c: bit 0 = present supported
    pub max_allocs: u32,    // +0x10: 1..=`MAX_SUBMIT_ALLOCS`
    pub max_patches: u32,   // +0x14: 1..=`MAX_SUBMIT_PATCHES`
    pub max_cmd_bytes: u32, // +0x18: multiple of 4, 4..=`MAX_SUBMIT_CMD_BYTES`
    pub checksum: u32,      // +0x1c: FNV-1a over bytes `0x00..0x1c`
}

impl UmdCapsBlob {
    /// Reference caps the host tests and the validator default to.
    pub fn reference() -> Self {
        let mut v = Self {
            magic: UMD_CAPS_BLOB_MAGIC,
            version: SUBMIT_ABI_VERSION,
            struct_size: Self::SIZE as u32,
            caps_flags: 1,
            max_allocs: MAX_SUBMIT_ALLOCS as u32,
            max_patches: MAX_SUBMIT_PATCHES as u32,
            max_cmd_bytes: MAX_SUBMIT_CMD_BYTES,
            checksum: 0,
        };
        let mut buf = [0u8; Self::SIZE];
        let _ = v.encode_without_checksum(&mut buf);
        v.checksum = checksum_of(&buf[..Self::SIZE - 4]);
        v
    }

    fn encode_without_checksum(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        check(bytes, Self::SIZE)?;
        put_u32(bytes, 0x00, self.magic, Self::SIZE)?;
        put_u32(bytes, 0x04, self.version, Self::SIZE)?;
        put_u32(bytes, 0x08, self.struct_size, Self::SIZE)?;
        put_u32(bytes, 0x0c, self.caps_flags, Self::SIZE)?;
        put_u32(bytes, 0x10, self.max_allocs, Self::SIZE)?;
        put_u32(bytes, 0x14, self.max_patches, Self::SIZE)?;
        put_u32(bytes, 0x18, self.max_cmd_bytes, Self::SIZE)?;
        put_u32(bytes, 0x1c, self.checksum, Self::SIZE)?;
        Ok(())
    }

    /// True when magic, version, size, and checksum all match.
    pub fn verify(&self) -> bool {
        if self.magic != UMD_CAPS_BLOB_MAGIC
            || self.version != SUBMIT_ABI_VERSION
            || self.struct_size as usize != Self::SIZE
        {
            return false;
        }
        let mut wire = [0u8; Self::SIZE];
        if self.encode_without_checksum(&mut wire).is_err() {
            return false;
        }
        checksum_of(&wire[..Self::SIZE - 4]) == self.checksum
    }
}

impl Wire for UmdCapsBlob {
    const SIZE: usize = 0x20;

    fn decode(bytes: &[u8]) -> Result<Self, WireError> {
        check(bytes, Self::SIZE)?;
        let rd = |o: usize| checked_read(le::u32_at(bytes, o), bytes, Self::SIZE);
        Ok(Self {
            magic: rd(0x00)?,
            version: rd(0x04)?,
            struct_size: rd(0x08)?,
            caps_flags: rd(0x0c)?,
            max_allocs: rd(0x10)?,
            max_patches: rd(0x14)?,
            max_cmd_bytes: rd(0x18)?,
            checksum: rd(0x1c)?,
        })
    }

    fn encode(&self, bytes: &mut [u8]) -> Result<(), WireError> {
        self.encode_without_checksum(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{align_of, offset_of, size_of};

    #[test]
    fn layouts_are_explicit() {
        assert_eq!(size_of::<UmdDevicePrivate>(), 0x18);
        assert_eq!(align_of::<UmdDevicePrivate>(), 4);
        assert_eq!(offset_of!(UmdDevicePrivate, magic), 0x00);
        assert_eq!(offset_of!(UmdDevicePrivate, version), 0x04);
        assert_eq!(offset_of!(UmdDevicePrivate, node_ordinal), 0x08);
        assert_eq!(offset_of!(UmdDevicePrivate, engine_type), 0x0c);
        assert_eq!(offset_of!(UmdDevicePrivate, caps_flags), 0x10);
        assert_eq!(offset_of!(UmdDevicePrivate, checksum), 0x14);
        assert_eq!(UmdDevicePrivate::SIZE, 0x18);

        assert_eq!(size_of::<UmdAllocPrivate>(), 0x30);
        assert_eq!(align_of::<UmdAllocPrivate>(), 4);
        assert_eq!(offset_of!(UmdAllocPrivate, magic), 0x00);
        assert_eq!(offset_of!(UmdAllocPrivate, version), 0x04);
        assert_eq!(offset_of!(UmdAllocPrivate, width), 0x08);
        assert_eq!(offset_of!(UmdAllocPrivate, height), 0x0c);
        assert_eq!(offset_of!(UmdAllocPrivate, depth), 0x10);
        assert_eq!(offset_of!(UmdAllocPrivate, mip_levels), 0x14);
        assert_eq!(offset_of!(UmdAllocPrivate, format), 0x18);
        assert_eq!(offset_of!(UmdAllocPrivate, bind_flags), 0x1c);
        assert_eq!(offset_of!(UmdAllocPrivate, tiling), 0x20);
        assert_eq!(offset_of!(UmdAllocPrivate, size_lo), 0x24);
        assert_eq!(offset_of!(UmdAllocPrivate, size_hi), 0x28);
        assert_eq!(offset_of!(UmdAllocPrivate, checksum), 0x2c);
        assert_eq!(UmdAllocPrivate::SIZE, 0x30);

        // `cmd_gpu_va` forces 8-byte alignment; the tail pads 0x2c to 0x30.
        // The wire image is `SIZE` (0x2c) bytes; the padding is never encoded.
        assert_eq!(size_of::<UmdSubmitDesc>(), 0x30);
        assert_eq!(align_of::<UmdSubmitDesc>(), 8);
        assert_eq!(offset_of!(UmdSubmitDesc, magic), 0x00);
        assert_eq!(offset_of!(UmdSubmitDesc, version), 0x04);
        assert_eq!(offset_of!(UmdSubmitDesc, cmd_gpu_va), 0x08);
        assert_eq!(offset_of!(UmdSubmitDesc, cmd_len), 0x10);
        assert_eq!(offset_of!(UmdSubmitDesc, fence_value), 0x14);
        assert_eq!(offset_of!(UmdSubmitDesc, alloc_count), 0x18);
        assert_eq!(offset_of!(UmdSubmitDesc, patch_count), 0x1c);
        assert_eq!(offset_of!(UmdSubmitDesc, flags), 0x20);
        assert_eq!(offset_of!(UmdSubmitDesc, reserved), 0x24);
        assert_eq!(offset_of!(UmdSubmitDesc, checksum), 0x28);
        assert_eq!(UmdSubmitDesc::SIZE, 0x2c);

        assert_eq!(size_of::<UmdAllocHandle>(), 8);
        assert_eq!(offset_of!(UmdAllocHandle, handle), 0);
        assert_eq!(offset_of!(UmdAllocHandle, flags), 4);
        assert_eq!(UmdAllocHandle::SIZE, 8);

        assert_eq!(size_of::<UmdPatchEntry>(), 8);
        assert_eq!(offset_of!(UmdPatchEntry, patch_offset), 0);
        assert_eq!(offset_of!(UmdPatchEntry, alloc_slot), 4);
        assert_eq!(UmdPatchEntry::SIZE, 8);

        assert_eq!(size_of::<UmdCapsBlob>(), 0x20);
        assert_eq!(align_of::<UmdCapsBlob>(), 4);
        assert_eq!(offset_of!(UmdCapsBlob, magic), 0x00);
        assert_eq!(offset_of!(UmdCapsBlob, version), 0x04);
        assert_eq!(offset_of!(UmdCapsBlob, struct_size), 0x08);
        assert_eq!(offset_of!(UmdCapsBlob, caps_flags), 0x0c);
        assert_eq!(offset_of!(UmdCapsBlob, max_allocs), 0x10);
        assert_eq!(offset_of!(UmdCapsBlob, max_patches), 0x14);
        assert_eq!(offset_of!(UmdCapsBlob, max_cmd_bytes), 0x18);
        assert_eq!(offset_of!(UmdCapsBlob, checksum), 0x1c);
        assert_eq!(UmdCapsBlob::SIZE, 0x20);
    }

    #[test]
    fn builders_round_trip_and_verify() {
        let dev = UmdDevicePrivate::build(2, ENGINE_TYPE_3D, 0);
        assert!(dev.verify());
        let mut buf = [0u8; UmdDevicePrivate::SIZE];
        dev.encode(&mut buf).unwrap();
        assert_eq!(UmdDevicePrivate::decode(&buf).unwrap(), dev);

        let alloc = UmdAllocPrivate::build(UmdAllocParams {
            width: 64,
            height: 64,
            depth: 1,
            mip_levels: 1,
            format: FORMAT_B8G8R8A8_UNORM,
            bind_flags: BIND_RENDER_TARGET,
            tiling: TILING_TILED,
            size_bytes: 16384,
        })
        .unwrap();
        assert!(alloc.verify());
        assert_eq!(alloc.size_bytes(), 16384);
        let mut abuf = [0u8; UmdAllocPrivate::SIZE];
        alloc.encode(&mut abuf).unwrap();
        assert_eq!(UmdAllocPrivate::decode(&abuf).unwrap(), alloc);

        let sub = UmdSubmitDesc::build(0x1_0000_1000, 4096, 7, 2, 1, 0);
        assert!(sub.verify());
        let mut sbuf = [0u8; UmdSubmitDesc::SIZE];
        sub.encode(&mut sbuf).unwrap();
        assert_eq!(UmdSubmitDesc::decode(&sbuf).unwrap(), sub);

        let caps = UmdCapsBlob::reference();
        assert!(caps.verify());
        let mut cbuf = [0u8; UmdCapsBlob::SIZE];
        caps.encode(&mut cbuf).unwrap();
        assert_eq!(UmdCapsBlob::decode(&cbuf).unwrap(), caps);

        assert!(UmdAllocPrivate::build(UmdAllocParams {
            width: 64,
            height: 64,
            depth: 1,
            mip_levels: 1,
            format: FORMAT_UNKNOWN,
            bind_flags: BIND_SHADER_RESOURCE,
            tiling: TILING_LINEAR,
            size_bytes: 0,
        })
        .is_none());
    }

    #[test]
    fn checksum_detects_corruption() {
        let dev = UmdDevicePrivate::build(0, ENGINE_TYPE_COMPUTE, 0);
        let mut buf = [0u8; UmdDevicePrivate::SIZE];
        dev.encode(&mut buf).unwrap();
        for i in 0..UmdDevicePrivate::SIZE - 4 {
            let mut bad = buf;
            bad[i] ^= 0x01;
            let decoded = UmdDevicePrivate::decode(&bad).unwrap();
            assert!(!decoded.verify(), "byte {i} flip must break the checksum");
        }
        // Wrong magic / version fail even with a matching checksum shape.
        let mut bad_magic = dev;
        bad_magic.magic = 0;
        assert!(!bad_magic.verify());
        let mut bad_version = dev;
        bad_version.version = 0;
        assert!(!bad_version.verify());
    }

    #[test]
    fn short_buffers_fail_closed() {
        assert!(UmdDevicePrivate::decode(&[0u8; 1]).is_err());
        assert!(UmdAllocPrivate::decode(&[0u8; 8]).is_err());
        assert!(UmdSubmitDesc::decode(&[0u8; 8]).is_err());
        assert!(UmdAllocHandle::decode(&[0u8; 7]).is_err());
        assert!(UmdPatchEntry::decode(&[0u8; 7]).is_err());
        assert!(UmdCapsBlob::decode(&[0u8; 4]).is_err());
    }

    #[test]
    fn discriminant_tables_match_docs() {
        assert!(is_known_engine_type(ENGINE_TYPE_3D));
        assert!(is_known_engine_type(ENGINE_TYPE_COMPUTE));
        assert!(!is_known_engine_type(0));
        assert!(!is_known_engine_type(4));
        assert!(!is_known_engine_type(6));
        assert!(is_known_format(FORMAT_R8G8B8A8_UNORM));
        assert!(is_known_format(FORMAT_B8G8R8A8_UNORM));
        assert!(!is_known_format(29));
        assert!(is_known_bind_flags(
            BIND_RENDER_TARGET | BIND_SHADER_RESOURCE
        ));
        assert!(!is_known_bind_flags(0));
        assert!(!is_known_bind_flags(0x80));
    }
}
