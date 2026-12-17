//! Injected `HealthInputs` record (no registry/SetupAPI/SCM reads here).

// CM_PROB_NONE is referenced by mock constructors in super::mock.
use super::types::{DisplayProvider, IdentityMapping, SafeBootMode, ServiceState, Source};

/// Injected input records for one driver/display health assessment.
///
/// All fields are optional so missing data stays `Unavailable` instead of
/// being fabricated. `input_source` labels every supplied field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HealthInputs {
    pub input_source: Source,
    pub provider: Option<String>,
    pub driver_version: Option<String>,
    pub driver_date: Option<String>,
    pub problem_code: Option<u32>,
    pub service_state: Option<ServiceState>,
    pub safe_boot: Option<SafeBootMode>,
    pub adapter_present: Option<bool>,
    pub backend_present: Option<bool>,
    pub display_provider: Option<DisplayProvider>,
    pub identity_mapping: IdentityMapping,
    pub device_instance_id: Option<String>,
}

impl Default for HealthInputs {
    fn default() -> Self {
        Self {
            input_source: Source::Unavailable,
            provider: None,
            driver_version: None,
            driver_date: None,
            problem_code: None,
            service_state: None,
            safe_boot: None,
            adapter_present: None,
            backend_present: None,
            display_provider: None,
            identity_mapping: IdentityMapping::Unverified,
            device_instance_id: None,
        }
    }
}

impl HealthInputs {
    /// Assess these inputs with [`super::assessment::HealthAssessment::from_inputs`].
    pub fn assess(&self) -> super::assessment::HealthAssessment {
        super::assessment::HealthAssessment::from_inputs(self)
    }
}
