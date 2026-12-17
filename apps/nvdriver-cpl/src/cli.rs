use std::path::PathBuf;

use crate::backend::{AdapterInfo, BackendError, GpuControlBackend, Telemetry, TuningRequest};
use crate::display::{format_mode, DisplayTopology};
use crate::profiles::{ProfileSet, TuningRollback};
use nv_win_abi::wddm::{IOCTL_NV_ADMIN_ENUM_ADAPTERS, IOCTL_NV_ADMIN_ESCAPE, NVL_ESC_HEADER_BYTES};

const PROFILE_FILE: &str = ".nvdriver-cpl-profiles.ini";

pub fn run(args: &[String], backend: &mut dyn GpuControlBackend) -> Result<String, String> {
    let mut filtered = Vec::with_capacity(args.len());
    let mut profile_file = None;
    let mut out_path = None;
    let mut kd_log_path = None;
    let mut json = false;
    let mut index = 0;
    while index < args.len() {
        let Some(arg) = args.get(index) else {
            break;
        };
        if arg == "--json" {
            json = true;
            index += 1;
        } else if arg == "--profile-file" {
            let Some(path) = args.get(index + 1) else {
                return Err("--profile-file requires a path".to_owned());
            };
            profile_file = Some(PathBuf::from(path));
            index += 2;
        } else if arg == "--out" {
            let Some(path) = args.get(index + 1) else {
                return Err("--out requires a path".to_owned());
            };
            out_path = Some(PathBuf::from(path));
            index += 2;
        } else if arg == "--kd-log" {
            let Some(path) = args.get(index + 1) else {
                return Err("--kd-log requires a path".to_owned());
            };
            kd_log_path = Some(PathBuf::from(path));
            index += 2;
        } else {
            filtered.push(arg.clone());
            index += 1;
        }
    }
    let command = filtered.first().map(String::as_str).unwrap_or("help");
    if command == "diag" {
        return diagnostic(
            &filtered[1..],
            backend,
            profile_file.as_deref(),
            out_path.as_deref(),
            json,
        );
    }
    if command == "driver" {
        if out_path.is_some() {
            return Err("--out is only supported by diag bundle".to_owned());
        }
        return driver_command(&filtered[1..], backend, json);
    }
    if command == "telemetry"
        && filtered.get(1).is_some_and(|argument| argument == "history")
    {
        if out_path.is_some() {
            return Err("--out is only supported by diag bundle".to_owned());
        }
        let (adapter_id, history) = collect_telemetry_history(backend, &filtered[2..])?;
        return if json {
            Ok(crate::json::telemetry_history(adapter_id, &history))
        } else {
            Ok(history.render_text(adapter_id))
        };
    }
    if out_path.is_some() {
        return Err("--out is only supported by diag bundle".to_owned());
    }
    if json {
        return typed_json(
            command,
            &filtered[1..],
            backend,
            profile_file.as_deref(),
            kd_log_path.as_deref(),
        );
    }
    let result = match command {
        "help" | "--help" | "-h" => Ok(help()),
        "info" => info(backend),
        "telemetry" => telemetry(backend, filtered.get(1)),
        "status" | "gpu_status" => gpu_status(backend, filtered.get(1)),
        "vm-evidence" => {
            if filtered.len() != 2 {
                return Err("usage: vm-evidence <klog-dump-file> [--json]".to_owned());
            }
            vm_evidence(
                filtered
                    .get(1)
                    .ok_or("usage: vm-evidence <klog-dump-file> [--json]")?,
                kd_log_path.as_deref(),
            )
        }
        "policy" | "video" | "memory" | "bar-init" => Ok(offline_model_text(command)),
        "taskmgr" => taskmgr_text(backend, filtered.get(1)),
        "hlk" => hlk_command(&filtered[1..], json),
        "frame-stats" => frame_stats_command(&filtered[1..], json),
        "hud" => hud_command(&filtered[1..], backend, json),
        "display" => display(backend, &filtered[1..]),
        "profiles" => profiles(&filtered[1..], backend, profile_file.as_deref()),
        "unlocks" => unlocks(backend, filtered.get(1)),
        "tuning" => tuning(
            backend,
            filtered.get(1),
            filtered.get(2..).unwrap_or_default(),
        ),
        other => Err(format!("unknown command {other:?}\n\n{}", help())),
    }?;
    Ok(result)
}

fn typed_json(
    command: &str,
    args: &[String],
    backend: &mut dyn GpuControlBackend,
    profile_path: Option<&std::path::Path>,
    kd_log_path: Option<&std::path::Path>,
) -> Result<String, String> {
    match command {
        "info" => {
            let values = backend.enumerate_adapters().map_err(display_error)?;
            Ok(format!(
                "{{\"command\":\"info\",\"ok\":true,\"adapters\":{}}}\n",
                crate::json::adapters(&values)
            ))
        }
        "telemetry" => {
            if args.first().is_some_and(|argument| argument == "history") {
                let (adapter_id, history) =
                    collect_telemetry_history(backend, &args[1..])?;
                return Ok(crate::json::telemetry_history(adapter_id, &history));
            }
            let id = resolve_adapter(backend, args.first())?;
            Ok(crate::json::telemetry(
                id,
                backend.telemetry(id).map_err(display_error)?,
            ))
        }
        "status" | "gpu_status" => {
            let adapter = resolve_adapter_info(backend, args.first())?;
            let telemetry = backend
                .telemetry(adapter.adapter_id)
                .map_err(display_error)?;
            Ok(crate::json::gpu_status(
                &crate::gpu_status::GpuStatusView::from_adapter(&adapter, telemetry),
            ))
        }
        "vm-evidence" => {
            if args.len() != 1 {
                return Err("usage: vm-evidence <klog-dump-file> [--json]".to_owned());
            }
            let path = args
                .first()
                .ok_or("usage: vm-evidence <klog-dump-file> [--json]")?;
            let report = load_vm_evidence(path)?;
            let kd = kd_log_path.map(load_kd_log_summary).transpose()?;
            Ok(crate::json::vm_evidence(&report, kd.as_ref()))
        }
        "policy" | "video" | "memory" | "bar-init" => Ok(crate::json::offline_model_command(
            command,
            &crate::gpu_status::offline_model_diagnostics(),
        )),
        "taskmgr" => {
            if args.len() > 1 {
                return Err("usage: taskmgr [ADAPTER_ID] [--json]".to_owned());
            }
            let adapter_id = resolve_adapter(backend, args.first())?;
            let telemetry = backend.telemetry(adapter_id).map_err(display_error)?;
            Ok(crate::json::taskmgr(
                &crate::gpu_status::task_manager_diagnostics(),
                adapter_id,
                telemetry,
                backend.is_mock(),
            ))
        }
        "hud" => hud_command(args, backend, true),
        "hlk" => hlk_command(args, true),
        "frame-stats" => frame_stats_command(args, true),
        "display" => {
            if args.first().is_some_and(|arg| arg == "status") {
                let report = display_status(backend, args)?;
                return Ok(crate::json::display_status(&report));
            }
            if args.first().is_some_and(|arg| arg == "models") {
                if args.len() != 1 {
                    return Err("usage: display models [--json]".to_owned());
                }
                return Ok(crate::json::display_models(
                    &crate::gpu_status::display_model_diagnostics(),
                ));
            }
            if args.first().is_some_and(|arg| arg == "scanout-status") {
                return Ok(crate::json::scanout_status(&scanout_report(backend, args)?));
            }
            if args.first().is_some_and(|a| a == "apply") {
                let (message, plan, confirmed, mock) = perform_display_apply(args, backend)?;
                return Ok(crate::json::display_apply(plan, confirmed, mock, &message));
            }
            if args.first().is_some_and(|a| a == "check") {
                let plan = parse_display_plan(args)?;
                let validation = crate::display::validate_mpo_plan(plan, parse_mpo_planes(args)?);
                return Ok(crate::json::display_mpo_check(plan, &validation));
            }
            if args.first().is_some_and(|a| a == "audio") {
                let summary = display_audio(backend, args)?;
                return Ok(crate::json::display_audio(&summary));
            }
            let topology = backend.display_topology().map_err(display_error)?;
            topology.validate().map_err(|e| e.to_string())?;
            Ok(crate::json::topology(&topology))
        }
        "profiles" => {
            let action = args.first().map(String::as_str).unwrap_or("list");
            if action == "pick" {
                if args.len() != 1 {
                    return Err("usage: profiles pick [--json]".to_owned());
                }
                let path = profile_path
                    .map(PathBuf::from)
                    .unwrap_or_else(profile_path_default);
                let profile = load_profiles(&path)?;
                let rows = profile_picker_rows(backend, &profile)?;
                return Ok(crate::json::profile_picker(&rows, "mock"));
            }
            if action == "effective" {
                let executable = args.get(1).ok_or("usage: profiles effective APP.exe")?;
                let path = profile_path
                    .map(PathBuf::from)
                    .unwrap_or_else(profile_path_default);
                let profile = load_profiles(&path)?;
                let (application, values) = profile
                    .resolve_effective(executable)
                    .map_err(|error| error.to_string())?;
                return Ok(crate::json::effective_profile(&application, &values));
            }
            if action == "list-apps" {
                let path = profile_path
                    .map(PathBuf::from)
                    .unwrap_or_else(profile_path_default);
                let profile = load_profiles(&path)?;
                return Ok(crate::json::profile_apps(&profile.application_names()));
            }
            profiles(args, backend, profile_path)?;
            let path = profile_path
                .map(PathBuf::from)
                .unwrap_or_else(profile_path_default);
            let profile = load_profiles(&path)?;
            let other = if action == "diff" {
                Some(if let Some(other_path) = args.get(1) {
                    load_profiles(std::path::Path::new(other_path))?
                } else {
                    ProfileSet::default()
                })
            } else {
                None
            };
            Ok(crate::json::profiles(&profile, action, other.as_ref()))
        }
        "unlocks" => {
            let adapter = resolve_adapter_info(backend, args.first())?;
            let values = backend
                .unlock_status(adapter.adapter_id)
                .map_err(display_error)?;
            Ok(crate::json::unlocks(&adapter, &values))
        }
        "tuning" => {
            let id = resolve_adapter(backend, None)?;
            let state = backend.tuning_state(id).ok();
            let limits = backend.tuning_limits(id).ok();
            let message = if args.first().is_some_and(|a| a == "check") {
                let request = parse_tuning_request(&args[1..])?;
                let limits = limits.ok_or("tuning limits unavailable")?;
                crate::profiles::validate_tuning(request, limits).map_err(|e| e.to_string())?;
                "request passes range validation; no setting was applied"
            } else {
                "read-only tuning snapshot; writes are disabled"
            };
            Ok(crate::json::tuning(state, limits, message))
        }
        other => Err(format!("unknown command {other:?}")),
    }
}

