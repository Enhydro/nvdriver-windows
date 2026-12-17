//! `DiagnosticsV3` collection and redacted-render entry point.

use crate::backend::{AdapterInfo, BackendError, GpuControlBackend, Telemetry};
use crate::diagnostics::ScanoutReport;
use crate::display::DisplayTopology;
use crate::driver_health::Source;
use crate::json::quote;
use crate::profiles::ProfileSet;
use crate::win_ccd::ScanoutPaths;

use super::inputs::DiagnosticsV3Inputs;
use super::redaction::Redactor;
use super::render::*;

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
