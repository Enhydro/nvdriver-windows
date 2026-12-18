//! `GuiState` refresh path: worker-result handling, backend
//! refresh, and adapter selection.

use super::{klog_excerpt, GuiWorkerResult, GuiWorkerSlot, NavPage};
use crate::backend::{AdapterInfo, GpuControlBackend, Telemetry, TuningLimits, TuningState};
use crate::display::{DisplayAudioSummary, DisplayTopology};
use crate::page_model::ProfileScope;
use crate::profiles::ProfileSet;
use std::path::PathBuf;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GuiState {
    pub page: NavPage,
    pub worker_slot: GuiWorkerSlot,
    pub adapters: Vec<AdapterInfo>,
    pub telemetry: Option<Telemetry>,
    pub vm_evidence: Option<nv_win_core::gpu::vm_evidence::VmEvidenceReport>,
    pub klog_excerpt: Vec<String>,
    pub topology: Option<DisplayTopology>,
    pub display_audio: Option<DisplayAudioSummary>,
    pub scanout: Option<crate::diagnostics::ScanoutReport>,
    pub display_status: Option<crate::diagnostics::DisplayStatusReport>,
    pub os_display_modes: Option<crate::display_modes::DisplayModeCatalog>,
    pub display_mode_query: crate::display_modes::DisplayModeQuerySlot,
    pub selected_display_mode_index: usize,
    pub selected_display_resolution_index: usize,
    pub selected_display_refresh_index: usize,
    pub display_mode_apply: crate::display_modes::DisplayModeApplySession,
    pub mock_backend: bool,
    pub profiles: ProfileSet,
    pub unlocks: Vec<String>,
    pub status: String,
    pub selected_adapter_id: Option<u32>,
    pub selected_profile_setting: usize,
    pub profile_scope: ProfileScope,
    pub profile_file: Option<PathBuf>,
    pub auto_refresh: bool,
    pub selected_profile_app: Option<String>,
    pub scroll_offset: usize,
    pub adapter_query_error: Option<String>,
    pub telemetry_error: Option<String>,
    pub unlock_error: Option<String>,
    pub tuning_state: Option<TuningState>,
    pub tuning_limits: Option<TuningLimits>,
    pub tuning_state_error: Option<String>,
    pub tuning_limits_error: Option<String>,
    pub topology_error: Option<String>,
    pub klog_error: Option<String>,
    pub health_assessment: crate::driver_health::HealthAssessment,
    pub picker_rows: Vec<crate::app_picker::PickerRow>,
    pub hlk_inputs: crate::hlk_preflight::PreflightInputs,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageView {
    pub title: String,
    pub lines: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub(super) struct GuiRefreshData {
    adapters: Vec<AdapterInfo>,
    telemetry: Option<Telemetry>,
    vm_evidence: Option<nv_win_core::gpu::vm_evidence::VmEvidenceReport>,
    klog_excerpt: Vec<String>,
    topology: Option<DisplayTopology>,
    display_audio: Option<DisplayAudioSummary>,
    scanout: Option<crate::diagnostics::ScanoutReport>,
    display_status: Option<crate::diagnostics::DisplayStatusReport>,
    unlocks: Vec<String>,
    status: String,
    selected_adapter_id: Option<u32>,
    mock_backend: bool,
    adapter_query_error: Option<String>,
    telemetry_error: Option<String>,
    unlock_error: Option<String>,
    tuning_state: Option<TuningState>,
    tuning_limits: Option<TuningLimits>,
    tuning_state_error: Option<String>,
    tuning_limits_error: Option<String>,
    topology_error: Option<String>,
    klog_error: Option<String>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl GuiRefreshData {
    pub(super) fn from_state(state: &GuiState) -> Self {
        Self {
            adapters: state.adapters.clone(),
            telemetry: state.telemetry,
            vm_evidence: state.vm_evidence,
            klog_excerpt: state.klog_excerpt.clone(),
            topology: state.topology.clone(),
            display_audio: state.display_audio.clone(),
            scanout: state.scanout.clone(),
            display_status: state.display_status.clone(),
            unlocks: state.unlocks.clone(),
            status: state.status.clone(),
            selected_adapter_id: state.selected_adapter_id,
            mock_backend: state.mock_backend,
            adapter_query_error: state.adapter_query_error.clone(),
            telemetry_error: state.telemetry_error.clone(),
            unlock_error: state.unlock_error.clone(),
            tuning_state: state.tuning_state,
            tuning_limits: state.tuning_limits,
            tuning_state_error: state.tuning_state_error.clone(),
            tuning_limits_error: state.tuning_limits_error.clone(),
            topology_error: state.topology_error.clone(),
            klog_error: state.klog_error.clone(),
        }
    }

    fn apply(self, state: &mut GuiState) -> bool {
        let retry_for_new_adapter = state.selected_adapter_id != self.selected_adapter_id;
        state.adapters = self.adapters;
        state.telemetry = if retry_for_new_adapter {
            None
        } else {
            self.telemetry
        };
        state.telemetry_error = self.telemetry_error;
        state.unlock_error = self.unlock_error;
        state.tuning_state = if retry_for_new_adapter {
            None
        } else {
            self.tuning_state
        };
        state.tuning_limits = if retry_for_new_adapter {
            None
        } else {
            self.tuning_limits
        };
        state.tuning_state_error = self.tuning_state_error;
        state.tuning_limits_error = self.tuning_limits_error;
        state.adapter_query_error = self.adapter_query_error;
        state.topology_error = self.topology_error;
        state.klog_error = self.klog_error;
        state.vm_evidence = self.vm_evidence;
        state.klog_excerpt = self.klog_excerpt;
        state.topology = self.topology;
        state.display_audio = self.display_audio;
        state.scanout = self.scanout;
        state.display_status = self.display_status;
        state.unlocks = self.unlocks;
        state.status = if retry_for_new_adapter {
            "Adapter selection changed during query; refreshing selected adapter".to_owned()
        } else {
            self.status
        };
        state.mock_backend = self.mock_backend;
        if state.selected_adapter_id.is_none_or(|id| {
            !state
                .adapters
                .iter()
                .any(|adapter| adapter.adapter_id == id)
        }) {
            state.selected_adapter_id = state.adapters.first().map(|adapter| adapter.adapter_id);
        }
        retry_for_new_adapter
    }
}

impl GuiState {
    #[cfg_attr(not(windows), allow(dead_code))]
    pub(super) fn apply_worker_result(&mut self) -> bool {
        match self.worker_slot.take() {
            Some(GuiWorkerResult::Refresh(data)) => (*data).apply(self),
            Some(GuiWorkerResult::Export(Ok(path))) => {
                self.status = format!("Diagnostic bundle saved to {}", path.display());
                false
            }
            Some(GuiWorkerResult::Export(Err(error))) | Some(GuiWorkerResult::Failure(error)) => {
                self.status = error;
                false
            }
            None => false,
        }
    }

    pub fn refresh<B: GpuControlBackend + ?Sized>(&mut self, backend: &mut B) {
        self.mock_backend = backend.is_mock();
        self.health_assessment = if backend.is_mock() {
            crate::driver_health::HealthInputs::healthy_mock().assess()
        } else {
            crate::driver_health::HealthInputs::default().assess()
        };
        self.picker_rows = if backend.is_mock() {
            crate::app_picker::picker_rows(&crate::app_picker::mock_processes(), &self.profiles)
        } else {
            Vec::new()
        };
        let mut errors = Vec::new();
        self.adapter_query_error = None;
        self.adapters = backend.enumerate_adapters().unwrap_or_else(|error| {
            self.adapter_query_error = Some(error.to_string());
            errors.push(format!("NvAdmin adapters: {error}"));
            Vec::new()
        });
        if self
            .selected_adapter_id
            .is_none_or(|id| !self.adapters.iter().any(|adapter| adapter.adapter_id == id))
        {
            self.selected_adapter_id = self.adapters.first().map(|adapter| adapter.adapter_id);
        }
        errors.extend(self.refresh_adapter(backend));
        match backend.read_klog() {
            Ok(bytes) => {
                self.klog_error = None;
                self.vm_evidence = Some(nv_win_core::gpu::vm_evidence::decode(&bytes));
                self.klog_excerpt = klog_excerpt(&bytes);
            }
            Err(error) => {
                self.klog_error = Some(error.to_string());
                self.vm_evidence = None;
                self.klog_excerpt.clear();
            }
        }
        self.topology_error = None;
        self.topology = backend
            .display_topology()
            .map_err(|error| {
                self.topology_error = Some(error.to_string());
                errors.push(format!("display topology: {error}"));
            })
            .ok();
        self.display_audio = if self.mock_backend {
            crate::display::display_audio_summary(None).ok()
        } else {
            None
        };
        self.scanout = if self.page == NavPage::ScanoutStatus {
            let mut scanout_errors = errors.clone();
            let paths = backend
                .scanout_paths()
                .map_err(|error| {
                    scanout_errors.push(format!("CCD all paths: {error}"));
                })
                .ok();
            Some(crate::diagnostics::ScanoutReport {
                adapters: self.adapters.clone(),
                paths,
                errors: scanout_errors,
            })
        } else {
            None
        };
        self.display_status = if self.page == NavPage::Display {
            let mut status_errors = errors.clone();
            let paths = backend
                .scanout_paths()
                .map_err(|error| {
                    status_errors.push(format!("CCD all paths: {error}"));
                })
                .ok();
            Some(crate::diagnostics::DisplayStatusReport::new(
                crate::diagnostics::ScanoutReport {
                    adapters: self.adapters.clone(),
                    paths,
                    errors: status_errors,
                },
                self.topology.clone(),
                self.vm_evidence,
                None,
                None,
            ))
        } else {
            None
        };
        self.status = if errors.is_empty() {
            "Read-only data refreshed".to_owned()
        } else {
            errors.join(" | ")
        };
    }

    fn refresh_adapter<B: GpuControlBackend + ?Sized>(&mut self, backend: &mut B) -> Vec<String> {
        self.telemetry = None;
        self.telemetry_error = None;
        self.unlocks.clear();
        self.unlock_error = None;
        self.tuning_state = None;
        self.tuning_limits = None;
        self.tuning_state_error = None;
        self.tuning_limits_error = None;
        let mut errors = Vec::new();
        if let Some(id) = self.selected_adapter_id {
            self.telemetry = backend
                .telemetry(id)
                .map_err(|error| {
                    self.telemetry_error = Some(error.to_string());
                    errors.push(format!("telemetry for {id:#x}: {error}"));
                })
                .ok();
            self.unlocks = backend.unlock_status(id).unwrap_or_else(|error| {
                self.unlock_error = Some(error.to_string());
                errors.push(format!("unlocks for {id:#x}: {error}"));
                Vec::new()
            });
            self.tuning_state = backend
                .tuning_state(id)
                .map_err(|error| {
                    self.tuning_state_error = Some(error.to_string());
                })
                .ok();
            self.tuning_limits = backend
                .tuning_limits(id)
                .map_err(|error| {
                    self.tuning_limits_error = Some(error.to_string());
                })
                .ok();
        }
        errors
    }

    pub fn select_adapter<B: GpuControlBackend + ?Sized>(
        &mut self,
        adapter_id: u32,
        backend: &mut B,
    ) -> Result<(), String> {
        if !self
            .adapters
            .iter()
            .any(|adapter| adapter.adapter_id == adapter_id)
        {
            return Err("adapter is not in the current enumeration".to_owned());
        }
        self.selected_adapter_id = Some(adapter_id);
        let errors = self.refresh_adapter(backend);
        self.status = if errors.is_empty() {
            format!("Selected adapter {adapter_id:#x}")
        } else {
            errors.join(" | ")
        };
        Ok(())
    }
}
