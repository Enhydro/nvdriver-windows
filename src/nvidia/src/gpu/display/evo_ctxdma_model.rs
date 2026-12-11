#![forbid(unsafe_code)]

//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` display context-DMA / RAMHT /
//! instance-memory model for GA10x (G5-1 provision for G5-7 finding N1).
//!
//! N1: nothing builds the ctxdma/RAMHT objects the C67E scanout and
//! notifier path needs (`SET_CONTEXT_DMA_ISO` / `SET_CONTEXT_DMA_NOTIFIER`
//! handles must resolve in the display RAMHT), and the 64 KiB display
//! instance memory is a hard-coded VRAM block nothing reserves. This module
//! provides the pure half: the instance-memory requirement + exact
//! `WRITE_INST_MEM` encoder, the RAMHT hash/probe/entry model, the ctxdma
//! alloc/bind param encoders for both producer routes, the gv100 DMA
//! descriptor encoder, and an instmem carve planner. The KMD/VidMm half
//! (carving the block out of segment 0, choosing the producer route,
//! writing the entries) stays with G5-5 and the KMD lead.
//!
//! Two producer routes exist in open sources for the same consumer (the
//! display RAMHT in instance memory, read by physical RM):
//! - CPU-RM route (open `nvidia-modeset`): RM alloc `NV01_CONTEXT_DMA`
//!   (`0x02`) with `NV_CONTEXT_DMA_ALLOCATION_PARAMS`, then
//!   `NV0002_CTRL_CMD_BIND_CONTEXTDMA` (`0x20102`) per channel; RM writes
//!   the descriptor and RAMHT entry internally (`dispchnBindCtx_IMPL`).
//!   Teardown is alloc → bind → … → free; `UNBIND` exists but nvkms never
//!   calls it, and no pushbuffer unregister exists on any path (see X9).
//! - GSP route (nouveau): the host writes the 24-byte DMA descriptor and
//!   the 8-byte RAMHT entry directly into `disp->inst`; no RM object is
//!   created for the ctxdma. Whether GSP-RM also implements the
//!   alloc+bind controls for display is UNVERIFIED; both encoders are
//!   provided so either route is covered.
//!
//! Zero WDK pointers, zero MMIO/I/O, zero heap, zero unchecked indexing.
//!
//! Clean-room open-source provenance (evidence `[A]` static analysis,
//! `[V]` offline oracle tests below; never `[VM]`/`[H]`):
//! - `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080internal.h:904-913`
//!   (`NV2080_CTRL_CMD_INTERNAL_DISPLAY_WRITE_INST_MEM`, 24-byte params)
//! - `.../class/cl0002.h:42` (`NV01_CONTEXT_DMA = 0x02`)
//! - `.../nvos.h:1612-1619` (`NV_CONTEXT_DMA_ALLOCATION_PARAMS`, 32 B),
//!   `nvos.h:305-307,338-344,376-378` (`NVOS03_FLAGS_*`)
//! - `.../ctrl/ctrl0002.h:147-153,169` (`BIND_CONTEXTDMA 0x20102`,
//!   4-byte `{hChannel}` params; `UNBIND 0x20103`)
//! - `.../nv_memory_type.h:30-32` (`WRITECOMBINED = 2`)
//! - `.../swref/published/disp/v03_00/dev_disp.h:27-33` (HW channel
//!   numbers: core 0, win `1+i`, winim `33+i`, curs `73+i`)
//! - `open-gpu-kernel-modules/src/nvidia-modeset/src/nvkms-ctxdma.c`
//!   (`nvCtxDmaAlloc/Bind/Free`; bind retries once after syncpt GC)
//! - `.../nvkms-rm.c:2835-2838` (pushbuffer/notifier flags:
//!   `READ_WRITE|HASH_DISABLE`), `:5948-5976` (surface flags:
//!   `HASH_DISABLE|PTE_KIND_BL/PITCH`; bind to core + every layer),
//!   `:2932-3054` (`RmAllocEvoChannel`: notifier DMA with `TYPE_NOTIFIER`,
//!   pushbuffer DMA, `hObjectBuffer` set, offset 0, fail→free rollback),
//!   `:3066-3139` (`RmFreeEvoChannel`: bare channel free + DMA frees,
//!   no unregister of any kind)
//! - `linux-nouveau/.../nvkm/subdev/gsp/rm/r535/disp.c:1478-1497`
//!   (64 KiB VRAM `disp->inst` + `WRITE_INST_MEM`), `:1668-1670` (RAMHT
//!   in `disp->inst`), `:150-155` (`r535_dmac_bind` context word)
//! - `linux-nouveau/.../nvkm/core/ramht.c:30-99` (hash/probe/8-byte
//!   `[handle, context]` entries), `:141-162` (`ramht_new`: 8-byte
//!   entries, all `chid = -1`)
//! - `linux-nouveau/.../nvkm/engine/disp/ga102.c:135,150`
//!   (`ramht_size = 0x2000` on both bare-metal and GSP funcs)
//! - `linux-nouveau/.../nvkm/engine/dma/usergv100.c:38-60,105-117`
//!   (24-byte descriptor: flags0, `start>>8`, `limit>>8`; GA102 uses
//!   `gv100_dma`, `nvkm/engine/device/base.c:2329+`)

