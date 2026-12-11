//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` GA10x GSP-RM channel object
//! hierarchy allocation/control model, byte-exact parameter encoders,
//! deterministic bringup/teardown/rollback planning, bounds-checked reply
//! decoders, and `submit_model::RingConfig` integration seam.
//!
//! Zero WDK pointers, zero MMIO/I/O, zero heap, zero unchecked indexing.
//!
//! Clean-room open-header provenance (`~/nvdriver-ref/open-gpu-kernel-modules`):
//! - `src/common/sdk/nvidia/inc/class/cl0000.h` (`NV01_ROOT = 0x0`, `NV0000_ALLOC_PARAMETERS`, lines 42-52)
//! - `src/common/sdk/nvidia/inc/nvos.h` (`NV01_ROOT_CLIENT = 0x41` line 186, `NVOS02_FLAGS_*` lines 192-287,
//!   `NVOS32_TYPE_*` lines 892-900, `NVOS32_ATTR_*` lines 1075-1119, `NVOS32_ALLOC_FLAGS_*` lines 1469-1479,
//!   `NV_MEMORY_ALLOCATION_PARAMS` lines 1625-1659, `NV_GR_ALLOCATION_PARAMETERS` lines 2737-2742,
//!   `NV_CHANNEL_GROUP_ALLOCATION_PARAMETERS` lines 2913-2923, `NV_VASPACE_ALLOCATION_PARAMETERS` lines 3162-3172)
//! - `src/common/sdk/nvidia/inc/class/cl003e.h` (`NV01_MEMORY_SYSTEM = 0x3e`, line 33)
//! - `src/common/sdk/nvidia/inc/class/cl0040.h` (`NV01_MEMORY_LOCAL_USER = 0x40`, line 34)
//! - `src/common/sdk/nvidia/inc/class/cl0070.h` (`NV01_MEMORY_VIRTUAL = 0x70`, line 32)
//! - `src/common/sdk/nvidia/inc/class/cl0080.h` (`NV01_DEVICE_0 = 0x80` line 36, `NV0080_ALLOC_PARAMETERS` lines 54-64)
//! - `src/common/sdk/nvidia/inc/class/cl2080.h` (`NV20_SUBDEVICE_0 = 0x2080` line 36, `NV2080_ALLOC_PARAMETERS` lines 43-45)
//! - `src/common/sdk/nvidia/inc/class/cl2080_notification.h` (`NV2080_ENGINE_TYPE_*` lines 287-379)
//! - `src/common/sdk/nvidia/inc/class/cl90f1.h` (`FERMI_VASPACE_A = 0x90f1`, line 33)
//! - `src/common/sdk/nvidia/inc/class/cla06c.h` (`KEPLER_CHANNEL_GROUP_A = 0xa06c`, line 33)
//! - `src/common/sdk/nvidia/inc/class/clc56f.h` (`AMPERE_CHANNEL_GPFIFO_A = 0xc56f`, line 43)
//! - `src/common/sdk/nvidia/inc/class/clc6b5.h` (`AMPERE_DMA_COPY_A = 0xc6b5`, line 33)
//! - `src/common/sdk/nvidia/inc/class/clc6b5sw.h` (`NVC6B5_ALLOCATION_PARAMETERS`, lines 46-53)
//! - `src/common/sdk/nvidia/inc/class/clc6c0.h` (`AMPERE_COMPUTE_A = 0xc6c0`, line 32)
//! - `src/common/sdk/nvidia/inc/class/clc697.h` (`AMPERE_A = 0xc697`, line 32)
//! - `src/common/sdk/nvidia/inc/alloc/alloc_channel.h` (`NV_MEMORY_DESC_PARAMS` lines 37-42,
//!   `NVOS04_FLAGS_*` lines 201-250, `NV_CHANNEL_ALLOC_PARAMS` lines 296-349)
//! - `src/common/sdk/nvidia/inc/nvlimits.h` (`NV_MAX_SUBDEVICES = 8` line 42, `NV_PROC_NAME_MAX_LENGTH = 100` line 47)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrla06c.h` (`NVA06C_CTRL_CMD_GPFIFO_SCHEDULE = 0xa06c0101`, lines 97-101)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrla06f/ctrla06fgpfifo.h` (`NVA06F_CTRL_CMD_GPFIFO_SCHEDULE = 0xa06f0103`, lines 66-73)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrlc36f.h` (`NVC36F_CTRL_CMD_GPFIFO_GET_WORK_SUBMIT_TOKEN = 0xc36f0108`, lines 79-85)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080gpu.h` (`NV2080_CTRL_CMD_GPU_GET_ENGINES*` lines 750-769,
//!   `NV2080_CTRL_GPU_PROMOTE_CTX*` lines 874-953)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080fifo.h` (`NV2080_CTRL_CMD_FIFO_GET_*` lines 85-331, 515-556)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080internal.h` (`NV2080_CTRL_CMD_INTERNAL_STATIC_KGR_GET_CONTEXT_BUFFERS_INFO` lines 537-558)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080gr.h` (`NV2080_CTRL_CMD_GR_CTXSW_ZCULL_BIND = 0x20801208`, lines 610-619)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrl0080/ctrl0080fb.h` (`ADDR_SYSMEM = 1`, `ADDR_FBMEM = 2`, lines 171-172)
//! - `src/nvidia/inc/kernel/os/nv_memory_type.h` (`NV_MEMORY_CACHED = 0`, `NV_MEMORY_UNCACHED = 1`, `NV_MEMORY_WRITECOMBINED = 2`, lines 30-32)

#[cfg(test)]
mod tests;

use core::mem::{offset_of, size_of};

use super::submit_model::{
    FenceWidth, RingConfig, DMA_SUBCHANNEL_MASK, GP_ENTRY_VA_LIMIT, MAX_RING_ENTRIES,
    USERD_SIZE_BYTES,
};

// ---------------------------------------------------------------------------
// Verified Open-Header Class IDs
// ---------------------------------------------------------------------------
pub const NV01_NULL_OBJECT: u32 = 0x0000_0000; // cl0000.h:37
pub const NV01_ROOT: u32 = 0x0000_0000; // cl0000.h:42
pub const NV01_ROOT_CLIENT: u32 = 0x0000_0041; // nvos.h:186
pub const NV01_MEMORY_SYSTEM: u32 = 0x0000_003e; // cl003e.h:33
pub const NV01_MEMORY_LOCAL_USER: u32 = 0x0000_0040; // cl0040.h:34
pub const NV01_MEMORY_VIRTUAL: u32 = 0x0000_0070; // cl0070.h:32
pub const NV01_DEVICE_0: u32 = 0x0000_0080; // cl0080.h:36
pub const NV20_SUBDEVICE_0: u32 = 0x0000_2080; // cl2080.h:36
pub const FERMI_VASPACE_A: u32 = 0x0000_90f1; // cl90f1.h:33
pub const KEPLER_CHANNEL_GROUP_A: u32 = 0x0000_a06c; // cla06c.h:33
pub const AMPERE_CHANNEL_GPFIFO_A: u32 = 0x0000_c56f; // clc56f.h:43
pub const AMPERE_DMA_COPY_A: u32 = 0x0000_c6b5; // clc6b5.h:33
pub const AMPERE_COMPUTE_A: u32 = 0x0000_c6c0; // clc6c0.h:32
pub const AMPERE_A: u32 = 0x0000_c697; // clc697.h:32

// ---------------------------------------------------------------------------
// Verified Open-Header Control Commands
// ---------------------------------------------------------------------------
pub const NVA06C_CTRL_CMD_GPFIFO_SCHEDULE: u32 = 0xa06c_0101; // ctrla06c.h:97
pub const NVA06F_CTRL_CMD_GPFIFO_SCHEDULE: u32 = 0xa06f_0103; // ctrla06fgpfifo.h:66
pub const NVC36F_CTRL_CMD_GPFIFO_GET_WORK_SUBMIT_TOKEN: u32 = 0xc36f_0108; // ctrlc36f.h:79
pub const NV2080_CTRL_CMD_GPU_GET_ENGINES: u32 = 0x2080_0123; // ctrl2080gpu.h:750
pub const NV2080_CTRL_CMD_GPU_GET_ENGINES_V2: u32 = 0x2080_0170; // ctrl2080gpu.h:759
pub const NV2080_CTRL_CMD_GPU_PROMOTE_CTX: u32 = 0x2080_012b; // ctrl2080gpu.h:937
pub const NV2080_CTRL_CMD_INTERNAL_STATIC_KGR_GET_CONTEXT_BUFFERS_INFO: u32 = 0x2080_0a32; // ctrl2080internal.h:554
pub const NV2080_CTRL_CMD_FIFO_GET_PHYSICAL_CHANNEL_COUNT: u32 = 0x2080_1108; // ctrl2080fifo.h:85
pub const NV2080_CTRL_CMD_FIFO_GET_INFO: u32 = 0x2080_1109; // ctrl2080fifo.h:178
pub const NV2080_CTRL_CMD_FIFO_GET_CHANNEL_MEM_INFO: u32 = 0x2080_110c; // ctrl2080fifo.h:319
pub const NV2080_CTRL_CMD_FIFO_GET_DEVICE_INFO_TABLE: u32 = 0x2080_1112; // ctrl2080fifo.h:515
pub const NV2080_CTRL_CMD_GR_CTXSW_ZCULL_BIND: u32 = 0x2080_1208; // ctrl2080gr.h:610

// ---------------------------------------------------------------------------
// Verified Engine Types (`cl2080_notification.h:287-379`) & SDK Limits
// ---------------------------------------------------------------------------
pub const NV2080_ENGINE_TYPE_NULL: u32 = 0x00;
pub const NV2080_ENGINE_TYPE_GRAPHICS: u32 = 0x01;
pub const NV2080_ENGINE_TYPE_GR0: u32 = NV2080_ENGINE_TYPE_GRAPHICS;
pub const NV2080_ENGINE_TYPE_COPY0: u32 = 0x09;
pub const NV2080_ENGINE_TYPE_COPY1: u32 = 0x0a;
pub const NV2080_ENGINE_TYPE_COPY2: u32 = 0x0b;
pub const NV2080_ENGINE_TYPE_COPY9: u32 = 0x12;
pub const NV2080_ENGINE_TYPE_NVDEC0: u32 = 0x13;
pub const NV2080_ENGINE_TYPE_NVENC0: u32 = 0x1b;
pub const NV2080_ENGINE_TYPE_SW: u32 = 0x22;
pub const NV2080_ENGINE_TYPE_SEC2: u32 = 0x26;
pub const NV2080_ENGINE_TYPE_OFA0: u32 = 0x33;
pub const NV2080_ENGINE_TYPE_LAST: u32 = 0x54;

pub const NV_MAX_SUBDEVICES: usize = 8; // nvlimits.h:42
pub const NV_PROC_NAME_MAX_LENGTH: usize = 100; // nvlimits.h:47
pub const NV2080_GPU_MAX_ENGINES_LIST_SIZE: usize = 0x54; // ctrl2080gpu.h:762
pub const NV2080_CTRL_GPU_PROMOTE_CONTEXT_MAX_ENTRIES: usize = 16; // ctrl2080gpu.h:899
pub const NV2080_CTRL_FIFO_GET_INFO_MAX_ENTRIES: usize = 256; // ctrl2080fifo.h:181
pub const NV2080_CTRL_FIFO_GET_CHANNEL_MEM_INFO_MAX_COUNT: usize = 2; // ctrl2080fifo.h:294
pub const NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_MAX_ENTRIES: usize = 32; // ctrl2080fifo.h:518
pub const NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_DATA_TYPES: usize = 18; // ctrl2080fifo.h:519
pub const NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_PBDMA: usize = 2; // ctrl2080fifo.h:520
pub const NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_NAME_LEN: usize = 16; // ctrl2080fifo.h:521
pub const CC_CHAN_ALLOC_IV_SIZE_DWORD: usize = 3; // alloc_channel.h:291
pub const CC_CHAN_ALLOC_NONCE_SIZE_DWORD: usize = 8; // alloc_channel.h:292

// Memory descriptor addressSpace & cacheAttrib constants
// (`ctrl0080fb.h:171-172`, `nv_memory_type.h:30-32`)
pub const ADDR_SYSMEM: u32 = 1;
pub const ADDR_FBMEM: u32 = 2;
pub const NV_MEMORY_CACHED: u32 = 0;
pub const NV_MEMORY_UNCACHED: u32 = 1;
pub const NV_MEMORY_WRITECOMBINED: u32 = 2;

// NVOS32 surface types, attributes, flags (`nvos.h:892-1479`)
pub const NVOS32_TYPE_DMA: u32 = 6; // nvos.h:898
pub const NVOS32_ATTR_LOCATION_VIDMEM: u32 = 0x0 << 25; // nvos.h:1076 (bits 26:25)
pub const NVOS32_ATTR_LOCATION_PCI: u32 = 0x1 << 25; // nvos.h:1077
pub const NVOS32_ATTR_COHERENCY_UNCACHED: u32 = 0x0 << 29; // nvos.h:1093 (bits 31:29)
pub const NVOS32_ATTR_COHERENCY_CACHED: u32 = 0x1 << 29; // nvos.h:1094
pub const NVOS32_ATTR_COHERENCY_WRITE_COMBINE: u32 = 0x2 << 29; // nvos.h:1095
pub const NVOS32_ALLOC_FLAGS_ALIGNMENT_HINT: u32 = 0x0000_0080; // nvos.h:1469
pub const NVOS32_ALLOC_FLAGS_PERSISTENT_VIDMEM: u32 = 0x0001_0000; // nvos.h:1479

