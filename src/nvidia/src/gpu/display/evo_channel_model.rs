#![forbid(unsafe_code)]

//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` NvDisplay (EVO) channel
//! allocation model for GA10x (`C67x`) over GSP-RM.
//!
//! Covers the exact RM object sequence nouveau performs on the R570 GSP
//! path: display-common (`0x73`) + display-root (`0xC670`) allocation,
//! per-channel pushbuffer registration
//! (`NV2080_CTRL_CMD_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER`), core
//! (`0xC67D`) / window (`0xC67E`) DMA channel allocation, cursor
//! (`0xC67A`) PIO channel allocation, teardown order with rollback, user
//! channel (PUT/GET) control-page semantics, and the notifier/ISO
//! context-DMA descriptors the KMS layer binds afterwards.
//!
//! Zero WDK pointers, zero MMIO/I/O, zero heap, zero unchecked indexing.
//! The caller owns DMA allocation, BAR0 mapping, submission, and IRQ.
//!
//! Clean-room open-source provenance (evidence `[A]` static analysis,
//! `[V]` offline oracle tests below; never `[VM]`/`[H]`):
//! - `open-gpu-kernel-modules/src/common/sdk/nvidia/inc/class/clc670.h`
//!   (`NVC670_DISPLAY`, `NVC670_ALLOCATION_PARAMETERS`, lines 32-40)
//! - `.../class/clc67d.h` (`NVC67D_*` PUT/GET/notifier, lines 32, 76-79,
//!   126-135), `.../class/clc67e.h` (window, lines 32, 49-52, 119-125,
//!   179-181), `.../class/clc67b.h:32` (WindowImm), `.../class/clc67a.h:31`
//!   (cursor PIO), `.../class/cl0073.h:32` (`NV04_DISPLAY_COMMON`)
//! - `.../nvos.h` (`ChannelPBSize` lines 2876-2883,
//!   `NV50VAIO_CHANNELDMA_ALLOCATION_PARAMETERS` lines 2885-2902,
//!   `NV50VAIO_CHANNELPIO_ALLOCATION_PARAMETERS` lines 2904-2910)
//! - `.../ctrl/ctrl2080/ctrl2080internal.h`
//!   (`NV2080_CTRL_CMD_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER` line 1399,
//!   params struct lines 1403-1414)
//! - `.../nvtypes.h` (`NvHandle` line 268, `NvBool` line 272,
//!   `NV_DECLARE_ALIGNED` line 515)
//! - `open-gpu-kernel-modules/src/nvidia/generated/g_kern_disp_nvoc.h`
//!   (`PBTARGETAPERTURE` lines 1292-1298; GA10x HAL routing lines 572-579)
//! - `open-gpu-kernel-modules/src/nvidia/src/kernel/gpu/disp/disp_channel.c`
//!   (alloc-param parsing lines 49-104, destructor lines 514-645,
//!   pushbuffer translation lines 829-908)
//! - `.../gpu/disp/arch/v03/kern_disp_0300.c`
//!   (`kdispGetPBTargetAperture_v03_00`, lines 407-431)
//! - `linux-nouveau/.../nvkm/subdev/gsp/rm/r570/disp.c`
//!   (`r570_dmac_alloc` lines 15-31, `r570_disp_chan_set_pushbuf`
//!   lines 34-77), `.../r535/disp.c` (`r535_chan_user` lines 46-59,
//!   `r535_curs_init` lines 115-133, `r535_dmac_init` lines 184-196,
//!   `r535_disp_init` lines 1423-1432)
//! - `linux-nouveau/.../dispnv50/disp.c` (`nv50_dmac_create` lines 231-325),
//!   `dispnv50/wndw.c` (ISO ctxdma lines 57-115),
//!   `dispnv50/corec37d.c` (notifier arm/wait lines 82-101),
//!   `include/nvhw/class/cl507c.h` (PUT/GET `11:2` lines 60-63)
//!
//! Seams with the sibling gate-5 models (main `86baf4a`, all `[A]`):
//! - G5-2 `evo_method_stream::{NotifierSlot, LinearXrgb}` *reference* the
//!   objects described here by handle: their `context_dma` is a
//!   [`NotifierCtxDma::handle`] / [`IsoCtxDma::handle`], their
//!   `record_index` selects the `slot * 16` byte offset of
//!   [`NotifierCtxDma::for_slot`], and their `byte_offset` is programmed
//!   as `SET_OFFSET(0) = addr >> 8`.
//! - G5-3 `gate5_rm_sequence_model::Nvc670AllocParams` carries the same 12
//!   bytes as [`DisplayRootAllocParams`]; the two definitions are pinned
//!   byte-identical by `cross_root_params_agree_with_g5_3`. The GSP-RM
//!   question it leaves open (GATE5_RM_SEQUENCE.md OQ-5, "whether GSP-RM
//!   expects them at all") is answered here: the GSP path allocates the
//!   root with zero params (`r535_disp_init`).
//! - G5-5 `vram_vaspace_model::ScanoutAlloc` owns VRAM placement +
//!   residency and deliberately excludes the ISO handle; [`IsoCtxDma`] is
//!   the RM binding descriptor for that handle.
//! - G5-6 `gate5_rollback_model` unwinds Window-then-Core, the same order
//!   as [`EvoChannelSequencer::tear_down`]; this module is gate-agnostic
//!   (the KMD applies `evo_gate_model` / `hw_gate` before executing).

#[cfg(test)]
mod tests;

use core::mem::{offset_of, size_of};

// ---------------------------------------------------------------------------
// Verified open-header class IDs and control command
// ---------------------------------------------------------------------------

/// Display root class, GA10x (`GA102_DISP`). // clc670.h:32
pub const NVC670_DISPLAY: u32 = 0xC670;
/// Core DMA channel class, GA10x. // clc67d.h:32
pub const NVC67D_CORE_CHANNEL_DMA: u32 = 0xC67D;
/// Window DMA channel class, GA10x. // clc67e.h:32
pub const NVC67E_WINDOW_CHANNEL_DMA: u32 = 0xC67E;
/// Window-imm DMA channel class, GA10x. // clc67b.h:32
pub const NVC67B_WINDOW_IMM_CHANNEL_DMA: u32 = 0xC67B;
/// Cursor/imm PIO channel class, GA10x. // clc67a.h:31
pub const NVC67A_CURSOR_IMM_CHANNEL_PIO: u32 = 0xC67A;
/// Display-common object class (the `0x73` object, *not* NV50-named in the
/// header). // cl0073.h:32
pub const NV04_DISPLAY_COMMON: u32 = 0x73;
/// GSP-internal subdevice control that carries the pushbuffer registration
/// for one display channel. // ctrl2080internal.h:1399
pub const NV2080_CTRL_CMD_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER: u32 = 0x2080_0A58;

