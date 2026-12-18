mod mock;
mod types;
#[cfg(windows)]
mod win;
#[cfg(windows)]
mod win32;

pub use mock::MockBackend;
pub(crate) use types::format_cuda_uva_range;
pub use types::{
    AdapterInfo, BackendError, CudaUvaRange, GpuControlBackend, PciLocation, Telemetry,
    TuningLimits, TuningRequest, TuningState,
};
#[cfg(windows)]
pub use win::WinBackend;

#[cfg(test)]
mod tests;
