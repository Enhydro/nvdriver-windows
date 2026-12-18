//! Live RTX 5090 (`GB202` / R620) hardware execution engine:
//! - Per-process Blackwell `GMMU_FMT_VERSION_3` 6-level wrapper (`PD4 -> PD3 -> WDDM PD2`)
//!   with private KMD 40-bit sub-window at `0x0000_00ff_ffe0_0000` (`PD2[3] -> KMD_PD1[511] -> KMD_PD0[255] -> KMD_PT_4K`).
//! - Live GSP-RM `FERMI_VASPACE_A` (`0x90f1`, externally owned) + `NV0080_CTRL_CMD_DMA_SET_PAGE_DIRECTORY` (`0x0080_1813`).
//! - Per-context live GSP-RM `KEPLER_CHANNEL_GROUP_A` (`0xa06c`) + `BLACKWELL_CHANNEL_GPFIFO_B` (`0xca6f`)
//!   + `BLACKWELL_COMPUTE_B` (`0xcec0`) / `BLACKWELL_B` (`0xce97`) / `BLACKWELL_DMA_COPY_B` (`0xcab5`).
//! - Hardware GPFIFO ring submission + 64-bit WFI semaphore release + BAR0 `0x00BB_0090` doorbell.
//!
//! Allocated exclusively in NonPagedPool to maintain `largest_stack <= 1024` and `simd_instructions == 0`.

mod channel_live;
mod destroy;
mod gr_global;
mod gr_promote;
mod layout;
mod manager;
mod mmu;
mod readback;
mod siblings_alloc;
mod siblings_ring;
mod submit;
mod submit_async;
mod submit_d3d;
mod types;
mod vaspace_bind;

pub use layout::{KMD_GR_VA_BASE, KMD_VA_BASE, MAX_HW_CHANNELS, MAX_HW_VASPACES};
pub use mmu::flush_tlb_gb202;
pub use types::{GrGlobalCtx, HwChannel, HwExecManager, HwVaSpace, SiblingChannel};
