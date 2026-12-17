//! JSON section renderers for the v3 bundle (redaction via `Emitter`).

use crate::backend::Telemetry;
use crate::display::{DisplayTopology, PixelFormat};
use crate::driver_health::Source;
use crate::json::quote;
use crate::profiles::{ProfileSet, SettingOrigin};
use crate::win_ccd::ScanoutPaths;

use super::inputs::{DriverStoreInventorySummary, StagedPackageSummary, VmEvidenceSummary};
use super::redaction::Redactor;

pub(crate) struct Emitter<'a> {
    pub(crate) redactor: &'a Redactor,
    pub(crate) count: usize,
}

impl Emitter<'_> {
    pub(crate) fn q(&mut self, value: &str) -> String {
        let (redacted, count) = self.redactor.redact(value);
        self.count += count;
        quote(&redacted)
    }

    pub(crate) fn q_opt(&mut self, value: Option<&str>) -> String {
        match value {
            Some(value) => self.q(value),
            None => "null".to_owned(),
        }
    }
}

pub(crate) fn number(value: Option<u32>) -> String {
    value.map_or_else(|| "null".to_owned(), |value| value.to_string())
}

pub(crate) fn opt_bool(value: Option<bool>) -> String {
    value.map_or_else(|| "null".to_owned(), |value| value.to_string())
}

pub(crate) fn telemetry_object(t: Telemetry) -> String {
    format!(
        "{{\"temp_c\":{},\"power_mw\":{},\"power_limit_mw\":{},\"fan_pct\":{},\"sm_clock_mhz\":{},\"mem_clock_mhz\":{},\"vram_used_mb\":{},\"vram_total_mb\":{},\"pstate\":{},\"gpu_util_pct\":{},\"mem_util_pct\":{},\"enc_util_pct\":{},\"dec_util_pct\":{},\"nvenc_sessions_max\":{}}}",
        number(t.temp_c),
        number(t.power_mw),
        number(t.power_limit_mw),
        number(t.fan_pct),
        number(t.sm_clock_mhz),
        number(t.mem_clock_mhz),
        number(t.vram_used_mb),
        number(t.vram_total_mb),
        number(t.pstate),
        number(t.gpu_util_pct),
        number(t.mem_util_pct),
        number(t.enc_util_pct),
        number(t.dec_util_pct),
        number(t.nvenc_sessions_max)
    )
}

