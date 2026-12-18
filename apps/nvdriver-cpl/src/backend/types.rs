#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdapterInfo {
    pub adapter_id: u32,
    pub name: String,
    pub branch: String,
    pub driver_version: u32,
    pub vram_total_mb: Option<u32>,
    pub vram_free_mb: Option<u32>,
    pub pci_location: Option<PciLocation>,
    pub rebar_state: Option<u32>,
    pub tcc_mode_state: Option<u8>,
    pub power_state: Option<u8>,
    pub nvenc_sessions_max: Option<u32>,
    pub feature_mask: Option<u32>,
    pub wddm_caps_mask: Option<u32>,
    pub cuda_api_version: Option<u32>,
    pub cuda_uva_range: Option<CudaUvaRange>,
    pub p2p_caps_mask: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CudaUvaRange {
    pub va_start: u64,
    pub va_end: u64,
}

pub(crate) fn format_cuda_uva_range(range: Option<CudaUvaRange>) -> String {
    match range {
        Some(range) => format!(
            "CUDA UVA range (reported): {:#018x} to {:#018x}",
            range.va_start, range.va_end
        ),
        None => "CUDA UVA range (reported): unavailable".to_owned(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PciLocation {
    pub domain: u32,
    pub bus: u32,
    pub device: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Telemetry {
    pub temp_c: Option<u32>,
    pub power_mw: Option<u32>,
    pub power_limit_mw: Option<u32>,
    pub fan_pct: Option<u32>,
    pub sm_clock_mhz: Option<u32>,
    pub mem_clock_mhz: Option<u32>,
    pub vram_used_mb: Option<u32>,
    pub vram_total_mb: Option<u32>,
    pub pstate: Option<u32>,
    pub gpu_util_pct: Option<u32>,
    pub mem_util_pct: Option<u32>,
    pub enc_util_pct: Option<u32>,
    pub dec_util_pct: Option<u32>,
    pub nvenc_sessions_max: Option<u32>,
    pub pcie_gen: Option<u32>,
    pub pcie_width: Option<u32>,
    pub ecc_errors: Option<u32>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TuningState {
    pub power_limit_mw: u32,
    pub fan_pct: u8,
    pub sm_clock_mhz: u32,
    pub mem_clock_mhz: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TuningLimits {
    pub min_power_mw: u32,
    pub max_power_mw: u32,
    pub max_fan_pct: u8,
    pub max_sm_clock_mhz: u32,
    pub max_mem_clock_mhz: u32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TuningRequest {
    pub power_limit_mw: Option<u32>,
    pub fan_pct: Option<u8>,
    pub sm_clock_mhz: Option<u32>,
    pub mem_clock_mhz: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackendError(pub String);

impl std::fmt::Display for BackendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BackendError {}

pub trait GpuControlBackend {
    fn is_mock(&self) -> bool {
        false
    }
    fn enumerate_adapters(&mut self) -> Result<Vec<AdapterInfo>, BackendError>;
    fn telemetry(&mut self, adapter_id: u32) -> Result<Telemetry, BackendError>;
    fn tuning_state(&mut self, adapter_id: u32) -> Result<TuningState, BackendError>;
    fn tuning_limits(&mut self, adapter_id: u32) -> Result<TuningLimits, BackendError>;
    fn set_tuning(&mut self, adapter_id: u32, state: TuningState) -> Result<(), BackendError>;
    fn display_topology(&mut self) -> Result<crate::display::DisplayTopology, BackendError>;
    fn scanout_paths(&mut self) -> Result<crate::win_ccd::ScanoutPaths, BackendError>;
    fn read_klog(&mut self) -> Result<Vec<u8>, BackendError> {
        Err(BackendError(
            "read-only KMD klog query is unavailable".to_owned(),
        ))
    }
    fn display_backend_status(&self) -> &'static str;
    fn unlock_status(&mut self, adapter_id: u32) -> Result<Vec<String>, BackendError>;
}
