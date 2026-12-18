use super::*;
use crate::backend::{AdapterInfo, Telemetry};
use crate::backend::{BackendError, GpuControlBackend, MockBackend};

struct FailingBackend;

impl GpuControlBackend for FailingBackend {
    fn enumerate_adapters(&mut self) -> Result<Vec<AdapterInfo>, BackendError> {
        Err(BackendError("NvAdmin unavailable (test)".to_owned()))
    }
    fn telemetry(&mut self, _adapter_id: u32) -> Result<Telemetry, BackendError> {
        Err(BackendError(
            "KMD_NVML_GET_TELEMETRY rejected (test)".to_owned(),
        ))
    }
    fn tuning_state(&mut self, _adapter_id: u32) -> Result<TuningState, BackendError> {
        Err(BackendError(
            "live tuning state is not wired (test)".to_owned(),
        ))
    }
    fn tuning_limits(&mut self, _adapter_id: u32) -> Result<TuningLimits, BackendError> {
        Err(BackendError(
            "live tuning limits are not available (test)".to_owned(),
        ))
    }
    fn set_tuning(&mut self, _adapter_id: u32, _state: TuningState) -> Result<(), BackendError> {
        Err(BackendError("live tuning writes are disabled".to_owned()))
    }
    fn display_topology(&mut self) -> Result<crate::display::DisplayTopology, BackendError> {
        Err(BackendError(
            "Windows CCD query unavailable (test)".to_owned(),
        ))
    }
    fn scanout_paths(&mut self) -> Result<crate::win_ccd::ScanoutPaths, BackendError> {
        Err(BackendError("CCD all paths unavailable (test)".to_owned()))
    }
    fn read_klog(&mut self) -> Result<Vec<u8>, BackendError> {
        Err(BackendError(
            "read-only KMD klog query unavailable (test)".to_owned(),
        ))
    }
    fn display_backend_status(&self) -> &'static str {
        "failing test backend"
    }
    fn unlock_status(&mut self, _adapter_id: u32) -> Result<Vec<String>, BackendError> {
        Err(BackendError(
            "unlock capability query failed (test)".to_owned(),
        ))
    }
}

include!("tests/pages_and_worker.rs");
include!("tests/actions_and_accessibility.rs");
