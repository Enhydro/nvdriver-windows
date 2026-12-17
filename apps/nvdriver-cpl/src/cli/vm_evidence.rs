pub(super) fn load_vm_evidence(
    path: &str,
) -> Result<nv_win_core::gpu::vm_evidence::VmEvidenceReport, String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).map_err(|error| format!("open {path}: {error}"))?;
    let length = file
        .metadata()
        .map_err(|error| format!("stat {path}: {error}"))?
        .len();
    let cap = nv_win_core::gpu::vm_evidence::KLOG_RING_BYTES as u64;
    let start = length.saturating_sub(cap);
    if start != 0 {
        file.seek(SeekFrom::Start(start))
            .map_err(|error| format!("seek {path}: {error}"))?;
    }
    let mut bytes = Vec::with_capacity(length.min(cap) as usize);
    file.take(cap)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("read {path}: {error}"))?;
    Ok(nv_win_core::gpu::vm_evidence::decode(&bytes))
}

pub(super) fn load_kd_log_summary(
    path: &std::path::Path,
) -> Result<nv_win_core::gpu::vm_evidence::KdLogSummary, String> {
    use std::io::Read;
    const KD_LOG_LIMIT: u64 = 1_048_576;
    let file =
        std::fs::File::open(path).map_err(|error| format!("open {}: {error}", path.display()))?;
    let mut bytes = Vec::new();
    file.take(KD_LOG_LIMIT)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("read {}: {error}", path.display()))?;
    Ok(nv_win_core::gpu::vm_evidence::decode_kd_log(&bytes))
}

