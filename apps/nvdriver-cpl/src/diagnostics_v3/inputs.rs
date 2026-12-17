//! Optional injected v3 input sections (null on Mock when not supplied).

use crate::driver_health::{HealthAssessment, Source};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OsBuildInfo {
    pub source: Source,
    pub version: String,
    pub build: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverPackageSummary {
    pub published_name: String,
    pub provider: Option<String>,
    pub version: Option<String>,
    pub date: Option<String>,
    pub loaded: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DriverStoreInventorySummary {
    pub source: Source,
    pub packages: Vec<DriverPackageSummary>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagedPackageFile {
    pub name: String,
    pub size_bytes: u64,
    pub digest: Option<String>,
    pub digest_algorithm: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StagedPackageSummary {
    pub source: Source,
    pub package_path: Option<String>,
    pub inf_name: Option<String>,
    pub files: Vec<StagedPackageFile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VmEvidenceSummary {
    pub source: Source,
    pub total_records: u32,
    pub parsed_records: u32,
    pub malformed_records: u32,
    pub ring_saturated: bool,
    pub wraparound_suspected: bool,
    pub gate_reached: Option<u32>,
    pub start_device_seen: bool,
    pub overall_verdict: String,
    pub tag_count: usize,
    pub bounded: bool,
}

impl VmEvidenceSummary {
    pub fn from_report(
        report: &nv_win_core::gpu::vm_evidence::VmEvidenceReport,
        source: Source,
    ) -> Self {
        use nv_win_core::gpu::vm_evidence::Verdict;
        let verdict = match report.overall {
            Verdict::Pass => "PASS",
            Verdict::Warn => "WARN",
            Verdict::Fail => "FAIL",
        };
        Self {
            source,
            total_records: report.total_records,
            parsed_records: report.parsed_records,
            malformed_records: report.malformed_records,
            ring_saturated: report.ring_saturated,
            wraparound_suspected: report.wraparound_suspected,
            gate_reached: report.gate_reached,
            start_device_seen: report.start_device_seen,
            overall_verdict: verdict.to_owned(),
            tag_count: report.tag_len,
            bounded: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiagnosticsV3Inputs {
    pub cp_version: String,
    pub os_build: Option<OsBuildInfo>,
    pub driver_health: Option<HealthAssessment>,
    pub driver_store: Option<DriverStoreInventorySummary>,
    pub staged_package: Option<StagedPackageSummary>,
    pub vm_evidence: Option<VmEvidenceSummary>,
}

impl Default for DiagnosticsV3Inputs {
    fn default() -> Self {
        Self {
            cp_version: env!("CARGO_PKG_VERSION").to_owned(),
            os_build: None,
            driver_health: None,
            driver_store: None,
            staged_package: None,
            vm_evidence: None,
        }
    }
}
