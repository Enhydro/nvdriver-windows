//! Focused behavioral tests for the OFA/JPG engine model (`[A]`/`[V]` offline).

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
fn probe_hw_reports_ls_ready_only_when_enabled_and_idle() {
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
}

#[test]
fn probe_hw_rejects_busy_or_garbage_falcon_state() {
    let mut state = MediaAccelState::new();
    let mut ready = FakeMmio {
        sctl: FALCON_SCTL_LSMODE,
        idle: 0,
    };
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
}

#[test]
fn probe_hw_skips_falcon_when_ofa_disabled() {
    let mut state = MediaAccelState::new();
    let ready = FakeMmio {
        sctl: FALCON_SCTL_LSMODE,
        idle: u32::MAX,
    };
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
