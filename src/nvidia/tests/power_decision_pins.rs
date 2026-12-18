//! `docs/POWER_AER_MULTIGPU_SPEC.md` P3 decoded power-decision pins (`[V]`).
//!
//! Pins the pure `POWER_ACTION` / `DeviceUid` / `PowerDecisionFields`
//! decoders and the log-only KMD `SetPwr`/`PwrPlan` packing against the
//! public `POWER_ACTION` page and the public WDK `video.h`
//! `DISPLAY_ADAPTER_HW_ID` constant. No VM/GPU and no KMD change.

#[path = "support/source_pins.rs"]
mod source_pins;

#[path = "power_pin_support/source_text.rs"]
mod source_text;

use nv_win_abi::wddm_args::DISPLAY_ADAPTER_HW_ID;
use nv_win_core::gpu::power_lifecycle_model::{
    decode_device_uid, decode_power_action, decode_power_decision, DeviceUidKind, PowerActionKind,
    DEVICE_UID_OTHER_LOG_BIT, POWER_ACTION_UNKNOWN_LOG_BIT,
};
use source_text::{fn_block, squash};

fn present_gate_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk/kmdod/present_gate.rs")
}
fn dxgk_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk.rs")
}
fn power_log_rs() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk/power_log.rs")
}

#[test]
fn p3_decode_power_action_covers_public_enum_values() {
    let cases = [
        (0, PowerActionKind::PowerActionUnspecified),
        (1, PowerActionKind::PowerActionReserved),
        (2, PowerActionKind::PowerActionSleep),
        (3, PowerActionKind::PowerActionHibernate),
        (4, PowerActionKind::PowerActionShutdown),
        (5, PowerActionKind::PowerActionShutdownReset),
        (6, PowerActionKind::PowerActionShutdownOff),
        (7, PowerActionKind::PowerActionWarmEject),
        (8, PowerActionKind::PowerActionDisplayOff),
        (9, PowerActionKind::Unknown(9)),
        (u32::MAX, PowerActionKind::Unknown(u32::MAX)),
    ];
    for (raw, want) in cases {
        assert_eq!(decode_power_action(raw), want, "raw={raw}");
    }
    // Swapping any adjacent public enum mapping would turn this RED.
    assert_ne!(decode_power_action(2), decode_power_action(3));
    assert_ne!(decode_power_action(4), decode_power_action(5));
    assert_ne!(decode_power_action(6), decode_power_action(7));
    assert_eq!(PowerActionKind::PowerActionUnspecified.log_code(), 0);
    assert_eq!(PowerActionKind::PowerActionSleep.log_code(), 2);
    assert_eq!(PowerActionKind::PowerActionHibernate.log_code(), 3);
    assert_eq!(
        PowerActionKind::Unknown(0x1234_5678).log_code(),
        POWER_ACTION_UNKNOWN_LOG_BIT | 0x1234_5678
    );
}

#[test]
fn p3_decode_device_uid_and_decision_are_total() {
    assert_eq!(DISPLAY_ADAPTER_HW_ID, 0xFFFF_FFFF);
    assert_eq!(
        decode_device_uid(DISPLAY_ADAPTER_HW_ID),
        DeviceUidKind::IsDisplayAdapterHwId
    );
    assert_eq!(DeviceUidKind::IsDisplayAdapterHwId.log_code(), 0);
    for uid in [0u32, 1, 0x100, 0xFFFF_FFFE] {
        assert_eq!(decode_device_uid(uid), DeviceUidKind::Other(uid));
        assert_eq!(
            DeviceUidKind::Other(uid).log_code(),
            DEVICE_UID_OTHER_LOG_BIT | u64::from(uid)
        );
    }

    let decision = decode_power_decision(2, DISPLAY_ADAPTER_HW_ID, 4);
    assert_eq!(decision.action, PowerActionKind::PowerActionSleep);
    assert_eq!(decision.uid, DeviceUidKind::IsDisplayAdapterHwId);
    assert_eq!(decision.device_state_raw, 4);

    let mut state = 0xA5A5_5A5A_1234_5678u64;
    for _ in 0..2_000 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let raw_action = (state >> 32) as u32;
        let uid = state as u32;
        let device_state = (state >> 16) as u32;
        let fields = decode_power_decision(raw_action, uid, device_state);
        assert_eq!(fields.action, decode_power_action(raw_action));
        assert_eq!(fields.uid, decode_device_uid(uid));
        assert_eq!(fields.device_state_raw, device_state);
    }
}

#[test]
fn p3_power_handler_logs_decoded_fields_without_branching_on_them() {
    let set_power = fn_block(
        dxgk_rs(),
        "unsafe extern \"system\" fn dxgk_ddi_set_power_state(",
    );
    assert!(set_power.contains("power_log::decode_and_log_set_power("));
    assert!(set_power.contains("ctx.present_gate.note_power(decision)"));
    assert!(set_power.contains("power_log::log_power_plan(&plan);"));
    let pl = squash(power_log_rs());
    assert!(pl.contains("decode_power_decision("));
    assert!(pl.contains("b\"DdiPower\""));
    assert!(pl.contains("b\"SetPwr\""));
    assert!(pl.contains("decision.action.log_code()"));
    assert!(pl.contains("decision.uid.log_code()"));
    assert!(pl.contains("u64::from(decision.device_state_raw)"));
    assert!(pl.contains("b\"PwrPlan\""));
    assert!(pl.contains("plan.packed_plan_word()"));
    let sp = squash(set_power);
    for forbidden in [
        "ifdecision",
        "if!decision",
        "matchdecision",
        "ifletSomedecision",
    ] {
        assert!(!sp.contains(forbidden), "decoded field branch: {forbidden}");
    }
    for forbidden in [
        "ifdecision",
        "if!decision",
        "matchdecision",
        "ifletSomedecision",
    ] {
        assert!(
            !pl.contains(forbidden),
            "decoded field branch in log module: {forbidden}"
        );
    }
    // Existing D3/D0 vblank seats and wddm_state return are unchanged.
    assert!(set_power.contains("if device_power_state == 4"));
    assert!(set_power.contains("else if device_power_state == 1"));
    assert!(set_power.contains("ctx.wddm_state.set_power_state(device_power_state)"));

    let note_power = fn_block(present_gate_rs(), "pub fn note_power(");
    assert!(note_power.contains("decision: PowerDecisionFields"));
    assert!(note_power.contains("let device_power_state = decision.device_state_raw;"));
    let np = squash(note_power);
    assert!(np.contains(
        "PowerPlanLog{from,to:Self::state_code(to),plan_len:plan.lenasu64,gpu_steps:Self::gpu_steps(&plan),decision,}"
    ));
    let plan = fn_block(present_gate_rs(), "pub const fn packed_plan_word(");
    for piece in [
        "(self.from & 0xFF)",
        "((self.to & 0xFFFF) << 8)",
        "((self.plan_len & 0xFF) << 24)",
        "((self.gpu_steps & 0xFF) << 32)",
    ] {
        assert!(plan.contains(piece), "packing layout changed: {piece}");
    }
}

#[test]
fn p3_num_power_components_query_remains_zero() {
    let arm = fn_block(
        dxgk_rs(),
        "Some(QueryAdapterInfoType::NumPowerComponents) => {",
    );
    assert!(arm.contains("*q.output_data.cast::<u32>() = 0"));
    assert!(arm.contains("NtStatus::SUCCESS.raw()"));
}
