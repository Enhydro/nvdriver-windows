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
mod tests {
    use super::*;

    struct FakeMmio {
        sctl: u32,
        idle: u32,
    }

    impl MmioAccess for FakeMmio {
        fn read32(&self, offset: u32) -> u32 {
            if offset == NV_POFA_FALCON_BASE + FALCON_SCTL_OFF {
                self.sctl
            } else if offset == NV_POFA_FALCON_BASE + FALCON_IDLESTATE_OFF {
                self.idle
            } else {
                0
            }
        }

        fn write32(&mut self, _offset: u32, _value: u32) {}
    }

    #[test]
    fn new_defaults_enable_ofa_and_all_four_nvjpg_instances() {
        let state = MediaAccelState::new();
        assert!(state.ofa_enabled);
        assert!(!state.ofa_ls_ready);
        assert_eq!(state.ofa_active_contexts, 0);
        assert_eq!(state.nvjpg_instance_mask, 0x0f);
        assert_eq!(state.nvjpg_active_contexts, 0);
    }

    #[test]
    fn probe_hw_handles_disabled_bus_drop_and_ls_ready() {
        let mut state = MediaAccelState::new();
        let mut ready = FakeMmio {
            sctl: FALCON_SCTL_LSMODE,
            idle: 0,
        };
        assert_eq!(state.probe_hw(&ready), Ok(()));
        assert!(state.ofa_ls_ready);

        ready.sctl = 0;
        assert_eq!(state.probe_hw(&ready), Ok(()));
        assert!(!state.ofa_ls_ready);

        ready.sctl = FALCON_SCTL_LSMODE;
        ready.idle = 1;
        assert_eq!(state.probe_hw(&ready), Ok(()));
        assert!(!state.ofa_ls_ready);

        ready.sctl = u32::MAX;
        assert_eq!(
            state.probe_hw(&ready),
            Err(NvStatus::INSUFFICIENT_RESOURCES)
        );
        assert!(!state.ofa_ls_ready);

        ready.sctl = FALCON_SCTL_LSMODE;
        ready.idle = u32::MAX;
        assert_eq!(
            state.probe_hw(&ready),
            Err(NvStatus::INSUFFICIENT_RESOURCES)
        );

        state.ofa_enabled = false;
        assert_eq!(state.probe_hw(&ready), Ok(()));
        assert!(!state.ofa_ls_ready);
    }

    #[test]
    fn ofa_context_construction_respects_enable_and_saturates() {
        let mut state = MediaAccelState::new();
        assert_eq!(state.construct_ofa_context(), NvStatus::OK);
        assert_eq!(state.ofa_active_contexts, 1);

        state.ofa_enabled = false;
        assert_eq!(state.construct_ofa_context(), NvStatus::NOT_SUPPORTED);
        assert_eq!(state.ofa_active_contexts, 1);

        state.ofa_enabled = true;
        state.ofa_active_contexts = u32::MAX;
        assert_eq!(state.construct_ofa_context(), NvStatus::OK);
        assert_eq!(state.ofa_active_contexts, u32::MAX);
    }

    #[test]
    fn nvjpg_context_construction_checks_instance_mask_and_bounds() {
        let mut state = MediaAccelState::new();
        state.nvjpg_instance_mask = 0b0000_0101;
        assert_eq!(state.construct_nvjpg_context(0), NvStatus::OK);
        assert_eq!(state.construct_nvjpg_context(1), NvStatus::NOT_SUPPORTED);
        assert_eq!(state.construct_nvjpg_context(2), NvStatus::OK);
        assert_eq!(state.nvjpg_active_contexts, 2);

        assert_eq!(state.construct_nvjpg_context(8), NvStatus::NOT_SUPPORTED);
        assert_eq!(state.construct_nvjpg_context(255), NvStatus::NOT_SUPPORTED);
        assert_eq!(state.nvjpg_active_contexts, 2);

        state.nvjpg_instance_mask = 0xff;
        state.nvjpg_active_contexts = u32::MAX;
        assert_eq!(state.construct_nvjpg_context(7), NvStatus::OK);
        assert_eq!(state.nvjpg_active_contexts, u32::MAX);
    }
}
