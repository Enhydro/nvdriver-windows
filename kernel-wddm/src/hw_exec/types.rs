use super::layout::{
    GR0_SIBLING_COUNT, GR_GLOBAL_COUNT, KMD_GR_PT_SLOTS, MAX_HW_CHANNELS, MAX_HW_VASPACES,
};
use crate::dma::DmaAllocation;
use core::sync::atomic::{AtomicU32, AtomicU64};
use nv_win_core::mmu::Aperture;

/// Per-WDDM-process hardware VASpace wrapping WDDM's 47-bit `PD2` under `PD4[0] -> PD3[0]`.
pub struct HwVaSpace {
    pub in_use: bool,
    pub root_pd2_pa: u64,
    pub root_ap: Aperture,
    pub gsp_vaspace_handle: u32,
    pub pd_bound: bool,
    pub pd4_dma: Option<DmaAllocation>,
    pub pd3_dma: Option<DmaAllocation>,
    pub kmd_pd1_dma: Option<DmaAllocation>,
    pub kmd_pd0_dma: Option<DmaAllocation>,
    pub kmd_pt_dma: Option<DmaAllocation>,
    /// Lazy 4 KiB page tables for `PD0[224..254]` (`KMD_GR_VA_BASE`, 62 MiB GR context window).
    pub kmd_gr_pts: [Option<DmaAllocation>; KMD_GR_PT_SLOTS],
    /// Mapped GPU VAs for the 8 GPU-global GR context buffers inside this VASpace.
    pub global_gr_vas: [u64; GR_GLOBAL_COUNT],
    /// Next free 64 KiB-aligned GPU VA inside `KMD_GR_VA_BASE..KMD_VA_BASE`.
    pub next_gr_va: u64,
}

/// GPU-wide global GR context buffer descriptors & DMA allocations (`GB202` `bClientRmAllocatedCtxBuffer`).
pub struct GrGlobalCtx {
    pub queried: bool,
    pub initialized: bool,
    pub main_size: usize,
    pub patch_size: usize,
    pub sizes: [usize; GR_GLOBAL_COUNT],
    pub bufs: [Option<DmaAllocation>; GR_GLOBAL_COUNT],
}

/// Sibling hardware channel (`subctx 1..7`) inside a `GR0` TSG for concurrent multi-PB execution.
pub struct SiblingChannel {
    pub ready: bool,
    pub chan_handle: u32,
    pub compute_handle: u32,
    pub gr3d_handle: u32,
    pub twod_handle: u32,
    pub work_submit_token: u32,
    pub gp_put: u32,
    pub gpfifo_va: u64,
    pub fence_pb_va: u64,
    pub sem_va: u64,
    pub submitted_fence: AtomicU32,
    pub sem_cpu_va: AtomicU64,
    pub instance_dma: Option<DmaAllocation>,
    pub userd_dma: Option<DmaAllocation>,
    pub mthdbuf_dma: Option<DmaAllocation>,
    pub gpfifo_dma: Option<DmaAllocation>,
    pub fence_pb_dma: Option<DmaAllocation>,
    pub sem_dma: Option<DmaAllocation>,
}

/// Per-WDDM-context live GSP-RM Blackwell hardware channel.
pub struct HwChannel {
    pub in_use: bool,
    pub ready: bool,
    pub context_handle: u32,
    pub node_ordinal: u32,
    pub vaspace_idx: usize,
    pub tsg_handle: u32,
    pub chan_handle: u32,
    pub compute_handle: u32,
    pub gr3d_handle: u32,
    pub i2m_handle: u32,
    pub twod_handle: u32,
    pub copy_handle: u32,
    pub work_submit_token: u32,
    pub cid: u32,
    pub gp_put: u32,
    pub gpfifo_va: u64,
    pub fence_pb_va: u64,
    pub sem_va: u64,
    pub main_ctx_va: u64,
    pub patch_ctx_va: u64,
    pub pb0_ring_base: u64,
    pub last_gp_count: AtomicU32,
    pub last_gp0: AtomicU64,
    pub last_gp1: AtomicU64,
    pub last_gp2: AtomicU64,
    pub stall_fence: AtomicU32,
    pub stall_gp_count: AtomicU32,
    pub stall_gp0: AtomicU64,
    pub stall_gp1: AtomicU64,
    pub submitted_fence: AtomicU32,
    pub notified_fence: AtomicU32,
    pub pending_sib_mask: AtomicU32,
    pub engine_ordinal: AtomicU32,
    pub sem_cpu_va: AtomicU64,
    pub pending_since_us: AtomicU64,
    pub hung_logged: AtomicU32,
    pub instance_dma: Option<DmaAllocation>,
    pub userd_dma: Option<DmaAllocation>,
    pub mthdbuf_dma: Option<DmaAllocation>,
    pub err_notif_dma: Option<DmaAllocation>,
    pub gpfifo_dma: Option<DmaAllocation>,
    pub fence_pb_dma: Option<DmaAllocation>,
    pub sem_dma: Option<DmaAllocation>,
    pub main_ctx_dma: Option<DmaAllocation>,
    pub patch_ctx_dma: Option<DmaAllocation>,
    pub num_siblings: u8,
    pub siblings: [SiblingChannel; GR0_SIBLING_COUNT],
}

/// Adapter-wide NonPagedPool manager for live Blackwell VASpaces and hardware channels.
pub struct HwExecManager {
    pub next_rm_handle: u32,
    pub last_ce_pb_pa: u64,
    pub poller_epoch: AtomicU64,
    pub gr_global: GrGlobalCtx,
    pub vaspaces: [HwVaSpace; MAX_HW_VASPACES],
    pub channels: [HwChannel; MAX_HW_CHANNELS],
    /// Off-stack scratch buffer for GSP-RM alloc/control payloads (`0x700` B >= `0x680` KGR_GET_CTX_BUFS).
    pub rpc_buf: [u8; 0x700],
    /// Off-stack scratch buffer for D3D12 GPU-resident GPFIFO entries.
    pub d3d_gp_scratch: [u64; 256],
}
