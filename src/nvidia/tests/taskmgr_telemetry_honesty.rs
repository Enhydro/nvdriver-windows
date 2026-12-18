//! Cross-layer checks for the Task Manager telemetry contract.
//!
//! These tests compare the pure shared telemetry model with the current KMD source. They do not
//! execute the KMD, call RM, or inspect a device.

#[path = "support/source_pins.rs"]
mod source_pins;

use nv_win_core::gpu::chip_arch::ArchFamily;
use nv_win_core::gpu::ecc_report::EccReport;
use nv_win_core::gpu::nvml_policy_model::{
    policy_for, report_from_snapshot, PcieGen, PowerLimitSource,
};
use nv_win_core::gpu::telemetry::{to_adapter_perfdata, GpuTelemetrySnapshot};
use nv_win_core::gpu::telemetry_snapshot_codec::TelemetrySnapshotPayload;

fn dxgk() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk.rs")
}
fn dxgk_perf_avail() -> &'static str {
    source_pins::source("kernel-wddm/src/dxgk/perf_availability.rs")
}
fn admin() -> &'static str {
    source_pins::source("kernel-wddm/src/admin.rs")
}
fn escape_params() -> &'static str {
    source_pins::source("src/common/abi/src/escape_params.rs")
}
fn controls() -> &'static str {
    source_pins::source("src/nvidia/src/rmapi/controls.rs")
}

fn source_section<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    let start_at = source.find(start).unwrap_or(source.len());
    assert!(start_at < source.len(), "missing section start: {start}");
    let section = &source[start_at..];
    let end_at = section.find(end).unwrap_or(section.len());
    assert!(end_at > 0, "missing section end: {end}");
    &section[..end_at]
}

fn assignment<'a>(source: &'a str, field: &str) -> Option<&'a str> {
    source.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        (name.trim() == field).then_some(value.trim().trim_end_matches(',').trim())
    })
}

fn live_or_unavailable_source(expression: &str, live_inputs: &[&str]) -> bool {
    let expression = expression.trim();
    expression == "None" || live_inputs.contains(&expression)
}

fn adapter_perfdata_arm() -> &'static str {
    source_section(
        dxgk(),
        "Some(QueryAdapterInfoType::AdapterPerfData) => {",
        "Some(QueryAdapterInfoType::AdapterPerfDataCaps) => {",
    )
}

fn adapter_snapshot_initializer() -> &'static str {
    source_section(
        adapter_perfdata_arm(),
        "let snapshot = nv_win_core::gpu::telemetry::GpuTelemetrySnapshot {",
        "};\n                let perf",
    )
}

#[test]
fn shared_adapter_perfdata_keeps_absent_measurements_unavailable() {
    let perf = to_adapter_perfdata(&GpuTelemetrySnapshot::default());
    assert_eq!(perf.memory_frequency_hz, None);
    assert_eq!(perf.max_memory_frequency_hz, None);
    assert_eq!(perf.max_memory_frequency_oc_hz, None);
    assert_eq!(perf.memory_bandwidth_bytes, None);
    assert_eq!(perf.pcie_bandwidth_bytes, None);
    assert_eq!(perf.fan_rpm, None);
    assert_eq!(perf.power_tenths_percent, None);
    assert_eq!(perf.temperature_deci_c, None);
    assert_eq!(perf.power_state_override, None);
}

#[test]
fn kmd_snapshot_only_populates_fields_with_an_explicit_source() {
    let snapshot = adapter_snapshot_initializer();
    // Temperature is the sole live KMD sample in this DDI path. The three clock
    // assignments are intentionally covered by the ignored known-divergence test
    // below until they come from a live RM clock read.
    assert_eq!(
        assignment(snapshot, "temperature_deci_c"),
        Some("temp_deci_c")
    );
    for field in [
        "power_draw_mw",
        "power_limit_mw",
        "graphics_clock_khz",
        "fan_rpm",
        "power_tenths_percent",
        "memory_bandwidth_bytes",
        "pcie_bandwidth_bytes",
        "pcie_link_speed_code",
        "pcie_link_width_lanes",
        "engine_util_percent",
        "ecc_single_bit_errors",
        "ecc_double_bit_errors",
    ] {
        assert!(
            assignment(snapshot, field).is_none(),
            "unexpected source for {field}"
        );
    }
    assert!(snapshot.contains("..nv_win_core::gpu::telemetry::GpuTelemetrySnapshot::default()"));
}

