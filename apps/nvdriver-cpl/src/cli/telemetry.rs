use super::*;

pub(super) fn telemetry(
    backend: &mut dyn GpuControlBackend,
    adapter_arg: Option<&String>,
) -> Result<String, String> {
    let adapter_id = resolve_adapter(backend, adapter_arg)?;
    let value = backend.telemetry(adapter_id).map_err(display_error)?;
    Ok(format_telemetry(adapter_id, value))
}

pub(super) fn collect_telemetry_history(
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

pub(super) fn format_telemetry(adapter_id: u32, value: Telemetry) -> String {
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