pub const NV_VASPACE_ALLOCATION_INDEX_GPU_NEW: u32 = 0; // UNVERIFIED enum literal name; index=0 default new VA space
pub const NV_VASPACE_BIG_PAGE_SIZE_64K: u32 = 65536;
pub const NV_VASPACE_BIG_PAGE_SIZE_128K: u32 = 131_072;

pub const NVC6B5_ALLOCATION_PARAMETERS_VERSION_1: u32 = 1; // clc6b5sw.h:46
pub const NV_GR_ALLOCATION_PARAMETERS_VERSION_2: u32 = 2; // nvos.h:2738

// FIFO info indices (`ctrl2080fifo.h:140-150`)
pub const NV2080_CTRL_FIFO_INFO_INDEX_INSTANCE_TOTAL: u32 = 0;
pub const NV2080_CTRL_FIFO_INFO_INDEX_MAX_CHANNEL_GROUPS: u32 = 1;
pub const NV2080_CTRL_FIFO_INFO_INDEX_MAX_CHANNELS_PER_GROUP: u32 = 2;
pub const NV2080_CTRL_FIFO_INFO_INDEX_DEFAULT_CHANNEL_TIMESLICE: u32 = 5;

// Control reply minimum RM header size (client + object + cmd + status + params_size)
// matches `gsp_rpc.rs` `RmControlHeader` first 20 bytes (`0x00..0x14`)
pub const GSP_CONTROL_REPLY_MIN_BYTES: usize = 20;

// Exact C ABI wire byte sizes
pub const SIZE_NV0000_ALLOC_PARAMS: usize = 0x78; // 120 B
pub const SIZE_NV0080_ALLOC_PARAMS: usize = 0x38; // 56 B
pub const SIZE_NV2080_ALLOC_PARAMS: usize = 0x04; // 4 B
pub const SIZE_NV_VASPACE_ALLOC_PARAMS: usize = 0x38; // 56 B
pub const SIZE_NV_MEMORY_ALLOC_PARAMS: usize = 0x80; // 128 B
pub const SIZE_NV_CHANNEL_GROUP_ALLOC_PARAMS: usize = 0x20; // 32 B
pub const SIZE_NV_MEMORY_DESC_PARAMS: usize = 0x18; // 24 B
pub const SIZE_NV_CHANNEL_ALLOC_PARAMS: usize = 0x178; // 376 B
pub const SIZE_NVC6B5_ALLOC_PARAMS: usize = 0x08; // 8 B
pub const SIZE_NV_GR_ALLOC_PARAMS: usize = 0x10; // 16 B
pub const SIZE_NVA06F_GPFIFO_SCHEDULE_PARAMS: usize = 0x03; // 3 B
pub const SIZE_NVC36F_WORK_SUBMIT_TOKEN_PARAMS: usize = 0x04; // 4 B
pub const SIZE_NV2080_GPU_GET_ENGINES_V2_PARAMS: usize = 0x154; // 340 B
pub const SIZE_NV2080_FIFO_GET_PHYS_CH_COUNT_PARAMS: usize = 0x08; // 8 B
pub const SIZE_NV2080_FIFO_INFO_ENTRY: usize = 0x08; // 8 B
pub const SIZE_NV2080_FIFO_GET_INFO_PARAMS: usize = 0x808; // 2056 B
pub const SIZE_NV2080_FIFO_MEM_INFO: usize = 0x18; // 24 B
pub const SIZE_NV2080_FIFO_CHANNEL_MEM_INFO: usize = 0x68; // 104 B
pub const SIZE_NV2080_FIFO_GET_CHANNEL_MEM_INFO_PARAMS: usize = 0x70; // 112 B
pub const SIZE_NV2080_FIFO_DEVICE_ENTRY: usize = 0x6c; // 108 B
pub const SIZE_NV2080_GPU_PROMOTE_CTX_BUFFER_ENTRY: usize = 0x20; // 32 B
pub const SIZE_NV2080_GPU_PROMOTE_CTX_PARAMS: usize = 0x230; // 560 B
pub const SIZE_NV2080_GR_CTXSW_ZCULL_BIND_PARAMS: usize = 0x18; // 24 B

pub const MAX_PLAN_OPS: usize = 24;
pub const MAX_MEM_SPECS: usize = 6;
pub const MAX_FIFO_INFO_REQUEST_ITEMS: usize = 8;

// ---------------------------------------------------------------------------
// Compile-Time Wire Layout Witness Types (`#[repr(C)]`) + `offset_of!` Proofs
// ---------------------------------------------------------------------------
#[repr(C)]
struct WireNv0000AllocParams {
    h_client: u32,
    process_id: u32,
    process_name: [u8; NV_PROC_NAME_MAX_LENGTH],
    _pad0: [u8; 4],
    p_os_pid_info: u64,
}
const _: () = assert!(size_of::<WireNv0000AllocParams>() == SIZE_NV0000_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNv0000AllocParams, h_client) == 0x00);
const _: () = assert!(offset_of!(WireNv0000AllocParams, process_id) == 0x04);
const _: () = assert!(offset_of!(WireNv0000AllocParams, process_name) == 0x08);
const _: () = assert!(offset_of!(WireNv0000AllocParams, p_os_pid_info) == 0x70);

#[repr(C)]
struct WireNv0080AllocParams {
    device_id: u32,
    h_client_share: u32,
    h_target_client: u32,
    h_target_device: u32,
    flags: u32,
    _pad0: u32,
    va_space_size: u64,
    va_start_internal: u64,
    va_limit_internal: u64,
    va_mode: u32,
    _pad1: u32,
}
const _: () = assert!(size_of::<WireNv0080AllocParams>() == SIZE_NV0080_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNv0080AllocParams, flags) == 0x10);
const _: () = assert!(offset_of!(WireNv0080AllocParams, va_space_size) == 0x18);
const _: () = assert!(offset_of!(WireNv0080AllocParams, va_mode) == 0x30);

#[repr(C)]
struct WireNv2080AllocParams {
    sub_device_id: u32,
}
const _: () = assert!(size_of::<WireNv2080AllocParams>() == SIZE_NV2080_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNv2080AllocParams, sub_device_id) == 0x00);

#[repr(C)]
struct WireNvVaSpaceAllocParams {
    index: u32,
    flags: u32,
    va_size: u64,
    va_start_internal: u64,
    va_limit_internal: u64,
    big_page_size: u32,
    _pad0: u32,
    va_base: u64,
    pasid: u32,
    _pad1: u32,
}
const _: () = assert!(size_of::<WireNvVaSpaceAllocParams>() == SIZE_NV_VASPACE_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNvVaSpaceAllocParams, va_size) == 0x08);
const _: () = assert!(offset_of!(WireNvVaSpaceAllocParams, big_page_size) == 0x20);
const _: () = assert!(offset_of!(WireNvVaSpaceAllocParams, va_base) == 0x28);
const _: () = assert!(offset_of!(WireNvVaSpaceAllocParams, pasid) == 0x30);

#[repr(C)]
struct WireNvMemoryAllocParams {
    owner: u32,
    mem_type: u32,
    flags: u32,
    width: u32,
    height: u32,
    pitch: i32,
    attr: u32,
    attr2: u32,
    format: u32,
    compr_covg: u32,
    zcull_covg: u32,
    _pad0: u32,
    range_lo: u64,
    range_hi: u64,
    size: u64,
    alignment: u64,
    offset: u64,
    limit: u64,
    address: u64,
    ctag_offset: u32,
    h_va_space: u32,
    internalflags: u32,
    tag: u32,
    numa_node: i32,
    _pad1: u32,
}
const _: () = assert!(size_of::<WireNvMemoryAllocParams>() == SIZE_NV_MEMORY_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNvMemoryAllocParams, zcull_covg) == 0x28);
const _: () = assert!(offset_of!(WireNvMemoryAllocParams, range_lo) == 0x30);
const _: () = assert!(offset_of!(WireNvMemoryAllocParams, size) == 0x40);
const _: () = assert!(offset_of!(WireNvMemoryAllocParams, alignment) == 0x48);
const _: () = assert!(offset_of!(WireNvMemoryAllocParams, offset) == 0x50);
const _: () = assert!(offset_of!(WireNvMemoryAllocParams, ctag_offset) == 0x68);
const _: () = assert!(offset_of!(WireNvMemoryAllocParams, numa_node) == 0x78);

#[repr(C)]
struct WireNvChannelGroupAllocParams {
    h_object_error: u32,
    h_object_ecc_error: u32,
    h_va_space: u32,
    engine_type: u32,
    b_is_calling_context_vgpu_plugin: u8,
    _pad0: [u8; 3],
    reserved: u32,
    reserved2: u32,
    internal_flags: u32,
}
type WCg = WireNvChannelGroupAllocParams;
const _: () = assert!(size_of::<WCg>() == SIZE_NV_CHANNEL_GROUP_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNvChannelGroupAllocParams, engine_type) == 0x0c);
const _: () = assert!(
    offset_of!(
        WireNvChannelGroupAllocParams,
        b_is_calling_context_vgpu_plugin
    ) == 0x10
);
const _: () = assert!(offset_of!(WireNvChannelGroupAllocParams, reserved) == 0x14);
const _: () = assert!(offset_of!(WireNvChannelGroupAllocParams, internal_flags) == 0x1c);

#[repr(C)]
struct WireNvMemoryDescParams {
    base: u64,
    size: u64,
    address_space: u32,
    cache_attrib: u32,
}
const _: () = assert!(size_of::<WireNvMemoryDescParams>() == SIZE_NV_MEMORY_DESC_PARAMS);
const _: () = assert!(offset_of!(WireNvMemoryDescParams, size) == 0x08);
const _: () = assert!(offset_of!(WireNvMemoryDescParams, address_space) == 0x10);
const _: () = assert!(offset_of!(WireNvMemoryDescParams, cache_attrib) == 0x14);

#[repr(C)]
struct WireNvChannelAllocParams {
    h_object_error: u32,
    h_object_buffer: u32,
    gp_fifo_offset: u64,
    gp_fifo_entries: u32,
    flags: u32,
    h_context_share: u32,
    h_va_space: u32,
    h_handle_va_space: u32,
    h_userd_memory: [u32; NV_MAX_SUBDEVICES],
    _pad0: u32,
    userd_offset: [u64; NV_MAX_SUBDEVICES],
    engine_type: u32,
    cid: u32,
    sub_device_id: u32,
    h_object_ecc_error: u32,
    instance_mem: WireNvMemoryDescParams,
    userd_mem: WireNvMemoryDescParams,
    ramfc_mem: WireNvMemoryDescParams,
    mthdbuf_mem: WireNvMemoryDescParams,
    h_phys_channel_group: u32,
    internal_flags: u32,
    error_notifier_mem: WireNvMemoryDescParams,
    ecc_error_notifier_mem: WireNvMemoryDescParams,
    process_id: u32,
    sub_process_id: u32,
    encrypt_iv: [u32; CC_CHAN_ALLOC_IV_SIZE_DWORD],
    decrypt_iv: [u32; CC_CHAN_ALLOC_IV_SIZE_DWORD],
    hmac_nonce: [u32; CC_CHAN_ALLOC_NONCE_SIZE_DWORD],
    tpc_config_id: u32,
    _pad1: u32,
}
const _: () = assert!(size_of::<WireNvChannelAllocParams>() == SIZE_NV_CHANNEL_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, gp_fifo_offset) == 0x08);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, gp_fifo_entries) == 0x10);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, h_userd_memory) == 0x24);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, userd_offset) == 0x48);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, engine_type) == 0x88);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, cid) == 0x8c);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, instance_mem) == 0x98);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, userd_mem) == 0xb0);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, ramfc_mem) == 0xc8);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, mthdbuf_mem) == 0xe0);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, h_phys_channel_group) == 0xf8);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, internal_flags) == 0xfc);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, error_notifier_mem) == 0x100);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, ecc_error_notifier_mem) == 0x118);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, process_id) == 0x130);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, hmac_nonce) == 0x150);
const _: () = assert!(offset_of!(WireNvChannelAllocParams, tpc_config_id) == 0x170);

#[repr(C)]
struct WireNvc6b5AllocParams {
    version: u32,
    engine_type: u32,
}
const _: () = assert!(size_of::<WireNvc6b5AllocParams>() == SIZE_NVC6B5_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNvc6b5AllocParams, engine_type) == 0x04);

#[repr(C)]
struct WireNvGrAllocParams {
    version: u32,
    flags: u32,
    size: u32,
    caps: u32,
}
const _: () = assert!(size_of::<WireNvGrAllocParams>() == SIZE_NV_GR_ALLOC_PARAMS);
const _: () = assert!(offset_of!(WireNvGrAllocParams, size) == 0x08);
const _: () = assert!(offset_of!(WireNvGrAllocParams, caps) == 0x0c);

#[repr(C)]
struct WireNva06fScheduleParams {
    b_enable: u8,
    b_skip_submit: u8,
    b_skip_enable: u8,
}
const _: () = assert!(size_of::<WireNva06fScheduleParams>() == SIZE_NVA06F_GPFIFO_SCHEDULE_PARAMS);

#[repr(C)]
struct WireNvc36fWorkSubmitTokenParams {
    work_submit_token: u32,
}
type WTok = WireNvc36fWorkSubmitTokenParams;
const _: () = assert!(size_of::<WTok>() == SIZE_NVC36F_WORK_SUBMIT_TOKEN_PARAMS);

#[repr(C)]
struct WireNv2080GpuGetEnginesV2Params {
    engine_count: u32,
    engine_list: [u32; NV2080_GPU_MAX_ENGINES_LIST_SIZE],
}
type WEng = WireNv2080GpuGetEnginesV2Params;
const _: () = assert!(size_of::<WEng>() == SIZE_NV2080_GPU_GET_ENGINES_V2_PARAMS);
const _: () = assert!(offset_of!(WireNv2080GpuGetEnginesV2Params, engine_list) == 0x04);

