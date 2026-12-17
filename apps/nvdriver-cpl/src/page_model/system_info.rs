//! System Info page: one row per field of the existing read-only
//! `AdapterInfo` query model (see `super::QuerySource` provenance).

use super::{push_optional, source, PageModel, QuerySource, ViewRow};
use crate::backend::AdapterInfo;

/// Adapter name/id/branch plus driver-version rows.
fn push_adapter_identity_rows(page: &mut PageModel, adapter: &AdapterInfo, mock: bool) {
    page.rows.push(ViewRow::available(
        "Adapter",
        format!(
            "{} (adapter {:#x}, branch {})",
            adapter.name, adapter.adapter_id, adapter.branch
        ),
        source(mock, QuerySource::KmdAdapterInfo),
    ));
    push_optional(
        page,
        "Driver version",
        Some(adapter.driver_version.to_string()),
        QuerySource::KmdAdapterInfo,
        mock,
        "read-only adapter query returned no driver version",
    );
}

/// VRAM total/free rows from the VRAM memory-info query.
fn push_adapter_memory_rows(page: &mut PageModel, adapter: &AdapterInfo, mock: bool) {
    push_optional(
        page,
        "VRAM total",
        adapter.vram_total_mb.map(|value| format!("{value} MiB")),
        QuerySource::KmdVramMemoryInfo,
        mock,
        "read-only VRAM query returned no total",
    );
    push_optional(
        page,
        "VRAM free",
        adapter.vram_free_mb.map(|value| format!("{value} MiB")),
        QuerySource::KmdVramMemoryInfo,
        mock,
        "read-only VRAM query returned no free value",
    );
    push_optional(
        page,
        "PCI",
        adapter
            .pci_location
            .map(|pci| format!("{:04x}:{:02x}:{:02x}", pci.domain, pci.bus, pci.device)),
        QuerySource::KmdPciLocation,
        mock,
        "read-only PCI location query returned no value",
    );
}

/// Raw REBAR/TCC/power-state rows, each from its own read-only query.
fn push_adapter_state_rows(page: &mut PageModel, adapter: &AdapterInfo, mock: bool) {
    push_optional(
        page,
        "REBAR raw state",
        adapter.rebar_state.map(|value| value.to_string()),
        QuerySource::KmdRebarState,
        mock,
        "read-only REBAR query returned no value",
    );
    push_optional(
        page,
        "TCC raw state",
        adapter.tcc_mode_state.map(|value| value.to_string()),
        QuerySource::KmdTccMode,
        mock,
        "read-only TCC query returned no value",
    );
    push_optional(
        page,
        "Power state",
        adapter.power_state.map(|value| value.to_string()),
        QuerySource::KmdNvmlPowerState,
        mock,
        "read-only power-state query returned no value",
    );
}

/// Capability rows: NVENC limit, feature/WDDM masks, CUDA API, P2P,
/// and the reported CUDA UVA range.
fn push_adapter_capability_rows(page: &mut PageModel, adapter: &AdapterInfo, mock: bool) {
    push_optional(
        page,
        "NVENC queried session limit",
        adapter.nvenc_sessions_max.map(|value| value.to_string()),
        QuerySource::KmdNvencCaps,
        mock,
        "read-only NVENC caps query returned no value",
    );
    push_optional(
        page,
        "Feature mask",
        adapter.feature_mask.map(|value| value.to_string()),
        QuerySource::KmdFeatureMask,
        mock,
        "read-only feature-mask query returned no value",
    );
    push_optional(
        page,
        "WDDM caps",
        adapter.wddm_caps_mask.map(|value| value.to_string()),
        QuerySource::KmdWddmCaps,
        mock,
        "read-only WDDM caps query returned no value",
    );
    push_optional(
        page,
        "CUDA API",
        adapter.cuda_api_version.map(|value| value.to_string()),
        QuerySource::KmdCudaApiVersion,
        mock,
        "read-only CUDA API query returned no value",
    );
    push_optional(
        page,
        "P2P caps",
        adapter.p2p_caps_mask.map(|value| value.to_string()),
        QuerySource::KmdCudaP2pCaps,
        mock,
        "read-only P2P caps query returned no value",
    );
    push_optional(
        page,
        "CUDA UVA range (reported)",
        adapter
            .cuda_uva_range
            .map(|range| format!("{:#018x} to {:#018x}", range.va_start, range.va_end)),
        QuerySource::KmdCudaUvaRange,
        mock,
        "read-only CUDA UVA query returned no valid range",
    );
}

/// All rows for one enumerated adapter, in display order.
fn push_adapter_rows(page: &mut PageModel, adapter: &AdapterInfo, mock: bool) {
    push_adapter_identity_rows(page, adapter, mock);
    push_adapter_memory_rows(page, adapter, mock);
    push_adapter_state_rows(page, adapter, mock);
    push_adapter_capability_rows(page, adapter, mock);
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
        push_adapter_rows(&mut page, adapter, mock);
    }
    page
}
