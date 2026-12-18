use super::encode::{number, quote};
use crate::backend::{AdapterInfo, Telemetry, TuningLimits, TuningState};

pub fn driver_health(assessment: &crate::driver_health::HealthAssessment) -> String {
    let body = assessment.to_json();
    let inner = body
        .strip_prefix('{')
        .and_then(|value| value.strip_suffix('}'))
        .unwrap_or(&body);
    format!("{{\"command\":\"driver\",\"action\":\"health\",\"ok\":true,{inner}}}\n")
}

pub fn driver_packages(
    packages: &[crate::driver_packages::DriverPackageRecord],
    source: &str,
) -> String {
    let items = packages
        .iter()
        .map(|package| {
            format!(
                "{{\"published_name\":{},\"provider\":{},\"driver_version\":{},\"signer\":{},\"is_loaded\":{},\"is_staged\":{},\"rank\":{},\"date\":{},\"rollback_backup_designated\":{}}}",
                quote(&package.published_name),
                quote(&package.provider),
                quote(&package.driver_version),
                package
                    .signer
                    .as_deref()
                    .map_or_else(|| "null".to_owned(), quote),
                package.is_loaded,
                package.is_staged,
                package
                    .rank
                    .map_or_else(|| "null".to_owned(), |rank| rank.to_string()),
                package
                    .date
                    .as_deref()
                    .map_or_else(|| "null".to_owned(), quote),
                package.rollback_backup_designated,
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"command\":\"driver\",\"action\":\"list\",\"ok\":true,\"source\":{},\"packages\":[{}]}}\n",
        quote(source),
        items
    )
}

pub fn driver_plan(
    action: &str,
    plan: &crate::driver_packages::DryRunPlan,
    health_source: &str,
) -> String {
    let argv = plan
        .argv
        .iter()
        .map(|argument| quote(argument))
        .collect::<Vec<_>>()
        .join(",");
    let explanation = plan
        .explanation
        .iter()
        .map(|line| quote(line))
        .collect::<Vec<_>>()
        .join(",");
    let blocked = plan
        .blocked_reasons
        .iter()
        .map(|line| quote(line))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"command\":\"driver\",\"action\":\"plan\",\"plan_action\":{},\"ok\":true,\"executed\":false,\"health_gate_source\":{},\"argv\":[{}],\"argv_text\":{},\"explanation\":[{}],\"requires_elevation\":{},\"blocked_reasons\":[{}]}}\n",
        quote(action),
        quote(health_source),
        argv,
        quote(&plan.argv_line()),
        explanation,
        plan.requires_elevation,
        blocked
    )
}

pub fn hud(model: &crate::hud::HudModel) -> String {
    let rows = model
        .rows
        .iter()
        .map(|row| {
            format!(
                "{{\"label\":{},\"value_text\":{},\"source\":{},\"available\":{}}}",
                quote(row.label),
                quote(&row.value_text),
                quote(row.source.label()),
                row.value_text != "N/A"
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"command\":\"hud\",\"action\":\"show\",\"ok\":true,\"source_banner\":{},\"stale\":{},\"rows\":[{}]}}\n",
        quote(&model.source_banner),
        model.stale,
        rows
    )
}

pub fn frame_stats(stats: &crate::frame_stats::FrameStats) -> String {
    let number =
        |value: Option<f64>| value.map_or_else(|| "null".to_owned(), |value| format!("{value:.3}"));
    format!(
        "{{\"command\":\"frame-stats\",\"ok\":true,\"semantic\":{},\"source\":\"synthetic_offline_model\",\"capture_performed\":false,\"samples\":{},\"duplicates_dropped\":{},\"stale_dropped\":{},\"gaps_noted\":{},\"segments\":{},\"fps\":{},\"one_pct_low\":{},\"jitter_ms\":{}}}\n",
        quote(stats.semantic),
        stats.samples,
        stats.duplicates_dropped,
        stats.stale_dropped,
        stats.gaps_noted,
        stats.segments,
        number(stats.fps),
        number(stats.one_pct_low),
        number(stats.jitter_ms)
    )
}

pub fn adapters(values: &[AdapterInfo]) -> String {
    let items = values.iter().map(|v| format!(
        "{{\"adapter_id\":{},\"name\":{},\"driver_version\":{},\"branch\":{},\"vram_total_mb\":{},\"vram_free_mb\":{},\"pci_location\":{},\"rebar_state\":{},\"tcc_mode_state\":{},\"power_state\":{},\"nvenc_sessions_max\":{},\"feature_mask\":{},\"wddm_caps_mask\":{},\"cuda_api_version\":{},\"p2p_caps_mask\":{},\"cuda_uva_range\":{}}}",
        v.adapter_id, quote(&v.name), v.driver_version, quote(&v.branch), number(v.vram_total_mb), number(v.vram_free_mb),
        v.pci_location.map_or_else(|| "null".to_owned(), |p| format!("{{\"domain\":{},\"bus\":{},\"device\":{}}}", p.domain,p.bus,p.device)),
        number(v.rebar_state), number(v.tcc_mode_state.map(u32::from)), number(v.power_state.map(u32::from)), number(v.nvenc_sessions_max), number(v.feature_mask), number(v.wddm_caps_mask), number(v.cuda_api_version), number(v.p2p_caps_mask),
        v.cuda_uva_range.map_or_else(|| "null".to_owned(), |range| {
            format!("{{\"va_start\":{},\"va_end\":{}}}", range.va_start, range.va_end)
        })
    )).collect::<Vec<_>>().join(",");
    format!("[{}]", items)
}

pub fn telemetry(adapter_id: u32, t: Telemetry) -> String {
    format!("{{\"command\":\"telemetry\",\"ok\":true,\"adapter_id\":{},\"telemetry\":{{\"temp_c\":{},\"power_mw\":{},\"power_limit_mw\":{},\"fan_pct\":{},\"sm_clock_mhz\":{},\"mem_clock_mhz\":{},\"vram_used_mb\":{},\"vram_total_mb\":{},\"pstate\":{},\"gpu_util_pct\":{},\"mem_util_pct\":{},\"enc_util_pct\":{},\"dec_util_pct\":{},\"nvenc_sessions_max\":{}}}}}\n",
        adapter_id, number(t.temp_c), number(t.power_mw), number(t.power_limit_mw), number(t.fan_pct), number(t.sm_clock_mhz), number(t.mem_clock_mhz), number(t.vram_used_mb), number(t.vram_total_mb), number(t.pstate), number(t.gpu_util_pct), number(t.mem_util_pct), number(t.enc_util_pct), number(t.dec_util_pct), number(t.nvenc_sessions_max))
}

pub fn telemetry_history(
    adapter_id: u32,
    history: &crate::telemetry_history::TelemetryHistory,
) -> String {
    format!(
        "{{\"command\":\"telemetry\",\"action\":\"history\",\"ok\":true,\"adapter_id\":{adapter_id},\"history\":{}}}\n",
        history.export_json()
    )
}

pub fn unlocks(adapter: &AdapterInfo, values: &[String]) -> String {
    let pci = adapter.pci_location.map_or_else(
        || "null".to_owned(),
        |p| {
            format!(
                "{{\"domain\":{},\"bus\":{},\"device\":{}}}",
                p.domain, p.bus, p.device
            )
        },
    );
    format!(
        "{{\"command\":\"unlocks\",\"ok\":true,\"adapter_id\":{},\"caps\":{{\"nvml_power_state\":{},\"feature_mask\":{},\"wddm_caps_mask\":{},\"cuda_api_version\":{},\"p2p_caps_mask\":{},\"nvenc_sessions_max\":{},\"rebar_state\":{},\"tcc_mode_state\":{},\"pci_location\":{}}},\"controls\":[{}]}}\n",
        adapter.adapter_id,
        number(adapter.power_state.map(u32::from)), number(adapter.feature_mask), number(adapter.wddm_caps_mask), number(adapter.cuda_api_version), number(adapter.p2p_caps_mask), number(adapter.nvenc_sessions_max), number(adapter.rebar_state), number(adapter.tcc_mode_state.map(u32::from)), pci,
        values.iter().map(|v| quote(v)).collect::<Vec<_>>().join(",")
    )
}

pub fn tuning(state: Option<TuningState>, limits: Option<TuningLimits>, message: &str) -> String {
    let state = state.map_or_else(
        || "null".to_owned(),
        |s| {
            format!(
                "{{\"power_limit_mw\":{},\"fan_pct\":{},\"sm_clock_mhz\":{},\"mem_clock_mhz\":{}}}",
                s.power_limit_mw, s.fan_pct, s.sm_clock_mhz, s.mem_clock_mhz
            )
        },
    );
    let limits = limits.map_or_else(||"null".to_owned(),|v|format!("{{\"min_power_mw\":{},\"max_power_mw\":{},\"max_fan_pct\":{},\"max_sm_clock_mhz\":{},\"max_mem_clock_mhz\":{}}}",v.min_power_mw,v.max_power_mw,v.max_fan_pct,v.max_sm_clock_mhz,v.max_mem_clock_mhz));
    format!("{{\"command\":\"tuning\",\"ok\":true,\"writes_enabled\":false,\"state\":{},\"limits\":{},\"message\":{}}}\n",state,limits,quote(message))
}
