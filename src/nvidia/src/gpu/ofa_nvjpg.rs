//! Optical Flow Accelerator (`OFA`) & Hardware JPEG (`NVJPG`) engine state.
//!
//! Ported from `nvdriver/src/nvidia/src/gpu/ofa_nvjpg.rs` (`#![no_std]`, `#![forbid(unsafe_code)]`).

use crate::gpu::MmioAccess;
use nv_win_abi::NvStatus;

pub const CLASS_AMP_OFA: u32 = 0xc6fa;
pub const CLASS_ADA_OFA: u32 = 0xc7fa;
pub const CLASS_HOPPER_OFA: u32 = 0xc9fa;
pub const CLASS_AMP_NVJPG: u32 = 0xc4d1;
pub const CLASS_HOPPER_NVJPG: u32 = 0xc9d1;

pub const NV_POFA_FALCON_BASE: u32 = 0x0013_0000;
pub const NV_PNVJPG_FALCON_BASE: u32 = 0x0082_8000;
pub const FALCON_IDLESTATE_OFF: u32 = 0x04c;
pub const FALCON_SCTL_OFF: u32 = 0x240;
pub const FALCON_SCTL_LSMODE: u32 = 1 << 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MediaAccelState {
    pub ofa_enabled: bool,
    pub ofa_ls_ready: bool,
    pub ofa_active_contexts: u32,
    pub nvjpg_instance_mask: u8,
    pub nvjpg_active_contexts: u32,
}

impl Default for MediaAccelState {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaAccelState {
    pub const fn new() -> Self {
        Self {
            ofa_enabled: true,
            ofa_ls_ready: false,
            ofa_active_contexts: 0,
            nvjpg_instance_mask: 0x0f,
            nvjpg_active_contexts: 0,
        }
    }

    pub fn probe_hw(&mut self, io: &impl MmioAccess) -> Result<(), NvStatus> {
        if !self.ofa_enabled {
            self.ofa_ls_ready = false;
            return Ok(());
        }
        let sctl = io.read32(NV_POFA_FALCON_BASE + FALCON_SCTL_OFF);
        let idle = io.read32(NV_POFA_FALCON_BASE + FALCON_IDLESTATE_OFF);
        if sctl == u32::MAX || idle == u32::MAX {
            self.ofa_ls_ready = false;
            return Err(NvStatus::INSUFFICIENT_RESOURCES);
        }
        self.ofa_ls_ready = (sctl & FALCON_SCTL_LSMODE) != 0 && idle == 0;
        Ok(())
    }

    pub fn construct_ofa_context(&mut self) -> NvStatus {
        if !self.ofa_enabled {
            return NvStatus::NOT_SUPPORTED;
        }
        self.ofa_active_contexts = self.ofa_active_contexts.saturating_add(1);
        NvStatus::OK
    }

    pub fn construct_nvjpg_context(&mut self, instance: u8) -> NvStatus {
        if instance >= 8 || (self.nvjpg_instance_mask & (1u8 << instance)) == 0 {
            return NvStatus::NOT_SUPPORTED;
        }
        self.nvjpg_active_contexts = self.nvjpg_active_contexts.saturating_add(1);
        NvStatus::OK
    }
}

#[cfg(test)]
#[path = "ofa_nvjpg/tests.rs"]
mod tests;