#[repr(C)]
struct WireNv2080FifoGetPhysChCountParams {
    phys_channel_count: u32,
    phys_channel_count_in_use: u32,
}
const _: () = assert!(
    size_of::<WireNv2080FifoGetPhysChCountParams>() == SIZE_NV2080_FIFO_GET_PHYS_CH_COUNT_PARAMS
);

#[repr(C)]
struct WireNv2080FifoInfoEntry {
    index: u32,
    data: u32,
}
const _: () = assert!(size_of::<WireNv2080FifoInfoEntry>() == SIZE_NV2080_FIFO_INFO_ENTRY);

#[repr(C)]
struct WireNv2080FifoGetInfoParams {
    fifo_info_tbl_size: u32,
    fifo_info_tbl: [WireNv2080FifoInfoEntry; NV2080_CTRL_FIFO_GET_INFO_MAX_ENTRIES],
    engine_type: u32,
}
const _: () = assert!(size_of::<WireNv2080FifoGetInfoParams>() == SIZE_NV2080_FIFO_GET_INFO_PARAMS);
const _: () = assert!(offset_of!(WireNv2080FifoGetInfoParams, engine_type) == 0x804);

#[repr(C)]
struct WireNv2080FifoMemInfo {
    aperture: u32,
    _pad0: u32,
    base: u64,
    size: u64,
}
const _: () = assert!(size_of::<WireNv2080FifoMemInfo>() == SIZE_NV2080_FIFO_MEM_INFO);
const _: () = assert!(offset_of!(WireNv2080FifoMemInfo, base) == 0x08);
const _: () = assert!(offset_of!(WireNv2080FifoMemInfo, size) == 0x10);

#[repr(C)]
struct WireNv2080FifoChannelMemInfo {
    inst: WireNv2080FifoMemInfo,
    ramfc: WireNv2080FifoMemInfo,
    method_buf: [WireNv2080FifoMemInfo; NV2080_CTRL_FIFO_GET_CHANNEL_MEM_INFO_MAX_COUNT],
    method_buf_count: u32,
    _pad0: u32,
}
type WCmi = WireNv2080FifoChannelMemInfo;
const _: () = assert!(size_of::<WCmi>() == SIZE_NV2080_FIFO_CHANNEL_MEM_INFO);
const _: () = assert!(offset_of!(WireNv2080FifoChannelMemInfo, ramfc) == 0x18);
const _: () = assert!(offset_of!(WireNv2080FifoChannelMemInfo, method_buf) == 0x30);
const _: () = assert!(offset_of!(WireNv2080FifoChannelMemInfo, method_buf_count) == 0x60);

#[repr(C)]
struct WireNv2080FifoGetChannelMemInfoParams {
    h_channel: u32,
    _pad0: u32,
    ch_mem_info: WireNv2080FifoChannelMemInfo,
}
const _: () = assert!(
    size_of::<WireNv2080FifoGetChannelMemInfoParams>()
        == SIZE_NV2080_FIFO_GET_CHANNEL_MEM_INFO_PARAMS
);
const _: () = assert!(offset_of!(WireNv2080FifoGetChannelMemInfoParams, ch_mem_info) == 0x08);

#[repr(C)]
struct WireNv2080FifoDeviceEntry {
    engine_data: [u32; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_DATA_TYPES],
    pbdma_ids: [u32; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_PBDMA],
    pbdma_fault_ids: [u32; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_PBDMA],
    num_pbdmas: u32,
    engine_name: [u8; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_NAME_LEN],
}
const _: () = assert!(size_of::<WireNv2080FifoDeviceEntry>() == SIZE_NV2080_FIFO_DEVICE_ENTRY);
const _: () = assert!(offset_of!(WireNv2080FifoDeviceEntry, pbdma_ids) == 0x48);
const _: () = assert!(offset_of!(WireNv2080FifoDeviceEntry, num_pbdmas) == 0x58);
const _: () = assert!(offset_of!(WireNv2080FifoDeviceEntry, engine_name) == 0x5c);

#[repr(C)]
struct WireNv2080GpuPromoteCtxBufferEntry {
    gpu_phys_addr: u64,
    gpu_virt_addr: u64,
    size: u64,
    phys_attr: u32,
    buffer_id: u16,
    b_initialize: u8,
    b_nonmapped: u8,
}
const _: () = assert!(
    size_of::<WireNv2080GpuPromoteCtxBufferEntry>() == SIZE_NV2080_GPU_PROMOTE_CTX_BUFFER_ENTRY
);
const _: () = assert!(offset_of!(WireNv2080GpuPromoteCtxBufferEntry, phys_attr) == 0x18);
const _: () = assert!(offset_of!(WireNv2080GpuPromoteCtxBufferEntry, buffer_id) == 0x1c);

#[repr(C)]
struct WireNv2080GpuPromoteCtxParams {
    engine_type: u32,
    h_client: u32,
    ch_id: u32,
    h_chan_client: u32,
    h_object: u32,
    h_virt_memory: u32,
    virt_address: u64,
    size: u64,
    entry_count: u32,
    _pad0: u32,
    promote_entry:
        [WireNv2080GpuPromoteCtxBufferEntry; NV2080_CTRL_GPU_PROMOTE_CONTEXT_MAX_ENTRIES],
}
type WPrm = WireNv2080GpuPromoteCtxParams;
const _: () = assert!(size_of::<WPrm>() == SIZE_NV2080_GPU_PROMOTE_CTX_PARAMS);
const _: () = assert!(offset_of!(WireNv2080GpuPromoteCtxParams, virt_address) == 0x18);
const _: () = assert!(offset_of!(WireNv2080GpuPromoteCtxParams, entry_count) == 0x28);
const _: () = assert!(offset_of!(WireNv2080GpuPromoteCtxParams, promote_entry) == 0x30);

#[repr(C)]
struct WireNv2080GrCtxswZcullBindParams {
    h_client: u32,
    h_channel: u32,
    v_mem_ptr: u64,
    zcull_mode: u32,
    _pad0: u32,
}
const _: () = assert!(
    size_of::<WireNv2080GrCtxswZcullBindParams>() == SIZE_NV2080_GR_CTXSW_ZCULL_BIND_PARAMS
);
const _: () = assert!(offset_of!(WireNv2080GrCtxswZcullBindParams, v_mem_ptr) == 0x08);
const _: () = assert!(offset_of!(WireNv2080GrCtxswZcullBindParams, zcull_mode) == 0x10);

// ---------------------------------------------------------------------------
// Errors & Decoded RM Status
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChannelAllocError {
    BufferTooSmall,
    InvalidInput,
    InvalidCapacity,
    InvalidEngineMask,
    InvalidPageSize,
    ZeroVram,
    HandleExhausted,
    VaRangeOverflow,
    StepOutOfRange,
    UnsupportedArch,
    BadReplyCount,
    MissingReplyData,
    ScheduleValidation,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RmStatusKind {
    Ok,
    Generic,
    InvalidArgument,
    InvalidObjectHandle,
    InvalidChannel,
    InvalidState,
    InvalidParamStruct,
    NotSupported,
    InsufficientResources,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DecodedRmStatus {
    pub raw: u32,
    pub kind: RmStatusKind,
}

impl DecodedRmStatus {
    pub const fn is_ok(self) -> bool {
        self.raw == 0
    }
}

/// Decodes raw 32-bit `NV_STATUS` (`nvstatuscodes.h` common values).
pub const fn decode_rm_status(raw: u32) -> DecodedRmStatus {
    let kind = match raw {
        0x0000_0000 => RmStatusKind::Ok,
        0x0000_0001 => RmStatusKind::Generic,
        0x0000_0019 => RmStatusKind::InsufficientResources,
        0x0000_001f => RmStatusKind::InvalidArgument,
        0x0000_0020 => RmStatusKind::InvalidChannel,
        0x0000_002d => RmStatusKind::InvalidObjectHandle,
        0x0000_0038 => RmStatusKind::InvalidState,
        0x0000_0056 => RmStatusKind::NotSupported,
        0x0000_0065 => RmStatusKind::InvalidParamStruct,
        _ => RmStatusKind::Other,
    };
    DecodedRmStatus { raw, kind }
}

// ---------------------------------------------------------------------------
// Bounds-Checked Little-Endian Serialization Primitives
// ---------------------------------------------------------------------------
struct BufWriter<'a> {
    buf: &'a mut [u8],
    pos: usize,
}

impl<'a> BufWriter<'a> {
    fn new(buf: &'a mut [u8], exact_len: usize) -> Result<Self, ChannelAllocError> {
        let slice = buf
            .get_mut(..exact_len)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        slice.fill(0);
        Ok(Self { buf: slice, pos: 0 })
    }

    fn write_at_u8(&mut self, offset: usize, val: u8) -> Result<(), ChannelAllocError> {
        let slot = self
            .buf
            .get_mut(offset)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        *slot = val;
        Ok(())
    }

    fn write_at_u16(&mut self, offset: usize, val: u16) -> Result<(), ChannelAllocError> {
        let end = offset
            .checked_add(2)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let dst = self
            .buf
            .get_mut(offset..end)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        dst.copy_from_slice(&val.to_le_bytes());
        Ok(())
    }

    fn write_at_u32(&mut self, offset: usize, val: u32) -> Result<(), ChannelAllocError> {
        let end = offset
            .checked_add(4)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let dst = self
            .buf
            .get_mut(offset..end)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        dst.copy_from_slice(&val.to_le_bytes());
        Ok(())
    }

    fn write_at_i32(&mut self, offset: usize, val: i32) -> Result<(), ChannelAllocError> {
        self.write_at_u32(offset, val as u32)
    }

    fn write_at_u64(&mut self, offset: usize, val: u64) -> Result<(), ChannelAllocError> {
        let end = offset
            .checked_add(8)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let dst = self
            .buf
            .get_mut(offset..end)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        dst.copy_from_slice(&val.to_le_bytes());
        Ok(())
    }

    fn write_at_bytes(&mut self, offset: usize, src: &[u8]) -> Result<(), ChannelAllocError> {
        let end = offset
            .checked_add(src.len())
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let dst = self
            .buf
            .get_mut(offset..end)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        for (d, s) in dst.iter_mut().zip(src.iter()) {
            *d = *s;
        }
        Ok(())
    }

    fn push_u8(&mut self, val: u8) -> Result<(), ChannelAllocError> {
        self.write_at_u8(self.pos, val)?;
        self.pos += 1;
        Ok(())
    }

    fn push_u32(&mut self, val: u32) -> Result<(), ChannelAllocError> {
        self.write_at_u32(self.pos, val)?;
        self.pos += 4;
        Ok(())
    }

    fn push_u64(&mut self, val: u64) -> Result<(), ChannelAllocError> {
        self.write_at_u64(self.pos, val)?;
        self.pos += 8;
        Ok(())
    }

    fn skip(&mut self, bytes: usize) -> Result<(), ChannelAllocError> {
        let next = self
            .pos
            .checked_add(bytes)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        if next > self.buf.len() {
            return Err(ChannelAllocError::BufferTooSmall);
        }
        self.pos = next;
        Ok(())
    }

    fn finish(self) -> usize {
        self.buf.len()
    }
}

struct BufReader<'a> {
    buf: &'a [u8],
}

impl<'a> BufReader<'a> {
    fn new(buf: &'a [u8], min_len: usize) -> Result<Self, ChannelAllocError> {
        if buf.len() < min_len {
            return Err(ChannelAllocError::BufferTooSmall);
        }
        Ok(Self { buf })
    }

    fn read_u32(&self, offset: usize) -> Result<u32, ChannelAllocError> {
        let end = offset
            .checked_add(4)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let src = self
            .buf
            .get(offset..end)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let bytes: [u8; 4] = src
            .try_into()
            .map_err(|_| ChannelAllocError::BufferTooSmall)?;
        Ok(u32::from_le_bytes(bytes))
    }

    fn read_u64(&self, offset: usize) -> Result<u64, ChannelAllocError> {
        let end = offset
            .checked_add(8)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let src = self
            .buf
            .get(offset..end)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let bytes: [u8; 8] = src
            .try_into()
            .map_err(|_| ChannelAllocError::BufferTooSmall)?;
        Ok(u64::from_le_bytes(bytes))
    }

    fn read_bytes<const N: usize>(&self, offset: usize) -> Result<[u8; N], ChannelAllocError> {
        let end = offset
            .checked_add(N)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        let src = self
            .buf
            .get(offset..end)
            .ok_or(ChannelAllocError::BufferTooSmall)?;
        src.try_into()
            .map_err(|_| ChannelAllocError::BufferTooSmall)
    }
}

// ---------------------------------------------------------------------------
// (1) Typed Parameter Structs & Byte-Exact Encoders
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nv0000AllocParams {
    pub h_client: u32,
    pub process_id: u32,
    pub process_name_ascii: [u8; 16],
    pub p_os_pid_info: u64,
}

impl Nv0000AllocParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV0000_ALLOC_PARAMS)?;
        w.write_at_u32(offset_of!(WireNv0000AllocParams, h_client), self.h_client)?;
        w.write_at_u32(
            offset_of!(WireNv0000AllocParams, process_id),
            self.process_id,
        )?;
        w.write_at_bytes(
            offset_of!(WireNv0000AllocParams, process_name),
            &self.process_name_ascii,
        )?;
        w.write_at_u64(
            offset_of!(WireNv0000AllocParams, p_os_pid_info),
            self.p_os_pid_info,
        )?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nv0080AllocParams {
    pub device_id: u32,
    pub h_client_share: u32,
    pub h_target_client: u32,
    pub h_target_device: u32,
    pub flags: u32,
    pub va_space_size: u64,
    pub va_start_internal: u64,
    pub va_limit_internal: u64,
    pub va_mode: u32,
}

