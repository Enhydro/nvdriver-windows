//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` end-to-end offline GPU workload
//! scenario on the deterministic [`sim_gpu_model::SimGpuDevice`] oracle.
//!
//! Zero MMIO/I/O, zero heap, zero unchecked indexing. One deterministic
//! `first_workload` pipeline composes, in the exact order the KMD will mirror
//! when real submission lands:
//!
//! `vram_vaspace_model` (segment plan) -> `vidmm_model` + `gmmu_ga10x` (map an
//! allocation) -> `channel_alloc_model` (GSP-RM channel) ->
//! `engine_push_model` (Copy Engine transfer + minimal Compute/3D push
//! builders) -> `submit_model` (GPFIFO submit + fence) ->
//! `irq_demux_model` (fence interrupt -> DPC ring) -> `hw_queue_model`
//! (monitored-fence signal) -> `dma_sg_iommu_model` (upload-path validation)
//! -> teardown. Fault injection at any stage rolls back in reverse order, and
//! a dedicated TDR path exercises `submit_model` timeout recovery plus the
//! `power_lifecycle_model` reset transition.
//!
//! Clean-room provenance: this module introduces no new hardware facts; every
//! register value, mask, and layout comes from the composed models listed
//! above (each with its own open-source `file:line` provenance). Compute/3D
//! push *execution* on a simulated Compute/Graphics engine is explicitly out
//! of scope (UNVERIFIED); only their method-stream *encoding* is built and
//! pinned. See `docs/FIRST_WORKLOAD_MODEL.md`.

mod constants;
pub use constants::*;

mod types;
pub use types::*;

mod run_state;

mod run_entry;
pub use run_entry::*;

mod run_pipeline;

mod tdr;
pub use tdr::*;

#[cfg(test)]
use crate::gpu::chip_arch::{ArchFamily, MmuFormat};

#[cfg(test)]
#[path = "first_workload_model/tests.rs"]
mod tests;
