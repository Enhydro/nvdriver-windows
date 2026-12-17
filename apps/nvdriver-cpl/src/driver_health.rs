//! Pure, read-only driver-health assessment model.
//!
//! This module classifies SetupAPI/Configuration Manager problem codes
//! (`CM_PROB_*` from the public `cfg.h` contract) and produces ordered,
//! guidance-only recovery actions. Every input is injected: no registry
//! read, no SetupAPI/SCM FFI, no process spawn, and no mutation happen
//! here. In particular, safe-boot state is an injected input; the classic
//! `SafeBoot\Option` registry mechanism is UNVERIFIED and is not read by
//! this module.
//!
//! Problem-code names and values follow the public Windows `cfg.h`
//! constants and the public Device Manager error-code table. Unknown
//! nonzero codes are preserved numerically and are never guessed.

use crate::json::quote;

pub const CM_PROB_NONE: u32 = 0x0000_0000;
pub const CM_PROB_NOT_CONFIGURED: u32 = 0x0000_0001;
pub const CM_PROB_DEVLOADER_FAILED: u32 = 0x0000_0002;
pub const CM_PROB_OUT_OF_MEMORY: u32 = 0x0000_0003;
pub const CM_PROB_ENTRY_IS_WRONG_TYPE: u32 = 0x0000_0004;
pub const CM_PROB_LACKED_ARBITRATOR: u32 = 0x0000_0005;
pub const CM_PROB_BOOT_CONFIG_CONFLICT: u32 = 0x0000_0006;
pub const CM_PROB_FAILED_FILTER: u32 = 0x0000_0007;
pub const CM_PROB_DEVLOADER_NOT_FOUND: u32 = 0x0000_0008;
pub const CM_PROB_INVALID_DATA: u32 = 0x0000_0009;
pub const CM_PROB_FAILED_START: u32 = 0x0000_000A;
pub const CM_PROB_LIAR: u32 = 0x0000_000B;
pub const CM_PROB_NORMAL_CONFLICT: u32 = 0x0000_000C;
pub const CM_PROB_NOT_VERIFIED: u32 = 0x0000_000D;
pub const CM_PROB_NEED_RESTART: u32 = 0x0000_000E;
pub const CM_PROB_REENUMERATION: u32 = 0x0000_000F;
pub const CM_PROB_PARTIAL_LOG_CONF: u32 = 0x0000_0010;
pub const CM_PROB_UNKNOWN_RESOURCE: u32 = 0x0000_0011;
pub const CM_PROB_REINSTALL: u32 = 0x0000_0012;
pub const CM_PROB_REGISTRY: u32 = 0x0000_0013;
pub const CM_PROB_VXDLDR: u32 = 0x0000_0014;
pub const CM_PROB_WILL_BE_REMOVED: u32 = 0x0000_0015;
pub const CM_PROB_DISABLED: u32 = 0x0000_0016;
pub const CM_PROB_DEVLOADER_NOT_READY: u32 = 0x0000_0017;
pub const CM_PROB_DEVICE_NOT_THERE: u32 = 0x0000_0018;
pub const CM_PROB_MOVED: u32 = 0x0000_0019;
pub const CM_PROB_TOO_EARLY: u32 = 0x0000_001A;
pub const CM_PROB_NO_VALID_LOG_CONF: u32 = 0x0000_001B;
pub const CM_PROB_FAILED_INSTALL: u32 = 0x0000_001C;
pub const CM_PROB_HARDWARE_DISABLED: u32 = 0x0000_001D;
pub const CM_PROB_CANT_SHARE_IRQ: u32 = 0x0000_001E;
pub const CM_PROB_FAILED_ADD: u32 = 0x0000_001F;
pub const CM_PROB_DISABLED_SERVICE: u32 = 0x0000_0020;
pub const CM_PROB_TRANSLATION_FAILED: u32 = 0x0000_0021;
pub const CM_PROB_NO_SOFTCONFIG: u32 = 0x0000_0022;
pub const CM_PROB_BIOS_TABLE: u32 = 0x0000_0023;
pub const CM_PROB_IRQ_TRANSLATION_FAILED: u32 = 0x0000_0024;
pub const CM_PROB_FAILED_DRIVER_ENTRY: u32 = 0x0000_0025;
pub const CM_PROB_DRIVER_FAILED_PRIOR_UNLOAD: u32 = 0x0000_0026;
pub const CM_PROB_DRIVER_FAILED_LOAD: u32 = 0x0000_0027;
pub const CM_PROB_DRIVER_SERVICE_KEY_INVALID: u32 = 0x0000_0028;
pub const CM_PROB_LEGACY_SERVICE_NO_DEVICES: u32 = 0x0000_0029;
pub const CM_PROB_DUPLICATE_DEVICE: u32 = 0x0000_002A;
pub const CM_PROB_FAILED_POST_START: u32 = 0x0000_002B;
pub const CM_PROB_HALTED: u32 = 0x0000_002C;
pub const CM_PROB_PHANTOM: u32 = 0x0000_002D;
pub const CM_PROB_SYSTEM_SHUTDOWN: u32 = 0x0000_002E;
pub const CM_PROB_HELD_FOR_EJECT: u32 = 0x0000_002F;
pub const CM_PROB_DRIVER_BLOCKED: u32 = 0x0000_0030;
pub const CM_PROB_REGISTRY_TOO_LARGE: u32 = 0x0000_0031;
pub const CM_PROB_SETPROPERTIES_FAILED: u32 = 0x0000_0032;
pub const CM_PROB_WAITING_ON_DEPENDENCY: u32 = 0x0000_0033;
pub const CM_PROB_UNSIGNED_DRIVER: u32 = 0x0000_0034;
pub const CM_PROB_USED_BY_DEBUGGER: u32 = 0x0000_0035;
pub const CM_PROB_DEVICE_RESET: u32 = 0x0000_0036;
pub const CM_PROB_CONSOLE_LOCKED: u32 = 0x0000_0037;
pub const CM_PROB_NEED_CLASS_CONFIG: u32 = 0x0000_0038;
pub const CM_PROB_GUEST_ASSIGNMENT_FAILED: u32 = 0x0000_0039;

/// Evidence/source labels used by the panel's honesty contract.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    BackendQuery,
    Mock,
    SyntheticOfflineModel,
    Unavailable,
}

impl Source {
    pub const fn label(self) -> &'static str {
        match self {
            Source::BackendQuery => "backend_query",
            Source::Mock => "mock",
            Source::SyntheticOfflineModel => "synthetic_offline_model",
            Source::Unavailable => "unavailable",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "backend_query" => Ok(Source::BackendQuery),
            "mock" => Ok(Source::Mock),
            "synthetic_offline_model" => Ok(Source::SyntheticOfflineModel),
            "unavailable" => Ok(Source::Unavailable),
            other => Err(format!("unknown source label {other:?}")),
        }
    }
}

/// Classification of a `CM_PROB_*` problem code for safe guidance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProblemClass {
    None,
    Disabled,
    RebootRequired,
    StartFailed,
    LoadBlocked,
    ReinstallRequired,
    NotPresent,
    ResourceConflict,
    PendingOrTransient,
    InvalidOrRegistry,
    OtherKnown,
    Unknown,
}

