//! Minimal dependency-free JSON encoding helpers for CLI responses.

use crate::backend::{AdapterInfo, Telemetry, TuningLimits, TuningState};
use crate::display::{DisplayTopology, PixelFormat};
use crate::profiles::{ProfileSet, SETTING_SCHEMA};
use std::collections::BTreeMap;

pub fn quote(value: &str) -> String {
    let mut output = String::with_capacity(value.len() + 2);
    output.push('"');
    for ch in value.chars() {
        match ch {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            c if c < ' ' => output.push_str(&format!("\\u{:04x}", c as u32)),
            c => output.push(c),
        }
    }
    output.push('"');
    output
}

pub fn command_result(command: &str, output: &str) -> String {
    let lines = output.lines().map(quote).collect::<Vec<_>>().join(",");
    format!(
        "{{\"command\":{},\"output\":{},\"lines\":[{}]}}\n",
        quote(command),
        quote(output),
        lines
    )
}

pub fn vm_evidence(
    report: &nv_win_core::gpu::vm_evidence::VmEvidenceReport,
    kd: Option<&nv_win_core::gpu::vm_evidence::KdLogSummary>,
) -> String {
    use nv_win_core::gpu::vm_evidence::Verdict;
    let verdict = |value| match value {
        Verdict::Pass => "PASS",
        Verdict::Warn => "WARN",
        Verdict::Fail => "FAIL",
    };
    let number = |value: Option<u32>| value.map_or_else(|| "null".to_owned(), |n| n.to_string());
    let gates = report
        .gates
        .iter()
        .map(|gate| {
            format!(
                "{{\"gate\":{},\"verdict\":{}}}",
                gate.gate,
                quote(verdict(gate.verdict))
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let tags = report
        .tags
        .iter()
        .take(report.tag_len)
        .map(|tag| format!("{{\"tag\":{},\"count\":{}}}", quote(tag.name()), tag.count))
        .collect::<Vec<_>>()
        .join(",");
    let ddi_tags = report
        .ddi_tags
        .iter()
        .take(report.ddi_tag_len)
        .map(|tag| {
            format!(
                "{{\"tag\":{},\"count\":{},\"max_identical_args\":{},\"last_fields\":[{}]}}",
                quote(tag.name()),
                tag.count,
                tag.max_identical_run,
                tag.last_fields
                    .iter()
                    .map(|v| number(*v))
                    .collect::<Vec<_>>()
                    .join(",")
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let uncompleted_ddi_tags = report
        .ddi_tags
        .iter()
        .take(report.ddi_tag_len)
        .filter(|tag| {
            tag.count > 1
                && matches!(
                    tag.name(),
                    "SetVis"
                        | "SetVisN"
                        | "FlipVis"
                        | "SetSrcMpo"
                        | "CommitVP"
                        | "SetTimng"
                        | "DdiSubmit"
                        | "DdiPres0"
                        | "PresFl"
                )
        })
        .map(|tag| {
            format!(
                "{{\"ddi_tag\":{},\"calls_or_rows\":{}}}",
                quote(tag.name()),
                tag.count
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    const DDI_COUNTER_NAMES: [&str; 10] = [
        "BuildPagingBuffer",
        "SubmitCommand",
        "CreateDevice",
        "CreateContext",
        "QueryChildStatus",
        "EnumVidPnCofuncModality",
        "InterruptRoutine",
        "DpcRoutine",
        "CreateAllocation",
        "QueryEngineStatus",
    ];
    let ddi_counter_sample = DDI_COUNTER_NAMES
        .iter()
        .enumerate()
        .map(|(index, name)| {
            format!(
                "{{\"ddi\":{},\"count\":{}}}",
                quote(name),
                number(report.ddi_counter_values.get(index).copied().flatten())
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let kd_json = kd.map_or_else(|| "null".to_owned(), |summary| {
        let ddies = summary.ddies.iter().map(|item| format!("{{\"ddi\":{},\"lines\":{}}}", quote(item.name), item.count)).collect::<Vec<_>>().join(",");
        format!("{{\"ddies\":[{}],\"timed_lines\":{},\"first_time_ms\":{},\"last_time_ms\":{},\"max_gap_ms\":{}}}",
            ddies, summary.timed_lines, summary.first_time_ms.map_or_else(|| "null".to_owned(), |v| v.to_string()),
            summary.last_time_ms.map_or_else(|| "null".to_owned(), |v| v.to_string()), summary.max_gap_ms.map_or_else(|| "null".to_owned(), |v| v.to_string()))
    });
    let diagnostic_tags = report
        .diagnostic_tags
        .iter()
        .filter(|tag| tag.len != 0)
        .map(|tag| {
            let fields = tag
                .last_fields
                .iter()
                .map(|value| number(*value))
                .collect::<Vec<_>>()
                .join(",");
            format!(
                "{{\"tag\":{},\"count\":{},\"last_fields\":[{}]}}",
                quote(tag.name()),
                tag.count,
                fields
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let mut ranked = report.tags.iter().take(report.tag_len).collect::<Vec<_>>();
    ranked.sort_by_key(|tag| core::cmp::Reverse(tag.count));
    let top_spammers = ranked
        .iter()
        .take(5)
        .map(|tag| format!("{{\"tag\":{},\"count\":{}}}", quote(tag.name()), tag.count))
        .collect::<Vec<_>>()
        .join(",");
    let has = |name: &str| {
        report
            .tags
            .iter()
            .take(report.tag_len)
            .any(|tag| tag.name() == name)
    };
    let mut missing = Vec::new();
    if report.gate_reached.is_some_and(|gate| gate >= 1) {
        for name in ["EvoRoot", "EvoCaps", "EvoSup", "EvoHot"] {
            if !has(name) {
                missing.push(quote(name));
            }
        }
    }
    if report.gate_reached.is_some_and(|gate| gate >= 2) && !has("EvoAlloc") {
        missing.push(quote("EvoAlloc"));
    }
    if report.gate_reached.is_some_and(|gate| gate >= 3) && !has("EvoKick") {
        missing.push(quote("EvoKick"));
    }
    if report.gate_reached.is_some_and(|gate| gate >= 4) && !has("EvoNotify") {
        missing.push(quote("EvoNotify (completion not proven)"));
    }
    let has_present = ["DdiPres0", "DdiPres1", "DdiPres2", "DdiPres3"]
        .iter()
        .any(|name| has(name));
    if report.gate_reached.is_some_and(|gate| gate >= 5) && !has_present {
        missing.push(quote("DdiPres (no Present record)"));
    }
    let repeated = report
        .tags
        .iter()
        .take(report.tag_len)
        .filter(|tag| tag.count > 1)
        .map(|tag| format!("{{\"tag\":{},\"count\":{}}}", quote(tag.name()), tag.count))
        .collect::<Vec<_>>()
        .join(",");
    let status_anomalies = if report.nonzero_status_records == 0 {
        String::new()
    } else {
        quote(&format!(
            "{} nonzero status field(s); status-domain decode is not implied",
            report.nonzero_status_records
        ))
    };
    let mut anomalies = Vec::new();
    if !status_anomalies.is_empty() {
        anomalies.push(status_anomalies);
    }
    if report.malformed_records > 0 {
        anomalies.push(quote(&format!(
            "{} malformed/partial line(s)",
            report.malformed_records
        )));
    }
    if report.wraparound_suspected {
        anomalies.push(quote(
            "ring may be saturated or begin mid-record; wrap is not directly observable",
        ));
    }
    let displays = report.displays.iter().take(report.display_len).map(|display| format!(
        "{{\"display_id\":{},\"sor_index\":{},\"connector_type\":{},\"or_type\":{},\"protocol\":{},\"dfp_flags\":{},\"dfp_link_state_bits\":{},\"uhbr_supported\":{},\"link_lanes\":{},\"link_bandwidth\":{},\"fec_enabled\":{},\"last_status\":{}}}",
        display.display_id, number(display.sor_index), number(display.connector_type), number(display.or_type), number(display.protocol),
        number(display.dfp_flags), number(display.dfp_link_state_bits), number(display.uhbr_supported), number(display.link_lanes), number(display.link_bandwidth),
        number(display.fec_enabled), number(display.last_status)
    )).collect::<Vec<_>>().join(",");
    let sample_json = |records: u32, fields: [Option<u32>; 4]| {
        format!(
            "{{\"records\":{},\"last\":[{}]}}",
            records,
            fields
                .iter()
                .map(|value| number(*value))
                .collect::<Vec<_>>()
                .join(",")
        )
    };
    let counters = &report.display_counters;
    let display_counters = format!(
        "{{\"full_wddm_mode\":{},\"kd_vsync_timer_expectation\":{},\"scan_c\":{},\"qcf_c\":{},\"pres_hwq\":{},\"setvis_c\":{},\"setvis_d\":{},\"setvis_e\":{},\"setvis_i\":{}}}",
        report.full_wddm_mode,
        quote(if report.full_wddm_mode { "expected_absent" } else { "mode_dependent" }),
        sample_json(counters.scan_c_records, counters.scan_c),
        sample_json(counters.qcf_c_records, counters.qcf_c),
        sample_json(counters.pres_hwq_records, counters.pres_hwq_last),
        sample_json(counters.setvis_c_records, counters.setvis_c),
        sample_json(counters.setvis_d_records, counters.setvis_d),
        sample_json(counters.setvis_e_records, counters.setvis_e),
        sample_json(counters.setvis_i_records, counters.setvis_i),
    );
    format!("{{\"command\":\"vm-evidence\",\"ok\":true,\"verdict\":{},\"start_device_seen\":{},\"boot0\":{},\"boot42\":{},\"chip_id\":{},\"arch_family\":{},\"gate_reached\":{},\"window_mask\":{},\"head_count\":{},\"display_channel_count\":{},\"allocation\":{{\"core_stage_mask\":{},\"window_pb_mask\":{},\"window_channel_mask\":{},\"window_control_mask\":{}}},\"active\":{{\"status\":{},\"display_id\":{},\"sor_raw\":{}}},\"supported\":{{\"status\":{},\"mask\":{}}},\"hotplug\":{{\"status\":{},\"connected_mask\":{}}},\"kick\":{{\"records\":{},\"last_stage\":{},\"put_low\":{},\"get_low\":{},\"result_low\":{}}},\"interlock\":{{\"records\":{},\"last_decision\":{}}},\"displays\":[{}],\"diagnostic_tags\":[{}],\"ddi_tags\":[{}],\"ddi_counter_sample\":[{}],\"display_counters\":{},\"hang_signature\":{{\"max_identical_tag\":{},\"max_identical_run\":{},\"max_identical_args\":[{}],\"control_interrupt_enable_calls\":{},\"vsync_events\":{},\"dma_completion_records\":{},\"completion_missing\":{{\"control_interrupt_enable\":{},\"vsync_event\":{},\"dma_completion\":{}}},\"repeated_ddi_without_completion\":{},\"uncompleted_ddi_tags\":[{}],\"latest_visibility_total\":{},\"latest_visibility_true\":{},\"estimated_lost_visibility_records\":{}}},\"kd_log\":{},\"gates\":[{}],\"ring\":{{\"total_records\":{},\"parsed_records\":{},\"malformed_records\":{},\"saturated\":{},\"wraparound_suspected\":{},\"tag_overflow\":{}}},\"nonzero_status_records\":{},\"missing_expected\":[{}],\"repeated_tags\":[{}],\"top_spammers\":[{}],\"anomalies\":[{}],\"tags\":[{}]}}\n",
        quote(verdict(report.overall)), report.start_device_seen, number(report.boot0), number(report.boot42), number(report.chip_id), number(report.arch_family),
        number(report.gate_reached), number(report.window_mask), number(report.head_count), number(report.display_channel_count),
        report.alloc_core_mask, report.alloc_window_pb_mask, report.alloc_window_channel_mask, report.alloc_window_ctrl_mask,
        number(report.active_status), number(report.active_display_id), number(report.active_sor_raw),
        number(report.supported_status), number(report.supported_mask), number(report.hotplug_status), number(report.hotplug_mask),
        report.kick_records, number(report.last_kick_stage), number(report.last_kick_put_low), number(report.last_kick_get_low), number(report.last_kick_result_low),
        report.interlock_records, number(report.last_interlock_decision), displays, diagnostic_tags, ddi_tags, ddi_counter_sample, display_counters,
        quote(report.max_identical_ddi_tag_name()),
        report.max_identical_ddi_run, report.max_identical_ddi_args.iter().map(|v| number(*v)).collect::<Vec<_>>().join(","),
        report.control_interrupt_enable_calls, report.vsync_event_records, report.dma_completion_records,
        report.control_interrupt_enable_calls == 0, report.vsync_event_records == 0 && !report.full_wddm_mode, report.dma_completion_records == 0,
        report.hang_signature, uncompleted_ddi_tags, number(report.latest_visibility_total), number(report.latest_visibility_true), number(report.estimated_lost_visibility_records), kd_json,
        gates, report.total_records, report.parsed_records,
        report.malformed_records, report.ring_saturated, report.wraparound_suspected, report.tag_overflow, report.nonzero_status_records,
        missing.join(","), repeated, top_spammers, anomalies.join(","), tags)
}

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
    let number = |value: Option<f64>| {
        value.map_or_else(|| "null".to_owned(), |value| format!("{value:.3}"))
    };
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

pub fn topology(topology: &DisplayTopology) -> String {
    let sources = topology.sources.iter().map(|s| format!("{{\"source_id\":{},\"target_id\":{},\"name\":{},\"active\":{},\"width\":{},\"height\":{},\"refresh_num\":{},\"refresh_den\":{},\"format\":{},\"hdr_enabled\":{},\"vrr_enabled\":{},\"advanced_color_supported\":{},\"advanced_color_enabled\":{},\"wide_color_enforced\":{},\"bits_per_color_channel\":{}}}",
        s.source_id,s.target_id,quote(&s.name),s.active,s.mode.width,s.mode.height,s.mode.refresh_num,s.mode.refresh_den,quote(match s.mode.format {PixelFormat::Rgb8=>"Rgb8",PixelFormat::Rgb10=>"Rgb10",PixelFormat::ScRgb16Float=>"ScRgb16Float",PixelFormat::Other(_)=>"Other"}),s.hdr_enabled,s.vrr_enabled,bool_opt(s.advanced_color_supported),bool_opt(s.advanced_color_enabled),bool_opt(s.wide_color_enforced),number(s.bits_per_color_channel))).collect::<Vec<_>>().join(",");
    let target_ids = topology
        .sources
        .iter()
        .map(|s| s.target_id)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let paths = topology
        .sources
        .iter()
        .map(|s| {
            format!(
                "{{\"source_id\":{},\"target_id\":{},\"active\":{}}}",
                s.source_id, s.target_id, s.active
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("{{\"command\":\"display\",\"ok\":true,\"topology\":{{\"sources\":[{}],\"targets\":[{}],\"paths\":[{}]}}}}\n",sources,target_ids,paths)
}

pub fn display_apply(
    plan: crate::display::DisplayModePlan,
    confirmed: bool,
    mock: bool,
    message: &str,
) -> String {
    format!("{{\"command\":\"display\",\"ok\":true,\"action\":\"apply\",\"confirmed\":{},\"mock\":{},\"writes_enabled\":{},\"mode_plan\":{{\"width\":{},\"height\":{},\"refresh_num\":{},\"refresh_den\":{},\"hdr10\":{},\"wide_color\":{},\"vrr\":{}}},\"message\":{}}}\n",confirmed,mock,confirmed,plan.mode.width,plan.mode.height,plan.mode.refresh_num,plan.mode.refresh_den,plan.hdr10,plan.wide_color,plan.vrr,quote(message))
}

pub fn hlk_preflight(
    rows: &[crate::hlk_preflight::PreflightRow],
    playlist: &str,
    summary: &str,
) -> String {
    let items = rows
        .iter()
        .map(|row| {
            format!(
                "{{\"category\":{},\"state\":{},\"state_label\":{},\"evidence_label\":{}}}",
                quote(row.category),
                quote(row.state.json_label()),
                quote(row.state.label()),
                quote(&row.evidence_label)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"command\":\"hlk\",\"action\":\"preflight\",\"ok\":true,\"playlist\":{},\"summary\":{},\"rows\":[{}]}}\n",
        quote(playlist),
        quote(summary),
        items
    )
}

pub fn profile_picker(rows: &[crate::app_picker::PickerRow], source: &str) -> String {
    let items = rows
        .iter()
        .map(|row| {
            format!(
                "{{\"pid\":{},\"app_key\":{},\"display_name\":{},\"already_attached\":{}}}",
                row.pid,
                quote(&row.app_key),
                quote(&row.display_name),
                row.already_attached
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"command\":\"profiles\",\"action\":\"pick\",\"ok\":true,\"source\":{},\"rows\":[{}]}}\n",
        quote(source),
        items
    )
}

pub fn profiles(profile: &ProfileSet, action: &str, other: Option<&ProfileSet>) -> String {
    let schema = if action == "schema" {
        format!(
            "[{}]",
            SETTING_SCHEMA
                .iter()
                .map(|(key, rules)| format!(
                    "{{\"key\":{},\"rules\":{}}}",
                    quote(key),
                    quote(rules)
                ))
                .collect::<Vec<_>>()
                .join(",")
        )
    } else {
        "[]".to_owned()
    };
    let diffs = other.map_or_else(
        || "[]".to_owned(),
        |other| profile_diff_json(other, profile),
    );
    format!("{{\"command\":\"profiles\",\"ok\":true,\"action\":{},\"global\":{},\"applications\":{},\"schema\":{},\"diffs\":{}}}\n", quote(action), settings(&profile.global), apps(&profile.applications), schema, diffs)
}

pub fn effective_profile(
    app: &str,
    values: &BTreeMap<String, crate::profiles::ResolvedSetting>,
) -> String {
    let entries = values
        .iter()
        .map(|(key, setting)| {
            format!(
                "{}:{{\"value\":{},\"origin\":{}}}",
                quote(key),
                quote(&setting.value),
                quote(match setting.origin {
                    crate::profiles::SettingOrigin::Global => "global",
                    crate::profiles::SettingOrigin::Application => "application_override",
                })
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("{{\"command\":\"profiles\",\"ok\":true,\"action\":\"effective\",\"application\":{},\"settings\":{{{}}}}}\n",quote(app),entries)
}

pub fn profile_apps(applications: &[&str]) -> String {
    format!(
        "{{\"command\":\"profiles\",\"ok\":true,\"action\":\"list-apps\",\"applications\":[{}]}}\n",
        applications
            .iter()
            .map(|app| quote(app))
            .collect::<Vec<_>>()
            .join(",")
    )
}

fn strings(values: &[String]) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|value| quote(value))
            .collect::<Vec<_>>()
            .join(",")
    )
}

fn scanout_adapters(report: &crate::diagnostics::ScanoutReport) -> String {
    let Some(adapters) = &report.paths else {
        return "null".to_owned();
    };
    let groups = adapters.iter().map(|(luid, paths)| {
        let active = paths.iter().filter(|path| path.active()).count();
        let paths_json = paths.iter().map(|path| format!(
            "{{\"source_luid\":{},\"target_luid\":{},\"source_id\":{},\"target_id\":{},\"active\":{},\"target_available\":{},\"path_flags\":{},\"source_status_flags\":{},\"target_status_flags\":{},\"monitor_name\":{}}}",
            quote(&format!("{:#018x}", path.source_luid)), quote(&format!("{:#018x}", path.target_luid)),
            path.source_id, path.target_id, path.active(), path.target_available,
            path.flags, path.source_status_flags, path.target_status_flags,
            path.monitor_name.as_deref().map_or_else(|| "null".to_owned(), quote)
        )).collect::<Vec<_>>().join(",");
        format!(
            "{{\"adapter_luid\":{},\"active_path_count\":{active},\"inactive_path_count\":{},\"paths\":[{paths_json}]}}",
            quote(&format!("{luid:#018x}")), paths.len() - active
        )
    }).collect::<Vec<_>>().join(",");
    format!("[{groups}]")
}

pub fn scanout_status(report: &crate::diagnostics::ScanoutReport) -> String {
    format!(
        "{{\"command\":\"display\",\"action\":\"scanout-status\",\"ok\":true,\"adapters\":{},\"ccd_adapters\":{},\"errors\":{}}}\n",
        adapters(&report.adapters), scanout_adapters(report), strings(&report.errors)
    )
}

pub fn display_status(report: &crate::diagnostics::DisplayStatusReport) -> String {
    let paths = report
        .scanout
        .paths
        .as_ref()
        .into_iter()
        .flat_map(|adapters| adapters.iter())
        .flat_map(|(luid, paths)| paths.iter().map(move |path| (*luid, path)))
        .map(|(luid, path)| {
            format!(
                "{{\"target_luid\":{},\"source_luid\":{},\"source_id\":{},\"target_id\":{},\"active\":{},\"target_available\":{},\"monitor_name\":{},\"path_flags\":{},\"source_status_flags\":{},\"target_status_flags\":{}}}",
                quote(&format!("{luid:#018x}")),
                quote(&format!("{:#018x}", path.source_luid)),
                path.source_id,
                path.target_id,
                path.active(),
                path.target_available,
                path.monitor_name.as_deref().map_or_else(|| "null".to_owned(), quote),
                path.flags,
                path.source_status_flags,
                path.target_status_flags,
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let modes = report
        .active_modes
        .iter()
        .map(|source| {
            format!(
                "{{\"source_id\":{},\"target_id\":{},\"name\":{},\"width\":{},\"height\":{},\"refresh_num\":{},\"refresh_den\":{},\"pixel_format\":{}}}",
                source.source_id,
                source.target_id,
                quote(&source.name),
                source.mode.width,
                source.mode.height,
                source.mode.refresh_num,
                source.mode.refresh_den,
                quote(match source.mode.format {
                    PixelFormat::Rgb8 => "Rgb8",
                    PixelFormat::Rgb10 => "Rgb10",
                    PixelFormat::ScRgb16Float => "ScRgb16Float",
                    PixelFormat::Other(_) => "unknown",
                }),
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let edid = report.edid.as_ref().map_or_else(
        || "null".to_owned(),
        |edid| {
            let preferred = edid.preferred_mode.map_or_else(
                || "null".to_owned(),
                |mode| format!(
                    "{{\"width\":{},\"height\":{},\"refresh_hz\":{},\"pixel_format\":\"unknown\"}}",
                    mode.width,
                    mode.height,
                    mode.refresh_num / mode.refresh_den.max(1),
                ),
            );
            format!(
                "{{\"source\":{},\"manufacturer\":{},\"monitor_name\":{},\"product_code\":{},\"serial\":{},\"extension_count\":{},\"base_mode_count\":{},\"preferred_mode\":{}}}",
                quote(edid.source),
                edid.manufacturer.as_deref().map_or_else(|| "null".to_owned(), quote),
                edid.monitor_name.as_deref().map_or_else(|| "null".to_owned(), quote),
                edid.product_code.map_or_else(|| "null".to_owned(), |v| v.to_string()),
                edid.serial.map_or_else(|| "null".to_owned(), |v| v.to_string()),
                edid.extension_count.map_or_else(|| "null".to_owned(), |v| v.to_string()),
                edid.base_mode_count.map_or_else(|| "null".to_owned(), |v| v.to_string()),
                preferred,
            )
        },
    );
    let evidence = report.evidence.as_ref();
    let display_id = evidence.and_then(|evidence| evidence.active_display_id);
    let head_evidence = evidence.and_then(|evidence| {
        evidence
            .heads
            .iter()
            .take(evidence.head_len)
            .filter(|head| head.display_id == display_id)
            .max_by_key(|head| head.phase.unwrap_or(0))
    });
    let tag_count = |name: &str| {
        evidence.and_then(|evidence| {
            evidence
                .tags
                .iter()
                .take(evidence.tag_len)
                .find(|tag| tag.name() == name)
                .map(|tag| tag.count)
        })
    };
    let klog_edid = evidence.map_or_else(
        || "null".to_owned(),
        |evidence| {
            format!(
                "{{\"probe_records\":{},\"probe_bit\":{},\"transport_status\":{},\"rm_status\":{},\"reported_bytes\":{},\"validation_records\":{},\"checksum_valid\":{},\"checksum_sum\":{}}}",
                evidence.edid.probe_records,
                number(evidence.edid.probe_bit),
                number(evidence.edid.transport_status),
                number(evidence.edid.rm_status),
                number(evidence.edid.reported_bytes),
                evidence.edid.validation_records,
                evidence.edid.checksum_valid.map_or_else(|| "null".to_owned(), |v| v.to_string()),
                number(evidence.edid.checksum_sum),
            )
        },
    );
    let error_values = report.scanout.errors.clone();
    format!(
        "{{\"command\":\"display\",\"action\":\"status\",\"ok\":true,\"source\":\"read_only_ccd_and_optional_klog\",\"expected_display_id\":{},\"kmd_active_display_id\":{},\"scanout_gate_reached\":{},\"state_machine_phase\":null,\"monitor_paths\":[{}],\"active_modes\":[{}],\"edid_file_summary\":{},\"edid_klog_summary\":{},\"link\":{{\"bandwidth_code\":{},\"lane_count\":null,\"trained_state\":null}},\"vblank\":{{\"counter\":{},\"last_hardware_timestamp\":null}},\"flip_tokens\":{{\"issued\":null,\"retired\":null}},\"hang_counters\":{{\"app_hang\":null,\"tdr_reset_records\":{},\"tdr_plan_records\":{}}},\"klog_health\":{{\"parsed_records\":{},\"malformed_records\":{},\"ring_saturated\":{},\"wraparound_suspected\":{}}},\"edid_error\":{},\"errors\":{}}}\n",
        report.expected_display_id,
        number(display_id),
        evidence.and_then(|evidence| evidence.gate_reached).map_or_else(|| "null".to_owned(), |gate| gate.to_string()),
        paths,
        modes,
        edid,
        klog_edid,
        number(head_evidence.and_then(|head| head.link_bandwidth)),
        number(head_evidence.and_then(|head| head.vblank_counter)),
        tag_count("TdrRst").map_or_else(|| "null".to_owned(), |v| v.to_string()),
        tag_count("TdrPlan").map_or_else(|| "null".to_owned(), |v| v.to_string()),
        evidence.map_or_else(|| "null".to_owned(), |evidence| evidence.parsed_records.to_string()),
        evidence.map_or_else(|| "null".to_owned(), |evidence| evidence.malformed_records.to_string()),
        evidence.map_or_else(|| "null".to_owned(), |evidence| evidence.ring_saturated.to_string()),
        evidence.map_or_else(|| "null".to_owned(), |evidence| evidence.wraparound_suspected.to_string()),
        report.edid_error.as_deref().map_or_else(|| "null".to_owned(), quote),
        strings(&error_values),
    )
}

pub fn display_mpo_check(
    plan: crate::display::DisplayModePlan,
    validation: &crate::display::MpoDiagnostic,
) -> String {
    let format = match plan.mode.format {
        crate::display::PixelFormat::Rgb8 => "Rgb8",
        crate::display::PixelFormat::Rgb10 => "Rgb10",
        crate::display::PixelFormat::ScRgb16Float => "ScRgb16Float",
        crate::display::PixelFormat::Other(_) => "Other",
    };
    format!(
        "{{\"command\":\"display\",\"action\":\"check\",\"ok\":true,\"writes_enabled\":false,\"mode_plan\":{{\"width\":{},\"height\":{},\"refresh_hz\":{},\"refresh_num\":{},\"refresh_den\":{},\"format\":{},\"hdr10\":{},\"wide_color\":{},\"vrr\":{}}},\"mpo_validation\":{{\"supported\":{},\"requested_planes\":{},\"aggregate_bits_per_second\":{},\"frame_time_us\":{},\"capability_source\":{},\"error\":{}}}}}\n",
        plan.mode.width,
        plan.mode.height,
        plan.mode.refresh_num / plan.mode.refresh_den.max(1),
        plan.mode.refresh_num,
        plan.mode.refresh_den,
        quote(format),
        plan.hdr10,
        plan.wide_color,
        plan.vrr,
        validation.supported,
        validation.requested_planes,
        validation.aggregate_bits_per_second.map_or_else(|| "null".to_owned(), |v| v.to_string()),
        validation.frame_time_us.map_or_else(|| "null".to_owned(), |v| v.to_string()),
        quote(validation.capability_source),
        validation.error.as_deref().map_or_else(|| "null".to_owned(), quote),
    )
}

fn optional_byte_array(bytes: &Option<Vec<u8>>) -> String {
    bytes.as_ref().map_or_else(
        || "null".to_owned(),
        |bytes| {
            format!(
                "[{}]",
                bytes
                    .iter()
                    .map(u8::to_string)
                    .collect::<Vec<_>>()
                    .join(",")
            )
        },
    )
}

pub fn display_audio(summary: &crate::display::DisplayAudioSummary) -> String {
    format!(
        "{{\"command\":\"display\",\"action\":\"audio\",\"ok\":true,\"source\":{},\"cea_revision\":{},\"vic\":{},\"sad_count\":{},\"avi_infoframe\":{},\"audio_infoframe\":{},\"eld\":{{\"version\":{},\"length\":{},\"sad_count\":{},\"speaker_bitmap24\":{},\"monitor_name_length\":{}}}}}\n",
        quote(summary.source),
        summary.cea_revision.map_or_else(|| "null".to_owned(), |v| v.to_string()),
        summary.vic.map_or_else(|| "null".to_owned(), |v| v.to_string()),
        summary.sad_count,
        optional_byte_array(&summary.avi_infoframe),
        optional_byte_array(&summary.audio_infoframe),
        summary.eld.version,
        summary.eld.len,
        summary.eld.sad_count,
        summary.eld.speaker_bitmap24,
        summary.eld.name_len,
    )
}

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

fn offline_model_diagnostics(models: &crate::gpu_status::OfflineModelDiagnostics) -> String {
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

fn telemetry_object(t: Telemetry) -> String {
    format!("{{\"temp_c\":{},\"power_mw\":{},\"power_limit_mw\":{},\"fan_pct\":{},\"sm_clock_mhz\":{},\"mem_clock_mhz\":{},\"vram_used_mb\":{},\"vram_total_mb\":{},\"pstate\":{},\"gpu_util_pct\":{},\"mem_util_pct\":{},\"enc_util_pct\":{},\"dec_util_pct\":{},\"nvenc_sessions_max\":{}}}",number(t.temp_c),number(t.power_mw),number(t.power_limit_mw),number(t.fan_pct),number(t.sm_clock_mhz),number(t.mem_clock_mhz),number(t.vram_used_mb),number(t.vram_total_mb),number(t.pstate),number(t.gpu_util_pct),number(t.mem_util_pct),number(t.enc_util_pct),number(t.dec_util_pct),number(t.nvenc_sessions_max))
}

fn topology_object(value: &DisplayTopology) -> String {
    let full = topology(value);
    full.trim()
        .strip_prefix("{\"command\":\"display\",\"ok\":true,\"topology\":")
        .and_then(|value| value.strip_suffix('}'))
        .unwrap_or("null")
        .to_owned()
}

fn profile_diff_json(before: &ProfileSet, after: &ProfileSet) -> String {
    let mut entries = Vec::new();
    diff_scope(&mut entries, "global", &before.global, &after.global);
    let applications = before
        .applications
        .keys()
        .chain(after.applications.keys())
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    for exe in applications {
        let empty = BTreeMap::new();
        diff_scope(
            &mut entries,
            &exe,
            before.applications.get(&exe).unwrap_or(&empty),
            after.applications.get(&exe).unwrap_or(&empty),
        );
    }
    format!("[{}]", entries.join(","))
}

fn diff_scope(
    entries: &mut Vec<String>,
    scope: &str,
    before: &BTreeMap<String, String>,
    after: &BTreeMap<String, String>,
) {
    let keys = before
        .keys()
        .chain(after.keys())
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    for key in keys {
        if before.get(&key) != after.get(&key) {
            let prior = before
                .get(&key)
                .map_or_else(|| "null".to_owned(), |v| quote(v));
            let next = after
                .get(&key)
                .map_or_else(|| "null".to_owned(), |v| quote(v));
            entries.push(format!(
                "{{\"scope\":{},\"key\":{},\"before\":{},\"after\":{}}}",
                quote(scope),
                quote(&key),
                prior,
                next
            ));
        }
    }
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

fn number(value: Option<u32>) -> String {
    value.map_or_else(|| "null".to_owned(), |v| v.to_string())
}
fn bool_opt(value: Option<bool>) -> String {
    value.map_or_else(|| "null".to_owned(), |v| v.to_string())
}
fn settings(values: &BTreeMap<String, String>) -> String {
    format!(
        "{{{}}}",
        values
            .iter()
            .map(|(k, v)| format!("{}:{}", quote(k), quote(v)))
            .collect::<Vec<_>>()
            .join(",")
    )
}
fn apps(values: &BTreeMap<String, BTreeMap<String, String>>) -> String {
    format!(
        "{{{}}}",
        values
            .iter()
            .map(|(k, v)| format!("{}:{}", quote(k), settings(v)))
            .collect::<Vec<_>>()
            .join(",")
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{GpuControlBackend, MockBackend};

    #[test]
    fn unavailable_cuda_uva_range_is_null() {
        let mut values = MockBackend::default().enumerate_adapters().unwrap();
        values[0].cuda_uva_range = None;
        assert!(adapters(&values).contains("\"cuda_uva_range\":null"));
    }

    #[test]
    fn quotes_json_control_characters() {
        assert_eq!(quote("a\"\\\n\t"), "\"a\\\"\\\\\\n\\t\"");
        assert!(command_result("info", "{}").starts_with("{\"command\":\"info\""));
    }
}