fn load_vm_evidence(path: &str) -> Result<nv_win_core::gpu::vm_evidence::VmEvidenceReport, String> {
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

fn load_kd_log_summary(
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

fn vm_evidence(path: &str, kd_log_path: Option<&std::path::Path>) -> Result<String, String> {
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

fn profile_path_default() -> PathBuf {
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(PROFILE_FILE)
}

const DRIVER_USAGE: &str = "usage: driver health [--scenario NAME] [--problem-code CODE] [--safe-boot normal|minimal|network|unknown] [--display-provider our_driver|basic|unknown|other:NAME] [--service-state running|stopped|disabled|absent|unknown] [--device-instance-id ID] [--json] | driver list [--json] | driver plan install|rollback|delete|disable <name-or-instance-id> [--health-scenario NAME] [--json]";

fn driver_command(
    args: &[String],
    backend: &mut dyn GpuControlBackend,
    json: bool,
) -> Result<String, String> {
    match args.first().map(String::as_str) {
        Some("health") => driver_health_command(&args[1..], backend, json),
        Some("list") => driver_list_command(&args[1..], backend, json),
        Some("plan") => driver_plan_command(&args[1..], backend, json),
        _ => Err(DRIVER_USAGE.to_owned()),
    }
}

fn driver_health_command(
    args: &[String],
    backend: &mut dyn GpuControlBackend,
    json: bool,
) -> Result<String, String> {
    if !backend.is_mock() {
        return Err(
            "driver health is available only with the mock backend (--mock); live SetupAPI/SCM/safe-boot reads are not wired"
                .to_owned(),
        );
    }
    let mut scenario = "healthy".to_owned();
    let mut problem_override = None;
    let mut safe_boot_override = None;
    let mut display_override = None;
    let mut service_override = None;
    let mut device_instance_override = None;
    let mut index = 0usize;
    while let Some(argument) = args.get(index) {
        match argument.as_str() {
            "--scenario" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--scenario requires a name".to_owned())?;
                scenario = value.clone();
                index += 2;
            }
            "--problem-code" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--problem-code requires a code".to_owned())?;
                problem_override = Some(crate::driver_health::parse_problem_code(value)?);
                index += 2;
            }
            "--safe-boot" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--safe-boot requires a mode".to_owned())?;
                safe_boot_override = Some(crate::driver_health::SafeBootMode::parse(value)?);
                index += 2;
            }
            "--display-provider" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--display-provider requires a value".to_owned())?;
                display_override = Some(crate::driver_health::DisplayProvider::parse(value)?);
                index += 2;
            }
            "--service-state" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--service-state requires a state".to_owned())?;
                service_override = Some(crate::driver_health::ServiceState::parse(value)?);
                index += 2;
            }
            "--device-instance-id" => {
                let value = args
                    .get(index + 1)
                    .ok_or_else(|| "--device-instance-id requires a value".to_owned())?;
                device_instance_override = Some(value.clone());
                index += 2;
            }
            other => return Err(format!("unexpected driver health option {other:?}")),
        }
    }
    let mut inputs = crate::driver_health::HealthInputs::mock_scenario(&scenario)?;
    if let Some(value) = problem_override {
        inputs.problem_code = Some(value);
    }
    if let Some(value) = safe_boot_override {
        inputs.safe_boot = Some(value);
    }
    if let Some(value) = display_override {
        inputs.display_provider = Some(value);
    }
    if let Some(value) = service_override {
        inputs.service_state = Some(value);
    }
    if let Some(value) = device_instance_override {
        inputs.device_instance_id = Some(value);
    }
    // Presence fields are injected inputs; reconcile only missing values from
    // this read-only adapter enumeration so the mock backend is actually queried.
    match backend.enumerate_adapters() {
        Ok(adapters) => {
            if inputs.backend_present.is_none() {
                inputs.backend_present = Some(true);
            }
            if inputs.adapter_present.is_none() {
                inputs.adapter_present = Some(!adapters.is_empty());
            }
        }
        Err(_) => {
            if inputs.backend_present.is_none() {
                inputs.backend_present = Some(false);
            }
            if inputs.adapter_present.is_none() {
                inputs.adapter_present = Some(false);
            }
        }
    }
    let assessment = inputs.assess();
    if json {
        Ok(crate::json::driver_health(&assessment))
    } else {
        Ok(assessment.lines().join("\n") + "\n")
    }
}

fn driver_inventory(backend: &mut dyn GpuControlBackend) -> Result<Vec<crate::driver_packages::DriverPackageRecord>, String> {
    if !backend.is_mock() {
        return Err(
            "driver inventory is available only with the mock backend (--mock); live SetupAPI driver-store enumeration is not wired"
                .to_owned(),
        );
    }
    crate::driver_packages::DriverPackageSource::list_packages(backend)
        .map_err(|error| error.to_string())
}

fn driver_list_command(
    args: &[String],
    backend: &mut dyn GpuControlBackend,
    json: bool,
) -> Result<String, String> {
    if !args.is_empty() {
        return Err("usage: driver list [--json]".to_owned());
    }
    let packages = driver_inventory(backend)?;
    if json {
        return Ok(crate::json::driver_packages(
            &packages,
            if backend.is_mock() { "mock" } else { "backend_query" },
        ));
    }
    let mut output = format!(
        "Driver Store inventory (source: {}; read-only; no package was changed)\n",
        if backend.is_mock() { "mock fixture" } else { "backend query" }
    );
    if packages.is_empty() {
        output.push_str("No driver packages returned.\n");
        return Ok(output);
    }
    for package in packages {
        let state = match (package.is_loaded, package.is_staged) {
            (true, true) => "loaded+staged",
            (true, false) => "loaded",
            (false, true) => "staged-only",
            (false, false) => "not-staged",
        };
        output.push_str(&format!(
            "  {} [{}]: provider={} version={} date={} signer={} rank={}\n",
            package.published_name,
            state,
            package.provider,
            package.driver_version,
            package.date.as_deref().unwrap_or("unknown"),
            package.signer.as_deref().unwrap_or("unknown"),
            package
                .rank
                .map_or_else(|| "unknown".to_owned(), |rank| rank.to_string()),
        ));
    }
    Ok(output)
}

fn driver_plan_command(
    args: &[String],
    backend: &mut dyn GpuControlBackend,
    json: bool,
) -> Result<String, String> {
    const USAGE: &str = "usage: driver plan install|rollback|delete|disable <published-name|device-instance-id> [--health-scenario NAME] [--json]";
    let action = args.first().map(String::as_str).ok_or(USAGE)?;
    let target = args.get(1).ok_or(USAGE)?;
    let mut scenario = "healthy".to_owned();
    let mut index = 2usize;
    while let Some(argument) = args.get(index) {
        if argument == "--health-scenario" {
            scenario = args
                .get(index + 1)
                .ok_or_else(|| "--health-scenario requires a name".to_owned())?
                .clone();
            index += 2;
        } else {
            return Err(format!("unexpected driver plan option {argument:?}"));
        }
    }
    if !backend.is_mock() {
        return Err(
            "driver plan is available only with the mock backend (--mock); live SetupAPI driver-store access and elevation checks are not wired"
                .to_owned(),
        );
    }
    let mut plan = match action {
        "install" => {
            let packages = driver_inventory(backend)?;
            let package = packages
                .iter()
                .find(|package| package.published_name == *target)
                .ok_or_else(|| {
                    format!("unknown published name {target:?}; run driver list to inspect inventory")
                })?;
            crate::driver_packages::plan_install_with_inventory(package, &packages)
        }
        "rollback" => {
            let packages = driver_inventory(backend)?;
            let package = packages
                .iter()
                .find(|package| package.published_name == *target)
                .ok_or_else(|| {
                    format!("unknown published name {target:?}; run driver list to inspect inventory")
                })?;
            crate::driver_packages::plan_rollback(package)
        }
        "delete" => {
            let packages = driver_inventory(backend)?;
            let package = packages
                .iter()
                .find(|package| package.published_name == *target)
                .ok_or_else(|| {
                    format!("unknown published name {target:?}; run driver list to inspect inventory")
                })?;
            crate::driver_packages::plan_delete(package)
        }
        "disable" => crate::driver_packages::plan_disable_device(target),
        other => {
            return Err(format!(
                "unknown driver plan action {other:?}; expected install|rollback|delete|disable"
            ));
        }
    };
    let health = crate::driver_health::HealthInputs::mock_scenario(&scenario)?.assess();
    crate::driver_packages::apply_health_gate(&mut plan, &health);
    if json {
        Ok(crate::json::driver_plan(
            action,
            &plan,
            health.source.label(),
        ))
    } else {
        Ok(plan.lines().join("\n") + "\n")
    }
}

fn diagnostic(
    args: &[String],
    backend: &mut dyn GpuControlBackend,
    selected_profiles: Option<&std::path::Path>,
    out: Option<&std::path::Path>,
    json: bool,
) -> Result<String, String> {
    if let [action, domain, raw] = args
        && action == "status"
        && out.is_none()
    {
        use crate::status::StatusKind;
        let kind = match domain.as_str() {
            "ntstatus" => StatusKind::NtStatus,
            "nv_status" => StatusKind::NvStatus,
            _ => return Err("status domain must be ntstatus or nv_status".to_owned()),
        };
        let code = parse_adapter_id(raw).map_err(|_| format!("invalid status code {raw:?}"))?;
        let name = kind.name(code);
        return if json {
            Ok(format!(
                "{{\"command\":\"diag\",\"action\":\"status\",\"ok\":true,\"domain\":\"{}\",\"code\":{code},\"name\":{},\"verified\":{}}}\n",
                kind.label(), name.map_or_else(|| "null".to_owned(), crate::json::quote), name.is_some()
            ))
        } else {
            Ok(format!(
                "{} {code:#010x} {}\n",
                kind.label(),
                name.unwrap_or("UNVERIFIED")
            ))
        };
    }
    if !args.is_empty() && !matches!(args, [action] if action == "bundle") {
        return Err(
            "usage: diag bundle [--out PATH] or diag status ntstatus|nv_status CODE".to_owned(),
        );
    }
    let profile_path = selected_profiles
        .map(PathBuf::from)
        .unwrap_or_else(profile_path_default);
    let profiles = load_profiles(&profile_path)?;
    let inputs = crate::diagnostics_v3::DiagnosticsV3Inputs::default();
    if let Some(path) = out {
        let (bundle, _outcome) = crate::diagnostics_export::write_redacted_bundle(
            path,
            backend,
            &profiles,
            &inputs,
            crate::diagnostics_export::ExistingFilePolicy::ReplaceConfirmed,
        )?;
        if !json {
            return Ok(format!("Diagnostic bundle saved to {}.\n", path.display()));
        }
        return Ok(bundle.json);
    }
    Ok(crate::diagnostics_export::collect_redacted_bundle(backend, &profiles, &inputs).json)
}

fn scanout_report(
    backend: &mut dyn GpuControlBackend,
    args: &[String],
) -> Result<crate::diagnostics::ScanoutReport, String> {
    if args.len() != 1 {
        return Err("usage: display scanout-status [--json]".to_owned());
    }
    Ok(crate::diagnostics::ScanoutReport::collect(backend))
}

fn help() -> String {
    [
        "nvdriver-cpl [--mock] [--json] <command> [--json]",
        "  info                          list NVIDIA adapters and driver details",
        "  telemetry [ADAPTER_ID]        read telemetry snapshot",
        "  telemetry history [--samples N]  bounded source-labelled history stats (process-local)",
        "  status [ADAPTER_ID]           show adapter data and offline power/lifecycle scenario",
        "  policy                        show synthetic thermal/power policy diagnostics",
        "  video                         show modeled NVENC/NVDEC/OFA capabilities",
        "  memory                        show synthetic VRAM/BAR1 layout examples",
        "  bar-init                      show a model cold-boot BAR/init plan summary",
        "  taskmgr [ADAPTER_ID]          show modeled WDDM data plus separate backend telemetry",
        "  vm-evidence FILE [--kd-log PATH] summarize klog plus optional kd.log text",
        "  display models                show synthetic EDID/VidPN/DP/readback model results",
        "  display [validate|check MODE] show CCD topology or validate a read-only mode plan",
        "  display check MODE [--hdr] [--vrr] [--mpo-planes N] validate modeled display features",
        "  display audio [--edid PATH]   show InfoFrame and ELD model summary",
        "  display scanout-status         report active and inactive CCD paths",
        "  profiles [list|schema|preset|reset|export|import|diff|pick] inspect local profiles or mock process picker",
        "  profiles set global KEY VALUE",
        "  profiles set app EXE KEY VALUE",
        "  --profile-file PATH           select local profile persistence file",
        "  unlocks [ADAPTER_ID]          show supported-query and unavailable controls",
        "  diag bundle [--out PATH]       export redacted read-only JSON diagnostics (schema v3)",
        "  diag status ntstatus|nv_status CODE",
        "  driver health [--scenario NAME] assess injected driver health (mock only, read-only)",
        "  driver list                    list fixture Driver Store packages (mock only, read-only)",
        "  driver plan install|rollback|delete|disable TARGET  print dry-run PnPUtil plan (spawns nothing)",
        "  frame-stats FILE              estimate displayed-frame cadence from a timestamp fixture (no capture)",
        "  hud show                      print the desktop HUD view model (no window/capture/injection)",
        "  hlk preflight [options]       show read-only HLK preflight checklist (default NOT RUN)",
        "  tuning [show|check KEY=VALUE] inspect tuning state or validate a request",
        "  --mock                        select the deterministic offline mock backend",
        "",
        "Live tuning writes, raw RM commands, guessed escapes and display mode changes are disabled.",
    ].join("\n")
}