#[cfg(test)]
mod tests;

use core::mem::{offset_of, size_of};

// ---------------------------------------------------------------------------
// Display instance memory: requirement + WRITE_INST_MEM encoder
// ---------------------------------------------------------------------------

/// `NV2080_CTRL_CMD_INTERNAL_DISPLAY_WRITE_INST_MEM`: hands the display
/// instance-memory block to RM/GSP. // ctrl2080internal.h:904
pub const NV2080_CTRL_CMD_INTERNAL_DISPLAY_WRITE_INST_MEM: u32 = 0x2080_0A49;

/// Instance-memory block size nouveau allocates: 64 KiB.
/// // r535/disp.c:1481 (`nvkm_gpuobj_new(device, 0x10000, ...)`).
pub const DISP_INST_MEM_BYTES: u64 = 0x1_0000;
/// Instance-memory alignment: 64 KiB (size-aligned).
/// // r535/disp.c:1481.
pub const DISP_INST_MEM_ALIGN: u64 = 0x1_0000;
/// CPU cache attribute nouveau reports: write-combined.
/// // r535/disp.c:1493 + nv_memory_type.h:32.
pub const DISP_INST_MEM_CPU_CACHE_ATTR: u32 = 2;

/// Byte size of `NV2080_CTRL_INTERNAL_DISPLAY_WRITE_INST_MEM_PARAMS`.
pub const WRITE_INST_MEM_PARAMS_SIZE: usize = 24;

/// Byte-exact mirror of
/// `NV2080_CTRL_INTERNAL_DISPLAY_WRITE_INST_MEM_PARAMS`
/// (`ctrl2080internal.h:908-913`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayWriteInstMemParams {
    /// `+0`: GPU physical address (or IOVA) of the instance memory.
    pub inst_mem_phys_addr: u64,
    /// `+8`: size of the instance memory (64 KiB).
    pub inst_mem_size: u64,
    /// `+16`: `ADDR_FBMEM` (2) — nouveau rejects non-VRAM (`WARN_ON`).
    pub inst_mem_addr_space: u32,
    /// `+20`: `NV_MEMORY_WRITECOMBINED` (2).
    pub inst_mem_cpu_cache_attr: u32,
}

const _: () = assert!(size_of::<DisplayWriteInstMemParams>() == WRITE_INST_MEM_PARAMS_SIZE);
const _: () = assert!(offset_of!(DisplayWriteInstMemParams, inst_mem_phys_addr) == 0);
const _: () = assert!(offset_of!(DisplayWriteInstMemParams, inst_mem_size) == 8);
const _: () = assert!(offset_of!(DisplayWriteInstMemParams, inst_mem_addr_space) == 16);
const _: () = assert!(offset_of!(DisplayWriteInstMemParams, inst_mem_cpu_cache_attr) == 20);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstMemError {
    BufferTooSmall,
    UnalignedBase,
    BadSize,
    NotVram,
}

/// A validated display instance-memory block (N1 half (a)): what G5-5/VidMm
/// must reserve before `WRITE_INST_MEM` may be sent. Replaces the
/// hard-coded `0x0200_0000` with a caller-owned, validated reservation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayInstMem {
    pub phys_addr: u64,
}

impl DisplayInstMem {
    /// Reserves the nouveau-shaped block: 64 KiB, 64 KiB-aligned, VRAM
    /// (`addr_space` must be `ADDR_FBMEM`). Anything else fails closed.
    pub const fn reserve(
        phys_addr: u64,
        size_bytes: u64,
        addr_space: u32,
    ) -> Result<Self, InstMemError> {
        if phys_addr == 0 || !phys_addr.is_multiple_of(DISP_INST_MEM_ALIGN) {
            return Err(InstMemError::UnalignedBase);
        }
        if size_bytes != DISP_INST_MEM_BYTES {
            return Err(InstMemError::BadSize);
        }
        if addr_space != super::evo_channel_model::ADDR_FBMEM {
            return Err(InstMemError::NotVram);
        }
        Ok(Self { phys_addr })
    }

    pub const fn params(&self) -> DisplayWriteInstMemParams {
        DisplayWriteInstMemParams {
            inst_mem_phys_addr: self.phys_addr,
            inst_mem_size: DISP_INST_MEM_BYTES,
            inst_mem_addr_space: super::evo_channel_model::ADDR_FBMEM,
            inst_mem_cpu_cache_attr: DISP_INST_MEM_CPU_CACHE_ATTR,
        }
    }