// ---------------------------------------------------------------------------
// Verified open-header DMA control registers and channel methods
// ---------------------------------------------------------------------------

/// Core user-channel PUT register (byte offset within the control page), and
/// the DMA PUT pointer is the 10-bit field at `11:2` on the wire (`cl507c.h`
/// user view; `clc67d.h` describes the same 10 significant bits as `9:0`).
/// // clc67d.h:76, cl507c.h:60-61
pub const NVC67D_PUT: u32 = 0x00;
/// Core user-channel GET register. // clc67d.h:78, cl507c.h:62-63
pub const NVC67D_GET: u32 = 0x04;
/// Window user-channel PUT register. // clc67e.h:49
pub const NVC67E_PUT: u32 = 0x00;
/// Window user-channel GET register. // clc67e.h:51
pub const NVC67E_GET: u32 = 0x04;
/// Core `SET_CONTEXT_DMA_NOTIFIER` method. // clc67d.h:126
pub const NVC67D_SET_CONTEXT_DMA_NOTIFIER: u32 = 0x0208;
/// Core `SET_NOTIFIER_CONTROL` method. // clc67d.h:128
pub const NVC67D_SET_NOTIFIER_CONTROL: u32 = 0x020C;
/// Window `SET_CONTEXT_DMA_NOTIFIER` method. // clc67e.h:119
pub const NVC67E_SET_CONTEXT_DMA_NOTIFIER: u32 = 0x021C;
/// Window `SET_NOTIFIER_CONTROL` method. // clc67e.h:121
pub const NVC67E_SET_NOTIFIER_CONTROL: u32 = 0x0220;
/// Window `SET_CONTEXT_DMA_ISO(b)` method, instance 0. The header defines
/// `(0x240 + (b)*4)`; only plane 0 is modelled. // clc67e.h:179
pub const NVC67E_SET_CONTEXT_DMA_ISO: u32 = 0x0240;
/// Window `SET_OFFSET(b)` method, instance 0 (`0x260 + (b)*4`).
/// // clc67e.h:181
pub const NVC67E_SET_OFFSET: u32 = 0x0260;

// ---------------------------------------------------------------------------
// Pushbuffer aperture / size codes (`PBTARGETAPERTURE`, `ChannelPBSize`)
// ---------------------------------------------------------------------------

/// System-memory address space. // ctrl0080fb.h:171 (via channel_alloc_model)
pub const ADDR_SYSMEM: u32 = 1;
/// Framebuffer address space. // ctrl0080fb.h:172 (via channel_alloc_model)
pub const ADDR_FBMEM: u32 = 2;

/// Pushbuffer target aperture: IOVA. // g_kern_disp_nvoc.h:1295
pub const PB_TARGET_IOVA: u32 = 0;
/// Pushbuffer target aperture: NVM (VRAM). // g_kern_disp_nvoc.h:1296
pub const PB_TARGET_PHYS_NVM: u32 = 1;
/// Pushbuffer target aperture: non-coherent PCI sysmem.
/// // g_kern_disp_nvoc.h:1297
pub const PB_TARGET_PHYS_PCI: u32 = 2;
/// Pushbuffer target aperture: coherent PCI sysmem.
/// // g_kern_disp_nvoc.h:1298
pub const PB_TARGET_PHYS_PCI_COHERENT: u32 = 3;

/// Pushbuffer size code for a 4 KiB ring. // nvos.h:2878
pub const CHANNEL_PB_SIZE_4KB: u32 = 0;
/// Pushbuffer size code for an 8 KiB ring. // nvos.h:2879
pub const CHANNEL_PB_SIZE_8KB: u32 = 1;
/// Pushbuffer size code for a 16 KiB ring. // nvos.h:2880
pub const CHANNEL_PB_SIZE_16KB: u32 = 2;
/// Pushbuffer size code for a 32 KiB ring. // nvos.h:2881
pub const CHANNEL_PB_SIZE_32KB: u32 = 3;
/// Pushbuffer size code for a 64 KiB ring. // nvos.h:2882
pub const CHANNEL_PB_SIZE_64KB: u32 = 4;

/// `CONNECT_PB_AT_GRAB` = YES (connect the pushbuffer when the channel is
/// grabbed). This is the zero value nouveau sends. // nvos.h:2897-2898
pub const CONNECT_PB_AT_GRAB_YES: u32 = 0;
/// `CONNECT_PB_AT_GRAB` = NO (bit 1 set). // nvos.h:2897,2899
pub const CONNECT_PB_AT_GRAB_NO: u32 = 0x2;

/// Byte size of `NV50VAIO_CHANNELDMA_ALLOCATION_PARAMETERS` (36 bytes of
/// fields plus 4 bytes of C tail padding to the 8-byte alignment).
/// Verified with `gcc` against the real `nvos.h`.
pub const CHANNEL_DMA_ALLOC_PARAMS_SIZE: usize = 40;
/// Byte size of `NV50VAIO_CHANNELPIO_ALLOCATION_PARAMETERS`.
pub const CHANNEL_PIO_ALLOC_PARAMS_SIZE: usize = 16;
/// Byte size of `NV2080_CTRL_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER_PARAMS`
/// (52 bytes of fields plus 4 bytes of C tail padding).
pub const PUSHBUFFER_PARAMS_SIZE: usize = 56;
/// Byte size of `NVC670_ALLOCATION_PARAMETERS` (documented only: the GSP
/// path allocates the display root with zero params).
pub const DISPLAY_ROOT_ALLOC_PARAMS_SIZE: usize = 12;

// ---------------------------------------------------------------------------
// Exact wire layouts (`#[repr(C)]` mirrors of the open structs)
// ---------------------------------------------------------------------------

