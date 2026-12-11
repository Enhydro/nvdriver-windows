//! Clean-room read-only diagnostics collection.

use crate::backend::{AdapterInfo, BackendError, GpuControlBackend};
use crate::profiles::ProfileSet;
use crate::win_ccd::ScanoutPaths;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ScanoutReport {
    pub adapters: Vec<AdapterInfo>,
    pub paths: Option<ScanoutPaths>,
    pub errors: Vec<String>,
}

impl ScanoutReport {
    pub fn collect(backend: &mut dyn GpuControlBackend) -> Self {
        let mut errors = Vec::new();
        let adapters = optional(
            "NvAdmin adapters",
            backend.enumerate_adapters(),
            &mut errors,
        )
        .unwrap_or_default();
        let paths = optional("CCD all paths", backend.scanout_paths(), &mut errors);
        Self {
            adapters,
            paths,
            errors,
        }
    }

    pub fn lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        lines.extend(self.adapters.iter().map(|adapter| {
            format!(
                "NvAdmin {:#x}: {} (driver {}, branch {})",
                adapter.adapter_id, adapter.name, adapter.driver_version, adapter.branch
            )
        }));
        if self.adapters.is_empty() {
            lines.push("No NvAdmin adapters reported".to_owned());
        }
        if let Some(adapters) = &self.paths {
            if adapters.is_empty() {
                lines.push("CCD reported no paths".to_owned());
            }
            for (luid, paths) in adapters {
                let active = paths.iter().filter(|path| path.active()).count();
                lines.push(format!(
                    "CCD {luid:#018x}: {active} active, {} inactive",
                    paths.len() - active
                ));
                lines.extend(paths.iter().map(|path| {
                    format!(
                        "  {:#018x}/{} → {} {} | {} | flags {:#x}/{:#x}/{:#x}",
                        path.source_luid,
                        path.source_id,
                        path.target_id,
                        path.monitor_name.as_deref().unwrap_or(""),
                        if path.target_available {
                            "available"
                        } else {
                            "unavailable"
                        },
                        path.flags,
                        path.source_status_flags,
                        path.target_status_flags,
                    )
                }));
            }
        }
        lines.extend(self.errors.iter().cloned());
        lines
    }
}

fn optional<T>(
    label: &str,
    result: Result<T, BackendError>,
    errors: &mut Vec<String>,
) -> Option<T> {
    result
        .map_err(|error| errors.push(format!("{label}: {error}")))
        .ok()
}

pub fn collect(backend: &mut dyn GpuControlBackend, profiles: &ProfileSet) -> String {
    let mut scanout = ScanoutReport::collect(backend);
    let mut readings = Vec::with_capacity(scanout.adapters.len());
    let mut unlocks = Vec::with_capacity(scanout.adapters.len());
    for adapter in &scanout.adapters {
        let id = adapter.adapter_id;
        readings.push((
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
    crate::json::diagnostic_bundle(&scanout, &readings, &unlocks, topology.as_ref(), profiles)
}
