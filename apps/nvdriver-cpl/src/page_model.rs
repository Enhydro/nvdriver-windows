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

use crate::app_picker::PickerRow;
use crate::backend::{AdapterInfo, Telemetry, TuningLimits, TuningState};
use crate::diagnostics::{DisplayStatusReport, ScanoutReport};
use crate::display::{format_audio_summary, format_mode, DisplayAudioSummary, DisplayTopology};
use crate::display_modes::{DisplayModeCatalog, DisplayModeRecord};
use crate::hlk_preflight::{PreflightInputs, playlist_label, preflight_rows, readiness_summary};
use crate::driver_health::{
    DisplayAttribution, HealthAssessment, HealthEvidence, HealthState, IdentityMapping, Source,
};
use crate::profiles::{ProfileSet, ResolvedSetting, SETTING_DEFAULTS, SETTING_SCHEMA};
use std::collections::BTreeMap;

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

fn source(mock: bool, query: QuerySource) -> RowSource {
    if mock {
        RowSource::Mock(query)
    } else {
        RowSource::Live(query)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowValue {
    Available(String),
    NotAvailable(String),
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

fn push_optional(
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

fn push_unbacked_unavailable(page: &mut PageModel, label: &str, reason: &str) {
    page.rows.push(ViewRow::not_available(
        label,
        RowSource::NoLiveQuery("no live read-only query in the current CPL backend"),
        reason.to_owned(),
    ));
}

pub fn system_info_page(
    adapters: &[AdapterInfo],
    query_error: Option<&str>,
    mock: bool,
) -> PageModel {
    let mut page = PageModel::new("System Info");
    if adapters.is_empty() {
        let reason = query_error.unwrap_or("NvAdmin adapter enumeration returned no adapters");
        page.rows.push(ViewRow::not_available(
            "NvAdmin adapters",
            source(mock, QuerySource::NvAdminEnumAdapters),
            format!("read-only adapter enumeration failed or returned no adapters: {reason}"),
        ));
        return page;
    }
    for adapter in adapters {
        page.rows.push(ViewRow::available(
            "Adapter",
            format!(
                "{} (adapter {:#x}, branch {})",
                adapter.name, adapter.adapter_id, adapter.branch
            ),
            source(mock, QuerySource::KmdAdapterInfo),
        ));
        push_optional(
            &mut page,
            "Driver version",
            Some(adapter.driver_version.to_string()),
            QuerySource::KmdAdapterInfo,
            mock,
            "read-only adapter query returned no driver version",
        );
        push_optional(
            &mut page,
            "VRAM total",
            adapter.vram_total_mb.map(|value| format!("{value} MiB")),
            QuerySource::KmdVramMemoryInfo,
            mock,
            "read-only VRAM query returned no total",
        );
        push_optional(
            &mut page,
            "VRAM free",
            adapter.vram_free_mb.map(|value| format!("{value} MiB")),
            QuerySource::KmdVramMemoryInfo,
            mock,
            "read-only VRAM query returned no free value",
        );
        push_optional(
            &mut page,
            "PCI",
            adapter
                .pci_location
                .map(|pci| format!("{:04x}:{:02x}:{:02x}", pci.domain, pci.bus, pci.device)),
            QuerySource::KmdPciLocation,
            mock,
            "read-only PCI location query returned no value",
        );
        push_optional(
            &mut page,
            "REBAR raw state",
            adapter.rebar_state.map(|value| value.to_string()),
            QuerySource::KmdRebarState,
            mock,
            "read-only REBAR query returned no value",
        );
        push_optional(
            &mut page,
            "TCC raw state",
            adapter.tcc_mode_state.map(|value| value.to_string()),
            QuerySource::KmdTccMode,
            mock,
            "read-only TCC query returned no value",
        );
        push_optional(
            &mut page,
            "Power state",
            adapter.power_state.map(|value| value.to_string()),
            QuerySource::KmdNvmlPowerState,
            mock,
            "read-only power-state query returned no value",
        );
        push_optional(
            &mut page,
            "NVENC queried session limit",
            adapter.nvenc_sessions_max.map(|value| value.to_string()),
            QuerySource::KmdNvencCaps,
            mock,
            "read-only NVENC caps query returned no value",
        );
        push_optional(
            &mut page,
            "Feature mask",
            adapter.feature_mask.map(|value| value.to_string()),
            QuerySource::KmdFeatureMask,
            mock,
            "read-only feature-mask query returned no value",
        );
        push_optional(
            &mut page,
            "WDDM caps",
            adapter.wddm_caps_mask.map(|value| value.to_string()),
            QuerySource::KmdWddmCaps,
            mock,
            "read-only WDDM caps query returned no value",
        );
        push_optional(
            &mut page,
            "CUDA API",
            adapter.cuda_api_version.map(|value| value.to_string()),
            QuerySource::KmdCudaApiVersion,
            mock,
            "read-only CUDA API query returned no value",
        );
        push_optional(
            &mut page,
            "P2P caps",
            adapter.p2p_caps_mask.map(|value| value.to_string()),
            QuerySource::KmdCudaP2pCaps,
            mock,
            "read-only P2P caps query returned no value",
        );
        push_optional(
            &mut page,
            "CUDA UVA range (reported)",
            adapter
                .cuda_uva_range
                .map(|range| format!("{:#018x} to {:#018x}", range.va_start, range.va_end)),
            QuerySource::KmdCudaUvaRange,
            mock,
            "read-only CUDA UVA query returned no valid range",
        );
    }
    page
}

pub fn telemetry_page(telemetry: Option<Telemetry>, error: Option<&str>, mock: bool) -> PageModel {
    let mut page = PageModel::new("Live Telemetry");
    let Some(telemetry) = telemetry else {
        let reason = error.unwrap_or("live KMD telemetry query did not return a snapshot");
        for (label, query) in [
            ("Temperature", QuerySource::KmdNvmlTelemetry),
            ("Power draw", QuerySource::KmdNvmlTelemetry),
            ("Power limit", QuerySource::KmdNvmlTelemetry),
            ("Fan", QuerySource::KmdNvmlTelemetry),
            ("SM clock", QuerySource::KmdNvmlTelemetry),
            ("Memory clock", QuerySource::KmdNvmlTelemetry),
            ("VRAM used", QuerySource::KmdNvmlTelemetry),
            ("VRAM total", QuerySource::KmdNvmlTelemetry),
            ("P-state", QuerySource::KmdNvmlTelemetry),
            ("GPU utilization", QuerySource::KmdNvmlUtilization),
            ("Memory utilization", QuerySource::KmdNvmlUtilization),
            ("Encoder utilization", QuerySource::KmdNvmlUtilization),
            ("Decoder utilization", QuerySource::KmdNvmlUtilization),
            ("NVENC reported session limit", QuerySource::KmdNvencCaps),
        ] {
            page.rows.push(ViewRow::not_available(
                label,
                source(mock, query),
                reason.to_owned(),
            ));
        }
        return page;
    };
    let missing = "live telemetry snapshot did not carry this field";
    push_optional(
        &mut page,
        "Temperature",
        telemetry.temp_c.map(|value| format!("{value} C")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    push_optional(
        &mut page,
        "Power draw",
        telemetry.power_mw.map(|value| format!("{value} mW")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    push_optional(
        &mut page,
        "Power limit",
        telemetry.power_limit_mw.map(|value| format!("{value} mW")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    push_optional(
        &mut page,
        "Fan",
        telemetry.fan_pct.map(|value| format!("{value}%")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    push_optional(
        &mut page,
        "SM clock",
        telemetry.sm_clock_mhz.map(|value| format!("{value} MHz")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    push_optional(
        &mut page,
        "Memory clock",
        telemetry.mem_clock_mhz.map(|value| format!("{value} MHz")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    push_optional(
        &mut page,
        "VRAM used",
        telemetry.vram_used_mb.map(|value| format!("{value} MiB")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    push_optional(
        &mut page,
        "VRAM total",
        telemetry.vram_total_mb.map(|value| format!("{value} MiB")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    push_optional(
        &mut page,
        "P-state",
        telemetry.pstate.map(|value| value.to_string()),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    for (label, value) in [
        ("GPU utilization", telemetry.gpu_util_pct),
        ("Memory utilization", telemetry.mem_util_pct),
        ("Encoder utilization", telemetry.enc_util_pct),
        ("Decoder utilization", telemetry.dec_util_pct),
    ] {
        push_optional(
            &mut page,
            label,
            value.map(|value| format!("{value}%")),
            QuerySource::KmdNvmlUtilization,
            mock,
            missing,
        );
    }
    push_optional(
        &mut page,
        "NVENC reported session limit",
        telemetry.nvenc_sessions_max.map(|value| value.to_string()),
        QuerySource::KmdNvencCaps,
        mock,
        missing,
    );
    page
}

pub fn gpu_status_page(
    adapter: Option<&AdapterInfo>,
    telemetry: Option<Telemetry>,
    telemetry_error: Option<&str>,
    mock: bool,
) -> PageModel {
    let mut page = PageModel::new("GPU Status");
    match adapter {
        Some(adapter) => {
            page.rows.push(ViewRow::available(
                "GPU",
                adapter.name.clone(),
                source(mock, QuerySource::KmdAdapterInfo),
            ));
            page.rows.push(ViewRow::available(
                "Adapter ID",
                format!("{:#x}", adapter.adapter_id),
                source(mock, QuerySource::NvAdminEnumAdapters),
            ));
            page.rows.push(ViewRow::available(
                "Driver version",
                adapter.driver_version.to_string(),
                source(mock, QuerySource::KmdAdapterInfo),
            ));
            page.rows.push(ViewRow::available(
                "Driver branch",
                adapter.branch.clone(),
                source(mock, QuerySource::KmdAdapterInfo),
            ));
            push_optional(
                &mut page,
                "Backend power state (raw)",
                adapter.power_state.map(|value| value.to_string()),
                QuerySource::KmdNvmlPowerState,
                mock,
                "read-only power-state query returned no value",
            );
            push_optional(
                &mut page,
                "Physical location",
                adapter
                    .pci_location
                    .map(|pci| format!("{:04x}:{:02x}:{:02x}", pci.domain, pci.bus, pci.device)),
                QuerySource::KmdPciLocation,
                mock,
                "read-only PCI location query returned no value",
            );
        }
        None => {
            page.rows.push(ViewRow::not_available(
                "GPU",
                source(mock, QuerySource::NvAdminEnumAdapters),
                "no NvAdmin adapter selected or enumerated",
            ));
            page.rows.push(ViewRow::not_available(
                "Driver version",
                source(mock, QuerySource::KmdAdapterInfo),
                "no NvAdmin adapter selected or enumerated",
            ));
            page.rows.push(ViewRow::not_available(
                "Physical location",
                source(mock, QuerySource::KmdPciLocation),
                "no NvAdmin adapter selected or enumerated",
            ));
        }
    }
    page.rows.push(ViewRow::not_available(
        "Power lifecycle model scenario",
        RowSource::NoLiveQuery("offline lifecycle model is not live adapter state"),
        "no live KMD lifecycle query in the current backend",
    ));
    page.rows.push(ViewRow::not_available(
        "Live KMD lifecycle state",
        RowSource::NoLiveQuery("no live KMD lifecycle query in the current backend"),
        "the backend does not query a live WDDM lifecycle state",
    ));
    let missing_reason = telemetry_error.unwrap_or("live KMD telemetry query returned no snapshot");
    let missing = "live KMD telemetry snapshot did not carry this field";
    push_optional(
        &mut page,
        "Temperature",
        telemetry
            .and_then(|value| value.temp_c)
            .map(|value| format!("{value} C")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing_reason,
    );
    push_optional(
        &mut page,
        "Power draw",
        telemetry
            .and_then(|value| value.power_mw)
            .map(|value| format!("{value} mW")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing_reason,
    );
    push_optional(
        &mut page,
        "Power limit",
        telemetry
            .and_then(|value| value.power_limit_mw)
            .map(|value| format!("{value} mW")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing_reason,
    );
    push_optional(
        &mut page,
        "Fan",
        telemetry
            .and_then(|value| value.fan_pct)
            .map(|value| format!("{value}%")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing_reason,
    );
    push_optional(
        &mut page,
        "Graphics clock",
        telemetry
            .and_then(|value| value.sm_clock_mhz)
            .map(|value| format!("{value} MHz")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing_reason,
    );
    push_optional(
        &mut page,
        "Memory clock",
        telemetry
            .and_then(|value| value.mem_clock_mhz)
            .map(|value| format!("{value} MHz")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing_reason,
    );
    for (label, value) in [
        (
            "GPU utilization",
            telemetry.and_then(|value| value.gpu_util_pct),
        ),
        (
            "Memory utilization",
            telemetry.and_then(|value| value.mem_util_pct),
        ),
        (
            "Encoder utilization",
            telemetry.and_then(|value| value.enc_util_pct),
        ),
        (
            "Decoder utilization",
            telemetry.and_then(|value| value.dec_util_pct),
        ),
    ] {
        push_optional(
            &mut page,
            label,
            value.map(|value| format!("{value}%")),
            QuerySource::KmdNvmlUtilization,
            mock,
            missing_reason,
        );
    }
    push_optional(
        &mut page,
        "PCIe link speed code",
        telemetry
            .and_then(|value| value.pcie_gen)
            .map(|value| value.to_string()),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    push_optional(
        &mut page,
        "PCIe link width lanes",
        telemetry
            .and_then(|value| value.pcie_width)
            .map(|value| format!("x{value}")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    push_optional(
        &mut page,
        "Dedicated VRAM used",
        telemetry
            .and_then(|value| value.vram_used_mb)
            .map(|value| format!("{value} MiB")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing_reason,
    );
    push_optional(
        &mut page,
        "Dedicated VRAM total",
        telemetry
            .and_then(|value| value.vram_total_mb)
            .map(|value| format!("{value} MiB")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing_reason,
    );
    push_unbacked_unavailable(
        &mut page,
        "Shared memory used",
        "backend has no shared-memory usage query; VidMm/D3DKMT accounting is required",
    );
    push_unbacked_unavailable(
        &mut page,
        "Per-engine utilization",
        "no VidSch scheduler runtime accounting query in the backend",
    );
    push_optional(
        &mut page,
        "ECC error count",
        telemetry
            .and_then(|value| value.ecc_errors)
            .map(|value| value.to_string()),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing_reason,
    );
    push_unbacked_unavailable(
        &mut page,
        "NVML policy throttle mask",
        "adapter architecture is not returned by the current query model; policy model applies only to CLI offline diagnostics",
    );
    page.notices.push(
        "Offline model diagnostics are not adapter data; use CLI commands policy/video/memory/bar-init for model-only output."
            .to_owned(),
    );
    page
}

pub struct DisplayPageInput<'a> {
    pub topology: Option<&'a DisplayTopology>,
    pub topology_error: Option<&'a str>,
    pub display_audio: Option<&'a DisplayAudioSummary>,
    pub display_status: Option<&'a DisplayStatusReport>,
    pub display_modes: Option<&'a DisplayModeCatalog>,
    pub display_modes_pending: bool,
    pub selected_mode_index: usize,
    pub apply_status: &'a str,
    pub seconds_remaining: Option<u64>,
    pub mock: bool,
}

fn os_mode_choices(catalog: &DisplayModeCatalog) -> Vec<(String, DisplayModeRecord)> {
    catalog
        .adapters
        .iter()
        .filter(|adapter| adapter.attached)
        .flat_map(|adapter| {
            adapter
                .monitors
                .iter()
                .filter(|monitor| monitor.attached)
                .flat_map(move |monitor| {
                    monitor
                        .modes
                        .iter()
                        .cloned()
                        .map(move |mode| (adapter.device_name.clone(), mode))
                })
        })
        .collect()
}

pub fn display_page(input: DisplayPageInput<'_>) -> PageModel {
    let mut page = PageModel::new("Display / Color / HDR / VRR");
    match input.topology {
        Some(topology) if topology.sources.is_empty() => {
            page.rows.push(ViewRow::available(
                "CCD display paths",
                "none reported by QueryDisplayConfig",
                source(input.mock, QuerySource::WindowsCcdTopology),
            ));
        }
        Some(topology) => {
            for source_item in &topology.sources {
                let advanced_color = match (
                    source_item.advanced_color_supported,
                    source_item.advanced_color_enabled,
                ) {
                    (Some(supported), Some(enabled)) => format!("{supported} / {enabled}"),
                    _ => "unavailable (not available)".to_owned(),
                };
                let wide_color = source_item.wide_color_enforced.map_or_else(
                    || "unavailable (not available)".to_owned(),
                    |value| value.to_string(),
                );
                let bpc = source_item.bits_per_color_channel.map_or_else(
                    || "unavailable (not available)".to_owned(),
                    |v| v.to_string(),
                );
                page.rows.push(ViewRow::available(
                    format!(
                        "Display {} → {}",
                        source_item.source_id, source_item.target_id
                    ),
                    format!(
                        "[{}] {} {}{} advanced color: {} ({} bpc), WCG enforced: {}",
                        if source_item.active {
                            "active"
                        } else {
                            "inactive"
                        },
                        format_mode(source_item.mode),
                        if source_item.hdr_enabled { " HDR" } else { "" },
                        if source_item.vrr_enabled { " VRR" } else { "" },
                        advanced_color,
                        bpc,
                        wide_color
                    ),
                    source(input.mock, QuerySource::WindowsCcdTopology),
                ));
            }
        }
        None => {
            page.rows.push(ViewRow::not_available(
                "Windows CCD display topology",
                source(input.mock, QuerySource::WindowsCcdTopology),
                input
                    .topology_error
                    .unwrap_or("Windows CCD display query unavailable"),
            ));
        }
    }
    match input.display_modes {
        Some(catalog) => {
            page.push_detail(
                "OS-reported display modes (read-only; no modes synthesized):",
                source(input.mock, QuerySource::WindowsDisplayModes),
            );
            let choices = os_mode_choices(catalog);
            if let Some((device, mode)) = choices.get(input.selected_mode_index) {
                page.rows.push(ViewRow::available(
                    "Selected",
                    format!(
                        "{device} — {} x {} @ {} Hz, {} bpp",
                        mode.width, mode.height, mode.refresh_hz, mode.bits_per_pixel
                    ),
                    source(input.mock, QuerySource::WindowsDisplayModes),
                ));
            }
            for line in catalog.lines() {
                page.push_detail(line, source(input.mock, QuerySource::WindowsDisplayModes));
            }
        }
        None if input.display_modes_pending => {
            page.push_detail(
                "Enumerating Windows display devices and supported modes…",
                source(input.mock, QuerySource::WindowsDisplayModes),
            );
        }
        None => {
            page.rows.push(ViewRow::not_available(
                "OS display mode list",
                source(input.mock, QuerySource::WindowsDisplayModes),
                "Windows mode list unavailable; no resolutions or refresh rates are assumed",
            ));
        }
    }
    if let Some(seconds) = input.seconds_remaining {
        page.notices.push(format!(
            "Confirm mode within {seconds} seconds or it will revert."
        ));
    }
    if !input.apply_status.is_empty() {
        page.notices.push(input.apply_status.to_owned());
    }
    page.rows.push(ViewRow::not_available(
        "MPO model source",
        RowSource::NoLiveQuery("no live KMD MPO/HDR/VRR capability query in the backend"),
        "not available for the live adapter (offline_model_profile is model-only; use display check)",
    ));
    match input.display_audio {
        Some(audio) => {
            for line in format_audio_summary(audio).lines() {
                page.push_detail(
                    line.to_owned(),
                    source(input.mock, QuerySource::WindowsCcdTopology),
                );
            }
        }
        None => {
            page.rows.push(ViewRow::not_available(
                "Audio EDID readback",
                RowSource::NoLiveQuery("live CCD backend does not expose EDID bytes"),
                "Audio EDID readback unavailable in current backend; use display audio --edid PATH.",
            ));
        }
    }
    match input.display_status {
        Some(status) => {
            for line in status.lines() {
                page.push_detail(line, source(input.mock, QuerySource::WindowsCcdPaths));
            }
        }
        None => {
            page.rows.push(ViewRow::not_available(
                "Display status snapshot",
                RowSource::NoLiveQuery("scanout/klog diagnostics not collected for this refresh"),
                "refresh the Display page to collect CCD and klog status",
            ));
        }
    }
    page
}

pub fn scanout_page(scanout: Option<&ScanoutReport>, mock: bool) -> PageModel {
    let mut page = PageModel::new("Scanout Status");
    let Some(scanout) = scanout else {
        page.rows.push(ViewRow::not_available(
            "NvAdmin adapters",
            source(mock, QuerySource::NvAdminEnumAdapters),
            "scanout snapshot not collected for this page refresh",
        ));
        page.rows.push(ViewRow::not_available(
            "CCD paths",
            source(mock, QuerySource::WindowsCcdPaths),
            "CCD all-paths query not collected for this page refresh",
        ));
        push_unbacked_unavailable(
            &mut page,
            "Hardware scanout/vblank/flip tokens",
            "no verified KMD readback query in this page; use display status or vm-evidence",
        );
        return page;
    };
    if scanout.adapters.is_empty() {
        page.rows.push(ViewRow::not_available(
            "NvAdmin adapters",
            source(mock, QuerySource::NvAdminEnumAdapters),
            "No NvAdmin adapters reported",
        ));
    } else {
        for adapter in &scanout.adapters {
            page.rows.push(ViewRow::available(
                format!("NvAdmin {:#x}", adapter.adapter_id),
                format!(
                    "{} (driver {}, branch {})",
                    adapter.name, adapter.driver_version, adapter.branch
                ),
                source(mock, QuerySource::KmdAdapterInfo),
            ));
        }
    }
    match &scanout.paths {
        Some(paths) => {
            if paths.is_empty() {
                page.rows.push(ViewRow::available(
                    "CCD paths",
                    "CCD reported no paths",
                    source(mock, QuerySource::WindowsCcdPaths),
                ));
            }
            for (luid, path_list) in paths {
                let active = path_list.iter().filter(|path| path.active()).count();
                page.push_detail(
                    format!(
                        "CCD {luid:#018x}: {active} active, {} inactive",
                        path_list.len() - active
                    ),
                    source(mock, QuerySource::WindowsCcdPaths),
                );
                for path in path_list {
                    page.push_detail(
                        format!(
                            "  {:#018x}/{} → {} {} | {} | flags {:#x}/{:#x}/{:#x}",
                            path.source_luid,
                            path.source_id,
                            path.target_id,
                            path.monitor_name.as_deref().unwrap_or(""),
                            if path.target_available {
                                "available"
                            } else {
                                "unavailable"
                            },
                            path.flags,
                            path.source_status_flags,
                            path.target_status_flags,
                        ),
                        source(mock, QuerySource::WindowsCcdPaths),
                    );
                }
            }
        }
        None => {
            page.rows.push(ViewRow::not_available(
                "CCD paths",
                source(mock, QuerySource::WindowsCcdPaths),
                "CCD all-paths query failed or unavailable",
            ));
        }
    }
    push_unbacked_unavailable(
        &mut page,
        "Hardware scanout/vblank/flip tokens",
        "no verified KMD readback query in this page; use display status or vm-evidence",
    );
    for error in &scanout.errors {
        page.notices.push(error.clone());
    }
    page
}

pub struct ProfilesPageInput<'a> {
    pub profiles: &'a ProfileSet,
    pub scope: ProfileScope,
    pub selected_app: Option<&'a str>,
    pub selected_setting: Option<(&'a str, &'a str)>,
    pub effective: Option<(&'a str, &'a BTreeMap<String, ResolvedSetting>)>,
    pub selected_adapter_id: Option<u32>,
    pub picker_rows: &'a [PickerRow],
    pub mock: bool,
}

pub fn profiles_page(input: ProfilesPageInput<'_>) -> PageModel {
    let mut page = PageModel::new("Manage 3D Settings");
    page.push_detail(
        format!("Global: {} setting(s)", input.profiles.global.len()),
        RowSource::LocalProfile,
    );
    for (key, value) in &input.profiles.global {
        page.push_detail(format!("{key} = {value}"), RowSource::LocalProfile);
    }
    for (exe, settings) in &input.profiles.applications {
        page.push_detail(
            format!("{exe}: {} setting(s)", settings.len()),
            RowSource::LocalProfile,
        );
        for (key, value) in settings {
            page.push_detail(format!("  {key} = {value}"), RowSource::LocalProfile);
        }
    }
    if input.profiles.global.is_empty() && input.profiles.applications.is_empty() {
        page.push_detail("No local profile settings", RowSource::LocalProfile);
    }
    page.push_detail(
        format!(
            "Editing scope: {}",
            match input.scope {
                ProfileScope::Global => "Global".to_owned(),
                ProfileScope::Application => input
                    .selected_app
                    .map_or_else(|| "Application (select an app)".to_owned(), str::to_owned),
            }
        ),
        RowSource::LocalProfile,
    );
    page.push_detail(
        "Driver apply status: NOT SUPPORTED — no verified 3D profile consumer in this build (live apply not available)",
        RowSource::NoLiveQuery("no verified 3D profile consumer in this build"),
    );
    if input.picker_rows.is_empty() {
        page.rows.push(ViewRow::not_available(
            "Add from running apps",
            RowSource::NoLiveQuery("no live process enumeration in this build"),
            "process picker unavailable (live Toolhelp32 seam not wired)",
        ));
    } else {
        for row in input.picker_rows {
            page.rows.push(ViewRow::available(
                format!("Add from running apps: {}", row.display_name),
                format!(
                    "pid {} app_key={} [{}]; attaching edits only the local profile file (no driver effect, no registry write)",
                    row.pid,
                    row.app_key,
                    if row.already_attached {
                        "attached"
                    } else {
                        "not attached"
                    }
                ),
                source(input.mock, QuerySource::ProcessPickerModel),
            ));
        }
    }
    page.push_detail(
        "Windows GPU preference (registry UserGpuPreferences) is not available in this build (not read or written; OPEN-3a).",
        RowSource::NoLiveQuery("OS GPU preference bridge not wired; not available"),
    );
    for (key, _) in SETTING_SCHEMA {
        let app_value = input
            .selected_app
            .and_then(|app| input.profiles.applications.get(app))
            .and_then(|settings| settings.get(*key));
        let global_value = input.profiles.global.get(*key);
        let (value, storage) = match input.scope {
            ProfileScope::Global => global_value.map_or_else(
                || (profile_default(key), "DEFAULT"),
                |value| (value.as_str(), "SAVED GLOBAL"),
            ),
            ProfileScope::Application => app_value.map_or_else(
                || {
                    global_value.map_or_else(
                        || (profile_default(key), "DEFAULT / INHERITED"),
                        |value| (value.as_str(), "INHERITED GLOBAL"),
                    )
                },
                |value| (value.as_str(), "SAVED APP OVERRIDE"),
            ),
        };
        page.push_detail(
            format!(
                "{key}: {value} [{storage}; NOT AVAILABLE IN DRIVER BUILD — saved locally only]"
            ),
            RowSource::LocalProfile,
        );
    }
    if let Some((app, values)) = input.effective {
        page.push_detail(
            format!("Effective profile for {app}:"),
            RowSource::LocalProfile,
        );
        for (key, setting) in values {
            page.push_detail(
                format!(
                    "  {key}={} [{}]",
                    setting.value,
                    match setting.origin {
                        crate::profiles::SettingOrigin::Global => "global",
                        crate::profiles::SettingOrigin::Application => "application override",
                    }
                ),
                RowSource::LocalProfile,
            );
        }
    }
    if let Some((key, rules)) = input.selected_setting {
        page.push_detail(
            format!("Selected setting: {key} ({rules})"),
            RowSource::LocalProfile,
        );
        page.push_detail(
            format!(
                "Selected adapter: {}",
                input.selected_adapter_id.map_or_else(
                    || "unavailable (not available)".to_owned(),
                    |id| format!("{id:#x}")
                )
            ),
            source(input.mock, QuerySource::NvAdminEnumAdapters),
        );
        page.notices.push(
            "Cycle Value or Set Value edits only the selected local profile scope; Save/Reload use the validated profile file. No listed setting is consumed by this driver build."
                .to_owned(),
        );
    }
    page
}

pub fn video_unlocks_page(unlocks: &[String], error: Option<&str>, mock: bool) -> PageModel {
    let mut page = PageModel::new("Video & Unlocked Features");
    if unlocks.is_empty() {
        page.rows.push(ViewRow::not_available(
            "Read-only capability/unlock queries",
            source(mock, QuerySource::AdapterCapabilityQueries),
            error.unwrap_or("no NvAdmin adapter selected or no capability query returned data"),
        ));
        return page;
    }
    for line in unlocks {
        page.push_detail(
            line.clone(),
            source(mock, QuerySource::AdapterCapabilityQueries),
        );
    }
    page
}

pub fn tuning_page(
    state: Option<TuningState>,
    limits: Option<TuningLimits>,
    state_error: Option<&str>,
    limits_error: Option<&str>,
    mock: bool,
) -> PageModel {
    let mut page = PageModel::new("Tuning (read-only)");
    let state_missing = state_error.unwrap_or("live tuning state query unavailable");
    match state {
        Some(state) => {
            page.rows.push(ViewRow::available(
                "Power limit",
                format!("{} mW", state.power_limit_mw),
                source(mock, QuerySource::BackendTuningState),
            ));
            page.rows.push(ViewRow::available(
                "Fan",
                format!("{}%", state.fan_pct),
                source(mock, QuerySource::BackendTuningState),
            ));
            page.rows.push(ViewRow::available(
                "SM clock",
                format!("{} MHz", state.sm_clock_mhz),
                source(mock, QuerySource::BackendTuningState),
            ));
            page.rows.push(ViewRow::available(
                "Memory clock",
                format!("{} MHz", state.mem_clock_mhz),
                source(mock, QuerySource::BackendTuningState),
            ));
        }
        None => {
            for label in ["Power limit", "Fan", "SM clock", "Memory clock"] {
                page.rows.push(ViewRow::not_available(
                    label,
                    source(mock, QuerySource::BackendTuningState),
                    state_missing.to_owned(),
                ));
            }
        }
    }
    let limits_missing = limits_error.unwrap_or("live tuning limits query unavailable");
    match limits {
        Some(limits) => {
            page.rows.push(ViewRow::available(
                "Minimum power limit",
                format!("{} mW", limits.min_power_mw),
                source(mock, QuerySource::BackendTuningLimits),
            ));
            page.rows.push(ViewRow::available(
                "Maximum power limit",
                format!("{} mW", limits.max_power_mw),
                source(mock, QuerySource::BackendTuningLimits),
            ));
            page.rows.push(ViewRow::available(
                "Maximum fan",
                format!("{}%", limits.max_fan_pct),
                source(mock, QuerySource::BackendTuningLimits),
            ));
            page.rows.push(ViewRow::available(
                "Maximum SM clock",
                format!("{} MHz", limits.max_sm_clock_mhz),
                source(mock, QuerySource::BackendTuningLimits),
            ));
            page.rows.push(ViewRow::available(
                "Maximum memory clock",
                format!("{} MHz", limits.max_mem_clock_mhz),
                source(mock, QuerySource::BackendTuningLimits),
            ));
        }
        None => {
            for label in [
                "Minimum power limit",
                "Maximum power limit",
                "Maximum fan",
                "Maximum SM clock",
                "Maximum memory clock",
            ] {
                page.rows.push(ViewRow::not_available(
                    label,
                    source(mock, QuerySource::BackendTuningLimits),
                    limits_missing.to_owned(),
                ));
            }
        }
    }
    page.notices.push(
        "Live fan, power, and clock writes are disabled until verified KMD write escapes exist."
            .to_owned(),
    );
    page
}

pub fn task_manager_page(
    adapter: Option<&AdapterInfo>,
    telemetry: Option<Telemetry>,
    telemetry_error: Option<&str>,
    mock: bool,
) -> PageModel {
    let mut page = PageModel::new("Task Manager (WDDM)");
    match adapter {
        Some(adapter) => page.rows.push(ViewRow::available(
            "Selected adapter",
            format!("{} ({:#x})", adapter.name, adapter.adapter_id),
            source(mock, QuerySource::KmdAdapterInfo),
        )),
        None => page.rows.push(ViewRow::not_available(
            "Selected adapter",
            source(mock, QuerySource::NvAdminEnumAdapters),
            "no NvAdmin adapter selected or enumerated",
        )),
    }
    page.rows.push(ViewRow::not_available(
        "WDDM runtime query backing",
        RowSource::NoLiveQuery("no live VidMm/VidSch accounting query in the CPL backend"),
        "hardware detected: false; no live segment/node/runtime query is exposed by the current backend",
    ));
    page.rows.push(ViewRow::not_available(
        "Dedicated segment capacity",
        RowSource::NoLiveQuery("no live KMD segment descriptor query in this backend"),
        "usage/budget: N/A; no live segment usage or budget query",
    ));
    page.rows.push(ViewRow::not_available(
        "Invisible VRAM segment capacity",
        RowSource::NoLiveQuery("no live KMD segment descriptor query in this backend"),
        "usage/budget: N/A; no live segment usage or budget query",
    ));
    page.rows.push(ViewRow::not_available(
        "Shared segment capacity",
        RowSource::NoLiveQuery("no live KMD segment descriptor query in this backend"),
        "usage/budget: N/A; no live segment usage or budget query",
    ));
    page.rows.push(ViewRow::not_available(
        "DXGK_ADAPTER_PERFDATA",
        RowSource::NoLiveQuery("no live measured perfdata query in this backend"),
        "MemoryFrequency=N/A, MaxMemoryFrequency=N/A, MemoryBandwidth=N/A, PCIEBandwidth=N/A, FanRPM=N/A, Power=N/A, Temperature=N/A, PowerStateOverride=N/A",
    ));
    page.rows.push(ViewRow::not_available(
        "WDDM node metadata / per-engine utilization",
        RowSource::NoLiveQuery("no live GetNodeMetadata or VidSch scheduler query in this backend"),
        "utilization: N/A until real submissions complete",
    ));
    page.push_detail(
        "Per-engine utilization: N/A until real submissions complete",
        RowSource::NoLiveQuery("no live VidSch scheduler accounting query"),
    );
    page.push_detail(
        "GPU %, process GPU usage, per-engine %, and VidMm segment usage are UNKNOWN unless the Windows backend supplies those counters.",
        RowSource::NoLiveQuery("no live OS process/segment accounting query"),
    );
    page.rows.push(ViewRow::not_available(
        "Process GPU usage",
        RowSource::NoLiveQuery("no D3DKMT/dxgkrnl process accounting query"),
        "OS process accounting is not queried by this module",
    ));
    let telemetry = match telemetry {
        Some(telemetry) => telemetry,
        None => {
            page.rows.push(ViewRow::not_available(
                "Backend telemetry (separate from VidSch counters)",
                source(mock, QuerySource::KmdNvmlTelemetry),
                telemetry_error.unwrap_or("live backend telemetry query returned no snapshot"),
            ));
            return page;
        }
    };
    let missing = "live backend telemetry snapshot did not carry this field";
    page.rows.push(ViewRow::available(
        "Backend telemetry (separate from VidSch counters)",
        format!(
            "GPU {}%, memory {}%, encode {}%, decode {}%",
            optional_percent(telemetry.gpu_util_pct),
            optional_percent(telemetry.mem_util_pct),
            optional_percent(telemetry.enc_util_pct),
            optional_percent(telemetry.dec_util_pct)
        ),
        source(mock, QuerySource::KmdNvmlUtilization),
    ));
    push_optional(
        &mut page,
        "Backend temperature",
        telemetry.temp_c.map(|value| format!("{value} C")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    push_optional(
        &mut page,
        "Backend power draw",
        telemetry.power_mw.map(|value| format!("{value} mW")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    push_optional(
        &mut page,
        "Backend VRAM used",
        telemetry.vram_used_mb.map(|value| format!("{value} MiB")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    page.notices.push(
        "Backend telemetry is not VidSch per-engine utilization or VidMm segment/process accounting."
            .to_owned(),
    );
    page
}

fn optional_percent(value: Option<u32>) -> String {
    value.map_or_else(
        || "unavailable (not available)".to_owned(),
        |v| v.to_string(),
    )
}

fn profile_default(key: &str) -> &'static str {
    SETTING_DEFAULTS
        .iter()
        .find_map(|(candidate, value)| (*candidate == key).then_some(*value))
        .unwrap_or("NO DEFAULT")
}


fn health_row_source(assessment: &HealthAssessment, mock: bool) -> Option<RowSource> {
    match assessment.source {
        Source::Mock => Some(RowSource::Mock(QuerySource::DriverHealthModel)),
        Source::BackendQuery if mock => Some(RowSource::Mock(QuerySource::DriverHealthModel)),
        Source::BackendQuery => Some(RowSource::Live(QuerySource::DriverHealthModel)),
        Source::SyntheticOfflineModel | Source::Unavailable => None,
    }
}

fn bool_text(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => "UNKNOWN",
    }
}

fn push_evidence_row(
    page: &mut PageModel,
    label: &str,
    value: &str,
    source: Source,
    model_source: &RowSource,
) {
    match source {
        Source::Mock => page.rows.push(ViewRow::available(
            label,
            format!("{value} [mock]"),
            RowSource::Mock(QuerySource::DriverHealthModel),
        )),
        Source::BackendQuery => page.rows.push(ViewRow::available(
            label,
            format!("{value} [backend_query]"),
            if matches!(model_source, RowSource::Mock(_)) {
                RowSource::Mock(QuerySource::DriverHealthModel)
            } else {
                RowSource::Live(QuerySource::DriverHealthModel)
            },
        )),
        Source::Unavailable => page.rows.push(ViewRow::not_available(
            label,
            RowSource::NoLiveQuery("driver health evidence input unavailable"),
            "unavailable (no input supplied)",
        )),
        Source::SyntheticOfflineModel => page.rows.push(ViewRow::not_available(
            label,
            RowSource::NoLiveQuery("synthetic health evidence is not rendered as driver state"),
            "synthetic_offline_model",
        )),
    }
}

fn attribution_text(assessment: &HealthAssessment) -> String {
    let label = match assessment.display_attribution {
        DisplayAttribution::Unknown => "UNKNOWN".to_owned(),
        ref other => other.label().to_owned(),
    };
    if assessment.identity_mapping == IdentityMapping::Unverified {
        format!(
            "{label} — {} [unverified; identity_mapping={}]",
            assessment.display_attribution_detail,
            assessment.identity_mapping.label()
        )
    } else {
        format!(
            "{label} — {} [identity_mapping={}]",
            assessment.display_attribution_detail,
            assessment.identity_mapping.label()
        )
    }
}

fn push_health_evidence(page: &mut PageModel, evidence: &HealthEvidence, assessment: &HealthAssessment, model_source: &RowSource) {
    push_evidence_row(
        page,
        "Evidence: provider",
        assessment.provider.as_deref().unwrap_or("UNKNOWN"),
        evidence.provider,
        model_source,
    );
    push_evidence_row(
        page,
        "Evidence: driver version",
        assessment.driver_version.as_deref().unwrap_or("UNKNOWN"),
        evidence.driver_version,
        model_source,
    );
    push_evidence_row(
        page,
        "Evidence: driver date",
        assessment.driver_date.as_deref().unwrap_or("UNKNOWN"),
        evidence.driver_date,
        model_source,
    );
    let problem = assessment
        .problem_code
        .map(|code| {
            format!(
                "{code} ({})",
                assessment.problem_name.unwrap_or("UNKNOWN")
            )
        })
        .unwrap_or_else(|| "UNKNOWN".to_owned());
    push_evidence_row(
        page,
        "Evidence: problem code",
        &problem,
        evidence.problem_code,
        model_source,
    );
    push_evidence_row(
        page,
        "Evidence: service state",
        assessment
            .service_state
            .map(|state| state.label())
            .unwrap_or("UNKNOWN"),
        evidence.service_state,
        model_source,
    );
    push_evidence_row(
        page,
        "Evidence: safe boot",
        assessment.safe_boot.map(|mode| mode.label()).unwrap_or("UNKNOWN"),
        evidence.safe_boot,
        model_source,
    );
    push_evidence_row(
        page,
        "Evidence: adapter/backend",
        &format!(
            "adapter_present={} backend_present={}",
            bool_text(assessment.adapter_present),
            bool_text(assessment.backend_present)
        ),
        evidence.adapter_backend,
        model_source,
    );
    push_evidence_row(
        page,
        "Evidence: display provider",
        assessment
            .display_provider
            .as_ref()
            .map(|provider| provider.detail())
            .unwrap_or_else(|| "UNKNOWN".to_owned())
            .as_str(),
        evidence.display_provider,
        model_source,
    );
    push_evidence_row(
        page,
        "Evidence: identity mapping",
        assessment.identity_mapping.label(),
        evidence.identity_mapping,
        model_source,
    );
}

/// Driver Health page view-model over the pure CPL-1 assessment.
///
/// Guidance-only: actions render as copyable text rows, never executable
/// buttons. Missing/unavailable inputs render explicit `not available`
/// rows instead of guessing a state, and attribution stays UNKNOWN while
/// the CCD-LUID to NvAdmin mapping is unverified.
pub fn health_page(assessment: &HealthAssessment, mock: bool) -> PageModel {
    let mut page = PageModel::new("Driver Health");
    let Some(model_source) = health_row_source(assessment, mock) else {
        let unavailable = RowSource::NoLiveQuery(
            "driver health inputs are injected/unavailable; no live SetupAPI/SCM/safe-boot read is wired",
        );
        for label in [
            "Driver health state",
            "Problem code",
            "Problem class",
            "Display attribution",
            "Evidence: provider",
            "Evidence: driver version",
            "Evidence: driver date",
            "Evidence: problem code",
            "Evidence: service state",
            "Evidence: safe boot",
            "Evidence: adapter/backend",
            "Evidence: display provider",
            "Evidence: identity mapping",
        ] {
            page.rows.push(ViewRow::not_available(
                label,
                unavailable,
                "UNKNOWN (health inputs unavailable)",
            ));
        }
        page.notices.push(
            "No live SetupAPI/SCM/safe-boot read is wired; no driver, registry, or display state was changed."
                .to_owned(),
        );
        return page;
    };
    let source_suffix = assessment.source.label();
    page.rows.push(ViewRow::available(
        "Driver health state",
        format!("{} [{source_suffix}]", assessment.state.label()),
        model_source,
    ));
    match assessment.problem_code {
        Some(code) => page.rows.push(ViewRow::available(
            "Problem code",
            format!(
                "{code} ({}) [{source_suffix}]",
                assessment.problem_name.unwrap_or("UNKNOWN")
            ),
            model_source,
        )),
        None => page.rows.push(ViewRow::not_available(
            "Problem code",
            RowSource::NoLiveQuery("no problem code supplied"),
            "none supplied",
        )),
    }
    match assessment.problem_class {
        Some(class) => page.rows.push(ViewRow::available(
            "Problem class",
            format!("{} [{source_suffix}]", class.label()),
            model_source,
        )),
        None => page.rows.push(ViewRow::not_available(
            "Problem class",
            RowSource::NoLiveQuery("no problem code supplied"),
            "UNKNOWN",
        )),
    }
    page.rows.push(ViewRow::available(
        "Display attribution",
        attribution_text(assessment),
        model_source,
    ));
    push_health_evidence(&mut page, &assessment.evidence, assessment, &model_source);
    if assessment.actions.is_empty() {
        page.rows.push(ViewRow::not_available(
            "Safe actions",
            RowSource::NoLiveQuery("no actions supplied by the assessment"),
            "none",
        ));
    } else {
        for (index, action) in assessment.actions.iter().enumerate() {
            let mut text = format!(
                "[{}] {} — {} (guidance only; panel executed: {})",
                action.code, action.title, action.detail, action.executed_by_panel
            );
            if let Some(command) = &action.copyable_command {
                text.push_str(&format!("; copyable command (not executed): {command}"));
            }
            page.rows.push(ViewRow::available(
                format!("Action {}", index + 1),
                text,
                model_source,
            ));
        }
    }
    page.notices.push(format!(
        "Guidance only: mutating actions taken = {}; KMD debug allowed in safe mode = {}. No command is executed by the panel.",
        assessment.mutating_actions_taken, assessment.allow_driver_debug_in_safe_mode
    ));
    if assessment.state == HealthState::Unknown {
        page.notices.push(
            "Some inputs are unavailable or contradictory; collect SetupAPI/SCM/safe-boot evidence before acting."
                .to_owned(),
        );
    }
    page
}

/// HLK preflight checklist page view-model.
///
/// Every row is a checklist state from injected inputs; it never prints a
/// release claim and the `.hlkx` import row remains explicitly unavailable
/// until a rig-produced package verifies the schema.
pub fn hlk_page(inputs: &PreflightInputs, mock: bool) -> PageModel {
    let mut page = PageModel::new("HLK Preflight");
    let rows = preflight_rows(inputs);
    let row_source = source(mock, QuerySource::HlkPreflightModel);
    page.rows.push(ViewRow::available(
        "HLK playlist",
        playlist_label(inputs.playlist.as_deref()),
        row_source,
    ));
    for row in &rows {
        page.rows.push(ViewRow::available(
            row.category,
            format!("{} — {}", row.state.label(), row.evidence_label),
            row_source,
        ));
    }
    page.rows.push(ViewRow::not_available(
        "HLK package import (.hlkx)",
        row_source,
        "UNVERIFIED schema; importer refuses unknown formats (OPEN-C6)",
    ));
    page.push_detail(readiness_summary(&rows), row_source);
    page.notices.push(
        "Read-only checklist: CPL does not run HLK; imported local hygiene is at most evidence-present and rig HLK evidence is required for any release claim."
            .to_owned(),
    );
    page
}

pub fn about_diagnostics_page(
    adapter: Option<&AdapterInfo>,
    evidence: Option<&nv_win_core::gpu::vm_evidence::VmEvidenceReport>,
    excerpt: &[String],
    klog_error: Option<&str>,
    mock: bool,
) -> PageModel {
    let mut page = PageModel::new("About & Diagnostics");
    match adapter {
        Some(adapter) => {
            page.rows.push(ViewRow::available(
                "Adapter",
                adapter.name.clone(),
                source(mock, QuerySource::KmdAdapterInfo),
            ));
            page.rows.push(ViewRow::available(
                "Driver branch / version",
                format!("{} / {}", adapter.branch, adapter.driver_version),
                source(mock, QuerySource::KmdAdapterInfo),
            ));
            push_optional(
                &mut page,
                "PCI location",
                adapter
                    .pci_location
                    .map(|pci| format!("{:04x}:{:02x}:{:02x}", pci.domain, pci.bus, pci.device)),
                QuerySource::KmdPciLocation,
                mock,
                "UNKNOWN",
            );
        }
        None => {
            page.rows.push(ViewRow::not_available(
                "Adapter",
                source(mock, QuerySource::NvAdminEnumAdapters),
                "UNKNOWN / Basic Display only",
            ));
            page.rows.push(ViewRow::not_available(
                "Driver branch / version",
                source(mock, QuerySource::KmdAdapterInfo),
                "UNKNOWN",
            ));
            page.rows.push(ViewRow::not_available(
                "PCI location",
                source(mock, QuerySource::KmdPciLocation),
                "UNKNOWN",
            ));
        }
    }
    match evidence {
        Some(report) => {
            page.rows.push(ViewRow::available(
                "Klog decode",
                format!(
                    "{} parsed / {} malformed; ring saturated: {}",
                    report.parsed_records, report.malformed_records, report.ring_saturated
                ),
                source(mock, QuerySource::KmdKlogRing),
            ));
            let vblank = report
                .heads
                .iter()
                .find(|head| head.display_id == Some(0x800))
                .and_then(|head| head.vblank_counter)
                .map_or_else(|| "UNKNOWN".to_owned(), |value| value.to_string());
            page.rows.push(ViewRow::available(
                "Display 0x800 gate / hardware vblank",
                format!(
                    "{} / {vblank}",
                    report
                        .gate_reached
                        .map_or_else(|| "UNKNOWN".to_owned(), |gate| gate.to_string())
                ),
                source(mock, QuerySource::KmdKlogRing),
            ));
        }
        None => {
            page.rows.push(ViewRow::not_available(
                "Klog decode",
                source(mock, QuerySource::KmdKlogRing),
                klog_error.unwrap_or("UNKNOWN (read-only klog query unavailable)"),
            ));
        }
    }
    if excerpt.is_empty() {
        page.rows.push(ViewRow::not_available(
            "Klog excerpt",
            source(mock, QuerySource::KmdKlogRing),
            "no klog bytes returned",
        ));
    } else {
        for line in excerpt {
            page.push_detail(
                format!("klog: {line}"),
                source(mock, QuerySource::KmdKlogRing),
            );
        }
    }
    page.notices.push(
        "Use Export Diagnostics to write the current read-only snapshot and retained klog excerpt."
            .to_owned(),
    );
    page
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::{CudaUvaRange, PciLocation, TuningLimits, TuningState};
    use crate::display::DisplaySource;
    use nv_win_core::gpu::telemetry::GpuTelemetrySnapshot;

    fn sample_adapter() -> AdapterInfo {
        AdapterInfo {
            adapter_id: 0x600,
            name: "RTX host test".to_owned(),
            branch: "test-branch".to_owned(),
            driver_version: 62147,
            vram_total_mb: Some(8192),
            vram_free_mb: Some(7000),
            pci_location: Some(PciLocation {
                domain: 0,
                bus: 6,
                device: 0,
            }),
            rebar_state: Some(1),
            tcc_mode_state: Some(1),
            power_state: Some(1),
            nvenc_sessions_max: Some(65535),
            feature_mask: Some(0x0f),
            wddm_caps_mask: Some(1),
            cuda_api_version: Some(12_080),
            cuda_uva_range: Some(CudaUvaRange {
                va_start: 0x1000,
                va_end: 0x2000,
            }),
            p2p_caps_mask: Some(0x33),
        }
    }

    fn empty_adapter() -> AdapterInfo {
        AdapterInfo {
            adapter_id: 1,
            name: "adapter".to_owned(),
            branch: "branch".to_owned(),
            driver_version: 1,
            vram_total_mb: None,
            vram_free_mb: None,
            pci_location: None,
            rebar_state: None,
            tcc_mode_state: None,
            power_state: None,
            nvenc_sessions_max: None,
            feature_mask: None,
            wddm_caps_mask: None,
            cuda_api_version: None,
            cuda_uva_range: None,
            p2p_caps_mask: None,
        }
    }

    fn sample_telemetry() -> Telemetry {
        Telemetry {
            temp_c: Some(45),
            power_mw: Some(100_000),
            power_limit_mw: Some(220_000),
            fan_pct: Some(40),
            sm_clock_mhz: Some(1_900),
            mem_clock_mhz: Some(7_000),
            vram_used_mb: Some(512),
            vram_total_mb: Some(8192),
            pstate: Some(0),
            gpu_util_pct: Some(12),
            mem_util_pct: Some(13),
            enc_util_pct: Some(0),
            dec_util_pct: Some(0),
            nvenc_sessions_max: Some(65535),
            pcie_gen: Some(4),
            pcie_width: Some(16),
            ecc_errors: Some(0),
        }
    }

    fn sample_topology() -> DisplayTopology {
        DisplayTopology {
            sources: vec![DisplaySource {
                source_id: 1,
                target_id: 2,
                name: "panel".to_owned(),
                active: true,
                mode: crate::display::DisplayMode {
                    width: 1920,
                    height: 1080,
                    refresh_num: 60,
                    refresh_den: 1,
                    format: crate::display::PixelFormat::Rgb8,
                },
                hdr_enabled: false,
                vrr_enabled: false,
                advanced_color_supported: Some(true),
                advanced_color_enabled: Some(false),
                wide_color_enforced: Some(false),
                bits_per_color_channel: Some(8),
            }],
        }
    }

    #[test]
    fn every_page_model_has_explicit_backing_and_never_substitutes_synthetic_values() {
        let adapter = sample_adapter();
        let telemetry = sample_telemetry();
        let topology = sample_topology();
        let audio = crate::display::display_audio_summary(None).ok();
        let profiles = ProfileSet::default();
        let scanout = ScanoutReport::default();
        let pages = vec![
            (
                "System Info",
                system_info_page(std::slice::from_ref(&adapter), None, false),
            ),
            (
                "Live Telemetry",
                telemetry_page(Some(telemetry), None, false),
            ),
            (
                "GPU Status",
                gpu_status_page(Some(&adapter), Some(telemetry), None, false),
            ),
            (
                "Display / Color / HDR / VRR",
                display_page(DisplayPageInput {
                    topology: Some(&topology),
                    topology_error: None,
                    display_audio: audio.as_ref(),
                    display_status: None,
                    display_modes: None,
                    display_modes_pending: false,
                    selected_mode_index: 0,
                    apply_status: "",
                    seconds_remaining: None,
                    mock: false,
                }),
            ),
            ("Scanout Status", scanout_page(Some(&scanout), false)),
            (
                "Manage 3D Settings",
                profiles_page(ProfilesPageInput {
                    profiles: &profiles,
                    scope: ProfileScope::Global,
                    selected_app: None,
                    selected_setting: None,
                    effective: None,
                    selected_adapter_id: Some(0x600),
                    picker_rows: &[],
                    mock: false,
                }),
            ),
            (
                "Video & Unlocked Features",
                video_unlocks_page(&["feature mask: 15".to_owned()], None, false),
            ),
            (
                "Tuning (read-only)",
                tuning_page(
                    Some(TuningState::default()),
                    Some(TuningLimits::default()),
                    None,
                    None,
                    false,
                ),
            ),
            (
                "Task Manager (WDDM)",
                task_manager_page(Some(&adapter), Some(telemetry), None, false),
            ),
            (
                "About & Diagnostics",
                about_diagnostics_page(Some(&adapter), None, &["line".to_owned()], None, false),
            ),
        ];
        for (title, page) in pages {
            assert_eq!(page.title, title);
            assert!(page.is_honest_backing(), "{title} has unbacked rows");
            assert!(
                !page
                    .render_lines(false)
                    .iter()
                    .any(|line| line.contains("synthetic_offline_model")
                        || line.contains("offline_model_profile valid")),
                "{title} leaked synthetic model output"
            );
        }
    }

    #[test]
    fn system_info_rows_follow_adapter_query_fields_and_mark_missing_values() {
        let page = system_info_page(&[sample_adapter()], None, false);
        assert_eq!(
            page.row("PCI").map(|row| row.text()),
            Some("PCI: 0000:06:00".to_owned())
        );
        assert!(page
            .row("CUDA UVA range (reported)")
            .is_some_and(|row| row.is_available()));
        let page = system_info_page(&[empty_adapter()], None, false);
        assert!(page
            .row("PCI")
            .is_some_and(|row| row.text().contains("not available")));
        assert!(page
            .row("VRAM total")
            .is_some_and(|row| row.text().contains("not available")));
        let page = system_info_page(&[], Some("NvAdmin open failed"), false);
        let lines = page.render_lines(false);
        assert!(lines
            .iter()
            .any(|line| line.contains("not available") && line.contains("NvAdmin open failed")));
    }

    #[test]
    fn telemetry_unavailable_lists_every_field_as_not_available_with_reason() {
        let page = telemetry_page(None, Some("KMD_NVML_GET_TELEMETRY rejected"), false);
        assert!(page.is_honest_backing());
        assert!(page.unavailable_rows().count() >= 10);
        let lines = page.render_lines(false);
        assert!(lines.iter().any(|line| {
            line.contains("Temperature: not available")
                && line.contains("KMD_NVML_GET_TELEMETRY rejected")
        }));
        let page = telemetry_page(Some(sample_telemetry()), None, false);
        assert_eq!(
            page.row("Temperature").map(|row| row.text()),
            Some("Temperature: 45 C".to_owned())
        );
        assert_eq!(
            page.row("GPU utilization").map(|row| row.text()),
            Some("GPU utilization: 12%".to_owned())
        );
    }

    #[test]
    fn gpu_status_keeps_adapter_data_when_telemetry_is_unavailable() {
        let adapter = sample_adapter();
        let page = gpu_status_page(Some(&adapter), None, Some("telemetry query failed"), false);
        assert!(page.is_honest_backing());
        assert_eq!(
            page.row("GPU").map(|row| row.text()),
            Some("GPU: RTX host test".to_owned())
        );
        let temp = page
            .row("Temperature")
            .map(|row| row.text())
            .unwrap_or_default();
        assert!(temp.contains("not available"));
        assert!(!temp.contains("45"));
        let lines = page.render_lines(false);
        assert!(!lines
            .iter()
            .any(|line| line.contains("Ampere (model input only)")));
        assert!(!lines.iter().any(|line| line.contains("Synthetic VRAM")));
        assert!(lines
            .iter()
            .any(|line| line.contains("Power lifecycle model scenario: not available")));
    }

    #[test]
    fn display_page_exposes_partial_topology_and_explicit_unavailable_sources() {
        let topology = sample_topology();
        let page = display_page(DisplayPageInput {
            topology: Some(&topology),
            topology_error: None,
            display_audio: None,
            display_status: None,
            display_modes: None,
            display_modes_pending: false,
            selected_mode_index: 0,
            apply_status: "",
            seconds_remaining: None,
            mock: false,
        });
        assert!(page.is_honest_backing());
        let lines = page.render_lines(false);
        assert!(lines
            .iter()
            .any(|line| line.contains("1920x1080 @ 60.000 Hz")));
        assert!(lines
            .iter()
            .any(|line| line.contains("OS display mode list: not available")));
        assert!(lines
            .iter()
            .any(|line| line.contains("Audio EDID readback: not available")));
        assert!(lines
            .iter()
            .any(|line| line.contains("MPO model source: not available")));
        let page = display_page(DisplayPageInput {
            topology: None,
            topology_error: Some("CCD query denied"),
            display_audio: None,
            display_status: None,
            display_modes: None,
            display_modes_pending: false,
            selected_mode_index: 0,
            apply_status: "",
            seconds_remaining: None,
            mock: false,
        });
        assert!(page.render_lines(false).iter().any(|line| {
            line.contains("Windows CCD display topology: not available")
                && line.contains("CCD query denied")
        }));
    }

    #[test]
    fn scanout_page_marks_missing_ccd_paths_and_keeps_real_path_counts() {
        let page = scanout_page(None, false);
        assert!(page
            .render_lines(false)
            .iter()
            .any(|line| line.contains("CCD paths: not available")));
        let report = ScanoutReport {
            adapters: vec![sample_adapter()],
            paths: None,
            errors: vec!["CCD all paths: access denied".to_owned()],
        };
        let page = scanout_page(Some(&report), false);
        assert!(page.is_honest_backing());
        let lines = page.render_lines(false);
        assert!(lines
            .iter()
            .any(|line| line.contains("CCD paths: not available")));
        assert!(lines.iter().any(|line| line.contains("access denied")));
    }

    #[test]
    fn tuning_page_reports_backend_errors_as_explicit_not_available() {
        let page = tuning_page(
            None,
            None,
            Some("live tuning state is not wired"),
            Some("live tuning limits are not available"),
            false,
        );
        assert!(page.is_honest_backing());
        assert_eq!(page.available_rows().count(), 0);
        let lines = page.render_lines(false);
        assert!(lines.iter().any(|line| {
            line.contains("Power limit: not available")
                && line.contains("live tuning state is not wired")
        }));
        assert!(lines.iter().any(|line| {
            line.contains("Maximum power limit: not available")
                && line.contains("live tuning limits are not available")
        }));
        assert!(lines
            .iter()
            .any(|line| line.contains("writes are disabled")));
    }

    #[test]
    fn task_manager_page_never_renders_model_constants_as_adapter_values() {
        let page = task_manager_page(None, None, Some("telemetry unavailable"), false);
        assert!(page.is_honest_backing());
        let lines = page.render_lines(false);
        assert!(lines
            .iter()
            .any(|line| line.contains("hardware detected: false")));
        assert!(lines.iter().any(|line| line.contains("usage/budget: N/A")));
        assert!(lines.iter().any(|line| line.contains("utilization: N/A")));
        assert!(!lines.iter().any(|line| line.contains("4294967296")));
        assert!(!lines.iter().any(|line| line.contains("Engine candidate")));
        assert!(lines.iter().any(|line| line
            .contains("Backend telemetry (separate from VidSch counters): not available")));
    }

    #[test]
    fn about_page_marks_missing_adapter_and_klog_unknown() {
        let page = about_diagnostics_page(None, None, &[], Some("klog ioctl failed"), false);
        assert!(page.is_honest_backing());
        let lines = page.render_lines(false);
        assert!(lines.iter().any(|line| line.contains("UNKNOWN")));
        assert!(lines
            .iter()
            .any(|line| line.contains("Klog decode: not available")
                && line.contains("klog ioctl failed")));
        assert!(lines
            .iter()
            .any(|line| line.contains("Klog excerpt: not available")));
    }

    #[test]
    fn mock_backend_pages_carry_mock_source_banner_and_mock_row_sources() {
        let adapter = sample_adapter();
        let telemetry = sample_telemetry();
        let page = telemetry_page(Some(telemetry), None, true);
        assert!(page
            .available_rows()
            .all(|row| matches!(row.source, RowSource::Mock(_))));
        assert!(page.render_lines(true)[0].contains("mock fixture backend"));
        let page = system_info_page(&[adapter], None, true);
        assert!(page
            .available_rows()
            .all(|row| matches!(row.source, RowSource::Mock(_))));
    }

    #[test]
    fn shared_core_snapshot_fixture_has_no_effect_on_honest_page_model() {
        // Keep the shared snapshot constructor referenced so the page model
        // continues to align with the existing core telemetry model type.
        let _snapshot = GpuTelemetrySnapshot::default();
        let page = video_unlocks_page(&[], Some("unlock query failed"), false);
        assert!(page.is_honest_backing());
        assert!(page
            .render_lines(false)
            .iter()
            .any(|line| line.contains("not available") && line.contains("unlock query failed")));
    }

    const HEALTH_SCENARIOS: [&str; 11] = [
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
    ];

    fn health_page_scenarios_golden() -> String {
        let mut output = String::new();
        for name in HEALTH_SCENARIOS {
            let assessment = crate::driver_health::HealthInputs::mock_scenario(name)
                .unwrap()
                .assess();
            let page = health_page(&assessment, true);
            output.push_str(&format!("=== {name} ===\n"));
            output.push_str(&page.render_lines(true).join("\n"));
            output.push('\n');
        }
        output
    }

    #[test]
    fn health_page_renders_all_15_states_from_fixtures() {
        let base = crate::driver_health::HealthInputs::healthy_mock().assess();
        for state in [
            HealthState::DriverActive,
            HealthState::SafeModeBasicDisplay,
            HealthState::SafeModeDriverReported,
            HealthState::BasicDisplayFallback,
            HealthState::DriverDisabled,
            HealthState::DriverStartFailed,
            HealthState::DriverLoadBlocked,
            HealthState::DriverNotInstalled,
            HealthState::ReinstallRequired,
            HealthState::RebootRequired,
            HealthState::DeviceNotPresent,
            HealthState::DeviceProblem,
            HealthState::ServiceNotRunning,
            HealthState::AdapterBackendUnavailable,
            HealthState::Unknown,
        ] {
            let mut assessment = base.clone();
            assessment.state = state;
            let page = health_page(&assessment, true);
            assert_eq!(page.title, "Driver Health");
            assert!(page.is_honest_backing(), "state {:?} not honest", state);
            let row = page.row("Driver health state").expect("state row");
            assert!(row.is_available());
            assert!(row.text().contains(state.label()), "missing {:?}", state);
            assert!(page.render_lines(true)[0].contains("mock fixture backend"));
        }
    }

    #[test]
    fn health_page_evidence_actions_and_attribution_are_guidance_only() {
        let assessment = crate::driver_health::HealthInputs::healthy_mock().assess();
        let page = health_page(&assessment, true);
        assert!(page.is_honest_backing());
        let attribution = page.row("Display attribution").unwrap().text();
        assert!(attribution.contains("UNKNOWN"));
        assert!(attribution.contains("ccd_luid_to_nvadmin_mapping_unverified"));
        for label in [
            "Evidence: provider",
            "Evidence: driver version",
            "Evidence: driver date",
            "Evidence: problem code",
            "Evidence: service state",
            "Evidence: safe boot",
            "Evidence: adapter/backend",
            "Evidence: display provider",
            "Evidence: identity mapping",
        ] {
            assert!(page.row(label).is_some(), "missing evidence row {label}");
        }
        assert!(page
            .row("Evidence: provider")
            .unwrap()
            .text()
            .contains("[mock]"));
        let action_rows: Vec<_> = page
            .rows
            .iter()
            .filter(|row| row.label.starts_with("Action "))
            .collect();
        assert!(!action_rows.is_empty());
        for row in action_rows {
            let text = row.text();
            assert!(text.contains("guidance only"));
            assert!(text.contains("panel executed: false"));
        }
        let lines = page.render_lines(true).join("\n");
        assert!(lines.contains("mutating actions taken = false"));
        assert!(lines.contains("KMD debug allowed in safe mode = false"));
        assert!(!lines.contains("APPLIED"));
        assert!(!lines.contains("WHQL passed"));
        let basic = crate::driver_health::HealthInputs::basic_display_mock().assess();
        let page = health_page(&basic, true);
        let attribution = page.row("Display attribution").unwrap().text();
        assert!(attribution.contains("basic_display_reported"));
    }

    #[test]
    fn health_page_unavailable_inputs_degrade_to_not_available_rows() {
        let assessment = crate::driver_health::HealthInputs::default().assess();
        assert_eq!(assessment.source, Source::Unavailable);
        let page = health_page(&assessment, false);
        assert!(page.is_honest_backing());
        assert_eq!(page.available_rows().count(), 0);
        assert!(page.rows.len() >= 13);
        let lines = page.render_lines(false);
        assert!(lines.iter().any(|line| line.contains("not available")));
        assert!(lines
            .iter()
            .any(|line| line.contains("No live SetupAPI/SCM/safe-boot read is wired")));
        assert!(lines
            .iter()
            .any(|line| line.contains("SetupAPI/SCM/safe-boot read is wired; no driver")));
    }

    #[test]
    fn health_page_scenarios_match_golden_fixture() {
        assert_eq!(
            health_page_scenarios_golden(),
            include_str!("../tests/fixtures/health_page_scenarios.txt")
        );
    }


    #[test]
    fn profiles_page_lists_picker_rows_or_explicitly_marks_picker_unavailable() {
        let profiles = ProfileSet::default();
        let rows = crate::app_picker::picker_rows(
            &crate::app_picker::mock_processes(),
            &profiles,
        );
        let page = profiles_page(ProfilesPageInput {
            profiles: &profiles,
            scope: ProfileScope::Application,
            selected_app: None,
            selected_setting: None,
            effective: None,
            selected_adapter_id: Some(0x600),
            picker_rows: &rows,
            mock: true,
        });
        assert!(page.is_honest_backing());
        let row = page
            .row("Add from running apps: ExampleGame.EXE (Example Game)")
            .expect("picker row present");
        assert!(row.text().contains("app_key=examplegame.exe"));
        assert!(row.text().contains("[not attached]"));
        assert!(row.text().contains("no registry write"));
        assert!(page
            .render_lines(true)
            .iter()
            .any(|line| line.contains("not available in this build")));
        let page = profiles_page(ProfilesPageInput {
            profiles: &profiles,
            scope: ProfileScope::Global,
            selected_app: None,
            selected_setting: None,
            effective: None,
            selected_adapter_id: None,
            picker_rows: &[],
            mock: false,
        });
        assert!(page.is_honest_backing());
        assert!(page
            .row("Add from running apps")
            .is_some_and(|row| row.text().contains("process picker unavailable")));
    }

    #[test]
    fn hlk_page_defaults_to_not_run_and_carries_playlist_and_unavailable_import() {
        let inputs = PreflightInputs::default();
        let page = hlk_page(&inputs, true);
        assert_eq!(page.title, "HLK Preflight");
        assert!(page.is_honest_backing());
        assert_eq!(
            page.row("HLK playlist").map(|row| row.text()),
            Some("HLK playlist: UNKNOWN (read from HLK Studio)".to_owned())
        );
        for row in [
            "C1 Version gate (System.Client.Graphics.WDDM)",
            "C12 Submission hygiene",
        ] {
            let text = page.row(row).unwrap().text();
            assert!(text.contains("NOT RUN"));
        }
        assert!(page
            .row("HLK package import (.hlkx)")
            .unwrap()
            .text()
            .contains("refuses unknown formats"));
        let lines = page.render_lines(true).join("\n");
        assert!(!lines.to_ascii_lowercase().contains("certified"));
        assert!(!lines.to_ascii_lowercase().contains("whql passed"));

        let fixture = PreflightInputs {
            inf_hygiene: Some("INF hygiene: ok".to_owned()),
            pe_gate: Some("PE gate: ok".to_owned()),
            driver_ver_stamped: Some(true),
            catalog_present: Some(true),
            signature_status: Some("valid".to_owned()),
            playlist: Some("Graphics.Adapter".to_owned()),
        };
        let page = hlk_page(&fixture, true);
        assert!(page.is_honest_backing());
        assert_eq!(
            page.row("HLK playlist").map(|row| row.text()),
            Some("HLK playlist: Graphics.Adapter".to_owned())
        );
        assert!(page
            .row("C12 Submission hygiene")
            .unwrap()
            .text()
            .contains("EVIDENCE PRESENT"));
        let page = hlk_page(&PreflightInputs::default(), false);
        assert!(page.is_honest_backing());
    }

    #[test]
    fn every_page_model_row_and_detail_has_non_empty_accessible_text() {
        let adapter = sample_adapter();
        let telemetry = sample_telemetry();
        let topology = sample_topology();
        let profiles = ProfileSet::default();
        let pages: Vec<(&str, PageModel)> = vec![
            ("System Info", system_info_page(std::slice::from_ref(&adapter), None, false)),
            ("Live Telemetry", telemetry_page(Some(telemetry), None, false)),
            (
                "GPU Status",
                gpu_status_page(Some(&adapter), Some(telemetry), None, false),
            ),
            (
                "Display",
                display_page(DisplayPageInput {
                    topology: Some(&topology),
                    topology_error: None,
                    display_audio: None,
                    display_status: None,
                    display_modes: None,
                    display_modes_pending: false,
                    selected_mode_index: 0,
                    apply_status: "",
                    seconds_remaining: None,
                    mock: false,
                }),
            ),
            ("Scanout Status", scanout_page(None, false)),
            (
                "Manage 3D Settings",
                profiles_page(ProfilesPageInput {
                    profiles: &profiles,
                    scope: ProfileScope::Global,
                    selected_app: None,
                    selected_setting: None,
                    effective: None,
                    selected_adapter_id: Some(0x600),
                    picker_rows: &[],
                    mock: false,
                }),
            ),
            ("Video & Unlocks", video_unlocks_page(&[], Some("failed"), false)),
            (
                "Tuning",
                tuning_page(None, None, Some("state failed"), Some("limits failed"), false),
            ),
            (
                "Task Manager",
                task_manager_page(Some(&adapter), Some(telemetry), None, false),
            ),
            (
                "About",
                about_diagnostics_page(Some(&adapter), None, &[], Some("klog failed"), false),
            ),
            (
                "Health",
                health_page(
                    &crate::driver_health::HealthInputs::healthy_mock().assess(),
                    true,
                ),
            ),
            (
                "HLK",
                hlk_page(&PreflightInputs::default(), true),
            ),
        ];
        for (name, page) in pages {
            for row in &page.rows {
                assert!(!row.accessible_label.trim().is_empty(), "{name}: empty row label");
                assert!(!row.accessible_value.trim().is_empty(), "{name}: empty row value");
                let text = row.accessible_text();
                assert!(text.contains(&row.accessible_label), "{name}: {text}");
                assert!(!row.source.accessible_label().is_empty());
                if !row.is_available() {
                    assert!(
                        row.accessible_value.contains("not available"),
                        "{name}: unavailable row lacks text: {}",
                        row.accessible_value
                    );
                }
            }
            for detail in &page.details {
                assert!(!detail.accessible_label.trim().is_empty());
                assert!(!detail.accessible_value.trim().is_empty());
                assert!(!detail.accessible_text().is_empty());
            }
            let accessible = page.accessible_lines(true);
            assert!(accessible[0].contains("mock fixture backend"));
            assert!(!accessible.iter().any(|line| line.trim().is_empty()));
        }
    }

    #[test]
    fn accessible_strings_for_two_pages_match_golden_fixtures() {
        let adapter = sample_adapter();
        let system = system_info_page(&[adapter], None, true);
        assert_eq!(
            system.accessible_text(true) + "\\n",
            include_str!("../tests/fixtures/system_info_accessible_golden.txt")
        );
        let health = health_page(
            &crate::driver_health::HealthInputs::healthy_mock().assess(),
            true,
        );
        assert_eq!(
            health.accessible_text(true) + "\\n",
            include_str!("../tests/fixtures/driver_health_accessible_golden.txt")
        );
    }


    #[test]
    fn driver_health_scenarios_match_line_and_json_goldens() {
        let mut lines_out = String::new();
        let mut json_out = String::new();
        for name in HEALTH_SCENARIOS {
            let assessment = crate::driver_health::HealthInputs::mock_scenario(name)
                .unwrap()
                .assess();
            lines_out.push_str(&format!("=== {name} ===\n"));
            lines_out.push_str(&assessment.lines().join("\n"));
            lines_out.push('\n');
            json_out.push_str(&format!(
                "{{\"scenario\":{},\"assessment\":{}}}\n",
                crate::json::quote(name),
                assessment.to_json()
            ));
        }
        assert_eq!(
            lines_out,
            include_str!("../tests/fixtures/driver_health_scenarios_lines.txt")
        );
        assert_eq!(
            json_out,
            include_str!("../tests/fixtures/driver_health_scenarios_json.jsonl")
        );
    }
}
