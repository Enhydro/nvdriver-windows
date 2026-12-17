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
mod tests {
    use super::super::mpo_model::MpoError;
    use super::*;

    struct FakeMmio {
        writes: [(u32, u32); 4],
        n: usize,
    }

    impl FakeMmio {
        fn new() -> Self {
            Self {
                writes: [(0, 0); 4],
                n: 0,
            }
        }
    }

    impl MmioAccess for FakeMmio {
        fn read32(&self, _offset: u32) -> u32 {
            0
        }

        fn write32(&mut self, offset: u32, value: u32) {
            if let Some(slot) = self.writes.get_mut(self.n) {
                *slot = (offset, value);
                self.n += 1;
            }
        }
    }

    #[test]
    fn default_and_invalid_configuration_fail_closed() {
        let mut state = VrrHeadState::new();
        assert!(!state.enabled);
        assert_eq!(state.min_refresh_hz, 48);
        assert_eq!(state.max_refresh_hz, 144);
        assert_eq!(state.max_frame_delta_us, 20_833);
        assert!(state.mclk_switch_in_vblank);
        assert_eq!(state.release_count, 0);
        assert_eq!(
            state.validate_flip_duration_100ns(166_667),
            Err(MpoError::InvalidVrrRange)
        );

        let before = state;
        assert_eq!(state.configure(0, 144, None), NvStatus::INVALID_ARGUMENT);
        assert_eq!(state.configure(144, 48, None), NvStatus::INVALID_ARGUMENT);
        assert_eq!(state.configure(48, 541, None), NvStatus::INVALID_ARGUMENT);
        assert_eq!(state, before);
    }

    #[test]
    fn configure_sets_range_and_frame_delta_default_or_override() {
        let mut state = VrrHeadState::new();
        assert_eq!(state.configure(48, 144, None), NvStatus::OK);
        assert!(state.enabled);
        assert_eq!(state.min_refresh_hz, 48);
        assert_eq!(state.max_refresh_hz, 144);
        assert_eq!(state.max_frame_delta_us, 1_000_000 / 48);

        let mut override_state = VrrHeadState::new();
        assert_eq!(
            override_state.configure(60, 540, Some(12_345)),
            NvStatus::OK
        );
        assert_eq!(override_state.max_frame_delta_us, 12_345);
        assert_eq!(override_state.max_refresh_hz, 540);
    }

    #[test]
    fn flip_duration_validation_enforces_configured_refresh_bounds() {
        let mut state = VrrHeadState::new();
        assert_eq!(
            state.validate_flip_duration_100ns(0),
            Err(MpoError::InvalidVrrRange)
        );
        assert_eq!(state.configure(48, 144, None), NvStatus::OK);
        assert_eq!(
            state.validate_flip_duration_100ns(0),
            Err(MpoError::InvalidFrameTime)
        );
        // 144 Hz shortest = floor(1e10 / 144000) = 69444 * 100ns.
        assert_eq!(state.validate_flip_duration_100ns(69_444), Ok(6945));
        assert_eq!(
            state.validate_flip_duration_100ns(69_443),
            Err(MpoError::FlipDurationOutOfRange)
        );
        // 48 Hz longest = ceil(1e10 / 48000) = 208334 * 100ns.
        assert_eq!(state.validate_flip_duration_100ns(208_334), Ok(20_834));
        assert_eq!(
            state.validate_flip_duration_100ns(208_335),
            Err(MpoError::FlipDurationOutOfRange)
        );
    }

    #[test]
    fn release_frame_requires_enabled_valid_head_and_writes_per_head_register() {
        let mut state = VrrHeadState::new();
        let mut io = FakeMmio::new();
        assert_eq!(state.release_frame(&mut io, 0), Err(NvStatus::STATE_IN_USE));
        assert_eq!(io.n, 0);

        assert_eq!(state.configure(48, 144, None), NvStatus::OK);
        assert_eq!(state.release_frame(&mut io, 4), Err(NvStatus::STATE_IN_USE));
        assert_eq!(io.n, 0);

        assert_eq!(state.release_frame(&mut io, 3), Ok(()));
        assert_eq!(io.n, 1);
        assert_eq!(
            io.writes[0],
            (
                NV_PDISP_RG_VRR_RELEASE_BASE + 3 * NV_PDISP_RG_VRR_STRIDE,
                VRR_RELEASE_TRIGGER_BIT
            )
        );
        assert_eq!(state.release_count, 1);

        state.release_count = u64::MAX;
        assert_eq!(state.release_frame(&mut io, 0), Ok(()));
        assert_eq!(state.release_count, u64::MAX);
    }

    #[test]
    fn mclk_switch_requires_flag_and_minimum_vblank() {
        let mut state = VrrHeadState::new();
        assert!(!state.can_switch_mclk_in_vblank(249));
        assert!(state.can_switch_mclk_in_vblank(250));
        state.mclk_switch_in_vblank = false;
        assert!(!state.can_switch_mclk_in_vblank(10_000));
    }
}