pub(super) fn vm_evidence(
    path: &str,
    kd_log_path: Option<&std::path::Path>,
) -> Result<String, String> {
    let report = load_vm_evidence(path)?;
    let kd = kd_log_path.map(load_kd_log_summary).transpose()?;
    use nv_win_core::gpu::vm_evidence::Verdict;
    let verdict = |value| match value {
        Verdict::Pass => "PASS",
        Verdict::Warn => "WARN",
        Verdict::Fail => "FAIL",
    };
    let hex = |value: Option<u32>| value.map_or_else(|| "N/A".to_owned(), |n| format!("{n:#x}"));
    let mut output = format!(
        "VM evidence: {}\nStartDevice seen: {}\nchip_id={} arch_family={} gate_reached={}\nRecords parsed={} malformed={} saturated={} wraparound_suspected={}\n",
        verdict(report.overall), report.start_device_seen, hex(report.chip_id), hex(report.arch_family),
        report.gate_reached.map_or_else(|| "N/A".to_owned(), |n| n.to_string()), report.parsed_records,
        report.malformed_records, report.ring_saturated, report.wraparound_suspected);
    for gate in report.gates.iter() {
        output.push_str(&format!("gate {}: {}\n", gate.gate, verdict(gate.verdict)));
    }
    output.push_str(&format!("Allocation stage masks: core={:#x} window-pb={:#x} window-channel={:#x} window-control={:#x}\n",
        report.alloc_core_mask, report.alloc_window_pb_mask, report.alloc_window_channel_mask, report.alloc_window_ctrl_mask));
    output.push_str(&format!("EvoAct status={} displayId={} rawSor={} EvoSup status={} mask={} EvoHot status={} connectedMask={}\n",
        hex(report.active_status), hex(report.active_display_id), hex(report.active_sor_raw), hex(report.supported_status),
        hex(report.supported_mask), hex(report.hotplug_status), hex(report.hotplug_mask)));
    output.push_str(&format!("Kick attempts={} lastStage={} PUT-low={} GET-low={} result-low={} interlock records={} lastDecision={}\n",
        report.kick_records, hex(report.last_kick_stage), hex(report.last_kick_put_low), hex(report.last_kick_get_low),
        hex(report.last_kick_result_low), report.interlock_records, hex(report.last_interlock_decision)));
    for display in report.displays.iter().take(report.display_len) {
        output.push_str(&format!("display {:#x}: SOR={} type={} OR={} protocol={} DFP={} link-state-bits={} UHBR={} lanes={} bandwidth={} FEC={}\n",
            display.display_id, hex(display.sor_index), hex(display.connector_type), hex(display.or_type), hex(display.protocol),
            hex(display.dfp_flags), hex(display.dfp_link_state_bits), hex(display.uhbr_supported), hex(display.link_lanes), hex(display.link_bandwidth), hex(display.fec_enabled)));
    }
    output.push_str("tag counts:\n");
    for tag in report.tags.iter().take(report.tag_len) {
        output.push_str(&format!("  {} {}\n", tag.name(), tag.count));
    }
    output.push_str("hang signature:\n");
    for tag in report.ddi_tags.iter().take(report.ddi_tag_len) {
        output.push_str(&format!(
            "  {} calls={} repeated-identical-args={} last={:?}\n",
            tag.name(),
            tag.count,
            tag.max_identical_run,
            tag.last_fields
        ));
    }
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
    output.push_str("DDI aggregate counters (latest DdiCnt sample):\n");
    for (index, name) in DDI_COUNTER_NAMES.iter().enumerate() {
        let value = report.ddi_counter_values.get(index).copied().flatten();
        output.push_str(&format!(
            "  {name}={}\n",
            value.map_or_else(|| "N/A".to_owned(), |v| v.to_string())
        ));
    }
    output.push_str(&format!(
        "  ControlInterrupt enables={} VSync events={} DMA completion tags={}\n",
        report.control_interrupt_enable_calls,
        report.vsync_event_records,
        report.dma_completion_records
    ));
    output.push_str(&format!(
        "  completion_missing: control_interrupt_enable={} kd_vsync_timer_event={} dma_completion={}\n",
        report.control_interrupt_enable_calls == 0,
        report.vsync_event_records == 0 && !report.full_wddm_mode,
        report.dma_completion_records == 0
    ));
    output.push_str(&format!(
        "  full_wddm_mode={} KdVsync records={} KdVsync expectation={} (display-only timer; hardware VSync is not inferred)\n",
        report.full_wddm_mode,
        report.vsync_event_records,
        if report.full_wddm_mode { "expected absent" } else { "mode-dependent" }
    ));
    let counters = &report.display_counters;
    output.push_str(&format!(
        "  ScanC samples={} latest={:?}; QcfC samples={} latest={:?}; PresHwQ rows={} latest={:?}\n",
        counters.scan_c_records,
        counters.scan_c,
        counters.qcf_c_records,
        counters.qcf_c,
        counters.pres_hwq_records,
        counters.pres_hwq_last
    ));
    output.push_str(&format!(
        "  SetVis snapshots C={:?} D={:?} E={:?} I={:?} (throttled/cumulative; missing is inconclusive)\n",
        counters.setvis_c,
        counters.setvis_d,
        counters.setvis_e,
        counters.setvis_i
    ));
    output.push_str(&format!("  repeated_ddi_without_completion={} (heuristic; absence in a wrapped/uninstrumented log is not proof)\n", report.hang_signature));
    if report.hang_signature {
        output.push_str("  repeated DDI tags without logged completion:\n");
        for tag in report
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
        {
            output.push_str(&format!("    {} rows={}\n", tag.name(), tag.count));
        }
    }
    if let Some(lost) = report.estimated_lost_visibility_records {
        output.push_str(&format!("  estimated_lost_visibility_records={} (SetVisN lifetime count minus retained FlipVis records; estimate)\n", lost));
    }
    if let Some(kd) = kd.as_ref() {
        output.push_str(&format!(
            "kd.log summary: timed_lines={} first_ms={:?} last_ms={:?} max_gap_ms={:?}\n",
            kd.timed_lines, kd.first_time_ms, kd.last_time_ms, kd.max_gap_ms
        ));
        for item in &kd.ddies {
            output.push_str(&format!("  {} lines={}\n", item.name, item.count));
        }
    }
    output.push_str("diagnostic tag raw fields (latest record, a/b/c/d):\n");
    for tag in report.diagnostic_tags.iter().filter(|tag| tag.len != 0) {
        let fields = tag
            .last_fields
            .iter()
            .map(|value| hex(*value))
            .collect::<Vec<_>>()
            .join(", ");
        output.push_str(&format!(
            "  {} count={} [{}]\n",
            tag.name(),
            tag.count,
            fields
        ));
    }
    output.push_str("repeated tags (may be normal per-display/per-operation records):\n");
    for tag in report
        .tags
        .iter()
        .take(report.tag_len)
        .filter(|tag| tag.count > 1)
    {
        output.push_str(&format!("  {} {}\n", tag.name(), tag.count));
    }
    let has_tag = |name: &str| {
        report
            .tags
            .iter()
            .take(report.tag_len)
            .any(|tag| tag.name() == name)
    };
    let mut missing = Vec::new();
    if report.gate_reached.is_some_and(|gate| gate >= 1) {
        for name in ["EvoRoot", "EvoCaps", "EvoSup", "EvoHot"] {
            if !has_tag(name) {
                missing.push(name);
            }
        }
    }
    if report.gate_reached.is_some_and(|gate| gate >= 2) && !has_tag("EvoAlloc") {
        missing.push("EvoAlloc");
    }
    if report.gate_reached.is_some_and(|gate| gate >= 3) && !has_tag("EvoKick") {
        missing.push("EvoKick");
    }
    if report.gate_reached.is_some_and(|gate| gate >= 4) && !has_tag("EvoNotify") {
        missing.push("EvoNotify (completion not proven)");
    }
    let has_present = ["DdiPres0", "DdiPres1", "DdiPres2", "DdiPres3"]
        .iter()
        .any(|name| has_tag(name));
    if report.gate_reached.is_some_and(|gate| gate >= 5) && !has_present {
        missing.push("DdiPres (no Present record)");
    }
    if !missing.is_empty() {
        output.push_str(&format!("Missing expected tags: {}\n", missing.join(", ")));
    }
    if report.nonzero_status_records != 0 {
        output.push_str(&format!(
            "Anomaly: {} nonzero status field(s); values are not all confirmed NV_STATUS codes.\n",
            report.nonzero_status_records
        ));
    }
    if report.wraparound_suspected {
        output.push_str("Anomaly: ring saturation or a partial first line suggests possible wrap; the dump has no explicit wrap counter.\n");
    }
    Ok(output)
}
