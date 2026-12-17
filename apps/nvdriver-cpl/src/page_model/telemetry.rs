//! Live Telemetry and GPU Status pages, backed by the existing
//! `Telemetry`/`AdapterInfo` read-only query models. Missing fields
//! render as explicit `not available` rows (never model constants).

use super::{
    push_optional, push_unbacked_unavailable, source, PageModel, QuerySource, RowSource, ViewRow,
};
use crate::backend::{AdapterInfo, Telemetry};

/// Every telemetry field as explicit `not available` when the live
/// query returned no snapshot.
fn push_telemetry_unavailable_rows(page: &mut PageModel, error: Option<&str>, mock: bool) {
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
}

/// Snapshot rows for Live Telemetry; absent fields in a returned
/// snapshot still render as `not available` with the same reason.
fn push_telemetry_snapshot_rows(page: &mut PageModel, telemetry: Telemetry, mock: bool) {
    let missing = "live telemetry snapshot did not carry this field";
    for (label, value, suffix) in [
        ("Temperature", telemetry.temp_c, " C"),
        ("Power draw", telemetry.power_mw, " mW"),
        ("Power limit", telemetry.power_limit_mw, " mW"),
        ("Fan", telemetry.fan_pct, "%"),
        ("SM clock", telemetry.sm_clock_mhz, " MHz"),
        ("Memory clock", telemetry.mem_clock_mhz, " MHz"),
        ("VRAM used", telemetry.vram_used_mb, " MiB"),
        ("VRAM total", telemetry.vram_total_mb, " MiB"),
        ("P-state", telemetry.pstate, ""),
    ] {
        push_optional(
            page,
            label,
            value.map(|value| format!("{value}{suffix}")),
            QuerySource::KmdNvmlTelemetry,
            mock,
            missing,
        );
    }
    for (label, value) in [
        ("GPU utilization", telemetry.gpu_util_pct),
        ("Memory utilization", telemetry.mem_util_pct),
        ("Encoder utilization", telemetry.enc_util_pct),
        ("Decoder utilization", telemetry.dec_util_pct),
    ] {
        push_optional(
            page,
            label,
            value.map(|value| format!("{value}%")),
            QuerySource::KmdNvmlUtilization,
            mock,
            missing,
        );
    }
    push_optional(
        page,
        "NVENC reported session limit",
        telemetry.nvenc_sessions_max.map(|value| value.to_string()),
        QuerySource::KmdNvencCaps,
        mock,
        missing,
    );
}

pub fn telemetry_page(telemetry: Option<Telemetry>, error: Option<&str>, mock: bool) -> PageModel {
    let mut page = PageModel::new("Live Telemetry");
    let Some(telemetry) = telemetry else {
        push_telemetry_unavailable_rows(&mut page, error, mock);
        return page;
    };
    push_telemetry_snapshot_rows(&mut page, telemetry, mock);
    page
}

/// Adapter identity rows for GPU Status, or explicit
/// `not available` rows when no adapter was enumerated.
fn push_gpu_identity(page: &mut PageModel, adapter: Option<&AdapterInfo>, mock: bool) {
    let Some(adapter) = adapter else {
        for (label, query) in [
            ("GPU", QuerySource::NvAdminEnumAdapters),
            ("Driver version", QuerySource::KmdAdapterInfo),
            ("Physical location", QuerySource::KmdPciLocation),
        ] {
            page.rows.push(ViewRow::not_available(
                label,
                source(mock, query),
                "no NvAdmin adapter selected or enumerated",
            ));
        }
        return;
    };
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
        page,
        "Backend power state (raw)",
        adapter.power_state.map(|value| value.to_string()),
        QuerySource::KmdNvmlPowerState,
        mock,
        "read-only power-state query returned no value",
    );
    push_optional(
        page,
        "Physical location",
        adapter
            .pci_location
            .map(|pci| format!("{:04x}:{:02x}:{:02x}", pci.domain, pci.bus, pci.device)),
        QuerySource::KmdPciLocation,
        mock,
        "read-only PCI location query returned no value",
    );
}

