use super::encode::quote;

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
