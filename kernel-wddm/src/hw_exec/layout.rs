use nv_win_abi::rpc_reply::GR_GLOBAL_COUNT as ABI_GR_GLOBAL_COUNT;

pub const MAX_HW_VASPACES: usize = 16;
pub const MAX_HW_CHANNELS: usize = 16;

/// Private 2 MiB KMD GPU VA window inside 40-bit GPFIFO segment (`PD2[3] -> PD1[511] -> PD0[255]`).
/// Covers `512` x `4 KiB` pages: 16 channels x 32 pages (`0x2_0000` B per channel).
pub const KMD_VA_BASE: u64 = 0x0000_00ff_ffe0_0000;
/// Private 254 MiB KMD GR context buffer GPU VA window (`PD2[3] -> PD1[511] -> PD0[128..254]`):
/// - `0x0000_00ff_f000_0000..0x0000_00ff_f800_0000` (128 MiB): GPU-global GR context buffers
/// - `0x0000_00ff_f800_0000..0x0000_00ff_fc00_0000` (64 MiB): 16 x 4 MiB fixed per-channel `MAIN` + `PATCH`
pub const KMD_GR_VA_BASE: u64 = 0x0000_00ff_f000_0000;
pub(in crate::hw_exec) const KMD_CH_GR_VA_BASE: u64 = 0x0000_00ff_f800_0000;
pub(in crate::hw_exec) const KMD_CH_GR_STRIDE: u64 = 0x0040_0000; // 4 MiB per channel (>= 0x377000 + 0x9000)
/// `0x0000_00ff_fc00_0000..0x0000_00ff_fd00_0000` (16 MiB): 16 channels x 7 siblings x 128 KiB
pub(in crate::hw_exec) const KMD_SIB_VA_BASE: u64 = 0x0000_00ff_fc00_0000;
pub(in crate::hw_exec) const KMD_SIB_CH_STRIDE: u64 = 0x0010_0000; // 1 MiB per HwChannel (up to 8 x 128 KiB)
pub(in crate::hw_exec) const KMD_SIB_SLOT_STRIDE: u64 = 0x0002_0000; // 128 KiB per sibling channel
pub(in crate::hw_exec) const GR0_SIBLING_COUNT: usize = 7;
pub(in crate::hw_exec) const SIB_GPFIFO_RING_BYTES: usize = 0x4000; // 16 KiB = 2,048 GPFIFO entries per sibling
pub(in crate::hw_exec) const SIB_GPFIFO_ENTRIES: u32 = (SIB_GPFIFO_RING_BYTES / 8) as u32;
pub(in crate::hw_exec) const SIB_GPFIFO_MASK: u32 = SIB_GPFIFO_ENTRIES - 1;
pub(in crate::hw_exec) const KMD_GR_PD0_START: usize = 128;
pub(in crate::hw_exec) const KMD_GR_PT_SLOTS: usize = 127;
pub(in crate::hw_exec) const KMD_PD2_INDEX: usize = 3;
pub(in crate::hw_exec) const KMD_PD1_INDEX: usize = 511;
pub(in crate::hw_exec) const KMD_PD0_INDEX: usize = 255;

/// Number of GPU-wide global GR context buffers managed for `GB202` `PROMOTE_CTX`.
/// Canonical value lives in `nv_win_abi::rpc_reply` (P-Muse-16); this
/// alias keeps the kernel struct fields/layouts unchanged.
pub(in crate::hw_exec) const GR_GLOBAL_COUNT: usize = ABI_GR_GLOBAL_COUNT;
// `GB202_SUBCTX_HEADER_BYTES` (64 x 4 KiB per-VEID subcontext headers) now
// lives in `nv_win_abi::rpc_reply` and is applied by
// `parse_gr_global_ctx_sizes` (P-Muse-16).

/// Per-channel GPFIFO ring size: `64 KiB` (`8,192` x `8 B` entries = `16` x `4 KiB` pages).
pub(in crate::hw_exec) const GPFIFO_RING_BYTES: usize = 0x1_0000;
pub(in crate::hw_exec) const GPFIFO_ENTRIES: u32 = (GPFIFO_RING_BYTES / 8) as u32;
pub(in crate::hw_exec) const GPFIFO_MASK: u32 = GPFIFO_ENTRIES - 1;

/// RM class IDs verified against `NVIDIA/open-gpu-kernel-modules` `621.73.03` for `GB202` (RTX 5090).
pub(in crate::hw_exec) const CLASS_FERMI_VASPACE_A: u32 = 0x90f1;
pub(in crate::hw_exec) const CLASS_KEPLER_CHANNEL_GROUP_A: u32 = 0xa06c;
pub(in crate::hw_exec) const CLASS_BLACKWELL_CHANNEL_GPFIFO_B: u32 = 0xca6f;
pub(in crate::hw_exec) const CLASS_BLACKWELL_COMPUTE_B: u32 = 0xcec0;
pub(in crate::hw_exec) const CLASS_BLACKWELL_B: u32 = 0xce97;
pub(in crate::hw_exec) const CLASS_BLACKWELL_DMA_COPY_B: u32 = 0xcab5;
pub(in crate::hw_exec) const CLASS_KEPLER_INLINE_TO_MEMORY_B: u32 = 0xa140;
pub(in crate::hw_exec) const CLASS_FERMI_TWOD_A: u32 = 0x902d;

/// RM control commands verified against `621.73.03` / `620.85.02`.
pub(in crate::hw_exec) const CTRL_DMA_SET_PAGE_DIRECTORY: u32 = 0x0080_1813;
pub(in crate::hw_exec) const CTRL_STATIC_KGR_GET_CTX_BUFS: u32 = 0x2080_0a32;
pub(in crate::hw_exec) const CTRL_GPU_PROMOTE_CTX: u32 = 0x2080_012b;
pub(in crate::hw_exec) const CTRL_GR_CTXSW_ZCULL_BIND: u32 = 0x2080_1207;
pub(in crate::hw_exec) const CTRL_GPU_EVICT_CTX: u32 = 0x2080_012c;
pub(in crate::hw_exec) const CTRL_TSG_GPFIFO_SCHEDULE: u32 = 0xa06c_0101;
pub(in crate::hw_exec) const CTRL_CHAN_GPFIFO_SCHEDULE: u32 = 0xa06f_0103;
pub(in crate::hw_exec) const CTRL_CHAN_STOP_CHANNEL: u32 = 0xa06f_0112;
pub(in crate::hw_exec) const CTRL_CHAN_GET_WORK_SUBMIT_TOKEN: u32 = 0xc36f_0108;

/// Blackwell `GB202` PF VREG MMU TLB invalidate & L2 sysmem invalidate BAR0 offsets (`gb100/dev_vm.h`).
pub(in crate::hw_exec) const BAR0_MMU_INVALIDATE: u32 = 0x00b8_30b0;
pub(in crate::hw_exec) const BAR0_L2_SYSMEM_INVALIDATE: u32 = 0x00b8_0f10;
pub(in crate::hw_exec) const BAR0_L2_SYSMEM_INVALIDATE_COMPLETED: u32 = 0x00b8_0f14;

/// Engine types (`NV2080_ENGINE_TYPE_*`, `621.73.03`).
pub(in crate::hw_exec) const ENGINE_GR0: u32 = 1;
pub(in crate::hw_exec) const ENGINE_COPY0: u32 = 9;

/// `NV_ADDRESS_SPACE` / `NV_MEMORY_*` (`621.73.03`).
pub(in crate::hw_exec) const ADDR_SYSMEM: u32 = 1;
pub(in crate::hw_exec) const NV_MEMORY_CACHED: u32 = 0;