fn offline_model_text(command: &str) -> String {
    let model = crate::gpu_status::offline_model_diagnostics();
    match command {
        "policy" => format!(
            "Synthetic offline policy ({})\n  Throttle mask: {:#x}\n  Model power limit: {} mW\n  ECC: {} (no live ECC query)\n  Per-SKU values verified: no\n",
            model.architecture,
            model.throttle_mask,
            model.policy_power_limit_mw.map_or_else(|| "unavailable".to_owned(), |value| value.to_string()),
            model.ecc_state
        ),
        "video" => format!(
            "Synthetic offline video capabilities ({})\n  NVENC / NVDEC / OFA engines: {} / {} / {}\n  NVENC session model: {}\n  Unlock parity is not queried live; per-SKU values verified: no\n",
            model.architecture, model.nvenc_count, model.nvdec_count, model.ofa_count, model.nvenc_sessions_max
        ),
        "memory" => format!(
            "Synthetic offline memory layout ({})\n  VRAM sample: {} MiB\n  ReBAR BAR1 sample: {} MiB\n  256 MiB fallback BAR1 sample: {} MiB\n  These are model inputs, not adapter measurements.\n",
            model.architecture, model.vram_bytes / (1024 * 1024), model.rebar_bar1_bytes / (1024 * 1024), model.fallback_bar1_bytes / (1024 * 1024)
        ),
        _ => format!(
            "Synthetic offline BAR/init plan ({})\n  Cold-boot plan steps: {}\n  Hardware actions executed: no\n",
            model.architecture, model.bar_init_step_count
        ),
    }
}

fn parse_yes_no(raw: &str, flag: &str) -> Result<bool, String> {
    match raw {
        "yes" => Ok(true),
        "no" => Ok(false),
        other => Err(format!("{flag} expects yes|no, got {other:?}")),
    }
}

fn hlk_command(args: &[String], json: bool) -> Result<String, String> {
    const USAGE: &str = "usage: hlk preflight [--inf-hygiene TEXT] [--pe-gate TEXT] [--driver-ver-stamped yes|no] [--catalog-present yes|no] [--signature-status TEXT] [--playlist TEXT] [--json]";
    if args.first().map(String::as_str) != Some("preflight") {
        return Err(USAGE.to_owned());
    }
    let mut inputs = crate::hlk_preflight::PreflightInputs::default();
    let mut index = 1usize;
    while let Some(argument) = args.get(index) {
        let value = args
            .get(index + 1)
            .ok_or_else(|| format!("{argument} requires a value"))?;
        match argument.as_str() {
            "--inf-hygiene" => inputs.inf_hygiene = Some(value.clone()),
            "--pe-gate" => inputs.pe_gate = Some(value.clone()),
            "--driver-ver-stamped" => {
                inputs.driver_ver_stamped = Some(parse_yes_no(value, argument)?);
            }
            "--catalog-present" => {
                inputs.catalog_present = Some(parse_yes_no(value, argument)?);
            }
            "--signature-status" => inputs.signature_status = Some(value.clone()),
            "--playlist" => inputs.playlist = Some(value.clone()),
            other => return Err(format!("unexpected hlk preflight option {other:?}")),
        }
        index += 2;
    }
    let rows = crate::hlk_preflight::preflight_rows(&inputs);
    let playlist = crate::hlk_preflight::playlist_label(inputs.playlist.as_deref());
    if json {
        Ok(crate::json::hlk_preflight(
            &rows,
            &playlist,
            &crate::hlk_preflight::readiness_summary(&rows),
        ))
    } else {
        Ok(crate::hlk_preflight::render_text(&rows, &playlist))
    }
}

fn hud_command(
    args: &[String],
    backend: &mut dyn GpuControlBackend,
    json: bool,
) -> Result<String, String> {
    if args != ["show".to_owned()] {
        return Err("usage: hud show [--json]".to_owned());
    }
    let source = if backend.is_mock() {
        crate::source::Source::Mock
    } else {
        crate::source::Source::BackendQuery
    };
    let (sample, stale) = match resolve_adapter(backend, None)
        .and_then(|adapter_id| backend.telemetry(adapter_id).map_err(display_error))
    {
        Ok(sample) => (sample, false),
        Err(_) => (Telemetry::default(), true),
    };
    let model = crate::hud::HudModel::from_telemetry(
        &sample,
        if stale {
            crate::source::Source::Unavailable
        } else {
            source
        },
        stale,
    );
    if json {
        Ok(crate::json::hud(&model))
    } else {
        Ok(model.render_lines().join("\n") + "\n")
    }
}

fn frame_stats_command(args: &[String], json: bool) -> Result<String, String> {
    if args.len() != 1 {
        return Err("usage: frame-stats <timestamp-fixture-file> [--json]".to_owned());
    }
    let path = &args[0];
    let text = std::fs::read_to_string(path).map_err(|error| format!("read {path}: {error}"))?;
    let stamps = crate::frame_stats::parse_frame_stamp_lines(&text)?;
    let stats = crate::frame_stats::estimate(&stamps);
    if json {
        Ok(crate::json::frame_stats(&stats))
    } else {
        Ok(stats.render_text())
    }
}