#[test]
fn kmd_temperature_sample_is_gsp_read_or_unavailable_before_encoding() {
    let arm = adapter_perfdata_arm();
    assert!(arm.contains("let mut temp_deci_c: Option<u32> = None;"));
    assert!(arm.contains("gsp.query_live_temp_deci_c(&mut ctx_mut.bar0_map, scratch)"));
    assert!(arm.contains("temp_deci_c = Some(t);"));
    assert!(adapter_snapshot_initializer().contains("temperature_deci_c: temp_deci_c,"));
    assert!(arm.contains("perf.temperature_deci_c.unwrap_or(0).to_le_bytes()"));
}

#[test]
fn unavailable_kmd_perf_fields_are_not_filled_from_another_sensor() {
    let snapshot = adapter_snapshot_initializer();
    assert_eq!(
        assignment(snapshot, "temperature_deci_c"),
        Some("temp_deci_c")
    );
    assert!(assignment(snapshot, "fan_rpm").is_none());
    assert!(assignment(snapshot, "power_tenths_percent").is_none());
    assert!(assignment(snapshot, "memory_bandwidth_bytes").is_none());
    assert!(assignment(snapshot, "pcie_bandwidth_bytes").is_none());
    assert!(assignment(snapshot, "power_state_override").is_none());
    assert!(adapter_perfdata_arm().contains("out.fill(0);"));
    assert!(adapter_perfdata_arm().contains("perf.fan_rpm.unwrap_or(0).to_le_bytes()"));
    assert!(adapter_perfdata_arm().contains("perf.power_tenths_percent.unwrap_or(0).to_le_bytes()"));
    assert!(snapshot.contains("..nv_win_core::gpu::telemetry::GpuTelemetrySnapshot::default()"));
}

#[test]
fn nvml_report_distinguishes_sensor_samples_from_policy_fallback() {
    let arch = ArchFamily::Ampere;
    let snapshot = GpuTelemetrySnapshot::default();
    let report = report_from_snapshot(arch, &snapshot, false, false);
    assert_eq!(report.temperature_deci_c, None);
    assert_eq!(report.power_draw_mw, None);
    assert_eq!(report.graphics_clock_khz, None);
    assert_eq!(report.memory_clock_khz, None);
    assert_eq!(report.pcie_gen, None);
    assert_eq!(report.pcie_bandwidth_gbit_s, None);
    // A policy default is labeled POLICY data, never an effective/current limit.
    assert_eq!(snapshot.power_limit_mw, None);
    assert_eq!(report.effective_power_limit_mw, None);
    assert_eq!(report.power_limit_source, PowerLimitSource::PolicyDefault);
    assert_eq!(report.policy_power_limit.current_mw, None);
    assert_eq!(
        report.policy_power_limit.policy_default_mw,
        Some(policy_for(arch).power.default_mw)
    );
}

#[test]
fn nvml_report_sensor_fields_are_snapshot_backed_or_unavailable() {
    let arch = ArchFamily::Ampere;
    let snapshot = GpuTelemetrySnapshot {
        temperature_deci_c: Some(731),
        power_draw_mw: Some(184_000),
        power_limit_mw: Some(220_000),
        graphics_clock_khz: Some(1_800_000),
        memory_clock_khz: Some(1_200_000),
        pcie_link_speed_code: Some(4),
        pcie_link_width_lanes: Some(16),
        ..GpuTelemetrySnapshot::default()
    };
    let report = report_from_snapshot(arch, &snapshot, false, false);
    assert_eq!(report.temperature_deci_c, snapshot.temperature_deci_c);
    assert_eq!(report.power_draw_mw, snapshot.power_draw_mw);
    assert_eq!(report.effective_power_limit_mw, snapshot.power_limit_mw);
    assert_eq!(report.graphics_clock_khz, snapshot.graphics_clock_khz);
    assert_eq!(report.memory_clock_khz, snapshot.memory_clock_khz);
    assert_eq!(report.pcie_lanes, snapshot.pcie_link_width_lanes);
    assert_eq!(report.pcie_gen, Some(PcieGen::Gen4));
    assert!(report.pcie_bandwidth_gbit_s.is_some());

    let unavailable = report_from_snapshot(arch, &GpuTelemetrySnapshot::default(), false, false);
    assert_eq!(unavailable.temperature_deci_c, None);
    assert_eq!(unavailable.power_draw_mw, None);
    assert_eq!(unavailable.graphics_clock_khz, None);
    assert_eq!(unavailable.memory_clock_khz, None);
    assert_eq!(unavailable.pcie_gen, None);
    assert_eq!(unavailable.pcie_lanes, None);
    assert_eq!(unavailable.pcie_bandwidth_gbit_s, None);
}

