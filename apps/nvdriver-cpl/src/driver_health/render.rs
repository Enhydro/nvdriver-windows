//! Human-text and JSON rendering for `HealthAssessment`.

use crate::json::quote;

use super::assessment::HealthAssessment;
use super::types::{DisplayProvider, SafeBootMode, ServiceState, Source};

impl HealthAssessment {
    pub fn lines(&self) -> Vec<String> {
        let mut lines = vec![
            format!(
                "Driver health assessment (source: {}; read-only model; nothing was executed)",
                self.source.label()
            ),
            format!("  State: {}", self.state.label()),
            format!(
                "  Problem code: {} (source: {})",
                self.problem_code.map_or_else(
                    || "UNKNOWN".to_owned(),
                    |code| format!(
                        "{code} ({})",
                        self.problem_name.map_or("UNKNOWN", |name| name)
                    )
                ),
                self.evidence.problem_code.label()
            ),
            format!(
                "  Problem class: {} (source: {})",
                self.problem_class.map_or("UNKNOWN", |class| class.label()),
                self.evidence.problem_code.label()
            ),
            format!(
                "  Driver provider: {} (source: {})",
                self.provider.as_deref().unwrap_or("UNKNOWN"),
                self.evidence.provider.label()
            ),
            format!(
                "  Driver version/date: {} / {} (source: {})",
                self.driver_version.as_deref().unwrap_or("UNKNOWN"),
                self.driver_date.as_deref().unwrap_or("UNKNOWN"),
                if self.driver_version.is_some() || self.driver_date.is_some() {
                    self.source.label()
                } else {
                    Source::Unavailable.label()
                }
            ),
            format!(
                "  Service state: {} (source: {})",
                self.service_state.map_or("UNKNOWN", ServiceState::label),
                self.evidence.service_state.label()
            ),
            format!(
                "  Safe boot: {} (injected input, source: {}; registry read not performed)",
                self.safe_boot.map_or("UNKNOWN", SafeBootMode::label),
                self.evidence.safe_boot.label()
            ),
            format!(
                "  Active display provider: {} (source: {})",
                self.display_provider
                    .as_ref()
                    .map_or_else(|| "UNKNOWN".to_owned(), DisplayProvider::detail),
                self.evidence.display_provider.label()
            ),
            format!(
                "  Display attribution: {} ({}) (source: {})",
                self.display_attribution.label(),
                self.display_attribution_detail,
                self.evidence.identity_mapping.label()
            ),
            format!(
                "  Adapter present: {}; NvAdmin backend present: {} (source: {})",
                optional_bool(self.adapter_present),
                optional_bool(self.backend_present),
                self.evidence.adapter_backend.label()
            ),
            format!(
                "  Identity mapping: {} (source: {})",
                self.identity_mapping.label(),
                self.evidence.identity_mapping.label()
            ),
            format!(
                "  Mutating actions taken: {}; guidance only: {}; KMD debug allowed in safe mode: {}",
                self.mutating_actions_taken, self.guidance_only, self.allow_driver_debug_in_safe_mode
            ),
            "  Ordered safe next actions (guidance only; run any command manually):".to_owned(),
        ];
        if self.actions.is_empty() {
            lines.push("    (none)".to_owned());
        }
        for (index, action) in self.actions.iter().enumerate() {
            lines.push(format!(
                "    {}. [{}] {} — {}",
                index + 1,
                action.code,
                action.title,
                action.detail
            ));
            if let Some(command) = &action.copyable_command {
                lines.push(format!("       copyable command (not executed): {command}"));
            }
        }
        lines
    }

