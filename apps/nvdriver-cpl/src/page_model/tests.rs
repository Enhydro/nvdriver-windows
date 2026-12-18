use super::*;
use crate::backend::{AdapterInfo, Telemetry};
use crate::backend::{CudaUvaRange, PciLocation, TuningLimits, TuningState};
use crate::diagnostics::ScanoutReport;
use crate::display::DisplaySource;
use crate::display::DisplayTopology;
use crate::profiles::ProfileSet;
use nv_win_core::gpu::telemetry::GpuTelemetrySnapshot;

include!("tests/fixtures.rs");
include!("tests/page_invariants.rs");
include!("tests/page_content.rs");
include!("tests/golden_accessibility.rs");
