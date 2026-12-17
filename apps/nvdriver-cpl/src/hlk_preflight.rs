//! HLK/WHQL preflight checklist model (read-only).
//!
//! Public category list follows the HLK/WHCP checklist C1–C12 in
//! `docs/HLK_AND_INSTALL_LIFECYCLE_SPEC.md` §1.2. This module only turns
//! injected local hygiene/import results into checklist rows; it never
//! runs HLK, parses an unverified `.hlkx` schema, or certifies anything.
//! A row can reach `EvidencePresent` from an imported local tool result at
//! most; `PASS` is deliberately not part of the state enum and requires
//! rig-produced HLK evidence with its own date/source.

use crate::backend::BackendError;

/// Checklist row state. Local imports can never produce a pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreflightState {
    NotRun,
    Unknown,
    EvidencePresent,
    Failed,
}

impl PreflightState {
    pub const fn label(self) -> &'static str {
        match self {
            PreflightState::NotRun => "NOT RUN",
            PreflightState::Unknown => "UNKNOWN",
            PreflightState::EvidencePresent => "EVIDENCE PRESENT",
            PreflightState::Failed => "FAILED",
        }
    }

    pub const fn json_label(self) -> &'static str {
        match self {
            PreflightState::NotRun => "not_run",
            PreflightState::Unknown => "unknown",
            PreflightState::EvidencePresent => "evidence_present",
            PreflightState::Failed => "failed",
        }
    }
}

/// Injected inputs for the preflight checklist. Missing fields stay
/// `None` rather than being guessed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreflightInputs {
    pub inf_hygiene: Option<String>,
    pub pe_gate: Option<String>,
    pub driver_ver_stamped: Option<bool>,
    pub catalog_present: Option<bool>,
    pub signature_status: Option<String>,
    pub playlist: Option<String>,
}

/// One checklist category row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreflightRow {
    pub category: &'static str,
    pub state: PreflightState,
    pub evidence_label: String,
}

pub const CATEGORIES: [&str; 12] = [
    "C1 Version gate (System.Client.Graphics.WDDM)",
    "C2 AdapterBase (Device.Graphics.AdapterBase)",
    "C3 Display base + EDID/monitor",
    "C4 VidPn modeset / PnpStopStartSupport",
    "C5 Present/flip/vsync",
    "C6 AdapterRender / D3D",
    "C7 VidMm paging",
    "C8 Scheduler/TDR/preemption",
    "C9 HW queues / monitored fences",
    "C10 Power / surprise removal / reliability",
    "C11 Protected media / DXVA",
    "C12 Submission hygiene",
];

fn classify_import_text(label: &str, text: Option<&str>) -> (PreflightState, String) {
    let Some(text) = text else {
        return (
            PreflightState::NotRun,
            format!("{label}: no import supplied"),
        );
    };
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return (PreflightState::Unknown, format!("{label}: empty import"));
    }
    let lower = trimmed.to_ascii_lowercase();
    if [
        "fail",
        "invalid",
        "untrusted",
        "revoked",
        "not signed",
        "mismatch",
    ]
    .iter()
    .any(|marker| lower.contains(marker))
    {
        return (
            PreflightState::Failed,
            format!("{label} (imported): {trimmed}"),
        );
    }
    if lower.contains("unknown") {
        return (
            PreflightState::Unknown,
            format!("{label} (imported): {trimmed}"),
        );
    }
    (
        PreflightState::EvidencePresent,
        format!("{label} (imported): {trimmed}"),
    )
}

fn combine_states(states: &[PreflightState]) -> PreflightState {
    if states.contains(&PreflightState::Failed) {
        PreflightState::Failed
    } else if states.contains(&PreflightState::Unknown) {
        PreflightState::Unknown
    } else if states.contains(&PreflightState::EvidencePresent) {
        PreflightState::EvidencePresent
    } else {
        PreflightState::NotRun
    }
}

