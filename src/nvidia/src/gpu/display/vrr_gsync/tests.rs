//! Focused behavioral tests for the VRR/G-SYNC range model (`[A]`/`[V]` offline).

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
