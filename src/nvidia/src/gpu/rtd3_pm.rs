//! Runtime D3 (`RTD3`) & S3/S4 Suspend-Resume VRAM Preservation.
//!
//! Ported from `nvdriver/src/nvidia/src/gpu/rtd3_pm.rs` (`#![no_std]`, `#![forbid(unsafe_code)]`).

use nv_win_abi::NvStatus;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GpuPowerState {
    D0Active,
    D3Hot,
    D3Cold,
    S3Suspended,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VramPreservationMode {
    None,
    SelfRefresh,
    EvacuateToSysmem,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedVramExtent {
    pub vram_offset: u64,
    pub sysmem_token: u64,
    pub size_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rtd3PmController {
    pub state: GpuPowerState,
    pub force_d3hot: bool,
    pub vram_threshold_bytes: u64,
    pub preservation_mode: VramPreservationMode,
    pub saved_extents: [Option<SavedVramExtent>; 32],
    pub suspend_count: u32,
}

impl Default for Rtd3PmController {
    fn default() -> Self {
        Self::new()
    }
}

impl Rtd3PmController {
    pub const fn new() -> Self {
        Self {
            state: GpuPowerState::D0Active,
            force_d3hot: false,
            vram_threshold_bytes: 200 * 1024 * 1024,
            preservation_mode: VramPreservationMode::None,
            saved_extents: [None; 32],
            suspend_count: 0,
        }
    }

    pub fn evaluate_rtd3_entry(
        &mut self,
        used_vram_bytes: u64,
        active_clients: u32,
    ) -> Result<GpuPowerState, NvStatus> {
        if self.state != GpuPowerState::D0Active || active_clients > 0 {
            return Err(NvStatus::STATE_IN_USE);
        }
        if used_vram_bytes > self.vram_threshold_bytes {
            self.preservation_mode = VramPreservationMode::SelfRefresh;
            self.state = GpuPowerState::D3Hot;
        } else {
            self.preservation_mode = VramPreservationMode::EvacuateToSysmem;
            self.state = if self.force_d3hot {
                GpuPowerState::D3Hot
            } else {
                GpuPowerState::D3Cold
            };
        }
        self.suspend_count = self.suspend_count.saturating_add(1);
        Ok(self.state)
    }

    pub fn record_saved_extent(
        &mut self,
        vram_offset: u64,
        sysmem_token: u64,
        size_bytes: u64,
    ) -> NvStatus {
        if size_bytes == 0 || sysmem_token == 0 {
            return NvStatus::INVALID_ARGUMENT;
        }
        for slot in self.saved_extents.iter_mut() {
            if slot.is_none() {
                *slot = Some(SavedVramExtent {
                    vram_offset,
                    sysmem_token,
                    size_bytes,
                });
                return NvStatus::OK;
            }
        }
        NvStatus::INSUFFICIENT_RESOURCES
    }

    pub fn enter_s3(&mut self) -> NvStatus {
        if self.state == GpuPowerState::S3Suspended {
            return NvStatus::STATE_IN_USE;
        }
        self.preservation_mode = VramPreservationMode::EvacuateToSysmem;
        self.state = GpuPowerState::S3Suspended;
        self.suspend_count = self.suspend_count.saturating_add(1);
        NvStatus::OK
    }

    pub fn resume_to_d0(&mut self) -> usize {
        self.state = GpuPowerState::D0Active;
        self.preservation_mode = VramPreservationMode::None;
        let mut count = 0usize;
        for slot in self.saved_extents.iter_mut() {
            if slot.is_some() {
                *slot = None;
                count += 1;
            }
        }
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_entry_rejection_leave_state_untouched() {
        let mut ctl = Rtd3PmController::new();
        assert_eq!(ctl.state, GpuPowerState::D0Active);
        assert_eq!(ctl.vram_threshold_bytes, 200 * 1024 * 1024);
        assert_eq!(ctl.preservation_mode, VramPreservationMode::None);
        assert_eq!(ctl.suspend_count, 0);

        let snapshot = ctl;
        assert_eq!(ctl.evaluate_rtd3_entry(0, 1), Err(NvStatus::STATE_IN_USE));
        assert_eq!(ctl, snapshot);

        ctl.force_d3hot = true;
        assert_eq!(ctl.evaluate_rtd3_entry(0, 0), Ok(GpuPowerState::D3Hot));
        let suspended = ctl;
        assert_eq!(ctl.evaluate_rtd3_entry(0, 0), Err(NvStatus::STATE_IN_USE));
        assert_eq!(ctl, suspended);
    }

    #[test]
    fn threshold_boundary_chooses_preservation_mode_and_target_state() {
        let mut ctl = Rtd3PmController::new();
        ctl.vram_threshold_bytes = 1000;
        assert_eq!(ctl.evaluate_rtd3_entry(1000, 0), Ok(GpuPowerState::D3Cold));
        assert_eq!(
            ctl.preservation_mode,
            VramPreservationMode::EvacuateToSysmem
        );
        assert_eq!(ctl.suspend_count, 1);

        let mut busy = Rtd3PmController::new();
        busy.vram_threshold_bytes = 1000;
        busy.force_d3hot = false;
        assert_eq!(busy.evaluate_rtd3_entry(1001, 0), Ok(GpuPowerState::D3Hot));
        assert_eq!(busy.preservation_mode, VramPreservationMode::SelfRefresh);

        let mut forced = Rtd3PmController::new();
        forced.vram_threshold_bytes = 1000;
        forced.force_d3hot = true;
        assert_eq!(forced.evaluate_rtd3_entry(0, 0), Ok(GpuPowerState::D3Hot));
        assert_eq!(
            forced.preservation_mode,
            VramPreservationMode::EvacuateToSysmem
        );

        let mut saturated = Rtd3PmController::new();
        saturated.suspend_count = u32::MAX;
        assert_eq!(
            saturated.evaluate_rtd3_entry(0, 0),
            Ok(GpuPowerState::D3Cold)
        );
        assert_eq!(saturated.suspend_count, u32::MAX);
    }

    #[test]
    fn saved_extents_validate_fill_all_slots_and_drain_on_resume() {
        let mut ctl = Rtd3PmController::new();
        assert_eq!(
            ctl.record_saved_extent(0x1000, 0, 4096),
            NvStatus::INVALID_ARGUMENT
        );
        assert_eq!(
            ctl.record_saved_extent(0x1000, 0x55, 0),
            NvStatus::INVALID_ARGUMENT
        );
        assert!(ctl.saved_extents.iter().all(|slot| slot.is_none()));

        for i in 0..32u64 {
            assert_eq!(
                ctl.record_saved_extent(0x1000 * i, 0x100 + i, 4096 + i),
                NvStatus::OK
            );
        }
        assert_eq!(
            ctl.record_saved_extent(0x9999, 0x9999, 4096),
            NvStatus::INSUFFICIENT_RESOURCES
        );
        assert_eq!(
            ctl.saved_extents[0],
            Some(SavedVramExtent {
                vram_offset: 0,
                sysmem_token: 0x100,
                size_bytes: 4096,
            })
        );
        assert_eq!(
            ctl.saved_extents[31],
            Some(SavedVramExtent {
                vram_offset: 0x1000 * 31,
                sysmem_token: 0x100 + 31,
                size_bytes: 4096 + 31,
            })
        );

        assert_eq!(ctl.resume_to_d0(), 32);
        assert_eq!(ctl.state, GpuPowerState::D0Active);
        assert_eq!(ctl.preservation_mode, VramPreservationMode::None);
        assert!(ctl.saved_extents.iter().all(|slot| slot.is_none()));
        assert_eq!(ctl.resume_to_d0(), 0);
    }

    #[test]
    fn s3_enter_is_state_checked_and_increments_suspend_count() {
        let mut ctl = Rtd3PmController::new();
        assert_eq!(ctl.enter_s3(), NvStatus::OK);
        assert_eq!(ctl.state, GpuPowerState::S3Suspended);
        assert_eq!(
            ctl.preservation_mode,
            VramPreservationMode::EvacuateToSysmem
        );
        assert_eq!(ctl.suspend_count, 1);
        let snapshot = ctl;
        assert_eq!(ctl.enter_s3(), NvStatus::STATE_IN_USE);
        assert_eq!(ctl, snapshot);
        assert_eq!(ctl.resume_to_d0(), 0);
        assert_eq!(ctl.state, GpuPowerState::D0Active);
    }
}