/// Lifecycle rows: the backend has no live lifecycle query, so both
/// rows are explicit `not available` (offline model stays CLI-only).
fn push_gpu_lifecycle_unavailable(page: &mut PageModel) {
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
}

/// Scalar sensor rows plus per-domain utilization rows.
fn push_gpu_sensor_rows(
    page: &mut PageModel,
    telemetry: Option<Telemetry>,
    telemetry_error: Option<&str>,
    mock: bool,
) {
    let missing_reason = telemetry_error.unwrap_or("live KMD telemetry query returned no snapshot");
    for (label, value, suffix) in [
        (
            "Temperature",
            telemetry.and_then(|value| value.temp_c),
            " C",
        ),
        (
            "Power draw",
            telemetry.and_then(|value| value.power_mw),
            " mW",
        ),
        (
            "Power limit",
            telemetry.and_then(|value| value.power_limit_mw),
            " mW",
        ),
        ("Fan", telemetry.and_then(|value| value.fan_pct), "%"),
        (
            "Graphics clock",
            telemetry.and_then(|value| value.sm_clock_mhz),
            " MHz",
        ),
        (
            "Memory clock",
            telemetry.and_then(|value| value.mem_clock_mhz),
            " MHz",
        ),
    ] {
        push_optional(
            page,
            label,
            value.map(|value| format!("{value}{suffix}")),
            QuerySource::KmdNvmlTelemetry,
            mock,
            missing_reason,
        );
    }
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
            page,
            label,
            value.map(|value| format!("{value}%")),
            QuerySource::KmdNvmlUtilization,
            mock,
            missing_reason,
        );
    }
}

/// PCIe link, dedicated/shared memory, ECC, and policy-mask rows.
/// Shared-memory, per-engine, and throttle rows have no live query.
fn push_gpu_link_memory_rows(
    page: &mut PageModel,
    telemetry: Option<Telemetry>,
    telemetry_error: Option<&str>,
    mock: bool,
) {
    let missing_reason = telemetry_error.unwrap_or("live KMD telemetry query returned no snapshot");
    let missing = "live KMD telemetry snapshot did not carry this field";
    push_optional(
        page,
        "PCIe link speed code",
        telemetry
            .and_then(|value| value.pcie_gen)
            .map(|value| value.to_string()),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    push_optional(
        page,
        "PCIe link width lanes",
        telemetry
            .and_then(|value| value.pcie_width)
            .map(|value| format!("x{value}")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    push_optional(
        page,
        "Dedicated VRAM used",
        telemetry
            .and_then(|value| value.vram_used_mb)
            .map(|value| format!("{value} MiB")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing_reason,
    );
    push_optional(
        page,
        "Dedicated VRAM total",
        telemetry
            .and_then(|value| value.vram_total_mb)
            .map(|value| format!("{value} MiB")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing_reason,
    );
    push_unbacked_unavailable(
        page,
        "Shared memory used",
        "backend has no shared-memory usage query; VidMm/D3DKMT accounting is required",
    );
    push_unbacked_unavailable(
        page,
        "Per-engine utilization",
        "no VidSch scheduler runtime accounting query in the backend",
    );
    push_optional(
        page,
        "ECC error count",
        telemetry
            .and_then(|value| value.ecc_errors)
            .map(|value| value.to_string()),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing_reason,
    );
    push_unbacked_unavailable(
        page,
        "NVML policy throttle mask",
        "adapter architecture is not returned by the current query model; policy model applies only to CLI offline diagnostics",
    );
}

pub fn gpu_status_page(
    adapter: Option<&AdapterInfo>,
    telemetry: Option<Telemetry>,
    telemetry_error: Option<&str>,
    mock: bool,
) -> PageModel {
    let mut page = PageModel::new("GPU Status");
    push_gpu_identity(&mut page, adapter, mock);
    push_gpu_lifecycle_unavailable(&mut page);
    push_gpu_sensor_rows(&mut page, telemetry, telemetry_error, mock);
    push_gpu_link_memory_rows(&mut page, telemetry, telemetry_error, mock);
    page.notices.push(
        "Offline model diagnostics are not adapter data; use CLI commands policy/video/memory/bar-init for model-only output."
            .to_owned(),
    );
    page
}
