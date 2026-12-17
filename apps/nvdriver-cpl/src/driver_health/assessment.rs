//! `HealthAssessment` and its pure `from_inputs` decision logic.

use super::actions::build_actions;
use super::inputs::HealthInputs;
use super::problem_code::{
    classify_problem_code, problem_code_name, ProblemClass, CM_PROB_DEVICE_NOT_THERE, CM_PROB_NONE,
    CM_PROB_NOT_CONFIGURED, CM_PROB_PHANTOM,
};
use super::types::{DisplayProvider, IdentityMapping, SafeBootMode, ServiceState, Source};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HealthEvidence {
    pub provider: Source,
    pub driver_version: Source,
    pub driver_date: Source,
    pub problem_code: Source,
    pub service_state: Source,
    pub safe_boot: Source,
    pub adapter_backend: Source,
    pub display_provider: Source,
    pub identity_mapping: Source,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisplayAttribution {
    BasicDisplay,
    OurDriverVerified,
    Other(String),
    Unknown,
}

impl DisplayAttribution {
    pub const fn label(&self) -> &'static str {
        match self {
            DisplayAttribution::BasicDisplay => "basic_display_reported",
            DisplayAttribution::OurDriverVerified => "our_driver_verified",
            DisplayAttribution::Other(_) => "other",
            DisplayAttribution::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HealthState {
    DriverActive,
    SafeModeBasicDisplay,
    SafeModeDriverReported,
    BasicDisplayFallback,
    DriverDisabled,
    DriverStartFailed,
    DriverLoadBlocked,
    DriverNotInstalled,
    ReinstallRequired,
    RebootRequired,
    DeviceNotPresent,
    DeviceProblem,
    ServiceNotRunning,
    AdapterBackendUnavailable,
    Unknown,
}

impl HealthState {
    pub const fn label(self) -> &'static str {
        match self {
            HealthState::DriverActive => "driver_active",
            HealthState::SafeModeBasicDisplay => "safe_mode_basic_display",
            HealthState::SafeModeDriverReported => "safe_mode_driver_reported",
            HealthState::BasicDisplayFallback => "basic_display_fallback",
            HealthState::DriverDisabled => "driver_disabled",
            HealthState::DriverStartFailed => "driver_start_failed",
            HealthState::DriverLoadBlocked => "driver_load_blocked",
            HealthState::DriverNotInstalled => "driver_not_installed",
            HealthState::ReinstallRequired => "reinstall_required",
            HealthState::RebootRequired => "reboot_required",
            HealthState::DeviceNotPresent => "device_not_present",
            HealthState::DeviceProblem => "device_problem",
            HealthState::ServiceNotRunning => "service_not_running",
            HealthState::AdapterBackendUnavailable => "adapter_backend_unavailable",
            HealthState::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SafeAction {
    pub code: &'static str,
    pub title: String,
    pub detail: String,
    pub copyable_command: Option<String>,
    pub executed_by_panel: bool,
}

impl SafeAction {
    pub(crate) fn guidance(
        code: &'static str,
        title: &str,
        detail: impl Into<String>,
        command: Option<&str>,
    ) -> Self {
        Self {
            code,
            title: title.to_owned(),
            detail: detail.into(),
            copyable_command: command.map(str::to_owned),
            executed_by_panel: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HealthAssessment {
    pub state: HealthState,
    pub problem_code: Option<u32>,
    pub problem_name: Option<&'static str>,
    pub problem_class: Option<ProblemClass>,
    pub safe_boot: Option<SafeBootMode>,
    pub service_state: Option<ServiceState>,
    pub provider: Option<String>,
    pub driver_version: Option<String>,
    pub driver_date: Option<String>,
    pub display_provider: Option<DisplayProvider>,
    pub display_attribution: DisplayAttribution,
    pub display_attribution_reason: &'static str,
    pub display_attribution_detail: String,
    pub adapter_present: Option<bool>,
    pub backend_present: Option<bool>,
    pub device_instance_id: Option<String>,
    pub identity_mapping: IdentityMapping,
    pub evidence: HealthEvidence,
    pub actions: Vec<SafeAction>,
    pub source: Source,
    pub guidance_only: bool,
    pub mutating_actions_taken: bool,
    pub allow_driver_debug_in_safe_mode: bool,
}

impl Default for HealthAssessment {
    fn default() -> Self {
        HealthInputs::default().assess()
    }
}

pub(crate) fn present<T>(value: &Option<T>, source: Source) -> Source {
    if value.is_some() {
        source
    } else {
        Source::Unavailable
    }
}

pub(crate) fn provider_present(inputs: &HealthInputs) -> bool {
    inputs
        .provider
        .as_deref()
        .is_some_and(|provider| !provider.trim().is_empty())
}

pub(crate) fn push_action(actions: &mut Vec<SafeAction>, action: SafeAction) {
    if !actions.iter().any(|existing| existing.code == action.code) {
        actions.push(action);
    }
}

impl HealthAssessment {
    pub fn from_inputs(inputs: &HealthInputs) -> Self {
        let provider_present = provider_present(inputs);
        let service = inputs.service_state;
        let service_absent = service == Some(ServiceState::Absent);
        let problem_code = inputs.problem_code;
        let nonzero_problem = problem_code.filter(|code| *code != 0);
        let problem_class = problem_code.map(classify_problem_code);
        let problem_name = problem_code.and_then(problem_code_name);
        let problem_is_none_or_zero = matches!(problem_code, None | Some(CM_PROB_NONE));

        let safe_mode = inputs.safe_boot.and_then(|mode| match mode {
            SafeBootMode::Normal => Some(false),
            SafeBootMode::Minimal | SafeBootMode::Network | SafeBootMode::Other(_) => Some(true),
            SafeBootMode::Unknown => None,
        });
        let basic_display_reported =
            inputs.display_provider == Some(DisplayProvider::MicrosoftBasicDisplay);
        let our_driver_reported =
            provider_present || inputs.display_provider == Some(DisplayProvider::OurDriver);
        let driver_installed = if provider_present
            || matches!(
                service,
                Some(
                    ServiceState::Running
                        | ServiceState::Stopped
                        | ServiceState::StartPending
                        | ServiceState::StopPending
                        | ServiceState::Paused
                        | ServiceState::Disabled
                )
            ) {
            Some(true)
        } else if service_absent
            || inputs.problem_code.is_some_and(|code| {
                matches!(
                    code,
                    CM_PROB_NOT_CONFIGURED | CM_PROB_DEVICE_NOT_THERE | CM_PROB_PHANTOM
                )
            })
            || (inputs.adapter_present == Some(false)
                && inputs.backend_present == Some(false)
                && inputs.display_provider != Some(DisplayProvider::OurDriver))
        {
            Some(false)
        } else {
            None
        };

        let (display_attribution, display_attribution_reason) = match &inputs.display_provider {
            Some(DisplayProvider::MicrosoftBasicDisplay) => (
                DisplayAttribution::BasicDisplay,
                "display_provider_reports_basic_display",
            ),
            Some(DisplayProvider::OurDriver) => match inputs.identity_mapping {
                IdentityMapping::VerifiedSameAdapter => (
                    DisplayAttribution::OurDriverVerified,
                    "verified_same_adapter_mapping",
                ),
                IdentityMapping::VerifiedDifferentAdapter => (
                    DisplayAttribution::Other("verified_different_adapter".to_owned()),
                    "verified_different_adapter_mapping",
                ),
                IdentityMapping::Unverified => (
                    DisplayAttribution::Unknown,
                    "ccd_luid_to_nvadmin_mapping_unverified",
                ),
                IdentityMapping::Unavailable => {
                    (DisplayAttribution::Unknown, "identity_mapping_unavailable")
                }
            },
            Some(DisplayProvider::Other(name)) => (
                DisplayAttribution::Other(name.clone()),
                "display_provider_reports_other",
            ),
            Some(DisplayProvider::Unknown) | None => {
                (DisplayAttribution::Unknown, "display_provider_unavailable")
            }
        };
        let display_attribution_detail = match &display_attribution {
            DisplayAttribution::Other(name) => name.clone(),
            _ => display_attribution_reason.to_owned(),
        };

        let state = if safe_mode == Some(true) {
            if our_driver_reported {
                HealthState::SafeModeDriverReported
            } else {
                HealthState::SafeModeBasicDisplay
            }
        } else if let Some(code) = nonzero_problem {
            match classify_problem_code(code) {
                ProblemClass::Disabled => HealthState::DriverDisabled,
                ProblemClass::RebootRequired => HealthState::RebootRequired,
                ProblemClass::StartFailed => HealthState::DriverStartFailed,
                ProblemClass::LoadBlocked => HealthState::DriverLoadBlocked,
                ProblemClass::ReinstallRequired => HealthState::ReinstallRequired,
                ProblemClass::NotPresent => HealthState::DeviceNotPresent,
                _ => HealthState::DeviceProblem,
            }
        } else if service == Some(ServiceState::Disabled) {
            HealthState::DriverDisabled
        } else if basic_display_reported {
            HealthState::BasicDisplayFallback
        } else if driver_installed == Some(false) {
            HealthState::DriverNotInstalled
        } else if matches!(service, Some(ServiceState::Stopped)) && provider_present {
            HealthState::ServiceNotRunning
        } else if provider_present
            && matches!(service, Some(ServiceState::Running))
            && problem_is_none_or_zero
        {
            if inputs.adapter_present == Some(false) || inputs.backend_present == Some(false) {
                HealthState::AdapterBackendUnavailable
            } else {
                HealthState::DriverActive
            }
        } else if inputs.adapter_present == Some(false) && inputs.backend_present == Some(false) {
            HealthState::AdapterBackendUnavailable
        } else {
            HealthState::Unknown
        };

        let source = inputs.input_source;
        let evidence = HealthEvidence {
            provider: present(&inputs.provider, source),
            driver_version: present(&inputs.driver_version, source),
            driver_date: present(&inputs.driver_date, source),
            problem_code: present(&inputs.problem_code, source),
            service_state: present(&inputs.service_state, source),
            safe_boot: present(&inputs.safe_boot, source),
            adapter_backend: if inputs.adapter_present.is_some() || inputs.backend_present.is_some()
            {
                source
            } else {
                Source::Unavailable
            },
            display_provider: present(&inputs.display_provider, source),
            identity_mapping: if matches!(
                inputs.identity_mapping,
                IdentityMapping::VerifiedSameAdapter | IdentityMapping::VerifiedDifferentAdapter
            ) {
                source
            } else {
                Source::Unavailable
            },
        };

        let actions = build_actions(
            inputs,
            state,
            problem_class,
            safe_mode == Some(true),
            provider_present,
        );

        Self {
            state,
            problem_code,
            problem_name,
            problem_class,
            safe_boot: inputs.safe_boot,
            service_state: inputs.service_state,
            provider: inputs.provider.clone(),
            driver_version: inputs.driver_version.clone(),
            driver_date: inputs.driver_date.clone(),
            display_provider: inputs.display_provider.clone(),
            display_attribution,
            display_attribution_reason,
            display_attribution_detail,
            adapter_present: inputs.adapter_present,
            backend_present: inputs.backend_present,
            device_instance_id: inputs.device_instance_id.clone(),
            identity_mapping: inputs.identity_mapping,
            evidence,
            actions,
            source,
            guidance_only: true,
            mutating_actions_taken: false,
            allow_driver_debug_in_safe_mode: false,
        }
    }
}
