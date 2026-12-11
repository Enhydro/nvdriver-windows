//! Tests for `dp_train_sequence` (`[A]` hand-built vectors, no VM/H).
use super::super::dp_link_model::LinkRate;
use super::*;
use nv_win_abi::rm_display_ctrl::{
    NV0073_CTRL_CMD_DP_CTRL, NV0073_CTRL_DP_CMD_SET_LANE_COUNT, NV0073_CTRL_DP_CMD_SET_LINK_BW,
};

fn inputs_1080p60() -> TrainInputs {
    // [A] 1080p60 24bpp: 3564 Mbps. DP 8.1 capable panel (HBR3 x4 max).
    TrainInputs {
        subdevice: 0,
        display_id: 0x800,
        pixel_clock_khz: 148_500,
        bpp: 24,
        caps: LinkCaps {
            max_rate: LinkRate::Hbr3,
            max_lanes: 4,
            fec: false,
        },
    }
}

fn first_attempt(plan: &TrainPlan) -> (LinkRate, u8) {
    // First AuxWriteLinkConfig after setup.
    let mut i = 0;
    while i < plan.len {
        if let Some(Some(TrainStep::AuxWriteLinkConfig { rate, lanes })) = plan.steps.get(i) {
            return (*rate, *lanes);
        }
        i += 1;
    }
    (LinkRate::Rbr, 0)
}

#[test]
fn plan_1080p60_starts_minimal_and_validates() {
    // 3564 Mbps: HBR2 x1 (4320) is minimal sufficient.
    let plan = dp_train_sequence(&inputs_1080p60()).unwrap();
    assert!(plan.attempts >= 1 && plan.attempts <= 6);
    assert_eq!(first_attempt(&plan), (LinkRate::Hbr2, 1));
    assert_eq!(validate_plan(&plan), Ok(()));
    // Setup prefix.
    assert_eq!(plan.steps[0], Some(TrainStep::AuxReadCaps));
    assert_eq!(plan.steps[1], Some(TrainStep::AuxPowerD0));
    // Terminal Abort present.
    assert_eq!(plan.steps[plan.len - 1], Some(TrainStep::Abort));
    // Every Fallback edge points at a matching AuxWriteLinkConfig.
    let mut i = 0;
    while i < plan.len {
        if let Some(Some(TrainStep::Fallback { rate, lanes })) = plan.steps.get(i) {
            match plan.steps.get(i + 1) {
                Some(Some(TrainStep::AuxWriteLinkConfig { rate: r, lanes: l })) => {
                    assert_eq!((*r, *l), (*rate, *lanes));
                }
                _ => panic!("dangling fallback"),
            }
        }
        i += 1;
    }
}

#[test]
fn plan_4k60_first_try_hbr2_x4() {
    // [A] 4K60 24bpp: 14256 Mbps. Minimal sufficient is HBR2 x4 (17280).
    let mut inp = inputs_1080p60();
    inp.pixel_clock_khz = 594_000;
    let plan = dp_train_sequence(&inp).unwrap();
    assert_eq!(first_attempt(&plan), (LinkRate::Hbr2, 4));
    assert_eq!(validate_plan(&plan), Ok(()));
}

#[test]
fn no_bandwidth_fails_closed() {
    // RBR x1 sink cannot carry 4K60: setup + Abort only, never a loop.
    let inp = TrainInputs {
        pixel_clock_khz: 594_000,
        bpp: 24,
        caps: LinkCaps {
            max_rate: LinkRate::Rbr,
            max_lanes: 1,
            fec: false,
        },
        ..inputs_1080p60()
    };
    let plan = dp_train_sequence(&inp).unwrap();
    assert_eq!(plan.attempts, 0);
    assert_eq!(plan.len, 2);
    assert_eq!(plan.steps[1], Some(TrainStep::Abort));
    assert_eq!(validate_plan(&plan), Ok(()));
    assert!(dp_train_sequence(&TrainInputs {
        caps: LinkCaps {
            max_rate: LinkRate::Hbr3,
            max_lanes: 3,
            fec: false,
        },
        ..inputs_1080p60()
    })
    .is_err());
}

#[test]
fn fallback_walk_terminates_at_abort() {
    // Simulate all-fail: follow every Fallback edge to the end.
    let plan = dp_train_sequence(&inputs_1080p60()).unwrap();
    let mut pc = 0usize;
    let mut hops = 0u32;
    while let FallbackTarget::Step(i) = next_fallback_from(&plan, pc) {
        assert!(i > pc, "edge must move forward");
        pc = i;
        hops += 1;
        assert!(hops < 100, "must terminate");
    }
    // The walk consumed every fallback exactly once.
    let mut fallbacks = 0;
    let mut i = 0;
    while i < plan.len {
        if matches!(plan.steps.get(i), Some(Some(TrainStep::Fallback { .. }))) {
            fallbacks += 1;
        }
        i += 1;
    }
    assert_eq!(hops as usize, fallbacks);
    assert_eq!(next_fallback_from(&plan, plan.len), FallbackTarget::Abort);
}

#[test]
fn dp_ctrl_words_match_header_encoding() {
    // SET_LANE_COUNT | SET_LINK_BW with 4 lanes at HBR3.
    assert_eq!(
        dp_ctrl_set_cmd(false),
        NV0073_CTRL_DP_CMD_SET_LANE_COUNT | NV0073_CTRL_DP_CMD_SET_LINK_BW
    );
    assert_eq!(dp_ctrl_set_data(LinkRate::Hbr3, 4), 0x1e00 | 0x4);
    assert_eq!(dpcd_rate_code(LinkRate::Hbr2), 0x14);
    assert_eq!(
        NV0073_CTRL_CMD_DP_CTRL,
        nv_win_abi::rm_display_ctrl::NV0073_CTRL_CMD_DP_CTRL
    );
}

#[test]
fn determinism_same_inputs_same_plan() {
    let a = dp_train_sequence(&inputs_1080p60()).unwrap();
    let b = dp_train_sequence(&inputs_1080p60()).unwrap();
    assert_eq!(a, b);
}