    pub fn encode(&self, out: &mut [u8]) -> Result<usize, InstMemError> {
        let buf = out
            .get_mut(..WRITE_INST_MEM_PARAMS_SIZE)
            .ok_or(InstMemError::BufferTooSmall)?;
        buf.fill(0);
        let p = self.params();
        buf.get_mut(0..8)
            .ok_or(InstMemError::BufferTooSmall)?
            .copy_from_slice(&p.inst_mem_phys_addr.to_le_bytes());
        buf.get_mut(8..16)
            .ok_or(InstMemError::BufferTooSmall)?
            .copy_from_slice(&p.inst_mem_size.to_le_bytes());
        buf.get_mut(16..20)
            .ok_or(InstMemError::BufferTooSmall)?
            .copy_from_slice(&p.inst_mem_addr_space.to_le_bytes());
        buf.get_mut(20..24)
            .ok_or(InstMemError::BufferTooSmall)?
            .copy_from_slice(&p.inst_mem_cpu_cache_attr.to_le_bytes());
        Ok(WRITE_INST_MEM_PARAMS_SIZE)
    }
}

// ---------------------------------------------------------------------------
// Display RAMHT: hash, probe, entries (N1 half (b))
// ---------------------------------------------------------------------------

/// GA102 display RAMHT size: 8 KiB at instmem offset 0.
/// // ga102.c:135,150 (`ramht_size = 0x2000`).
pub const GA102_RAMHT_BYTES: usize = 0x2000;
/// RAMHT entry size: 8 bytes `[handle, context]`. // ramht.c:88-93.
pub const RAMHT_ENTRY_BYTES: usize = 8;
/// GA102 RAMHT entries: `0x2000 / 8 = 1024`. // ramht.c:152.
pub const GA102_RAMHT_ENTRIES: usize = GA102_RAMHT_BYTES / RAMHT_ENTRY_BYTES;
/// Hash width for 1024 entries: `order_base_2(1024) = 10`. // ramht.c:153.
pub const GA102_RAMHT_BITS: u32 = 10;

/// Hardware display channel numbers (`dev_disp.h:27-33`, v03_00 — the HAL
/// GA104 uses). These are the `chid` values hashed into RAMHT slots and
/// stored in entry context words (`chid << 25`).
pub const DISP_CHID_CORE: u32 = 0;
/// Window channel `i`: `1 + i`, `i < 32` (RM additionally requires the
/// `windowPresentMask` bit; `kdispGetChannelNum_v03_00`).
pub const fn disp_chid_window(instance: u32) -> Option<u32> {
    if instance < 32 {
        Some(1 + instance)
    } else {
        None
    }
}
/// WindowImm channel `i`: `33 + i`, `i < 32`.
pub const fn disp_chid_window_imm(instance: u32) -> Option<u32> {
    if instance < 32 {
        Some(33 + instance)
    } else {
        None
    }
}
/// Cursor channel `i`: `73 + i`, `i < 8` (head must exist).
pub const fn disp_chid_cursor(head: u32) -> Option<u32> {
    if head < 8 {
        Some(73 + head)
    } else {
        None
    }
}

/// Which channel kinds accept ctxdma binds on GSP: only core and window
/// carry a `.bind` op (`r535_core_func` / `r535_dmac_func`); WindowImm
/// (`r535_wimm_func`) and cursor (`r535_curs_func`) have none.
pub const fn channel_accepts_bind(kind: super::evo_channel_model::EvoChannelKind) -> bool {
    use super::evo_channel_model::EvoChannelKind;
    matches!(kind, EvoChannelKind::Core | EvoChannelKind::Window)
}

/// RAMHT hash mirror (`nvkm_ramht_hash`, ramht.c:30-41): fold the handle
/// in 10-bit chunks, then XOR `chid << 6`.
pub const fn ramht_hash(chid: u32, handle: u32) -> usize {
    let mut hash = 0u32;
    let mut h = handle;
    while h != 0 {
        hash ^= h & ((1 << GA102_RAMHT_BITS) - 1);
        h >>= GA102_RAMHT_BITS;
    }
    hash ^= chid << (GA102_RAMHT_BITS - 4);
    (hash & ((1 << GA102_RAMHT_BITS) - 1)) as usize
}

/// RAMHT context word mirror (`r535_dmac_bind` + `nvkm_ramht_update` with
/// `addr = -9`): `(chid << 25) | (rm_client & 0x3fff) | (inst_off << 9)`,
/// where `inst_off` is the bound DMA descriptor's instance-memory offset
/// (24-byte descriptors sub-allocated from the same 64 KiB block).
pub const fn ramht_context(chid: u32, rm_client: u32, inst_off: u32) -> u32 {
    (chid << 25) | (rm_client & 0x3fff) | (inst_off << 9)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RamhtError {
    Duplicate,
    Full,
    NotFound,
    ChannelMismatch,
}

/// One RAMHT slot: `chid < 0` marks free (`ramht_new` initialises all to
/// `-1`). `inst_off` is the bound descriptor's instmem offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RamhtSlot {
    pub chid: i32,
    pub handle: u32,
    pub inst_off: u32,
}

