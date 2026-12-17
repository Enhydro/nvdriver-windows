use super::*;

pub(super) fn profile_path_default() -> PathBuf {
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(PROFILE_FILE)
}

pub(super) fn profiles(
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

pub(super) fn render_profile_diff(left: &ProfileSet, right: &ProfileSet) -> String {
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

pub(super) fn append_settings_diff(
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

pub(super) fn profile_picker_rows(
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

pub(super) fn render_picker(rows: &[crate::app_picker::PickerRow]) -> String {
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

pub(super) fn render_profiles(profiles: &ProfileSet) -> String {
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

pub(super) fn profile_path() -> PathBuf {
    std::env::current_dir()
        .unwrap_or_else(|_| PathBuf::from("."))
        .join(PROFILE_FILE)
}

pub(super) fn load_profiles(path: &std::path::Path) -> Result<ProfileSet, String> {
    match std::fs::read_to_string(path) {
        Ok(contents) => ProfileSet::parse(&contents).map_err(|error| error.to_string()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(ProfileSet::default()),
        Err(error) => Err(format!("read {}: {error}", path.display())),
    }
}

pub(super) fn save_profiles(path: &std::path::Path, profiles: &ProfileSet) -> Result<(), String> {
    let temporary = path.with_extension(format!("ini.tmp-{}", std::process::id()));
    std::fs::write(&temporary, profiles.serialize())
        .map_err(|error| format!("write {}: {error}", temporary.display()))?;
    std::fs::rename(&temporary, path)
        .map_err(|error| format!("replace {}: {error}", path.display()))
}
