//! Display and Scanout Status pages, backed by read-only Windows CCD
//! topology/path queries and the OS display-mode catalog.

use super::{push_unbacked_unavailable, source, PageModel, QuerySource, RowSource, ViewRow};
use crate::diagnostics::{DisplayStatusReport, ScanoutReport};
use crate::display::{format_audio_summary, format_mode, DisplayAudioSummary, DisplayTopology};
use crate::display_modes::{DisplayModeCatalog, DisplayModeRecord};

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

/// CCD topology rows, one per reported source/target path.
fn push_topology_rows(page: &mut PageModel, input: &DisplayPageInput<'_>) {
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
}

/// OS-reported mode catalog rows (read-only; never synthesized).
fn push_mode_catalog_rows(page: &mut PageModel, input: &DisplayPageInput<'_>) {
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
}

/// Mode-apply countdown/status notices plus the unbacked MPO row.
fn push_display_notices(page: &mut PageModel, input: &DisplayPageInput<'_>) {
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
}

/// EDID audio summary details, or an explicit unavailable row.
fn push_audio_row(page: &mut PageModel, input: &DisplayPageInput<'_>) {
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
}

/// Collected CCD/klog display-status details, or unavailable.
fn push_status_row(page: &mut PageModel, input: &DisplayPageInput<'_>) {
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
}

pub fn display_page(input: DisplayPageInput<'_>) -> PageModel {
    let mut page = PageModel::new("Display / Color / HDR / VRR");
    push_topology_rows(&mut page, &input);
    push_mode_catalog_rows(&mut page, &input);
    push_display_notices(&mut page, &input);
    push_audio_row(&mut page, &input);
    push_status_row(&mut page, &input);
    page
}

/// Adapter rows for a collected scanout snapshot.
fn push_scanout_adapter_rows(page: &mut PageModel, scanout: &ScanoutReport, mock: bool) {
    if scanout.adapters.is_empty() {
        page.rows.push(ViewRow::not_available(
            "NvAdmin adapters",
            source(mock, QuerySource::NvAdminEnumAdapters),
            "No NvAdmin adapters reported",
        ));
        return;
    }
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

/// CCD all-paths detail lines with real active/inactive counts.
fn push_scanout_path_rows(page: &mut PageModel, scanout: &ScanoutReport, mock: bool) {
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
    push_scanout_adapter_rows(&mut page, scanout, mock);
    push_scanout_path_rows(&mut page, scanout, mock);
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
