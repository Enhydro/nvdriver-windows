use crate::backend::{AdapterInfo, Telemetry, TuningLimits, TuningState};
use crate::display::{DisplayAudioSummary, DisplayTopology};
pub use crate::page_model::ProfileScope;
use crate::profiles::ProfileSet;
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavPage {
    #[default]
    SystemInfo,
    Telemetry,
    GpuStatus,
    Display,
    ScanoutStatus,
    Profiles,
    VideoAndUnlocks,
    Tuning,
    TaskManager,
    DriverHealth,
    HlkPreflight,
    AboutDiagnostics,
}

impl NavPage {
    pub const ALL: [Self; 12] = [
        Self::SystemInfo,
        Self::Telemetry,
        Self::GpuStatus,
        Self::Display,
        Self::ScanoutStatus,
        Self::Profiles,
        Self::VideoAndUnlocks,
        Self::Tuning,
        Self::TaskManager,
        Self::DriverHealth,
        Self::HlkPreflight,
        Self::AboutDiagnostics,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::SystemInfo => "System Info",
            Self::Telemetry => "Live Telemetry",
            Self::GpuStatus => "GPU Status",
            Self::Display => "Display / Color / HDR / VRR",
            Self::ScanoutStatus => "Scanout Status",
            Self::Profiles => "Manage 3D Settings",
            Self::VideoAndUnlocks => "Video & Unlocked Features",
            Self::Tuning => "Tuning (read-only)",
            Self::TaskManager => "Task Manager (WDDM)",
            Self::DriverHealth => "Driver Health",
            Self::HlkPreflight => "HLK Preflight",
            Self::AboutDiagnostics => "About & Diagnostics",
        }
    }
}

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
struct GuiRefreshData {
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
    fn from_state(state: &GuiState) -> Self {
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

#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(not(windows), allow(dead_code))]
enum GuiWorkerResult {
    Refresh(Box<GuiRefreshData>),
    Export(Result<PathBuf, String>),
    Failure(String),
}

#[derive(Default)]
#[cfg_attr(not(windows), allow(dead_code))]
struct GuiWorkerState {
    generation: u64,
    pending: bool,
    started: Option<std::time::Instant>,
    result: Option<GuiWorkerResult>,
}

#[derive(Clone, Default)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct GuiWorkerSlot(std::sync::Arc<std::sync::Mutex<GuiWorkerState>>);

impl std::fmt::Debug for GuiWorkerSlot {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("GuiWorkerSlot")
            .field("pending", &self.pending())
            .finish()
    }
}

impl PartialEq for GuiWorkerSlot {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for GuiWorkerSlot {}

#[cfg_attr(not(windows), allow(dead_code))]
impl GuiWorkerSlot {
    fn begin(&self) -> Option<u64> {
        let mut slot = self.0.lock().ok()?;
        if slot.pending {
            return None;
        }
        slot.generation = slot.generation.saturating_add(1);
        slot.pending = true;
        slot.started = Some(std::time::Instant::now());
        slot.result = None;
        Some(slot.generation)
    }

    fn complete(&self, generation: u64, result: GuiWorkerResult) -> bool {
        let Ok(mut slot) = self.0.lock() else {
            return false;
        };
        if !slot.pending || slot.generation != generation {
            return false;
        }
        slot.pending = false;
        slot.started = None;
        slot.result = Some(result);
        true
    }

    fn take(&self) -> Option<GuiWorkerResult> {
        self.0.lock().ok().and_then(|mut slot| slot.result.take())
    }

    fn pending(&self) -> bool {
        self.0.lock().map(|slot| slot.pending).unwrap_or(false)
    }

    fn expire_after(&self, timeout: std::time::Duration) -> bool {
        let Ok(mut slot) = self.0.lock() else {
            return false;
        };
        let expired = slot
            .started
            .is_some_and(|started| started.elapsed() >= timeout);
        if expired && slot.pending {
            slot.pending = false;
            slot.started = None;
            slot.generation = slot.generation.saturating_add(1);
            slot.result = Some(GuiWorkerResult::Failure(
                "read-only query exceeded its UI wait limit".to_owned(),
            ));
            true
        } else {
            false
        }
    }
}
fn klog_excerpt(bytes: &[u8]) -> Vec<String> {
    let mut lines = String::from_utf8_lossy(bytes)
        .lines()
        .filter(|line| !line.trim().is_empty())
        .rev()
        .take(8)
        .map(|line| line.chars().take(240).collect::<String>())
        .collect::<Vec<_>>();
    lines.reverse();
    lines
}

fn os_mode_choices(
    catalog: &crate::display_modes::DisplayModeCatalog,
) -> Vec<(String, crate::display_modes::DisplayModeRecord)> {
    catalog
        .adapters
        .iter()
        .filter(|adapter| adapter.attached)
        .flat_map(|adapter| {
            adapter
                .monitors
                .iter()
                .filter(|monitor| monitor.attached)
                .flat_map(move |monitor| {
                    monitor
                        .modes
                        .iter()
                        .cloned()
                        .map(move |mode| (adapter.device_name.clone(), mode))
                })
        })
        .collect()
}

fn profile_default(key: &str) -> &'static str {
    crate::profiles::SETTING_DEFAULTS
        .iter()
        .find_map(|(candidate, value)| (*candidate == key).then_some(*value))
        .unwrap_or("NO DEFAULT")
}

fn os_resolutions(catalog: &crate::display_modes::DisplayModeCatalog) -> Vec<(u32, u32)> {
    let mut resolutions = Vec::new();
    for (_, mode) in os_mode_choices(catalog) {
        if !resolutions.contains(&(mode.width, mode.height)) {
            resolutions.push((mode.width, mode.height));
        }
    }
    resolutions
}

fn sync_mode_indices(state: &mut GuiState, catalog: &crate::display_modes::DisplayModeCatalog) {
    let choices = os_mode_choices(catalog);
    let Some((_, selected)) = choices.get(state.selected_display_mode_index) else {
        return;
    };
    state.selected_display_resolution_index = os_resolutions(catalog)
        .iter()
        .position(|value| *value == (selected.width, selected.height))
        .unwrap_or(0);
    let resolutions = os_resolutions(catalog);
    let Some(resolution) = resolutions.get(state.selected_display_resolution_index) else {
        return;
    };
    state.selected_display_refresh_index = choices
        .iter()
        .filter(|(_, mode)| (mode.width, mode.height) == *resolution)
        .position(|(_, mode)| mode == selected)
        .unwrap_or(0);
}

fn monotonic_seconds() -> u64 {
    static PROCESS_START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    PROCESS_START
        .get_or_init(std::time::Instant::now)
        .elapsed()
        .as_secs()
}

#[cfg(windows)]
pub fn run_native(mut state: GuiState) -> Result<(), String> {
    win32::run(&mut state)
}

#[cfg(not(windows))]
pub fn run_native(_state: GuiState) -> Result<(), String> {
    Err("the native Win32 GUI is available only on Windows".to_owned())
}

mod accessibility;
mod actions;
mod export;
mod state;

pub use accessibility::AccessibleControl;
pub use export::run_diagnostic_export_job;

#[cfg(windows)]
mod win32;

#[cfg(test)]
mod tests;
