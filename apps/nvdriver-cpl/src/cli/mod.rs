use std::path::PathBuf;

use crate::backend::{AdapterInfo, BackendError, GpuControlBackend, Telemetry, TuningRequest};
use crate::display::{format_mode, DisplayTopology};
use crate::profiles::{ProfileSet, TuningRollback};
use nv_win_abi::wddm::{IOCTL_NV_ADMIN_ENUM_ADAPTERS, IOCTL_NV_ADMIN_ESCAPE, NVL_ESC_HEADER_BYTES};

const PROFILE_FILE: &str = ".nvdriver-cpl-profiles.ini";

mod common;
mod diag;
mod display;
mod driver;
mod frame_stats;
mod help;
mod hlk;
mod hud;
mod info;
mod offline;
mod profiles;
mod status;
mod taskmgr;
mod telemetry;
mod vm_evidence;

use common::*;
use diag::*;
use display::*;
use driver::*;
use frame_stats::*;
use help::*;
use hlk::*;
use hud::*;
use info::*;
use offline::*;
use profiles::*;
use status::*;
use taskmgr::*;
use telemetry::*;
use vm_evidence::*;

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
        && filtered
            .get(1)
            .is_some_and(|argument| argument == "history")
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
                let (adapter_id, history) = collect_telemetry_history(backend, &args[1..])?;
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

#[cfg(test)]
mod tests;
