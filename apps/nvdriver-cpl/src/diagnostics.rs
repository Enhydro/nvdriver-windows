//! Clean-room JSON diagnostics bundle assembly.

use crate::backend::GpuControlBackend;
use crate::profiles::ProfileSet;

pub fn collect(
    backend: &mut dyn GpuControlBackend,
    profiles: &ProfileSet,
) -> Result<String, String> {
    let adapters = backend
        .enumerate_adapters()
        .map_err(|error| error.to_string())?;
    let mut readings = Vec::with_capacity(adapters.len());
    let mut errors = Vec::new();
    for adapter in &adapters {
        match backend.telemetry(adapter.adapter_id) {
            Ok(value) => readings.push((adapter.adapter_id, Some(value))),
            Err(error) => {
                errors.push(format!(
                    "telemetry for adapter {:#x}: {error}",
                    adapter.adapter_id
                ));
                readings.push((adapter.adapter_id, None));
            }
        }
    }
    let topology = match backend.display_topology() {
        Ok(value) => Some(value),
        Err(error) => {
            errors.push(format!("display topology: {error}"));
            None
        }
    };
    Ok(crate::json::diagnostic_bundle(
        &adapters,
        &readings,
        topology.as_ref(),
        profiles,
        &errors,
    ))
}
