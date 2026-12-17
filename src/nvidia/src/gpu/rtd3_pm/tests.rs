//! Focused behavioral tests for the RTD3 power-management model (`[A]`/`[V]` offline).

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

fn ctl_with_full_saved_extents() -> Rtd3PmController {
    let mut ctl = Rtd3PmController::new();
    for i in 0..32u64 {
        assert_eq!(
            ctl.record_saved_extent(0x1000 * i, 0x100 + i, 4096 + i),
            NvStatus::OK
        );
    }
    ctl
}

#[test]
fn saved_extents_reject_invalid_arguments() {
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
}

#[test]
fn saved_extents_fill_all_slots_then_report_full() {
    let mut ctl = ctl_with_full_saved_extents();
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
}

#[test]
fn saved_extents_drain_on_resume_to_d0() {
    let mut ctl = ctl_with_full_saved_extents();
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
