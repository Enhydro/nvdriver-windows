use super::*;

pub(super) fn display(
    backend: &mut dyn GpuControlBackend,
    args: &[String],
) -> Result<String, String> {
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

pub(super) fn display_status(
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

pub(super) fn parse_display_plan(
    args: &[String],
) -> Result<crate::display::DisplayModePlan, String> {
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

pub(super) fn parse_mpo_planes(args: &[String]) -> Result<usize, String> {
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

pub(super) fn display_audio(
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

pub(super) fn perform_display_apply(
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

pub(super) fn render_topology(
    topology: &DisplayTopology,
    validate: bool,
) -> Result<String, String> {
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
