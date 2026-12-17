//! Pure diagnostics bundle v3: source-labelled export with redaction.
//!
//! The bundle extends the existing schema v2 sections with build identity,
//! optional CPL-1/CPL-5/vm-evidence sections (null when not supplied), a
//! section-to-source manifest, and a redaction pass over every exported
//! string value. Originals are never mutated: `render_redacted` clones and
//! redacts text into the output buffer only. No new backend query, no new
//! escape, no IPC, and no process spawn are added here.

use crate::backend::{AdapterInfo, BackendError, GpuControlBackend, Telemetry};
use crate::diagnostics::ScanoutReport;
use crate::display::{DisplayTopology, PixelFormat};
use crate::driver_health::HealthAssessment;
use crate::source::Source;
use crate::json::quote;
use crate::profiles::{ProfileSet, SettingOrigin};
use crate::win_ccd::ScanoutPaths;

/// Redaction configuration and path redaction helper.
///
/// Generic patterns cover Windows user-profile paths (`\Users\<name>`,
/// `\Documents and Settings\<name>`), Unix home paths (`/home/<name>`,
/// `/Users/<name>`), and UNC paths (`\\host\share`, `//host/share`).
/// Explicit `user_names` and `host_names` additionally redact matching path
/// segments case-insensitively. Redaction is idempotent: a second pass over
/// already-redacted text reports zero replacements.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Redactor {
    pub user_names: Vec<String>,
    pub host_names: Vec<String>,
}

impl Redactor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_names(
        user_names: impl IntoIterator<Item = String>,
        host_names: impl IntoIterator<Item = String>,
    ) -> Self {
        Self {
            user_names: user_names.into_iter().collect(),
            host_names: host_names.into_iter().collect(),
        }
    }

    /// Return `(redacted_text, replacements_applied)`.
    pub fn redact(&self, input: &str) -> (String, usize) {
        let (after_users, users_count) = replace_after_keywords(
            input,
            &["documents and settings", "users", "home"],
            "<user>",
        );
        let (after_unc, host_count) = replace_unc_hosts(&after_users, "<host>");
        let (after_known_users, known_users_count) =
            replace_exact_segments(&after_unc, &self.user_names, "<user>");
        let (after_known_hosts, known_hosts_count) =
            replace_exact_segments(&after_known_users, &self.host_names, "<host>");
        (
            after_known_hosts,
            users_count + host_count + known_users_count + known_hosts_count,
        )
    }
}

/// Redact one text value with the default pattern set.
pub fn redact_text(input: &str) -> (String, usize) {
    Redactor::default().redact(input)
}

/// Redact one text value with explicit user/host names as well.
pub fn redact_text_with_config(input: &str, redactor: &Redactor) -> (String, usize) {
    redactor.redact(input)
}

fn apply_replacements(input: &str, replacements: &[(usize, usize, &str)]) -> String {
    if replacements.is_empty() {
        return input.to_owned();
    }
    let mut output = String::with_capacity(input.len());
    let mut cursor = 0usize;
    for (start, end, token) in replacements {
        if *start < cursor {
            continue;
        }
        output.push_str(&input[cursor..*start]);
        output.push_str(token);
        cursor = *end;
    }
    output.push_str(&input[cursor..]);
    output
}

fn is_separator(byte: u8) -> bool {
    byte == b'/' || byte == b'\\'
}

fn is_segment_terminator(byte: u8) -> bool {
    matches!(
        byte,
        b';' | b'"' | b'\'' | b'<' | b'>' | b'|' | b'\r' | b'\n' | 0
    )
}

fn is_host_terminator(byte: u8) -> bool {
    is_segment_terminator(byte) || byte.is_ascii_whitespace()
}

fn replace_after_keywords(input: &str, keywords: &[&str], token: &str) -> (String, usize) {
    if input.is_empty() {
        return (String::new(), 0);
    }
    let lower = input.to_ascii_lowercase();
    let bytes = input.as_bytes();
    let mut replacements = Vec::new();
    let mut index = 0usize;
    while index < input.len() {
        if !input.is_char_boundary(index) {
            index += 1;
            continue;
        }
        let mut advanced = false;
        for keyword in keywords {
            if !lower[index..].starts_with(keyword) {
                continue;
            }
            if index > 0 && !is_separator(bytes[index - 1]) {
                continue;
            }
            let after = index + keyword.len();
            if after >= bytes.len() || !is_separator(bytes[after]) {
                continue;
            }
            let segment_start = after + 1;
            if segment_start >= bytes.len() || is_separator(bytes[segment_start]) {
                continue;
            }
            let mut segment_end = segment_start;
            while segment_end < bytes.len()
                && !is_separator(bytes[segment_end])
                && !is_segment_terminator(bytes[segment_end])
            {
                segment_end += 1;
            }
            if segment_end == segment_start {
                continue;
            }
            let segment = &input[segment_start..segment_end];
            if segment != token {
                replacements.push((segment_start, segment_end, token));
            }
            index = segment_end;
            advanced = true;
            break;
        }
        if !advanced {
            index += input[index..].chars().next().map_or(1, char::len_utf8);
        }
    }
    let count = replacements.len();
    (apply_replacements(input, &replacements), count)
}