fn taskmgr_text(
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

fn optional_u32(value: Option<u32>) -> String {
    value.map_or_else(|| "N/A".to_owned(), |value| value.to_string())
}

fn optional_u64(value: Option<u64>) -> String {
    value.map_or_else(|| "N/A".to_owned(), |value| value.to_string())
}

fn info(backend: &mut dyn GpuControlBackend) -> Result<String, String> {
    let adapters = backend.enumerate_adapters().map_err(display_error)?;
    if adapters.is_empty() {
        return Ok("No NVIDIA adapters were returned by the selected backend.".to_owned());
    }
    let mut output = String::new();
    for adapter in adapters {
        write_adapter(&mut output, &adapter);
    }
    Ok(output)
}

fn write_adapter(output: &mut String, adapter: &AdapterInfo) {
    output.push_str(&format!(
        "Adapter {:#06x}: {}\n",
        adapter.adapter_id, adapter.name
    ));
    output.push_str(&format!(
        "  Driver version: {}  Branch: {}\n",
        adapter.driver_version, adapter.branch
    ));
    output.push_str(&format!(
        "  VRAM: {} MiB total, {} MiB free\n",
        display_optional(adapter.vram_total_mb),
        display_optional(adapter.vram_free_mb),
    ));
    let pci = adapter.pci_location.map_or_else(
        || "unavailable".to_owned(),
        |value| {
            format!(
                "{:04x}:{:02x}:{:02x}",
                value.domain, value.bus, value.device
            )
        },
    );
    output.push_str(&format!(
        "  PCI: {pci}  REBAR raw state: {}  TCC raw state: {}  power state: {}\n",
        display_optional(adapter.rebar_state),
        adapter
            .tcc_mode_state
            .map_or_else(|| "unavailable".to_owned(), |v| v.to_string()),
        adapter
            .power_state
            .map_or_else(|| "unavailable".to_owned(), |v| v.to_string()),
    ));
    output.push_str(&format!(
        "  NVENC queried session limit: {}\n",
        display_optional(adapter.nvenc_sessions_max),
    ));
    output.push_str(&format!(
        "  Feature mask: {}  WDDM caps mask: {}  CUDA API: {}  P2P caps mask: {}\n",
        display_optional(adapter.feature_mask),
        display_optional(adapter.wddm_caps_mask),
        display_optional(adapter.cuda_api_version),
        display_optional(adapter.p2p_caps_mask)
    ));
    output.push_str("  ");
    output.push_str(&crate::backend::format_cuda_uva_range(
        adapter.cuda_uva_range,
    ));
    output.push('\n');
}

fn telemetry(
    backend: &mut dyn GpuControlBackend,
    adapter_arg: Option<&String>,
) -> Result<String, String> {
    let adapter_id = resolve_adapter(backend, adapter_arg)?;
    let value = backend.telemetry(adapter_id).map_err(display_error)?;
    Ok(format_telemetry(adapter_id, value))
}

fn collect_telemetry_history(
    backend: &mut dyn GpuControlBackend,
    args: &[String],
) -> Result<(u32, crate::telemetry_history::TelemetryHistory), String> {
    let mut samples = 1usize;
    let mut adapter_arg = None;
    let mut index = 0usize;
    while let Some(argument) = args.get(index) {
        if argument == "--samples" {
            let raw = args
                .get(index + 1)
                .ok_or_else(|| "--samples requires a count".to_owned())?;
            samples = raw
                .parse::<usize>()
                .map_err(|_| format!("invalid --samples count {raw:?}"))?;
            index += 2;
        } else if adapter_arg.is_none() {
            adapter_arg = Some(argument);
            index += 1;
        } else {
            return Err(format!("unexpected telemetry history option {argument:?}"));
        }
    }
    if samples == 0 || samples > crate::telemetry_history::HISTORY_CAPACITY {
        return Err(format!(
            "--samples must be between 1 and {}",
            crate::telemetry_history::HISTORY_CAPACITY
        ));
    }
    let adapter_id = resolve_adapter(backend, adapter_arg)?;
    let source = if backend.is_mock() {
        crate::source::Source::Mock
    } else {
        crate::source::Source::BackendQuery
    };
    let started = std::time::Instant::now();
    let mut history = crate::telemetry_history::TelemetryHistory::new();
    for _ in 0..samples {
        let sample = backend.telemetry(adapter_id).map_err(display_error)?;
        history.push(crate::telemetry_history::TimedTelemetry {
            at_ms: started.elapsed().as_millis() as u64,
            source,
            sample,
        });
    }
    Ok((adapter_id, history))
}

fn format_telemetry(adapter_id: u32, value: Telemetry) -> String {
    format!(
        "Adapter {adapter_id:#06x}\n  Temperature: {} C\n  Power: {} mW / {} mW\n  Fan: {}%\n  Clocks: SM {} MHz, memory {} MHz\n  VRAM: {} / {} MiB\n  P-state: {}\n  Utilization: GPU {}%, memory {}%, encoder {}%, decoder {}%\n  NVENC reported session limit: {}\n",
        display_optional(value.temp_c),
        display_optional(value.power_mw),
        display_optional(value.power_limit_mw),
        display_optional(value.fan_pct),
        display_optional(value.sm_clock_mhz),
        display_optional(value.mem_clock_mhz),
        display_optional(value.vram_used_mb),
        display_optional(value.vram_total_mb),
        display_optional(value.pstate),
        display_optional(value.gpu_util_pct),
        display_optional(value.mem_util_pct),
        display_optional(value.enc_util_pct),
        display_optional(value.dec_util_pct),
        display_optional(value.nvenc_sessions_max),
    )
}

fn display(backend: &mut dyn GpuControlBackend, args: &[String]) -> Result<String, String> {
    if args.first().is_some_and(|value| value == "status") {
        return Ok(display_status(backend, args)?.lines().join("\n") + "\n");
    }
    if args.first().is_some_and(|value| value == "models") {
        if args.len() != 1 {
            return Err("usage: display models [--json]".to_owned());
        }
        let model = crate::gpu_status::display_model_diagnostics();
        return Ok(format!(
            "Offline display models ({}): EDID valid={}, modes={}, preferred={:?}; child plan ops={}; single VidPN path supported={}; DP candidate={:?}; head readback known={}\n",
            model.source, model.edid_valid, model.mode_count, model.preferred_mode,
            model.child_plan_ops, model.vidpn_single_path_supported,
            model.dp_link_candidate, model.head_readback_known
        ));
    }
    if args.first().is_some_and(|value| value == "scanout-status") {
        return Ok(scanout_report(backend, args)?.lines().join("\n") + "\n");
    }
    if args.first().is_some_and(|value| value == "apply") {
        let (message, _, _, _) = perform_display_apply(args, backend)?;
        return Ok(message);
    }
    if args.first().is_some_and(|value| value == "check") {
        let plan = parse_display_plan(args)?;
        let validation = crate::display::validate_mpo_plan(plan, parse_mpo_planes(args)?);
        let mut output = format!(
            "Mode plan {}: {}; MPO plane count {}: {}; estimated scanout bandwidth: {}; VRR frame time: {} us. Capability source: {}. No display configuration was changed.\n",
            if validation.supported { "valid" } else { "rejected" },
            format_mode(plan.mode),
            validation.requested_planes,
            if validation.supported { "supported" } else { "unsupported" },
            validation.aggregate_bits_per_second.map_or_else(|| "unavailable".to_owned(), |value| format!("{value} bps")),
            validation.frame_time_us.map_or_else(|| "unavailable".to_owned(), |value| value.to_string()),
            validation.capability_source,
        );
        if let Some(error) = validation.error {
            output.push_str(&format!("Validation detail: {error}\n"));
        }
        return Ok(output);
    }
    if args.first().is_some_and(|value| value == "audio") {
        let summary = display_audio(backend, args)?;
        return Ok(crate::display::format_audio_summary(&summary));
    }
    let topology = match backend.display_topology() {
        Ok(topology) => topology,
        Err(error) => {
            return Ok(format!(
                "{}\n{}\n",
                backend.display_backend_status(),
                display_error(error)
            ))
        }
    };
    render_topology(
        &topology,
        args.first().is_some_and(|value| value == "validate"),
    )
}

fn display_status(
    backend: &mut dyn GpuControlBackend,
    args: &[String],
) -> Result<crate::diagnostics::DisplayStatusReport, String> {
    let mut klog_path = None;
    let mut edid_path = None;
    let mut index = 1;
    while let Some(arg) = args.get(index) {
        if arg == "--edid" {
            edid_path = Some(
                args.get(index + 1)
                    .ok_or_else(|| "display status --edid requires a path".to_owned())?,
            );
            index += 2;
        } else if arg.starts_with('-') {
            return Err(format!("unknown display status option {arg:?}"));
        } else if klog_path.is_none() {
            klog_path = Some(arg.as_str());
            index += 1;
        } else {
            return Err("usage: display status [KLOG_DUMP] [--edid PATH] [--json]".to_owned());
        }
    }
    let mut scanout = crate::diagnostics::ScanoutReport::collect(backend);
    let topology = backend
        .display_topology()
        .map_err(|error| scanout.errors.push(format!("display topology: {error}")))
        .ok();
    let evidence = if let Some(path) = klog_path {
        Some(load_vm_evidence(path)?)
    } else if backend.is_mock() {
        None
    } else {
        match backend.read_klog() {
            Ok(bytes) => Some(nv_win_core::gpu::vm_evidence::decode(&bytes)),
            Err(error) => {
                scanout.errors.push(format!("KMD klog read: {error}"));
                None
            }
        }
    };
    let (edid, edid_error) = match edid_path {
        Some(path) => match std::fs::read(path) {
            Ok(bytes) => match crate::diagnostics::summarize_edid(&bytes) {
                Ok(summary) => (Some(summary), None),
                Err(error) => (None, Some(error)),
            },
            Err(error) => (None, Some(format!("read EDID {}: {error}", path))),
        },
        None => (None, None),
    };
    Ok(crate::diagnostics::DisplayStatusReport::new(
        scanout, topology, evidence, edid, edid_error,
    ))
}

fn parse_display_plan(args: &[String]) -> Result<crate::display::DisplayModePlan, String> {
    let mode = args.get(1).ok_or_else(|| "usage: display check|apply WIDTHxHEIGHT@HZ [sdr|hdr10|wcg] [vrr=on|off] [--hdr] [--vrr] [--mpo-planes N] [--confirm]".to_owned())?;
    let mut color: Option<&str> = None;
    let mut vrr: Option<&str> = None;
    let mut index = 2usize;
    while let Some(argument) = args.get(index) {
        match argument.as_str() {
            "--confirm" => index += 1,
            "--hdr" => {
                if color.is_some_and(|value| value != "hdr10") {
                    return Err("--hdr conflicts with the selected color mode".to_owned());
                }
                color = Some("hdr10");
                index += 1;
            }
            "--vrr" => {
                vrr = Some("on");
                index += 1;
            }
            "--mpo-planes" => {
                if args.get(index + 1).is_none() {
                    return Err("--mpo-planes requires a count".to_owned());
                }
                index += 2;
            }
            "sdr" | "hdr10" | "wcg" => {
                if color.is_some() {
                    return Err("color mode was specified more than once".to_owned());
                }
                color = Some(argument);
                index += 1;
            }
            "vrr=on" => {
                vrr = Some("on");
                index += 1;
            }
            "vrr=off" => {
                vrr = Some("off");
                index += 1;
            }
            _ => return Err(format!("unexpected display option {argument:?}")),
        }
    }
    crate::display::parse_mode_plan(mode, color, vrr).map_err(|error| error.to_string())
}

fn parse_mpo_planes(args: &[String]) -> Result<usize, String> {
    let mut count = 1usize;
    let mut index = 0usize;
    while let Some(argument) = args.get(index) {
        if argument == "--mpo-planes" {
            let raw = args
                .get(index + 1)
                .ok_or_else(|| "--mpo-planes requires a count".to_owned())?;
            count = raw
                .parse::<usize>()
                .map_err(|_| "--mpo-planes must be an integer".to_owned())?;
            if !(1..=4).contains(&count) {
                return Err("--mpo-planes must be between 1 and 4".to_owned());
            }
            index += 2;
        } else {
            index += 1;
        }
    }
    Ok(count)
}

fn display_audio(
    backend: &mut dyn GpuControlBackend,
    args: &[String],
) -> Result<crate::display::DisplayAudioSummary, String> {
    let mut edid_path = None;
    let mut index = 1usize;
    while let Some(argument) = args.get(index) {
        if argument == "--edid" {
            edid_path = Some(
                args.get(index + 1)
                    .ok_or_else(|| "display audio --edid requires a path".to_owned())?,
            );
            index += 2;
        } else {
            return Err("usage: display audio [--edid PATH]".to_owned());
        }
    }
    if let Some(path) = edid_path {
        let bytes = std::fs::read(path).map_err(|error| format!("read EDID {}: {error}", path))?;
        return crate::display::display_audio_summary(Some(&bytes));
    }
    if backend.is_mock() {
        return crate::display::display_audio_summary(None);
    }
    Err(
        "the live CCD backend does not expose EDID bytes; pass --edid PATH for a readback file"
            .to_owned(),
    )
}

fn gpu_status(
    backend: &mut dyn GpuControlBackend,
    adapter_arg: Option<&String>,
) -> Result<String, String> {
    let adapter = resolve_adapter_info(backend, adapter_arg)?;
    let telemetry = backend
        .telemetry(adapter.adapter_id)
        .map_err(display_error)?;
    Ok(
        crate::gpu_status::GpuStatusView::from_adapter(&adapter, telemetry)
            .lines()
            .join("\n")
            + "\n",
    )
}

fn perform_display_apply(
    args: &[String],
    backend: &mut dyn GpuControlBackend,
) -> Result<(String, crate::display::DisplayModePlan, bool, bool), String> {
    let plan = parse_display_plan(args)?;
    let confirmed = args.iter().any(|arg| arg == "--confirm");
    let is_mock = backend.is_mock();
    #[cfg(windows)]
    let mut applier = if is_mock {
        DisplayApplier::Mock(crate::display::MockCcdApplier::default())
    } else {
        DisplayApplier::Windows(crate::win_ccd::WinCcdApplier::default())
    };
    #[cfg(not(windows))]
    let mut applier = DisplayApplier::Mock(crate::display::MockCcdApplier::default());
    let result = match &mut applier {
        DisplayApplier::Mock(value) => {
            if confirmed {
                crate::display::DisplayApplyGuard::begin(value, plan)?.commit();
                Ok(())
            } else {
                crate::display::DisplayApplyGuard::validate_only(value, plan)
            }
        }
        #[cfg(windows)]
        DisplayApplier::Windows(value) => {
            if confirmed {
                crate::display::DisplayApplyGuard::begin(value, plan)?.commit();
                Ok(())
            } else {
                crate::display::DisplayApplyGuard::validate_only(value, plan)
            }
        }
    };
    result?;
    let message = if confirmed {
        format!(
            "Display mode {} was applied{}.",
            format_mode(plan.mode),
            if is_mock { " to the mock backend" } else { "" }
        )
    } else {
        format!(
            "Display mode plan {} validated only. Add --confirm to request the guarded apply path.",
            format_mode(plan.mode)
        )
    };
    Ok((message, plan, confirmed, is_mock))
}

enum DisplayApplier {
    Mock(crate::display::MockCcdApplier),
    #[cfg(windows)]
    Windows(crate::win_ccd::WinCcdApplier),
}

fn render_topology(topology: &DisplayTopology, validate: bool) -> Result<String, String> {
    topology.validate().map_err(|error| error.to_string())?;
    if topology.sources.is_empty() {
        return Ok("No display paths in the current topology.\n".to_owned());
    }
    let mut output = String::new();
    for source in &topology.sources {
        output.push_str(&format!(
            "Source {} -> target {} [{}] {}{}{}\n",
            source.source_id,
            source.target_id,
            if source.active { "active" } else { "inactive" },
            format_mode(source.mode),
            if source.hdr_enabled { " HDR" } else { "" },
            if source.vrr_enabled { " VRR" } else { "" },
        ));
        if !source.name.is_empty() {
            output.push_str(&format!("  Monitor: {}\n", source.name));
        }
        if let (Some(supported), Some(enabled)) = (
            source.advanced_color_supported,
            source.advanced_color_enabled,
        ) {
            output.push_str(&format!(
                "  Advanced color: supported={supported}, enabled={enabled}, WCG enforced={}, {} bits/channel\n",
                source.wide_color_enforced.map_or_else(|| "unavailable".to_owned(), |value| value.to_string()),
                display_optional(source.bits_per_color_channel),
            ));
        }
    }
    if validate {
        output.push_str("Topology validation: OK (model validation only; no mode was applied).\n");
    }
    Ok(output)
}

fn profiles(
    args: &[String],
    backend: &mut dyn GpuControlBackend,
    selected_path: Option<&std::path::Path>,
) -> Result<String, String> {
    let path = selected_path
        .map(PathBuf::from)
        .unwrap_or_else(profile_path);
    let mut profile = load_profiles(&path)?;
    match args.first().map(String::as_str).unwrap_or("list") {
        "list" => Ok(render_profiles(&profile)),
        "pick" if args.len() == 1 => {
            let rows = profile_picker_rows(backend, &profile)?;
            Ok(render_picker(&rows))
        }
        "list-apps" => {
            if profile.applications.is_empty() {
                return Ok("No per-application profiles saved.\n".to_owned());
            }
            Ok(profile
                .applications
                .iter()
                .map(|(app, values)| format!("{app} ({} setting(s))\n", values.len()))
                .collect())
        }
        "effective" if args.len() == 2 => {
            let (application, values) = profile
                .resolve_effective(&args[1])
                .map_err(|error| error.to_string())?;
            let mut output = format!("Effective profile for {application}:\n");
            for (key, setting) in values {
                let origin = match setting.origin {
                    crate::profiles::SettingOrigin::Global => "global",
                    crate::profiles::SettingOrigin::Application => "application override",
                };
                output.push_str(&format!("  {key}={} [{origin}]\n", setting.value));
            }
            Ok(output)
        }
        "validate" => {
            let parsed =
                ProfileSet::parse(&profile.serialize()).map_err(|error| error.to_string())?;
            Ok(format!(
                "Profile schema valid: {} global setting(s), {} app profile(s).\n",
                parsed.global.len(),
                parsed.applications.len()
            ))
        }
        "schema" => Ok(crate::profiles::SETTING_SCHEMA
            .iter()
            .map(|(key, rules)| format!("{key}: {rules}\n"))
            .collect()),
        "preset" if args.len() == 2 => {
            crate::profiles::apply_preset(&mut profile, &args[1])
                .map_err(|error| error.to_string())?;
            save_profiles(&path, &profile)?;
            Ok(format!("Applied the {} profile preset to local profile {}. Nothing was applied to a live driver.\n", args[1], path.display()))
        }
        "reset" => {
            match args.get(1).map(String::as_str) {
                Some("global") if args.len() == 2 => profile.global.clear(),
                Some("app") if args.len() == 3 => {
                    profile.applications.remove(&args[2].to_ascii_lowercase());
                }
                _ => return Err("usage: profiles reset global | profiles reset app EXE".to_owned()),
            }
            save_profiles(&path, &profile)?;
            Ok(format!(
                "Saved reset profile to {}. No live setting was applied.\n",
                path.display()
            ))
        }
        "export" if args.len() == 2 => {
            let destination = PathBuf::from(&args[1]);
            save_profiles(&destination, &profile)?;
            Ok(format!("Exported profile to {}.\n", destination.display()))
        }
        "import" if args.len() == 2 => {
            let source = PathBuf::from(&args[1]);
            let contents = std::fs::read_to_string(&source)
                .map_err(|error| format!("read {}: {error}", source.display()))?;
            profile = ProfileSet::parse(&contents).map_err(|error| error.to_string())?;
            save_profiles(&path, &profile)?;
            Ok(format!(
                "Imported {} into {}. No live setting was applied.\n",
                source.display(),
                path.display()
            ))
        }
        "diff" if args.len() <= 2 => {
            let other = if let Some(other_path) = args.get(1) {
                load_profiles(std::path::Path::new(other_path))?
            } else {
                ProfileSet::default()
            };
            Ok(render_profile_diff(&other, &profile))
        }
        "set" => {
            match args.get(1).map(String::as_str) {
                Some("global") if args.len() == 4 => profile
                    .set_global(&args[2], &args[3])
                    .map_err(|error| error.to_string())?,
                Some("app") if args.len() == 5 => profile
                    .set_application(&args[2], &args[3], &args[4])
                    .map_err(|error| error.to_string())?,
                _ => {
                    return Err(
                        "usage: profiles set global KEY VALUE | profiles set app EXE KEY VALUE"
                            .to_owned(),
                    )
                }
            }
            save_profiles(&path, &profile)?;
            Ok(format!(
                "Saved local profile file {}. These settings are not applied to a live driver.\n",
                path.display()
            ))
        }
        other => Err(format!("unknown profiles action {other:?}")),
    }
}

fn render_profile_diff(left: &ProfileSet, right: &ProfileSet) -> String {
    let mut output = String::new();
    append_settings_diff(&mut output, "global", &left.global, &right.global);
    let applications = left
        .applications
        .keys()
        .chain(right.applications.keys())
        .cloned()
        .collect::<std::collections::BTreeSet<_>>();
    for exe in applications {
        let empty = std::collections::BTreeMap::new();
        let a = left.applications.get(&exe).unwrap_or(&empty);
        let b = right.applications.get(&exe).unwrap_or(&empty);
        append_settings_diff(&mut output, &exe, a, b);
    }
    if output.is_empty() {
        output.push_str("Profiles are identical.\n");
    }
    output
}

fn append_settings_diff(
    output: &mut String,
    scope: &str,
    a: &std::collections::BTreeMap<String, String>,
    b: &std::collections::BTreeMap<String, String>,
) {
    for key in a
        .keys()
        .chain(b.keys())
        .collect::<std::collections::BTreeSet<_>>()
    {
        if a.get(key) != b.get(key) {
            output.push_str(&format!(
                "{scope}.{key}: {:?} -> {:?}\n",
                a.get(key),
                b.get(key)
            ));
        }
    }
}

fn profile_picker_rows(
    backend: &mut dyn GpuControlBackend,
    profiles: &ProfileSet,
) -> Result<Vec<crate::app_picker::PickerRow>, String> {
    if !backend.is_mock() {
        return Err(
            "profiles pick is available only with the mock backend (--mock); live process enumeration is not wired"
                .to_owned(),
        );
    }
    let processes = crate::app_picker::ProcessSource::list_processes(backend)
        .map_err(|error| error.to_string())?;
    Ok(crate::app_picker::picker_rows(&processes, profiles))
}

fn render_picker(rows: &[crate::app_picker::PickerRow]) -> String {
    let mut output = String::from(
        "Running applications (source: mock fixture; read-only process picker; no live process enumeration)\n",
    );
    if rows.is_empty() {
        output.push_str("No attachable running applications.\n");
        return output;
    }
    for row in rows {
        output.push_str(&format!(
            "  pid {}  {}  app_key={}  [{}]\n",
            row.pid,
            row.display_name,
            row.app_key,
            if row.already_attached {
                "attached"
            } else {
                "not attached"
            }
        ));
    }
    output.push_str(
        "Attaching edits only the local profile scope; no driver setting is applied and no registry value is written.\n",
    );
    output
}

fn render_profiles(profiles: &ProfileSet) -> String {
    let mut output = format!("Global profile: {} setting(s)\n", profiles.global.len());
    for (key, value) in &profiles.global {
        output.push_str(&format!("  {key}={value}\n"));
    }
    for (application, settings) in &profiles.applications {
        output.push_str(&format!(
            "App {application}: {} setting(s)\n",
            settings.len()
        ));
        for (key, value) in settings {
            output.push_str(&format!("  {key}={value}\n"));
        }
    }
    if profiles.global.is_empty() && profiles.applications.is_empty() {
        output.push_str("No local profiles saved.\n");
    }
    output
}

fn unlocks(
    backend: &mut dyn GpuControlBackend,
    adapter_arg: Option<&String>,
) -> Result<String, String> {
    let adapter_id = resolve_adapter(backend, adapter_arg)?;
    let statuses = backend.unlock_status(adapter_id).map_err(display_error)?;
    let mut output = format!("Adapter {adapter_id:#06x} controls:\n");
    for status in statuses {
        output.push_str("  ");
        output.push_str(&status);
        output.push('\n');
    }
    output.push_str(&format!(
        "  Wire: NvAdmin enumerate {IOCTL_NV_ADMIN_ENUM_ADAPTERS:#010x}, escape {IOCTL_NV_ADMIN_ESCAPE:#010x}, escape header {NVL_ESC_HEADER_BYTES} bytes\n"
    ));
    output.push_str("No control is changed by this command. Reported hardware support is not a promise that a feature is active.\n");
    Ok(output)
}

fn tuning(
    backend: &mut dyn GpuControlBackend,
    action: Option<&String>,
    parameters: &[String],
) -> Result<String, String> {
    let adapter_id = resolve_adapter(backend, None)?;
    match action.map(String::as_str).unwrap_or("show") {
        "show" => match (backend.tuning_state(adapter_id), backend.tuning_limits(adapter_id)) {
            (Ok(state), Ok(limits)) => Ok(format!(
                "Adapter {adapter_id:#06x} tuning (read-only)\n  Power: {} mW ({}..{} mW)\n  Fan: {}% (0..{}%)\n  SM clock: {} MHz (max {})\n  Memory clock: {} MHz (max {})\n",
                state.power_limit_mw, limits.min_power_mw, limits.max_power_mw,
                state.fan_pct, limits.max_fan_pct,
                state.sm_clock_mhz, limits.max_sm_clock_mhz,
                state.mem_clock_mhz, limits.max_mem_clock_mhz,
            )),
            (Err(error), _) | (_, Err(error)) => Ok(format!("Tuning data unavailable: {}\nNo live value was changed.\n", display_error(error))),
        },
        "check" => {
            let request = parse_tuning_request(parameters)?;
            let limits = backend.tuning_limits(adapter_id).map_err(display_error)?;
            crate::profiles::validate_tuning(request, limits).map_err(|error| error.to_string())?;
            Ok("Tuning request passes backend range checks. No setting was applied.\n".to_owned())
        }
        "demo-rollback" => {
            let request = parse_tuning_request(parameters)?;
            let _rollback = TuningRollback::apply(backend, adapter_id, request).map_err(display_error)?;
            Ok("Mock-only scoped tuning request applied; it will be restored as this command exits.\n".to_owned())
        }
        other => Err(format!("unknown tuning action {other:?}; use show, check, or demo-rollback")),
    }
}

fn parse_tuning_request(parameters: &[String]) -> Result<TuningRequest, String> {
    let mut request = TuningRequest::default();
    for parameter in parameters {
        let Some((key, value)) = parameter.split_once('=') else {
            return Err(format!("expected KEY=VALUE, got {parameter:?}"));
        };
        match key {
            "power_mw" => request.power_limit_mw = Some(parse_u32(value)?),
            "fan_pct" => {
                request.fan_pct = Some(
                    value
                        .parse()
                        .map_err(|_| format!("invalid fan percentage {value:?}"))?,
                )
            }
            "sm_clock_mhz" => request.sm_clock_mhz = Some(parse_u32(value)?),
            "mem_clock_mhz" => request.mem_clock_mhz = Some(parse_u32(value)?),
            _ => return Err(format!("unknown tuning field {key:?}")),
        }
    }
    if parameters.is_empty() {
        return Err("tuning check requires at least one KEY=VALUE".to_owned());
    }
    Ok(request)
}

fn resolve_adapter(
    backend: &mut dyn GpuControlBackend,
    adapter_arg: Option<&String>,
) -> Result<u32, String> {
    Ok(resolve_adapter_info(backend, adapter_arg)?.adapter_id)
}

fn resolve_adapter_info(
    backend: &mut dyn GpuControlBackend,
    adapter_arg: Option<&String>,
) -> Result<AdapterInfo, String> {
    let id = adapter_arg
        .map(|value| parse_adapter_id(value))
        .transpose()?;
    let mut adapters = backend
        .enumerate_adapters()
        .map_err(display_error)?
        .into_iter();
    match id {
        Some(id) => adapters
            .find(|adapter| adapter.adapter_id == id)
            .ok_or_else(|| format!("unknown adapter id {id:#x}")),
        None => adapters
            .next()
            .ok_or_else(|| "no adapter available".to_owned()),
    }
}

fn parse_adapter_id(value: &str) -> Result<u32, String> {
    let parsed = value
        .strip_prefix("0x")
        .or_else(|| value.strip_prefix("0X"))
        .map_or_else(
            || value.parse::<u32>(),
            |digits| u32::from_str_radix(digits, 16),
        );
    parsed.map_err(|_| format!("invalid adapter id {value:?}; use decimal or 0x-prefixed hex"))
}

fn parse_u32(value: &str) -> Result<u32, String> {
    value
        .parse::<u32>()
        .map_err(|_| format!("invalid unsigned integer {value:?}"))
}

fn display_optional(value: Option<u32>) -> String {
    value.map_or_else(|| "unavailable".to_owned(), |value| value.to_string())
}

fn display_error(error: BackendError) -> String {
    error.to_string()
}

fn profile_path() -> PathBuf {
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(PROFILE_FILE)
}

fn load_profiles(path: &std::path::Path) -> Result<ProfileSet, String> {
    match std::fs::read_to_string(path) {
        Ok(contents) => ProfileSet::parse(&contents).map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(ProfileSet::default()),
        Err(error) => Err(format!("read {}: {error}", path.display())),
    }
}

fn save_profiles(path: &std::path::Path, profiles: &ProfileSet) -> Result<(), String> {
    let temporary = path.with_extension(format!("ini.tmp-{}", std::process::id()));
    std::fs::write(&temporary, profiles.serialize())
        .map_err(|error| format!("write {}: {error}", temporary.display()))?;
    std::fs::rename(&temporary, path)
        .map_err(|error| format!("replace {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::MockBackend;

    #[test]
    fn help_and_read_commands_work_with_mock() {
        let mut backend = MockBackend::default();
        assert!(run(&[], &mut backend).unwrap().contains("nvdriver-cpl"));
        let info = run(&["info".to_owned()], &mut backend).unwrap();
        assert!(info.contains("RTX 3070"));
        assert!(info.contains("PCI: 0000:06:00"));
        assert!(info.contains("REBAR raw state: 1"));
        assert!(info.contains("NVENC queried session limit: 65535"));
        assert!(run(&["telemetry".to_owned()], &mut backend)
            .unwrap()
            .contains("Temperature: 42 C"));
        assert!(
            run(&["display".to_owned(), "validate".to_owned()], &mut backend)
                .unwrap()
                .contains("validation: OK")
        );
    }

    #[test]
    fn vm_evidence_cli_reads_dump_and_emits_typed_json() {
        let path =
            std::env::temp_dir().join(format!("nvdriver-cpl-klog-{}.txt", std::process::id()));
        let fixture = b"ProbeOK a=0x1 b=0x174a1000 c=0x174 d=0x5\nEvoGate a=0x1 b=0xff c=0x4 d=0x54\nEvoRoot a=0x0 b=0x0 c=0x0 d=0x0\nEvoCaps a=0x0 b=0x24 c=0x0 d=0x0\nEvoSup a=0x0 b=0x7f00 c=0x7f00 d=0x0\nEvoHot a=0x0 b=0x800 c=0x0 d=0x0\nEvoTyp a=0x800 b=0x0 c=0x2 d=0x0\nEvoOr a=0x800 b=0x0 c=0x2 d=0x8\nEvoIdx a=0x800 b=0x0 c=0x3 d=0x1\nEvoDfp a=0x800 b=0x0 c=0x0208001b d=0x0\n";
        std::fs::write(&path, fixture).expect("write test fixture");
        let mut backend = MockBackend::default();
        let text = run(
            &["vm-evidence".to_owned(), path.display().to_string()],
            &mut backend,
        )
        .expect("text report");
        assert!(text.contains("chip_id=0x174"));
        assert!(text.contains("SOR=0x3"));
        let json = run(
            &[
                "vm-evidence".to_owned(),
                path.display().to_string(),
                "--json".to_owned(),
            ],
            &mut backend,
        )
        .expect("JSON report");
        assert!(json.contains("\"command\":\"vm-evidence\""));
        assert!(json.contains("\"sor_index\":3"));
        assert!(json.contains("\"missing_expected\""));
        assert!(json.contains("\"hang_signature\""));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn vm_evidence_reports_counter_snapshots_and_full_wddm_vsync_expectation() {
        let path =
            std::env::temp_dir().join(format!("nvdriver-cpl-counters-{}.txt", std::process::id()));
        let fixture = b"DdiCrDev a=0x0 b=0x0 c=0x0 d=0x0\nScanC a=0x400 b=0x100 c=0x8 d=0x0\nQcfC a=0x400 b=0x0 c=0x0 d=0x0\nPresHwQ a=0x1 b=0x2 c=0x3 d=0x4\nSetVisC a=0x3ff b=0x0 c=0x0 d=0x0\nSetVisD a=0x0 b=0x0 c=0x0 d=0x0\nSetVisE a=0x0 b=0x0 c=0x0 d=0x400\nSetVisI a=0x10 b=0x20 c=0x0 d=0x0\n";
        std::fs::write(&path, fixture).expect("write counter fixture");
        let mut backend = MockBackend::default();
        let text = run(
            &["vm-evidence".to_owned(), path.display().to_string()],
            &mut backend,
        )
        .expect("text report");
        assert!(text.contains("KdVsync expectation=expected absent"));
        assert!(text.contains("ScanC samples=1"));
        assert!(text.contains("SetVis snapshots"));
        let json = run(
            &[
                "vm-evidence".to_owned(),
                path.display().to_string(),
                "--json".to_owned(),
            ],
            &mut backend,
        )
        .expect("JSON report");
        assert!(json.contains("\"full_wddm_mode\":true"));
        assert!(json.contains("\"kd_vsync_timer_expectation\":\"expected_absent\""));
        assert!(json.contains("\"scan_c\":{\"records\":1,\"last\":[1024,256,8,0]}"));
        assert!(json.contains("\"vsync_event\":false"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn vm_evidence_cli_accepts_optional_kd_log_and_reports_supplied_poll_totals() {
        let base = std::env::temp_dir();
        let dump = base.join(format!("nvdriver-cpl-hang-{}.txt", std::process::id()));
        let kd = base.join(format!("nvdriver-cpl-kd-{}.log", std::process::id()));
        let mut fixture = String::from("SetVisN a=0x74e0 b=0x0 c=0x0 d=0x0\n");
        for _ in 0..133 {
            fixture.push_str("FlipVis a=0x0 b=0x0 c=0x0 d=0x0\n");
        }
        for _ in 0..132 {
            fixture.push_str("KdDescAl a=0x60 b=0x3 c=0x0 d=0x1000\n");
        }
        std::fs::write(&dump, fixture).expect("write hang fixture");
        std::fs::write(
            &kd,
            "12:00:00.010 DxgkDdiPresent begin\n12:00:00.090 DxgkDdiPresent end\n",
        )
        .expect("write kd fixture");
        let mut backend = MockBackend::default();
        let json = run(
            &[
                "vm-evidence".to_owned(),
                dump.display().to_string(),
                "--kd-log".to_owned(),
                kd.display().to_string(),
                "--json".to_owned(),
            ],
            &mut backend,
        )
        .expect("combined evidence JSON");
        assert!(json.contains("\"estimated_lost_visibility_records\":29787"));
        assert!(json.contains("\"repeated_ddi_without_completion\":true"));
        assert!(json.contains("\"ddi_tag\":\"FlipVis\",\"calls_or_rows\":133"));
        assert!(json.contains("\"max_gap_ms\":80"));
        assert!(json.contains("\"DxgkDdiPresent\",\"lines\":2"));
        let _ = std::fs::remove_file(dump);
        let _ = std::fs::remove_file(kd);
    }

    #[test]
    fn telemetry_history_cli_keeps_source_labels_and_gaps() {
        let mut backend = MockBackend::default();
        let text = run(
            &[
                "telemetry".into(),
                "history".into(),
                "--samples".into(),
                "3".into(),
            ],
            &mut backend,
        )
        .expect("text history");
        assert!(text.contains("source: mock; samples: 3/600"));
        assert!(text.contains("temp_c (Temperature (C)): min=42 avg=42 max=42 present=3/3"));
        assert!(text.contains("sources=[mock]"));

        let json = run(
            &[
                "--json".into(),
                "telemetry".into(),
                "history".into(),
                "--samples".into(),
                "3".into(),
            ],
            &mut backend,
        )
        .expect("JSON history");
        assert!(json.contains("\"command\":\"telemetry\",\"action\":\"history\",\"ok\":true"));
        assert!(json.contains("\"history\":{\"capacity\":600,\"count\":3"));
        assert!(json.contains("\"latest_source\":\"mock\""));
        assert!(json.contains("\"value\":42"));
        assert_eq!(
            run(
                &["telemetry".into(), "history".into(), "--samples".into(), "0".into()],
                &mut backend,
            ),
            Err("--samples must be between 1 and 600".to_owned())
        );
        assert_eq!(
            run(
                &["telemetry".into(), "history".into(), "--samples".into(), "601".into()],
                &mut backend,
            ),
            Err("--samples must be between 1 and 600".to_owned())
        );
    }

    #[test]
    fn driver_list_and_plans_are_dry_run_read_only_and_health_gated() {
        let mut backend = MockBackend::default();
        let list = run(&["driver".into(), "list".into()], &mut backend).unwrap();
        assert!(list.contains("Driver Store inventory (source: mock fixture; read-only"));
        assert!(list.contains("oem43.inf [loaded+staged]"));
        assert!(list.contains("oem42.inf [staged-only]"));
        assert!(list.contains("oem17.inf [staged-only]"));

        let json_list = run(
            &["--json".into(), "driver".into(), "list".into()],
            &mut backend,
        )
        .unwrap();
        assert!(json_list.contains("\"command\":\"driver\",\"action\":\"list\""));
        assert!(json_list.contains("\"source\":\"mock\""));
        assert!(json_list.contains("\"published_name\":\"oem43.inf\""));
        assert!(json_list.contains("\"is_loaded\":true"));
        assert!(json_list.contains("\"rollback_backup_designated\":false"));

        let install = run(
            &[
                "driver".into(),
                "plan".into(),
                "install".into(),
                "oem42.inf".into(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(install.contains("Dry-run plan (executed: no; requires elevation: true): pnputil /add-driver oem42.inf /install"));
        assert!(install.contains("blocked reason: not elevated"));
        assert!(install.contains("Driver rank was not reported by this inventory"));
        assert!(!install.contains("safe mode"));
        assert!(!install.contains("BasicDisplay fallback"));

        let json_plan = run(
            &[
                "--json".into(),
                "driver".into(),
                "plan".into(),
                "install".into(),
                "oem42.inf".into(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(json_plan.contains("\"command\":\"driver\",\"action\":\"plan\""));
        assert!(json_plan.contains("\"plan_action\":\"install\""));
        assert!(json_plan.contains("\"executed\":false"));
        assert!(json_plan.contains("\"argv\":[\"pnputil\",\"/add-driver\",\"oem42.inf\",\"/install\"]"));
        assert!(json_plan.contains("\"health_gate_source\":\"mock\""));
        assert!(json_plan.contains("not elevated"));

        let safe_install = run(
            &[
                "driver".into(),
                "plan".into(),
                "install".into(),
                "oem42.inf".into(),
                "--health-scenario".into(),
                "safe-mode".into(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(safe_install.contains("blocked reason: driver health gate: Windows safe mode reported"));
        assert!(safe_install.contains("blocked reason: driver health gate: BasicDisplay fallback"));

        let rollback = run(
            &[
                "driver".into(),
                "plan".into(),
                "rollback".into(),
                "oem43.inf".into(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(rollback.contains("(no command generated; manual action only)"));
        assert!(rollback.contains("blocked reason: rollback backup is not designated"));
        assert!(rollback.contains("no public PnPUtil rollback verb exists"));

        let delete = run(
            &[
                "driver".into(),
                "plan".into(),
                "delete".into(),
                "oem43.inf".into(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(delete.contains("pnputil /delete-driver oem43.inf /uninstall"));
        assert!(delete.contains("reported as loaded"));

        let disable = run(
            &[
                "driver".into(),
                "plan".into(),
                "disable".into(),
                "PCI\\VEN_0000&DEV_0000\\1".into(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(disable.contains("pnputil /disable-device PCI\\VEN_0000&DEV_0000\\1"));
        assert!(run(
            &[
                "driver".into(),
                "plan".into(),
                "install".into(),
                "missing.inf".into()
            ],
            &mut backend
        )
        .is_err());
        assert!(run(
            &[
                "driver".into(),
                "plan".into(),
                "disable".into(),
                "x".into(),
                "--health-scenario".into(),
                "bogus".into()
            ],
            &mut backend
        )
        .is_err());
    }

    #[test]
    fn frame_stats_cli_reads_fixture_without_capture_and_labels_semantic() {
        let mut backend = MockBackend::default();
        let path = std::env::temp_dir().join(format!(
            "nvdriver-cpl-frame-stamps-{}.txt",
            std::process::id()
        ));
        std::fs::write(
            &path,
            "# synthetic 60 Hz\n0 duplicated\n16666667 duplicated\n33333334 duplicated\n",
        )
        .unwrap();
        let text = run(
            &[
                "frame-stats".into(),
                path.display().to_string(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(text.contains("semantic: displayed_frame_cadence"));
        assert!(text.contains("capture performed: no"));
        assert!(text.contains("samples: 3; segments: 1"));
        assert!(text.contains("fps: 60.000"));
        let json = run(
            &[
                "--json".into(),
                "frame-stats".into(),
                path.display().to_string(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(json.contains("\"command\":\"frame-stats\""));
        assert!(json.contains("\"semantic\":\"displayed_frame_cadence\""));
        assert!(json.contains("\"capture_performed\":false"));
        assert!(json.contains("\"fps\":60.000"));
        std::fs::write(&path, "not a timestamp\n").unwrap();
        assert!(run(
            &["frame-stats".into(), path.display().to_string()],
            &mut backend
        )
        .is_err());
        assert!(run(&["frame-stats".into()], &mut backend).is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn hud_show_prints_model_with_source_and_stale_badges() {
        let mut backend = MockBackend::default();
        let text = run(&["hud".into(), "show".into()], &mut backend).unwrap();
        assert!(text.contains("Desktop HUD view model (no window opened; no capture, injection, or input hook)"));
        assert!(text.contains("Source: mock (deterministic offline fixture)"));
        assert!(text.contains("Stale: no"));
        assert!(text.contains("Temperature: 42 C [mock]"));
        assert!(text.contains("VRAM used/total: 772 / 8192 MiB [mock]"));
        let json = run(
            &["--json".into(), "hud".into(), "show".into()],
            &mut backend,
        )
        .unwrap();
        assert!(json.contains("\"command\":\"hud\",\"action\":\"show\",\"ok\":true"));
        assert!(json.contains("\"source_banner\":\"Source: mock (deterministic offline fixture)\""));
        assert!(json.contains("\"stale\":false"));
        assert!(json.contains("\"label\":\"SM clock\",\"value_text\":\"1800 MHz\",\"source\":\"mock\",\"available\":true"));
        assert!(run(&["hud".into()], &mut backend).is_err());
        assert!(run(&["hud".into(), "show".into(), "extra".into()], &mut backend).is_err());
    }

    #[test]
    fn profiles_pick_lists_mock_processes_with_attachment_state() {
        let mut backend = MockBackend::default();
        let dir = std::env::temp_dir();
        let path = dir.join(format!("nvdriver-cpl-pick-{}.ini", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let path_arg = path.to_string_lossy().into_owned();
        let text = run(
            &[
                "profiles".into(),
                "pick".into(),
                "--profile-file".into(),
                path_arg.clone(),
            ],
            &mut backend,
        )
        .unwrap();
        assert_eq!(
            text,
            include_str!("../tests/fixtures/profiles_pick_mock_golden.txt")
        );

        run(
            &[
                "profiles".into(),
                "set".into(),
                "app".into(),
                "game.exe".into(),
                "low_latency_mode".into(),
                "on".into(),
                "--profile-file".into(),
                path_arg.clone(),
            ],
            &mut backend,
        )
        .unwrap();
        let attached = run(
            &[
                "profiles".into(),
                "pick".into(),
                "--profile-file".into(),
                path_arg.clone(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(attached.contains("app_key=examplegame.exe  [not attached]"));
        run(
            &[
                "profiles".into(),
                "set".into(),
                "app".into(),
                "examplegame.exe".into(),
                "low_latency_mode".into(),
                "on".into(),
                "--profile-file".into(),
                path_arg.clone(),
            ],
            &mut backend,
        )
        .unwrap();
        let attached = run(
            &[
                "profiles".into(),
                "pick".into(),
                "--profile-file".into(),
                path_arg.clone(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(attached.contains("app_key=examplegame.exe  [attached]"));
        let json = run(
            &[
                "--json".into(),
                "profiles".into(),
                "pick".into(),
                "--profile-file".into(),
                path_arg,
            ],
            &mut backend,
        )
        .unwrap();
        assert!(json.contains("\"command\":\"profiles\",\"action\":\"pick\",\"ok\":true"));
        assert!(json.contains("\"source\":\"mock\""));
        assert!(json.contains("\"pid\":4242,\"app_key\":\"examplegame.exe\""));
        assert!(json.contains("\"already_attached\":true"));
        assert!(run(
            &[
                "profiles".into(),
                "pick".into(),
                "extra".into(),
                "--profile-file".into(),
                path.to_string_lossy().into_owned()
            ],
            &mut backend
        )
        .is_err());
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn hlk_preflight_cli_defaults_to_not_run_and_accepts_injected_imports() {
        let mut backend = MockBackend::default();
        let default_text = run(
            &["hlk".into(), "preflight".into()],
            &mut backend,
        )
        .unwrap();
        assert_eq!(
            default_text,
            include_str!("../tests/fixtures/hlk_preflight_default_golden.txt")
        );
        let default_json = run(
            &["--json".into(), "hlk".into(), "preflight".into()],
            &mut backend,
        )
        .unwrap();
        assert!(default_json.contains("\"command\":\"hlk\",\"action\":\"preflight\",\"ok\":true"));
        assert!(default_json.contains("\"playlist\":\"UNKNOWN (read from HLK Studio)\""));
        assert!(default_json.contains("\"state\":\"not_run\",\"state_label\":\"NOT RUN\""));
        let lower = default_json.to_ascii_lowercase();
        assert!(!lower.contains("certified"));
        assert!(!lower.contains("whql passed"));

        let fixture = run(
            &[
                "--json".into(),
                "hlk".into(),
                "preflight".into(),
                "--inf-hygiene".into(),
                "INF hygiene: ok".into(),
                "--pe-gate".into(),
                "PE gate: ok".into(),
                "--driver-ver-stamped".into(),
                "yes".into(),
                "--catalog-present".into(),
                "yes".into(),
                "--signature-status".into(),
                "valid".into(),
                "--playlist".into(),
                "Graphics.Adapter".into(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(fixture.contains("\"playlist\":\"Graphics.Adapter\""));
        assert!(fixture.contains("\"state\":\"evidence_present\""));
        assert!(fixture.contains("EVIDENCE PRESENT"));
        assert!(!fixture.contains("\"state\":\"pass\""));
        let failed = run(
            &[
                "hlk".into(),
                "preflight".into(),
                "--driver-ver-stamped".into(),
                "no".into(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(failed.contains("FAILED"));
        assert!(run(
            &[
                "hlk".into(),
                "preflight".into(),
                "--driver-ver-stamped".into(),
                "maybe".into()
            ],
            &mut backend
        )
        .is_err());
        assert!(run(
            &[
                "hlk".into(),
                "preflight".into(),
                "--bogus".into(),
                "x".into()
            ],
            &mut backend
        )
        .is_err());
        assert!(run(&["hlk".into()], &mut backend).is_err());
    }

    #[test]
    fn flag_without_value_fails_closed() {
        let mut backend = MockBackend::default();
        assert_eq!(
            run(&["--profile-file".to_owned()], &mut backend),
            Err("--profile-file requires a path".to_owned())
        );
        assert_eq!(
            run(&["--out".to_owned()], &mut backend),
            Err("--out requires a path".to_owned())
        );
        assert!(run(&["info".to_owned(), "--json".to_owned()], &mut backend).is_ok());
    }

    #[test]
    fn tuning_check_validates_without_write() {
        let mut backend = MockBackend::default();
        let before = backend.tuning_state(0x0600).unwrap();
        let result = run(
            &[
                "tuning".to_owned(),
                "check".to_owned(),
                "fan_pct=42".to_owned(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(result.contains("No setting was applied"));
        assert_eq!(backend.tuning_state(0x0600).unwrap(), before);
    }

    #[test]
    fn profile_file_flag_selects_local_persistence_path() {
        let mut backend = MockBackend::default();
        let path =
            std::env::temp_dir().join(format!("nvdriver-cpl-test-{}.ini", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let path_arg = path.to_string_lossy().into_owned();
        let result = run(
            &[
                "profiles".to_owned(),
                "set".to_owned(),
                "global".to_owned(),
                "low_latency".to_owned(),
                "on".to_owned(),
                "--profile-file".to_owned(),
                path_arg.clone(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(result.contains(&path_arg));
        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.contains("low_latency=on"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn json_flag_is_accepted_before_or_after_command() {
        let mut backend = MockBackend::default();
        for args in [vec!["--json", "info"], vec!["info", "--json"]] {
            let result = run(
                &args.into_iter().map(str::to_owned).collect::<Vec<_>>(),
                &mut backend,
            )
            .unwrap();
            assert!(result.starts_with("{\"command\":\"info\",\"ok\":true,\"adapters\":["));
            assert!(result.contains("\"name\":\"NVIDIA GeForce RTX 3070 (mock)\""));
            assert!(result.contains("\"vram_total_mb\":8192"));
            assert!(result.contains("\"feature_mask\":15"));
            assert!(result.contains("\"wddm_caps_mask\":1"));
            assert!(result.contains("\"cuda_api_version\":12080"));
            assert!(result.contains("\"p2p_caps_mask\":51"));
            assert!(result.contains(
                "\"cuda_uva_range\":{\"va_start\":1099511627776,\"va_end\":123145302310912}"
            ));
        }
    }

    #[test]
    fn profile_reset_export_import_and_diff_work() {
        let mut backend = MockBackend::default();
        let dir = std::env::temp_dir().join(format!("nvdriver-cpl-ops-{}", std::process::id()));
        let active = dir.with_extension("ini");
        let exported = dir.with_extension("export.ini");
        let _ = std::fs::remove_file(&active);
        let _ = std::fs::remove_file(&exported);
        let base = vec![
            "profiles".to_owned(),
            "set".to_owned(),
            "global".to_owned(),
            "low_latency_mode".to_owned(),
            "on".to_owned(),
            "--profile-file".to_owned(),
            active.to_string_lossy().into_owned(),
        ];
        run(&base, &mut backend).unwrap();
        run(
            &[
                "profiles".to_owned(),
                "export".to_owned(),
                exported.to_string_lossy().into_owned(),
                "--profile-file".to_owned(),
                active.to_string_lossy().into_owned(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(run(
            &[
                "profiles".to_owned(),
                "diff".to_owned(),
                exported.to_string_lossy().into_owned(),
                "--profile-file".to_owned(),
                active.to_string_lossy().into_owned()
            ],
            &mut backend
        )
        .unwrap()
        .contains("identical"));
        run(
            &[
                "profiles".to_owned(),
                "reset".to_owned(),
                "global".to_owned(),
                "--profile-file".to_owned(),
                active.to_string_lossy().into_owned(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(!std::fs::read_to_string(&active)
            .unwrap()
            .contains("low_latency_mode"));
        let _ = std::fs::remove_file(active);
        let _ = std::fs::remove_file(exported);
    }

    #[test]
    fn display_check_is_read_only_and_json_is_typed() {
        let mut backend = MockBackend::default();
        let plan = run(
            &[
                "display".to_owned(),
                "check".to_owned(),
                "3840x2160@120".to_owned(),
                "hdr10".to_owned(),
                "vrr=on".to_owned(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(plan.contains("Mode plan valid"));
        let json = run(
            &[
                "display".to_owned(),
                "check".to_owned(),
                "3840x2160@120".to_owned(),
                "hdr10".to_owned(),
                "vrr=on".to_owned(),
                "--json".to_owned(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(json.contains("\"mode_plan\":{\"width\":3840,\"height\":2160,\"refresh_hz\":120"));
        assert!(json.contains("\"writes_enabled\":false"));
        assert!(run(
            &[
                "display".to_owned(),
                "check".to_owned(),
                "100x100@0".to_owned()
            ],
            &mut backend
        )
        .is_err());
    }

    #[test]
    fn mpo_audio_and_power_lifecycle_cli_outputs_are_typed_and_labeled() {
        let mut backend = MockBackend::default();
        let checked = run(
            &[
                "display".into(),
                "check".into(),
                "1920x1080@60".into(),
                "--hdr".into(),
                "--vrr".into(),
                "--mpo-planes".into(),
                "3".into(),
                "--json".into(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(checked.contains("\"action\":\"check\""));
        assert!(checked.contains("\"requested_planes\":3"));
        assert!(checked.contains("\"capability_source\":\"offline_model_profile\""));
        assert!(checked.contains("\"writes_enabled\":false"));

        let audio = run(
            &["display".into(), "audio".into(), "--json".into()],
            &mut backend,
        )
        .unwrap();
        assert!(audio.contains("\"source\":\"mock_fixture\""));
        assert!(audio.contains("\"avi_infoframe\":["));
        assert!(audio.contains("\"audio_infoframe\":["));
        assert!(audio.contains("\"eld\":{"));

        let status = run(&["status".into(), "--json".into()], &mut backend).unwrap();
        assert!(status.contains("\"command\":\"gpu_status\""));
        assert!(status.contains("\"source\":\"offline_lifecycle_model\""));
        assert!(status.contains("\"live_kmd_state\":null"));
        assert!(status.contains("\"source\":\"synthetic_offline_model\""));
        assert!(status.contains("\"per_sku_verified\":false"));
    }

    #[test]
    fn each_read_only_command_has_typed_json_domain_fields() {
        let mut backend = MockBackend::default();
        let call = |args: &[&str], backend: &mut MockBackend| {
            run(
                &args
                    .iter()
                    .map(|value| (*value).to_owned())
                    .collect::<Vec<_>>(),
                backend,
            )
            .unwrap()
        };
        assert!(
            call(&["telemetry", "--json"], &mut backend).contains("\"telemetry\":{\"temp_c\":42")
        );
        assert!(call(&["display", "--json"], &mut backend).contains("\"topology\":{\"sources\":["));
        assert!(call(&["profiles", "schema", "--json"], &mut backend)
            .contains("\"schema\":[{\"key\":\"power_management_mode\""));
        let unlocks = call(&["unlocks", "--json"], &mut backend);
        assert!(unlocks.contains("\"controls\":["));
        assert!(unlocks.contains("\"nvml_power_state\":1"));
        assert!(unlocks.contains("\"feature_mask\":15"));
        assert!(unlocks.contains("\"p2p_caps_mask\":51"));
        let tuning = call(&["tuning", "--json"], &mut backend);
        assert!(tuning.contains("\"writes_enabled\":false"));
        assert!(tuning.contains("\"state\":{\"power_limit_mw\":220000"));
    }

    #[test]
    fn effective_profiles_resolve_case_insensitive_executable_overrides() {
        let mut backend = MockBackend::default();
        let path =
            std::env::temp_dir().join(format!("nvdriver-cpl-effective-{}.ini", std::process::id()));
        let profile_arg = path.to_string_lossy().into_owned();
        run(
            &[
                "profiles".to_owned(),
                "set".to_owned(),
                "global".to_owned(),
                "low_latency_mode".to_owned(),
                "off".to_owned(),
                "--profile-file".to_owned(),
                profile_arg.clone(),
            ],
            &mut backend,
        )
        .unwrap();
        run(
            &[
                "profiles".to_owned(),
                "set".to_owned(),
                "global".to_owned(),
                "vertical_sync".to_owned(),
                "on".to_owned(),
                "--profile-file".to_owned(),
                profile_arg.clone(),
            ],
            &mut backend,
        )
        .unwrap();
        run(
            &[
                "profiles".to_owned(),
                "set".to_owned(),
                "app".to_owned(),
                r"C:\Games\Game.EXE".to_owned(),
                "low_latency_mode".to_owned(),
                "ultra".to_owned(),
                "--profile-file".to_owned(),
                profile_arg.clone(),
            ],
            &mut backend,
        )
        .unwrap();
        let effective = run(
            &[
                "profiles".to_owned(),
                "effective".to_owned(),
                r"D:\Other\GAME.exe".to_owned(),
                "--profile-file".to_owned(),
                profile_arg.clone(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(effective.contains("game.exe"));
        assert!(effective.contains("low_latency_mode=ultra [application override]"));
        let apps = run(
            &[
                "profiles".to_owned(),
                "list-apps".to_owned(),
                "--profile-file".to_owned(),
                profile_arg.clone(),
            ],
            &mut backend,
        )
        .unwrap();
        assert_eq!(apps, "game.exe (1 setting(s))\n");
        let json = run(
            &[
                "profiles".to_owned(),
                "effective".to_owned(),
                "GAME.exe".to_owned(),
                "--profile-file".to_owned(),
                profile_arg.clone(),
                "--json".to_owned(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(json.contains("\"origin\":\"application_override\""));
        assert!(json.contains("\"vertical_sync\":{\"value\":\"on\",\"origin\":\"global\"}"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn diagnostic_bundle_contains_read_only_sections_and_can_export() {
        let mut backend = MockBackend::default();
        let path =
            std::env::temp_dir().join(format!("nvdriver-cpl-diag-{}.json", std::process::id()));
        let output = run(
            &[
                "diag".to_owned(),
                "bundle".to_owned(),
                "--out".to_owned(),
                path.to_string_lossy().into_owned(),
                "--json".to_owned(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(output.contains("\"command\":\"diag\""));
        assert!(output.contains(
            "\"cuda_uva_range\":{\"va_start\":1099511627776,\"va_end\":123145302310912}"
        ));
        assert!(output.contains("\"adapters\":["));
        assert!(output.contains("\"telemetry\":["));
        assert!(output.contains("\"display_topology\":{"));
        assert!(output.contains("\"profiles\":{"));
        assert!(output.contains("\"schema_version\":3"));
        assert!(output.contains("\"cp_version\":"));
        assert!(output.contains("\"backend_kind\":\"mock\""));
        assert!(output.contains("\"ccd_adapters\":["));
        assert!(output.contains("\"unlocks\":[{\"adapter_id\":1536,"));
        assert!(output.contains("\"os_build\":null"));
        assert!(output.contains("\"driver_health\":null"));
        assert!(output.contains("\"manifest\":{"));
        assert!(output.contains("\"redactions_applied\":0"));
        let saved = std::fs::read_to_string(&path).unwrap();
        assert_eq!(saved, output);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn driver_health_cli_is_mock_only_read_only_and_typed() {
        let mut backend = MockBackend::default();
        let before = backend.tuning_state(0x0600).unwrap();
        let text = run(&["driver".to_owned(), "health".to_owned()], &mut backend).unwrap();
        assert!(text.contains(
            "Driver health assessment (source: mock; read-only model; nothing was executed)"
        ));
        assert!(text.contains("State: driver_active"));
        assert!(text.contains("Safe boot: normal (injected input"));
        assert!(text.contains("registry read not performed"));
        assert!(text.contains("Mutating actions taken: false; guidance only: true"));
        let basic_text = run(
            &[
                "driver".to_owned(),
                "health".to_owned(),
                "--scenario".to_owned(),
                "basic-display".to_owned(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(basic_text.contains("State: basic_display_fallback"));
        assert!(basic_text.contains("copyable command (not executed): pnputil "));

        let json = run(
            &[
                "driver".to_owned(),
                "health".to_owned(),
                "--scenario".to_owned(),
                "basic-display".to_owned(),
                "--json".to_owned(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(json.contains("\"command\":\"driver\""));
        assert!(json.contains("\"action\":\"health\""));
        assert!(json.contains("\"state\":\"basic_display_fallback\""));
        assert!(json.contains("\"mutating_actions_taken\":false"));
        assert!(json.contains("\"guidance_only\":true"));
        assert!(json.contains("\"allow_driver_debug_in_safe_mode\":false"));
        assert!(json.contains("basic_display_recovery"));
        assert!(json.contains("pnputil /disable-device <device-instance-id>"));
        assert_eq!(backend.tuning_state(0x0600).unwrap(), before);

        let safe = run(
            &[
                "driver".into(),
                "health".into(),
                "--scenario".into(),
                "safe-mode".into(),
                "--problem-code".into(),
                "22".into(),
                "--json".into(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(safe.contains("\"state\":\"safe_mode_basic_display\""));
        assert!(
            safe.contains("\"safe_boot_detection\":\"injected_input_registry_read_not_performed\"")
        );
        assert!(safe.contains("safe_mode_do_not_debug"));
        assert_eq!(backend.tuning_state(0x0600).unwrap(), before);

        let override_safe = run(
            &[
                "driver".into(),
                "health".into(),
                "--safe-boot".into(),
                "network".into(),
                "--json".into(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(override_safe.contains("\"safe_boot\":\"network\""));
        assert!(override_safe.contains("\"state\":\"safe_mode_driver_reported\""));
        assert!(override_safe.contains("safe_mode_do_not_debug"));

        assert!(run(
            &[
                "driver".into(),
                "health".into(),
                "--scenario".into(),
                "nope".into()
            ],
            &mut backend
        )
        .is_err());
        assert!(run(
            &["driver".into(), "health".into(), "--bogus".into()],
            &mut backend
        )
        .is_err());
        assert!(run(&["driver".into()], &mut backend).is_err());
    }

    #[test]
    fn scanout_status_keeps_paths_from_other_adapters_when_nvadmin_fails() {
        let mut backend = MockBackend::default();
        backend.fail_enumeration = true;
        let output = run(
            &["display".into(), "scanout-status".into(), "--json".into()],
            &mut backend,
        )
        .unwrap();
        assert!(output.contains("\"adapters\":[]"));
        assert!(output.contains("\"adapter_luid\":\"0x0000000000000001\",\"active_path_count\":1"));
        assert!(output.contains("\"adapter_luid\":\"0x0000000000000002\",\"active_path_count\":0"));
        assert!(output.contains("\"active\":false,\"target_available\":false"));
        assert!(output.contains("NvAdmin unavailable (test)"));
        let bundle = run(&["diag".into(), "--json".into()], &mut backend).unwrap();
        assert!(bundle.contains("\"telemetry\":[]"));
        assert!(bundle.contains("\"ccd_adapters\":["));
        assert!(bundle.contains("NvAdmin unavailable (test)"));
    }

    #[test]
    fn status_and_adapter_arguments_are_checked() {
        let mut backend = MockBackend::default();
        let status = run(
            &[
                "diag".into(),
                "status".into(),
                "ntstatus".into(),
                "0XC000000D".into(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(status.contains("STATUS_INVALID_PARAMETER"));
        let status = run(
            &[
                "diag".into(),
                "status".into(),
                "nv_status".into(),
                "123456".into(),
                "--json".into(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(status.contains("\"name\":null,\"verified\":false"));
        let error = run(&["telemetry".into(), "0xffff".into()], &mut backend).unwrap_err();
        assert_eq!(error, "unknown adapter id 0xffff");
    }

    #[test]
    fn display_apply_is_dry_run_without_confirm_and_guarded_when_confirmed() {
        let mut backend = MockBackend::default();
        let dry = run(
            &[
                "display".to_owned(),
                "apply".to_owned(),
                "2560x1440@144".to_owned(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(dry.contains("validated only"));
        let confirmed = run(
            &[
                "display".to_owned(),
                "apply".to_owned(),
                "2560x1440@144".to_owned(),
                "--confirm".to_owned(),
            ],
            &mut backend,
        )
        .unwrap();
        assert!(confirmed.contains("applied to the mock backend"));
    }

    #[test]
    fn offline_model_commands_have_text_and_typed_json_outputs() {
        let mut backend = MockBackend::default();
        for command in ["policy", "video", "memory", "bar-init"] {
            let text = run(&[command.to_owned()], &mut backend);
            assert!(text.is_ok());
            let json = run(&[command.to_owned(), "--json".to_owned()], &mut backend);
            assert!(json.is_ok());
            let output = json.unwrap_or_default();
            assert!(output.contains("synthetic_offline_model"));
            assert!(output.contains("\"per_sku_verified\":false") || command == "bar-init");
        }
        let video =
            run(&["video".to_owned(), "--json".to_owned()], &mut backend).unwrap_or_default();
        assert!(video.contains("\"nvenc_sessions_max\":65535"));
        let memory =
            run(&["memory".to_owned(), "--json".to_owned()], &mut backend).unwrap_or_default();
        assert!(memory.contains("\"fallback_bar1_bytes\":268435456"));
    }

    #[test]
    fn display_models_and_taskmgr_mark_all_synthetic_or_unavailable_values() {
        let mut backend = MockBackend::default();
        let display = run(
            &[
                "display".to_owned(),
                "models".to_owned(),
                "--json".to_owned(),
            ],
            &mut backend,
        )
        .unwrap_or_default();
        assert!(display.contains("\"edid\":{"));
        assert!(display.contains("\"vidpn_model\":{"));
        assert!(display.contains("\"head_readback\":{\"known_hardware_values\":false}"));
        assert!(display.contains("\"hardware_detected\":false"));

        let taskmgr =
            run(&["taskmgr".to_owned(), "--json".to_owned()], &mut backend).unwrap_or_default();
        assert!(taskmgr.contains("\"segments\":["));
        assert!(taskmgr.contains("local_invisible_model_region"));
        assert!(taskmgr.contains("\"nodes\":["));
        assert!(taskmgr.contains("\"driver_caps_node_count_model\":6"));
        assert!(taskmgr.contains("\"node_candidate_count\":8"));
        assert!(taskmgr
            .contains("\"ordinal\":5,\"name\":\"Video Encode\",\"within_driver_caps_count\":true"));
        assert!(taskmgr
            .contains("\"ordinal\":6,\"name\":\"Copy 1\",\"within_driver_caps_count\":false"));
        assert!(taskmgr.contains("\"perfdata\":{"));
        assert!(taskmgr.contains("\"runtime_utilization_available\":false"));
        assert!(taskmgr.contains("\"used_bytes\":null"));
        assert!(taskmgr.contains("\"adapter_id\":1536"));
        assert!(taskmgr.contains("\"source\":\"mock_backend\""));
        assert!(taskmgr.contains("\"gpu_util_is_per_engine_vidsch\":false"));
        assert!(taskmgr.contains("\"gpu_util_pct\":14"));

        let text = run(&["taskmgr".to_owned()], &mut backend).unwrap_or_default();
        assert!(text.contains("Driver-caps node-count model: 6"));
        assert!(
            text.contains("Node candidate 6: Copy 1; within driver-caps count: no (model-only)")
        );
        assert!(text.contains("Backend telemetry for adapter 0x600 (mock)"));
        assert!(text.contains("total GPU utilization: 14"));
    }

    #[test]
    fn display_status_reports_only_supplied_ccd_klog_and_edid_facts() {
        let mut backend = MockBackend::default();
        let root = std::env::temp_dir();
        let stem = format!("nvdriver-cpl-display-status-{}", std::process::id());
        let klog_path = root.join(format!("{stem}.log"));
        let edid_path = root.join(format!("{stem}.edid"));
        let klog = b"EvoAct a=0x0 b=0x800 c=0x0 d=0x0\nEvoHead a=0x0 b=0x800 c=0x8 d=0x1\nEvoHeadLk a=0x0 b=0x00000014 c=0x1 d=0x00001234\nAmpEdid a=0xb b=0x0 c=0x0 d=0x80\nAmpEdOk a=0x1 b=0x0 c=0x0 d=0x0\nTdrRst a=0x0 b=0x0 c=0x0 d=0x0\nTdrPlan a=0x1 b=0x2 c=0x0 d=0x0\n";
        let mut edid = [0u8; 128];
        nv_win_core::gpu::display::dcb::build_default_4k_edid(&mut edid);
        assert!(std::fs::write(&klog_path, klog).is_ok());
        assert!(std::fs::write(&edid_path, edid).is_ok());
        let output = run(
            &[
                "display".to_owned(),
                "status".to_owned(),
                klog_path.to_string_lossy().into_owned(),
                "--edid".to_owned(),
                edid_path.to_string_lossy().into_owned(),
                "--json".to_owned(),
            ],
            &mut backend,
        )
        .unwrap_or_default();
        assert!(output.contains("\"expected_display_id\":2048"));
        assert!(output.contains("\"kmd_active_display_id\":2048"));
        assert!(output.contains("\"bandwidth_code\":20"));
        assert!(output.contains("\"lane_count\":null"));
        assert!(output.contains("\"vblank\":{\"counter\":4660,\"last_hardware_timestamp\":null}"));
        assert!(output.contains("\"checksum_valid\":true"));
        assert!(output.contains("\"tdr_reset_records\":1"));
        assert!(output.contains("\"tdr_plan_records\":1"));
        assert!(output.contains("\"app_hang\":null"));
        assert!(output.contains("\"pixel_format\":\"unknown\""));

        let text =
            run(&["display".to_owned(), "status".to_owned()], &mut backend).unwrap_or_default();
        assert!(text.contains("Guest klog evidence: not supplied"));
        assert!(text.contains("vblank, flip tokens, AppHang, and TDR: UNKNOWN"));
        let _ = std::fs::remove_file(klog_path);
        let _ = std::fs::remove_file(edid_path);
    }
}
