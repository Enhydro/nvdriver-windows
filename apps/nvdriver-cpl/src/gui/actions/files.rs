use super::super::GuiState;
use crate::backend::GpuControlBackend;
use crate::profiles::ProfileSet;
use std::path::PathBuf;

impl GuiState {
    pub fn export_diagnostics(
        &self,
        backend: &mut dyn GpuControlBackend,
        path: &std::path::Path,
        existing_file: crate::diagnostics_export::ExistingFilePolicy,
    ) -> Result<PathBuf, String> {
        let outcome = super::super::run_diagnostic_export_job(
            backend,
            &self.profiles,
            &crate::diagnostics_v3::DiagnosticsV3Inputs::default(),
            path,
            existing_file,
        )?;
        Ok(outcome.path)
    }

    pub fn save_profile_file(&self, path: Option<&std::path::Path>) -> Result<(), String> {
        let default = PathBuf::from(".nvdriver-cpl-profiles.ini");
        let path = path.or(self.profile_file.as_deref()).unwrap_or(&default);
        std::fs::write(path, self.profiles.serialize())
            .map_err(|error| format!("write {}: {error}", path.display()))
    }

    pub fn reload_profile_file(&mut self, path: Option<&std::path::Path>) -> Result<(), String> {
        let default = PathBuf::from(".nvdriver-cpl-profiles.ini");
        let path = path.or(self.profile_file.as_deref()).unwrap_or(&default);
        let content = std::fs::read_to_string(path)
            .map_err(|error| format!("read {}: {error}", path.display()))?;
        self.profiles = ProfileSet::parse(&content).map_err(|error| error.to_string())?;
        Ok(())
    }
}
