//! `GuiState` actions: profile/display-mode selection and apply,
//! diagnostics export, and page rendering via `page_model`.

use super::{
    monotonic_seconds, os_mode_choices, os_resolutions, profile_default, sync_mode_indices,
    GuiState, NavPage, PageView,
};
use crate::backend::{AdapterInfo, GpuControlBackend};
use crate::page_model::{
    about_diagnostics_page, display_page, gpu_status_page, health_page, hlk_page, profiles_page,
    scanout_page, system_info_page, task_manager_page, telemetry_page, tuning_page,
    video_unlocks_page, DisplayPageInput, PageModel, ProfileScope, ProfilesPageInput,
};
use crate::profiles::ProfileSet;
use std::path::PathBuf;

impl GuiState {
    pub fn cycle_profile_setting(&mut self) -> Result<(), String> {
        let (key, rules) = crate::profiles::SETTING_SCHEMA
            .get(self.selected_profile_setting % crate::profiles::SETTING_SCHEMA.len())
            .ok_or("empty settings schema")?;
        let values = rules
            .strip_prefix("enum: ")
            .map(|values| values.split(", ").collect::<Vec<_>>())
            .unwrap_or_default();
        if values.is_empty() {
            return Err(format!(
                "{key} is range validated; enter its numeric value explicitly"
            ));
        }
        let current = match self.profile_scope {
            ProfileScope::Global => self.profiles.global.get(*key).map(String::as_str),
            ProfileScope::Application => self
                .selected_profile_app
                .as_ref()
                .and_then(|app| self.profiles.applications.get(app))
                .and_then(|settings| settings.get(*key))
                .map(String::as_str)
                .or_else(|| self.profiles.global.get(*key).map(String::as_str)),
        }
        .unwrap_or_else(|| profile_default(key));
        let next = values
            .iter()
            .position(|value| *value == current)
            .unwrap_or(0)
            .wrapping_add(1)
            % values.len();
        let next_value = values
            .get(next)
            .copied()
            .ok_or_else(|| "profile value index out of range".to_owned())?;
        match self.profile_scope {
            ProfileScope::Global => self.profiles.set_global(key, next_value),
            ProfileScope::Application => self.profiles.set_application(
                self.selected_profile_app
                    .as_deref()
                    .ok_or("select an application profile before editing Application scope")?,
                key,
                next_value,
            ),
        }
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn toggle_profile_scope(&mut self) {
        self.profile_scope = match self.profile_scope {
            ProfileScope::Global => ProfileScope::Application,
            ProfileScope::Application => ProfileScope::Global,
        };
    }

    pub fn set_selected_profile_value(&mut self, value: &str) -> Result<(), String> {
        let (key, _) = crate::profiles::SETTING_SCHEMA
            .get(self.selected_profile_setting)
            .ok_or("profile setting index is out of range")?;
        match self.profile_scope {
            ProfileScope::Global => self.profiles.set_global(key, value),
            ProfileScope::Application => self.profiles.set_application(
                self.selected_profile_app
                    .as_deref()
                    .ok_or("select an application profile before editing Application scope")?,
                key,
                value,
            ),
        }
        .map_err(|error| error.to_string())
    }

    pub fn select_profile_setting(&mut self, index: usize) -> Result<(), String> {
        if index >= crate::profiles::SETTING_SCHEMA.len() {
            return Err("profile setting index is out of range".to_owned());
        }
        self.selected_profile_setting = index;
        Ok(())
    }

    pub fn select_profile_app(&mut self, executable: &str) -> Result<(), String> {
        let (normalized, _) = self
            .profiles
            .resolve_effective(executable)
            .map_err(|error| error.to_string())?;
        self.selected_profile_app = Some(normalized);
        Ok(())
    }

    pub fn cycle_profile_app(&mut self) -> Result<(), String> {
        let apps = self.profiles.application_names();
        if apps.is_empty() {
            return Err("no per-application profiles are available".to_owned());
        }
        let index = self
            .selected_profile_app
            .as_deref()
            .and_then(|app| apps.iter().position(|candidate| *candidate == app))
            .map_or(0, |i| (i + 1) % apps.len());
        if let Some(app) = apps.get(index) {
            self.selected_profile_app = Some(app.to_string());
        }
        Ok(())
    }

    pub fn effective_selected_profile(
        &self,
    ) -> Result<
        (
            String,
            std::collections::BTreeMap<String, crate::profiles::ResolvedSetting>,
        ),
        String,
    > {
        let app = self
            .selected_profile_app
            .as_deref()
            .ok_or("no application is selected")?;
        self.profiles
            .resolve_effective(app)
            .map_err(|error| error.to_string())
    }

    pub fn cycle_os_display_mode(&mut self) -> Result<(), String> {
        let count = self
            .os_display_modes
            .as_ref()
            .map(os_mode_choices)
            .unwrap_or_default()
            .len();
        if count == 0 {
            return Err("Windows has not reported any selectable display modes".to_owned());
        }
        self.selected_display_mode_index = (self.selected_display_mode_index + 1) % count;
        if let Some(catalog) = self.os_display_modes.clone() {
            sync_mode_indices(self, &catalog);
        }
        self.status = format!(
            "Selected OS mode {} of {count}",
            self.selected_display_mode_index + 1
        );
        Ok(())
    }

    pub fn select_os_display_resolution(&mut self, index: usize) -> Result<(), String> {
        let catalog = self
            .os_display_modes
            .as_ref()
            .ok_or("Windows display mode list is unavailable")?;
        let values = os_resolutions(catalog);
        let (width, height) = *values
            .get(index)
            .ok_or("resolution selection is outside the OS-reported list")?;
        let mode = os_mode_choices(catalog)
            .into_iter()
            .find(|(_, mode)| mode.width == width && mode.height == height)
            .ok_or("resolution has no OS-reported modes")?;
        self.selected_display_resolution_index = index;
        self.selected_display_mode_index = os_mode_choices(catalog)
            .iter()
            .position(|choice| *choice == mode)
            .ok_or("selected mode disappeared from the current catalog")?;
        self.selected_display_refresh_index = 0;
        Ok(())
    }

    pub fn select_os_display_refresh(&mut self, index: usize) -> Result<(), String> {
        let catalog = self
            .os_display_modes
            .as_ref()
            .ok_or("Windows display mode list is unavailable")?;
        let Some((width, height)) = os_resolutions(catalog)
            .get(self.selected_display_resolution_index)
            .copied()
        else {
            return Err("selected resolution is unavailable".to_owned());
        };
        let choices = os_mode_choices(catalog);
        let selected = choices
            .iter()
            .enumerate()
            .filter(|(_, (_, mode))| mode.width == width && mode.height == height)
            .nth(index)
            .map(|(full_index, _)| full_index)
            .ok_or("refresh rate is outside the OS-reported list")?;
        self.selected_display_mode_index = selected;
        self.selected_display_refresh_index = index;
        Ok(())
    }

    pub fn begin_os_display_mode_apply<B: crate::display_modes::DisplayModeApplyBackend>(
        &mut self,
        now_seconds: u64,
        backend: &mut B,
    ) -> Result<(), String> {
        let catalog = self
            .os_display_modes
            .as_ref()
            .ok_or("Windows display mode list is unavailable")?;
        let (device, mode) = os_mode_choices(catalog)
            .get(self.selected_display_mode_index)
            .cloned()
            .ok_or("selected OS display mode is unavailable")?;
        self.display_mode_apply
            .begin(catalog, &device, &mode, now_seconds, backend)?;
        self.status = self.display_mode_apply.status.clone();
        Ok(())
    }

    pub fn confirm_os_display_mode(&mut self) -> Result<(), String> {
        self.display_mode_apply.confirm()?;
        self.status = self.display_mode_apply.status.clone();
        Ok(())
    }

    pub fn revert_os_display_mode<B: crate::display_modes::DisplayModeApplyBackend>(
        &mut self,
        backend: &mut B,
    ) -> Result<(), String> {
        self.display_mode_apply.revert(backend)?;
        self.status = self.display_mode_apply.status.clone();
        Ok(())
    }

    pub fn poll_os_display_revert<B: crate::display_modes::DisplayModeApplyBackend>(
        &mut self,
        now_seconds: u64,
        backend: &mut B,
    ) -> Result<bool, String> {
        let reverted = self.display_mode_apply.poll_timeout(now_seconds, backend)?;
        if reverted {
            self.status = self.display_mode_apply.status.clone();
        }
        Ok(reverted)
    }

    pub fn export_diagnostics(
        &self,
        backend: &mut dyn GpuControlBackend,
        path: Option<&std::path::Path>,
    ) -> Result<PathBuf, String> {
        let default = PathBuf::from("nvdriver-cpl-diagnostics.json");
        let path = path.unwrap_or(&default);
        let mut bundle = crate::diagnostics::collect(backend, &self.profiles);
        let excerpt = self
            .klog_excerpt
            .iter()
            .map(|line| crate::json::quote(line))
            .collect::<Vec<_>>()
            .join(",");
        if let Some(position) = bundle.rfind('}') {
            bundle.insert_str(
                position,
                &format!(",\"klog_excerpt\":[{excerpt}],\"klog_excerpt_source\":\"KMD read-only ring query; may be overwritten\""),
            );
        }
        std::fs::write(path, bundle)
            .map_err(|error| format!("write {}: {error}", path.display()))?;
        Ok(path.to_path_buf())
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

    pub fn set_global_profile(&mut self, key: &str, value: &str) -> Result<(), String> {
        self.profiles
            .set_global(key, value)
            .map_err(|error| error.to_string())
    }

    pub fn set_app_profile(&mut self, exe: &str, key: &str, value: &str) -> Result<(), String> {
        self.profiles
            .set_application(exe, key, value)
            .map_err(|error| error.to_string())
    }

    fn selected_adapter(&self) -> Option<&AdapterInfo> {
        self.selected_adapter_id.and_then(|id| {
            self.adapters
                .iter()
                .find(|adapter| adapter.adapter_id == id)
        })
    }

    /// Build the host-testable view model for the currently advertised page.
    /// Each row carries its query backing or an explicit not-available state.
    pub fn page_model(&self) -> PageModel {
        match self.page {
            NavPage::SystemInfo => system_info_page(
                &self.adapters,
                self.adapter_query_error.as_deref(),
                self.mock_backend,
            ),
            NavPage::Telemetry => telemetry_page(
                self.telemetry,
                self.telemetry_error.as_deref(),
                self.mock_backend,
            ),
            NavPage::GpuStatus => gpu_status_page(
                self.selected_adapter(),
                self.telemetry,
                self.telemetry_error.as_deref(),
                self.mock_backend,
            ),
            NavPage::Display => display_page(DisplayPageInput {
                topology: self.topology.as_ref(),
                topology_error: self.topology_error.as_deref(),
                display_audio: self.display_audio.as_ref(),
                display_status: self.display_status.as_ref(),
                display_modes: self.os_display_modes.as_ref(),
                display_modes_pending: self.display_mode_query.pending(),
                selected_mode_index: self.selected_display_mode_index,
                apply_status: &self.display_mode_apply.status,
                seconds_remaining: self
                    .display_mode_apply
                    .seconds_remaining(monotonic_seconds()),
                mock: self.mock_backend,
            }),
            NavPage::ScanoutStatus => scanout_page(self.scanout.as_ref(), self.mock_backend),
            NavPage::Profiles => {
                let effective = self.effective_selected_profile().ok();
                let selected_setting = crate::profiles::SETTING_SCHEMA
                    .get(self.selected_profile_setting)
                    .map(|(key, rules)| (*key, *rules));
                profiles_page(ProfilesPageInput {
                    profiles: &self.profiles,
                    scope: self.profile_scope,
                    selected_app: self.selected_profile_app.as_deref(),
                    selected_setting,
                    effective: effective
                        .as_ref()
                        .map(|(app, values)| (app.as_str(), values)),
                    selected_adapter_id: self.selected_adapter_id,
                    picker_rows: &self.picker_rows,
                    mock: self.mock_backend,
                })
            }
            NavPage::VideoAndUnlocks => video_unlocks_page(
                &self.unlocks,
                self.unlock_error.as_deref(),
                self.mock_backend,
            ),
            NavPage::Tuning => tuning_page(
                self.tuning_state,
                self.tuning_limits,
                self.tuning_state_error.as_deref(),
                self.tuning_limits_error.as_deref(),
                self.mock_backend,
            ),
            NavPage::TaskManager => task_manager_page(
                self.selected_adapter(),
                self.telemetry,
                self.telemetry_error.as_deref(),
                self.mock_backend,
            ),
            NavPage::DriverHealth => health_page(&self.health_assessment, self.mock_backend),
            NavPage::HlkPreflight => hlk_page(&self.hlk_inputs, self.mock_backend),
            NavPage::AboutDiagnostics => about_diagnostics_page(
                self.selected_adapter(),
                self.vm_evidence.as_ref(),
                &self.klog_excerpt,
                self.klog_error.as_deref(),
                self.mock_backend,
            ),
        }
    }

    pub fn render_page(&self) -> PageView {
        let model = self.page_model();
        PageView {
            title: self.page.title().to_owned(),
            lines: model.render_lines(self.mock_backend),
        }
    }

    #[cfg(windows)]
    pub(super) fn poll_display_mode_query(&mut self) -> bool {
        match self.display_mode_query.take() {
            Some(Ok(catalog)) => {
                self.os_display_modes = Some(catalog);
                self.selected_display_mode_index = 0;
                self.selected_display_resolution_index = 0;
                self.selected_display_refresh_index = 0;
                self.status = "OS display mode list refreshed".to_owned();
                true
            }
            Some(Err(error)) => {
                self.os_display_modes = None;
                self.status = format!("Display mode enumeration unavailable: {error}");
                true
            }
            None => false,
        }
    }
}
