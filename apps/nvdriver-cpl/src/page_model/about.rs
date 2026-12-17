//! About & Diagnostics page: selected adapter identity plus the
//! read-only klog decode/excerpt from the existing query model.

use super::{push_optional, source, PageModel, QuerySource, ViewRow};
use crate::backend::AdapterInfo;

/// Adapter identity rows, or `UNKNOWN` rows on Basic Display.
fn push_about_adapter_rows(page: &mut PageModel, adapter: Option<&AdapterInfo>, mock: bool) {
    let Some(adapter) = adapter else {
        for (label, query, reason) in [
            (
                "Adapter",
                QuerySource::NvAdminEnumAdapters,
                "UNKNOWN / Basic Display only",
            ),
            (
                "Driver branch / version",
                QuerySource::KmdAdapterInfo,
                "UNKNOWN",
            ),
            ("PCI location", QuerySource::KmdPciLocation, "UNKNOWN"),
        ] {
            page.rows
                .push(ViewRow::not_available(label, source(mock, query), reason));
        }
        return;
    };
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
        page,
        "PCI location",
        adapter
            .pci_location
            .map(|pci| format!("{:04x}:{:02x}:{:02x}", pci.domain, pci.bus, pci.device)),
        QuerySource::KmdPciLocation,
        mock,
        "UNKNOWN",
    );
}

/// Hardware-vblank counter for display `0x800` from a klog report.
fn display_800_vblank(report: &nv_win_core::gpu::vm_evidence::VmEvidenceReport) -> String {
    report
        .heads
        .iter()
        .find(|head| head.display_id == Some(0x800))
        .and_then(|head| head.vblank_counter)
        .map_or_else(|| "UNKNOWN".to_owned(), |value| value.to_string())
}

/// Klog decode/gate rows, or an explicit unavailable row.
fn push_klog_evidence_row(
    page: &mut PageModel,
    evidence: Option<&nv_win_core::gpu::vm_evidence::VmEvidenceReport>,
    klog_error: Option<&str>,
    mock: bool,
) {
    let Some(report) = evidence else {
        page.rows.push(ViewRow::not_available(
            "Klog decode",
            source(mock, QuerySource::KmdKlogRing),
            klog_error.unwrap_or("UNKNOWN (read-only klog query unavailable)"),
        ));
        return;
    };
    page.rows.push(ViewRow::available(
        "Klog decode",
        format!(
            "{} parsed / {} malformed; ring saturated: {}",
            report.parsed_records, report.malformed_records, report.ring_saturated
        ),
        source(mock, QuerySource::KmdKlogRing),
    ));
    let vblank = display_800_vblank(report);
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

/// Retained klog excerpt lines, or an explicit unavailable row.
fn push_klog_excerpt_rows(page: &mut PageModel, excerpt: &[String], mock: bool) {
    if excerpt.is_empty() {
        page.rows.push(ViewRow::not_available(
            "Klog excerpt",
            source(mock, QuerySource::KmdKlogRing),
            "no klog bytes returned",
        ));
        return;
    }
    for line in excerpt {
        page.push_detail(
            format!("klog: {line}"),
            source(mock, QuerySource::KmdKlogRing),
        );
    }
}

pub fn about_diagnostics_page(
    adapter: Option<&AdapterInfo>,
    evidence: Option<&nv_win_core::gpu::vm_evidence::VmEvidenceReport>,
    excerpt: &[String],
    klog_error: Option<&str>,
    mock: bool,
) -> PageModel {
    let mut page = PageModel::new("About & Diagnostics");
    push_about_adapter_rows(&mut page, adapter, mock);
    push_klog_evidence_row(&mut page, evidence, klog_error, mock);
    push_klog_excerpt_rows(&mut page, excerpt, mock);
    page.notices.push(
        "Use Export Diagnostics to write the current read-only snapshot and retained klog excerpt."
            .to_owned(),
    );
    page
}