/// Byte-exact mirror of `NV50VAIO_CHANNELDMA_ALLOCATION_PARAMETERS`
/// (`nvos.h:2885-2902`). `#[repr(C)]` with the `u64` control pointer
/// reproduces the C alignment (8) and tail padding (`sizeof` 40).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelDmaAllocParams {
    /// `+0`: channel instance (core always 0; window/cursor per head).
    pub channel_instance: u32,
    /// `+4`: pushbuffer context-DMA handle. Always 0 on the GSP path: the
    /// pushbuffer arrives via the internal pushbuffer control instead
    /// (`r570_dmac_alloc` never sets it).
    pub h_object_buffer: u32,
    /// `+8`: error-notifier context-DMA handle. RM explicitly ignores it
    /// (`disp_channel.c:84-87`: "not used in Display channel allocation").
    /// Always 0.
    pub h_object_notify: u32,
    /// `+12`: initial PUT/GET offset. 0 on a fresh channel; nouveau passes
    /// the saved PUT across suspend/resume (`r535_dmac_init`).
    pub offset: u32,
    /// `+16`: user virtual address of the UDISP GET/PUT registers
    /// (CPU-RM mapping aid). 0 on the GSP path.
    pub p_control: u64,
    /// `+24`: bit `1:1` is `CONNECT_PB_AT_GRAB` (0 = YES). Nouveau sends 0.
    pub flags: u32,
    /// `+28`: `ChannelPBSize` code (0 = 4 KiB). RM requires
    /// `2^(v+12)-1 <= pushbuffer.limit` (`disp_channel.c:886-893`).
    pub channel_pb_size: u32,
    /// `+32`: one-hot sub-device id. R570 sends `BIT(0)`; R535 sent 0.
    pub sub_device_id: u32,
}

/// Byte-exact mirror of `NV50VAIO_CHANNELPIO_ALLOCATION_PARAMETERS`
/// (`nvos.h:2904-2910`): the cursor (`0xC67A`) alloc params.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelPioAllocParams {
    /// `+0`: channel instance (cursor: head index).
    pub channel_instance: u32,
    /// `+4`: ignored by RM like the DMA twin (`disp_channel.c:99-102`).
    pub h_object_notify: u32,
    /// `+8`: control-region virtual address. 0 on the GSP path.
    pub p_control: u64,
}

/// Byte-exact mirror of
/// `NV2080_CTRL_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER_PARAMS`
/// (`ctrl2080internal.h:1403-1414`). The `u64` fields reproduce the C
/// padding (`+4` gap, `+37..40` gap) and tail padding (`sizeof` 56).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayChannelPushbufferParams {
    /// `+0`: `ADDR_SYSMEM` (1) or `ADDR_FBMEM` (2).
    pub address_space: u32,
    /// `+8`: pushbuffer physical address.
    pub physical_addr: u64,
    /// `+16`: inclusive byte limit (`size - 1`; `0xFFF` for 4 KiB).
    pub limit: u64,
    /// `+24`: 1 when the backing memory is cache-coherent.
    pub cache_snoop: u32,
    /// `+28`: external channel class id (`0xC67D`/`0xC67E`/...).
    pub hclass: u32,
    /// `+32`: channel instance.
    pub channel_instance: u32,
    /// `+36`: `NvBool` (1 byte). 1 for DMA channels, 0 for the PIO
    /// cursor class (`r570_disp_chan_set_pushbuf`: `valid` is 0 when
    /// `(oclass & 0xFF) == 0x7A`).
    pub valid: u8,
    /// `+40`: `PBTARGETAPERTURE` code. R570 resolves it from
    /// `(address_space, cache_snoop)` exactly like
    /// `kdispGetPBTargetAperture_v03_00`; R535 left it 0 (IOVA).
    pub pb_target_aperture: u32,
    /// `+44`: `ChannelPBSize` code (0 = 4 KiB).
    pub channel_pb_size: u32,
    /// `+48`: one-hot sub-device id (`BIT(0)` on R570).
    pub sub_device_id: u32,
}

/// Layout mirror of `NVC670_ALLOCATION_PARAMETERS` (`clc670.h:36-40`).
/// Documented for completeness: the GSP path allocates the display root
/// with **zero** params (`r535_disp_init`), so this struct is never sent.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayRootAllocParams {
    /// Number of HEADs in this chip/display.
    pub num_heads: u32,
    /// Number of SORs in this chip/display.
    pub num_sors: u32,
    /// Number of DSIs in this chip/display.
    pub num_dsis: u32,
}

// Compile-time layout proofs. Offsets verified with `gcc` against the real
// open headers (see the crate docs); these asserts pin the Rust mirrors.
const _: () = assert!(size_of::<ChannelDmaAllocParams>() == CHANNEL_DMA_ALLOC_PARAMS_SIZE);
const _: () = assert!(offset_of!(ChannelDmaAllocParams, channel_instance) == 0);
const _: () = assert!(offset_of!(ChannelDmaAllocParams, h_object_buffer) == 4);
const _: () = assert!(offset_of!(ChannelDmaAllocParams, h_object_notify) == 8);
const _: () = assert!(offset_of!(ChannelDmaAllocParams, offset) == 12);
const _: () = assert!(offset_of!(ChannelDmaAllocParams, p_control) == 16);
const _: () = assert!(offset_of!(ChannelDmaAllocParams, flags) == 24);
const _: () = assert!(offset_of!(ChannelDmaAllocParams, channel_pb_size) == 28);
const _: () = assert!(offset_of!(ChannelDmaAllocParams, sub_device_id) == 32);
const _: () = assert!(size_of::<ChannelPioAllocParams>() == CHANNEL_PIO_ALLOC_PARAMS_SIZE);
const _: () = assert!(offset_of!(ChannelPioAllocParams, channel_instance) == 0);
const _: () = assert!(offset_of!(ChannelPioAllocParams, h_object_notify) == 4);
const _: () = assert!(offset_of!(ChannelPioAllocParams, p_control) == 8);
const _: () = assert!(size_of::<DisplayChannelPushbufferParams>() == PUSHBUFFER_PARAMS_SIZE);
const _: () = assert!(offset_of!(DisplayChannelPushbufferParams, address_space) == 0);
const _: () = assert!(offset_of!(DisplayChannelPushbufferParams, physical_addr) == 8);
const _: () = assert!(offset_of!(DisplayChannelPushbufferParams, limit) == 16);
const _: () = assert!(offset_of!(DisplayChannelPushbufferParams, cache_snoop) == 24);
const _: () = assert!(offset_of!(DisplayChannelPushbufferParams, hclass) == 28);
const _: () = assert!(offset_of!(DisplayChannelPushbufferParams, channel_instance) == 32);
const _: () = assert!(offset_of!(DisplayChannelPushbufferParams, valid) == 36);
const _: () = assert!(offset_of!(DisplayChannelPushbufferParams, pb_target_aperture) == 40);
const _: () = assert!(offset_of!(DisplayChannelPushbufferParams, channel_pb_size) == 44);
const _: () = assert!(offset_of!(DisplayChannelPushbufferParams, sub_device_id) == 48);
const _: () = assert!(size_of::<DisplayRootAllocParams>() == DISPLAY_ROOT_ALLOC_PARAMS_SIZE);