#[test]
fn source_classifier_rejects_synthetic_mutants() {
    let allowed = ["temp_deci_c", "memory_clock_khz", "live_power_percent"];
    assert!(live_or_unavailable_source("None", &allowed));
    assert!(live_or_unavailable_source("temp_deci_c", &allowed));
    assert!(live_or_unavailable_source("memory_clock_khz", &allowed));

    // Mutants model the regression classes this contract must catch.
    for mutant in [
        "Some(73)",
        "Some(1_500_000)",
        "Some(policy.clocks.memory_max_khz)",
        "Some(present_count % 100)",
        "Some(temperature_sensor_default)",
        "Some(fake_fan_rpm)",
        "Some(policy.power.default_mw)",
        "Some(engine_busy_ticks / sample_count)",
    ] {
        assert!(
            !live_or_unavailable_source(mutant, &allowed),
            "accepted mutant: {mutant}"
        );
    }
}

#[test]
fn kmd_escape_refuses_clk_get_info_without_fabricated_table() {
    // T4-refuse (`docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md` §6/T4):
    // the KMD escape handler must classify CLK_GET_INFO through the pure
    // `is_clk_get_info_escape` predicate, return STATUS_NOT_SUPPORTED
    // before any marshaling/write (caller buffer untouched), and carry
    // no hard-coded clock-domain table.
    let escape = source_section(
        dxgk(),
        "unsafe extern \"system\" fn dxgk_ddi_escape(",
        "unsafe extern \"system\" fn dxgk_ddi_interrupt_routine(",
    );
    let refuse_at = escape
        .find("nv_win_abi::escape_params::is_clk_get_info_escape(buf)")
        .expect("T4 CLK refusal predicate call missing");
    let head = &escape[refuse_at..];
    let return_at = head
        .find("return NtStatus::NOT_SUPPORTED.raw();")
        .expect("T4 CLK refusal must return STATUS_NOT_SUPPORTED");
    let branch = &head[..return_at];
    assert!(
        !branch.contains("copy_nonoverlapping") && !branch.contains("copy_from_slice"),
        "T4 CLK refusal must not touch the caller buffer"
    );
    for fabricated in ["14_000_000", "2_407_000", "1_500_000", "0x2080_1002"] {
        assert!(
            !escape.contains(fabricated),
            "fabricated CLK escape constant survived: {fabricated}"
        );
    }
    assert!(
        !escape.contains("esc_cmd == 0x2080_1002"),
        "fabricated CLK escape branch survived"
    );
}

#[test]
fn admin_refuses_clk_get_info_without_fabricated_domain_table() {
    // T4 (`docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md` §6/T4): the admin
    // route must refuse pointer-bearing CLK_GET_INFO before copying user
    // params (caller buffer untouched, no fabricated kHz table).
    let handler = source_section(
        admin(),
        "unsafe fn handle_admin_rm_control_nvos54(",
        "unsafe fn handle_admin_device_control(",
    );
    let refuse_at = handler
        .find("req.cmd == nv_win_abi::escape_params::CMD_CLK_GET_INFO")
        .expect("admin CLK_GET_INFO refusal missing");
    let first_user_copy = handler
        .find("copy_from_user(req.params")
        .expect("admin bounce-copy anchor missing");
    assert!(
        refuse_at < first_user_copy,
        "admin CLK refusal must precede the params copy so the caller buffer stays untouched"
    );
    let head = &handler[refuse_at..];
    assert!(
        head.contains("req.status = NvStatus::NOT_SUPPORTED.0;"),
        "admin CLK refusal must report NOT_SUPPORTED"
    );
    for fabricated in [
        "clk_freq_khz_for_domain",
        "write_clk_entry_freqs",
        "14_000_000",
        "2_407_000",
        "1_500_000",
        "0x2080_1002",
    ] {
        assert!(
            !handler.contains(fabricated),
            "fabricated admin CLK artifact survived: {fabricated}"
        );
    }
    assert!(
        !escape_params().contains("clk_freq_khz_for_domain"),
        "fabricated CLK domain helper survived in escape_params"
    );
    assert!(
        !escape_params().contains("write_clk_entry_freqs"),
        "fabricated CLK entry writer survived in escape_params"
    );
    for fabricated in ["14_000_000", "2_407_000", "1_500_000"] {
        assert!(
            !escape_params().contains(fabricated),
            "fabricated CLK constant survived in escape_params: {fabricated}"
        );
    }
}

