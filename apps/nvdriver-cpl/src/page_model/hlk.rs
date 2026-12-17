//! HLK preflight checklist page view-model over injected inputs.

use super::{source, PageModel, QuerySource, ViewRow};
use crate::hlk_preflight::{playlist_label, preflight_rows, readiness_summary, PreflightInputs};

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

#[cfg(test)]
#[path = "hlk_tests.rs"]
mod tests;