// ---------------------------------------------------------------------------
// Byte-exact encoders (explicit little-endian stores; padding stays zero)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeError {
    BufferTooSmall,
    InvalidInstance,
    InvalidPushbuffer,
    InvalidSizeCode,
}

fn store_u32(out: &mut [u8], off: usize, v: u32) -> Result<(), EncodeError> {
    out.get_mut(off..off + 4)
        .ok_or(EncodeError::BufferTooSmall)?
        .copy_from_slice(&v.to_le_bytes());
    Ok(())
}

fn store_u64(out: &mut [u8], off: usize, v: u64) -> Result<(), EncodeError> {
    out.get_mut(off..off + 8)
        .ok_or(EncodeError::BufferTooSmall)?
        .copy_from_slice(&v.to_le_bytes());
    Ok(())
}

impl ChannelDmaAllocParams {
    /// Builds the exact params `r570_dmac_alloc` sends for a fresh channel:
    /// instance, initial PUT/GET `offset` (0 fresh; saved PUT on resume),
    /// `BIT(0)` sub-device, everything else 0.
    pub const fn r570_fresh(instance: u32, initial_put: u32) -> Self {
        Self {
            channel_instance: instance,
            h_object_buffer: 0,
            h_object_notify: 0,
            offset: initial_put,
            p_control: 0,
            flags: CONNECT_PB_AT_GRAB_YES,
            channel_pb_size: CHANNEL_PB_SIZE_4KB,
            sub_device_id: 1,
        }
    }

    /// Encodes the 40-byte params (`sizeof` incl. tail padding, matching
    /// `nvkm_gsp_rm_alloc_get(..., sizeof(*args))`).
    pub fn encode(&self, out: &mut [u8]) -> Result<usize, EncodeError> {
        let buf = out
            .get_mut(..CHANNEL_DMA_ALLOC_PARAMS_SIZE)
            .ok_or(EncodeError::BufferTooSmall)?;
        buf.fill(0);
        store_u32(buf, 0, self.channel_instance)?;
        store_u32(buf, 4, self.h_object_buffer)?;
        store_u32(buf, 8, self.h_object_notify)?;
        store_u32(buf, 12, self.offset)?;
        store_u64(buf, 16, self.p_control)?;
        store_u32(buf, 24, self.flags)?;
        store_u32(buf, 28, self.channel_pb_size)?;
        store_u32(buf, 32, self.sub_device_id)?;
        Ok(CHANNEL_DMA_ALLOC_PARAMS_SIZE)
    }
}

impl ChannelPioAllocParams {
    /// Builds the exact params `r535_curs_init` sends: instance only.
    pub const fn cursor(head: u32) -> Self {
        Self {
            channel_instance: head,
            h_object_notify: 0,
            p_control: 0,
        }
    }

    pub fn encode(&self, out: &mut [u8]) -> Result<usize, EncodeError> {
        let buf = out
            .get_mut(..CHANNEL_PIO_ALLOC_PARAMS_SIZE)
            .ok_or(EncodeError::BufferTooSmall)?;
        buf.fill(0);
        store_u32(buf, 0, self.channel_instance)?;
        store_u32(buf, 4, self.h_object_notify)?;
        store_u64(buf, 8, self.p_control)?;
        Ok(CHANNEL_PIO_ALLOC_PARAMS_SIZE)
    }
}

impl DisplayChannelPushbufferParams {
    /// Builds the registration `r570_disp_chan_set_pushbuf` sends for a DMA
    /// channel: `valid` = 1, aperture resolved like
    /// `kdispGetPBTargetAperture_v03_00`, size code 0 (4 KiB).
    pub fn r570_register(
        hclass: u32,
        instance: u32,
        address_space: u32,
        cache_snoop: u32,
        phys_addr: u64,
        bytes: u64,
    ) -> Result<Self, EncodeError> {
        if phys_addr == 0 || bytes != 4096 {
            return Err(EncodeError::InvalidPushbuffer);
        }
        Ok(Self {
            address_space,
            physical_addr: phys_addr,
            limit: bytes - 1,
            cache_snoop,
            hclass,
            channel_instance: instance,
            valid: 1,
            pb_target_aperture: resolve_pb_aperture(address_space, cache_snoop),
            channel_pb_size: CHANNEL_PB_SIZE_4KB,
            sub_device_id: 1,
        })
    }

    /// Builds the cursor/PIO registration (`memory == NULL` path): only
    /// class, instance, `valid` = 0 and sub-device are set.
    pub const fn cursor(hclass: u32, head: u32) -> Self {
        Self {
            address_space: 0,
            physical_addr: 0,
            limit: 0,
            cache_snoop: 0,
            hclass,
            channel_instance: head,
            valid: 0,
            pb_target_aperture: 0,
            channel_pb_size: 0,
            sub_device_id: 1,
        }
    }

    pub fn encode(&self, out: &mut [u8]) -> Result<usize, EncodeError> {
        let buf = out
            .get_mut(..PUSHBUFFER_PARAMS_SIZE)
            .ok_or(EncodeError::BufferTooSmall)?;
        buf.fill(0);
        store_u32(buf, 0, self.address_space)?;
        store_u64(buf, 8, self.physical_addr)?;
        store_u64(buf, 16, self.limit)?;
        store_u32(buf, 24, self.cache_snoop)?;
        store_u32(buf, 28, self.hclass)?;
        store_u32(buf, 32, self.channel_instance)?;
        *buf.get_mut(36).ok_or(EncodeError::BufferTooSmall)? = self.valid;
        store_u32(buf, 40, self.pb_target_aperture)?;
        store_u32(buf, 44, self.channel_pb_size)?;
        store_u32(buf, 48, self.sub_device_id)?;
        Ok(PUSHBUFFER_PARAMS_SIZE)
    }
}

