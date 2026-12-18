use super::display::{scanout_adapters, topology};
use super::encode::{apps, number, quote, settings, strings};
use super::system::adapters;
use crate::backend::Telemetry;
use crate::display::DisplayTopology;
use crate::profiles::ProfileSet;

pub fn gpu_status(view: &crate::gpu_status::GpuStatusView) -> String {
    let engines = view
        .engine_utilization
        .iter()
        .map(|value| value.map_or_else(|| "null".to_owned(), |v| v.to_string()))
        .collect::<Vec<_>>()
        .join(",");
    let live_state = view
        .lifecycle
        .live_kmd_state
        .as_deref()
        .map_or_else(|| "null".to_owned(), quote);
    let lifecycle_steps = view
        .lifecycle
        .steps
        .iter()
        .map(|step| quote(step))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"command\":\"gpu_status\",\"ok\":true,\"adapter_id\":{},\"adapter_name\":{},\"driver_version\":{},\"reported_power_state_raw\":{},\"temperature_c\":{},\"gpu_util_percent\":{},\"memory_util_percent\":{},\"encode_util_percent\":{},\"decode_util_percent\":{},\"engine_utilization\":[{}],\"power_lifecycle\":{{\"source\":{},\"scenario\":{},\"steps\":[{}],\"live_kmd_state\":{}}},\"offline_models\":{}}}\n",
        view.adapter_id,
        quote(&view.adapter_name),
        view.driver_version.map_or_else(|| "null".to_owned(), |v| v.to_string()),
        view.reported_power_state_raw.map_or_else(|| "null".to_owned(), |v| v.to_string()),
        view.temperature_c.map_or_else(|| "null".to_owned(), |v| v.to_string()),
        view.gpu_util_percent.map_or_else(|| "null".to_owned(), |v| v.to_string()),
        view.memory_util_percent.map_or_else(|| "null".to_owned(), |v| v.to_string()),
        view.encode_util_percent.map_or_else(|| "null".to_owned(), |v| v.to_string()),
        view.decode_util_percent.map_or_else(|| "null".to_owned(), |v| v.to_string()),
        engines,
        quote(view.lifecycle.source),
        quote(&view.lifecycle.scenario),
        lifecycle_steps,
        live_state,
        offline_model_diagnostics(&view.offline_models),
    )
}

pub fn offline_model_command(
    command: &str,
    models: &crate::gpu_status::OfflineModelDiagnostics,
) -> String {
    let all = offline_model_diagnostics(models);
    let payload = match command {
        "policy" => format!(
            "{{\"source\":\"synthetic_offline_model\",\"architecture\":{},\"throttle_mask\":{},\"power_limit_mw\":{},\"ecc_state\":{},\"per_sku_verified\":false}}",
            quote(models.architecture), models.throttle_mask, number(models.policy_power_limit_mw), quote(models.ecc_state)
        ),
        "video" => format!(
            "{{\"source\":\"synthetic_offline_model\",\"architecture\":{},\"nvenc_count\":{},\"nvdec_count\":{},\"ofa_count\":{},\"nvenc_sessions_max\":{},\"unlock_parity\":{},\"per_sku_verified\":false}}",
            quote(models.architecture), models.nvenc_count, models.nvdec_count, models.ofa_count, models.nvenc_sessions_max, quote(models.unlock_parity)
        ),
        "memory" => format!(
            "{{\"source\":\"synthetic_offline_model\",\"architecture\":{},\"vram_bytes\":{},\"rebar_bar1_bytes\":{},\"fallback_bar1_bytes\":{},\"per_sku_verified\":false}}",
            quote(models.architecture), models.vram_bytes, models.rebar_bar1_bytes, models.fallback_bar1_bytes
        ),
        "bar-init" => format!(
            "{{\"source\":\"synthetic_offline_model\",\"architecture\":{},\"cold_boot_plan_step_count\":{},\"hardware_executed\":false}}",
            quote(models.architecture), models.bar_init_step_count
        ),
        _ => all,
    };
    format!(
        "{{\"command\":{},\"ok\":true,\"data\":{payload}}}\n",
        quote(command)
    )
}

