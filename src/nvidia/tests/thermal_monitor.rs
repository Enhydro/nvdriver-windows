//! Host-only pins for the graded thermal monitor (WI-02, PT-4).
//!
//! Evidence `[V]` offline only: static source pins plus pure API checks,
//! no VM/GPU and no KMD change.

#[path = "support/source_pins.rs"]
mod source_pins;

use std::fs;
use std::path::{Path, PathBuf};

use nv_win_core::gpu::chip_arch::ArchFamily;
use nv_win_core::gpu::ecc_report::EccReport;
use nv_win_core::gpu::nvml_policy_model::policy_for;
use nv_win_core::gpu::telemetry::GpuTelemetrySnapshot;
use nv_win_core::gpu::telemetry_snapshot_codec::TelemetrySnapshotPayload;
use nv_win_core::gpu::thermal_monitor::{ReasonKnowledge, ThrottleReport};

fn codec_rs() -> &'static str {
    source_pins::source("src/nvidia/src/gpu/telemetry_snapshot_codec/snapshot_payload.rs")
}

#[test]
fn from_snapshot_uses_graded_builder_without_false_feeds() {
    let start = codec_rs()
        .find("pub fn from_snapshot(")
        .expect("from_snapshot missing");
    let body = &codec_rs()[start..];
    assert!(
        body.contains("ThrottleReport::from_policy_and_snapshot(policy, &snapshot)"),
        "from_snapshot must use the graded throttle report builder"
    );
    for forbidden in ["hw_slowdown: false", "idle: false", "evaluate_throttle("] {
        assert!(
            !body.contains(forbidden),
            "from_snapshot still feeds unknown bits literally: {forbidden}"
        );
    }
    // Wire semantics preserved: known-active mask only, None on zero row.
    let snapshot = GpuTelemetrySnapshot {
        temperature_deci_c: Some(900),
        ..GpuTelemetrySnapshot::default()
    };
    let payload = TelemetrySnapshotPayload::from_snapshot(
        Some(ArchFamily::Ada),
        false,
        snapshot,
        &policy_for(ArchFamily::Ada),
        EccReport::unavailable(),
    );
    assert_eq!(
        payload.throttle_mask,
        Some(nv_win_core::gpu::nvml_policy_model::THROTTLE_REASON_SW_THERMAL_SLOWDOWN)
    );

    let rubin = TelemetrySnapshotPayload::from_snapshot(
        Some(ArchFamily::Rubin),
        false,
        snapshot,
        &policy_for(ArchFamily::Rubin),
        EccReport::unavailable(),
    );
    assert_eq!(rubin.throttle_mask, None);
}

#[test]
fn graded_report_does_not_claim_unpinned_live_sources() {
    let policy = policy_for(ArchFamily::Ada);
    let snapshot = GpuTelemetrySnapshot {
        temperature_deci_c: Some(900),
        power_draw_mw: Some(600_000),
        power_limit_mw: Some(450_000),
        ..GpuTelemetrySnapshot::default()
    };
    let report = ThrottleReport::from_policy_and_snapshot(&policy, &snapshot);
    assert_eq!(report.hw_slowdown, ReasonKnowledge::Unknown);
    assert_eq!(report.idle, ReasonKnowledge::Unknown);
    assert_eq!(report.sw_power_cap, ReasonKnowledge::Known(true));
    assert_eq!(
        report.active_mask(),
        nv_win_core::gpu::nvml_policy_model::THROTTLE_REASON_SW_THERMAL_SLOWDOWN
            | nv_win_core::gpu::nvml_policy_model::THROTTLE_REASON_SW_POWER_CAP
    );
}

#[test]
fn fan_cooler_writes_have_zero_kernel_callers() {
    let kmd_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../kernel-wddm/src");
    let mut files = Vec::new();
    collect_rs_files(&kmd_root, &mut files);
    assert!(!files.is_empty(), "kernel-wddm source tree not found");
    for path in files {
        let text = fs::read_to_string(&path).expect("read kernel source");
        for forbidden in [
            "apply_pwm_duty",
            "read_tach_rpm",
            "NV_THERM_PWM1",
            "NV_PMGR_TACH0",
            "PWM1_SETTING_NEW_BIT",
        ] {
            assert!(
                !text.contains(forbidden),
                "{} contains forbidden fan path {forbidden}",
                path.display()
            );
        }
    }
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).unwrap_or_else(|e| panic!("read_dir {}: {e}", dir.display()));
    for entry in entries {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}