    /// Build the assessment JSON object using the caller's string encoder.
    ///
    /// The callback receives a raw string and must return a quoted JSON
    /// string. This lets the diagnostics v3 exporter reuse the exact shape
    /// while applying redaction to every string field.
    pub fn to_json_with<F>(&self, mut encode: &mut F) -> String
    where
        F: FnMut(&str) -> String,
    {
        let problem_code = self
            .problem_code
            .map_or_else(|| "null".to_owned(), |code| code.to_string());
        let problem_name = self
            .problem_name
            .map_or_else(|| "null".to_owned(), &mut encode);
        let problem_class = self
            .problem_class
            .map_or_else(|| "null".to_owned(), |class| encode(class.label()));
        let safe_boot = self
            .safe_boot
            .map_or_else(|| "null".to_owned(), |mode| encode(mode.label()));
        let service_state = self
            .service_state
            .map_or_else(|| "null".to_owned(), |state| encode(state.label()));
        let provider = self
            .provider
            .as_deref()
            .map_or_else(|| "null".to_owned(), &mut encode);
        let driver_version = self
            .driver_version
            .as_deref()
            .map_or_else(|| "null".to_owned(), &mut encode);
        let driver_date = self
            .driver_date
            .as_deref()
            .map_or_else(|| "null".to_owned(), &mut encode);
        let display_provider = self.display_provider.as_ref().map_or_else(
            || "null".to_owned(),
            |value| {
                format!(
                    "{{\"kind\":{},\"detail\":{}}}",
                    encode(value.label()),
                    encode(&value.detail())
                )
            },
        );
        let display_attribution = format!(
            "{{\"label\":{},\"reason\":{},\"detail\":{}}}",
            encode(self.display_attribution.label()),
            encode(self.display_attribution_reason),
            encode(&self.display_attribution_detail)
        );
        let device_instance_id = self
            .device_instance_id
            .as_deref()
            .map_or_else(|| "null".to_owned(), &mut encode);
        let evidence = format!(
            "{{\"provider\":{},\"driver_version\":{},\"driver_date\":{},\"problem_code\":{},\"service_state\":{},\"safe_boot\":{},\"adapter_backend\":{},\"display_provider\":{},\"identity_mapping\":{}}}",
            encode(self.evidence.provider.label()),
            encode(self.evidence.driver_version.label()),
            encode(self.evidence.driver_date.label()),
            encode(self.evidence.problem_code.label()),
            encode(self.evidence.service_state.label()),
            encode(self.evidence.safe_boot.label()),
            encode(self.evidence.adapter_backend.label()),
            encode(self.evidence.display_provider.label()),
            encode(self.evidence.identity_mapping.label())
        );
        let actions = self
            .actions
            .iter()
            .map(|action| {
                format!(
                    "{{\"code\":{},\"title\":{},\"detail\":{},\"copyable_command\":{},\"executed_by_panel\":{}}}",
                    encode(action.code),
                    encode(&action.title),
                    encode(&action.detail),
                    action
                        .copyable_command
                        .as_deref()
                        .map_or_else(|| "null".to_owned(), &mut encode),
                    action.executed_by_panel
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "{{\"state\":{},\"problem_code\":{},\"problem_name\":{},\"problem_class\":{},\"safe_boot\":{},\"service_state\":{},\"provider\":{},\"driver_version\":{},\"driver_date\":{},\"display_provider\":{},\"display_attribution\":{},\"adapter_present\":{},\"backend_present\":{},\"device_instance_id\":{},\"identity_mapping\":{},\"evidence\":{},\"actions\":[{}],\"guidance_only\":{},\"mutating_actions_taken\":{},\"allow_driver_debug_in_safe_mode\":{},\"safe_boot_detection\":\"injected_input_registry_read_not_performed\",\"source\":{}}}",
            encode(self.state.label()),
            problem_code,
            problem_name,
            problem_class,
            safe_boot,
            service_state,
            provider,
            driver_version,
            driver_date,
            display_provider,
            display_attribution,
            optional_bool_json(self.adapter_present),
            optional_bool_json(self.backend_present),
            device_instance_id,
            encode(self.identity_mapping.label()),
            evidence,
            actions,
            self.guidance_only,
            self.mutating_actions_taken,
            self.allow_driver_debug_in_safe_mode,
            encode(self.source.label())
        )
    }

    pub fn to_json(&self) -> String {
        let mut encode = |value: &str| quote(value);
        self.to_json_with(&mut encode)
    }
}

pub(crate) fn optional_bool(value: Option<bool>) -> &'static str {
    match value {
        Some(true) => "yes",
        Some(false) => "no",
        None => "UNKNOWN",
    }
}

pub(crate) fn optional_bool_json(value: Option<bool>) -> String {
    value.map_or_else(|| "null".to_owned(), |value| value.to_string())
}
