//! VRR / G-Sync Variable Refresh Rate & Tear-Free MCLK Switching (`headVrrRelease`).
//!
//! Ported from `nvdriver/src/nvidia/src/gpu/vrr_gsync.rs` (`#![no_std]`, `#![forbid(unsafe_code)]`).

use super::mpo_model::{validate_flip_duration_100ns, MpoError, VrrRange};
use crate::gpu::MmioAccess;
use nv_win_abi::NvStatus;

pub const NV_PDISP_RG_VRR_RELEASE_BASE: u32 = 0x0061_6340;
pub const NV_PDISP_RG_VRR_STRIDE: u32 = 0x0000_0800;
pub const VRR_RELEASE_TRIGGER_BIT: u32 = 1 << 0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VrrHeadState {
    pub enabled: bool,
    pub min_refresh_hz: u16,
    pub max_refresh_hz: u16,
    pub max_frame_delta_us: u32,
    pub mclk_switch_in_vblank: bool,
    pub release_count: u64,
}

impl Default for VrrHeadState {
    fn default() -> Self {
        Self::new()
    }
}

impl VrrHeadState {
    pub const fn new() -> Self {
        Self {
            enabled: false,
            min_refresh_hz: 48,
            max_refresh_hz: 144,
            max_frame_delta_us: 20_833,
            mclk_switch_in_vblank: true,
            release_count: 0,
        }
    }

    pub fn configure(
        &mut self,
        min_hz: u16,
        max_hz: u16,
        max_delta_override_us: Option<u32>,
    ) -> NvStatus {
        if min_hz == 0 || max_hz < min_hz || max_hz > 540 {
            return NvStatus::INVALID_ARGUMENT;
        }
        self.enabled = true;
        self.min_refresh_hz = min_hz;
        self.max_refresh_hz = max_hz;
        self.max_frame_delta_us = max_delta_override_us.unwrap_or(1_000_000 / u32::from(min_hz));
        NvStatus::OK
    }

    /// Validate an explicit flip `Duration` (100-ns units, see
    /// `mpo_model::validate_flip_duration_100ns`) against this head's
    /// configured VRR range. A head that was never configured is not a
    /// VRR-enabled target, so `InvalidVrrRange` is returned rather
    /// than falling back to the `new()` defaults. Never enables or
    /// configures anything: enabling stays a separate, gated step.
    pub fn validate_flip_duration_100ns(&self, duration_100ns: u64) -> Result<u32, MpoError> {
        if !self.enabled {
            return Err(MpoError::InvalidVrrRange);
        }
        let range = VrrRange {
            min_refresh_millihz: u32::from(self.min_refresh_hz) * 1_000,
            max_refresh_millihz: u32::from(self.max_refresh_hz) * 1_000,
        };
        validate_flip_duration_100ns(duration_100ns, Some(range))
    }

    pub fn release_frame(&mut self, io: &mut impl MmioAccess, head: u8) -> Result<(), NvStatus> {
        if !self.enabled || head >= 4 {
            return Err(NvStatus::STATE_IN_USE);
        }
        let reg = NV_PDISP_RG_VRR_RELEASE_BASE + u32::from(head) * NV_PDISP_RG_VRR_STRIDE;
        io.write32(reg, VRR_RELEASE_TRIGGER_BIT);
        self.release_count = self.release_count.saturating_add(1);
        Ok(())
    }

    pub const fn can_switch_mclk_in_vblank(&self, vblank_us: u32) -> bool {
        self.mclk_switch_in_vblank && vblank_us >= 250
    }
}

#[cfg(test)]
#[path = "vrr_gsync/tests.rs"]
mod tests;
