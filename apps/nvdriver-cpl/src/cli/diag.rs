use super::*;

pub(super) fn diagnostic(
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

pub(super) fn scanout_report(
    backend: &mut dyn GpuControlBackend,
    args: &[String],
) -> Result<crate::diagnostics::ScanoutReport, String> {
    if args.len() != 1 {
        return Err("usage: display scanout-status [--json]".to_owned());
    }
    Ok(crate::diagnostics::ScanoutReport::collect(backend))
}