pub(super) fn offline_model_diagnostics(
    models: &crate::gpu_status::OfflineModelDiagnostics,
) -> String {
    format!(
        "{{\"source\":\"synthetic_offline_model\",\"architecture\":{},\"per_sku_verified\":false,\"policy\":{{\"throttle_mask\":{},\"power_limit_mw\":{},\"ecc_state\":{}}},\"video\":{{\"nvenc_count\":{},\"nvdec_count\":{},\"ofa_count\":{},\"nvenc_sessions_max\":{},\"unlock_parity\":{}}},\"memory\":{{\"vram_bytes\":{},\"rebar_bar1_bytes\":{},\"fallback_bar1_bytes\":{}}},\"bar_init\":{{\"cold_boot_plan_step_count\":{},\"hardware_executed\":false}}}}",
        quote(models.architecture), models.throttle_mask, number(models.policy_power_limit_mw), quote(models.ecc_state),
        models.nvenc_count, models.nvdec_count, models.ofa_count, models.nvenc_sessions_max, quote(models.unlock_parity),
        models.vram_bytes, models.rebar_bar1_bytes, models.fallback_bar1_bytes, models.bar_init_step_count
    )
}

pub fn display_models(model: &crate::gpu_status::DisplayModelDiagnostics) -> String {
    let preferred = model.preferred_mode.map_or_else(
        || "null".to_owned(),
        |(width, height, refresh_hz)| {
            format!("{{\"width\":{width},\"height\":{height},\"refresh_hz\":{refresh_hz}}}")
        },
    );
    let dp = model.dp_link_candidate.map_or_else(
        || "null".to_owned(),
        |(rate, lanes)| format!("{{\"rate\":{},\"lanes\":{lanes}}}", quote(rate)),
    );
    format!(
        "{{\"command\":\"display\",\"action\":\"models\",\"ok\":true,\"source\":{},\"hardware_detected\":false,\"edid\":{{\"sample_valid\":{},\"mode_count\":{}}},\"mode_list\":{{\"count\":{},\"preferred\":{}}},\"child_model\":{{\"sample_plan_ops\":{},\"connected\":true}},\"vidpn_model\":{{\"single_path_supported\":{}}},\"dp_link_model\":{{\"sample_candidate\":{}}},\"head_readback\":{{\"known_hardware_values\":{}}}}}\n",
        quote(model.source), model.edid_valid, model.mode_count, model.mode_count, preferred,
        model.child_plan_ops, model.vidpn_single_path_supported, dp, model.head_readback_known
    )
}