fn replace_unc_hosts(input: &str, token: &str) -> (String, usize) {
    if input.is_empty() {
        return (String::new(), 0);
    }
    let bytes = input.as_bytes();
    let mut replacements = Vec::new();
    let mut index = 0usize;
    while index < input.len() {
        if !input.is_char_boundary(index) {
            index += 1;
            continue;
        }
        let rest = &bytes[index..];
        let double_backslash = rest.starts_with(b"\\\\");
        let double_slash = rest.starts_with(b"//");
        if !double_backslash && !double_slash {
            index += input[index..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        let previous = if index == 0 {
            None
        } else {
            Some(bytes[index - 1])
        };
        if double_slash
            && previous.is_some_and(|byte| {
                byte == b':' || byte == b'/' || byte == b'\\' || byte.is_ascii_alphanumeric()
            })
        {
            index += 1;
            continue;
        }
        if double_backslash && previous == Some(b'\\') {
            index += 1;
            continue;
        }
        let host_start = index + 2;
        if host_start >= bytes.len() {
            break;
        }
        let mut host_end = host_start;
        while host_end < bytes.len()
            && !is_separator(bytes[host_end])
            && !is_host_terminator(bytes[host_end])
        {
            host_end += 1;
        }
        if host_end == host_start {
            index = host_start;
            continue;
        }
        let host = &input[host_start..host_end];
        if host != token && host != "?" && host != "." {
            replacements.push((host_start, host_end, token));
        }
        index = host_end;
    }
    let count = replacements.len();
    (apply_replacements(input, &replacements), count)
}

fn replace_exact_segments(input: &str, names: &[String], token: &str) -> (String, usize) {
    if input.is_empty() || names.is_empty() {
        return (input.to_owned(), 0);
    }
    let bytes = input.as_bytes();
    let mut replacements = Vec::new();
    let mut index = 0usize;
    while index < bytes.len() {
        while index < bytes.len() && is_separator(bytes[index]) {
            index += 1;
        }
        let start = index;
        while index < bytes.len() && !is_separator(bytes[index]) {
            index += 1;
        }
        let end = index;
        if end == start {
            break;
        }
        let segment = &input[start..end];
        if segment != token
            && names
                .iter()
                .any(|name| !name.is_empty() && segment.eq_ignore_ascii_case(name))
        {
            replacements.push((start, end, token));
        }
    }
    let count = replacements.len();
    (apply_replacements(input, &replacements), count)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OsBuildInfo {
    pub source: Source,
    pub version: String,
    pub build: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverPackageSummary {
    pub published_name: String,
    pub provider: Option<String>,
    pub version: Option<String>,
    pub date: Option<String>,
    pub loaded: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverStoreInventorySummary {
    pub source: Source,
    pub packages: Vec<DriverPackageSummary>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagedPackageFile {
    pub name: String,
    pub size_bytes: u64,
    pub digest: Option<String>,
    pub digest_algorithm: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagedPackageSummary {
    pub source: Source,
    pub package_path: Option<String>,
    pub inf_name: Option<String>,
    pub files: Vec<StagedPackageFile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VmEvidenceSummary {
    pub source: Source,
    pub total_records: u32,
    pub parsed_records: u32,
    pub malformed_records: u32,
    pub ring_saturated: bool,
    pub wraparound_suspected: bool,
    pub gate_reached: Option<u32>,
    pub start_device_seen: bool,
    pub overall_verdict: String,
    pub tag_count: usize,
    pub bounded: bool,
}

impl VmEvidenceSummary {
    pub fn from_report(
        report: &nv_win_core::gpu::vm_evidence::VmEvidenceReport,
        source: Source,
    ) -> Self {
        use nv_win_core::gpu::vm_evidence::Verdict;
        let verdict = match report.overall {
            Verdict::Pass => "PASS",
            Verdict::Warn => "WARN",
            Verdict::Fail => "FAIL",
        };
        Self {
            source,
            total_records: report.total_records,
            parsed_records: report.parsed_records,
            malformed_records: report.malformed_records,
            ring_saturated: report.ring_saturated,
            wraparound_suspected: report.wraparound_suspected,
            gate_reached: report.gate_reached,
            start_device_seen: report.start_device_seen,
            overall_verdict: verdict.to_owned(),
            tag_count: report.tag_len,
            bounded: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticsV3Inputs {
    pub cp_version: String,
    pub os_build: Option<OsBuildInfo>,
    pub driver_health: Option<HealthAssessment>,
    pub driver_store: Option<DriverStoreInventorySummary>,
    pub staged_package: Option<StagedPackageSummary>,
    pub vm_evidence: Option<VmEvidenceSummary>,
}

impl Default for DiagnosticsV3Inputs {
    fn default() -> Self {
        Self {
            cp_version: env!("CARGO_PKG_VERSION").to_owned(),
            os_build: None,
            driver_health: None,
            driver_store: None,
            staged_package: None,
            vm_evidence: None,
        }
    }
}

/// Collected read-only diagnostics plus optional injected v3 sections.
///
/// The stored inputs are never mutated by rendering; redaction happens on
/// the serialized export copy only.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticsV3 {
    pub adapters: Vec<AdapterInfo>,
    pub telemetry: Vec<(u32, Option<Telemetry>)>,
    pub unlocks: Vec<(u32, Option<Vec<String>>)>,
    pub display_topology: Option<DisplayTopology>,
    pub ccd_adapters: Option<ScanoutPaths>,
    pub profiles: ProfileSet,
    pub errors: Vec<String>,
    pub backend_mock: bool,
    pub inputs: DiagnosticsV3Inputs,
}

fn optional<T>(
    label: &str,
    result: Result<T, BackendError>,
    errors: &mut Vec<String>,
) -> Option<T> {
    match result {
        Ok(value) => Some(value),
        Err(error) => {
            errors.push(format!("{label}: {error}"));
            None
        }
    }
}

impl DiagnosticsV3 {
    pub fn collect(
        backend: &mut dyn GpuControlBackend,
        profiles: &ProfileSet,
        inputs: &DiagnosticsV3Inputs,
    ) -> Self {
        let mut scanout = ScanoutReport::collect(backend);
        let mut telemetry_readings = Vec::with_capacity(scanout.adapters.len());
        let mut unlocks = Vec::with_capacity(scanout.adapters.len());
        for adapter in &scanout.adapters {
            let id = adapter.adapter_id;
            telemetry_readings.push((
                id,
                optional(
                    &format!("telemetry for adapter {id:#x}"),
                    backend.telemetry(id),
                    &mut scanout.errors,
                ),
            ));
            unlocks.push((
                id,
                optional(
                    &format!("unlocks for adapter {id:#x}"),
                    backend.unlock_status(id),
                    &mut scanout.errors,
                ),
            ));
        }
        let topology = optional(
            "display topology",
            backend.display_topology(),
            &mut scanout.errors,
        );
        Self {
            adapters: scanout.adapters,
            telemetry: telemetry_readings,
            unlocks,
            display_topology: topology,
            ccd_adapters: scanout.paths,
            profiles: profiles.clone(),
            errors: scanout.errors,
            backend_mock: backend.is_mock(),
            inputs: inputs.clone(),
        }
    }

    pub fn render_redacted(&self, redactor: &Redactor) -> String {
        self.render_redacted_with_count(redactor).0
    }

    /// Render the redacted export JSON and return `(json, redactions_applied)`.
    pub fn render_redacted_with_count(&self, redactor: &Redactor) -> (String, usize) {
        let mut emitter = Emitter { redactor, count: 0 };
        let backend_source = if self.backend_mock {
            Source::Mock
        } else {
            Source::BackendQuery
        };
        let cp_version = emitter.q(&self.inputs.cp_version);
        let backend_kind = if self.backend_mock { "mock" } else { "live" };
        let adapters = self.render_adapters(&mut emitter);
        let telemetry = self.render_telemetry();
        let topology = self.display_topology.as_ref().map_or_else(
            || "null".to_owned(),
            |value| render_topology(value, &mut emitter),
        );
        let ccd_adapters = self.ccd_adapters.as_ref().map_or_else(
            || "null".to_owned(),
            |value| render_scanout(value, &mut emitter),
        );
        let unlocks = self.render_unlocks(&mut emitter);
        let profiles = render_profiles(&self.profiles, &mut emitter);
        let effective_profiles = render_effective_profiles(&self.profiles, &mut emitter);
        let os_build = self.inputs.os_build.as_ref().map_or_else(
            || "null".to_owned(),
            |value| {
                format!(
                    "{{\"source\":{},\"version\":{},\"build\":{}}}",
                    quote(value.source.label()),
                    emitter.q(&value.version),
                    emitter.q(&value.build)
                )
            },
        );
        let driver_health = self.inputs.driver_health.as_ref().map_or_else(
            || "null".to_owned(),
            |assessment| {
                let mut encode = |value: &str| emitter.q(value);
                assessment.to_json_with(&mut encode)
            },
        );
        let driver_store = self.inputs.driver_store.as_ref().map_or_else(
            || "null".to_owned(),
            |store| render_driver_store(store, &mut emitter),
        );
        let staged_package = self.inputs.staged_package.as_ref().map_or_else(
            || "null".to_owned(),
            |package| render_staged_package(package, &mut emitter),
        );
        let vm_evidence = self.inputs.vm_evidence.as_ref().map_or_else(
            || "null".to_owned(),
            |summary| render_vm_evidence(summary, &mut emitter),
        );
        let errors = render_string_array(&self.errors, &mut emitter);
        let manifest = render_manifest(
            backend_source.label(),
            self.inputs
                .driver_health
                .as_ref()
                .map(|health| health.source.label()),
            self.inputs
                .os_build
                .as_ref()
                .map(|value| value.source.label()),
            self.inputs
                .driver_store
                .as_ref()
                .map(|value| value.source.label()),
            self.inputs
                .staged_package
                .as_ref()
                .map(|value| value.source.label()),
            self.inputs
                .vm_evidence
                .as_ref()
                .map(|value| value.source.label()),
        );
        let redactions_applied = emitter.count;
        let output = format!(
            "{{\"command\":\"diag\",\"ok\":true,\"schema_version\":3,\"cp_version\":{cp_version},\"backend_kind\":\"{backend_kind}\",\"adapters\":[{adapters}],\"telemetry\":[{telemetry}],\"display_topology\":{topology},\"ccd_adapters\":{ccd_adapters},\"unlocks\":[{unlocks}],\"profiles\":{profiles},\"effective_profiles\":{effective_profiles},\"os_build\":{os_build},\"driver_health\":{driver_health},\"driver_store\":{driver_store},\"staged_package\":{staged_package},\"vm_evidence\":{vm_evidence},\"errors\":{errors},\"manifest\":{manifest},\"redactions_applied\":{redactions_applied}}}\n"
        );
        (output, redactions_applied)
    }

    fn render_adapters(&self, emitter: &mut Emitter<'_>) -> String {
        self.adapters
            .iter()
            .map(|adapter| {
                let pci = adapter.pci_location.map_or_else(
                    || "null".to_owned(),
                    |pci| {
                        format!(
                            "{{\"domain\":{},\"bus\":{},\"device\":{}}}",
                            pci.domain, pci.bus, pci.device
                        )
                    },
                );
                let uva = adapter.cuda_uva_range.map_or_else(
                    || "null".to_owned(),
                    |range| {
                        format!(
                            "{{\"va_start\":{},\"va_end\":{}}}",
                            range.va_start, range.va_end
                        )
                    },
                );
                format!(
                    "{{\"adapter_id\":{},\"name\":{},\"driver_version\":{},\"branch\":{},\"vram_total_mb\":{},\"vram_free_mb\":{},\"pci_location\":{pci},\"rebar_state\":{},\"tcc_mode_state\":{},\"power_state\":{},\"nvenc_sessions_max\":{},\"feature_mask\":{},\"wddm_caps_mask\":{},\"cuda_api_version\":{},\"p2p_caps_mask\":{},\"cuda_uva_range\":{uva}}}",
                    adapter.adapter_id,
                    emitter.q(&adapter.name),
                    adapter.driver_version,
                    emitter.q(&adapter.branch),
                    number(adapter.vram_total_mb),
                    number(adapter.vram_free_mb),
                    number(adapter.rebar_state),
                    number(adapter.tcc_mode_state.map(u32::from)),
                    number(adapter.power_state.map(u32::from)),
                    number(adapter.nvenc_sessions_max),
                    number(adapter.feature_mask),
                    number(adapter.wddm_caps_mask),
                    number(adapter.cuda_api_version),
                    number(adapter.p2p_caps_mask),
                )
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    fn render_telemetry(&self) -> String {
        self.telemetry
            .iter()
            .map(|(id, value)| {
                format!(
                    "{{\"adapter_id\":{id},\"readings\":{}}}",
                    value.map_or_else(|| "null".to_owned(), telemetry_object)
                )
            })
            .collect::<Vec<_>>()
            .join(",")
    }

    fn render_unlocks(&self, emitter: &mut Emitter<'_>) -> String {
        self.unlocks
            .iter()
            .map(|(id, values)| {
                let controls = values.as_ref().map_or_else(
                    || "null".to_owned(),
                    |values| {
                        format!(
                            "[{}]",
                            values
                                .iter()
                                .map(|value| emitter.q(value))
                                .collect::<Vec<_>>()
                                .join(",")
                        )
                    },
                );
                format!("{{\"adapter_id\":{id},\"controls\":{controls}}}")
            })
            .collect::<Vec<_>>()
            .join(",")
    }
}

struct Emitter<'a> {
    redactor: &'a Redactor,
    count: usize,
}

impl Emitter<'_> {
    fn q(&mut self, value: &str) -> String {
        let (redacted, count) = self.redactor.redact(value);
        self.count += count;
        quote(&redacted)
    }

    fn q_opt(&mut self, value: Option<&str>) -> String {
        match value {
            Some(value) => self.q(value),
            None => "null".to_owned(),
        }
    }
}

fn number(value: Option<u32>) -> String {
    value.map_or_else(|| "null".to_owned(), |value| value.to_string())
}

fn opt_bool(value: Option<bool>) -> String {
    value.map_or_else(|| "null".to_owned(), |value| value.to_string())
}

fn telemetry_object(t: Telemetry) -> String {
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

fn render_topology(topology: &DisplayTopology, emitter: &mut Emitter<'_>) -> String {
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

fn render_scanout(paths: &ScanoutPaths, emitter: &mut Emitter<'_>) -> String {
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

fn render_settings(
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

fn render_apps(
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

fn render_profiles(profiles: &ProfileSet, emitter: &mut Emitter<'_>) -> String {
    format!(
        "{{\"global\":{},\"applications\":{}}}",
        render_settings(&profiles.global, emitter),
        render_apps(&profiles.applications, emitter)
    )
}

fn render_effective_profiles(profiles: &ProfileSet, emitter: &mut Emitter<'_>) -> String {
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

fn render_driver_store(store: &DriverStoreInventorySummary, emitter: &mut Emitter<'_>) -> String {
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

fn render_staged_package(package: &StagedPackageSummary, emitter: &mut Emitter<'_>) -> String {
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

fn render_vm_evidence(summary: &VmEvidenceSummary, emitter: &mut Emitter<'_>) -> String {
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

fn render_string_array(values: &[String], emitter: &mut Emitter<'_>) -> String {
    format!(
        "[{}]",
        values
            .iter()
            .map(|value| emitter.q(value))
            .collect::<Vec<_>>()
            .join(",")
    )
}

fn render_manifest(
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::MockBackend;
    use crate::driver_health::HealthInputs;
    use crate::profiles::ProfileSet;

    #[test]
    fn redacts_windows_user_profile_paths() {
        let (redacted, count) = redact_text(r"C:\Users\alice\AppData\Local\Temp\nvdriver.log");
        assert_eq!(redacted, r"C:\Users\<user>\AppData\Local\Temp\nvdriver.log");
        assert_eq!(count, 1);

        let (slash, count) = redact_text("C:/Users/Alice/Documents/report.txt");
        assert_eq!(slash, "C:/Users/<user>/Documents/report.txt");
        assert_eq!(count, 1);

        let (old, count) = redact_text(r"C:\Documents and Settings\bob\Local Settings\Temp\x.log");
        assert_eq!(
            old,
            r"C:\Documents and Settings\<user>\Local Settings\Temp\x.log"
        );
        assert_eq!(count, 1);

        let (device_path, count) = redact_text(r"\\?\C:\Users\alice\pkg\nvdriver_wddm.inf");
        assert_eq!(device_path, r"\\?\C:\Users\<user>\pkg\nvdriver_wddm.inf");
        assert_eq!(count, 1);
    }

    #[test]
    fn redacts_unix_and_macos_home_paths() {
        let (linux, count) = redact_text("/home/alice/Projects/nvdriver/out.log");
        assert_eq!(linux, "/home/<user>/Projects/nvdriver/out.log");
        assert_eq!(count, 1);

        let (macos, count) = redact_text("/Users/bob/Library/Logs/nvdriver.log");
        assert_eq!(macos, "/Users/<user>/Library/Logs/nvdriver.log");
        assert_eq!(count, 1);
    }

    #[test]
    fn redacts_unc_host_and_nested_user_profile() {
        let (redacted, count) =
            redact_text(r"\\FILESERVER\share\Users\alice\packages\nvdriver_wddm.inf");
        assert_eq!(
            redacted,
            r"\\<host>\share\Users\<user>\packages\nvdriver_wddm.inf"
        );
        assert_eq!(count, 2);

        let (forward, count) = redact_text("//FILESERVER/share/Users/alice/pkg");
        assert_eq!(forward, "//<host>/share/Users/<user>/pkg");
        assert_eq!(count, 2);

        // Device namespace prefixes are not hostnames.
        let (device, count) = redact_text(r"\\?\C:\Temp\file.txt");
        assert_eq!(device, r"\\?\C:\Temp\file.txt");
        assert_eq!(count, 0);

        // URLs are not UNC paths.
        let (url, count) = redact_text("https://example.com/home/alice");
        assert_eq!(url, "https://example.com/home/<user>");
        assert_eq!(count, 1);
    }

    #[test]
    fn redaction_is_idempotent_and_does_not_mutate_original() {
        let original =
            String::from(r"C:\Users\alice\AppData\Local\Temp\a.log and \\FILESERVER\share\b.txt");
        let before = original.clone();
        let (once, count) = redact_text(&original);
        assert_eq!(original, before);
        assert_eq!(count, 2);
        let (twice, second_count) = redact_text(&once);
        assert_eq!(once, twice);
        assert_eq!(second_count, 0);
        assert!(once.contains(r"C:\Users\<user>"));
        assert!(once.contains(r"\\<host>\share"));
    }

    #[test]
    fn redacts_explicit_user_and_host_path_segments_case_insensitively() {
        let redactor =
            Redactor::with_names(vec!["alice".to_owned()], vec!["workstation-01".to_owned()]);
        let original = r"D:\Profiles\Alice\Downloads\dump.bin; \\Workstation-01\c$\temp";
        let (redacted, count) = redactor.redact(original);
        assert_eq!(
            redacted,
            r"D:\Profiles\<user>\Downloads\dump.bin; \\<host>\c$\temp"
        );
        assert_eq!(count, 2);
        let (_, again) = redactor.redact(&redacted);
        assert_eq!(again, 0);
        assert_eq!(
            redactor.redact(original).0,
            redacted,
            "redaction must be deterministic"
        );
    }

    #[test]
    fn already_redacted_tokens_and_degenerate_paths_are_stable() {
        for (input, expected, expected_count) in [
            ("", "", 0),
            (r"C:\Users\<user>\file", r"C:\Users\<user>\file", 0),
            (r"C:\Users\", r"C:\Users\", 0),
            (
                r"\\<host>\share\Users\<user>",
                r"\\<host>\share\Users\<user>",
                0,
            ),
            ("/home/<user>", "/home/<user>", 0),
            ("/home/", "/home/", 0),
            ("//", "//", 0),
            (r"\\", r"\\", 0),
            (r"\\?\C:\Temp", r"\\?\C:\Temp", 0),
            ("C:\\Users\\a\\", r"C:\Users\<user>\", 1),
            ("C:\\Users\\公共\\file", r"C:\Users\<user>\file", 1),
            (r"C:\UsersGuide\alice", r"C:\UsersGuide\alice", 0),
        ] {
            let (redacted, count) = redact_text(input);
            assert_eq!(redacted, expected, "input {input:?}");
            assert_eq!(count, expected_count, "input {input:?}");
        }
    }

    #[test]
    fn redaction_handles_adversarial_and_non_path_text() {
        let inputs = [
            "no paths here",
            r"C:\Users\",
            r"\\server",
            r"\\server\",
            r"\\server\share",
            "////server////share",
            "C:/Users/a/b",
            "C:\\Users\\a\\\\b",
            "x\\Users\\a",
            "/home/",
            "/home//alice",
            r"C:\Users\a;C:\Users\b",
            "C:\\Users\\a\"C:\\Users\\b",
            "😀/home/😀/file",
        ];
        for input in inputs {
            let (once, _) = redact_text(input);
            let (twice, second) = redact_text(&once);
            assert_eq!(once, twice, "input {input:?}");
            assert_eq!(second, 0, "input {input:?} produced {once:?}");
        }
        assert_eq!(
            redact_text(r"C:\Users\a;C:\Users\b").0,
            r"C:\Users\<user>;C:\Users\<user>"
        );
        assert_eq!(
            redact_text("C:\\Users\\a\\\"C:\\Users\\b").0,
            "C:\\Users\\<user>\\\"C:\\Users\\<user>"
        );
    }

    #[test]
    fn diagnostics_v3_mock_bundle_is_schema_v3_with_manifest_and_null_optional_sections() {
        let mut backend = MockBackend::default();
        let mut profiles = ProfileSet::default();
        profiles
            .set_global("low_latency_mode", "on")
            .expect("valid global setting");
        profiles
            .set_application("GAME.EXE", "low_latency_mode", "ultra")
            .expect("valid application setting");
        let inputs = DiagnosticsV3Inputs::default();
        let bundle = DiagnosticsV3::collect(&mut backend, &profiles, &inputs);
        let (json, count) = bundle.render_redacted_with_count(&Redactor::default());
        assert_eq!(count, 0);
        assert!(json.contains("\"command\":\"diag\""));
        assert!(json.contains("\"schema_version\":3"));
        assert!(json.contains(&format!("\"cp_version\":\"{}\"", env!("CARGO_PKG_VERSION"))));
        assert!(json.contains("\"backend_kind\":\"mock\""));
        assert!(json.contains("\"adapters\":["));
        assert!(json.contains(
            "\"cuda_uva_range\":{\"va_start\":1099511627776,\"va_end\":123145302310912}"
        ));
        assert!(json.contains("\"telemetry\":["));
        assert!(json.contains("\"display_topology\":{"));
        assert!(json.contains("\"ccd_adapters\":["));
        assert!(json.contains("\"unlocks\":[{\"adapter_id\":1536,"));
        assert!(json.contains("\"profiles\":{\"global\":"));
        assert!(
            json.contains("\"effective_profiles\":[{\"application\":\"game.exe\",\"settings\":{")
        );
        assert!(json.contains(
            "\"low_latency_mode\":{\"value\":\"ultra\",\"origin\":\"application_override\"}"
        ));
        assert!(json.contains("\"os_build\":null"));
        assert!(json.contains("\"driver_health\":null"));
        assert!(json.contains("\"driver_store\":null"));
        assert!(json.contains("\"staged_package\":null"));
        assert!(json.contains("\"vm_evidence\":null"));
        assert!(!json.contains("\"root\""));
        assert!(json.contains("\"manifest\":{"));
        assert!(json.contains("\"adapters\":\"mock\""));
        assert!(json.contains("\"driver_health\":\"unavailable\""));
        assert!(json.contains("\"profiles\":\"local_profile_file\""));
        assert!(json.contains("\"redactions_applied\":0"));
    }

    #[test]
    fn diagnostics_v3_redacts_optional_sections_and_preserves_originals() {
        let mut backend = MockBackend::default();
        let profiles = ProfileSet::default();
        let mut health_inputs = HealthInputs::basic_display_mock();
        health_inputs.provider = Some(r"C:\Users\alice\drivers\provider".to_owned());
        health_inputs.device_instance_id =
            Some(r"\\FILESERVER\share\Users\alice\devnode".to_owned());
        let inputs = DiagnosticsV3Inputs {
            cp_version: "0.1.0".to_owned(),
            os_build: Some(OsBuildInfo {
                source: Source::Mock,
                version: "10.0".to_owned(),
                build: r"\\FILESERVER\share\builds".to_owned(),
            }),
            driver_health: Some(health_inputs.assess()),
            driver_store: Some(DriverStoreInventorySummary {
                source: Source::Mock,
                packages: vec![DriverPackageSummary {
                    published_name: "nvdriver_wddm.inf".to_owned(),
                    provider: Some(r"C:\Users\alice\provider".to_owned()),
                    version: Some("0.1.0".to_owned()),
                    date: Some("2026-01-01".to_owned()),
                    loaded: Some(true),
                }],
            }),
            staged_package: Some(StagedPackageSummary {
                source: Source::Mock,
                package_path: Some(r"C:\Users\alice\staged".to_owned()),
                inf_name: Some(r"\\FILESERVER\share\Users\alice\nvdriver_wddm.inf".to_owned()),
                files: vec![StagedPackageFile {
                    name: "nvdriver_wddm.sys".to_owned(),
                    size_bytes: 1234,
                    digest: None,
                    digest_algorithm: None,
                }],
            }),
            vm_evidence: Some(VmEvidenceSummary {
                source: Source::Mock,
                total_records: 2,
                parsed_records: 2,
                malformed_records: 0,
                ring_saturated: false,
                wraparound_suspected: false,
                gate_reached: Some(2),
                start_device_seen: true,
                overall_verdict: "WARN".to_owned(),
                tag_count: 3,
                bounded: true,
            }),
        };
        let original_inputs = inputs.clone();
        let bundle = DiagnosticsV3::collect(&mut backend, &profiles, &inputs);
        let (json, count) = bundle.render_redacted_with_count(&Redactor::default());
        assert_eq!(inputs, original_inputs, "inputs must not be mutated");
        assert!(count >= 8, "expected redactions, got {count}");
        assert!(!json.contains("alice"));
        assert!(!json.contains("FILESERVER"));
        assert!(json.contains("<user>"));
        assert!(json.contains("<host>"));
        assert!(json.contains("\"redactions_applied\":"));
        assert!(json.contains(&format!("\"redactions_applied\":{count}")));
        assert!(json.contains("\"driver_health\":{"));
        assert!(json.contains("\"driver_store\":{\"source\":\"mock\""));
        assert!(json.contains("\"staged_package\":{\"source\":\"mock\""));
        assert!(json.contains("\"vm_evidence\":{\"source\":\"mock\""));
        assert!(json.contains("\"manifest\":{"));
        assert!(json.contains("\"driver_health\":\"mock\""));
        let (rendered_again, count_again) = bundle.render_redacted_with_count(&Redactor::default());
        assert_eq!(json, rendered_again);
        assert_eq!(count, count_again);
    }

    #[test]
    fn diagnostics_v3_escapes_adversarial_strings_and_optional_missing_values() {
        let mut backend = MockBackend::default();
        let profiles = ProfileSet::default();
        let inputs = DiagnosticsV3Inputs {
            driver_store: Some(DriverStoreInventorySummary {
                source: Source::Mock,
                packages: vec![DriverPackageSummary {
                    published_name: "bad\"name\\\n".to_owned(),
                    provider: None,
                    version: None,
                    date: None,
                    loaded: None,
                }],
            }),
            ..DiagnosticsV3Inputs::default()
        };
        let bundle = DiagnosticsV3::collect(&mut backend, &profiles, &inputs);
        let json = bundle.render_redacted(&Redactor::default());
        assert!(json.contains("\"published_name\":\"bad\\\"name\\\\\\n\""));
        assert!(json.contains("\"provider\":null"));
        assert!(json.contains("\"loaded\":null"));
        assert!(json.contains("\"os_build\":null"));
        assert!(json.contains("\"redactions_applied\":0"));
    }

    #[test]
    fn vm_evidence_summary_from_report_is_bounded_counts_only() {
        let report = nv_win_core::gpu::vm_evidence::decode(
            b"ProbeOK a=0x1 b=0x2 c=0x3 d=0x4\nEvoRoot a=0x0 b=0x0 c=0x0 d=0x0\n",
        );
        let summary = VmEvidenceSummary::from_report(&report, Source::Mock);
        assert_eq!(summary.parsed_records, report.parsed_records);
        assert_eq!(summary.malformed_records, report.malformed_records);
        assert_eq!(summary.start_device_seen, report.start_device_seen);
        assert_eq!(summary.tag_count, report.tag_len);
        assert!(summary.bounded);
        assert!(matches!(
            summary.overall_verdict.as_str(),
            "PASS" | "WARN" | "FAIL"
        ));
    }

    #[test]
    fn manifest_reports_unavailable_for_absent_optional_sections_and_backend_source() {
        let mut backend = MockBackend::default();
        let profiles = ProfileSet::default();
        let inputs = DiagnosticsV3Inputs::default();
        let bundle = DiagnosticsV3::collect(&mut backend, &profiles, &inputs);
        let json = bundle.render_redacted(&Redactor::default());
        assert!(json.contains("\"ccd_adapters\":["));
        assert!(json.contains("\"os_build\":\"unavailable\""));
        assert!(json.contains("\"driver_health\":\"unavailable\""));
        assert!(json.contains("\"driver_store\":\"unavailable\""));
        assert!(json.contains("\"staged_package\":\"unavailable\""));
        assert!(json.contains("\"vm_evidence\":\"unavailable\""));
    }
}
