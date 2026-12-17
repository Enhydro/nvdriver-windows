//! Injected-input enumerations for the driver-health model.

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
