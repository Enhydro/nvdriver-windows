//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` WDDM VidMm paging decision model.
//!
//! Models WDDM GPU memory segments (`Vram`, `CpuVisibleAperture`, `SystemMemory`),
//! allocation records, deterministic fixed-array first-fit allocation with coalescing
//! and fragmentation metrics, LRU eviction among unpinned allocations, and translation
//! of WDDM `DxgkDdiBuildPagingBuffer` operations into deterministic operation plans
//! backed by `gmmu_ga10x` page-table writes, TLB invalidation descriptors, and
//! Ampere Copy Engine (`NVC6B5`) DMA descriptors.
//!
//! Zero WDK pointers, zero MMIO, zero heap, zero unchecked indexing.
//! Every unverified numeric WDK `DXGK_OPERATION_*` discriminant is excluded by design.
//!
//! Reference headers (read-only clean-room provenance):
//! - `open-gpu-kernel-modules/kernel-open/nvidia-uvm/clc6b5.h`
//!   (`AMPERE_DMA_COPY_A = 0xC6B5`, `SET_SRC_PHYS_MODE`, `SET_DST_PHYS_MODE`,
//!   `LAUNCH_DMA`, `OFFSET_IN_*`, `OFFSET_OUT_*`, `LINE_LENGTH_IN`, `SET_REMAP_*`,
//!   lines 33-206)
//! - WDK public-doc pages (`DXGK_SEGMENTDESCRIPTOR4`, `DXGKARG_BUILDPAGINGBUFFER`,
//!   `DXGK_OPERATION_*` names only; numeric values other than `8/9/11/12` already
//!   recorded in `kernel-wddm/src/dxgk.rs` are UNVERIFIED and excluded).

mod constants;
pub use constants::*;

mod types;
pub use types::*;

mod allocator;

mod paging;
pub use paging::*;

mod model;
pub use model::*;

mod translate;

#[cfg(test)]
use crate::gpu::gmmu_ga10x::{PageSize, PageTableBuilder, PdeAperture, PteAperture};

#[cfg(test)]
mod tests;