// ---------------------------------------------------------------------------
// Aperture resolution and pushbuffer-size math (RM HAL mirrors)
// ---------------------------------------------------------------------------

/// Mirrors `kdispGetPBTargetAperture_v03_00` (`kern_disp_0300.c:407-431`),
/// the HAL GA104 uses (`g_kern_disp_nvoc.c:572-579`): coherent sysmem gets
/// `PHYS_PCI_COHERENT` (3), non-coherent sysmem `PHYS_PCI` (2), anything
/// else (VRAM) `PHYS_NVM` (1). Nouveau's R570 setter implements the same
/// mapping; R535 left the field 0 (IOVA).
pub const fn resolve_pb_aperture(address_space: u32, cache_snoop: u32) -> u32 {
    if address_space == ADDR_SYSMEM && cache_snoop != 0 {
        PB_TARGET_PHYS_PCI_COHERENT
    } else if address_space == ADDR_SYSMEM {
        PB_TARGET_PHYS_PCI
    } else {
        PB_TARGET_PHYS_NVM
    }
}

/// Ring bytes for a `ChannelPBSize` code: `2^(code+12)`, matching RM's
/// `NVBIT32(channelPBSize + 12)` (`disp_channel.c:886`). `None` for codes
/// outside `PB_SIZE_4KB..=PB_SIZE_64KB`.
pub const fn pb_size_bytes(code: u32) -> Option<u64> {
    match code {
        CHANNEL_PB_SIZE_4KB => Some(4096),
        CHANNEL_PB_SIZE_8KB => Some(8192),
        CHANNEL_PB_SIZE_16KB => Some(16384),
        CHANNEL_PB_SIZE_32KB => Some(32768),
        CHANNEL_PB_SIZE_64KB => Some(65536),
        _ => None,
    }
}

/// Mirrors RM's size check: the requested code is valid only when
/// `2^(code+12)-1 <= limit` (`disp_channel.c:886-893`).
pub const fn pb_size_fits_limit(code: u32, limit: u64) -> bool {
    match pb_size_bytes(code) {
        Some(bytes) => bytes - 1 <= limit,
        None => false,
    }
}

// ---------------------------------------------------------------------------
// Channel taxonomy, handles, and user-channel (PUT/GET) mapping
// ---------------------------------------------------------------------------

/// EVO channel kinds modelled here (GA10x `C67x` family).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EvoChannelKind {
    /// `0xC67D`: single instance 0, owns modeset/UPDATE.
    Core,
    /// `0xC67E`: one instance per window, from `windowPresentMask`.
    Window,
    /// `0xC67B`: immediate window channel (modelled for the BAR0 map).
    WindowImm,
    /// `0xC67A`: PIO cursor channel (no pushbuffer, `valid` = 0).
    CursorPio,
}

impl EvoChannelKind {
    pub const fn class(self) -> u32 {
        match self {
            Self::Core => NVC67D_CORE_CHANNEL_DMA,
            Self::Window => NVC67E_WINDOW_CHANNEL_DMA,
            Self::WindowImm => NVC67B_WINDOW_IMM_CHANNEL_DMA,
            Self::CursorPio => NVC67A_CURSOR_IMM_CHANNEL_PIO,
        }
    }

    pub const fn is_dma(self) -> bool {
        !matches!(self, Self::CursorPio)
    }

    pub const fn from_class(class: u32) -> Option<Self> {
        match class {
            NVC67D_CORE_CHANNEL_DMA => Some(Self::Core),
            NVC67E_WINDOW_CHANNEL_DMA => Some(Self::Window),
            NVC67B_WINDOW_IMM_CHANNEL_DMA => Some(Self::WindowImm),
            NVC67A_CURSOR_IMM_CHANNEL_PIO => Some(Self::CursorPio),
            _ => None,
        }
    }
}

/// Channel object handle: `(class << 16) | instance`
/// (`r570_dmac_alloc`, `r535_disp_init` for the root).
pub const fn channel_handle(class: u32, instance: u32) -> u32 {
    (class << 16) | (instance & 0xFFFF)
}

/// Display-root object handle: `class << 16` (`r535_disp_init`).
pub const fn root_handle(class: u32) -> u32 {
    class << 16
}

/// BAR0 base and mapping size of a channel's user (PUT/GET) control page.
/// Mirrors `r535_chan_user` (`r535/disp.c:46-59`): core `0x680000/0x10000`,
/// window `0x690000+head*0x1000`, WindowImm `0x6B0000+head*0x1000`, cursor
/// `0x6D8000+head*0x1000` (`0x1000` each). `None` for unknown classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UserChannelBar0 {
    pub base: u32,
    pub size: u32,
}

pub const fn user_channel_bar0(class: u32, instance: u32) -> Option<UserChannelBar0> {
    // (Written with `match` because `Option::and_then/map` are not const
    // on this toolchain.)
    let page = match instance.checked_mul(0x1000) {
        Some(v) => v,
        None => return None,
    };
    let base = match class & 0xFF {
        0x7D if instance == 0 => 0x68_0000,
        0x7D => return None,
        0x7E => match 0x69_0000u32.checked_add(page) {
            Some(v) => v,
            None => return None,
        },
        0x7B => match 0x6B_0000u32.checked_add(page) {
            Some(v) => v,
            None => return None,
        },
        0x7A => match 0x6D_8000u32.checked_add(page) {
            Some(v) => v,
            None => return None,
        },
        _ => return None,
    };
    let size = if (class & 0xFF) == 0x7D {
        0x1_0000
    } else {
        0x1000
    };
    Some(UserChannelBar0 { base, size })
}

/// PUT/GET register offsets within a user control page (both classes use
/// `PUT = +0`, `GET = +4`).
pub const fn put_reg_offset(class: u32) -> Option<u32> {
    match class {
        NVC67D_CORE_CHANNEL_DMA => Some(NVC67D_PUT),
        NVC67E_WINDOW_CHANNEL_DMA => Some(NVC67E_PUT),
        _ => None,
    }
}