/// Host-side display RAMHT mirror: 1024 software slots plus the exact
/// 8-byte entry encoding written into instmem. Mirrors `nvkm_ramht_insert`
/// (dup → `-EEXIST`, linear probe, `-ENOSPC`), `nvkm_ramht_search`, and
/// `nvkm_ramht_remove` (free by cookie).
pub struct DisplayRamht {
    slots: [RamhtSlot; GA102_RAMHT_ENTRIES],
}

impl DisplayRamht {
    pub const fn new() -> Self {
        Self {
            slots: [RamhtSlot {
                chid: -1,
                handle: 0,
                inst_off: 0,
            }; GA102_RAMHT_ENTRIES],
        }
    }

    pub fn len(&self) -> usize {
        let mut n = 0;
        for slot in self.slots.iter() {
            if slot.chid >= 0 {
                n += 1;
            }
        }
        n
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Checked insert: refuses binds on channel kinds without a `.bind`
    /// op (WindowImm, cursor) with [`RamhtError::ChannelMismatch`].
    pub fn checked_insert(
        &mut self,
        kind: super::evo_channel_model::EvoChannelKind,
        chid: u32,
        handle: u32,
        inst_off: u32,
    ) -> Result<usize, RamhtError> {
        if !channel_accepts_bind(kind) {
            return Err(RamhtError::ChannelMismatch);
        }
        self.insert(chid, handle, inst_off)
    }

    /// Inserts `(chid, handle, inst_off)`; returns the slot cookie for
    /// [`Self::remove`]. Fails closed on duplicates and on a full table.
    pub fn insert(&mut self, chid: u32, handle: u32, inst_off: u32) -> Result<usize, RamhtError> {
        if handle == 0 {
            return Err(RamhtError::NotFound);
        }
        if self.search(chid, handle).is_some() {
            return Err(RamhtError::Duplicate);
        }
        let home = ramht_hash(chid, handle);
        let mut co = home;
        loop {
            let slot = match self.slots.get_mut(co) {
                Some(s) => s,
                None => return Err(RamhtError::Full),
            };
            if slot.chid < 0 {
                *slot = RamhtSlot {
                    chid: chid as i32,
                    handle,
                    inst_off,
                };
                return Ok(co);
            }
            co += 1;
            if co >= GA102_RAMHT_ENTRIES {
                co = 0;
            }
            if co == home {
                return Err(RamhtError::Full);
            }
        }
    }

    /// Finds the slot holding `(chid, handle)` (`nvkm_ramht_search`).
    pub fn search(&self, chid: u32, handle: u32) -> Option<usize> {
        let home = ramht_hash(chid, handle);
        let mut co = home;
        loop {
            let slot = self.slots.get(co)?;
            if slot.chid == chid as i32 && slot.handle == handle {
                return Some(co);
            }
            co += 1;
            if co >= GA102_RAMHT_ENTRIES {
                co = 0;
            }
            if co == home {
                return None;
            }
        }
    }

    /// Frees a slot by cookie (`nvkm_ramht_remove`).
    pub fn remove(&mut self, cookie: usize) -> Result<(), RamhtError> {
        let slot = self.slots.get_mut(cookie).ok_or(RamhtError::NotFound)?;
        if slot.chid < 0 {
            return Err(RamhtError::NotFound);
        }
        *slot = RamhtSlot {
            chid: -1,
            handle: 0,
            inst_off: 0,
        };
        Ok(())
    }

    /// Encodes the 8-byte instmem entry for `cookie`
    /// (`[handle, context]` at `cookie * 8`; `ramht.c:88-93`).
    pub fn encode_entry(
        &self,
        cookie: usize,
        rm_client: u32,
        out: &mut [u8],
    ) -> Result<usize, RamhtError> {
        let slot = self.slots.get(cookie).ok_or(RamhtError::NotFound)?;
        if slot.chid < 0 {
            return Err(RamhtError::NotFound);
        }
        let buf = out
            .get_mut(..RAMHT_ENTRY_BYTES)
            .ok_or(RamhtError::NotFound)?;
        buf.get_mut(0..4)
            .ok_or(RamhtError::NotFound)?
            .copy_from_slice(&slot.handle.to_le_bytes());
        let ctx = ramht_context(slot.chid as u32, rm_client, slot.inst_off);
        buf.get_mut(4..8)
            .ok_or(RamhtError::NotFound)?
            .copy_from_slice(&ctx.to_le_bytes());
        Ok(RAMHT_ENTRY_BYTES)
    }
}

impl Default for DisplayRamht {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Context-DMA objects: RM alloc params, flags, bind (N1 half (c))
// ---------------------------------------------------------------------------

/// Context-DMA object class on the CPU-RM route (`nvCtxDmaAlloc`).
/// // cl0002.h:42.
pub const NV01_CONTEXT_DMA: u32 = 0x02;
/// Bind a context DMA to a display channel (enters the DISP hash).
/// // ctrl0002.h:147.
pub const NV0002_CTRL_CMD_BIND_CONTEXTDMA: u32 = 0x20102;
/// Unbind exists (`ctrl0002.h:169`) but open nvkms never calls it:
/// teardown is bare ctxdma free. Provided for completeness, never sent.
pub const NV0002_CTRL_CMD_UNBIND_CONTEXTDMA: u32 = 0x20103;

/// Byte size of `NV_CONTEXT_DMA_ALLOCATION_PARAMS`.
pub const CTXDMA_ALLOC_PARAMS_SIZE: usize = 32;
/// Byte size of `NV0002_CTRL_BIND_CONTEXTDMA_PARAMS` (`{hChannel}`).
pub const CTXDMA_BIND_PARAMS_SIZE: usize = 4;

/// `NVOS03_FLAGS_ACCESS_READ_WRITE` (bits 1:0 = 0). // nvos.h:305-306.
pub const CTXDMA_ACCESS_READ_WRITE: u32 = 0x0;
/// `NVOS03_FLAGS_HASH_TABLE_DISABLE` (bit 29 = 1): display objects live
/// in the DISP hash via BIND, not the global hash. // nvos.h:376-378.
pub const CTXDMA_HASH_TABLE_DISABLE: u32 = 0x1 << 29;
/// `NVOS03_FLAGS_TYPE_NOTIFIER` (bit 20): set for notifier memory.
/// // nvos.h:343-344; nvkms-rm.c:2958-2961.
pub const CTXDMA_TYPE_NOTIFIER: u32 = 0x1 << 20;
/// `NVOS03_FLAGS_PTE_KIND_BL` (bits 17:16 = 01): block-linear surface.
/// // nvos.h:338-340; nvkms-rm.c:5953-5955.
pub const CTXDMA_PTE_KIND_BL: u32 = 0x1 << 16;
/// `NVOS03_FLAGS_PTE_KIND_PITCH` (bits 17:16 = 10): pitch surface.
/// // nvos.h:338-342; nvkms-rm.c:5956-5958.
pub const CTXDMA_PTE_KIND_PITCH: u32 = 0x2 << 16;

/// nvkms flag recipe for notifier memory ctxdmas:
/// `TYPE_NOTIFIER | READ_WRITE | HASH_DISABLE`. // nvkms-rm.c:2835-2838,
/// :2958-2961.
pub const fn ctxdma_flags_notifier() -> u32 {
    CTXDMA_TYPE_NOTIFIER | CTXDMA_ACCESS_READ_WRITE | CTXDMA_HASH_TABLE_DISABLE
}

/// nvkms flag recipe for pushbuffer memory ctxdmas:
/// `READ_WRITE | HASH_DISABLE`. // nvkms-rm.c:2835-2838.
pub const fn ctxdma_flags_pushbuffer() -> u32 {
    CTXDMA_ACCESS_READ_WRITE | CTXDMA_HASH_TABLE_DISABLE
}

/// nvkms flag recipe for scanout-surface (ISO) ctxdmas:
/// `HASH_DISABLE | PTE_KIND_BL|PITCH`. // nvkms-rm.c:5948-5959.
pub const fn ctxdma_flags_surface(block_linear: bool) -> u32 {
    CTXDMA_HASH_TABLE_DISABLE
        | if block_linear {
            CTXDMA_PTE_KIND_BL
        } else {
            CTXDMA_PTE_KIND_PITCH
        }
}

/// Byte-exact mirror of `NV_CONTEXT_DMA_ALLOCATION_PARAMS`
/// (`nvos.h:1612-1619`): sub-device, flags, backing-memory handle,
/// byte offset, inclusive byte limit.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CtxDmaAllocParams {
    /// `+0`: sub-device handle (`nvCtxDmaAlloc` passes 0 via zero-init).
    pub h_sub_device: u32,
    /// `+4`: `NVOS03_FLAGS_*` (recipes above).
    pub flags: u32,
    /// `+8`: backing memory object handle.
    pub h_memory: u32,
    /// `+16`: byte offset into the backing memory (nvkms: 0).
    pub offset: u64,
    /// `+24`: inclusive byte limit.
    pub limit: u64,
}

const _: () = assert!(size_of::<CtxDmaAllocParams>() == CTXDMA_ALLOC_PARAMS_SIZE);
const _: () = assert!(offset_of!(CtxDmaAllocParams, h_sub_device) == 0);
const _: () = assert!(offset_of!(CtxDmaAllocParams, flags) == 4);
const _: () = assert!(offset_of!(CtxDmaAllocParams, h_memory) == 8);
const _: () = assert!(offset_of!(CtxDmaAllocParams, offset) == 16);
const _: () = assert!(offset_of!(CtxDmaAllocParams, limit) == 24);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CtxDmaError {
    BufferTooSmall,
    ZeroMemoryHandle,
}

impl CtxDmaAllocParams {
    pub const fn new(h_memory: u32, flags: u32, limit: u64) -> Self {
        Self {
            h_sub_device: 0,
            flags,
            h_memory,
            offset: 0,
            limit,
        }
    }

