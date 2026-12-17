use super::*;

pub(super) fn gpu_status(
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

pub(super) fn unlocks(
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

pub(super) fn tuning(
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

pub(super) fn parse_tuning_request(parameters: &[String]) -> Result<TuningRequest, String> {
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
