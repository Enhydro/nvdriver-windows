use crate::backend::{AdapterInfo, GpuControlBackend, Telemetry};
use crate::display::{format_mode, DisplayAudioSummary, DisplayTopology};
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
}

impl NavPage {
    pub const ALL: [Self; 8] = [
        Self::SystemInfo,
        Self::Telemetry,
        Self::GpuStatus,
        Self::Display,
        Self::ScanoutStatus,
        Self::Profiles,
        Self::VideoAndUnlocks,
        Self::Tuning,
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
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GuiState {
    pub page: NavPage,
    pub adapters: Vec<AdapterInfo>,
    pub telemetry: Option<Telemetry>,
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
    pub profile_file: Option<PathBuf>,
    pub auto_refresh: bool,
    pub selected_profile_app: Option<String>,
    pub scroll_offset: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageView {
    pub title: String,
    pub lines: Vec<String>,
}

impl GuiState {
    pub fn refresh<B: GpuControlBackend + ?Sized>(&mut self, backend: &mut B) {
        self.mock_backend = backend.is_mock();
        let mut errors = Vec::new();
        self.adapters = backend.enumerate_adapters().unwrap_or_else(|error| {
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
        self.topology = backend
            .display_topology()
            .map_err(|error| {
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
                None,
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
        self.unlocks.clear();
        let mut errors = Vec::new();
        if let Some(id) = self.selected_adapter_id {
            self.telemetry = backend
                .telemetry(id)
                .map_err(|error| {
                    errors.push(format!("telemetry for {id:#x}: {error}"));
                })
                .ok();
            self.unlocks = backend.unlock_status(id).unwrap_or_else(|error| {
                errors.push(format!("unlocks for {id:#x}: {error}"));
                Vec::new()
            });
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
        let current = self
            .profiles
            .global
            .get(*key)
            .map(String::as_str)
            .unwrap_or(values[0]);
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
        self.profiles
            .set_global(key, next_value)
            .map_err(|error| error.to_string())?;
        Ok(())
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
        let bundle = crate::diagnostics::collect(backend, &self.profiles);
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

    pub fn render_page(&self) -> PageView {
        let lines = match self.page {
            NavPage::SystemInfo => self
                .adapters
                .iter()
                .flat_map(|adapter| {
                    let mut lines = vec![format!(
                        "{}  |  adapter {:#x}  |  {}  |  {} MiB VRAM",
                        adapter.name,
                        adapter.adapter_id,
                        adapter.branch,
                        adapter
                            .vram_total_mb
                            .map_or_else(|| "unavailable".to_owned(), |v| v.to_string())
                    )];
                    lines.push(format!(
                        "PCI: {}  |  REBAR raw state: {}  |  TCC raw state: {}  |  power state: {}",
                        adapter.pci_location.map_or_else(
                            || "unavailable".to_owned(),
                            |pci| format!("{:04x}:{:02x}:{:02x}", pci.domain, pci.bus, pci.device),
                        ),
                        optional(adapter.rebar_state),
                        adapter
                            .tcc_mode_state
                            .map_or_else(|| "unavailable".to_owned(), |v| v.to_string()),
                        adapter
                            .power_state
                            .map_or_else(|| "unavailable".to_owned(), |v| v.to_string()),
                    ));
                    lines.push(format!(
                        "NVENC queried session limit: {}",
                        optional(adapter.nvenc_sessions_max),
                    ));
                    lines.push(format!("Feature mask: {}  WDDM caps: {}  CUDA API: {}  P2P caps: {}", optional(adapter.feature_mask), optional(adapter.wddm_caps_mask), optional(adapter.cuda_api_version), optional(adapter.p2p_caps_mask)));
                    lines.push(crate::backend::format_cuda_uva_range(adapter.cuda_uva_range));
                    lines
                })
                .collect(),
            NavPage::Telemetry => self
                .telemetry
                .map(render_telemetry)
                .unwrap_or_else(|| vec!["Telemetry unavailable".to_owned()]),
            NavPage::GpuStatus => match (
                self.selected_adapter_id.and_then(|id| self.adapters.iter().find(|a| a.adapter_id == id)),
                self.telemetry,
            ) {
                (Some(adapter), Some(telemetry)) => crate::gpu_status::GpuStatusView::from_adapter(adapter, telemetry).lines(),
                _ => vec!["GPU status unavailable".to_owned()],
            },
            NavPage::Display => {
                let mut lines = self.topology.as_ref().map(render_display)
                    .unwrap_or_else(|| vec!["Windows CCD display query unavailable".to_owned()]);
                if let Some(catalog) = &self.os_display_modes {
                    lines.push("OS-reported display modes (read-only; no modes synthesized):".to_owned());
                    if let Some((device, mode)) = os_mode_choices(catalog).get(self.selected_display_mode_index) {
                        lines.push(format!("Selected: {device} — {} x {} @ {} Hz, {} bpp", mode.width, mode.height, mode.refresh_hz, mode.bits_per_pixel));
                    }
                    lines.extend(catalog.lines());
                } else if self.display_mode_query.pending() {
                    lines.push("Enumerating Windows display devices and supported modes…".to_owned());
                } else {
                    lines.push("Windows mode list unavailable; no resolutions or refresh rates are assumed.".to_owned());
                }
                if let Some(seconds) = self.display_mode_apply.seconds_remaining(monotonic_seconds()) {
                    lines.push(format!("Confirm mode within {seconds} seconds or it will revert."));
                }
                if !self.display_mode_apply.status.is_empty() {
                    lines.push(self.display_mode_apply.status.clone());
                }
                if let Some(topology) = &self.topology {
                    for source in topology.sources.iter().filter(|source| source.active) {
                        let plan = crate::display::DisplayModePlan {
                            mode: source.mode,
                            hdr10: source.hdr_enabled && source.mode.format == crate::display::PixelFormat::Rgb10,
                            wide_color: source.mode.format != crate::display::PixelFormat::Rgb8,
                            vrr: source.vrr_enabled,
                        };
                        let checked = crate::display::validate_mpo_plan(plan, 1);
                        lines.push(format!("MPO model source {}: {} ({})", source.source_id,
                            if checked.supported { "valid" } else { "rejected" }, checked.capability_source));
                        if let Some(error) = checked.error { lines.push(format!("  {error}")); }
                    }
                }
                if let Some(audio) = &self.display_audio {
                    lines.extend(crate::display::format_audio_summary(audio).lines().map(str::to_owned));
                } else {
                    lines.push("Audio EDID readback unavailable in current backend; use display audio --edid PATH.".to_owned());
                }
                if let Some(status) = &self.display_status {
                    lines.extend(status.lines());
                }
                lines
            }
            NavPage::ScanoutStatus => self.scanout.as_ref()
                .map(crate::diagnostics::ScanoutReport::lines)
                .unwrap_or_else(|| vec!["CCD path snapshot unavailable".to_owned()]),
            NavPage::Profiles => {
                let mut lines = render_profiles(&self.profiles);
                if let Ok((app, values)) = self.effective_selected_profile() {
                    lines.push(format!("Effective profile for {app}:"));
                    lines.extend(values.into_iter().map(|(key, setting)| format!("  {key}={} [{}]", setting.value, match setting.origin { crate::profiles::SettingOrigin::Global => "global", crate::profiles::SettingOrigin::Application => "application override" })));
                }
                if let Some((key, rules)) = crate::profiles::SETTING_SCHEMA.get(self.selected_profile_setting) {
                    lines.push(format!("Selected setting: {key} ({rules})"));
                    lines.push(format!("Selected adapter: {}", self.selected_adapter_id.map_or_else(|| "unavailable".to_owned(), |id| format!("{id:#x}"))));
                    lines.push("Cycle Value edits the local Global profile; Save/Reload use the profile file.".to_owned());
                }
                lines
            }
            NavPage::VideoAndUnlocks => self.unlocks.clone(),
            NavPage::Tuning => vec!["Live fan, power, and clock writes are disabled until verified KMD write escapes exist.".to_owned()],
        };
        PageView {
            title: self.page.title().to_owned(),
            lines,
        }
    }

    #[cfg(windows)]
    fn poll_display_mode_query(&mut self) -> bool {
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

fn render_telemetry(value: Telemetry) -> Vec<String> {
    vec![
        format!("Temperature: {} C", optional(value.temp_c)),
        format!(
            "Power: {} / {} mW",
            optional(value.power_mw),
            optional(value.power_limit_mw)
        ),
        format!("Fan: {}%", optional(value.fan_pct)),
        format!(
            "SM / memory clocks: {} / {} MHz",
            optional(value.sm_clock_mhz),
            optional(value.mem_clock_mhz)
        ),
        format!(
            "GPU / memory / encoder / decoder: {} / {} / {} / {}%",
            optional(value.gpu_util_pct),
            optional(value.mem_util_pct),
            optional(value.enc_util_pct),
            optional(value.dec_util_pct)
        ),
    ]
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

fn render_display(topology: &DisplayTopology) -> Vec<String> {
    if topology.sources.is_empty() {
        return vec!["No active display paths".to_owned()];
    }
    topology
        .sources
        .iter()
        .map(|source| {
            format!(
                "{} → {} [{}] {}{}{}  advanced color: {} ({} bpc), WCG enforced: {}",
                source.source_id,
                source.target_id,
                if source.active { "active" } else { "inactive" },
                format_mode(source.mode),
                if source.hdr_enabled { " HDR" } else { "" },
                if source.vrr_enabled { " VRR" } else { "" },
                match (
                    source.advanced_color_supported,
                    source.advanced_color_enabled
                ) {
                    (Some(supported), Some(enabled)) => format!("{} / {}", supported, enabled),
                    _ => "unavailable".to_owned(),
                },
                optional(source.bits_per_color_channel),
                source
                    .wide_color_enforced
                    .map_or_else(|| "unavailable".to_owned(), |v| v.to_string()),
            )
        })
        .collect()
}

fn render_profiles(profiles: &ProfileSet) -> Vec<String> {
    let mut lines = vec![format!("Global: {} setting(s)", profiles.global.len())];
    lines.extend(
        profiles
            .global
            .iter()
            .map(|(key, value)| format!("{key} = {value}")),
    );
    for (exe, settings) in &profiles.applications {
        lines.push(format!("{exe}: {} setting(s)", settings.len()));
        lines.extend(
            settings
                .iter()
                .map(|(key, value)| format!("  {key} = {value}")),
        );
    }
    if lines.len() == 1 {
        lines.push("No local profile settings".to_owned());
    }
    lines
}

fn optional(value: Option<u32>) -> String {
    value.map_or_else(|| "unavailable".to_owned(), |v| v.to_string())
}

#[cfg(windows)]
pub fn run_native(mut state: GuiState) -> Result<(), String> {
    win32::run(&mut state)
}

#[cfg(not(windows))]
pub fn run_native(_state: GuiState) -> Result<(), String> {
    Err("the native Win32 GUI is available only on Windows".to_owned())
}

#[cfg(windows)]
mod win32 {
    use super::{GuiState, NavPage};
    use crate::backend::{GpuControlBackend, MockBackend, WinBackend};

    fn with_backend<T>(mock: bool, action: impl FnOnce(&mut dyn GpuControlBackend) -> T) -> T {
        if mock {
            action(&mut MockBackend::default())
        } else {
            action(&mut WinBackend::for_diagnostics())
        }
    }
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::ptr;

    type Hwnd = *mut c_void;
    type Hinstance = *mut c_void;
    type Lresult = isize;
    type Wparam = usize;
    type Lparam = isize;
    const WM_DESTROY: u32 = 2;
    const WM_PAINT: u32 = 0x000f;
    const WM_COMMAND: u32 = 0x0111;
    const WM_LBUTTONDOWN: u32 = 0x0201;
    const WM_TIMER: u32 = 0x0113;
    const WM_KEYDOWN: u32 = 0x0100;
    const WM_MOUSEWHEEL: u32 = 0x020a;
    const WM_SETTINGCHANGE: u32 = 0x001a;
    const WM_THEMECHANGED: u32 = 0x031a;
    const WM_DISPLAY_MODE_COMPLETE: u32 = crate::display_modes::WM_DISPLAY_MODE_COMPLETE;
    const GWLP_USERDATA: i32 = -21;

    #[repr(C)]
    struct WndClassW {
        style: u32,
        wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, Wparam, Lparam) -> Lresult>,
        cls_extra: i32,
        wnd_extra: i32,
        instance: Hinstance,
        icon: *mut c_void,
        cursor: *mut c_void,
        background: *mut c_void,
        menu_name: *const u16,
        class_name: *const u16,
    }
    #[repr(C)]
    #[derive(Default)]
    struct Point {
        x: i32,
        y: i32,
    }
    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        wparam: Wparam,
        lparam: Lparam,
        time: u32,
        point: Point,
        private: u32,
    }
    #[repr(C)]
    struct PaintStruct {
        dc: *mut c_void,
        erase: i32,
        paint: Rect,
        restore: i32,
        inc_update: i32,
        reserved: [u8; 32],
    }
    #[repr(C)]
    #[derive(Default)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    pub fn run(state: &mut GuiState) -> Result<(), String> {
        let instance = unsafe { GetModuleHandleW(ptr::null()) };
        let class_name: Vec<u16> = "NvDriverControlPanel\0".encode_utf16().collect();
        let title: Vec<u16> = "nvdriver Control Panel\0".encode_utf16().collect();
        let class = WndClassW {
            style: 0,
            wnd_proc: Some(window_proc),
            cls_extra: 0,
            wnd_extra: 0,
            instance,
            icon: ptr::null_mut(),
            cursor: ptr::null_mut(),
            background: 6usize as *mut c_void,
            menu_name: ptr::null(),
            class_name: class_name.as_ptr(),
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            return Err("RegisterClassW failed".to_owned());
        }
        let boxed = Box::new(state.clone());
        let param = Box::into_raw(boxed).cast::<c_void>();
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                0x10cf0000,
                100,
                100,
                940,
                690,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                param,
            )
        };
        if hwnd.is_null() {
            unsafe {
                drop(Box::from_raw(param.cast::<GuiState>()));
            }
            return Err("CreateWindowExW failed".to_owned());
        }
        let state_window = unsafe { &mut *param.cast::<GuiState>() };
        if let Err(error) = state_window.display_mode_query.start(hwnd as usize) {
            state_window.status = error;
        }
        for (id, label, x) in [
            (100usize, "Next Adapter", 18),
            (101, "Refresh Now", 150),
            (102, "Auto-Refresh (1s)", 282),
            (110, "Next Setting", 445),
            (111, "Cycle Value", 577),
            (112, "Save", 709),
            (113, "Reload", 797),
        ] {
            let class: Vec<u16> = "BUTTON\0".encode_utf16().collect();
            let text: Vec<u16> = format!("{label}\0").encode_utf16().collect();
            unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    text.as_ptr(),
                    0x5000_0000,
                    x,
                    565,
                    124,
                    30,
                    hwnd,
                    id as *mut c_void,
                    instance,
                    ptr::null_mut(),
                );
            }
        }
        for (id, label, x) in [(114usize, "Next App", 18), (115, "Export Diagnostics", 150)] {
            let class: Vec<u16> = "BUTTON\0".encode_utf16().collect();
            let text: Vec<u16> = format!("{label}\0").encode_utf16().collect();
            unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    text.as_ptr(),
                    0x5000_0000,
                    x,
                    602,
                    132,
                    30,
                    hwnd,
                    id as *mut c_void,
                    instance,
                    ptr::null_mut(),
                );
            }
        }
        for (id, label, x) in [
            (116usize, "Next OS Mode", 300),
            (117, "Apply Mode", 430),
            (118, "Keep Mode", 560),
            (119, "Revert Mode", 690),
        ] {
            let class: Vec<u16> = "BUTTON\0".encode_utf16().collect();
            let text: Vec<u16> = format!("{label}\0").encode_utf16().collect();
            unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    text.as_ptr(),
                    0x5000_0000,
                    x,
                    602,
                    124,
                    30,
                    hwnd,
                    id as *mut c_void,
                    instance,
                    ptr::null_mut(),
                );
            }
        }
        for (label, x) in [("Resolution", 245), ("Refresh rate (Hz)", 485)] {
            let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let text: Vec<u16> = format!("{label}\0").encode_utf16().collect();
            unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    text.as_ptr(),
                    0x5000_0000,
                    x,
                    42,
                    220,
                    20,
                    hwnd,
                    ptr::null_mut(),
                    instance,
                    ptr::null_mut(),
                );
            }
        }
        for (id, x) in [(120usize, 245), (121, 485)] {
            let class: Vec<u16> = "COMBOBOX\0".encode_utf16().collect();
            unsafe {
                CreateWindowExW(
                    0,
                    class.as_ptr(),
                    ptr::null(),
                    0x5000_0003 | 0x0020_0000,
                    x,
                    64,
                    220,
                    180,
                    hwnd,
                    id as *mut c_void,
                    instance,
                    ptr::null_mut(),
                );
            }
        }
        refresh_display_controls(hwnd, state_window);
        unsafe {
            ShowWindow(hwnd, 1);
            UpdateWindow(hwnd);
            SetFocus(hwnd);
            SetTimer(hwnd, 2, 1000, None);
            SetTimer(hwnd, 3, 1000, None);
            if state.auto_refresh {
                SetTimer(hwnd, 1, 1000, None);
            }
        }
        let mut message = Msg::default();
        while unsafe { GetMessageW(&mut message, ptr::null_mut(), 0, 0) } > 0 {
            unsafe {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
        Ok(())
    }

    unsafe extern "system" fn window_proc(
        hwnd: Hwnd,
        message: u32,
        wparam: Wparam,
        lparam: Lparam,
    ) -> Lresult {
        if message == 0x0081 {
            let create = unsafe { &*(lparam as *const CreateStructW) };
            unsafe {
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, create.create_params as isize);
            }
        }
        let state_ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut GuiState };
        match message {
            WM_COMMAND if !state_ptr.is_null() => {
                let state = unsafe { &mut *state_ptr };
                match wparam & 0xffff {
                    100 => {
                        if !state.adapters.is_empty() {
                            let next = state
                                .selected_adapter_id
                                .and_then(|id| {
                                    state.adapters.iter().position(|a| a.adapter_id == id)
                                })
                                .map_or(0, |i| (i + 1) % state.adapters.len());
                            if let Some(adapter) = state.adapters.get(next) {
                                let adapter_id = adapter.adapter_id;
                                with_backend(state.mock_backend, |backend| {
                                    let _ = state.select_adapter(adapter_id, backend);
                                });
                            }
                        }
                    }
                    101 => {
                        with_backend(state.mock_backend, |backend| state.refresh(backend));
                        if let Err(error) = state.display_mode_query.start(hwnd as usize) {
                            state.status = error;
                        }
                    }
                    102 => {
                        state.auto_refresh = !state.auto_refresh;
                        unsafe {
                            if state.auto_refresh {
                                SetTimer(hwnd, 1, 1000, None);
                            } else {
                                KillTimer(hwnd, 1);
                            }
                        }
                        state.status = format!(
                            "Auto-refresh {}",
                            if state.auto_refresh {
                                "enabled"
                            } else {
                                "disabled"
                            }
                        );
                    }
                    110 => {
                        let next = (state.selected_profile_setting + 1)
                            % crate::profiles::SETTING_SCHEMA.len();
                        let _ = state.select_profile_setting(next);
                    }
                    111 => match state.cycle_profile_setting() {
                        Ok(()) => state.status = "Profile value cycled locally".to_owned(),
                        Err(error) => state.status = error,
                    },
                    112 => match state.save_profile_file(None) {
                        Ok(()) => state.status = "Profile saved locally".to_owned(),
                        Err(error) => state.status = error,
                    },
                    113 => match state.reload_profile_file(None) {
                        Ok(()) => state.status = "Profile reloaded locally".to_owned(),
                        Err(error) => state.status = error,
                    },
                    114 => match state.cycle_profile_app() {
                        Ok(()) => {
                            state.status = format!(
                                "Selected application profile {}",
                                state.selected_profile_app.as_deref().unwrap_or("")
                            )
                        }
                        Err(error) => state.status = error,
                    },
                    115 => match with_backend(state.mock_backend, |backend| {
                        state.export_diagnostics(backend, None)
                    }) {
                        Ok(path) => {
                            state.status = format!("Diagnostic bundle saved to {}", path.display())
                        }
                        Err(error) => state.status = error.to_string(),
                    },
                    116 => match state.cycle_os_display_mode() {
                        Ok(()) => refresh_display_controls(hwnd, state),
                        Err(error) => state.status = error,
                    },
                    117 => {
                        #[cfg(windows)]
                        match state.begin_os_display_mode_apply(
                            super::monotonic_seconds(),
                            &mut crate::display_modes::WindowsModeApplyBackend,
                        ) {
                            Ok(()) => {
                                let prompt: Vec<u16> = "Keep this display mode? Select Yes within 15 seconds to keep it. Windows will restore the previous mode automatically when the timer expires.\0".encode_utf16().collect();
                                let title: Vec<u16> =
                                    "Confirm display mode\0".encode_utf16().collect();
                                // SAFETY: window is valid during WM_COMMAND and strings are terminated.
                                let answer = unsafe {
                                    MessageBoxW(
                                        hwnd,
                                        prompt.as_ptr(),
                                        title.as_ptr(),
                                        0x0000_0024 | 0x0000_0100,
                                    )
                                };
                                if answer == 6 {
                                    if let Err(error) = state.confirm_os_display_mode() {
                                        state.status = error;
                                    }
                                } else if let Err(error) = state.revert_os_display_mode(
                                    &mut crate::display_modes::WindowsModeApplyBackend,
                                ) {
                                    state.status = error;
                                }
                            }
                            Err(error) => state.status = error,
                        }
                        #[cfg(not(windows))]
                        {
                            state.status = "Mode apply is only available on Windows".to_owned();
                        }
                    }
                    118 => match state.confirm_os_display_mode() {
                        Ok(()) => {}
                        Err(error) => state.status = error,
                    },
                    119 => {
                        #[cfg(windows)]
                        match state.revert_os_display_mode(
                            &mut crate::display_modes::WindowsModeApplyBackend,
                        ) {
                            Ok(()) => {}
                            Err(error) => state.status = error,
                        }
                        #[cfg(not(windows))]
                        {
                            state.status = "Mode revert is only available on Windows".to_owned();
                        }
                    }
                    120 if ((wparam >> 16) & 0xffff) == 1 => {
                        let index = unsafe { SendMessageW(GetDlgItem(hwnd, 120), 0x0147, 0, 0) };
                        if index >= 0 {
                            if let Err(error) = state.select_os_display_resolution(index as usize) {
                                state.status = error;
                            }
                            refresh_display_controls(hwnd, state);
                        }
                    }
                    121 if ((wparam >> 16) & 0xffff) == 1 => {
                        let index = unsafe { SendMessageW(GetDlgItem(hwnd, 121), 0x0147, 0, 0) };
                        if index >= 0 {
                            if let Err(error) = state.select_os_display_refresh(index as usize) {
                                state.status = error;
                            }
                            refresh_display_controls(hwnd, state);
                        }
                    }
                    _ => {}
                }
                unsafe {
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                0
            }
            WM_DISPLAY_MODE_COMPLETE if !state_ptr.is_null() => {
                let state = unsafe { &mut *state_ptr };
                if state.poll_display_mode_query() {
                    refresh_display_controls(hwnd, state);
                    unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
                }
                0
            }
            WM_TIMER if !state_ptr.is_null() && wparam == 2 => {
                let state = unsafe { &mut *state_ptr };
                state
                    .display_mode_query
                    .expire_after(std::time::Duration::from_secs(10));
                if state.poll_display_mode_query() {
                    refresh_display_controls(hwnd, state);
                    unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
                }
                0
            }
            WM_TIMER
                if !state_ptr.is_null() && wparam == 1 && unsafe { (*state_ptr).auto_refresh } =>
            {
                let state = unsafe { &mut *state_ptr };
                with_backend(state.mock_backend, |backend| state.refresh(backend));
                unsafe {
                    InvalidateRect(hwnd, ptr::null(), 0);
                }
                0
            }
            WM_TIMER if !state_ptr.is_null() && wparam == 3 => {
                let state = unsafe { &mut *state_ptr };
                #[cfg(windows)]
                if let Err(error) = state.poll_os_display_revert(
                    super::monotonic_seconds(),
                    &mut crate::display_modes::WindowsModeApplyBackend,
                ) {
                    state.status = error;
                }
                unsafe { InvalidateRect(hwnd, ptr::null(), 0) };
                0
            }
            WM_LBUTTONDOWN if !state_ptr.is_null() => {
                let x = i32::from(lparam as i16);
                let y = i32::from((lparam >> 16) as i16);
                if (0..230).contains(&x) && y >= 28 {
                    let index = ((y - 28) / 52) as usize;
                    if let Some(page) = NavPage::ALL.get(index) {
                        let state = unsafe { &mut *state_ptr };
                        state.page = *page;
                        state.scroll_offset = 0;
                        if *page == NavPage::ScanoutStatus {
                            with_backend(state.mock_backend, |backend| state.refresh(backend));
                        }
                        unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
                    }
                }
                0
            }
            WM_KEYDOWN if !state_ptr.is_null() => {
                let state = unsafe { &mut *state_ptr };
                let current = NavPage::ALL
                    .iter()
                    .position(|page| *page == state.page)
                    .unwrap_or(0);
                let next = match wparam as u32 {
                    0x26 => Some(current.saturating_sub(1)),
                    0x28 => Some((current + 1).min(NavPage::ALL.len().saturating_sub(1))),
                    0x0d => Some(current),
                    0x21 => {
                        state.scroll_offset = state.scroll_offset.saturating_sub(12);
                        None
                    }
                    0x22 => {
                        let count = state.render_page().lines.len();
                        state.scroll_offset = state
                            .scroll_offset
                            .saturating_add(12)
                            .min(count.saturating_sub(16));
                        None
                    }
                    0x24 => {
                        state.scroll_offset = 0;
                        None
                    }
                    0x23 => {
                        let count = state.render_page().lines.len();
                        state.scroll_offset = count.saturating_sub(16);
                        None
                    }
                    _ => None,
                };
                if let Some(index) = next {
                    if let Some(page) = NavPage::ALL.get(index) {
                        state.page = *page;
                        state.scroll_offset = 0;
                        unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
                    }
                }
                unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
                0
            }
            WM_MOUSEWHEEL if !state_ptr.is_null() => {
                let state = unsafe { &mut *state_ptr };
                let delta = ((wparam >> 16) as u16) as i16;
                let count = state.render_page().lines.len();
                state.scroll_offset = if delta > 0 {
                    state.scroll_offset.saturating_sub(3)
                } else {
                    state
                        .scroll_offset
                        .saturating_add(3)
                        .min(count.saturating_sub(16))
                };
                unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
                0
            }
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                unsafe { InvalidateRect(hwnd, ptr::null(), 1) };
                0
            }
            WM_PAINT if !state_ptr.is_null() => {
                let mut paint = PaintStruct {
                    dc: ptr::null_mut(),
                    erase: 0,
                    paint: Rect::default(),
                    restore: 0,
                    inc_update: 0,
                    reserved: [0; 32],
                };
                let dc = unsafe { BeginPaint(hwnd, &mut paint) };
                let page = unsafe { (*state_ptr).page };
                for (index, nav) in NavPage::ALL.iter().enumerate() {
                    draw_text(dc, 20, 28 + index as i32 * 52, nav.title());
                }
                draw_text(dc, 245, 28, page.title());
                let view = unsafe { (*state_ptr).render_page() };
                for (index, line) in view
                    .lines
                    .iter()
                    .skip(unsafe { (*state_ptr).scroll_offset })
                    .take(16)
                    .enumerate()
                {
                    draw_text(dc, 245, 72 + index as i32 * 28, line);
                }
                let status = unsafe { (*state_ptr).status.clone() };
                draw_text(dc, 245, 550, &status);
                unsafe {
                    EndPaint(hwnd, &paint);
                }
                0
            }
            WM_DESTROY => {
                #[cfg(windows)]
                if unsafe {
                    !state_ptr.is_null()
                        && (*state_ptr)
                            .display_mode_apply
                            .seconds_remaining(super::monotonic_seconds())
                            .is_some()
                } {
                    let state = unsafe { &mut *state_ptr };
                    let _ = state
                        .revert_os_display_mode(&mut crate::display_modes::WindowsModeApplyBackend);
                }
                unsafe {
                    KillTimer(hwnd, 1);
                    KillTimer(hwnd, 2);
                    KillTimer(hwnd, 3);
                    PostQuitMessage(0);
                }
                0
            }
            0x0082 => {
                if !state_ptr.is_null() {
                    unsafe {
                        drop(Box::from_raw(state_ptr));
                        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    }
                }
                unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
            }
            _ => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        }
    }

    fn draw_text(dc: *mut c_void, x: i32, y: i32, text: &str) {
        let wide: Vec<u16> = text.encode_utf16().collect();
        unsafe {
            SetTextColor(dc, GetSysColor(8));
            SetBkMode(dc, 1);
            TextOutW(dc, x, y, wide.as_ptr(), wide.len() as i32);
        }
    }

    fn refresh_display_controls(hwnd: Hwnd, state: &GuiState) {
        let resolutions = state
            .os_display_modes
            .as_ref()
            .map(super::os_resolutions)
            .unwrap_or_default();
        let resolution_labels = resolutions
            .iter()
            .map(|(width, height)| format!("{width} x {height}"))
            .collect::<Vec<_>>();
        set_combo_items(
            hwnd,
            120,
            &resolution_labels,
            state.selected_display_resolution_index,
        );

        let refresh_labels = state
            .os_display_modes
            .as_ref()
            .and_then(|catalog| {
                let resolution = resolutions.get(state.selected_display_resolution_index)?;
                Some(
                    super::os_mode_choices(catalog)
                        .into_iter()
                        .filter(|(_, mode)| (mode.width, mode.height) == *resolution)
                        .map(|(_, mode)| {
                            let rate = if mode.refresh_hz == 0 {
                                "OS default/unspecified".to_owned()
                            } else {
                                format!("{} Hz", mode.refresh_hz)
                            };
                            format!(
                                "{rate} — {} bpp, orientation {}",
                                mode.bits_per_pixel, mode.orientation
                            )
                        })
                        .collect::<Vec<_>>(),
                )
            })
            .unwrap_or_default();
        set_combo_items(
            hwnd,
            121,
            &refresh_labels,
            state.selected_display_refresh_index,
        );
    }

    fn set_combo_items(hwnd: Hwnd, id: usize, items: &[String], selected: usize) {
        let combo = unsafe { GetDlgItem(hwnd, id as i32) };
        if combo.is_null() {
            return;
        }
        unsafe { SendMessageW(combo, 0x014b, 0, 0) };
        for item in items {
            let wide: Vec<u16> = item.encode_utf16().chain([0]).collect();
            unsafe { SendMessageW(combo, 0x0143, 0, wide.as_ptr() as isize) };
        }
        if selected < items.len() {
            unsafe { SendMessageW(combo, 0x014e, selected, 0) };
        }
    }

    #[repr(C)]
    struct CreateStructW {
        create_params: *mut c_void,
        instance: Hinstance,
        menu: *mut c_void,
        parent: Hwnd,
        cy: i32,
        cx: i32,
        y: i32,
        x: i32,
        style: i32,
        name: *const u16,
        class: *const u16,
        ex_style: u32,
    }
    impl Default for Msg {
        fn default() -> Self {
            Self {
                hwnd: ptr::null_mut(),
                message: 0,
                wparam: 0,
                lparam: 0,
                time: 0,
                point: Point::default(),
                private: 0,
            }
        }
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterClassW(class: *const WndClassW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class: *const u16,
            title: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Hwnd,
            menu: *mut c_void,
            instance: Hinstance,
            param: *mut c_void,
        ) -> Hwnd;
        fn DefWindowProcW(hwnd: Hwnd, message: u32, wparam: Wparam, lparam: Lparam) -> Lresult;
        fn ShowWindow(hwnd: Hwnd, command: i32) -> i32;
        fn UpdateWindow(hwnd: Hwnd) -> i32;
        fn SetFocus(hwnd: Hwnd) -> Hwnd;
        fn MessageBoxW(hwnd: Hwnd, text: *const u16, caption: *const u16, kind: u32) -> i32;
        fn GetDlgItem(hwnd: Hwnd, id: i32) -> Hwnd;
        fn SendMessageW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> Lresult;
        fn GetSysColor(index: i32) -> u32;
        fn GetMessageW(message: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
        fn TranslateMessage(message: *const Msg) -> i32;
        fn DispatchMessageW(message: *const Msg) -> Lresult;
        fn BeginPaint(hwnd: Hwnd, paint: *mut PaintStruct) -> *mut c_void;
        fn EndPaint(hwnd: Hwnd, paint: *const PaintStruct) -> i32;
        fn InvalidateRect(hwnd: Hwnd, rect: *const Rect, erase: i32) -> i32;
        fn SetTimer(
            hwnd: Hwnd,
            id: usize,
            elapse: u32,
            callback: Option<unsafe extern "system" fn(Hwnd, u32, usize, u32)>,
        ) -> usize;
        fn KillTimer(hwnd: Hwnd, id: usize) -> i32;
        fn PostQuitMessage(exit_code: i32);
        fn GetWindowLongPtrW(hwnd: Hwnd, index: i32) -> isize;
        fn SetWindowLongPtrW(hwnd: Hwnd, index: i32, value: isize) -> isize;
    }
    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn TextOutW(dc: *mut c_void, x: i32, y: i32, text: *const u16, length: i32) -> i32;
        fn SetTextColor(dc: *mut c_void, color: u32) -> u32;
        fn SetBkMode(dc: *mut c_void, mode: i32) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetModuleHandleW(name: *const u16) -> Hinstance;
    }
    const _: usize = size_of::<WndClassW>();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::MockBackend;

    #[test]
    fn every_navigation_page_renders_a_view() {
        let mut state = GuiState::default();
        let mut backend = MockBackend::default();
        state.refresh(&mut backend);
        for page in NavPage::ALL {
            state.page = page;
            let view = state.render_page();
            assert_eq!(view.title, page.title());
            assert!(!view.lines.is_empty());
        }
    }

    #[test]
    fn display_and_gpu_status_pages_show_offline_model_sources_explicitly() {
        let mut state = GuiState::default();
        let mut backend = MockBackend::default();
        state.refresh(&mut backend);
        state.page = NavPage::Display;
        let display = state.render_page();
        assert!(display
            .lines
            .iter()
            .any(|line| line.contains("Audio diagnostics source: mock_fixture")));
        assert!(display
            .lines
            .iter()
            .any(|line| line.contains("MPO model source")));
        state.page = NavPage::GpuStatus;
        let status = state.render_page();
        assert!(status
            .lines
            .iter()
            .any(|line| line.contains("Power lifecycle model scenario")));
        assert!(status
            .lines
            .iter()
            .any(|line| line.contains("Live KMD lifecycle state: unavailable")));
    }

    #[test]
    fn display_page_renders_only_supplied_os_mode_records() {
        let mut state = GuiState {
            page: NavPage::Display,
            os_display_modes: Some(crate::display_modes::DisplayModeCatalog {
                adapters: vec![crate::display_modes::DisplayAdapterRecord {
                    device_name: "DISPLAY1".to_owned(),
                    description: "Basic Display".to_owned(),
                    attached: true,
                    primary: true,
                    monitors: vec![crate::display_modes::DisplayMonitorRecord {
                        device_name: "MONITOR1".to_owned(),
                        description: "Attached panel".to_owned(),
                        attached: true,
                        modes: vec![
                            crate::display_modes::DisplayModeRecord {
                                os_mode_index: 0,
                                width: 1600,
                                height: 900,
                                bits_per_pixel: 32,
                                refresh_hz: 60,
                                orientation: 0,
                            },
                            crate::display_modes::DisplayModeRecord {
                                os_mode_index: 1,
                                width: 1600,
                                height: 900,
                                bits_per_pixel: 32,
                                refresh_hz: 120,
                                orientation: 0,
                            },
                        ],
                    }],
                }],
                errors: Vec::new(),
            }),
            ..GuiState::default()
        };
        let lines = state.render_page().lines;
        assert!(lines.iter().any(|line| line.contains("Basic Display")));
        assert!(lines
            .iter()
            .any(|line| line.contains("1600 x 900 x 32 bpp @ 60 Hz")));
        assert!(lines
            .iter()
            .any(|line| line.contains("no modes synthesized")));
        state.select_os_display_resolution(0).unwrap();
        state.select_os_display_refresh(1).unwrap();
        let selected = state.render_page().lines;
        assert!(selected
            .iter()
            .any(|line| line.contains("Selected: DISPLAY1 — 1600 x 900 @ 120 Hz")));
    }

    #[test]
    fn system_info_view_shows_read_only_escape_queries() {
        let mut state = GuiState::default();
        let mut backend = MockBackend::default();
        state.refresh(&mut backend);
        let view = state.render_page();
        assert!(view
            .lines
            .iter()
            .any(|line| line.contains("PCI: 0000:06:00")));
        assert!(view
            .lines
            .iter()
            .any(|line| line.contains("REBAR raw state: 1")));
        assert!(view
            .lines
            .iter()
            .any(|line| line.contains("TCC raw state: 1")));
        assert!(view
            .lines
            .iter()
            .any(|line| line.contains("NVENC queried session limit: 65535")));
        assert!(view
            .lines
            .iter()
            .any(|line| line.contains("Feature mask: 15")));
        assert!(view.lines.iter().any(|line| line.contains("P2P caps: 51")));
        assert!(view
            .lines
            .iter()
            .any(|line| line
                == "CUDA UVA range (reported): 0x0000010000000000 to 0x0000700000000000"));
    }

    #[test]
    fn profile_actions_validate_and_update_view_model() {
        let mut state = GuiState::default();
        state.set_global_profile("low_latency", "on").unwrap();
        state
            .set_app_profile("game.exe", "power", "max_performance")
            .unwrap();
        state.page = NavPage::Profiles;
        let view = state.render_page();
        assert!(view
            .lines
            .iter()
            .any(|line| line.contains("low_latency = on")));
        assert!(view.lines.iter().any(|line| line.contains("game.exe")));
        assert!(state.set_global_profile("bad key", "x").is_err());
    }

    #[test]
    fn scanout_and_adapter_refresh_preserve_identity_and_clear_stale_data() {
        let mut backend = MockBackend::default();
        let mut adapters = backend.enumerate_adapters().unwrap();
        let mut second = adapters[0].clone();
        second.adapter_id = 0x701;
        adapters.push(second);
        backend.set_adapters(adapters.clone());
        let mut state = GuiState {
            page: NavPage::ScanoutStatus,
            ..GuiState::default()
        };
        state.refresh(&mut backend);
        state.select_adapter(0x701, &mut backend).unwrap();
        adapters.reverse();
        backend.set_adapters(adapters.clone());
        state.refresh(&mut backend);
        assert_eq!(state.selected_adapter_id, Some(0x701));
        let lines = state.render_page().lines;
        assert!(lines
            .iter()
            .any(|line| line.contains("1 active, 0 inactive")));
        assert!(lines
            .iter()
            .any(|line| line.contains("0 active, 1 inactive")));

        backend.set_adapters(vec![adapters[1].clone()]);
        state.refresh(&mut backend);
        assert_eq!(state.selected_adapter_id, Some(0x600));
        backend.fail_enumeration = true;
        state.refresh(&mut backend);
        assert_eq!(state.selected_adapter_id, None);
        assert!(state.telemetry.is_none());
        assert!(state.unlocks.is_empty());
        assert!(state.scanout.as_ref().unwrap().paths.is_some());
        assert!(state.status.contains("NvAdmin unavailable"));
    }

    #[test]
    fn adapter_and_profile_editor_actions_are_testable() {
        let mut state = GuiState::default();
        let mut backend = MockBackend::default();
        state.refresh(&mut backend);
        state.select_adapter(0x0600, &mut backend).unwrap();
        assert_eq!(state.selected_adapter_id, Some(0x0600));
        assert!(state.select_adapter(0xdead, &mut backend).is_err());
        state.select_profile_setting(1).unwrap();
        assert!(state.select_profile_setting(usize::MAX).is_err());
        state.cycle_profile_setting().unwrap();
        assert_eq!(
            state
                .profiles
                .global
                .get("low_latency_mode")
                .map(String::as_str),
            Some("on")
        );

        let path =
            std::env::temp_dir().join(format!("nvdriver-cpl-gui-{}.ini", std::process::id()));
        state.save_profile_file(Some(&path)).unwrap();
        state.profiles.global.clear();
        state.reload_profile_file(Some(&path)).unwrap();
        assert!(state.profiles.global.contains_key("low_latency_mode"));
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn per_app_profile_and_diagnostics_actions_are_testable() {
        let mut state = GuiState::default();
        let mut backend = MockBackend::default();
        state.set_global_profile("vertical_sync", "on").unwrap();
        state
            .set_app_profile(r"C:\\Games\\Game.exe", "low_latency_mode", "ultra")
            .unwrap();
        state
            .select_profile_app(r"D:\\Elsewhere\\GAME.EXE")
            .unwrap();
        let (_, effective) = state.effective_selected_profile().unwrap();
        assert_eq!(
            effective["vertical_sync"].origin,
            crate::profiles::SettingOrigin::Global
        );
        assert_eq!(effective["low_latency_mode"].value, "ultra");
        assert_eq!(
            effective["low_latency_mode"].origin,
            crate::profiles::SettingOrigin::Application
        );
        state.page = NavPage::Profiles;
        assert!(state
            .render_page()
            .lines
            .iter()
            .any(|line| line.contains("application override")));

        let path =
            std::env::temp_dir().join(format!("nvdriver-cpl-gui-diag-{}.json", std::process::id()));
        assert_eq!(
            state.export_diagnostics(&mut backend, Some(&path)).unwrap(),
            path
        );
        let bundle = std::fs::read_to_string(&path).unwrap();
        assert!(bundle.contains("\"command\":\"diag\""));
        let _ = std::fs::remove_file(path);
    }
}
