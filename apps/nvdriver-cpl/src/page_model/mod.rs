//! Host-testable Control Panel page view-model.
//!
//! Every advertised page is rendered from rows that either:
//! * carry a value returned by an existing read-only backend query model (the
//!   query source is recorded on the row), or
//! * explicitly report `not available` with a reason.
//!
//! Synthetic/offline sample values are never injected into page rows. Mock
//! backend fixtures are kept separate and every page renders a mock-source
//! banner whenever the selected backend is the deterministic mock.

pub const MOCK_SOURCE_BANNER: &str =
    "Source: mock fixture backend (deterministic test/demo values; NOT live KMD or OS data)";
pub const LIVE_SOURCE_BANNER: &str =
    "Source: live read-only backend queries where available; missing or failed fields are not available";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ProfileScope {
    #[default]
    Global,
    Application,
}

/// Existing read-only query model backing a page row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuerySource {
    NvAdminEnumAdapters,
    KmdAdapterInfo,
    KmdVramMemoryInfo,
    KmdPciLocation,
    KmdRebarState,
    KmdTccMode,
    KmdNvmlPowerState,
    KmdNvencCaps,
    KmdFeatureMask,
    KmdWddmCaps,
    KmdCudaApiVersion,
    KmdCudaUvaRange,
    KmdCudaP2pCaps,
    KmdNvmlTelemetry,
    KmdNvmlUtilization,
    KmdKlogRing,
    WindowsCcdTopology,
    WindowsCcdPaths,
    WindowsDisplayModes,
    BackendTuningState,
    BackendTuningLimits,
    AdapterCapabilityQueries,
    DriverHealthModel,
    ProcessPickerModel,
    HlkPreflightModel,
}

impl QuerySource {
    pub const fn label(self) -> &'static str {
        match self {
            Self::NvAdminEnumAdapters => "IOCTL_NV_ADMIN_ENUM_ADAPTERS (0x08de0004)",
            Self::KmdAdapterInfo => "KMD_ADAPTER_INFO (0x01000001)",
            Self::KmdVramMemoryInfo => "KMD_GET_VRAM_MEMORY_INFO (0x01000012)",
            Self::KmdPciLocation => "KMD_GET_PCI_LOCATION (0x0100002b)",
            Self::KmdRebarState => "KMD_QUERY_REBAR_STATE (0x01000080)",
            Self::KmdTccMode => "KMD_QUERY_TCC_MODE (0x01000140)",
            Self::KmdNvmlPowerState => "KMD_NVML_QUERY_POWER_STATE (0x01000176)",
            Self::KmdNvencCaps => "KMD_QUERY_NVENC_CAPS (0x0100010e)",
            Self::KmdFeatureMask => "KMD_QUERY_FEATURE_MASK (0x01000046)",
            Self::KmdWddmCaps => "KMD_QUERY_WDDM_CAPS (0x0100013e)",
            Self::KmdCudaApiVersion => "KMD_CUDA_GET_API_VERSION (0x01000150)",
            Self::KmdCudaUvaRange => "KMD_CUDA_QUERY_UVA_RANGE (0x01000113)",
            Self::KmdCudaP2pCaps => "KMD_CUDA_GET_P2P_CAPS (0x0100016b)",
            Self::KmdNvmlTelemetry => "KMD_NVML_GET_TELEMETRY (0x01000177)",
            Self::KmdNvmlUtilization => "KMD_NVML_GET_UTILIZATION (0x0100017b)",
            Self::KmdKlogRing => "IOCTL_NV_ADMIN_READ_KLOG (0x08de00f0)",
            Self::WindowsCcdTopology => "Windows CCD QueryDisplayConfig (read-only)",
            Self::WindowsCcdPaths => "Windows CCD QueryDisplayConfig(QDC_ALL_PATHS)",
            Self::WindowsDisplayModes => "Windows EnumDisplayDevicesW / EnumDisplaySettingsExW",
            Self::BackendTuningState => "GpuControlBackend::tuning_state",
            Self::BackendTuningLimits => "GpuControlBackend::tuning_limits",
            Self::AdapterCapabilityQueries => {
                "NvAdmin adapter/capability read-only escapes (see System Info)"
            }
            Self::DriverHealthModel => {
                "Injected read-only driver health model (no live SetupAPI/SCM/registry read)"
            }
            Self::ProcessPickerModel => {
                "Injected/mock process picker model (no live process enumeration)"
            }
            Self::HlkPreflightModel => {
                "Injected HLK preflight checklist model (no rig HLK execution)"
            }
        }
    }

    pub const fn is_live_query(self) -> bool {
        true
    }
}

