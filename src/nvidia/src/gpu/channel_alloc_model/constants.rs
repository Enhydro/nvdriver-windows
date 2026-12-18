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