pub const fn get_reg_offset(class: u32) -> Option<u32> {
    match class {
        NVC67D_CORE_CHANNEL_DMA => Some(NVC67D_GET),
        NVC67E_WINDOW_CHANNEL_DMA => Some(NVC67E_GET),
        _ => None,
    }
}

/// A freshly allocated channel reads back `PUT == 0 && GET == 0` (the
/// `InitialControl` gate in `evo_bringup`; nouveau's fresh `offset` = 0).
pub const fn is_initial_control_state(put: u32, get: u32) -> bool {
    put == 0 && get == 0
}

/// The channel consumed everything submitted (`GET == PUT`). Necessary but
/// not sufficient for completion: the notifier must also read FINISHED
/// (`corec37d_ntfy_wait_done` + GET drain in `evo_bringup::poll`).
pub const fn is_channel_idle(put: u32, get: u32) -> bool {
    put == get
}

/// PUT/GET hold byte offsets in bits `11:2` (`cl507c.h:60-63`): values must
/// be 4-byte aligned and below one 4 KiB ring.
pub const fn put_get_in_range(v: u32) -> bool {
    v & 0x3 == 0 && v < 4096
}

// ---------------------------------------------------------------------------
// Notifier / ISO context-DMA descriptors (KMS layer, post-alloc)
// ---------------------------------------------------------------------------

/// Context-DMA target code for VRAM (`nvif/cl0002.h:8`, nouveau copy of the
/// DMA class ABI; the `0x3D` class header is not in the open SDK subset).
pub const DMA_TARGET_VRAM: u32 = 1;
/// Context-DMA access code for read/write (`nvif/cl0002.h:16`).
pub const DMA_ACCESS_RDWR: u32 = 3;

/// Pure descriptor of a notifier/sync context DMA: what
/// `nv50_dmac_create` binds under `NV50_DISP_HANDLE_SYNCBUF` — VRAM,
/// RDWR, one 4 KiB page at the sync-BO offset (`dispnv50/disp.c:291-304`).
/// Programmed via `SET_CONTEXT_DMA_NOTIFIER` + `SET_NOTIFIER_CONTROL`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NotifierCtxDma {
    pub handle: u32,
    pub target: u32,
    pub access: u32,
    pub start: u64,
    pub limit: u64,
}

impl NotifierCtxDma {
    /// Sync area for one channel: 4 KiB at `sync_base + slot*16`. The
    /// notifier slot itself is 16 bytes (`evo_notifier`); RM binds whole
    /// pages. `sync_base` must be 4 KiB aligned (RM requires ISO/NISO ctx
    /// DMAs 4 KiB aligned, `disp_channel.c:699-711`).
    pub const fn for_slot(handle: u32, sync_base: u64, slot: u32) -> Option<Self> {
        if sync_base & 0xFFF != 0 {
            return None;
        }
        let slot_off = match (slot as u64).checked_mul(16) {
            Some(v) => v,
            None => return None,
        };
        let start = match sync_base.checked_add(slot_off) {
            Some(v) => v,
            None => return None,
        };
        let limit = match start.checked_add(0xFFF) {
            Some(v) => v,
            None => return None,
        };
        Some(Self {
            handle,
            target: DMA_TARGET_VRAM,
            access: DMA_ACCESS_RDWR,
            start,
            limit,
        })
    }
}

/// Pure descriptor of a scanout-surface ISO context DMA: what
/// `nv50_wndw_ctxdma_new` binds per framebuffer kind — VRAM, RDWR, whole
/// VRAM aperture (`dispnv50/wndw.c:88-91`), programmed via
/// `SET_CONTEXT_DMA_ISO(0)` + `SET_OFFSET(0) = addr >> 8`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IsoCtxDma {
    pub handle: u32,
    pub target: u32,
    pub access: u32,
    pub start: u64,
    pub limit: u64,
}

impl IsoCtxDma {
    pub const fn whole_vram(handle: u32, ram_user_bytes: u64) -> Option<Self> {
        if ram_user_bytes == 0 {
            return None;
        }
        Some(Self {
            handle,
            target: DMA_TARGET_VRAM,
            access: DMA_ACCESS_RDWR,
            start: 0,
            limit: ram_user_bytes - 1,
        })
    }
}

// ---------------------------------------------------------------------------
// Allocation plan, transport, and sequencer with rollback
// ---------------------------------------------------------------------------

/// Maximum channels per plan (core + windows; cursor is modelled but the
/// gate-5 plan carries core + one window).
pub const MAX_PLAN_CHANNELS: usize = 9;

/// Pushbuffer backing selected by the caller (DMA allocation stays with the
/// caller; the model only records the registered view).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PushbufferDesc {
    pub phys_addr: u64,
    pub address_space: u32,
    pub cache_snoop: u32,
}

/// One channel of an allocation plan.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlannedChannel {
    pub kind: EvoChannelKind,
    pub instance: u32,
    /// DMA channels carry a 4 KiB pushbuffer; the cursor carries none.
    pub pushbuffer: Option<PushbufferDesc>,
    /// Initial PUT/GET offset (0 on a fresh channel).
    pub initial_put: u32,
}

/// Validated bring-up plan: common + root handles plus ordered channels
/// (core first, then windows — nouveau's `nv50_core_new`-before-windows
/// order; teardown frees in reverse so the core goes last, matching RM's
/// satellite purge expectation in `dispchnDestruct_IMPL`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelPlan {
    pub client: u32,
    pub device: u32,
    pub internal_client: u32,
    pub internal_subdevice: u32,
    pub common_handle: u32,
    pub root_handle: u32,
    pub channels: [Option<PlannedChannel>; MAX_PLAN_CHANNELS],
    pub channel_count: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanError {
    ZeroHandle,
    DuplicateHandle,
    NoChannels,
    TooManyChannels,
    CoreNotFirst,
    CoreInstanceNonzero,
    WindowInstanceTooBig,
    DmaNeedsPushbuffer,
    PioTakesNoPushbuffer,
    MisalignedPushbuffer,
}

