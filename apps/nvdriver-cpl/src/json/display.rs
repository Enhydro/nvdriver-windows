use super::encode::{bool_opt, number, quote, strings};
use super::system::adapters;
use crate::display::{DisplayTopology, PixelFormat};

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

pub(super) fn scanout_adapters(report: &crate::diagnostics::ScanoutReport) -> String {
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

pub(super) fn optional_byte_array(bytes: &Option<Vec<u8>>) -> String {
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
