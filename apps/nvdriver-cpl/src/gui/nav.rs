#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum NavPage {
    #[default]
    SystemInfo,
    Telemetry,
    GpuStatus,
    Display,
    ScanoutStatus,
    Profiles,
    VideoAndUnlocks,
    Tuning,
    TaskManager,
    DriverHealth,
    HlkPreflight,
    AboutDiagnostics,
}

impl NavPage {
    pub const ALL: [Self; 12] = [
        Self::SystemInfo,
        Self::Telemetry,
        Self::GpuStatus,
        Self::Display,
        Self::ScanoutStatus,
        Self::Profiles,
        Self::VideoAndUnlocks,
        Self::Tuning,
        Self::TaskManager,
        Self::DriverHealth,
        Self::HlkPreflight,
        Self::AboutDiagnostics,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Self::SystemInfo => "System Info",
            Self::Telemetry => "Live Telemetry",
            Self::GpuStatus => "GPU Status",
            Self::Display => "Display / Color / HDR / VRR",
            Self::ScanoutStatus => "Scanout Status",
            Self::Profiles => "Manage 3D Settings",
            Self::VideoAndUnlocks => "Video & Unlocked Features",
            Self::Tuning => "Tuning (read-only)",
            Self::TaskManager => "Task Manager (WDDM)",
            Self::DriverHealth => "Driver Health",
            Self::HlkPreflight => "HLK Preflight",
            Self::AboutDiagnostics => "About & Diagnostics",
        }
    }
}