    pub fn encode(&self, out: &mut [u8]) -> Result<usize, CtxDmaError> {
        if self.h_memory == 0 {
            return Err(CtxDmaError::ZeroMemoryHandle);
        }
        let buf = out
            .get_mut(..CTXDMA_ALLOC_PARAMS_SIZE)
            .ok_or(CtxDmaError::BufferTooSmall)?;
        buf.fill(0);
        buf.get_mut(0..4)
            .ok_or(CtxDmaError::BufferTooSmall)?
            .copy_from_slice(&self.h_sub_device.to_le_bytes());
        buf.get_mut(4..8)
            .ok_or(CtxDmaError::BufferTooSmall)?
            .copy_from_slice(&self.flags.to_le_bytes());
        buf.get_mut(8..12)
            .ok_or(CtxDmaError::BufferTooSmall)?
            .copy_from_slice(&self.h_memory.to_le_bytes());
        buf.get_mut(16..24)
            .ok_or(CtxDmaError::BufferTooSmall)?
            .copy_from_slice(&self.offset.to_le_bytes());
        buf.get_mut(24..32)
            .ok_or(CtxDmaError::BufferTooSmall)?
            .copy_from_slice(&self.limit.to_le_bytes());
        Ok(CTXDMA_ALLOC_PARAMS_SIZE)
    }
}

/// Encodes `NV0002_CTRL_BIND_CONTEXTDMA_PARAMS` (`{hChannel}`, 4 bytes).
/// // ctrl0002.h:151-153.
pub fn encode_ctxdma_bind(channel_handle: u32, out: &mut [u8]) -> Result<usize, CtxDmaError> {
    let buf = out
        .get_mut(..CTXDMA_BIND_PARAMS_SIZE)
        .ok_or(CtxDmaError::BufferTooSmall)?;
    buf.copy_from_slice(&channel_handle.to_le_bytes());
    Ok(CTXDMA_BIND_PARAMS_SIZE)
}

// ---------------------------------------------------------------------------
// gv100 DMA descriptor + instmem carve planner (GSP host-driven route)
// ---------------------------------------------------------------------------

/// DMA descriptor size: 24 bytes
/// (`flags0`, `start>>8`, `limit>>8`). // usergv100.c:38-60.
pub const DMAOBJ_DESC_BYTES: usize = 24;
/// DMA descriptor alignment in instmem: 16 (`nvkm_object_bind(..., 16, ...)`
/// from `ramht.c:70`).
pub const DMAOBJ_DESC_ALIGN: u64 = 16;

/// gv100 `flags0` mirror (`usergv100.c:105-117`): bit 20 when the kind is
/// nonzero, bit 6 when the page field is nonzero, bit 2 (rw) always, bits
/// 1:0 = target (VRAM 1, PCI 2, PCI_NOSNOOP 3).
pub const fn dmaobj_flags0(kind_nonzero: bool, page_nonzero: bool, target: u32) -> Option<u32> {
    if target < 1 || target > 3 {
        return None;
    }
    let mut f = 0x4u32;
    if kind_nonzero {
        f |= 0x0010_0000;
    }
    if page_nonzero {
        f |= 0x40;
    }
    Some(f | target)
}

/// A validated DMA range for one descriptor: 256-byte aligned start
/// (`>>8` exact) with `start <= limit`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DmaobjRange {
    pub start: u64,
    pub limit: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmaobjError {
    BufferTooSmall,
    UnalignedStart,
    InvertedRange,
    BadTarget,
}

impl DmaobjRange {
    pub const fn new(start: u64, limit: u64) -> Result<Self, DmaobjError> {
        if start & 0xFF != 0 {
            return Err(DmaobjError::UnalignedStart);
        }
        if start > limit {
            return Err(DmaobjError::InvertedRange);
        }
        Ok(Self { start, limit })
    }