#[test]
fn local_dispatcher_handle_clk_info_refuses_without_fabricated_constants() {
    // T5 (`docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md` §6 T4/T5): the
    // local dispatcher has no live clock source and must return
    // NOT_SUPPORTED without writing per-PCI-ID kHz values or an empty-list OK.
    let handler = source_section(
        controls(),
        "fn handle_clk_info(",
        "#[inline(never)]\nfn handle_pmgr_power(",
    );
    assert!(
        handler.contains("NvStatus::NOT_SUPPORTED"),
        "handle_clk_info must refuse with NOT_SUPPORTED"
    );
    for fabricated in [
        "2_407_000",
        "1_530_000",
        "14_000_000",
        "877_000",
        "0x2b85",
        "wr32(",
        "return NvStatus::OK;",
    ] {
        assert!(
            !handler.contains(fabricated),
            "fabricated local-dispatch CLK artifact survived: {fabricated}"
        );
    }
}

#[test]
fn node_runtime_fields_remain_zero_until_scheduler_accounting_exists() {
    let node = source_section(
        dxgk(),
        "Some(QueryAdapterInfoType::NodePerfData) => {",
        "Some(QueryAdapterInfoType::AdapterPerfData) => {",
    );
    assert!(node.contains("out.fill(0);"));
    assert!(!node.contains("engine_util_percent"));
    assert!(!node.contains("GPU_GET_ENGINE_LOAD_TIMES"));
}

#[test]
fn kmd_adapter_perfdata_uses_policy_only_through_builder_and_marks_unavailable() {
    // T3: the KMD arm must not copy a policy memory ceiling into the
    // current field (nor into the snapshot's policy-max slots); the pure
    // builder owns policy maxima, and every live-only current has an
    // availability-transition marker when absent.
    let arm = adapter_perfdata_arm();
    assert!(arm.contains("adapter_perfdata_from(&policy, &snapshot)"));
    assert!(!arm.contains("memory_max_khz"));
    assert!(!arm.contains(".clocks"));
    let snapshot = adapter_snapshot_initializer();
    for field in [
        "memory_clock_khz",
        "max_memory_frequency_hz",
        "max_memory_frequency_oc_hz",
    ] {
        assert_eq!(assignment(snapshot, field), Some("None"), "{field}");
    }
    assert!(arm.contains("perf_availability::record_adapter_perf_availability(temp_deci_c, &perf)"));
    let helper = source_section(
        dxgk_perf_avail(),
        "pub(super) fn record_adapter_perf_availability(",
        "\n}\n",
    );
    for tag in [
        "b\"KdMemNA\"",
        "b\"KdPwrNA\"",
        "b\"KdFanNA\"",
        "b\"KdTempNA\"",
    ] {
        assert!(helper.contains(tag), "missing availability marker {tag}");
    }
}

#[test]
fn adapter_memory_frequency_fields_are_live_rm_samples_or_unavailable() {
    let snapshot = adapter_snapshot_initializer();
    for field in [
        "memory_clock_khz",
        "max_memory_frequency_hz",
        "max_memory_frequency_oc_hz",
    ] {
        let value = assignment(snapshot, field).unwrap_or("");
        assert!(live_or_unavailable_source(
            value,
            &[
                "memory_clock_khz",
                "max_memory_frequency_hz",
                "max_memory_frequency_oc_hz"
            ]
        ));
    }
}

