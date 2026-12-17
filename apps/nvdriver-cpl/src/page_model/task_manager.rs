//! Task Manager (WDDM) page. The current backend exposes no live
//! VidMm/VidSch accounting query, so those rows are explicit
//! `not available`; backend telemetry stays separate from them.

use super::{push_optional, source, PageModel, QuerySource, RowSource, ViewRow};
use crate::backend::{AdapterInfo, Telemetry};

/// Selected-adapter row (identity only; no runtime counters).
fn push_selected_adapter_row(page: &mut PageModel, adapter: Option<&AdapterInfo>, mock: bool) {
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
}

/// Segment/perfdata/node/process rows: no live VidMm/VidSch query
/// exists in this backend, so each is explicit `not available`.
fn push_unbacked_runtime_rows(page: &mut PageModel) {
    for (label, why, reason) in [
        (
            "WDDM runtime query backing",
            "no live VidMm/VidSch accounting query in the CPL backend",
            "hardware detected: false; no live segment/node/runtime query is exposed by the current backend",
        ),
        (
            "Dedicated segment capacity",
            "no live KMD segment descriptor query in this backend",
            "usage/budget: N/A; no live segment usage or budget query",
        ),
        (
            "Invisible VRAM segment capacity",
            "no live KMD segment descriptor query in this backend",
            "usage/budget: N/A; no live segment usage or budget query",
        ),
        (
            "Shared segment capacity",
            "no live KMD segment descriptor query in this backend",
            "usage/budget: N/A; no live segment usage or budget query",
        ),
        (
            "DXGK_ADAPTER_PERFDATA",
            "no live measured perfdata query in this backend",
            "MemoryFrequency=N/A, MaxMemoryFrequency=N/A, MemoryBandwidth=N/A, PCIEBandwidth=N/A, FanRPM=N/A, Power=N/A, Temperature=N/A, PowerStateOverride=N/A",
        ),
        (
            "WDDM node metadata / per-engine utilization",
            "no live GetNodeMetadata or VidSch scheduler query in this backend",
            "utilization: N/A until real submissions complete",
        ),
    ] {
        page.rows.push(ViewRow::not_available(
            label,
            RowSource::NoLiveQuery(why),
            reason.to_owned(),
        ));
    }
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
}

/// Backend telemetry rows, kept separate from VidSch counters.
fn push_backend_telemetry_rows(
    page: &mut PageModel,
    telemetry: Option<Telemetry>,
    telemetry_error: Option<&str>,
    mock: bool,
) {
    let Some(telemetry) = telemetry else {
        page.rows.push(ViewRow::not_available(
            "Backend telemetry (separate from VidSch counters)",
            source(mock, QuerySource::KmdNvmlTelemetry),
            telemetry_error.unwrap_or("live backend telemetry query returned no snapshot"),
        ));
        return;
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
        page,
        "Backend temperature",
        telemetry.temp_c.map(|value| format!("{value} C")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    push_optional(
        page,
        "Backend power draw",
        telemetry.power_mw.map(|value| format!("{value} mW")),
        QuerySource::KmdNvmlTelemetry,
        mock,
        missing,
    );
    push_optional(
        page,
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
}

pub fn task_manager_page(
    adapter: Option<&AdapterInfo>,
    telemetry: Option<Telemetry>,
    telemetry_error: Option<&str>,
    mock: bool,
) -> PageModel {
    let mut page = PageModel::new("Task Manager (WDDM)");
    push_selected_adapter_row(&mut page, adapter, mock);
    push_unbacked_runtime_rows(&mut page);
    push_backend_telemetry_rows(&mut page, telemetry, telemetry_error, mock);
    page
}

fn optional_percent(value: Option<u32>) -> String {
    value.map_or_else(
        || "unavailable (not available)".to_owned(),
        |v| v.to_string(),
    )
}
