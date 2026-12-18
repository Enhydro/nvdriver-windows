use super::super::{monotonic_seconds, GuiState, NavPage, PageView};
use crate::backend::AdapterInfo;
use crate::page_model::{
    about_diagnostics_page, display_page, gpu_status_page, health_page, hlk_page, profiles_page,
    scanout_page, system_info_page, task_manager_page, telemetry_page, tuning_page,
    video_unlocks_page, DisplayPageInput, PageModel, ProfilesPageInput,
};

impl GuiState {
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
}