    /// Encodes the 24-byte descriptor (`usergv100.c:47-60`).
    pub fn encode(&self, flags0: u32, out: &mut [u8]) -> Result<usize, DmaobjError> {
        let buf = out
            .get_mut(..DMAOBJ_DESC_BYTES)
            .ok_or(DmaobjError::BufferTooSmall)?;
        buf.fill(0);
        let start = self.start >> 8;
        let limit = self.limit >> 8;
        buf.get_mut(0..4)
            .ok_or(DmaobjError::BufferTooSmall)?
            .copy_from_slice(&flags0.to_le_bytes());
        buf.get_mut(4..12)
            .ok_or(DmaobjError::BufferTooSmall)?
            .copy_from_slice(&start.to_le_bytes());
        buf.get_mut(12..20)
            .ok_or(DmaobjError::BufferTooSmall)?
            .copy_from_slice(&limit.to_le_bytes());
        Ok(DMAOBJ_DESC_BYTES)
    }
}

/// Carves the 64 KiB instance-memory block the way nouveau lays it out:
/// the 8 KiB RAMHT at offset 0, then 24-byte DMA descriptors at 16-byte
/// alignment (`nvkm_gpuobj_new` sub-allocations from `disp->inst`).
/// Pure bump planner: the caller performs the writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InstMemCarve {
    next: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CarveError {
    OutOfSpace,
}

impl InstMemCarve {
    /// Starts a fresh carve: RAMHT occupies `[0, 0x2000)`.
    pub const fn new() -> Self {
        Self {
            next: GA102_RAMHT_BYTES as u64,
        }
    }