pub fn taskmgr(
    model: &crate::gpu_status::TaskManagerDiagnostics,
    adapter_id: u32,
    telemetry: Telemetry,
    mock: bool,
) -> String {
    let nodes = model
        .node_names
        .iter()
        .enumerate()
        .map(|(ordinal, name)| {
            format!(
                "{{\"ordinal\":{ordinal},\"name\":{},\"within_driver_caps_count\":{},\"utilization_percent\":null,\"runtime_available\":false}}",
                quote(name),
                ordinal < model.advertised_node_count_model
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let perf = &model.perfdata;
    format!(
        "{{\"command\":\"taskmgr\",\"ok\":true,\"source\":{},\"hardware_detected\":false,\"driver_caps_node_count_model\":{},\"node_candidate_count\":{},\"segments\":[{{\"kind\":\"local_visible\",\"capacity_bytes\":{},\"used_bytes\":null,\"budget_bytes\":null}},{{\"kind\":\"local_invisible_model_region\",\"capacity_bytes\":{},\"used_bytes\":null,\"budget_bytes\":null}},{{\"kind\":\"shared_system_memory\",\"capacity_bytes\":{},\"used_bytes\":null,\"budget_bytes\":null}}],\"nodes\":[{}],\"perfdata\":{{\"memory_frequency_hz\":{},\"max_memory_frequency_hz\":{},\"max_memory_frequency_oc_hz\":{},\"memory_bandwidth_bytes\":{},\"pcie_bandwidth_bytes\":{},\"fan_rpm\":{},\"power_tenths_percent\":{},\"temperature_deci_c\":{},\"power_state_override\":null}},\"runtime_utilization_available\":false,\"adapter_telemetry\":{{\"adapter_id\":{},\"source\":{},\"readings\":{},\"gpu_util_is_per_engine_vidsch\":false,\"vram_usage_is_vidmm_segment_usage\":false}}}}\n",
        quote(model.source), model.advertised_node_count_model, model.node_names.len(),
        model.local_segment_capacity_bytes, model.local_invisible_capacity_bytes, model.shared_segment_capacity_bytes,
        nodes,
        perf.memory_frequency_hz.map_or_else(|| "null".to_owned(), |value| value.to_string()),
        perf.max_memory_frequency_hz.map_or_else(|| "null".to_owned(), |value| value.to_string()),
        perf.max_memory_frequency_oc_hz.map_or_else(|| "null".to_owned(), |value| value.to_string()),
        perf.memory_bandwidth_bytes.map_or_else(|| "null".to_owned(), |value| value.to_string()),
        perf.pcie_bandwidth_bytes.map_or_else(|| "null".to_owned(), |value| value.to_string()),
        number(perf.fan_rpm), number(perf.power_tenths_percent), number(perf.temperature_deci_c),
        adapter_id, quote(if mock { "mock_backend" } else { "backend_query" }), telemetry_object(telemetry)
    )
}

pub fn diagnostic_bundle(
    report: &crate::diagnostics::ScanoutReport,
    telemetry: &[(u32, Option<Telemetry>)],
    unlocks: &[(u32, Option<Vec<String>>)],
    topology: Option<&DisplayTopology>,
    profiles: &ProfileSet,
) -> String {
    let telemetry_json = telemetry
        .iter()
        .map(|(id, value)| {
            format!(
                "{{\"adapter_id\":{},\"readings\":{}}}",
                id,
                value.map_or_else(|| "null".to_owned(), telemetry_object)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let unlocks_json = unlocks
        .iter()
        .map(|(id, values)| {
            format!(
                "{{\"adapter_id\":{id},\"controls\":{}}}",
                values.as_deref().map_or_else(|| "null".to_owned(), strings)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let topology_json = topology.map_or_else(|| "null".to_owned(), topology_object);
    format!(
        "{{\"command\":\"diag\",\"ok\":true,\"schema_version\":2,\"adapters\":{},\"telemetry\":[{telemetry_json}],\"display_topology\":{topology_json},\"ccd_adapters\":{},\"unlocks\":[{unlocks_json}],\"profiles\":{{\"global\":{},\"applications\":{}}},\"errors\":{}}}\n",
        adapters(&report.adapters), scanout_adapters(report), settings(&profiles.global),
        apps(&profiles.applications), strings(&report.errors)
    )
}

pub(super) fn telemetry_object(t: Telemetry) -> String {
    format!("{{\"temp_c\":{},\"power_mw\":{},\"power_limit_mw\":{},\"fan_pct\":{},\"sm_clock_mhz\":{},\"mem_clock_mhz\":{},\"vram_used_mb\":{},\"vram_total_mb\":{},\"pstate\":{},\"gpu_util_pct\":{},\"mem_util_pct\":{},\"enc_util_pct\":{},\"dec_util_pct\":{},\"nvenc_sessions_max\":{}}}",number(t.temp_c),number(t.power_mw),number(t.power_limit_mw),number(t.fan_pct),number(t.sm_clock_mhz),number(t.mem_clock_mhz),number(t.vram_used_mb),number(t.vram_total_mb),number(t.pstate),number(t.gpu_util_pct),number(t.mem_util_pct),number(t.enc_util_pct),number(t.dec_util_pct),number(t.nvenc_sessions_max))
}

pub(super) fn topology_object(value: &DisplayTopology) -> String {
    let full = topology(value);
    full.trim()
        .strip_prefix("{\"command\":\"display\",\"ok\":true,\"topology\":")
        .and_then(|value| value.strip_suffix('}'))
        .unwrap_or("null")
        .to_owned()
}
