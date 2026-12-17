//! Deterministic mock `HealthInputs` scenarios for host tests and CLI demo.

use super::inputs::HealthInputs;
use super::problem_code::*;
use super::types::{DisplayProvider, IdentityMapping, SafeBootMode, ServiceState, Source};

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
}
