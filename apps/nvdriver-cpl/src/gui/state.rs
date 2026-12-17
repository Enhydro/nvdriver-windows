//! `GuiState` refresh path: worker-result handling, backend
//! refresh, and adapter selection.

use super::{klog_excerpt, GuiState, GuiWorkerResult, NavPage};
use crate::backend::GpuControlBackend;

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
            crate::app_picker::picker_rows(
                &crate::app_picker::mock_processes(),
                &self.profiles,
            )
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