    /// Reserves one 24-byte DMA descriptor slot; returns its instmem
    /// offset (the RAMHT `inst_off` for this object). Offsets never exceed
    /// the 64 KiB block, so the `u32` return is exact.
    pub const fn alloc_desc(&mut self) -> Result<u32, CarveError> {
        let aligned = (self.next + DMAOBJ_DESC_ALIGN - 1) & !(DMAOBJ_DESC_ALIGN - 1);
        let end = match aligned.checked_add(DMAOBJ_DESC_BYTES as u64) {
            Some(e) => e,
            None => return Err(CarveError::OutOfSpace),
        };
        if end > DISP_INST_MEM_BYTES {
            return Err(CarveError::OutOfSpace);
        }
        self.next = end;
        Ok(aligned as u32)
    }

    pub const fn used_bytes(&self) -> u64 {
        self.next
    }
}

impl Default for InstMemCarve {
    fn default() -> Self {
        Self::new()
    }
}

// ---------------------------------------------------------------------------
// Segment carve decision + gate-5 handle map (KMD wiring glue)
// ---------------------------------------------------------------------------

/// Minimum reported VRAM size that can host the carve: 128 KiB (64 KiB
/// usable + 64 KiB instmem). Realistic BAR1 apertures (≥ 16 MiB) exceed
/// this by orders of magnitude; anything smaller fails closed.
pub const MIN_CARVEABLE_VRAM_BYTES: u64 = 0x2_0000;

/// Carved layout: the usable bytes the KMD reports to VidMm plus the
/// instance-memory block placed directly above them (still inside the
/// BAR1 window, so the host can write RAMHT entries and descriptors).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InstmemSegmentCarve {
    /// Bytes reported to VidMm (`reported - 64 KiB`).
    pub usable_bytes: u64,
    /// Byte offset of the instmem block within the aperture (`usable`).
    pub inst_base_off: u64,
    /// GPU physical address of the instmem block (`bar1_phys + usable`).
    pub inst_phys_addr: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentCarveError {
    TooSmall,
    UnalignedSize,
    UnalignedBar,
    Overflow,
}

/// Carves the display instance-memory block off the TOP of the reported
/// VRAM segment (N1 decision: carve, not reserve, not hard-code).
///
/// Rationale: VidMm owns placement and the KMD only reports geometry, so
/// the KMD-side equivalent of nouveau's allocator reservation is to place
/// the block outside the reported range — no allocator path, ordering
/// assumption, or never-free special case can then overlap it. Carving
/// from the top keeps the BAR1 base (and its CPU mapping) intact and the
/// block itself BAR1-visible for host RAMHT/descriptor writes. The carve
/// is static (segments are reported once at adapter init): 64 KiB always
/// reserved, whether or not gate 5 runs.
///
/// Fails closed unless `reported` is ≥ 128 KiB and 64 KiB-aligned and
/// `bar1_phys` is 64 KiB-aligned (PCI BARs sized ≥ 1 MiB satisfy this).
pub const fn carve_instmem_from_reported(
    reported_bytes: u64,
    bar1_phys: u64,
) -> Result<InstmemSegmentCarve, SegmentCarveError> {
    if reported_bytes < MIN_CARVEABLE_VRAM_BYTES {
        return Err(SegmentCarveError::TooSmall);
    }
    if !reported_bytes.is_multiple_of(DISP_INST_MEM_ALIGN) {
        return Err(SegmentCarveError::UnalignedSize);
    }
    if !bar1_phys.is_multiple_of(DISP_INST_MEM_ALIGN) {
        return Err(SegmentCarveError::UnalignedBar);
    }
    let usable = reported_bytes - DISP_INST_MEM_BYTES;
    match bar1_phys.checked_add(usable) {
        Some(inst_phys_addr) => Ok(InstmemSegmentCarve {
            usable_bytes: usable,
            inst_base_off: usable,
            inst_phys_addr,
        }),
        None => Err(SegmentCarveError::Overflow),
    }
}

/// Cross-model gate-5 handle identity: the five handles the KMD programs
/// must be exactly the objects bound in RAMHT (KMD design field
/// invariants). Sync handles may repeat across channels — RAMHT keys are
/// `(chid, handle)` (nouveau binds `0xF0000000` under every channel) —
/// but the window's notifier and ISO handles share chid `1+w` and must
/// differ, and G5-2 requires the two notifier slots to differ.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gate5HandleMap {
    pub core_channel: u32,
    pub window_channel: u32,
    pub window_instance: u32,
    pub core_sync: super::evo_channel_model::NotifierCtxDma,
    pub core_record: u8,
    pub window_sync: super::evo_channel_model::NotifierCtxDma,
    pub window_record: u8,
    pub iso: super::evo_channel_model::IsoCtxDma,
}