impl Nv0080AllocParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV0080_ALLOC_PARAMS)?;
        w.push_u32(self.device_id)?;
        w.push_u32(self.h_client_share)?;
        w.push_u32(self.h_target_client)?;
        w.push_u32(self.h_target_device)?;
        w.push_u32(self.flags)?;
        w.skip(4)?;
        w.push_u64(self.va_space_size)?;
        w.push_u64(self.va_start_internal)?;
        w.push_u64(self.va_limit_internal)?;
        w.push_u32(self.va_mode)?;
        w.skip(4)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nv2080AllocParams {
    pub sub_device_id: u32,
}

impl Nv2080AllocParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV2080_ALLOC_PARAMS)?;
        w.push_u32(self.sub_device_id)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvVaSpaceAllocParams {
    pub index: u32,
    pub flags: u32,
    pub va_size: u64,
    pub va_start_internal: u64,
    pub va_limit_internal: u64,
    pub big_page_size: u32,
    pub va_base: u64,
    pub pasid: u32,
}

impl NvVaSpaceAllocParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV_VASPACE_ALLOC_PARAMS)?;
        w.push_u32(self.index)?;
        w.push_u32(self.flags)?;
        w.push_u64(self.va_size)?;
        w.push_u64(self.va_start_internal)?;
        w.push_u64(self.va_limit_internal)?;
        w.push_u32(self.big_page_size)?;
        w.skip(4)?;
        w.push_u64(self.va_base)?;
        w.push_u32(self.pasid)?;
        w.skip(4)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvMemoryAllocParams {
    pub owner: u32,
    pub mem_type: u32,
    pub flags: u32,
    pub width: u32,
    pub height: u32,
    pub pitch: i32,
    pub attr: u32,
    pub attr2: u32,
    pub format: u32,
    pub compr_covg: u32,
    pub zcull_covg: u32,
    pub range_lo: u64,
    pub range_hi: u64,
    pub size: u64,
    pub alignment: u64,
    pub offset: u64,
    pub limit: u64,
    pub address: u64,
    pub ctag_offset: u32,
    pub h_va_space: u32,
    pub internalflags: u32,
    pub tag: u32,
    pub numa_node: i32,
}

impl NvMemoryAllocParams {
    pub const fn empty() -> Self {
        Self {
            owner: 0,
            mem_type: NVOS32_TYPE_DMA,
            flags: 0,
            width: 0,
            height: 0,
            pitch: 0,
            attr: 0,
            attr2: 0,
            format: 0,
            compr_covg: 0,
            zcull_covg: 0,
            range_lo: 0,
            range_hi: 0,
            size: 0,
            alignment: 0,
            offset: 0,
            limit: 0,
            address: 0,
            ctag_offset: 0,
            h_va_space: 0,
            internalflags: 0,
            tag: 0,
            numa_node: -1,
        }
    }

    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV_MEMORY_ALLOC_PARAMS)?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, owner), self.owner)?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, mem_type), self.mem_type)?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, flags), self.flags)?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, width), self.width)?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, height), self.height)?;
        w.write_at_i32(offset_of!(WireNvMemoryAllocParams, pitch), self.pitch)?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, attr), self.attr)?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, attr2), self.attr2)?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, format), self.format)?;
        w.write_at_u32(
            offset_of!(WireNvMemoryAllocParams, compr_covg),
            self.compr_covg,
        )?;
        w.write_at_u32(
            offset_of!(WireNvMemoryAllocParams, zcull_covg),
            self.zcull_covg,
        )?;
        w.write_at_u64(offset_of!(WireNvMemoryAllocParams, range_lo), self.range_lo)?;
        w.write_at_u64(offset_of!(WireNvMemoryAllocParams, range_hi), self.range_hi)?;
        w.write_at_u64(offset_of!(WireNvMemoryAllocParams, size), self.size)?;
        w.write_at_u64(
            offset_of!(WireNvMemoryAllocParams, alignment),
            self.alignment,
        )?;
        w.write_at_u64(offset_of!(WireNvMemoryAllocParams, offset), self.offset)?;
        w.write_at_u64(offset_of!(WireNvMemoryAllocParams, limit), self.limit)?;
        w.write_at_u64(offset_of!(WireNvMemoryAllocParams, address), self.address)?;
        w.write_at_u32(
            offset_of!(WireNvMemoryAllocParams, ctag_offset),
            self.ctag_offset,
        )?;
        w.write_at_u32(
            offset_of!(WireNvMemoryAllocParams, h_va_space),
            self.h_va_space,
        )?;
        w.write_at_u32(
            offset_of!(WireNvMemoryAllocParams, internalflags),
            self.internalflags,
        )?;
        w.write_at_u32(offset_of!(WireNvMemoryAllocParams, tag), self.tag)?;
        w.write_at_i32(
            offset_of!(WireNvMemoryAllocParams, numa_node),
            self.numa_node,
        )?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvChannelGroupAllocParams {
    pub h_object_error: u32,
    pub h_object_ecc_error: u32,
    pub h_va_space: u32,
    pub engine_type: u32,
    pub b_is_calling_context_vgpu_plugin: bool,
    pub reserved: u32,
    pub reserved2: u32,
    pub internal_flags: u32,
}

impl NvChannelGroupAllocParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV_CHANNEL_GROUP_ALLOC_PARAMS)?;
        w.push_u32(self.h_object_error)?;
        w.push_u32(self.h_object_ecc_error)?;
        w.push_u32(self.h_va_space)?;
        w.push_u32(self.engine_type)?;
        w.push_u8(u8::from(self.b_is_calling_context_vgpu_plugin))?;
        w.skip(3)?;
        w.push_u32(self.reserved)?;
        w.push_u32(self.reserved2)?;
        w.push_u32(self.internal_flags)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvMemoryDescParams {
    pub base: u64,
    pub size: u64,
    pub address_space: u32,
    pub cache_attrib: u32,
}

impl NvMemoryDescParams {
    pub const fn empty() -> Self {
        Self {
            base: 0,
            size: 0,
            address_space: 0,
            cache_attrib: 0,
        }
    }

    fn write_at(&self, w: &mut BufWriter<'_>, offset: usize) -> Result<(), ChannelAllocError> {
        w.write_at_u64(offset + offset_of!(WireNvMemoryDescParams, base), self.base)?;
        w.write_at_u64(offset + offset_of!(WireNvMemoryDescParams, size), self.size)?;
        w.write_at_u32(
            offset + offset_of!(WireNvMemoryDescParams, address_space),
            self.address_space,
        )?;
        w.write_at_u32(
            offset + offset_of!(WireNvMemoryDescParams, cache_attrib),
            self.cache_attrib,
        )?;
        Ok(())
    }

    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV_MEMORY_DESC_PARAMS)?;
        self.write_at(&mut w, 0)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvChannelAllocParams {
    pub h_object_error: u32,
    pub h_object_buffer: u32,
    pub gp_fifo_offset: u64,
    pub gp_fifo_entries: u32,
    pub flags: u32,
    pub h_context_share: u32,
    pub h_va_space: u32,
    pub h_handle_va_space: u32,
    pub h_userd_memory: [u32; NV_MAX_SUBDEVICES],
    pub userd_offset: [u64; NV_MAX_SUBDEVICES],
    pub engine_type: u32,
    pub cid: u32,
    pub sub_device_id: u32,
    pub h_object_ecc_error: u32,
    pub instance_mem: NvMemoryDescParams,
    pub userd_mem: NvMemoryDescParams,
    pub ramfc_mem: NvMemoryDescParams,
    pub mthdbuf_mem: NvMemoryDescParams,
    pub h_phys_channel_group: u32,
    pub internal_flags: u32,
    pub error_notifier_mem: NvMemoryDescParams,
    pub ecc_error_notifier_mem: NvMemoryDescParams,
    pub process_id: u32,
    pub sub_process_id: u32,
    pub encrypt_iv: [u32; CC_CHAN_ALLOC_IV_SIZE_DWORD],
    pub decrypt_iv: [u32; CC_CHAN_ALLOC_IV_SIZE_DWORD],
    pub hmac_nonce: [u32; CC_CHAN_ALLOC_NONCE_SIZE_DWORD],
    pub tpc_config_id: u32,
}

impl NvChannelAllocParams {
    pub const fn empty() -> Self {
        Self {
            h_object_error: 0,
            h_object_buffer: 0,
            gp_fifo_offset: 0,
            gp_fifo_entries: 0,
            flags: 0,
            h_context_share: 0,
            h_va_space: 0,
            h_handle_va_space: 0,
            h_userd_memory: [0; NV_MAX_SUBDEVICES],
            userd_offset: [0; NV_MAX_SUBDEVICES],
            engine_type: 0,
            cid: 0,
            sub_device_id: 0,
            h_object_ecc_error: 0,
            instance_mem: NvMemoryDescParams::empty(),
            userd_mem: NvMemoryDescParams::empty(),
            ramfc_mem: NvMemoryDescParams::empty(),
            mthdbuf_mem: NvMemoryDescParams::empty(),
            h_phys_channel_group: 0,
            internal_flags: 0,
            error_notifier_mem: NvMemoryDescParams::empty(),
            ecc_error_notifier_mem: NvMemoryDescParams::empty(),
            process_id: 0,
            sub_process_id: 0,
            encrypt_iv: [0; CC_CHAN_ALLOC_IV_SIZE_DWORD],
            decrypt_iv: [0; CC_CHAN_ALLOC_IV_SIZE_DWORD],
            hmac_nonce: [0; CC_CHAN_ALLOC_NONCE_SIZE_DWORD],
            tpc_config_id: 0,
        }
    }

    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV_CHANNEL_ALLOC_PARAMS)?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, h_object_error),
            self.h_object_error,
        )?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, h_object_buffer),
            self.h_object_buffer,
        )?;
        w.write_at_u64(
            offset_of!(WireNvChannelAllocParams, gp_fifo_offset),
            self.gp_fifo_offset,
        )?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, gp_fifo_entries),
            self.gp_fifo_entries,
        )?;
        w.write_at_u32(offset_of!(WireNvChannelAllocParams, flags), self.flags)?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, h_context_share),
            self.h_context_share,
        )?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, h_va_space),
            self.h_va_space,
        )?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, h_handle_va_space),
            self.h_handle_va_space,
        )?;
        let h_userd_base = offset_of!(WireNvChannelAllocParams, h_userd_memory);
        for (idx, h) in self.h_userd_memory.iter().enumerate() {
            w.write_at_u32(h_userd_base + idx * 4, *h)?;
        }
        let userd_off_base = offset_of!(WireNvChannelAllocParams, userd_offset);
        for (idx, off) in self.userd_offset.iter().enumerate() {
            w.write_at_u64(userd_off_base + idx * 8, *off)?;
        }
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, engine_type),
            self.engine_type,
        )?;
        w.write_at_u32(offset_of!(WireNvChannelAllocParams, cid), self.cid)?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, sub_device_id),
            self.sub_device_id,
        )?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, h_object_ecc_error),
            self.h_object_ecc_error,
        )?;
        self.instance_mem
            .write_at(&mut w, offset_of!(WireNvChannelAllocParams, instance_mem))?;
        self.userd_mem
            .write_at(&mut w, offset_of!(WireNvChannelAllocParams, userd_mem))?;
        self.ramfc_mem
            .write_at(&mut w, offset_of!(WireNvChannelAllocParams, ramfc_mem))?;
        self.mthdbuf_mem
            .write_at(&mut w, offset_of!(WireNvChannelAllocParams, mthdbuf_mem))?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, h_phys_channel_group),
            self.h_phys_channel_group,
        )?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, internal_flags),
            self.internal_flags,
        )?;
        self.error_notifier_mem.write_at(
            &mut w,
            offset_of!(WireNvChannelAllocParams, error_notifier_mem),
        )?;
        self.ecc_error_notifier_mem.write_at(
            &mut w,
            offset_of!(WireNvChannelAllocParams, ecc_error_notifier_mem),
        )?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, process_id),
            self.process_id,
        )?;
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, sub_process_id),
            self.sub_process_id,
        )?;
        let enc_base = offset_of!(WireNvChannelAllocParams, encrypt_iv);
        for (idx, word) in self.encrypt_iv.iter().enumerate() {
            w.write_at_u32(enc_base + idx * 4, *word)?;
        }
        let dec_base = offset_of!(WireNvChannelAllocParams, decrypt_iv);
        for (idx, word) in self.decrypt_iv.iter().enumerate() {
            w.write_at_u32(dec_base + idx * 4, *word)?;
        }
        let hmac_base = offset_of!(WireNvChannelAllocParams, hmac_nonce);
        for (idx, word) in self.hmac_nonce.iter().enumerate() {
            w.write_at_u32(hmac_base + idx * 4, *word)?;
        }
        w.write_at_u32(
            offset_of!(WireNvChannelAllocParams, tpc_config_id),
            self.tpc_config_id,
        )?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nvc6b5AllocParams {
    pub version: u32,
    pub engine_type: u32,
}

impl Nvc6b5AllocParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NVC6B5_ALLOC_PARAMS)?;
        w.push_u32(self.version)?;
        w.push_u32(self.engine_type)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvGrAllocParams {
    pub version: u32,
    pub flags: u32,
    pub size: u32,
    pub caps: u32,
}

