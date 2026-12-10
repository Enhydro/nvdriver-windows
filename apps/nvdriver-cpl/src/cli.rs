use std::path::PathBuf;

use crate::backend::{AdapterInfo, BackendError, GpuControlBackend, Telemetry, TuningRequest};
use crate::display::{format_mode, DisplayTopology};
use crate::profiles::{ProfileSet, TuningRollback};
use nv_win_abi::wddm::{IOCTL_NV_ADMIN_ENUM_ADAPTERS, IOCTL_NV_ADMIN_ESCAPE, NVL_ESC_HEADER_BYTES};

const PROFILE_FILE: &str = ".nvdriver-cpl-profiles.ini";

pub fn run(args: &[String], backend: &mut dyn GpuControlBackend) -> Result<String, String> {
    let mut filtered = Vec::with_capacity(args.len());
    let mut profile_file = None;
    let mut json = false;
    let mut index = 0;
    while index < args.len() {
        if args[index] == "--json" {
            json = true;
            index += 1;
        } else if args[index] == "--profile-file" {
            let Some(path) = args.get(index + 1) else {
                return Err("--profile-file requires a path".to_owned());
            };
            profile_file = Some(PathBuf::from(path));
            index += 2;
        } else {
            filtered.push(args[index].clone());
            index += 1;
        }
    }
    let command = filtered.first().map(String::as_str).unwrap_or("help");
    if json {
        return typed_json(command, &filtered[1..], backend, profile_file.as_deref());
    }
    let result = match command {
        "help" | "--help" | "-h" => Ok(help()),
        "info" => info(backend),
        "telemetry" => telemetry(backend, filtered.get(1)),
        "display" => display(backend, &filtered[1..]),
        "profiles" => profiles(&filtered[1..], profile_file.as_deref()),
        "unlocks" => unlocks(backend, filtered.get(1)),
        "tuning" => tuning(backend, filtered.get(1), &filtered[2..]),
        other => Err(format!("unknown command {other:?}\n\n{}", help())),
    }?;
    Ok(result)
}

fn typed_json(
    command: &str,
    args: &[String],
    backend: &mut dyn GpuControlBackend,
    profile_path: Option<&std::path::Path>,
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
            let id = resolve_adapter(backend, args.first())?;
            Ok(crate::json::telemetry(
                id,
                backend.telemetry(id).map_err(display_error)?,
            ))
        }
        "display" => {
            if args.first().is_some_and(|a| a == "check") {
                let plan = parse_display_plan(args)?;
                let body = format!("{{\"command\":\"display\",\"ok\":true,\"writes_enabled\":false,\"mode_plan\":{{\"width\":{},\"height\":{},\"refresh_hz\":{},\"format\":{},\"hdr10\":{},\"wide_color\":{},\"vrr\":{}", plan.mode.width,plan.mode.height,plan.mode.refresh_num,crate::json::quote(match plan.mode.format { crate::display::PixelFormat::Rgb8=>"Rgb8",crate::display::PixelFormat::Rgb10=>"Rgb10",crate::display::PixelFormat::ScRgb16Float=>"ScRgb16Float",crate::display::PixelFormat::Other(_)=>"Other"}),plan.hdr10,plan.wide_color,plan.vrr);
                return Ok(format!("{body}}}}}\n"));
            }
            let topology = backend.display_topology().map_err(display_error)?;
            topology.validate().map_err(|e| e.to_string())?;
            Ok(crate::json::topology(&topology))
        }
        "profiles" => {
            let action = args.first().map(String::as_str).unwrap_or("list");
            profiles(args, profile_path)?;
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
            let id = resolve_adapter(backend, args.first())?;
            let adapter = backend
                .enumerate_adapters()
                .map_err(display_error)?
                .into_iter()
                .find(|adapter| adapter.adapter_id == id)
                .ok_or_else(|| format!("unknown adapter id {id:#x}"))?;
            let values = backend.unlock_status(id).map_err(display_error)?;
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

fn profile_path_default() -> PathBuf {
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(PROFILE_FILE)
}

fn help() -> String {
    [
        "nvdriver-cpl [--mock] [--json] <command> [--json]",
        "  info                          list NVIDIA adapters and driver details",
        "  telemetry [ADAPTER_ID]        read telemetry snapshot",
        "  display [validate|check MODE] show CCD topology or validate a read-only mode plan",
        "  profiles [list|schema|preset|reset|export|import|diff] inspect local profiles",
        "  profiles set global KEY VALUE",
        "  profiles set app EXE KEY VALUE",
        "  --profile-file PATH           select local profile persistence file",
        "  unlocks [ADAPTER_ID]          show supported-query and unavailable controls",
        "  tuning [show|check KEY=VALUE] inspect tuning state or validate a request",
        "  --mock                        select the deterministic offline mock backend",
        "",
        "Live tuning writes, raw RM commands, guessed escapes and display mode changes are disabled.",
    ].join("\n")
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
}

fn telemetry(
    backend: &mut dyn GpuControlBackend,
    adapter_arg: Option<&String>,
) -> Result<String, String> {
    let adapter_id = resolve_adapter(backend, adapter_arg)?;
    let value = backend.telemetry(adapter_id).map_err(display_error)?;
    Ok(format_telemetry(adapter_id, value))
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
    if args.first().is_some_and(|value| value == "check") {
        let plan = parse_display_plan(args)?;
        return Ok(format!(
            "Mode plan valid: {}. This is validation only; no display configuration was changed.\n",
            format_mode(plan.mode)
        ));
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

fn parse_display_plan(args: &[String]) -> Result<crate::display::DisplayModePlan, String> {
    if args.len() < 2 || args.len() > 4 {
        return Err("usage: display check WIDTHxHEIGHT@HZ [sdr|hdr10|wcg] [vrr=on|off]".to_owned());
    }
    let color = args
        .get(2)
        .filter(|value| !value.starts_with("vrr="))
        .map(String::as_str);
    let vrr = args.iter().find_map(|value| value.strip_prefix("vrr="));
    crate::display::parse_mode_plan(&args[1], color, vrr).map_err(|error| error.to_string())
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

fn profiles(args: &[String], selected_path: Option<&std::path::Path>) -> Result<String, String> {
    let path = selected_path
        .map(PathBuf::from)
        .unwrap_or_else(profile_path);
    let mut profile = load_profiles(&path)?;
    match args.first().map(String::as_str).unwrap_or("list") {
        "list" => Ok(render_profiles(&profile)),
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
    if let Some(value) = adapter_arg {
        return parse_adapter_id(value);
    }
    backend
        .enumerate_adapters()
        .map_err(display_error)?
        .first()
        .map(|adapter| adapter.adapter_id)
        .ok_or_else(|| "no adapter available".to_owned())
}

fn parse_adapter_id(value: &str) -> Result<u32, String> {
    let parsed = value.strip_prefix("0x").map_or_else(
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
}