impl ChannelPlan {
    pub fn build(
        client: u32,
        device: u32,
        internal_client: u32,
        internal_subdevice: u32,
        common_handle: u32,
        root_handle: u32,
        channels: &[PlannedChannel],
    ) -> Result<Self, PlanError> {
        if client == 0
            || device == 0
            || internal_client == 0
            || internal_subdevice == 0
            || common_handle == 0
            || root_handle == 0
        {
            return Err(PlanError::ZeroHandle);
        }
        let ids = [
            client,
            device,
            internal_client,
            internal_subdevice,
            common_handle,
            root_handle,
        ];
        for (i, a) in ids.iter().enumerate() {
            for b in ids.iter().skip(i + 1) {
                if a == b {
                    return Err(PlanError::DuplicateHandle);
                }
            }
        }
        if channels.is_empty() {
            return Err(PlanError::NoChannels);
        }
        if channels.len() > MAX_PLAN_CHANNELS {
            return Err(PlanError::TooManyChannels);
        }
        // Pairwise (class, instance) uniqueness first (iterator-only: the
        // panic-sites gate forbids indexing/slicing in this crate).
        for (i, a) in channels.iter().enumerate() {
            for b in channels.iter().skip(i + 1) {
                if a.kind.class() == b.kind.class() && a.instance == b.instance {
                    return Err(PlanError::DuplicateHandle);
                }
            }
        }
        let mut out = [None; MAX_PLAN_CHANNELS];
        let mut first = true;
        for (slot, ch) in out.iter_mut().zip(channels.iter()) {
            if first && ch.kind != EvoChannelKind::Core {
                return Err(PlanError::CoreNotFirst);
            }
            first = false;
            match ch.kind {
                EvoChannelKind::Core if ch.instance != 0 => {
                    return Err(PlanError::CoreInstanceNonzero);
                }
                EvoChannelKind::Window if ch.instance >= 32 => {
                    return Err(PlanError::WindowInstanceTooBig);
                }
                _ => {}
            }
            match (ch.kind.is_dma(), ch.pushbuffer) {
                (true, None) => return Err(PlanError::DmaNeedsPushbuffer),
                (false, Some(_)) => return Err(PlanError::PioTakesNoPushbuffer),
                (true, Some(pb)) => {
                    if pb.phys_addr == 0
                        || pb.phys_addr & 0xFFF != 0
                        || !matches!(pb.address_space, ADDR_SYSMEM | ADDR_FBMEM)
                    {
                        return Err(PlanError::MisalignedPushbuffer);
                    }
                }
                (false, None) => {}
            }
            // Channel handles must not collide with the fixed handles
            // (pairwise uniqueness was checked above).
            let h = channel_handle(ch.kind.class(), ch.instance);
            if h == 0 || ids.contains(&h) {
                return Err(PlanError::DuplicateHandle);
            }
            *slot = Some(*ch);
        }
        Ok(Self {
            client,
            device,
            internal_client,
            internal_subdevice,
            common_handle,
            root_handle,
            channels: out,
            channel_count: channels.len(),
        })
    }
}

/// Minimal GSP-RM transport surface the sequencer needs. Errors must be
/// `Copy` so failures and rollback failures can both be reported.
pub trait EvoChannelTransport {
    type Error: Copy + PartialEq;
    fn rm_alloc(
        &mut self,
        client: u32,
        parent: u32,
        handle: u32,
        class: u32,
        params: &[u8],
    ) -> Result<(), Self::Error>;
    fn rm_control(
        &mut self,
        client: u32,
        object: u32,
        cmd: u32,
        params: &mut [u8],
    ) -> Result<(), Self::Error>;
    fn rm_free(&mut self, client: u32, parent: u32, handle: u32) -> Result<(), Self::Error>;
}

/// Bring-up step, for error attribution and oracle traces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BringUpStep {
    AllocCommon,
    AllocRoot,
    RegisterPushbuffer { class: u32, instance: u32 },
    AllocChannel { class: u32, instance: u32 },
}

/// What failed at a bring-up step: the transport call, or the (validated,
/// so normally infallible) param encoding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SeqFault<E: Copy> {
    Transport(E),
    Encode(EncodeError),
}

/// Bring-up failure: the failing step, the fault, how many objects were
/// rolled back, and whether rollback itself failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BringUpError<E: Copy> {
    pub step: BringUpStep,
    pub error: SeqFault<E>,
    pub rolled_back: u32,
    pub rollback_failed: bool,
}

/// Executes a [`ChannelPlan`]: alloc common, alloc root (both with zero
/// params), then per channel register-pushbuffer + alloc-channel. On any
/// failure the completed prefix is freed in reverse order (channels, then
/// root, then common). Pushbuffer registrations are deliberately *not*
/// unregistered: no open source (nouveau GSP teardown, CPU-RM destructor)
/// ever sends a `valid = FALSE` update on teardown.
pub struct EvoChannelSequencer<'a, T: EvoChannelTransport> {
    transport: &'a mut T,
    alloc_scratch: [u8; CHANNEL_DMA_ALLOC_PARAMS_SIZE],
    pb_scratch: [u8; PUSHBUFFER_PARAMS_SIZE],
}

impl<'a, T: EvoChannelTransport> EvoChannelSequencer<'a, T> {
    pub fn new(transport: &'a mut T) -> Self {
        Self {
            transport,
            alloc_scratch: [0; CHANNEL_DMA_ALLOC_PARAMS_SIZE],
            pb_scratch: [0; PUSHBUFFER_PARAMS_SIZE],
        }
    }

    /// Borrows the transport back (e.g. to inspect an oracle trace between
    /// [`Self::bring_up`] and [`Self::tear_down`]).
    pub fn transport_mut(&mut self) -> &mut T {
        self.transport
    }