/// Provenance recorded on every row/detail line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowSource {
    Live(QuerySource),
    Mock(QuerySource),
    LocalProfile,
    NoLiveQuery(&'static str),
}

pub(super) fn source(mock: bool, query: QuerySource) -> RowSource {
    if mock {
        RowSource::Mock(query)
    } else {
        RowSource::Live(query)
    }
}

impl RowSource {
    /// Accessible source text paired with a row/detail.
    pub fn accessible_label(self) -> String {
        match self {
            RowSource::Live(query) => query.label().to_owned(),
            RowSource::Mock(query) => format!("mock fixture: {}", query.label()),
            RowSource::LocalProfile => "local profile file".to_owned(),
            RowSource::NoLiveQuery(reason) => format!("no live query ({reason})"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowValue {
    Available(String),
    NotAvailable(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ViewRow {
    pub label: String,
    pub value: RowValue,
    pub source: RowSource,
    pub accessible_label: String,
    pub accessible_value: String,
}

impl ViewRow {
    pub fn available(
        label: impl Into<String>,
        value: impl Into<String>,
        source: RowSource,
    ) -> Self {
        let label = label.into();
        let value = value.into();
        Self {
            accessible_label: label.clone(),
            accessible_value: value.clone(),
            label,
            value: RowValue::Available(value),
            source,
        }
    }

    pub fn not_available(
        label: impl Into<String>,
        source: RowSource,
        reason: impl Into<String>,
    ) -> Self {
        let label = label.into();
        let reason = reason.into();
        let accessible_value = if reason.is_empty() {
            "not available".to_owned()
        } else {
            format!("not available ({reason})")
        };
        Self {
            accessible_label: label.clone(),
            accessible_value,
            label,
            value: RowValue::NotAvailable(reason),
            source,
        }
    }

    pub fn is_available(&self) -> bool {
        matches!(self.value, RowValue::Available(_))
    }

    pub fn text(&self) -> String {
        match &self.value {
            RowValue::Available(value) => format!("{}: {}", self.label, value),
            RowValue::NotAvailable(reason) if reason.is_empty() => {
                format!("{}: not available", self.label)
            }
            RowValue::NotAvailable(reason) => {
                format!("{}: not available ({})", self.label, reason)
            }
        }
    }

    /// Accessible announcement: "label, value, source".
    pub fn accessible_text(&self) -> String {
        format!(
            "{}, {}, {}",
            self.accessible_label,
            self.accessible_value,
            self.source.accessible_label()
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetailLine {
    pub text: String,
    pub source: RowSource,
    pub accessible_label: String,
    pub accessible_value: String,
}

impl DetailLine {
    pub fn accessible_text(&self) -> String {
        format!(
            "{}, {}, {}",
            self.accessible_label,
            self.accessible_value,
            self.source.accessible_label()
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageModel {
    pub title: &'static str,
    pub rows: Vec<ViewRow>,
    pub details: Vec<DetailLine>,
    pub notices: Vec<String>,
}

impl PageModel {
    pub fn new(title: &'static str) -> Self {
        Self {
            title,
            rows: Vec::new(),
            details: Vec::new(),
            notices: Vec::new(),
        }
    }

    pub fn push_detail(&mut self, text: impl Into<String>, source: RowSource) {
        let text = text.into();
        self.details.push(DetailLine {
            accessible_label: "Detail".to_owned(),
            accessible_value: text.clone(),
            text,
            source,
        });
    }

    pub fn render_lines(&self, mock: bool) -> Vec<String> {
        let mut lines = vec![if mock {
            MOCK_SOURCE_BANNER.to_owned()
        } else {
            LIVE_SOURCE_BANNER.to_owned()
        }];
        lines.extend(self.rows.iter().map(ViewRow::text));
        lines.extend(self.details.iter().map(|detail| detail.text.clone()));
        lines.extend(self.notices.iter().cloned());
        lines
    }

    /// Accessible line list: source banner first, then rows, details, and
    /// notices as screen-reader text. Unavailable rows spell out "not
    /// available" instead of relying on colour or omission.
    pub fn accessible_lines(&self, mock: bool) -> Vec<String> {
        let mut lines = vec![if mock {
            MOCK_SOURCE_BANNER.to_owned()
        } else {
            LIVE_SOURCE_BANNER.to_owned()
        }];
        lines.extend(self.rows.iter().map(ViewRow::accessible_text));
        lines.extend(self.details.iter().map(DetailLine::accessible_text));
        lines.extend(self.notices.iter().cloned());
        lines
    }

    pub fn accessible_text(&self, mock: bool) -> String {
        self.accessible_lines(mock).join("\n")
    }

    pub fn row(&self, label: &str) -> Option<&ViewRow> {
        self.rows.iter().find(|row| row.label == label)
    }

    pub fn available_rows(&self) -> impl Iterator<Item = &ViewRow> {
        self.rows.iter().filter(|row| row.is_available())
    }

    pub fn unavailable_rows(&self) -> impl Iterator<Item = &ViewRow> {
        self.rows.iter().filter(|row| !row.is_available())
    }

    /// True when every row/detail is backed by a recorded query source, and
    /// any row marked as lacking a live query is explicitly `not available`.
    pub fn is_honest_backing(&self) -> bool {
        let rows_ok = self.rows.iter().all(|row| match row.source {
            RowSource::Live(query) | RowSource::Mock(query) => query.is_live_query(),
            RowSource::LocalProfile => true,
            RowSource::NoLiveQuery(_) => !row.is_available(),
        });
        let details_ok = self.details.iter().all(|detail| match detail.source {
            RowSource::Live(query) | RowSource::Mock(query) => query.is_live_query(),
            RowSource::LocalProfile => true,
            RowSource::NoLiveQuery(_) => {
                let text = detail.text.to_ascii_lowercase();
                text.contains("not available")
                    || text.contains("n/a")
                    || text.contains("unknown")
                    || text.contains("not supported")
            }
        });
        rows_ok && details_ok
    }
}

pub(super) fn push_optional(
    page: &mut PageModel,
    label: impl Into<String>,
    value: Option<String>,
    query: QuerySource,
    mock: bool,
    missing_reason: &str,
) {
    match value {
        Some(value) => page
            .rows
            .push(ViewRow::available(label, value, source(mock, query))),
        None => page.rows.push(ViewRow::not_available(
            label,
            source(mock, query),
            missing_reason.to_owned(),
        )),
    }
}

pub(super) fn push_unbacked_unavailable(page: &mut PageModel, label: &str, reason: &str) {
    page.rows.push(ViewRow::not_available(
        label,
        RowSource::NoLiveQuery("no live read-only query in the current CPL backend"),
        reason.to_owned(),
    ));
}

mod about;
mod display;
mod health;
mod hlk;
mod profiles;
mod system_info;
mod task_manager;
mod telemetry;
mod tuning;

pub use about::about_diagnostics_page;
pub use display::{display_page, scanout_page, DisplayPageInput};
pub use health::health_page;
pub use hlk::hlk_page;
pub use profiles::{profiles_page, video_unlocks_page, ProfilesPageInput};
pub use system_info::system_info_page;
pub use task_manager::task_manager_page;
pub use telemetry::{gpu_status_page, telemetry_page};
pub use tuning::tuning_page;

#[cfg(test)]
mod tests;