impl ProblemClass {
    pub const fn label(self) -> &'static str {
        match self {
            ProblemClass::None => "none",
            ProblemClass::Disabled => "disabled",
            ProblemClass::RebootRequired => "reboot_required",
            ProblemClass::StartFailed => "start_failed",
            ProblemClass::LoadBlocked => "load_blocked",
            ProblemClass::ReinstallRequired => "reinstall_required",
            ProblemClass::NotPresent => "not_present",
            ProblemClass::ResourceConflict => "resource_conflict",
            ProblemClass::PendingOrTransient => "pending_or_transient",
            ProblemClass::InvalidOrRegistry => "invalid_or_registry",
            ProblemClass::OtherKnown => "other_known",
            ProblemClass::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SafeBootMode {
    Normal,
    Minimal,
    Network,
    Other(u32),
    Unknown,
}

impl SafeBootMode {
    pub fn is_safe_mode(self) -> bool {
        matches!(
            self,
            SafeBootMode::Minimal | SafeBootMode::Network | SafeBootMode::Other(_)
        )
    }

    pub const fn label(self) -> &'static str {
        match self {
            SafeBootMode::Normal => "normal",
            SafeBootMode::Minimal => "minimal",
            SafeBootMode::Network => "network",
            SafeBootMode::Other(_) => "other",
            SafeBootMode::Unknown => "unknown",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "normal" => Ok(SafeBootMode::Normal),
            "minimal" => Ok(SafeBootMode::Minimal),
            "network" => Ok(SafeBootMode::Network),
            "unknown" => Ok(SafeBootMode::Unknown),
            raw if raw.starts_with("other:") => raw["other:".len()..]
                .parse::<u32>()
                .map(SafeBootMode::Other)
                .map_err(|_| "safe-boot other value must be an unsigned integer".to_owned()),
            other => Err(format!(
                "unknown safe-boot mode {other:?}; expected normal|minimal|network|unknown|other:N"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServiceState {
    Running,
    Stopped,
    StartPending,
    StopPending,
    Paused,
    Disabled,
    Absent,
    Unknown,
}

impl ServiceState {
    pub const fn label(self) -> &'static str {
        match self {
            ServiceState::Running => "running",
            ServiceState::Stopped => "stopped",
            ServiceState::StartPending => "start_pending",
            ServiceState::StopPending => "stop_pending",
            ServiceState::Paused => "paused",
            ServiceState::Disabled => "disabled",
            ServiceState::Absent => "absent",
            ServiceState::Unknown => "unknown",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "running" => Ok(ServiceState::Running),
            "stopped" => Ok(ServiceState::Stopped),
            "start_pending" => Ok(ServiceState::StartPending),
            "stop_pending" => Ok(ServiceState::StopPending),
            "paused" => Ok(ServiceState::Paused),
            "disabled" => Ok(ServiceState::Disabled),
            "absent" => Ok(ServiceState::Absent),
            "unknown" => Ok(ServiceState::Unknown),
            other => Err(format!(
                "unknown service state {other:?}; expected running|stopped|start_pending|stop_pending|paused|disabled|absent|unknown"
            )),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DisplayProvider {
    OurDriver,
    MicrosoftBasicDisplay,
    Other(String),
    Unknown,
}

impl DisplayProvider {
    pub fn label(&self) -> &'static str {
        match self {
            DisplayProvider::OurDriver => "our_driver",
            DisplayProvider::MicrosoftBasicDisplay => "microsoft_basic_display",
            DisplayProvider::Other(_) => "other",
            DisplayProvider::Unknown => "unknown",
        }
    }

    pub fn detail(&self) -> String {
        match self {
            DisplayProvider::OurDriver => "our_driver".to_owned(),
            DisplayProvider::MicrosoftBasicDisplay => "microsoft_basic_display".to_owned(),
            DisplayProvider::Other(name) => format!("other:{name}"),
            DisplayProvider::Unknown => "unknown".to_owned(),
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw {
            "our_driver" | "nvdriver" => Ok(DisplayProvider::OurDriver),
            "microsoft_basic_display" | "basic" | "basic_display" => {
                Ok(DisplayProvider::MicrosoftBasicDisplay)
            }
            "unknown" => Ok(DisplayProvider::Unknown),
            raw if raw.starts_with("other:") => {
                Ok(DisplayProvider::Other(raw["other:".len()..].to_owned()))
            }
            other => Err(format!(
                "unknown display provider {other:?}; expected our_driver|basic|unknown|other:NAME"
            )),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IdentityMapping {
    #[default]
    Unverified,
    VerifiedSameAdapter,
    VerifiedDifferentAdapter,
    Unavailable,
}

impl IdentityMapping {
    pub const fn label(self) -> &'static str {
        match self {
            IdentityMapping::Unverified => "unverified",
            IdentityMapping::VerifiedSameAdapter => "verified_same_adapter",
            IdentityMapping::VerifiedDifferentAdapter => "verified_different_adapter",
            IdentityMapping::Unavailable => "unavailable",
        }
    }
}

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
    fn mock() -> Self {
        Self {
            input_source: Source::Mock,
            provider: None,
            driver_version: None,
            driver_date: None,
            problem_code: Some(CM_PROB_NONE),
            service_state: None,
            safe_boot: Some(SafeBootMode::Normal),
            adapter_present: None,
            backend_present: None,
            display_provider: None,
            identity_mapping: IdentityMapping::Unverified,
            device_instance_id: None,
        }
    }

    pub fn healthy_mock() -> Self {
        Self {
            provider: Some("nvdriver_wddm (mock)".to_owned()),
            driver_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            driver_date: Some("2026-01-01".to_owned()),
            service_state: Some(ServiceState::Running),
            adapter_present: Some(true),
            backend_present: Some(true),
            display_provider: Some(DisplayProvider::OurDriver),
            ..Self::mock()
        }
    }

    pub fn basic_display_mock() -> Self {
        Self {
            provider: None,
            driver_version: None,
            driver_date: None,
            problem_code: None,
            service_state: Some(ServiceState::Absent),
            safe_boot: Some(SafeBootMode::Normal),
            adapter_present: Some(false),
            backend_present: Some(false),
            display_provider: Some(DisplayProvider::MicrosoftBasicDisplay),
            ..Self::mock()
        }
    }

    pub fn safe_mode_mock() -> Self {
        Self {
            provider: None,
            driver_version: None,
            driver_date: None,
            problem_code: None,
            service_state: Some(ServiceState::Absent),
            safe_boot: Some(SafeBootMode::Minimal),
            adapter_present: Some(false),
            backend_present: Some(false),
            display_provider: Some(DisplayProvider::MicrosoftBasicDisplay),
            ..Self::mock()
        }
    }

    pub fn disabled_mock() -> Self {
        Self {
            provider: Some("nvdriver_wddm (mock)".to_owned()),
            driver_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            driver_date: Some("2026-01-01".to_owned()),
            problem_code: Some(CM_PROB_DISABLED),
            service_state: Some(ServiceState::Disabled),
            safe_boot: Some(SafeBootMode::Normal),
            adapter_present: Some(false),
            backend_present: Some(false),
            display_provider: Some(DisplayProvider::MicrosoftBasicDisplay),
            ..Self::mock()
        }
    }

    pub fn failed_start_mock() -> Self {
        Self {
            provider: Some("nvdriver_wddm (mock)".to_owned()),
            driver_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            driver_date: Some("2026-01-01".to_owned()),
            problem_code: Some(CM_PROB_FAILED_START),
            service_state: Some(ServiceState::Stopped),
            safe_boot: Some(SafeBootMode::Normal),
            adapter_present: Some(false),
            backend_present: Some(false),
            display_provider: Some(DisplayProvider::MicrosoftBasicDisplay),
            ..Self::mock()
        }
    }

    pub fn unsigned_mock() -> Self {
        Self {
            provider: Some("nvdriver_wddm (mock)".to_owned()),
            driver_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            driver_date: Some("2026-01-01".to_owned()),
            problem_code: Some(CM_PROB_UNSIGNED_DRIVER),
            service_state: Some(ServiceState::Stopped),
            safe_boot: Some(SafeBootMode::Normal),
            adapter_present: Some(false),
            backend_present: Some(false),
            display_provider: Some(DisplayProvider::MicrosoftBasicDisplay),
            ..Self::mock()
        }
    }

    pub fn restart_required_mock() -> Self {
        Self {
            provider: Some("nvdriver_wddm (mock)".to_owned()),
            driver_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            driver_date: Some("2026-01-01".to_owned()),
            problem_code: Some(CM_PROB_NEED_RESTART),
            service_state: Some(ServiceState::Running),
            safe_boot: Some(SafeBootMode::Normal),
            adapter_present: Some(true),
            backend_present: Some(true),
            display_provider: Some(DisplayProvider::MicrosoftBasicDisplay),
            ..Self::mock()
        }
    }

    pub fn absent_mock() -> Self {
        Self {
            provider: None,
            driver_version: None,
            driver_date: None,
            problem_code: Some(CM_PROB_NONE),
            service_state: Some(ServiceState::Absent),
            safe_boot: Some(SafeBootMode::Normal),
            adapter_present: Some(false),
            backend_present: Some(false),
            display_provider: None,
            ..Self::mock()
        }
    }

    pub fn backend_unavailable_mock() -> Self {
        Self {
            provider: Some("nvdriver_wddm (mock)".to_owned()),
            driver_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            driver_date: Some("2026-01-01".to_owned()),
            problem_code: Some(CM_PROB_NONE),
            service_state: Some(ServiceState::Running),
            safe_boot: Some(SafeBootMode::Normal),
            adapter_present: Some(false),
            backend_present: Some(false),
            display_provider: Some(DisplayProvider::OurDriver),
            ..Self::mock()
        }
    }

    pub fn safe_mode_with_driver_mock() -> Self {
        Self {
            provider: Some("nvdriver_wddm (mock)".to_owned()),
            driver_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            driver_date: Some("2026-01-01".to_owned()),
            problem_code: Some(CM_PROB_NONE),
            service_state: Some(ServiceState::Running),
            safe_boot: Some(SafeBootMode::Minimal),
            adapter_present: Some(true),
            backend_present: Some(true),
            display_provider: Some(DisplayProvider::OurDriver),
            ..Self::mock()
        }
    }

    pub fn unknown_problem_mock() -> Self {
        Self {
            provider: Some("nvdriver_wddm (mock)".to_owned()),
            driver_version: Some(env!("CARGO_PKG_VERSION").to_owned()),
            driver_date: Some("2026-01-01".to_owned()),
            problem_code: Some(0xFFFF),
            service_state: Some(ServiceState::Stopped),
            safe_boot: Some(SafeBootMode::Normal),
            adapter_present: Some(false),
            backend_present: Some(false),
            display_provider: Some(DisplayProvider::MicrosoftBasicDisplay),
            ..Self::mock()
        }
    }

    pub fn mock_scenario(name: &str) -> Result<Self, String> {
        match name {
            "healthy" => Ok(Self::healthy_mock()),
            "basic-display" | "basic" => Ok(Self::basic_display_mock()),
            "safe-mode" => Ok(Self::safe_mode_mock()),
            "safe-mode-driver" | "safe-mode-reported" => Ok(Self::safe_mode_with_driver_mock()),
            "disabled" => Ok(Self::disabled_mock()),
            "failed-start" => Ok(Self::failed_start_mock()),
            "unsigned" | "blocked" => Ok(Self::unsigned_mock()),
            "restart-required" => Ok(Self::restart_required_mock()),
            "absent" => Ok(Self::absent_mock()),
            "backend-unavailable" => Ok(Self::backend_unavailable_mock()),
            "unknown-problem" => Ok(Self::unknown_problem_mock()),
            other => Err(format!(
                "unknown driver health scenario {other:?}; expected healthy|basic-display|safe-mode|safe-mode-driver|disabled|failed-start|unsigned|restart-required|absent|backend-unavailable|unknown-problem"
            )),
        }
    }

    pub fn assess(&self) -> HealthAssessment {
        HealthAssessment::from_inputs(self)
    }
}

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
    fn guidance(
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

/// Return the public `CM_PROB_*` symbolic name, or `None` for an unknown code.
pub fn problem_code_name(code: u32) -> Option<&'static str> {
    Some(match code {
        CM_PROB_NONE => "CM_PROB_NONE",
        CM_PROB_NOT_CONFIGURED => "CM_PROB_NOT_CONFIGURED",
        CM_PROB_DEVLOADER_FAILED => "CM_PROB_DEVLOADER_FAILED",
        CM_PROB_OUT_OF_MEMORY => "CM_PROB_OUT_OF_MEMORY",
        CM_PROB_ENTRY_IS_WRONG_TYPE => "CM_PROB_ENTRY_IS_WRONG_TYPE",
        CM_PROB_LACKED_ARBITRATOR => "CM_PROB_LACKED_ARBITRATOR",
        CM_PROB_BOOT_CONFIG_CONFLICT => "CM_PROB_BOOT_CONFIG_CONFLICT",
        CM_PROB_FAILED_FILTER => "CM_PROB_FAILED_FILTER",
        CM_PROB_DEVLOADER_NOT_FOUND => "CM_PROB_DEVLOADER_NOT_FOUND",
        CM_PROB_INVALID_DATA => "CM_PROB_INVALID_DATA",
        CM_PROB_FAILED_START => "CM_PROB_FAILED_START",
        CM_PROB_LIAR => "CM_PROB_LIAR",
        CM_PROB_NORMAL_CONFLICT => "CM_PROB_NORMAL_CONFLICT",
        CM_PROB_NOT_VERIFIED => "CM_PROB_NOT_VERIFIED",
        CM_PROB_NEED_RESTART => "CM_PROB_NEED_RESTART",
        CM_PROB_REENUMERATION => "CM_PROB_REENUMERATION",
        CM_PROB_PARTIAL_LOG_CONF => "CM_PROB_PARTIAL_LOG_CONF",
        CM_PROB_UNKNOWN_RESOURCE => "CM_PROB_UNKNOWN_RESOURCE",
        CM_PROB_REINSTALL => "CM_PROB_REINSTALL",
        CM_PROB_REGISTRY => "CM_PROB_REGISTRY",
        CM_PROB_VXDLDR => "CM_PROB_VXDLDR",
        CM_PROB_WILL_BE_REMOVED => "CM_PROB_WILL_BE_REMOVED",
        CM_PROB_DISABLED => "CM_PROB_DISABLED",
        CM_PROB_DEVLOADER_NOT_READY => "CM_PROB_DEVLOADER_NOT_READY",
        CM_PROB_DEVICE_NOT_THERE => "CM_PROB_DEVICE_NOT_THERE",
        CM_PROB_MOVED => "CM_PROB_MOVED",
        CM_PROB_TOO_EARLY => "CM_PROB_TOO_EARLY",
        CM_PROB_NO_VALID_LOG_CONF => "CM_PROB_NO_VALID_LOG_CONF",
        CM_PROB_FAILED_INSTALL => "CM_PROB_FAILED_INSTALL",
        CM_PROB_HARDWARE_DISABLED => "CM_PROB_HARDWARE_DISABLED",
        CM_PROB_CANT_SHARE_IRQ => "CM_PROB_CANT_SHARE_IRQ",
        CM_PROB_FAILED_ADD => "CM_PROB_FAILED_ADD",
        CM_PROB_DISABLED_SERVICE => "CM_PROB_DISABLED_SERVICE",
        CM_PROB_TRANSLATION_FAILED => "CM_PROB_TRANSLATION_FAILED",
        CM_PROB_NO_SOFTCONFIG => "CM_PROB_NO_SOFTCONFIG",
        CM_PROB_BIOS_TABLE => "CM_PROB_BIOS_TABLE",
        CM_PROB_IRQ_TRANSLATION_FAILED => "CM_PROB_IRQ_TRANSLATION_FAILED",
        CM_PROB_FAILED_DRIVER_ENTRY => "CM_PROB_FAILED_DRIVER_ENTRY",
        CM_PROB_DRIVER_FAILED_PRIOR_UNLOAD => "CM_PROB_DRIVER_FAILED_PRIOR_UNLOAD",
        CM_PROB_DRIVER_FAILED_LOAD => "CM_PROB_DRIVER_FAILED_LOAD",
        CM_PROB_DRIVER_SERVICE_KEY_INVALID => "CM_PROB_DRIVER_SERVICE_KEY_INVALID",
        CM_PROB_LEGACY_SERVICE_NO_DEVICES => "CM_PROB_LEGACY_SERVICE_NO_DEVICES",
        CM_PROB_DUPLICATE_DEVICE => "CM_PROB_DUPLICATE_DEVICE",
        CM_PROB_FAILED_POST_START => "CM_PROB_FAILED_POST_START",
        CM_PROB_HALTED => "CM_PROB_HALTED",
        CM_PROB_PHANTOM => "CM_PROB_PHANTOM",
        CM_PROB_SYSTEM_SHUTDOWN => "CM_PROB_SYSTEM_SHUTDOWN",
        CM_PROB_HELD_FOR_EJECT => "CM_PROB_HELD_FOR_EJECT",
        CM_PROB_DRIVER_BLOCKED => "CM_PROB_DRIVER_BLOCKED",
        CM_PROB_REGISTRY_TOO_LARGE => "CM_PROB_REGISTRY_TOO_LARGE",
        CM_PROB_SETPROPERTIES_FAILED => "CM_PROB_SETPROPERTIES_FAILED",
        CM_PROB_WAITING_ON_DEPENDENCY => "CM_PROB_WAITING_ON_DEPENDENCY",
        CM_PROB_UNSIGNED_DRIVER => "CM_PROB_UNSIGNED_DRIVER",
        CM_PROB_USED_BY_DEBUGGER => "CM_PROB_USED_BY_DEBUGGER",
        CM_PROB_DEVICE_RESET => "CM_PROB_DEVICE_RESET",
        CM_PROB_CONSOLE_LOCKED => "CM_PROB_CONSOLE_LOCKED",
        CM_PROB_NEED_CLASS_CONFIG => "CM_PROB_NEED_CLASS_CONFIG",
        CM_PROB_GUEST_ASSIGNMENT_FAILED => "CM_PROB_GUEST_ASSIGNMENT_FAILED",
        _ => return None,
    })
}

/// Parse a decimal, `0x`-hex, or `CM_PROB_*` symbolic problem code.
pub fn parse_problem_code(raw: &str) -> Result<u32, String> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed
        .strip_prefix("0x")
        .or_else(|| trimmed.strip_prefix("0X"))
    {
        return u32::from_str_radix(hex, 16)
            .map_err(|_| format!("invalid hexadecimal problem code {raw:?}"));
    }
    if trimmed.chars().all(|ch| ch.is_ascii_digit()) && !trimmed.is_empty() {
        return trimmed
            .parse::<u32>()
            .map_err(|_| format!("invalid decimal problem code {raw:?}"));
    }
    let upper = trimmed.to_ascii_uppercase();
    let name = if upper.starts_with("CM_PROB_") {
        upper
    } else {
        format!("CM_PROB_{upper}")
    };
    for code in 0..=CM_PROB_GUEST_ASSIGNMENT_FAILED {
        if problem_code_name(code) == Some(name.as_str()) {
            return Ok(code);
        }
    }
    Err(format!("unknown problem code name {raw:?}"))
}

/// Classify a problem code without guessing unknown values.
pub fn classify_problem_code(code: u32) -> ProblemClass {
    match code {
        CM_PROB_NONE => return ProblemClass::None,
        CM_PROB_DISABLED | CM_PROB_HARDWARE_DISABLED | CM_PROB_DISABLED_SERVICE => {
            return ProblemClass::Disabled;
        }
        CM_PROB_NEED_RESTART => return ProblemClass::RebootRequired,
        CM_PROB_DEVLOADER_FAILED
        | CM_PROB_FAILED_FILTER
        | CM_PROB_FAILED_START
        | CM_PROB_FAILED_ADD
        | CM_PROB_FAILED_DRIVER_ENTRY
        | CM_PROB_DRIVER_FAILED_PRIOR_UNLOAD
        | CM_PROB_DRIVER_FAILED_LOAD
        | CM_PROB_FAILED_POST_START
        | CM_PROB_HALTED => return ProblemClass::StartFailed,
        CM_PROB_DRIVER_SERVICE_KEY_INVALID | CM_PROB_DRIVER_BLOCKED | CM_PROB_UNSIGNED_DRIVER => {
            return ProblemClass::LoadBlocked
        }
        CM_PROB_NOT_CONFIGURED
        | CM_PROB_PARTIAL_LOG_CONF
        | CM_PROB_REINSTALL
        | CM_PROB_NO_VALID_LOG_CONF
        | CM_PROB_FAILED_INSTALL => return ProblemClass::ReinstallRequired,
        CM_PROB_DEVICE_NOT_THERE | CM_PROB_MOVED | CM_PROB_BIOS_TABLE | CM_PROB_PHANTOM => {
            return ProblemClass::NotPresent
        }
        CM_PROB_LACKED_ARBITRATOR
        | CM_PROB_BOOT_CONFIG_CONFLICT
        | CM_PROB_NORMAL_CONFLICT
        | CM_PROB_UNKNOWN_RESOURCE
        | CM_PROB_CANT_SHARE_IRQ
        | CM_PROB_TRANSLATION_FAILED
        | CM_PROB_NO_SOFTCONFIG
        | CM_PROB_IRQ_TRANSLATION_FAILED => return ProblemClass::ResourceConflict,
        CM_PROB_REENUMERATION
        | CM_PROB_DEVLOADER_NOT_READY
        | CM_PROB_WILL_BE_REMOVED
        | CM_PROB_TOO_EARLY
        | CM_PROB_SYSTEM_SHUTDOWN
        | CM_PROB_HELD_FOR_EJECT
        | CM_PROB_WAITING_ON_DEPENDENCY
        | CM_PROB_USED_BY_DEBUGGER
        | CM_PROB_DEVICE_RESET
        | CM_PROB_CONSOLE_LOCKED
        | CM_PROB_NEED_CLASS_CONFIG => return ProblemClass::PendingOrTransient,
        CM_PROB_ENTRY_IS_WRONG_TYPE
        | CM_PROB_REGISTRY
        | CM_PROB_NOT_VERIFIED
        | CM_PROB_LIAR
        | CM_PROB_INVALID_DATA
        | CM_PROB_REGISTRY_TOO_LARGE
        | CM_PROB_SETPROPERTIES_FAILED => return ProblemClass::InvalidOrRegistry,
        _ => {}
    }
    if problem_code_name(code).is_some() {
        ProblemClass::OtherKnown
    } else {
        ProblemClass::Unknown
    }
}

fn present<T>(value: &Option<T>, source: Source) -> Source {
    if value.is_some() {
        source
    } else {
        Source::Unavailable
    }
}

fn provider_present(inputs: &HealthInputs) -> bool {
    inputs
        .provider
        .as_deref()
        .is_some_and(|provider| !provider.trim().is_empty())
}

fn push_action(actions: &mut Vec<SafeAction>, action: SafeAction) {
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

    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![
            format!(
                "Driver health assessment (source: {}; read-only model; nothing was executed)",
                self.source.label()
            ),
            format!("  State: {}", self.state.label()),
            format!(
                "  Problem code: {} (source: {})",
                self.problem_code.map_or_else(
                    || "UNKNOWN".to_owned(),
                    |code| format!(
                        "{code} ({})",
                        self.problem_name.map_or("UNKNOWN", |name| name)
                    )
                ),
                self.evidence.problem_code.label()
            ),
            format!(
                "  Problem class: {} (source: {})",
                self.problem_class.map_or("UNKNOWN", |class| class.label()),
                self.evidence.problem_code.label()
            ),
            format!(
                "  Driver provider: {} (source: {})",
                self.provider.as_deref().unwrap_or("UNKNOWN"),
                self.evidence.provider.label()
            ),
            format!(
                "  Driver version/date: {} / {} (source: {})",
                self.driver_version.as_deref().unwrap_or("UNKNOWN"),
                self.driver_date.as_deref().unwrap_or("UNKNOWN"),
                if self.driver_version.is_some() || self.driver_date.is_some() {
                    self.source.label()
                } else {
                    Source::Unavailable.label()
                }
            ),
            format!(
                "  Service state: {} (source: {})",
                self.service_state.map_or("UNKNOWN", ServiceState::label),
                self.evidence.service_state.label()
            ),
            format!(
                "  Safe boot: {} (injected input, source: {}; registry read not performed)",
                self.safe_boot.map_or("UNKNOWN", SafeBootMode::label),
                self.evidence.safe_boot.label()
            ),
            format!(
                "  Active display provider: {} (source: {})",
                self.display_provider
                    .as_ref()
                    .map_or_else(|| "UNKNOWN".to_owned(), DisplayProvider::detail),
                self.evidence.display_provider.label()
            ),
            format!(
                "  Display attribution: {} ({}) (source: {})",
                self.display_attribution.label(),
                self.display_attribution_detail,
                self.evidence.identity_mapping.label()
            ),
            format!(
                "  Adapter present: {}; NvAdmin backend present: {} (source: {})",
                optional_bool(self.adapter_present),
                optional_bool(self.backend_present),
                self.evidence.adapter_backend.label()
            ),
            format!(
                "  Identity mapping: {} (source: {})",
                self.identity_mapping.label(),
                self.evidence.identity_mapping.label()
            ),
            format!(
                "  Mutating actions taken: {}; guidance only: {}; KMD debug allowed in safe mode: {}",
                self.mutating_actions_taken, self.guidance_only, self.allow_driver_debug_in_safe_mode
            ),
            "  Ordered safe next actions (guidance only; run any command manually):".to_owned(),
        ];
        if self.actions.is_empty() {
            lines.push("    (none)".to_owned());
        }
        for (index, action) in self.actions.iter().enumerate() {
            lines.push(format!(
                "    {}. [{}] {} — {}",
                index + 1,
                action.code,
                action.title,
                action.detail
            ));
            if let Some(command) = &action.copyable_command {
                lines.push(format!("       copyable command (not executed): {command}"));
            }
        }
        lines
    }

    /// Build the assessment JSON object using the caller's string encoder.
    ///
    /// The callback receives a raw string and must return a quoted JSON
    /// string. This lets the diagnostics v3 exporter reuse the exact shape
    /// while applying redaction to every string field.
    pub fn to_json_with<F>(&self, mut encode: &mut F) -> String
    where
        F: FnMut(&str) -> String,
    {
        let problem_code = self
            .problem_code
            .map_or_else(|| "null".to_owned(), |code| code.to_string());
        let problem_name = self
            .problem_name
            .map_or_else(|| "null".to_owned(), &mut encode);
        let problem_class = self
            .problem_class
            .map_or_else(|| "null".to_owned(), |class| encode(class.label()));
        let safe_boot = self
            .safe_boot
            .map_or_else(|| "null".to_owned(), |mode| encode(mode.label()));
        let service_state = self
            .service_state
            .map_or_else(|| "null".to_owned(), |state| encode(state.label()));
        let provider = self
            .provider
            .as_deref()
            .map_or_else(|| "null".to_owned(), &mut encode);
        let driver_version = self
            .driver_version
            .as_deref()
            .map_or_else(|| "null".to_owned(), &mut encode);
        let driver_date = self
            .driver_date
            .as_deref()
            .map_or_else(|| "null".to_owned(), &mut encode);
        let display_provider = self.display_provider.as_ref().map_or_else(
            || "null".to_owned(),
            |value| {
                format!(
                    "{{\"kind\":{},\"detail\":{}}}",
                    encode(value.label()),
                    encode(&value.detail())
                )
            },
        );
        let display_attribution = format!(
            "{{\"label\":{},\"reason\":{},\"detail\":{}}}",
            encode(self.display_attribution.label()),
            encode(self.display_attribution_reason),
            encode(&self.display_attribution_detail)
        );
        let device_instance_id = self
            .device_instance_id
            .as_deref()
            .map_or_else(|| "null".to_owned(), &mut encode);
        let evidence = format!(
            "{{\"provider\":{},\"driver_version\":{},\"driver_date\":{},\"problem_code\":{},\"service_state\":{},\"safe_boot\":{},\"adapter_backend\":{},\"display_provider\":{},\"identity_mapping\":{}}}",
            encode(self.evidence.provider.label()),
            encode(self.evidence.driver_version.label()),
            encode(self.evidence.driver_date.label()),
            encode(self.evidence.problem_code.label()),
            encode(self.evidence.service_state.label()),
            encode(self.evidence.safe_boot.label()),
            encode(self.evidence.adapter_backend.label()),
            encode(self.evidence.display_provider.label()),
            encode(self.evidence.identity_mapping.label())
        );
        let actions = self
            .actions
            .iter()
            .map(|action| {
                format!(
                    "{{\"code\":{},\"title\":{},\"detail\":{},\"copyable_command\":{},\"executed_by_panel\":{}}}",
                    encode(action.code),
                    encode(&action.title),
                    encode(&action.detail),
                    action
                        .copyable_command
                        .as_deref()
                        .map_or_else(|| "null".to_owned(), &mut encode),
                    action.executed_by_panel
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "{{\"state\":{},\"problem_code\":{},\"problem_name\":{},\"problem_class\":{},\"safe_boot\":{},\"service_state\":{},\"provider\":{},\"driver_version\":{},\"driver_date\":{},\"display_provider\":{},\"display_attribution\":{},\"adapter_present\":{},\"backend_present\":{},\"device_instance_id\":{},\"identity_mapping\":{},\"evidence\":{},\"actions\":[{}],\"guidance_only\":{},\"mutating_actions_taken\":{},\"allow_driver_debug_in_safe_mode\":{},\"safe_boot_detection\":\"injected_input_registry_read_not_performed\",\"source\":{}}}",
            encode(self.state.label()),
            problem_code,
            problem_name,
            problem_class,
            safe_boot,
            service_state,
            provider,
            driver_version,
            driver_date,
            display_provider,
            display_attribution,
            optional_bool_json(self.adapter_present),
            optional_bool_json(self.backend_present),
            device_instance_id,
            encode(self.identity_mapping.label()),
            evidence,
            actions,
            self.guidance_only,
            self.mutating_actions_taken,
            self.allow_driver_debug_in_safe_mode,
            encode(self.source.label())
        )
    }

    pub fn to_json(&self) -> String {
        let mut encode = |value: &str| quote(value);
        self.to_json_with(&mut encode)
    }
}

fn optional_bool(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => "UNKNOWN",
    }
}

fn optional_bool_json(value: Option<bool>) -> String {
    value.map_or_else(|| "null".to_owned(), |value| value.to_string())
}

fn build_actions(
    inputs: &HealthInputs,
    state: HealthState,
    problem_class: Option<ProblemClass>,
    safe_mode: bool,
    provider_present: bool,
) -> Vec<SafeAction> {
    let mut actions = Vec::new();
    let basic_display_guidance = safe_mode
        || state == HealthState::BasicDisplayFallback
        || inputs.display_provider == Some(DisplayProvider::MicrosoftBasicDisplay);

    if safe_mode {
        push_action(
            &mut actions,
            SafeAction::guidance(
                "safe_mode_do_not_debug",
                "Do not debug the KMD in safe mode",
                "Windows safe mode loads only trusted drivers including Microsoft Basic Display Driver. Our demand-start KMD is not expected to run in safe mode; recovery there is disable/uninstall/reinstall, never debugging the driver in safe mode.",
                None,
            ),
        );
        push_action(
            &mut actions,
            SafeAction::guidance(
                "safe_mode_exit_manually",
                "Return to normal Windows manually",
                "Return to normal Windows before reinstalling the driver. This panel will not reboot the host and will not change bcdedit, Secure Boot, or test-signing.",
                None,
            ),
        );
    }

    if basic_display_guidance {
        push_action(
            &mut actions,
            SafeAction::guidance(
                "basic_display_recovery",
                "Recover from BasicDisplay fallback",
                "Microsoft Basic Display Driver is the safe-mode/setup fallback when the IHV driver is absent, broken, or disabled. Export diagnostics first, then use Device Manager or an elevated prompt manually. This panel never executes these commands.",
                None,
            ),
        );
        push_action(
            &mut actions,
            SafeAction::guidance(
                "rollback_guidance",
                "Check Device Manager Roll Back Driver",
                "Rollback is available only when Windows designated a backup after a successful install and a functioning device; an older package in the Driver Store is not sufficient.",
                None,
            ),
        );
        push_action(
            &mut actions,
            SafeAction::guidance(
                "disable_device",
                "Disable the NVIDIA device (manual, elevated)",
                "Run manually only if you intend to stop the device; this is guidance, not an action taken by the panel.",
                Some("pnputil /disable-device <device-instance-id>"),
            ),
        );
        push_action(
            &mut actions,
            SafeAction::guidance(
                "delete_driver_package",
                "Delete the driver package (manual, elevated)",
                "Device uninstall alone leaves the package in the Driver Store; deleting the package explicitly is the documented way to prevent PnP from reinstalling it. Verify the oem-number first.",
                Some("pnputil /delete-driver <oem-number>.inf /uninstall"),
            ),
        );
        push_action(
            &mut actions,
            SafeAction::guidance(
                "scan_devices",
                "Scan for hardware changes (manual, elevated)",
                "Use this after removing the package to let Windows enumerate the device again.",
                Some("pnputil /scan-devices"),
            ),
        );
        push_action(
            &mut actions,
            SafeAction::guidance(
                "reinstall_driver_package",
                "Reinstall the signed driver package (manual, elevated)",
                "Install from the package directory with a properly signed INF. Keep test-signing/signing changes in a disposable VM, never a host workaround.",
                Some("pnputil /add-driver <package>.inf /install"),
            ),
        );
        push_action(
            &mut actions,
            SafeAction::guidance(
                "enable_or_restart_device",
                "Enable or restart the device (manual, elevated)",
                "After installation, enable the device or restart it if it was disabled.",
                Some("pnputil /enable-device <device-instance-id>"),
            ),
        );
    }

    match problem_class {
        Some(ProblemClass::Disabled) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "enable_device",
                    "Enable the disabled device (manual)",
                    "Device Manager or an elevated pnputil command can re-enable it after you confirm why it was disabled.",
                    Some("pnputil /enable-device <device-instance-id>"),
                ),
            );
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "restart_device",
                    "Restart the device if enabling is insufficient (manual)",
                    "Use only after confirming the device node is the NVIDIA adapter.",
                    Some("pnputil /restart-device <device-instance-id>"),
                ),
            );
        }
        Some(ProblemClass::RebootRequired) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "restart_windows_manually",
                    "Restart Windows manually",
                    "CM_PROB_NEED_RESTART requires a manual restart; save work and restart when ready. This panel never reboots the host.",
                    None,
                ),
            );
        }
        Some(ProblemClass::StartFailed) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "collect_start_failure_evidence",
                    "Collect diagnostics before retrying",
                    "Export the diagnostics bundle and optional klog excerpt so the start failure has evidence. Do not retry blindly or bypass signing.",
                    None,
                ),
            );
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "reinstall_after_rollback",
                    "Roll back or reinstall the signed package",
                    "Use Device Manager Roll Back Driver when Windows designated a backup, otherwise uninstall and reinstall the signed package as a manual step.",
                    Some("pnputil /add-driver <package>.inf /install"),
                ),
            );
        }
        Some(ProblemClass::LoadBlocked) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "signed_package_required",
                    "Use a properly signed driver package",
                    "A blocked or unsigned driver cannot be bypassed from this panel. Do not modify bcdedit, Secure Boot, or test-signing on a host; use a disposable VM with test-signing only for development.",
                    None,
                ),
            );
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "reinstall_signed_package",
                    "Reinstall the signed package manually",
                    "Replace the package with a correctly signed build and reinstall it from an elevated prompt.",
                    Some("pnputil /add-driver <package>.inf /install"),
                ),
            );
        }
        Some(ProblemClass::ReinstallRequired) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "reinstall_required",
                    "Reinstall the driver package (manual)",
                    "The device has no valid/complete driver configuration. Reinstall from the signed package and scan for hardware changes.",
                    Some("pnputil /add-driver <package>.inf /install"),
                ),
            );
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "scan_after_reinstall",
                    "Scan for hardware changes (manual)",
                    "Let Windows bind the reinstalled package to the device.",
                    Some("pnputil /scan-devices"),
                ),
            );
        }
        Some(ProblemClass::NotPresent) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "check_device_presence",
                    "Check hardware presence and BIOS settings",
                    "The device is absent, phantom, or missing from the BIOS table. Check the physical seat/power and firmware settings manually; this panel cannot fix hardware presence.",
                    None,
                ),
            );
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "scan_devices",
                    "Scan for hardware changes (manual)",
                    "Use after confirming the GPU is present and powered.",
                    Some("pnputil /scan-devices"),
                ),
            );
        }
        Some(ProblemClass::ResourceConflict) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "inspect_resource_conflict",
                    "Inspect the Device Manager resource conflict",
                    "Resolve conflicting resources or firmware/BIOS assignments manually. Do not force a PCI bus reset on a shared GPU.",
                    None,
                ),
            );
        }
        Some(ProblemClass::PendingOrTransient) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "wait_or_restart_manually",
                    "Let the pending operation finish or restart manually",
                    "The problem code is pending/transient (for example held for eject, waiting on dependency, or device reset). Finish or cancel the operation in Windows and retry manually.",
                    None,
                ),
            );
        }
        Some(ProblemClass::InvalidOrRegistry) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "inspect_registry_or_device_record",
                    "Inspect the device record and reinstall if needed",
                    "The problem code indicates invalid data or a registry/driver service key issue. Use Device Manager or a clean reinstall; do not hand-edit driver registry keys.",
                    Some("pnputil /add-driver <package>.inf /install"),
                ),
            );
        }
        Some(ProblemClass::Unknown) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "unknown_problem_code",
                    "Unknown problem code: do not guess",
                    "The numeric code is preserved but has no verified public CM_PROB name in this model. Inspect Device Manager and the SetupAPI problem status; collect diagnostics before changing anything.",
                    None,
                ),
            );
        }
        Some(ProblemClass::OtherKnown) => {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "inspect_known_problem",
                    "Inspect the reported device problem",
                    "The public problem code is known but not automatically actionable. Check Device Manager and export diagnostics before making manual changes.",
                    None,
                ),
            );
        }
        Some(ProblemClass::None) | None => {}
    }

    if state == HealthState::DriverActive {
        if matches!(inputs.display_provider, Some(DisplayProvider::OurDriver))
            && inputs.identity_mapping != IdentityMapping::VerifiedSameAdapter
        {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "display_attribution_unknown",
                    "Active display-path attribution is UNKNOWN",
                    "The injected driver record says active, but the CCD LUID to NvAdmin adapter ID mapping is unverified. This cannot prove our KMD is driving the panel or that Tier-1 scanout is not dark; check Display/Scanout Status and VM evidence instead of assuming.",
                    None,
                ),
            );
        } else {
            push_action(
                &mut actions,
                SafeAction::guidance(
                    "verify_scanout_evidence",
                    "Verify display path separately from driver status",
                    "Driver status is based on injected inputs, not physical hardware verification. Scanout/pixel delivery still requires separate display and VM evidence.",
                    None,
                ),
            );
        }
    }

    if matches!(state, HealthState::ServiceNotRunning) {
        push_action(
            &mut actions,
            SafeAction::guidance(
                "check_service_state",
                "Check why the driver service is stopped",
                "Inspect the service state and Device Manager; restart the device manually only after collecting diagnostics.",
                Some("pnputil /restart-device <device-instance-id>"),
            ),
        );
    }

    if matches!(state, HealthState::AdapterBackendUnavailable) {
        push_action(
            &mut actions,
            SafeAction::guidance(
                "backend_unavailable",
                "Read-only backend/adapter is unavailable",
                "The driver record may look installed, but the read-only admin device or adapter enumeration is unavailable. This is not proof that display scanout is dark; inspect Device Manager and re-run diagnostics.",
                None,
            ),
        );
    }

    if matches!(state, HealthState::DriverNotInstalled) {
        push_action(
            &mut actions,
            SafeAction::guidance(
                "driver_not_installed",
                "Install the driver package manually",
                "No driver provider/service is reported. Install a properly signed package from an elevated prompt if the hardware is present.",
                Some("pnputil /add-driver <package>.inf /install"),
            ),
        );
    }

    if state != HealthState::Unknown
        && state != HealthState::DriverActive
        && !safe_mode
        && (!provider_present && state == HealthState::DriverNotInstalled || basic_display_guidance)
    {
        push_action(
            &mut actions,
            SafeAction::guidance(
                "export_diagnostics",
                "Export the redacted diagnostics bundle",
                "Collect driver health, device problem code, and source labels before and after manual recovery. The bundle is never uploaded automatically.",
                None,
            ),
        );
    }

    if state == HealthState::Unknown {
        push_action(
            &mut actions,
            SafeAction::guidance(
                "collect_health_inputs",
                "Collect the missing health inputs",
                "Some injected inputs are unavailable or contradictory. Read device problem code/provider/version (SetupAPI or CM_Get_DevNode_Status), service state, safe-boot state, and backend/adapter presence, then reassess.",
                None,
            ),
        );
    }

    actions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action_codes(assessment: &HealthAssessment) -> Vec<&'static str> {
        assessment
            .actions
            .iter()
            .map(|action| action.code)
            .collect()
    }

    #[test]
    fn problem_code_table_matches_public_cfg_values() {
        assert_eq!(problem_code_name(CM_PROB_NONE), Some("CM_PROB_NONE"));
        assert_eq!(
            problem_code_name(CM_PROB_NOT_CONFIGURED),
            Some("CM_PROB_NOT_CONFIGURED")
        );
        assert_eq!(
            problem_code_name(CM_PROB_FAILED_START),
            Some("CM_PROB_FAILED_START")
        );
        assert_eq!(
            problem_code_name(CM_PROB_NEED_RESTART),
            Some("CM_PROB_NEED_RESTART")
        );
        assert_eq!(
            problem_code_name(CM_PROB_DISABLED),
            Some("CM_PROB_DISABLED")
        );
        assert_eq!(
            problem_code_name(CM_PROB_FAILED_POST_START),
            Some("CM_PROB_FAILED_POST_START")
        );
        assert_eq!(
            problem_code_name(CM_PROB_UNSIGNED_DRIVER),
            Some("CM_PROB_UNSIGNED_DRIVER")
        );
        assert_eq!(
            problem_code_name(CM_PROB_NEED_CLASS_CONFIG),
            Some("CM_PROB_NEED_CLASS_CONFIG")
        );
        assert_eq!(
            problem_code_name(CM_PROB_GUEST_ASSIGNMENT_FAILED),
            Some("CM_PROB_GUEST_ASSIGNMENT_FAILED")
        );
        assert_eq!(problem_code_name(0xFFFF), None);
        assert_eq!(
            classify_problem_code(CM_PROB_DISABLED),
            ProblemClass::Disabled
        );
        assert_eq!(
            classify_problem_code(CM_PROB_NEED_RESTART),
            ProblemClass::RebootRequired
        );
        assert_eq!(
            classify_problem_code(CM_PROB_FAILED_START),
            ProblemClass::StartFailed
        );
        assert_eq!(
            classify_problem_code(CM_PROB_UNSIGNED_DRIVER),
            ProblemClass::LoadBlocked
        );
        assert_eq!(
            classify_problem_code(CM_PROB_REINSTALL),
            ProblemClass::ReinstallRequired
        );
        assert_eq!(
            classify_problem_code(CM_PROB_DEVICE_NOT_THERE),
            ProblemClass::NotPresent
        );
        assert_eq!(
            classify_problem_code(CM_PROB_NORMAL_CONFLICT),
            ProblemClass::ResourceConflict
        );
        assert_eq!(
            classify_problem_code(CM_PROB_DEVICE_RESET),
            ProblemClass::PendingOrTransient
        );
        assert_eq!(
            classify_problem_code(CM_PROB_REGISTRY),
            ProblemClass::InvalidOrRegistry
        );
        assert_eq!(classify_problem_code(0xFFFF), ProblemClass::Unknown);
    }

    #[test]
    fn parse_problem_code_accepts_decimal_hex_and_symbolic_names() {
        assert_eq!(parse_problem_code("0").unwrap(), CM_PROB_NONE);
        assert_eq!(parse_problem_code("22").unwrap(), CM_PROB_DISABLED);
        assert_eq!(
            parse_problem_code("0x2b").unwrap(),
            CM_PROB_FAILED_POST_START
        );
        assert_eq!(
            parse_problem_code("CM_PROB_DISABLED").unwrap(),
            CM_PROB_DISABLED
        );
        assert_eq!(
            parse_problem_code("failed_start").unwrap(),
            CM_PROB_FAILED_START
        );
        assert!(parse_problem_code("not_a_problem").is_err());
        assert!(parse_problem_code("0xzz").is_err());
    }

    #[test]
    fn healthy_mock_is_active_with_unverified_display_attribution() {
        let assessment = HealthInputs::healthy_mock().assess();
        assert_eq!(assessment.state, HealthState::DriverActive);
        assert_eq!(assessment.problem_name, Some("CM_PROB_NONE"));
        assert_eq!(assessment.problem_class, Some(ProblemClass::None));
        assert_eq!(
            assessment.display_provider,
            Some(DisplayProvider::OurDriver)
        );
        assert_eq!(assessment.display_attribution, DisplayAttribution::Unknown);
        assert_eq!(
            assessment.display_attribution_reason,
            "ccd_luid_to_nvadmin_mapping_unverified"
        );
        assert_eq!(assessment.source, Source::Mock);
        assert_eq!(assessment.evidence.provider, Source::Mock);
        assert_eq!(assessment.evidence.identity_mapping, Source::Unavailable);
        assert!(assessment.guidance_only);
        assert!(!assessment.mutating_actions_taken);
        assert!(!assessment.allow_driver_debug_in_safe_mode);
        assert!(action_codes(&assessment).contains(&"display_attribution_unknown"));
        assert!(assessment
            .actions
            .iter()
            .all(|action| !action.executed_by_panel));
    }

    #[test]
    fn basic_display_fixture_offers_recovery_guidance_without_shell_injection() {
        let mut inputs = HealthInputs::basic_display_mock();
        inputs.device_instance_id = Some(r"PCI\VEN_0000&DEV_0000;rm -rf /".to_owned());
        let assessment = inputs.assess();
        assert_eq!(assessment.state, HealthState::BasicDisplayFallback);
        assert_eq!(
            assessment.display_attribution,
            DisplayAttribution::BasicDisplay
        );
        assert_eq!(assessment.problem_code, None);
        assert_eq!(assessment.evidence.safe_boot, Source::Mock);
        let codes = action_codes(&assessment);
        for expected in [
            "basic_display_recovery",
            "rollback_guidance",
            "disable_device",
            "delete_driver_package",
            "scan_devices",
            "reinstall_driver_package",
            "export_diagnostics",
        ] {
            assert!(codes.contains(&expected), "missing action {expected}");
        }
        assert!(assessment
            .actions
            .iter()
            .filter_map(|action| action.copyable_command.as_deref())
            .all(|command| command.starts_with("pnputil ") && !command.contains("rm -rf")));
        assert!(assessment
            .actions
            .iter()
            .filter_map(|action| action.copyable_command.as_deref())
            .any(|command| command.contains("<device-instance-id>")));
        assert!(assessment
            .actions
            .iter()
            .all(|action| !action.executed_by_panel));
        assert!(!assessment.mutating_actions_taken);
    }

    #[test]
    fn safe_mode_fixture_forbids_kmd_debugging_in_safe_mode() {
        let assessment = HealthInputs::safe_mode_mock().assess();
        assert_eq!(assessment.state, HealthState::SafeModeBasicDisplay);
        assert_eq!(assessment.safe_boot, Some(SafeBootMode::Minimal));
        assert_eq!(
            assessment.display_attribution,
            DisplayAttribution::BasicDisplay
        );
        assert!(!assessment.allow_driver_debug_in_safe_mode);
        let codes = action_codes(&assessment);
        assert!(codes.contains(&"safe_mode_do_not_debug"));
        assert!(codes.contains(&"safe_mode_exit_manually"));
        assert!(codes.contains(&"basic_display_recovery"));
        let text = assessment.lines().join("\n");
        assert!(text.contains("Do not debug the KMD in safe mode"));
        assert!(text.contains("injected input"));
        assert!(text.contains("registry read not performed"));
    }

    #[test]
    fn safe_mode_with_reported_driver_still_forbids_debugging() {
        let assessment = HealthInputs::safe_mode_with_driver_mock().assess();
        assert_eq!(assessment.state, HealthState::SafeModeDriverReported);
        assert!(!assessment.allow_driver_debug_in_safe_mode);
        assert!(action_codes(&assessment).contains(&"safe_mode_do_not_debug"));
    }

    #[test]
    fn disabled_fixture_maps_to_disabled_state_and_safe_actions() {
        let assessment = HealthInputs::disabled_mock().assess();
        assert_eq!(assessment.state, HealthState::DriverDisabled);
        assert_eq!(assessment.problem_code, Some(CM_PROB_DISABLED));
        assert_eq!(assessment.problem_name, Some("CM_PROB_DISABLED"));
        assert_eq!(assessment.problem_class, Some(ProblemClass::Disabled));
        let codes = action_codes(&assessment);
        assert!(codes.contains(&"enable_device"));
        assert!(codes.contains(&"restart_device"));
        assert!(codes.contains(&"basic_display_recovery"));
        assert!(assessment
            .actions
            .iter()
            .filter_map(|action| action.copyable_command.as_deref())
            .all(|command| command.starts_with("pnputil ")));
    }

    #[test]
    fn restart_required_never_suggests_automatic_reboot() {
        let assessment = HealthInputs::restart_required_mock().assess();
        assert_eq!(assessment.state, HealthState::RebootRequired);
        let restart = assessment
            .actions
            .iter()
            .find(|action| action.code == "restart_windows_manually")
            .expect("restart action");
        assert!(restart.copyable_command.is_none());
        assert!(restart.detail.contains("never reboots"));
        assert!(assessment
            .actions
            .iter()
            .all(|action| action.code != "reboot" && action.code != "shutdown"));
    }

    #[test]
    fn failed_start_and_unsigned_codes_have_distinct_classes_and_actions() {
        let failed = HealthInputs::failed_start_mock().assess();
        assert_eq!(failed.state, HealthState::DriverStartFailed);
        assert_eq!(failed.problem_class, Some(ProblemClass::StartFailed));
        assert!(action_codes(&failed).contains(&"collect_start_failure_evidence"));

        let unsigned = HealthInputs::unsigned_mock().assess();
        assert_eq!(unsigned.state, HealthState::DriverLoadBlocked);
        assert_eq!(unsigned.problem_class, Some(ProblemClass::LoadBlocked));
        assert!(action_codes(&unsigned).contains(&"signed_package_required"));
        let text = unsigned.lines().join("\n");
        assert!(text.contains("Do not modify bcdedit"));
    }

    #[test]
    fn unknown_problem_code_is_preserved_and_never_guessed() {
        let assessment = HealthInputs::unknown_problem_mock().assess();
        assert_eq!(assessment.problem_code, Some(0xFFFF));
        assert_eq!(assessment.problem_name, None);
        assert_eq!(assessment.problem_class, Some(ProblemClass::Unknown));
        assert_eq!(assessment.state, HealthState::DeviceProblem);
        assert!(action_codes(&assessment).contains(&"unknown_problem_code"));
        let json = assessment.to_json();
        assert!(json.contains("\"problem_code\":65535"));
        assert!(json.contains("\"problem_name\":null"));
        assert!(json.contains("\"problem_class\":\"unknown\""));
    }

    #[test]
    fn absent_and_backend_unavailable_fixtures_are_distinct() {
        let absent = HealthInputs::absent_mock().assess();
        assert_eq!(absent.state, HealthState::DriverNotInstalled);
        assert_eq!(absent.evidence.provider, Source::Unavailable);
        assert!(action_codes(&absent).contains(&"driver_not_installed"));

        let backend = HealthInputs::backend_unavailable_mock().assess();
        assert_eq!(backend.state, HealthState::AdapterBackendUnavailable);
        assert_eq!(backend.display_attribution, DisplayAttribution::Unknown);
        assert!(action_codes(&backend).contains(&"backend_unavailable"));
    }

    #[test]
    fn all_unavailable_inputs_produce_unknown_with_unavailable_sources() {
        let assessment = HealthInputs::default().assess();
        assert_eq!(assessment.state, HealthState::Unknown);
        assert_eq!(assessment.source, Source::Unavailable);
        assert_eq!(assessment.evidence.problem_code, Source::Unavailable);
        assert_eq!(assessment.evidence.safe_boot, Source::Unavailable);
        assert_eq!(assessment.evidence.adapter_backend, Source::Unavailable);
        assert!(action_codes(&assessment).contains(&"collect_health_inputs"));
    }

    #[test]
    fn verified_mapping_marks_display_attribution_verified_only_with_evidence() {
        let mut inputs = HealthInputs::healthy_mock();
        inputs.identity_mapping = IdentityMapping::VerifiedSameAdapter;
        let assessment = inputs.assess();
        assert_eq!(
            assessment.display_attribution,
            DisplayAttribution::OurDriverVerified
        );
        assert_eq!(assessment.evidence.identity_mapping, Source::Mock);

        inputs.identity_mapping = IdentityMapping::VerifiedDifferentAdapter;
        let mismatch = inputs.assess();
        assert_eq!(
            mismatch.display_attribution,
            DisplayAttribution::Other("verified_different_adapter".to_owned())
        );
    }

    #[test]
    fn json_and_text_outputs_escape_adversarial_provider_text() {
        let mut inputs = HealthInputs::healthy_mock();
        inputs.provider = Some("bad\"provider\\\n\r\t".to_owned());
        let assessment = inputs.assess();
        let json = assessment.to_json();
        assert!(json.contains("\"provider\":\"bad\\\"provider\\\\\\n\\r\\t\""));
        assert!(json.contains("\"mutating_actions_taken\":false"));
        assert!(json.contains("\"guidance_only\":true"));
        assert!(json.contains("\"allow_driver_debug_in_safe_mode\":false"));
        assert!(
            json.contains("\"safe_boot_detection\":\"injected_input_registry_read_not_performed\"")
        );
        let text = assessment.lines().join("\n");
        assert!(text.contains("nothing was executed"));
    }

    #[test]
    fn mock_scenarios_are_deterministic_and_unknown_scenario_fails() {
        for name in [
            "healthy",
            "basic-display",
            "safe-mode",
            "safe-mode-driver",
            "disabled",
            "failed-start",
            "unsigned",
            "restart-required",
            "absent",
            "backend-unavailable",
            "unknown-problem",
        ] {
            let first = HealthInputs::mock_scenario(name).unwrap();
            let second = HealthInputs::mock_scenario(name).unwrap();
            assert_eq!(first, second);
            assert_eq!(first.assess(), second.assess());
        }
        assert!(HealthInputs::mock_scenario("nope").is_err());
    }
}