impl NvGrAllocParams {
    pub const fn new(flags: u32) -> Self {
        Self {
            version: NV_GR_ALLOCATION_PARAMETERS_VERSION_2,
            flags,
            size: SIZE_NV_GR_ALLOC_PARAMS as u32,
            caps: 0,
        }
    }

    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV_GR_ALLOC_PARAMS)?;
        w.push_u32(self.version)?;
        w.push_u32(self.flags)?;
        w.push_u32(self.size)?;
        w.push_u32(self.caps)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nva06fScheduleParams {
    pub b_enable: bool,
    pub b_skip_submit: bool,
    pub b_skip_enable: bool,
}

impl Nva06fScheduleParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        if self.b_enable && self.b_skip_submit && self.b_skip_enable {
            return Err(ChannelAllocError::ScheduleValidation);
        }
        let mut w = BufWriter::new(dst, SIZE_NVA06F_GPFIFO_SCHEDULE_PARAMS)?;
        w.push_u8(u8::from(self.b_enable))?;
        w.push_u8(u8::from(self.b_skip_submit))?;
        w.push_u8(u8::from(self.b_skip_enable))?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nvc36fWorkSubmitTokenParams {
    pub work_submit_token: u32,
}

impl Nvc36fWorkSubmitTokenParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NVC36F_WORK_SUBMIT_TOKEN_PARAMS)?;
        w.push_u32(self.work_submit_token)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nv2080GpuPromoteCtxBufferEntry {
    pub gpu_phys_addr: u64,
    pub gpu_virt_addr: u64,
    pub size: u64,
    pub phys_attr: u32,
    pub buffer_id: u16,
    pub b_initialize: bool,
    pub b_nonmapped: bool,
}