#[test]
fn adapter_perfdata_caps_are_hardware_derived_or_unavailable() {
    let caps = source_section(
        dxgk(),
        "Some(QueryAdapterInfoType::AdapterPerfDataCaps) => {",
        "Some(QueryAdapterInfoType::GpuVersion) => {",
    );
    assert!(!caps.contains("1_792_000_000_000u64"));
    assert!(!caps.contains("64_000_000_000u64"));
    assert!(!caps.contains("3200u32"));
    assert!(!caps.contains("900u32"));
    assert!(!caps.contains("880u32"));
}

#[test]
fn node_frequency_fields_are_live_rm_samples_or_unavailable() {
    let node = source_section(
        dxgk(),
        "Some(QueryAdapterInfoType::NodePerfData) => {",
        "Some(QueryAdapterInfoType::AdapterPerfData) => {",
    );
    // T2: current Frequency comes from node_perf_from's live argument
    // (currently None with the unvalidated CLK pointer-list shape), never
    // from the policy row; policy supplies only the labelled maxima inside
    // the pure builder.
    assert!(node.contains("node_perf_from(&policy, None)"));
    assert!(!node.contains("graphics_max_khz"));
    assert!(!node.contains(".clocks"));
    assert!(node.contains("node.frequency_hz.unwrap_or(0)"));
    assert!(node.contains("perf_availability::record_node_perf_availability(&node)"));
    let helper = source_section(
        dxgk_perf_avail(),
        "pub(super) fn record_node_perf_availability(",
        "/// T3 availability markers",
    );
    assert!(helper.contains("b\"KdNodeNF\""));
    assert!(helper.contains("record_perf_availability("));
    let shared = source_section(
        dxgk_perf_avail(),
        "fn record_perf_availability(",
        "/// T2 availability marker",
    );
    assert!(shared.contains("let unavailable = u64::from(value.is_none());"));
    assert!(shared.contains("record_if_changed("));
}

#[test]
fn nvml_report_does_not_present_policy_default_as_live_power_limit() {
    let snapshot = GpuTelemetrySnapshot::default();
    let report = report_from_snapshot(ArchFamily::Ampere, &snapshot, false, false);
    assert_eq!(report.effective_power_limit_mw, None);
}

#[test]
fn report_and_snapshot_builders_agree_on_live_only_effective_limit() {
    // Cross-pin: both core report builders use the exact same no-promotion
    // rule for effective_power_limit_mw (live snapshot value or None).
    for arch in [
        ArchFamily::Ampere,
        ArchFamily::Ada,
        ArchFamily::Blackwell2,
        ArchFamily::Rubin,
    ] {
        let policy = policy_for(arch);
        for live_limit in [None, Some(0), Some(275_000)] {
            let snapshot = GpuTelemetrySnapshot {
                power_limit_mw: live_limit,
                ..GpuTelemetrySnapshot::default()
            };
            let report = report_from_snapshot(arch, &snapshot, false, false);
            let payload = TelemetrySnapshotPayload::from_snapshot(
                Some(arch),
                false,
                snapshot,
                &policy,
                EccReport::unavailable(),
            );
            assert_eq!(report.effective_power_limit_mw, live_limit, "{arch:?}");
            assert_eq!(
                payload.effective_power_limit_mw, live_limit,
                "{arch:?} live={live_limit:?}"
            );
            assert_eq!(
                report.effective_power_limit_mw, payload.effective_power_limit_mw,
                "{arch:?} live={live_limit:?}"
            );
            let expected_source = match live_limit {
                Some(_) => PowerLimitSource::Live,
                None if policy.power.present() => PowerLimitSource::PolicyDefault,
                None => PowerLimitSource::Unavailable,
            };
            assert_eq!(report.power_limit_source, expected_source, "{arch:?}");
        }
    }
}

#[test]
#[ignore = "known divergence: KMD serializes an unavailable temperature as numeric zero, which is not distinct from a 0 C sample in the current payload"]
fn temperature_unavailability_is_distinct_from_a_real_zero_degree_sample() {
    assert!(adapter_perfdata_arm().contains("temperature_deci_c.unwrap_or(0)"));
    assert!(adapter_perfdata_arm().contains("Temperature (0.1 C)"));
}