/// Build the 12 fixed checklist rows from injected inputs.
pub fn preflight_rows(inputs: &PreflightInputs) -> Vec<PreflightRow> {
    let mut rows = Vec::with_capacity(CATEGORIES.len());
    let (c1_state, c1_evidence) = match inputs.driver_ver_stamped {
        Some(true) => (
            PreflightState::EvidencePresent,
            "DriverVer stamping status imported: stamped (local hygiene only)".to_owned(),
        ),
        Some(false) => (
            PreflightState::Failed,
            "DriverVer stamping status imported: not stamped".to_owned(),
        ),
        None => (
            PreflightState::NotRun,
            "no DriverVer stamping status import supplied".to_owned(),
        ),
    };
    rows.push(PreflightRow {
        category: CATEGORIES[0],
        state: c1_state,
        evidence_label: c1_evidence,
    });
    for category in &CATEGORIES[1..11] {
        rows.push(PreflightRow {
            category,
            state: PreflightState::NotRun,
            evidence_label: "rig HLK evidence not supplied (HLK not run by CPL)".to_owned(),
        });
    }
    let (mut hygiene_state, hygiene_label) =
        classify_import_text("INF hygiene", inputs.inf_hygiene.as_deref());
    let (pe_state, pe_label) = classify_import_text("PE gate", inputs.pe_gate.as_deref());
    let (signature_state, signature_label) =
        classify_import_text("signature status", inputs.signature_status.as_deref());
    let mut states = vec![hygiene_state, pe_state, signature_state];
    let mut labels = vec![hygiene_label, pe_label, signature_label];
    match inputs.catalog_present {
        Some(true) => {
            states.push(PreflightState::EvidencePresent);
            labels.push("catalog present: imported true".to_owned());
        }
        Some(false) => {
            states.push(PreflightState::Failed);
            labels.push("catalog present: imported false".to_owned());
        }
        None => labels.push("catalog present: no import supplied".to_owned()),
    }
    hygiene_state = combine_states(&states);
    rows.push(PreflightRow {
        category: CATEGORIES[11],
        state: hygiene_state,
        evidence_label: labels.join("; "),
    });
    rows
}

/// Count summary. Never emits certification or WHQL-pass wording; a
/// release claim still requires rig HLK evidence outside CPL.
pub fn readiness_summary(rows: &[PreflightRow]) -> String {
    let count = |state: PreflightState| rows.iter().filter(|row| row.state == state).count();
    format!(
        "HLK preflight: {} evidence-present, {} not run, {} unknown, {} failed; rig HLK execution and release claims remain outside CPL",
        count(PreflightState::EvidencePresent),
        count(PreflightState::NotRun),
        count(PreflightState::Unknown),
        count(PreflightState::Failed)
    )
}

/// Playlist defaults to UNKNOWN until a rig supplies the HLK Studio value
/// (HLK spec Q1 / OPEN-C5).
pub fn playlist_label(playlist: Option<&str>) -> String {
    playlist
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| "UNKNOWN (read from HLK Studio)".to_owned())
}

/// `.hlkx` package import is intentionally refused until a real
/// rig-produced package verifies the schema (OPEN-C6). Never guesses.
pub fn import_hlkx(_bytes: &[u8]) -> Result<Vec<PreflightRow>, String> {
    Err(
        "unsupported .hlkx import: schema is UNVERIFIED until a rig-produced package is inspected (OPEN-C6); refusing unknown format"
            .to_owned(),
    )
}

/// Render checklist rows and summary as text without any release claim.
pub fn render_text(rows: &[PreflightRow], playlist: &str) -> String {
    let mut output = format!(
        "HLK preflight checklist (read-only; CPL reports imported evidence only)\nPlaylist: {playlist}\n"
    );
    for row in rows {
        output.push_str(&format!(
            "  {}: {} — {}\n",
            row.category,
            row.state.label(),
            row.evidence_label
        ));
    }
    output.push_str(&readiness_summary(rows));
    output.push('\n');
    output
}

/// Optional sibling backend trait for public `WinVerifyTrust` signature
/// status. Default is unavailable until a Windows seam is wired.
pub trait SignatureSource {
    fn signature_status(&mut self, path: &str) -> Result<String, BackendError> {
        let _ = path;
        Err(BackendError(
            "signature verification unavailable (WinVerifyTrust seam is Windows-only and not wired)"
                .to_owned(),
        ))
    }
}

impl SignatureSource for crate::backend::MockBackend {
    fn signature_status(&mut self, _path: &str) -> Result<String, BackendError> {
        Ok("valid (mock fixture; WinVerifyTrust was not called)".to_owned())
    }
}

impl SignatureSource for dyn crate::backend::GpuControlBackend + '_ {
    fn signature_status(&mut self, path: &str) -> Result<String, BackendError> {
        if self.is_mock() {
            Ok("valid (mock fixture; WinVerifyTrust was not called)".to_owned())
        } else {
            let _ = path;
            Err(BackendError(
                "signature verification unavailable (WinVerifyTrust seam is Windows-only and not wired)"
                    .to_owned(),
            ))
        }
    }
}

#[cfg(test)]
#[path = "hlk_preflight_tests.rs"]
mod tests;
