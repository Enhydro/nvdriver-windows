//! Driver Health page view-model over the pure CPL-1 assessment.

use super::{PageModel, QuerySource, RowSource, ViewRow};
use crate::driver_health::{
    DisplayAttribution, HealthAssessment, HealthEvidence, HealthState, IdentityMapping, Source,
};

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

#[cfg(test)]
#[path = "health_tests.rs"]
mod tests;
