use super::*;

pub(super) fn taskmgr_text(
    backend: &mut dyn GpuControlBackend,
    adapter_arg: Option<&String>,
) -> Result<String, String> {
    let adapter_id = resolve_adapter(backend, adapter_arg)?;
    let telemetry = backend.telemetry(adapter_id).map_err(display_error)?;
    let model = crate::gpu_status::task_manager_diagnostics();
    let mut output = format!(
        "Task Manager data model ({})\n  Local-visible segment capacity: {} MiB; used/budget: N/A\n  Local-invisible model region: {} MiB; usage: N/A\n  Shared segment capacity: {} MiB; used/budget: N/A\n  Driver-caps node-count model: {}; shared-core node candidates: {} (candidate ordinals beyond the count are not advertised)\n  Per-node utilization: N/A until submissions complete\n",
        model.source,
        model.local_segment_capacity_bytes / (1024 * 1024),
        model.local_invisible_capacity_bytes / (1024 * 1024),
        model.shared_segment_capacity_bytes / (1024 * 1024),
        model.advertised_node_count_model,
        model.node_names.len()
    );
    for (ordinal, name) in model.node_names.iter().enumerate() {
        let advertised = ordinal < model.advertised_node_count_model;
        output.push_str(&format!(
            "    Node candidate {ordinal}: {name}; within driver-caps count: {}; utilization: N/A\n",
            if advertised { "yes" } else { "no (model-only)" }
        ));
    }
    output.push_str("  Adapter perfdata (N/A without live sensor data):\n");
    output.push_str(&format!(
        "    memory frequency: {}; maximum: {}; overclock maximum: {}; memory bandwidth: {}; PCIe bandwidth: {}; fan RPM: {}; power: {}; temperature: {}; power-state override: N/A\n",
        optional_u64(model.perfdata.memory_frequency_hz),
        optional_u64(model.perfdata.max_memory_frequency_hz),
        optional_u64(model.perfdata.max_memory_frequency_oc_hz),
        optional_u64(model.perfdata.memory_bandwidth_bytes),
        optional_u64(model.perfdata.pcie_bandwidth_bytes),
        optional_u32(model.perfdata.fan_rpm),
        optional_u32(model.perfdata.power_tenths_percent),
        optional_u32(model.perfdata.temperature_deci_c),
    ));
    output.push_str(
        "  All capacities and nodes are synthetic offline model inputs, not detected hardware.\n",
    );
    output.push_str(&format!(
        "  Backend telemetry for adapter {adapter_id:#x} ({}): total GPU utilization: {}; memory utilization: {}; encode utilization: {}; decode utilization: {}; VRAM used/total: {} / {} MiB; temperature: {} C; clocks: SM {} MHz, memory {} MHz\n  These backend fields are separate from WDDM per-engine node utilization and VidMm segment usage.\n",
        if backend.is_mock() { "mock" } else { "adapter query" },
        optional_u32(telemetry.gpu_util_pct),
        optional_u32(telemetry.mem_util_pct),
        optional_u32(telemetry.enc_util_pct),
        optional_u32(telemetry.dec_util_pct),
        optional_u32(telemetry.vram_used_mb),
        optional_u32(telemetry.vram_total_mb),
        optional_u32(telemetry.temp_c),
        optional_u32(telemetry.sm_clock_mhz),
        optional_u32(telemetry.mem_clock_mhz),
    ));
    Ok(output)
}

pub(super) fn optional_u32(value: Option<u32>) -> String {
    value.map_or_else(|| "N/A".to_owned(), |value| value.to_string())
}

pub(super) fn optional_u64(value: Option<u64>) -> String {
    value.map_or_else(|| "N/A".to_owned(), |value| value.to_string())
}