pub(crate) fn render_topology(topology: &DisplayTopology, emitter: &mut Emitter<'_>) -> String {
    let sources = topology
        .sources
        .iter()
        .map(|source| {
            let format = match source.mode.format {
                PixelFormat::Rgb8 => "Rgb8",
                PixelFormat::Rgb10 => "Rgb10",
                PixelFormat::ScRgb16Float => "ScRgb16Float",
                PixelFormat::Other(_) => "Other",
            };
            format!(
                "{{\"source_id\":{},\"target_id\":{},\"name\":{},\"active\":{},\"width\":{},\"height\":{},\"refresh_num\":{},\"refresh_den\":{},\"format\":{},\"hdr_enabled\":{},\"vrr_enabled\":{},\"advanced_color_supported\":{},\"advanced_color_enabled\":{},\"wide_color_enforced\":{},\"bits_per_color_channel\":{}}}",
                source.source_id,
                source.target_id,
                emitter.q(&source.name),
                source.active,
                source.mode.width,
                source.mode.height,
                source.mode.refresh_num,
                source.mode.refresh_den,
                quote(format),
                source.hdr_enabled,
                source.vrr_enabled,
                opt_bool(source.advanced_color_supported),
                opt_bool(source.advanced_color_enabled),
                opt_bool(source.wide_color_enforced),
                number(source.bits_per_color_channel),
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let target_ids = topology
        .sources
        .iter()
        .map(|source| source.target_id)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(|target| target.to_string())
        .collect::<Vec<_>>()
        .join(",");
    let paths = topology
        .sources
        .iter()
        .map(|source| {
            format!(
                "{{\"source_id\":{},\"target_id\":{},\"active\":{}}}",
                source.source_id, source.target_id, source.active
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("{{\"sources\":[{sources}],\"targets\":[{target_ids}],\"paths\":[{paths}]}}")
}

pub(crate) fn render_scanout(paths: &ScanoutPaths, emitter: &mut Emitter<'_>) -> String {
    let groups = paths
        .iter()
        .map(|(luid, entries)| {
            let active = entries.iter().filter(|path| path.active()).count();
            let paths_json = entries
                .iter()
                .map(|path| {
                    let monitor = match path.monitor_name.as_deref() {
                        Some(name) => emitter.q(name),
                        None => "null".to_owned(),
                    };
                    format!(
                        "{{\"source_luid\":{},\"target_luid\":{},\"source_id\":{},\"target_id\":{},\"active\":{},\"target_available\":{},\"path_flags\":{},\"source_status_flags\":{},\"target_status_flags\":{},\"monitor_name\":{monitor}}}",
                        quote(&format!("{:#018x}", path.source_luid)),
                        quote(&format!("{:#018x}", path.target_luid)),
                        path.source_id,
                        path.target_id,
                        path.active(),
                        path.target_available,
                        path.flags,
                        path.source_status_flags,
                        path.target_status_flags,
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!(
                "{{\"adapter_luid\":{},\"active_path_count\":{active},\"inactive_path_count\":{},\"paths\":[{paths_json}]}}",
                quote(&format!("{luid:#018x}")),
                entries.len() - active
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("[{groups}]")
}

pub(crate) fn render_settings(
    values: &std::collections::BTreeMap<String, String>,
    emitter: &mut Emitter<'_>,
) -> String {
    format!(
        "{{{}}}",
        values
            .iter()
            .map(|(key, value)| format!("{}:{}", emitter.q(key), emitter.q(value)))
            .collect::<Vec<_>>()
            .join(",")
    )
}

pub(crate) fn render_apps(
    values: &std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
    emitter: &mut Emitter<'_>,
) -> String {
    format!(
        "{{{}}}",
        values
            .iter()
            .map(|(key, settings)| format!(
                "{}:{}",
                emitter.q(key),
                render_settings(settings, emitter)
            ))
            .collect::<Vec<_>>()
            .join(",")
    )
}

pub(crate) fn render_profiles(profiles: &ProfileSet, emitter: &mut Emitter<'_>) -> String {
    format!(
        "{{\"global\":{},\"applications\":{}}}",
        render_settings(&profiles.global, emitter),
        render_apps(&profiles.applications, emitter)
    )
}

pub(crate) fn render_effective_profiles(
    profiles: &ProfileSet,
    emitter: &mut Emitter<'_>,
) -> String {
    let entries = profiles
        .applications
        .keys()
        .filter_map(|application| profiles.resolve_effective(application).ok())
        .map(|(application, resolved)| {
            let settings = resolved
                .iter()
                .map(|(key, setting)| {
                    let origin = match setting.origin {
                        SettingOrigin::Global => "global",
                        SettingOrigin::Application => "application_override",
                    };
                    format!(
                        "{}:{{\"value\":{},\"origin\":{}}}",
                        emitter.q(key),
                        emitter.q(&setting.value),
                        quote(origin)
                    )
                })
                .collect::<Vec<_>>()
                .join(",");
            format!(
                "{{\"application\":{},\"settings\":{{{settings}}}}}",
                emitter.q(&application)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!("[{entries}]")
}

pub(crate) fn render_driver_store(
    store: &DriverStoreInventorySummary,
    emitter: &mut Emitter<'_>,
) -> String {
    let packages = store
        .packages
        .iter()
        .map(|package| {
            let provider = emitter.q_opt(package.provider.as_deref());
            let version = emitter.q_opt(package.version.as_deref());
            let date = emitter.q_opt(package.date.as_deref());
            format!(
                "{{\"published_name\":{},\"provider\":{provider},\"version\":{version},\"date\":{date},\"loaded\":{}}}",
                emitter.q(&package.published_name),
                opt_bool(package.loaded)
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"source\":{},\"package_count\":{},\"packages\":[{packages}]}}",
        quote(store.source.label()),
        store.packages.len()
    )
}

pub(crate) fn render_staged_package(
    package: &StagedPackageSummary,
    emitter: &mut Emitter<'_>,
) -> String {
    let package_path = emitter.q_opt(package.package_path.as_deref());
    let inf_name = emitter.q_opt(package.inf_name.as_deref());
    let files = package
        .files
        .iter()
        .map(|file| {
            let digest = emitter.q_opt(file.digest.as_deref());
            let algorithm = emitter.q_opt(file.digest_algorithm.as_deref());
            format!(
                "{{\"name\":{},\"size_bytes\":{},\"digest\":{digest},\"digest_algorithm\":{algorithm}}}",
                emitter.q(&file.name),
                file.size_bytes
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"source\":{},\"package_path\":{package_path},\"inf_name\":{inf_name},\"files\":[{files}]}}",
        quote(package.source.label())
    )
}

pub(crate) fn render_vm_evidence(summary: &VmEvidenceSummary, emitter: &mut Emitter<'_>) -> String {
    format!(
        "{{\"source\":{},\"total_records\":{},\"parsed_records\":{},\"malformed_records\":{},\"ring_saturated\":{},\"wraparound_suspected\":{},\"gate_reached\":{},\"start_device_seen\":{},\"overall_verdict\":{},\"tag_count\":{},\"bounded\":{}}}",
        quote(summary.source.label()),
        summary.total_records,
        summary.parsed_records,
        summary.malformed_records,
        summary.ring_saturated,
        summary.wraparound_suspected,
        summary
            .gate_reached
            .map_or_else(|| "null".to_owned(), |value| value.to_string()),
        summary.start_device_seen,
        emitter.q(&summary.overall_verdict),
        summary.tag_count,
        summary.bounded
    )
}

pub(crate) fn render_string_array(values: &[String], emitter: &mut Emitter<'_>) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|value| emitter.q(value))
            .collect::<Vec<_>>()
            .join(",")
    )
}

pub(crate) fn render_manifest(
    backend_source: &'static str,
    health_source: Option<&'static str>,
    os_build_source: Option<&'static str>,
    driver_store_source: Option<&'static str>,
    staged_package_source: Option<&'static str>,
    vm_evidence_source: Option<&'static str>,
) -> String {
    fn label(source: Option<&'static str>) -> &'static str {
        source.unwrap_or(Source::Unavailable.label())
    }
    format!(
        "{{\"adapters\":{},\"telemetry\":{},\"unlocks\":{},\"display_topology\":{},\"ccd_adapters\":{},\"errors\":{},\"profiles\":\"local_profile_file\",\"effective_profiles\":\"local_profile_file\",\"os_build\":{},\"driver_health\":{},\"driver_store\":{},\"staged_package\":{},\"vm_evidence\":{}}}",
        quote(backend_source),
        quote(backend_source),
        quote(backend_source),
        quote(backend_source),
        quote(backend_source),
        quote(backend_source),
        quote(label(os_build_source)),
        quote(label(health_source)),
        quote(label(driver_store_source)),
        quote(label(staged_package_source)),
        quote(label(vm_evidence_source))
    )
}