    /// Runs bring-up to completion. Returns the count of allocated RM
    /// objects (`2 + channels`) on success.
    pub fn bring_up(&mut self, plan: &ChannelPlan) -> Result<u32, BringUpError<T::Error>> {
        if let Err(e) = self.transport.rm_alloc(
            plan.client,
            plan.device,
            plan.common_handle,
            NV04_DISPLAY_COMMON,
            &[],
        ) {
            return Err(BringUpError {
                step: BringUpStep::AllocCommon,
                error: SeqFault::Transport(e),
                rolled_back: 0,
                rollback_failed: false,
            });
        }
        if let Err(e) = self.transport.rm_alloc(
            plan.client,
            plan.device,
            plan.root_handle,
            NVC670_DISPLAY,
            &[],
        ) {
            // The root never existed: only the common object rolls back.
            let rb = self.rollback(plan, 0, false);
            return Err(BringUpError {
                step: BringUpStep::AllocRoot,
                error: SeqFault::Transport(e),
                rolled_back: rb.0,
                rollback_failed: rb.1,
            });
        }
        let mut channels_done: u32 = 0;
        for slot in plan.channels.iter().take(plan.channel_count).flatten() {
            let class = slot.kind.class();
            let step_r = BringUpStep::RegisterPushbuffer {
                class,
                instance: slot.instance,
            };
            let step_a = BringUpStep::AllocChannel {
                class,
                instance: slot.instance,
            };
            if let Err((half, fault)) = self.register_channel(plan, slot) {
                let rb = self.rollback(plan, channels_done, true);
                return Err(BringUpError {
                    step: if half == 0 { step_r } else { step_a },
                    error: fault,
                    rolled_back: rb.0,
                    rollback_failed: rb.1,
                });
            }
            channels_done += 1;
        }
        Ok(2 + channels_done)
    }

    /// Registers the pushbuffer then allocates one channel. Returns
    /// `Err((0|1, fault))` tagging the register vs alloc half on failure.
    fn register_channel(
        &mut self,
        plan: &ChannelPlan,
        slot: &PlannedChannel,
    ) -> Result<(), (u32, SeqFault<T::Error>)> {
        let class = slot.kind.class();
        if slot.kind.is_dma() {
            let Some(pb) = slot.pushbuffer else {
                return Err((0, SeqFault::Encode(EncodeError::InvalidPushbuffer)));
            };
            let params = DisplayChannelPushbufferParams::r570_register(
                class,
                slot.instance,
                pb.address_space,
                pb.cache_snoop,
                pb.phys_addr,
                4096,
            )
            .map_err(|e| (0, SeqFault::Encode(e)))?;
            params
                .encode(&mut self.pb_scratch)
                .map_err(|e| (0, SeqFault::Encode(e)))?;
            // Split borrows: encode first, then control with the scratch.
            let (t, scratch) = (&mut *self.transport, &mut self.pb_scratch);
            t.rm_control(
                plan.internal_client,
                plan.internal_subdevice,
                NV2080_CTRL_CMD_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER,
                scratch,
            )
            .map_err(|e| (0, SeqFault::Transport(e)))?;
            let alloc = ChannelDmaAllocParams::r570_fresh(slot.instance, slot.initial_put);
            alloc
                .encode(&mut self.alloc_scratch)
                .map_err(|e| (1, SeqFault::Encode(e)))?;
            let (t, scratch) = (&mut *self.transport, &self.alloc_scratch);
            t.rm_alloc(
                plan.client,
                plan.root_handle,
                channel_handle(class, slot.instance),
                class,
                scratch,
            )
            .map_err(|e| (1, SeqFault::Transport(e)))?;
        } else {
            let params = DisplayChannelPushbufferParams::cursor(class, slot.instance);
            params
                .encode(&mut self.pb_scratch)
                .map_err(|e| (0, SeqFault::Encode(e)))?;
            let (t, scratch) = (&mut *self.transport, &mut self.pb_scratch);
            t.rm_control(
                plan.internal_client,
                plan.internal_subdevice,
                NV2080_CTRL_CMD_INTERNAL_DISPLAY_CHANNEL_PUSHBUFFER,
                scratch,
            )
            .map_err(|e| (0, SeqFault::Transport(e)))?;
            let alloc = ChannelPioAllocParams::cursor(slot.instance);
            let mut pio = [0u8; CHANNEL_PIO_ALLOC_PARAMS_SIZE];
            alloc
                .encode(&mut pio)
                .map_err(|e| (1, SeqFault::Encode(e)))?;
            self.transport
                .rm_alloc(
                    plan.client,
                    plan.root_handle,
                    channel_handle(class, slot.instance),
                    class,
                    &pio,
                )
                .map_err(|e| (1, SeqFault::Transport(e)))?;
        }
        Ok(())
    }

    /// Frees the first `channels_done` plan channels (reverse order), then
    /// root (only if `root_done`), then common. Returns
    /// `(freed_count, any_free_failed)`.
    fn rollback(&mut self, plan: &ChannelPlan, channels_done: u32, root_done: bool) -> (u32, bool) {
        let mut freed = 0u32;
        let mut failed = false;
        let n = (channels_done as usize).min(plan.channel_count);
        for slot in plan.channels.iter().take(n).flatten().rev() {
            let class = slot.kind.class();
            if self
                .transport
                .rm_free(
                    plan.client,
                    plan.root_handle,
                    channel_handle(class, slot.instance),
                )
                .is_ok()
            {
                freed += 1;
            } else {
                failed = true;
            }
        }
        if root_done {
            if self
                .transport
                .rm_free(plan.client, plan.device, plan.root_handle)
                .is_ok()
            {
                freed += 1;
            } else {
                failed = true;
            }
        }
        if self
            .transport
            .rm_free(plan.client, plan.device, plan.common_handle)
            .is_ok()
        {
            freed += 1;
        } else {
            failed = true;
        }
        (freed, failed)
    }

    /// Tears down a fully brought-up plan: channels in reverse (core
    /// last), then root, then common. Returns the free-failure count (0 =
    /// clean). No pushbuffer unregister is sent (see [`Self::bring_up`]).
    pub fn tear_down(&mut self, plan: &ChannelPlan) -> u32 {
        let mut failures = 0u32;
        for slot in plan
            .channels
            .iter()
            .take(plan.channel_count)
            .flatten()
            .rev()
        {
            let class = slot.kind.class();
            if self
                .transport
                .rm_free(
                    plan.client,
                    plan.root_handle,
                    channel_handle(class, slot.instance),
                )
                .is_err()
            {
                failures += 1;
            }
        }
        if self
            .transport
            .rm_free(plan.client, plan.device, plan.root_handle)
            .is_err()
        {
            failures += 1;
        }
        if self
            .transport
            .rm_free(plan.client, plan.device, plan.common_handle)
            .is_err()
        {
            failures += 1;
        }
        failures
    }
}
