//! Accessible names/values for shell action controls, projected from
//! `GuiState` for the future UIA/MSAA bridge.

use super::{os_mode_choices, GuiState};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccessibleControl {
    pub label: &'static str,
    pub value: String,
}

impl AccessibleControl {
    pub fn accessible_text(&self) -> String {
        format!("{}, {}", self.label, self.value)
    }
}

impl GuiState {
    /// Accessible names/values for every shell action button. The future
    /// UIA bridge projects these; the values are descriptions/state, never
    /// synthetic measurements.
    pub fn action_accessible_controls(&self) -> Vec<AccessibleControl> {
        let setting = crate::profiles::SETTING_SCHEMA
            .get(self.selected_profile_setting)
            .map(|(key, _)| (*key).to_owned())
            .unwrap_or_else(|| "none selected".to_owned());
        let selected_adapter = self
            .selected_adapter_id
            .map_or_else(|| "none selected".to_owned(), |id| format!("adapter {id:#06x}"));
        let mode = self
            .os_display_modes
            .as_ref()
            .and_then(|catalog| {
                os_mode_choices(catalog)
                    .get(self.selected_display_mode_index)
                    .map(|(_, mode)| {
                        format!(
                            "{} x {} @ {} Hz",
                            mode.width, mode.height, mode.refresh_hz
                        )
                    })
            })
            .unwrap_or_else(|| "no OS mode selected".to_owned());
        vec![
            AccessibleControl {
                label: "Next Adapter",
                value: selected_adapter,
            },
            AccessibleControl {
                label: "Refresh Now",
                value: "refresh read-only backend queries".to_owned(),
            },
            AccessibleControl {
                label: "Next Setting",
                value: setting.clone(),
            },
            AccessibleControl {
                label: "Cycle Value",
                value: format!("cycle value for {setting}"),
            },
            AccessibleControl {
                label: "Set Value",
                value: format!("edit value for {setting}"),
            },
            AccessibleControl {
                label: "Save",
                value: "save local profile file (no driver apply)".to_owned(),
            },
            AccessibleControl {
                label: "Reload",
                value: "reload local profile file".to_owned(),
            },
            AccessibleControl {
                label: "Next App",
                value: self
                    .selected_profile_app
                    .clone()
                    .unwrap_or_else(|| "none selected".to_owned()),
            },
            AccessibleControl {
                label: "Select App",
                value: "select application profile scope".to_owned(),
            },
            AccessibleControl {
                label: "Export Diagnostics",
                value: "export redacted read-only diagnostics bundle".to_owned(),
            },
            AccessibleControl {
                label: "Next OS Mode",
                value: mode,
            },
            AccessibleControl {
                label: "Apply Mode",
                value: "request guarded OS display mode apply (requires confirmation)".to_owned(),
            },
            AccessibleControl {
                label: "Keep Mode",
                value: "confirm pending display mode".to_owned(),
            },
            AccessibleControl {
                label: "Revert Mode",
                value: "restore pending display mode rollback".to_owned(),
            },
        ]
    }
}