/// Verified map: the channel ids plus the RAMHT chids the KMD must use
/// for the three binds (core sync under chid 0; window sync + ISO under
/// chid `1+w`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifiedGate5Handles {
    pub core_chid: u32,
    pub window_chid: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleMapError {
    BadCoreChannel,
    BadWindowChannel,
    ZeroHandle,
    WindowHandleCollision,
    SameNotifierSlot,
    BadSyncBinding,
    BadIsoBinding,
}

pub fn verify_gate5_handle_map(
    map: &Gate5HandleMap,
) -> Result<VerifiedGate5Handles, HandleMapError> {
    use super::evo_channel_model::{
        channel_handle, DMA_ACCESS_RDWR, DMA_TARGET_VRAM, NVC67D_CORE_CHANNEL_DMA,
        NVC67E_WINDOW_CHANNEL_DMA,
    };
    if map.core_channel != channel_handle(NVC67D_CORE_CHANNEL_DMA, 0) {
        return Err(HandleMapError::BadCoreChannel);
    }
    if map.window_instance >= 32
        || map.window_channel != channel_handle(NVC67E_WINDOW_CHANNEL_DMA, map.window_instance)
    {
        return Err(HandleMapError::BadWindowChannel);
    }
    if map.core_sync.handle == 0 || map.window_sync.handle == 0 || map.iso.handle == 0 {
        return Err(HandleMapError::ZeroHandle);
    }
    // Same-chid collision: window binds sync + ISO under one chid.
    if map.window_sync.handle == map.iso.handle {
        return Err(HandleMapError::WindowHandleCollision);
    }
    // G5-2 slot inequality (handle, target, access, range, record).
    if map.core_sync == map.window_sync && map.core_record == map.window_record {
        return Err(HandleMapError::SameNotifierSlot);
    }
    for sync in [&map.core_sync, &map.window_sync] {
        if sync.target != DMA_TARGET_VRAM
            || sync.access != DMA_ACCESS_RDWR
            || sync.start > sync.limit
        {
            return Err(HandleMapError::BadSyncBinding);
        }
    }
    if map.iso.target != DMA_TARGET_VRAM
        || map.iso.access != DMA_ACCESS_RDWR
        || map.iso.start > map.iso.limit
    {
        return Err(HandleMapError::BadIsoBinding);
    }
    Ok(VerifiedGate5Handles {
        core_chid: DISP_CHID_CORE,
        window_chid: 1 + map.window_instance,
    })
}

// ---------------------------------------------------------------------------
// Lifecycle order (both routes converge here)
// ---------------------------------------------------------------------------

/// Bring-up order for one bound object (nvkms `RmAllocEvoChannel` +
/// `nvRmAllocAndBindSurfaceDescriptor`; nouveau `chan_child_new` + GSP
/// `set_pushbuf`/`dmac_alloc` + `bind`): (1) reserve/allocate backing
/// memory (pushbuffer/notifier/surface); (2) CPU-RM route: RM alloc
/// `NV01_CONTEXT_DMA`, then BIND per channel (core + every layer for
/// surfaces) — GSP route: carve a DMA descriptor slot, write the
/// descriptor, insert the RAMHT entry; (3) program the handle into the
/// method stream (`SET_CONTEXT_DMA_NOTIFIER` / `SET_CONTEXT_DMA_ISO` +
/// `SET_OFFSET`).
/// Teardown is the exact reverse: free the channel first (which on CPU-RM
/// unbinds all its ctxdmas, `dispchnDestruct_IMPL`), then free the ctxdma
/// and backing memory. No UNBIND and no pushbuffer unregister is ever
/// sent (X9). Syncpt-bound ctxdmas additionally require every using
/// channel to be idle before free (`GarbageCollectSyncpts`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CtxDmaPhase {
    BackingAllocated,
    CtxDmaAllocated,
    Bound,
    IdleVerified,
    Freed,
}

impl CtxDmaPhase {
    /// Next legal phase; `None` rejects skips and repeats.
    pub const fn advance(self) -> Option<Self> {
        match self {
            Self::BackingAllocated => Some(Self::CtxDmaAllocated),
            Self::CtxDmaAllocated => Some(Self::Bound),
            Self::Bound => Some(Self::IdleVerified),
            Self::IdleVerified => Some(Self::Freed),
            Self::Freed => None,
        }
    }
}