impl Nv2080GpuPromoteCtxBufferEntry {
    pub const fn empty() -> Self {
        Self {
            gpu_phys_addr: 0,
            gpu_virt_addr: 0,
            size: 0,
            phys_attr: 0,
            buffer_id: 0,
            b_initialize: false,
            b_nonmapped: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nv2080GpuPromoteCtxRequest<'a> {
    pub engine_type: u32,
    pub h_client: u32,
    pub ch_id: u32,
    pub h_chan_client: u32,
    pub h_object: u32,
    pub h_virt_memory: u32,
    pub virt_address: u64,
    pub size: u64,
    pub entries: &'a [Nv2080GpuPromoteCtxBufferEntry],
}

impl<'a> Nv2080GpuPromoteCtxRequest<'a> {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        if self.entries.len() > NV2080_CTRL_GPU_PROMOTE_CONTEXT_MAX_ENTRIES {
            return Err(ChannelAllocError::InvalidCapacity);
        }
        let mut w = BufWriter::new(dst, SIZE_NV2080_GPU_PROMOTE_CTX_PARAMS)?;
        w.write_at_u32(
            offset_of!(WireNv2080GpuPromoteCtxParams, engine_type),
            self.engine_type,
        )?;
        w.write_at_u32(
            offset_of!(WireNv2080GpuPromoteCtxParams, h_client),
            self.h_client,
        )?;
        w.write_at_u32(offset_of!(WireNv2080GpuPromoteCtxParams, ch_id), self.ch_id)?;
        w.write_at_u32(
            offset_of!(WireNv2080GpuPromoteCtxParams, h_chan_client),
            self.h_chan_client,
        )?;
        w.write_at_u32(
            offset_of!(WireNv2080GpuPromoteCtxParams, h_object),
            self.h_object,
        )?;
        w.write_at_u32(
            offset_of!(WireNv2080GpuPromoteCtxParams, h_virt_memory),
            self.h_virt_memory,
        )?;
        w.write_at_u64(
            offset_of!(WireNv2080GpuPromoteCtxParams, virt_address),
            self.virt_address,
        )?;
        w.write_at_u64(offset_of!(WireNv2080GpuPromoteCtxParams, size), self.size)?;
        w.write_at_u32(
            offset_of!(WireNv2080GpuPromoteCtxParams, entry_count),
            self.entries.len() as u32,
        )?;
        let base = offset_of!(WireNv2080GpuPromoteCtxParams, promote_entry);
        for (idx, entry) in self.entries.iter().enumerate() {
            if entry.b_nonmapped && !entry.b_initialize {
                return Err(ChannelAllocError::InvalidInput);
            }
            let e_off = base + idx * SIZE_NV2080_GPU_PROMOTE_CTX_BUFFER_ENTRY;
            w.write_at_u64(e_off, entry.gpu_phys_addr)?;
            w.write_at_u64(e_off + 0x08, entry.gpu_virt_addr)?;
            w.write_at_u64(e_off + 0x10, entry.size)?;
            w.write_at_u32(e_off + 0x18, entry.phys_attr)?;
            w.write_at_u16(e_off + 0x1c, entry.buffer_id)?;
            w.write_at_u8(e_off + 0x1e, u8::from(entry.b_initialize))?;
            w.write_at_u8(e_off + 0x1f, u8::from(entry.b_nonmapped))?;
        }
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nv2080GrCtxswZcullBindParams {
    pub h_client: u32,
    pub h_channel: u32,
    pub v_mem_ptr: u64,
    pub zcull_mode: u32,
}

impl Nv2080GrCtxswZcullBindParams {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        let mut w = BufWriter::new(dst, SIZE_NV2080_GR_CTXSW_ZCULL_BIND_PARAMS)?;
        w.push_u32(self.h_client)?;
        w.push_u32(self.h_channel)?;
        w.push_u64(self.v_mem_ptr)?;
        w.push_u32(self.zcull_mode)?;
        w.skip(4)?;
        Ok(w.finish())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Nv2080FifoGetInfoRequest<'a> {
    pub indices: &'a [u32],
    pub engine_type: u32,
}

impl<'a> Nv2080FifoGetInfoRequest<'a> {
    pub fn encode(&self, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
        if self.indices.len() > NV2080_CTRL_FIFO_GET_INFO_MAX_ENTRIES {
            return Err(ChannelAllocError::InvalidCapacity);
        }
        let mut w = BufWriter::new(dst, SIZE_NV2080_FIFO_GET_INFO_PARAMS)?;
        w.write_at_u32(0, self.indices.len() as u32)?;
        for (idx, item) in self.indices.iter().enumerate() {
            w.write_at_u32(4 + idx * SIZE_NV2080_FIFO_INFO_ENTRY, *item)?;
        }
        w.write_at_u32(
            offset_of!(WireNv2080FifoGetInfoParams, engine_type),
            self.engine_type,
        )?;
        Ok(w.finish())
    }
}

pub fn encode_fifo_get_channel_mem_info_request(
    h_channel: u32,
    dst: &mut [u8],
) -> Result<usize, ChannelAllocError> {
    let mut w = BufWriter::new(dst, SIZE_NV2080_FIFO_GET_CHANNEL_MEM_INFO_PARAMS)?;
    w.write_at_u32(0, h_channel)?;
    Ok(w.finish())
}

pub fn encode_zero_params(size: usize, dst: &mut [u8]) -> Result<usize, ChannelAllocError> {
    let w = BufWriter::new(dst, size)?;
    Ok(w.finish())
}

// ---------------------------------------------------------------------------
// (2) Pure `ChannelBringupPlan` Builder, Teardown & Partial-Failure Rollback
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuArchFamily {
    AmpereGa10x,
    AdaAd10x,
    HopperGh10x,
    BlackwellGb10x,
    BlackwellGb20x,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineCapMask {
    pub has_gr0: bool,
    pub copy_engine_mask: u16, // bit i => NV2080_ENGINE_TYPE_COPY(i)
    pub has_nvdec0: bool,
    pub has_nvenc0: bool,
    pub has_ofa0: bool,
}

impl EngineCapMask {
    pub const fn ga10x_typical() -> Self {
        Self {
            has_gr0: true,
            copy_engine_mask: 0b0000_0111, // COPY0..COPY2
            has_nvdec0: true,
            has_nvenc0: true,
            has_ofa0: true,
        }
    }

    pub const fn supports(&self, engine: TargetEngine) -> bool {
        match engine {
            TargetEngine::Graphics3D | TargetEngine::Compute => self.has_gr0,
            TargetEngine::Copy(idx) => idx < 10 && ((self.copy_engine_mask >> idx) & 1) != 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetEngine {
    Copy(u8),
    Compute,
    Graphics3D,
}

impl TargetEngine {
    pub const fn nv2080_engine_type(self) -> Result<u32, ChannelAllocError> {
        match self {
            Self::Graphics3D | Self::Compute => Ok(NV2080_ENGINE_TYPE_GR0),
            Self::Copy(i) if i < 10 => Ok(NV2080_ENGINE_TYPE_COPY0 + (i as u32)),
            Self::Copy(_) => Err(ChannelAllocError::InvalidEngineMask),
        }
    }

    pub const fn engine_class_id(self) -> u32 {
        match self {
            Self::Copy(_) => AMPERE_DMA_COPY_A,
            Self::Compute => AMPERE_COMPUTE_A,
            Self::Graphics3D => AMPERE_A,
        }
    }

    pub const fn needs_gr_ctx_init(self) -> bool {
        matches!(self, Self::Compute | Self::Graphics3D)
    }

    pub const fn needs_zcull_bind(self) -> bool {
        matches!(self, Self::Graphics3D)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdapterFacts {
    pub arch: GpuArchFamily,
    pub engines: EngineCapMask,
    pub vram_bytes: u64,
    pub small_page_size: u32,
    pub big_page_size: u32,
    pub va_size: u64,
    pub device_id: u32,
    pub subdevice_id: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelRequest {
    pub target_engine: TargetEngine,
    pub handle_seed: u32,
    pub existing_client: Option<u32>,
    pub process_id: u32,
    pub va_alloc_base: u64,
    pub gpfifo_entries: u32,
    pub pushbuffer_bytes: u32,
    pub fence_width: FenceWidth,
    pub prefer_sysmem_ring: bool,
    pub node_ordinal: u16,
    pub engine_ordinal: u16,
    pub host_subchannel: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemRole {
    None,
    GpFifoRing,
    Userd,
    PushbufferArena,
    SemaphorePage,
    ErrorNotifier,
    ZcullCtxBuffer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApertureKind {
    Vidmem,
    SysmemCoherent,
}

impl ApertureKind {
    pub const fn memory_class_id(self) -> u32 {
        match self {
            Self::Vidmem => NV01_MEMORY_LOCAL_USER,
            Self::SysmemCoherent => NV01_MEMORY_SYSTEM,
        }
    }

    pub const fn addr_space(self) -> u32 {
        match self {
            Self::Vidmem => ADDR_FBMEM,
            Self::SysmemCoherent => ADDR_SYSMEM,
        }
    }

    pub const fn nvos32_attr(self) -> u32 {
        match self {
            Self::Vidmem => NVOS32_ATTR_LOCATION_VIDMEM | NVOS32_ATTR_COHERENCY_UNCACHED,
            Self::SysmemCoherent => NVOS32_ATTR_LOCATION_PCI | NVOS32_ATTR_COHERENCY_CACHED,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemoryObjectSpec {
    pub role: MemRole,
    pub handle: u32,
    pub aperture: ApertureKind,
    pub size_bytes: u64,
    pub alignment: u64,
    pub gpu_va: u64,
}

impl MemoryObjectSpec {
    pub const fn empty() -> Self {
        Self {
            role: MemRole::None,
            handle: 0,
            aperture: ApertureKind::SysmemCoherent,
            size_bytes: 0,
            alignment: 0,
            gpu_va: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BringupOpKind {
    None,
    AllocObject,
    ControlCall,
    ScheduleEnable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OpParamSpec {
    None,
    ClientAlloc,
    DeviceAlloc,
    SubdeviceAlloc,
    GetEnginesV2,
    GetPhysicalChannelCount,
    GetGrContextBuffersInfo,
    VaSpaceAlloc,
    MemoryAlloc(u8), // index into `ChannelBringupPlan.mem_specs`
    ChannelGroupAlloc,
    ChannelAlloc,
    EngineObjectAlloc,
    PromoteCtx,
    ZcullBind,
    GetWorkSubmitToken,
    ScheduleChannel(bool),
    ScheduleTsg(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BringupOp {
    pub step_index: u8,
    pub kind: BringupOpKind,
    pub h_client: u32,
    pub h_parent: u32,
    pub h_object: u32,
    pub class_or_cmd: u32,
    pub param_bytes_len: u16,
    pub param_spec: OpParamSpec,
}

impl BringupOp {
    pub const fn empty() -> Self {
        Self {
            step_index: 0,
            kind: BringupOpKind::None,
            h_client: 0,
            h_parent: 0,
            h_object: 0,
            class_or_cmd: 0,
            param_bytes_len: 0,
            param_spec: OpParamSpec::None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TeardownOpKind {
    None,
    ScheduleDisable,
    FreeObject,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TeardownOp {
    pub kind: TeardownOpKind,
    pub alloc_step_ref: u8,
    pub h_client: u32,
    pub h_parent: u32,
    pub h_object: u32,
    pub class_or_cmd: u32,
}

impl TeardownOp {
    pub const fn empty() -> Self {
        Self {
            kind: TeardownOpKind::None,
            alloc_step_ref: 0,
            h_client: 0,
            h_parent: 0,
            h_object: 0,
            class_or_cmd: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandleAssignments {
    pub h_client: u32,
    pub owns_client: bool,
    pub h_device: u32,
    pub h_subdevice: u32,
    pub h_vaspace: u32,
    pub h_tsg: u32,
    pub h_channel: u32,
    pub h_engine: u32,
}

impl HandleAssignments {
    pub const fn empty() -> Self {
        Self {
            h_client: 0,
            owns_client: false,
            h_device: 0,
            h_subdevice: 0,
            h_vaspace: 0,
            h_tsg: 0,
            h_channel: 0,
            h_engine: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanConfigSnapshot {
    pub target_engine: TargetEngine,
    pub engine_type: u32,
    pub process_id: u32,
    pub device_id: u32,
    pub subdevice_id: u32,
    pub va_size: u64,
    pub big_page_size: u32,
    pub gpfifo_entries: u32,
    pub pushbuffer_bytes: u32,
    pub fence_width: FenceWidth,
    pub node_ordinal: u16,
    pub engine_ordinal: u16,
    pub host_subchannel: u8,
}

impl PlanConfigSnapshot {
    pub const fn empty() -> Self {
        Self {
            target_engine: TargetEngine::Copy(0),
            engine_type: NV2080_ENGINE_TYPE_COPY0,
            process_id: 0,
            device_id: 0,
            subdevice_id: 0,
            va_size: 0,
            big_page_size: NV_VASPACE_BIG_PAGE_SIZE_64K,
            gpfifo_entries: 0,
            pushbuffer_bytes: 0,
            fence_width: FenceWidth::Bits32,
            node_ordinal: 0,
            engine_ordinal: 0,
            host_subchannel: 0,
        }
    }
}

pub struct TeardownPlan {
    pub ops: [TeardownOp; MAX_PLAN_OPS],
    pub len: usize,
}

impl TeardownPlan {
    pub const fn empty() -> Self {
        Self {
            ops: [TeardownOp::empty(); MAX_PLAN_OPS],
            len: 0,
        }
    }

    pub fn reset(&mut self) {
        for slot in &mut self.ops {
            *slot = TeardownOp::empty();
        }
        self.len = 0;
    }

    pub fn as_slice(&self) -> &[TeardownOp] {
        let count = self.len.min(MAX_PLAN_OPS);
        self.ops.get(..count).unwrap_or(&[])
    }

    fn push(&mut self, op: TeardownOp) -> Result<(), ChannelAllocError> {
        let slot = self
            .ops
            .get_mut(self.len)
            .ok_or(ChannelAllocError::InvalidCapacity)?;
        *slot = op;
        self.len += 1;
        Ok(())
    }
}

pub struct ChannelBringupPlan {
    pub config: PlanConfigSnapshot,
    pub handles: HandleAssignments,
    pub mem_specs: [MemoryObjectSpec; MAX_MEM_SPECS],
    pub mem_count: usize,
    pub ops: [BringupOp; MAX_PLAN_OPS],
    pub op_count: usize,
}

struct HandleAlloc {
    next: u32,
}

impl HandleAlloc {
    fn new(seed: u32) -> Result<Self, ChannelAllocError> {
        if seed == 0 || seed > u32::MAX - 64 {
            return Err(ChannelAllocError::HandleExhausted);
        }
        Ok(Self { next: seed })
    }

    fn alloc(&mut self) -> Result<u32, ChannelAllocError> {
        let h = self.next;
        self.next = self
            .next
            .checked_add(1)
            .ok_or(ChannelAllocError::HandleExhausted)?;
        if h == 0 {
            return Err(ChannelAllocError::HandleExhausted);
        }
        Ok(h)
    }
}

const fn align_up_u64(val: u64, align: u64) -> Option<u64> {
    if align == 0 || !align.is_power_of_two() {
        return None;
    }
    let mask = align - 1;
    match val.checked_add(mask) {
        Some(v) => Some(v & !mask),
        None => None,
    }
}

impl ChannelBringupPlan {
    pub const fn empty() -> Self {
        Self {
            config: PlanConfigSnapshot::empty(),
            handles: HandleAssignments::empty(),
            mem_specs: [MemoryObjectSpec::empty(); MAX_MEM_SPECS],
            mem_count: 0,
            ops: [BringupOp::empty(); MAX_PLAN_OPS],
            op_count: 0,
        }
    }

    pub fn reset(&mut self) {
        self.config = PlanConfigSnapshot::empty();
        self.handles = HandleAssignments::empty();
        for m in &mut self.mem_specs {
            *m = MemoryObjectSpec::empty();
        }
        self.mem_count = 0;
        for o in &mut self.ops {
            *o = BringupOp::empty();
        }
        self.op_count = 0;
    }

    pub fn ops_slice(&self) -> &[BringupOp] {
        let n = self.op_count.min(MAX_PLAN_OPS);
        self.ops.get(..n).unwrap_or(&[])
    }

    pub fn mem_specs_slice(&self) -> &[MemoryObjectSpec] {
        let n = self.mem_count.min(MAX_MEM_SPECS);
        self.mem_specs.get(..n).unwrap_or(&[])
    }

    pub fn find_mem(&self, role: MemRole) -> Option<&MemoryObjectSpec> {
        self.mem_specs_slice().iter().find(|m| m.role == role)
    }

    fn push_mem(&mut self, spec: MemoryObjectSpec) -> Result<u8, ChannelAllocError> {
        let idx = self.mem_count;
        let slot = self
            .mem_specs
            .get_mut(idx)
            .ok_or(ChannelAllocError::InvalidCapacity)?;
        *slot = spec;
        self.mem_count += 1;
        Ok(idx as u8)
    }

    fn push_op(&mut self, mut op: BringupOp) -> Result<(), ChannelAllocError> {
        let idx = self.op_count;
        let slot = self
            .ops
            .get_mut(idx)
            .ok_or(ChannelAllocError::InvalidCapacity)?;
        op.step_index = idx as u8;
        *slot = op;
        self.op_count += 1;
        Ok(())
    }

    fn push_alloc(
        &mut self,
        h_parent: u32,
        h_object: u32,
        class_id: u32,
        param_bytes_len: usize,
        param_spec: OpParamSpec,
    ) -> Result<(), ChannelAllocError> {
        self.push_op(BringupOp {
            step_index: 0,
            kind: BringupOpKind::AllocObject,
            h_client: self.handles.h_client,
            h_parent,
            h_object,
            class_or_cmd: class_id,
            param_bytes_len: param_bytes_len as u16,
            param_spec,
        })
    }

    fn push_ctrl(
        &mut self,
        h_object: u32,
        cmd: u32,
        param_bytes_len: usize,
        param_spec: OpParamSpec,
    ) -> Result<(), ChannelAllocError> {
        self.push_op(BringupOp {
            step_index: 0,
            kind: BringupOpKind::ControlCall,
            h_client: self.handles.h_client,
            h_parent: h_object,
            h_object,
            class_or_cmd: cmd,
            param_bytes_len: param_bytes_len as u16,
            param_spec,
        })
    }

    fn push_sched(
        &mut self,
        h_object: u32,
        cmd: u32,
        param_spec: OpParamSpec,
    ) -> Result<(), ChannelAllocError> {
        self.push_op(BringupOp {
            step_index: 0,
            kind: BringupOpKind::ScheduleEnable,
            h_client: self.handles.h_client,
            h_parent: h_object,
            h_object,
            class_or_cmd: cmd,
            param_bytes_len: SIZE_NVA06F_GPFIFO_SCHEDULE_PARAMS as u16,
            param_spec,
        })
    }

    /// Validates adapter + channel request and populates an ordered, deterministic
    /// GSP-RM bringup plan in-place (zero heap, bounded stack frame <= 1024 B).
    pub fn build(
        &mut self,
        facts: &AdapterFacts,
        req: &ChannelRequest,
    ) -> Result<(), ChannelAllocError> {
        self.reset();

        if facts.vram_bytes == 0 {
            return Err(ChannelAllocError::ZeroVram);
        }
        if facts.small_page_size != 4096
            || (facts.big_page_size != NV_VASPACE_BIG_PAGE_SIZE_64K
                && facts.big_page_size != NV_VASPACE_BIG_PAGE_SIZE_128K)
        {
            return Err(ChannelAllocError::InvalidPageSize);
        }
        if facts.va_size == 0 || facts.va_size > GP_ENTRY_VA_LIMIT {
            return Err(ChannelAllocError::VaRangeOverflow);
        }
        if !facts.engines.supports(req.target_engine) {
            return Err(ChannelAllocError::InvalidEngineMask);
        }
        if req.gpfifo_entries < 2
            || (req.gpfifo_entries as usize) > MAX_RING_ENTRIES
            || !req.gpfifo_entries.is_power_of_two()
        {
            return Err(ChannelAllocError::InvalidCapacity);
        }
        if req.pushbuffer_bytes < 4096 || (req.pushbuffer_bytes & 4095) != 0 {
            return Err(ChannelAllocError::InvalidInput);
        }
        if u32::from(req.host_subchannel) > DMA_SUBCHANNEL_MASK {
            return Err(ChannelAllocError::InvalidInput);
        }
        if (req.va_alloc_base & 4095) != 0 || req.va_alloc_base == 0 {
            return Err(ChannelAllocError::VaRangeOverflow);
        }

        let engine_type = req.target_engine.nv2080_engine_type()?;
        let mut halloc = HandleAlloc::new(req.handle_seed)?;

        let (h_client, owns_client) = match req.existing_client {
            Some(c) if c != 0 => (c, false),
            Some(_) => return Err(ChannelAllocError::InvalidInput),
            None => (halloc.alloc()?, true),
        };
        let h_device = halloc.alloc()?;
        let h_subdevice = halloc.alloc()?;
        let h_vaspace = halloc.alloc()?;

        let ring_aperture = if req.prefer_sysmem_ring {
            ApertureKind::SysmemCoherent
        } else {
            ApertureKind::Vidmem
        };

        let mut va_cursor = req.va_alloc_base;
        let va_end = facts.va_size;
        let mut alloc_mem = |role: MemRole,
                             size_bytes: u64,
                             alignment: u64,
                             aperture: ApertureKind,
                             out: &mut Self|
         -> Result<(u8, u32), ChannelAllocError> {
            let aligned =
                align_up_u64(va_cursor, alignment).ok_or(ChannelAllocError::VaRangeOverflow)?;
            let next = aligned
                .checked_add(size_bytes)
                .ok_or(ChannelAllocError::VaRangeOverflow)?;
            if next > va_end || next > GP_ENTRY_VA_LIMIT {
                return Err(ChannelAllocError::VaRangeOverflow);
            }
            va_cursor = next;
            let handle = halloc.alloc()?;
            let idx = out.push_mem(MemoryObjectSpec {
                role,
                handle,
                aperture,
                size_bytes,
                alignment,
                gpu_va: aligned,
            })?;
            Ok((idx, handle))
        };

        let gpfifo_bytes = u64::from(req.gpfifo_entries) * 8;
        let page_sz = u64::from(facts.small_page_size);
        let gpfifo_alloc_bytes =
            align_up_u64(gpfifo_bytes, page_sz).ok_or(ChannelAllocError::VaRangeOverflow)?;
        let userd_alloc_bytes = align_up_u64(USERD_SIZE_BYTES as u64, page_sz)
            .ok_or(ChannelAllocError::VaRangeOverflow)?;

        let (idx_gpfifo, _) = alloc_mem(
            MemRole::GpFifoRing,
            gpfifo_alloc_bytes,
            page_sz,
            ring_aperture,
            self,
        )?;
        let (idx_userd, _) = alloc_mem(
            MemRole::Userd,
            userd_alloc_bytes,
            page_sz,
            ring_aperture,
            self,
        )?;
        let (idx_pb, _) = alloc_mem(
            MemRole::PushbufferArena,
            u64::from(req.pushbuffer_bytes),
            page_sz,
            ring_aperture,
            self,
        )?;
        let (idx_sem, _) = alloc_mem(
            MemRole::SemaphorePage,
            page_sz,
            page_sz,
            ApertureKind::SysmemCoherent,
            self,
        )?;
        let (idx_err, _) = alloc_mem(
            MemRole::ErrorNotifier,
            page_sz,
            page_sz,
            ApertureKind::SysmemCoherent,
            self,
        )?;
        let mut opt_idx_zcull: Option<u8> = None;
        if req.target_engine.needs_zcull_bind() {
            let (idx_z, _) = alloc_mem(
                MemRole::ZcullCtxBuffer,
                page_sz,
                page_sz,
                ring_aperture,
                self,
            )?;
            opt_idx_zcull = Some(idx_z);
        }

        let h_tsg = halloc.alloc()?;
        let h_channel = halloc.alloc()?;
        let h_engine = halloc.alloc()?;

        self.config = PlanConfigSnapshot {
            target_engine: req.target_engine,
            engine_type,
            process_id: req.process_id,
            device_id: facts.device_id,
            subdevice_id: facts.subdevice_id,
            va_size: facts.va_size,
            big_page_size: facts.big_page_size,
            gpfifo_entries: req.gpfifo_entries,
            pushbuffer_bytes: req.pushbuffer_bytes,
            fence_width: req.fence_width,
            node_ordinal: req.node_ordinal,
            engine_ordinal: req.engine_ordinal,
            host_subchannel: req.host_subchannel,
        };
        self.handles = HandleAssignments {
            h_client,
            owns_client,
            h_device,
            h_subdevice,
            h_vaspace,
            h_tsg,
            h_channel,
            h_engine,
        };

        // 1. Root client
        if owns_client {
            self.push_alloc(
                NV01_NULL_OBJECT,
                h_client,
                NV01_ROOT_CLIENT,
                SIZE_NV0000_ALLOC_PARAMS,
                OpParamSpec::ClientAlloc,
            )?;
        }
        // 2. Device + 3. Subdevice
        self.push_alloc(
            h_client,
            h_device,
            NV01_DEVICE_0,
            SIZE_NV0080_ALLOC_PARAMS,
            OpParamSpec::DeviceAlloc,
        )?;
        self.push_alloc(
            h_device,
            h_subdevice,
            NV20_SUBDEVICE_0,
            SIZE_NV2080_ALLOC_PARAMS,
            OpParamSpec::SubdeviceAlloc,
        )?;
        // 4. Discovery / FIFO capability queries
        self.push_ctrl(
            h_subdevice,
            NV2080_CTRL_CMD_GPU_GET_ENGINES_V2,
            SIZE_NV2080_GPU_GET_ENGINES_V2_PARAMS,
            OpParamSpec::GetEnginesV2,
        )?;
        self.push_ctrl(
            h_subdevice,
            NV2080_CTRL_CMD_FIFO_GET_PHYSICAL_CHANNEL_COUNT,
            SIZE_NV2080_FIFO_GET_PHYS_CH_COUNT_PARAMS,
            OpParamSpec::GetPhysicalChannelCount,
        )?;
        if req.target_engine.needs_gr_ctx_init() {
            // Query GR context buffer requirements before GR channel/engine activation.
            self.push_ctrl(
                h_subdevice,
                NV2080_CTRL_CMD_INTERNAL_STATIC_KGR_GET_CONTEXT_BUFFERS_INFO,
                0,
                OpParamSpec::GetGrContextBuffersInfo,
            )?;
        }
        // 5. VA space under Device
        self.push_alloc(
            h_device,
            h_vaspace,
            FERMI_VASPACE_A,
            SIZE_NV_VASPACE_ALLOC_PARAMS,
            OpParamSpec::VaSpaceAlloc,
        )?;
        // 6. Backing memory objects under Device
        for idx in [idx_gpfifo, idx_userd, idx_pb, idx_sem, idx_err] {
            let mem = self
                .mem_specs
                .get(usize::from(idx))
                .ok_or(ChannelAllocError::InvalidCapacity)?;
            self.push_alloc(
                h_device,
                mem.handle,
                mem.aperture.memory_class_id(),
                SIZE_NV_MEMORY_ALLOC_PARAMS,
                OpParamSpec::MemoryAlloc(idx),
            )?;
        }
        if let Some(idx_z) = opt_idx_zcull {
            let mem = self
                .mem_specs
                .get(usize::from(idx_z))
                .ok_or(ChannelAllocError::InvalidCapacity)?;
            self.push_alloc(
                h_device,
                mem.handle,
                mem.aperture.memory_class_id(),
                SIZE_NV_MEMORY_ALLOC_PARAMS,
                OpParamSpec::MemoryAlloc(idx_z),
            )?;
        }
        // 7. TSG (`KEPLER_CHANNEL_GROUP_A`) under Device
        self.push_alloc(
            h_device,
            h_tsg,
            KEPLER_CHANNEL_GROUP_A,
            SIZE_NV_CHANNEL_GROUP_ALLOC_PARAMS,
            OpParamSpec::ChannelGroupAlloc,
        )?;
        // 8. GPFIFO Channel (`AMPERE_CHANNEL_GPFIFO_A`) under TSG
        self.push_alloc(
            h_tsg,
            h_channel,
            AMPERE_CHANNEL_GPFIFO_A,
            SIZE_NV_CHANNEL_ALLOC_PARAMS,
            OpParamSpec::ChannelAlloc,
        )?;
        // 9. Engine class object (`C6B5` / `C6C0` / `C697`) under Channel
        let engine_class = req.target_engine.engine_class_id();
        let engine_param_len = match req.target_engine {
            TargetEngine::Copy(_) => SIZE_NVC6B5_ALLOC_PARAMS,
            TargetEngine::Compute | TargetEngine::Graphics3D => SIZE_NV_GR_ALLOC_PARAMS,
        };
        self.push_alloc(
            h_channel,
            h_engine,
            engine_class,
            engine_param_len,
            OpParamSpec::EngineObjectAlloc,
        )?;
        // 10. GR virtual-context promote (+ zcull bind for 3D) before scheduling
        if req.target_engine.needs_gr_ctx_init() {
            self.push_ctrl(
                h_subdevice,
                NV2080_CTRL_CMD_GPU_PROMOTE_CTX,
                SIZE_NV2080_GPU_PROMOTE_CTX_PARAMS,
                OpParamSpec::PromoteCtx,
            )?;
        }
        if req.target_engine.needs_zcull_bind() {
            self.push_ctrl(
                h_subdevice,
                NV2080_CTRL_CMD_GR_CTXSW_ZCULL_BIND,
                SIZE_NV2080_GR_CTXSW_ZCULL_BIND_PARAMS,
                OpParamSpec::ZcullBind,
            )?;
        }
        // 11. Fetch work-submit token (`C36F_0108`), then enable Channel & TSG scheduling
        self.push_ctrl(
            h_channel,
            NVC36F_CTRL_CMD_GPFIFO_GET_WORK_SUBMIT_TOKEN,
            SIZE_NVC36F_WORK_SUBMIT_TOKEN_PARAMS,
            OpParamSpec::GetWorkSubmitToken,
        )?;
        self.push_sched(
            h_channel,
            NVA06F_CTRL_CMD_GPFIFO_SCHEDULE,
            OpParamSpec::ScheduleChannel(true),
        )?;
        self.push_sched(
            h_tsg,
            NVA06C_CTRL_CMD_GPFIFO_SCHEDULE,
            OpParamSpec::ScheduleTsg(true),
        )?;

        Ok(())
    }

    /// Encodes the exact C ABI parameter struct for `step_index` into `dst`.
    pub fn encode_step_params(
        &self,
        step_index: usize,
        dst: &mut [u8],
    ) -> Result<usize, ChannelAllocError> {
        let op = self
            .ops_slice()
            .get(step_index)
            .ok_or(ChannelAllocError::StepOutOfRange)?;
        match op.param_spec {
            OpParamSpec::None => Err(ChannelAllocError::StepOutOfRange),
            OpParamSpec::ClientAlloc => {
                let ascii = *b"nvdriver-km\0\0\0\0\0";
                Nv0000AllocParams {
                    h_client: self.handles.h_client,
                    process_id: self.config.process_id,
                    process_name_ascii: ascii,
                    p_os_pid_info: 0,
                }
                .encode(dst)
            }
            OpParamSpec::DeviceAlloc => Nv0080AllocParams {
                device_id: self.config.device_id,
                h_client_share: self.handles.h_client,
                h_target_client: NV01_NULL_OBJECT,
                h_target_device: NV01_NULL_OBJECT,
                flags: 0,
                va_space_size: self.config.va_size,
                va_start_internal: 0,
                va_limit_internal: 0,
                va_mode: 0,
            }
            .encode(dst),
            OpParamSpec::SubdeviceAlloc => Nv2080AllocParams {
                sub_device_id: self.config.subdevice_id,
            }
            .encode(dst),
            OpParamSpec::GetEnginesV2 => {
                encode_zero_params(SIZE_NV2080_GPU_GET_ENGINES_V2_PARAMS, dst)
            }
            OpParamSpec::GetPhysicalChannelCount => {
                encode_zero_params(SIZE_NV2080_FIFO_GET_PHYS_CH_COUNT_PARAMS, dst)
            }
            OpParamSpec::GetGrContextBuffersInfo => Ok(0),
            OpParamSpec::VaSpaceAlloc => NvVaSpaceAllocParams {
                index: NV_VASPACE_ALLOCATION_INDEX_GPU_NEW,
                flags: 0,
                va_size: self.config.va_size,
                va_start_internal: 0,
                va_limit_internal: 0,
                big_page_size: self.config.big_page_size,
                va_base: 0,
                pasid: 0,
            }
            .encode(dst),
            OpParamSpec::MemoryAlloc(idx) => {
                let mem = self
                    .mem_specs_slice()
                    .get(usize::from(idx))
                    .ok_or(ChannelAllocError::StepOutOfRange)?;
                let mut p = NvMemoryAllocParams::empty();
                p.owner = self.handles.h_client;
                p.mem_type = NVOS32_TYPE_DMA;
                p.flags = NVOS32_ALLOC_FLAGS_ALIGNMENT_HINT | NVOS32_ALLOC_FLAGS_PERSISTENT_VIDMEM;
                p.attr = mem.aperture.nvos32_attr();
                p.size = mem.size_bytes;
                p.alignment = mem.alignment;
                p.offset = mem.gpu_va;
                p.h_va_space = self.handles.h_vaspace;
                p.encode(dst)
            }
            OpParamSpec::ChannelGroupAlloc => {
                let err_handle = self
                    .find_mem(MemRole::ErrorNotifier)
                    .map_or(0, |m| m.handle);
                NvChannelGroupAllocParams {
                    h_object_error: err_handle,
                    h_object_ecc_error: 0,
                    h_va_space: self.handles.h_vaspace,
                    engine_type: self.config.engine_type,
                    b_is_calling_context_vgpu_plugin: false,
                    reserved: 0,
                    reserved2: 0,
                    internal_flags: 0,
                }
                .encode(dst)
            }
            OpParamSpec::ChannelAlloc => {
                let gpfifo = self
                    .find_mem(MemRole::GpFifoRing)
                    .ok_or(ChannelAllocError::InvalidInput)?;
                let userd = self
                    .find_mem(MemRole::Userd)
                    .ok_or(ChannelAllocError::InvalidInput)?;
                let err = self
                    .find_mem(MemRole::ErrorNotifier)
                    .ok_or(ChannelAllocError::InvalidInput)?;
                let mut ch = NvChannelAllocParams::empty();
                ch.h_object_error = err.handle;
                ch.gp_fifo_offset = gpfifo.gpu_va;
                ch.gp_fifo_entries = self.config.gpfifo_entries;
                ch.h_va_space = self.handles.h_vaspace;
                ch.h_userd_memory[0] = userd.handle;
                ch.userd_offset[0] = 0;
                ch.engine_type = self.config.engine_type;
                ch.sub_device_id = self.config.subdevice_id;
                ch.userd_mem = NvMemoryDescParams {
                    base: userd.gpu_va,
                    size: userd.size_bytes,
                    address_space: userd.aperture.addr_space(),
                    cache_attrib: NV_MEMORY_CACHED,
                };
                ch.error_notifier_mem = NvMemoryDescParams {
                    base: err.gpu_va,
                    size: err.size_bytes,
                    address_space: err.aperture.addr_space(),
                    cache_attrib: NV_MEMORY_CACHED,
                };
                ch.process_id = self.config.process_id;
                ch.encode(dst)
            }
            OpParamSpec::EngineObjectAlloc => match self.config.target_engine {
                TargetEngine::Copy(_) => Nvc6b5AllocParams {
                    version: NVC6B5_ALLOCATION_PARAMETERS_VERSION_1,
                    engine_type: self.config.engine_type,
                }
                .encode(dst),
                TargetEngine::Compute | TargetEngine::Graphics3D => {
                    NvGrAllocParams::new(0).encode(dst)
                }
            },
            OpParamSpec::PromoteCtx => {
                let pb = self
                    .find_mem(MemRole::PushbufferArena)
                    .ok_or(ChannelAllocError::InvalidInput)?;
                Nv2080GpuPromoteCtxRequest {
                    engine_type: self.config.engine_type,
                    h_client: self.handles.h_client,
                    ch_id: 0,
                    h_chan_client: self.handles.h_client,
                    h_object: self.handles.h_channel,
                    h_virt_memory: pb.handle,
                    virt_address: pb.gpu_va,
                    size: pb.size_bytes,
                    entries: &[],
                }
                .encode(dst)
            }
            OpParamSpec::ZcullBind => {
                let z = self
                    .find_mem(MemRole::ZcullCtxBuffer)
                    .ok_or(ChannelAllocError::InvalidInput)?;
                Nv2080GrCtxswZcullBindParams {
                    h_client: self.handles.h_client,
                    h_channel: self.handles.h_channel,
                    v_mem_ptr: z.gpu_va,
                    zcull_mode: 0,
                }
                .encode(dst)
            }
            OpParamSpec::GetWorkSubmitToken => Nvc36fWorkSubmitTokenParams {
                work_submit_token: 0,
            }
            .encode(dst),
            OpParamSpec::ScheduleChannel(en) | OpParamSpec::ScheduleTsg(en) => {
                Nva06fScheduleParams {
                    b_enable: en,
                    b_skip_submit: false,
                    b_skip_enable: false,
                }
                .encode(dst)
            }
        }
    }

    /// Generates clean shutdown sequence mirroring all creation/schedule steps in reverse.
    pub fn build_teardown(&self, out: &mut TeardownPlan) -> Result<usize, ChannelAllocError> {
        self.build_rollback_for_failed_step(self.op_count, out)
    }

    /// Generates exact rollback ops when step `failed_step_index` fails (`0..=self.op_count`).
    /// Steps `0..failed_step_index` succeeded; step `failed_step_index` did not allocate/enable.
    pub fn build_rollback_for_failed_step(
        &self,
        failed_step_index: usize,
        out: &mut TeardownPlan,
    ) -> Result<usize, ChannelAllocError> {
        if failed_step_index > self.op_count {
            return Err(ChannelAllocError::StepOutOfRange);
        }
        out.reset();
        let succeeded = self
            .ops_slice()
            .get(..failed_step_index)
            .ok_or(ChannelAllocError::StepOutOfRange)?;
        for op in succeeded.iter().rev() {
            match op.kind {
                BringupOpKind::ScheduleEnable => {
                    out.push(TeardownOp {
                        kind: TeardownOpKind::ScheduleDisable,
                        alloc_step_ref: op.step_index,
                        h_client: op.h_client,
                        h_parent: op.h_parent,
                        h_object: op.h_object,
                        class_or_cmd: op.class_or_cmd,
                    })?;
                }
                BringupOpKind::AllocObject => {
                    out.push(TeardownOp {
                        kind: TeardownOpKind::FreeObject,
                        alloc_step_ref: op.step_index,
                        h_client: op.h_client,
                        h_parent: op.h_parent,
                        h_object: op.h_object,
                        class_or_cmd: op.class_or_cmd,
                    })?;
                }
                BringupOpKind::ControlCall | BringupOpKind::None => {}
            }
        }
        Ok(out.len)
    }

    /// (4) Integration seam: produces `submit_model::RingConfig` from the planned
    /// VA layout plus live RM reply metadata (`cid`, `hw_runlist_id`, `work_submit_token`).
    pub fn to_ring_config(
        &self,
        replies: &ChannelReplyState,
    ) -> Result<RingConfig, ChannelAllocError> {
        let gpfifo = self
            .find_mem(MemRole::GpFifoRing)
            .ok_or(ChannelAllocError::MissingReplyData)?;
        let pb = self
            .find_mem(MemRole::PushbufferArena)
            .ok_or(ChannelAllocError::MissingReplyData)?;
        let sem = self
            .find_mem(MemRole::SemaphorePage)
            .ok_or(ChannelAllocError::MissingReplyData)?;
        let chid = replies.cid.ok_or(ChannelAllocError::MissingReplyData)?;
        let runlist_id = replies
            .hw_runlist_id
            .ok_or(ChannelAllocError::MissingReplyData)?;
        let pb_dwords = self.config.pushbuffer_bytes / 4;
        if pb_dwords < 16 {
            return Err(ChannelAllocError::InvalidInput);
        }
        Ok(RingConfig {
            chid,
            runlist_id,
            node_ordinal: self.config.node_ordinal,
            engine_ordinal: self.config.engine_ordinal,
            ring_entries: self.config.gpfifo_entries,
            gpfifo_gpu_va: gpfifo.gpu_va,
            pb_arena_gpu_va: pb.gpu_va,
            pb_arena_dwords: pb_dwords,
            sem_gpu_va: sem.gpu_va,
            fence_width: self.config.fence_width,
            host_subchannel: self.config.host_subchannel,
        })
    }
}

// ---------------------------------------------------------------------------
// (3) Bounds-Checked Reply Decoders
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ControlReplyHeader {
    pub h_client: u32,
    pub h_object: u32,
    pub cmd: u32,
    pub status: DecodedRmStatus,
    pub params_size: u32,
}

/// Decodes GSP/RM control RPC header (`gsp_rpc.rs` offsets `0x00..0x14`).
pub fn decode_gsp_control_reply_header(
    buf: &[u8],
) -> Result<ControlReplyHeader, ChannelAllocError> {
    let r = BufReader::new(buf, GSP_CONTROL_REPLY_MIN_BYTES)?;
    Ok(ControlReplyHeader {
        h_client: r.read_u32(0x00)?,
        h_object: r.read_u32(0x04)?,
        cmd: r.read_u32(0x08)?,
        status: decode_rm_status(r.read_u32(0x0c)?),
        params_size: r.read_u32(0x10)?,
    })
}

/// Decodes `NVC36F_CTRL_CMD_GPFIFO_GET_WORK_SUBMIT_TOKEN` (4 B, `ctrlc36f.h:83-85`).
pub fn decode_work_submit_token_reply(buf: &[u8]) -> Result<u32, ChannelAllocError> {
    let r = BufReader::new(buf, SIZE_NVC36F_WORK_SUBMIT_TOKEN_PARAMS)?;
    r.read_u32(0x00)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelAllocReply {
    pub gp_fifo_offset: u64,
    pub gp_fifo_entries: u32,
    pub engine_type: u32,
    pub cid: u32,
}

/// Decodes out-fields of `NV_CHANNEL_ALLOC_PARAMS` (`alloc_channel.h:296-347`).
pub fn decode_channel_alloc_reply(buf: &[u8]) -> Result<ChannelAllocReply, ChannelAllocError> {
    let r = BufReader::new(buf, SIZE_NV_CHANNEL_ALLOC_PARAMS)?;
    Ok(ChannelAllocReply {
        gp_fifo_offset: r.read_u64(offset_of!(WireNvChannelAllocParams, gp_fifo_offset))?,
        gp_fifo_entries: r.read_u32(offset_of!(WireNvChannelAllocParams, gp_fifo_entries))?,
        engine_type: r.read_u32(offset_of!(WireNvChannelAllocParams, engine_type))?,
        cid: r.read_u32(offset_of!(WireNvChannelAllocParams, cid))?,
    })
}

pub struct SubdeviceEngineList {
    pub count: usize,
    pub engines: [u32; NV2080_GPU_MAX_ENGINES_LIST_SIZE],
}

impl SubdeviceEngineList {
    pub const fn empty() -> Self {
        Self {
            count: 0,
            engines: [NV2080_ENGINE_TYPE_NULL; NV2080_GPU_MAX_ENGINES_LIST_SIZE],
        }
    }

    pub fn reset(&mut self) {
        self.count = 0;
        self.engines.fill(NV2080_ENGINE_TYPE_NULL);
    }

    pub fn as_slice(&self) -> &[u32] {
        let n = self.count.min(NV2080_GPU_MAX_ENGINES_LIST_SIZE);
        self.engines.get(..n).unwrap_or(&[])
    }
}

/// Decodes `NV2080_CTRL_GPU_GET_ENGINES_V2_PARAMS` (`ctrl2080gpu.h:766-769`) into `out`.
pub fn decode_subdevice_engines_v2_reply(
    buf: &[u8],
    out: &mut SubdeviceEngineList,
) -> Result<usize, ChannelAllocError> {
    out.reset();
    let r = BufReader::new(buf, SIZE_NV2080_GPU_GET_ENGINES_V2_PARAMS)?;
    let raw_count = r.read_u32(0x00)? as usize;
    if raw_count > NV2080_GPU_MAX_ENGINES_LIST_SIZE {
        return Err(ChannelAllocError::BadReplyCount);
    }
    let list_off = offset_of!(WireNv2080GpuGetEnginesV2Params, engine_list);
    for idx in 0..raw_count {
        let slot = out
            .engines
            .get_mut(idx)
            .ok_or(ChannelAllocError::BadReplyCount)?;
        *slot = r.read_u32(list_off + idx * 4)?;
    }
    out.count = raw_count;
    Ok(raw_count)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FifoPhysChannelCountReply {
    pub phys_channel_count: u32,
    pub phys_channel_count_in_use: u32,
}

/// Decodes `NV2080_CTRL_FIFO_GET_PHYSICAL_CHANNEL_COUNT_PARAMS` (`ctrl2080fifo.h:89-92`).
pub fn decode_fifo_physical_channel_count_reply(
    buf: &[u8],
) -> Result<FifoPhysChannelCountReply, ChannelAllocError> {
    let r = BufReader::new(buf, SIZE_NV2080_FIFO_GET_PHYS_CH_COUNT_PARAMS)?;
    Ok(FifoPhysChannelCountReply {
        phys_channel_count: r.read_u32(0x00)?,
        phys_channel_count_in_use: r.read_u32(0x04)?,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FifoMemInfo {
    pub aperture: u32,
    pub base: u64,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelMemInfoReply {
    pub h_channel: u32,
    pub inst: FifoMemInfo,
    pub ramfc: FifoMemInfo,
    pub method_buf: [FifoMemInfo; NV2080_CTRL_FIFO_GET_CHANNEL_MEM_INFO_MAX_COUNT],
    pub method_buf_count: u32,
}

fn read_fifo_mem_info(r: &BufReader<'_>, off: usize) -> Result<FifoMemInfo, ChannelAllocError> {
    Ok(FifoMemInfo {
        aperture: r.read_u32(off + offset_of!(WireNv2080FifoMemInfo, aperture))?,
        base: r.read_u64(off + offset_of!(WireNv2080FifoMemInfo, base))?,
        size: r.read_u64(off + offset_of!(WireNv2080FifoMemInfo, size))?,
    })
}

/// Decodes `NV2080_CTRL_CMD_FIFO_GET_CHANNEL_MEM_INFO_PARAMS` (`ctrl2080fifo.h:323-326`).
pub fn decode_channel_mem_info_reply(buf: &[u8]) -> Result<ChannelMemInfoReply, ChannelAllocError> {
    let r = BufReader::new(buf, SIZE_NV2080_FIFO_GET_CHANNEL_MEM_INFO_PARAMS)?;
    let ch_off = offset_of!(WireNv2080FifoGetChannelMemInfoParams, ch_mem_info);
    let inst = read_fifo_mem_info(&r, ch_off + offset_of!(WireNv2080FifoChannelMemInfo, inst))?;
    let ramfc = read_fifo_mem_info(&r, ch_off + offset_of!(WireNv2080FifoChannelMemInfo, ramfc))?;
    let mb_off = ch_off + offset_of!(WireNv2080FifoChannelMemInfo, method_buf);
    let mb0 = read_fifo_mem_info(&r, mb_off)?;
    let mb1 = read_fifo_mem_info(&r, mb_off + SIZE_NV2080_FIFO_MEM_INFO)?;
    let method_buf_count =
        r.read_u32(ch_off + offset_of!(WireNv2080FifoChannelMemInfo, method_buf_count))?;
    if (method_buf_count as usize) > NV2080_CTRL_FIFO_GET_CHANNEL_MEM_INFO_MAX_COUNT {
        return Err(ChannelAllocError::BadReplyCount);
    }
    Ok(ChannelMemInfoReply {
        h_channel: r.read_u32(0x00)?,
        inst,
        ramfc,
        method_buf: [mb0, mb1],
        method_buf_count,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FifoDeviceEntryReply {
    pub engine_data: [u32; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_DATA_TYPES],
    pub pbdma_ids: [u32; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_PBDMA],
    pub pbdma_fault_ids: [u32; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_PBDMA],
    pub num_pbdmas: u32,
    pub engine_name: [u8; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_NAME_LEN],
}

/// Decodes one `NV2080_CTRL_FIFO_DEVICE_ENTRY` (`ctrl2080fifo.h:540-546`, 108 B).
/// Note: semantic indices inside `engine_data[]` for HW `runlist_id` are UNVERIFIED
/// from `ctrl2080fifo.h` alone, so all 18 `u32` words are preserved verbatim.
pub fn decode_fifo_device_entry(buf: &[u8]) -> Result<FifoDeviceEntryReply, ChannelAllocError> {
    let r = BufReader::new(buf, SIZE_NV2080_FIFO_DEVICE_ENTRY)?;
    let mut engine_data = [0u32; NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_DATA_TYPES];
    for (idx, dst) in engine_data.iter_mut().enumerate() {
        *dst = r.read_u32(idx * 4)?;
    }
    let pbdma_off = offset_of!(WireNv2080FifoDeviceEntry, pbdma_ids);
    let fault_off = offset_of!(WireNv2080FifoDeviceEntry, pbdma_fault_ids);
    let pbdma_ids = [r.read_u32(pbdma_off)?, r.read_u32(pbdma_off + 4)?];
    let pbdma_fault_ids = [r.read_u32(fault_off)?, r.read_u32(fault_off + 4)?];
    let num_pbdmas = r.read_u32(offset_of!(WireNv2080FifoDeviceEntry, num_pbdmas))?;
    if (num_pbdmas as usize) > NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_PBDMA {
        return Err(ChannelAllocError::BadReplyCount);
    }
    let engine_name = r.read_bytes::<NV2080_CTRL_FIFO_GET_DEVICE_INFO_TABLE_ENGINE_MAX_NAME_LEN>(
        offset_of!(WireNv2080FifoDeviceEntry, engine_name),
    )?;
    Ok(FifoDeviceEntryReply {
        engine_data,
        pbdma_ids,
        pbdma_fault_ids,
        num_pbdmas,
        engine_name,
    })
}

/// Decodes a single entry from `NV2080_CTRL_FIFO_GET_INFO_PARAMS` reply buffer (`ctrl2080fifo.h:185-193`).
pub fn decode_fifo_get_info_entry(
    buf: &[u8],
    entry_index: usize,
) -> Result<(u32, u32), ChannelAllocError> {
    let r = BufReader::new(buf, SIZE_NV2080_FIFO_GET_INFO_PARAMS)?;
    let count = r.read_u32(0x00)? as usize;
    if count > NV2080_CTRL_FIFO_GET_INFO_MAX_ENTRIES {
        return Err(ChannelAllocError::BadReplyCount);
    }
    if entry_index >= count {
        return Err(ChannelAllocError::StepOutOfRange);
    }
    let off = 4 + entry_index * SIZE_NV2080_FIFO_INFO_ENTRY;
    Ok((r.read_u32(off)?, r.read_u32(off + 4)?))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelReplyState {
    pub cid: Option<u16>,
    pub hw_runlist_id: Option<u16>,
    pub work_submit_token: Option<u32>,
    pub phys_channel_count: Option<u32>,
}

impl ChannelReplyState {
    pub const fn empty() -> Self {
        Self {
            cid: None,
            hw_runlist_id: None,
            work_submit_token: None,
            phys_channel_count: None,
        }
    }

    pub fn record_channel_alloc(
        &mut self,
        reply: &ChannelAllocReply,
    ) -> Result<(), ChannelAllocError> {
        let cid16 = u16::try_from(reply.cid).map_err(|_| ChannelAllocError::InvalidInput)?;
        self.cid = Some(cid16);
        Ok(())
    }

    pub fn record_work_submit_token(&mut self, token: u32) {
        self.work_submit_token = Some(token);
    }

    pub fn record_runlist_id(&mut self, runlist_id: u16) {
        self.hw_runlist_id = Some(runlist_id);
    }
}
