//! Core CUDA & NVML RM Control handlers (`NV0000`, `NV0080`, `NV2080`) ported from `nvdriver`.
//!
//! Preserves `nvdriver`'s artificial-restriction unlocks:
//! - Resizable BAR enabled by default
//! - Unrestricted PCIe & dynamic BAR1 P2P (no GeForce/Blackwell brand denylist)
//! - Unrestricted NVENC concurrent sessions (`0xFFFF`)
//! - Unprivileged CUPTI / profiling enabled
//! - No artificial hypervisor/vGPU CPUID downgrade or Pre-GSP branch cutoff
//!
//! All handlers are `#[inline(never)]` to keep kernel stack frames well below 1,024 bytes.

/// Standard NVIDIA RM Control Command IDs (`NV0000`, `NV0080`, `NV2080`).
pub mod cmd;

mod constants;
pub use constants::*;

mod chip_specs;

mod handlers;
pub use handlers::dispatch::{dispatch_rm_control, dispatch_rm_control_with_gpu_id};
pub use handlers::fill_gr_info_entries;

#[cfg(test)]
use chip_specs::chip_specs;

#[cfg(test)]
use crate::gpu::chip_arch::ArchFamily;

#[cfg(test)]
use crate::gpu::ProbedIdentity;

#[cfg(test)]
use nv_win_abi::NvStatus;

#[cfg(test)]
mod chip_specs_tests;
