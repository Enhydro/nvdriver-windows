use super::super::{profile_default, GuiState};
use crate::page_model::ProfileScope;

impl GuiState {
    pub fn cycle_profile_setting(&mut self) -> Result<(), String> {
        let (key, rules) = crate::profiles::SETTING_SCHEMA
            .get(self.selected_profile_setting % crate::profiles::SETTING_SCHEMA.len())
            .ok_or("empty settings schema")?;
        let values = rules
            .strip_prefix("enum: ")
            .map(|values| values.split(", ").collect::<Vec<_>>())
            .unwrap_or_default();
        if values.is_empty() {
            return Err(format!(
                "{key} is range validated; enter its numeric value explicitly"
            ));
        }
        let current = match self.profile_scope {
            ProfileScope::Global => self.profiles.global.get(*key).map(String::as_str),
            ProfileScope::Application => self
                .selected_profile_app
                .as_ref()
                .and_then(|app| self.profiles.applications.get(app))
                .and_then(|settings| settings.get(*key))
                .map(String::as_str)
                .or_else(|| self.profiles.global.get(*key).map(String::as_str)),
        }
        .unwrap_or_else(|| profile_default(key));
        let next = values
            .iter()
            .position(|value| *value == current)
            .unwrap_or(0)
            .wrapping_add(1)
            % values.len();
        let next_value = values
            .get(next)
            .copied()
            .ok_or_else(|| "profile value index out of range".to_owned())?;
        match self.profile_scope {
            ProfileScope::Global => self.profiles.set_global(key, next_value),
            ProfileScope::Application => self.profiles.set_application(
                self.selected_profile_app
                    .as_deref()
                    .ok_or("select an application profile before editing Application scope")?,
                key,
                next_value,
            ),
        }
        .map_err(|error| error.to_string())?;
        Ok(())
    }

    pub fn toggle_profile_scope(&mut self) {
        self.profile_scope = match self.profile_scope {
            ProfileScope::Global => ProfileScope::Application,
            ProfileScope::Application => ProfileScope::Global,
        };
    }

    pub fn set_selected_profile_value(&mut self, value: &str) -> Result<(), String> {
        let (key, _) = crate::profiles::SETTING_SCHEMA
            .get(self.selected_profile_setting)
            .ok_or("profile setting index is out of range")?;
        match self.profile_scope {
            ProfileScope::Global => self.profiles.set_global(key, value),
            ProfileScope::Application => self.profiles.set_application(
                self.selected_profile_app
                    .as_deref()
                    .ok_or("select an application profile before editing Application scope")?,
                key,
                value,
            ),
        }
        .map_err(|error| error.to_string())
    }

    pub fn select_profile_setting(&mut self, index: usize) -> Result<(), String> {
        if index >= crate::profiles::SETTING_SCHEMA.len() {
            return Err("profile setting index is out of range".to_owned());
        }
        self.selected_profile_setting = index;
        Ok(())
    }

    pub fn select_profile_app(&mut self, executable: &str) -> Result<(), String> {
        let (normalized, _) = self
            .profiles
            .resolve_effective(executable)
            .map_err(|error| error.to_string())?;
        self.selected_profile_app = Some(normalized);
        Ok(())
    }

    pub fn cycle_profile_app(&mut self) -> Result<(), String> {
        let apps = self.profiles.application_names();
        if apps.is_empty() {
            return Err("no per-application profiles are available".to_owned());
        }
        let index = self
            .selected_profile_app
            .as_deref()
            .and_then(|app| apps.iter().position(|candidate| *candidate == app))
            .map_or(0, |i| (i + 1) % apps.len());
        if let Some(app) = apps.get(index) {
            self.selected_profile_app = Some(app.to_string());
        }
        Ok(())
    }

    pub fn effective_selected_profile(
        &self,
    ) -> Result<
        (
            String,
            std::collections::BTreeMap<String, crate::profiles::ResolvedSetting>,
        ),
        String,
    > {
        let app = self
            .selected_profile_app
            .as_deref()
            .ok_or("no application is selected")?;
        self.profiles
            .resolve_effective(app)
            .map_err(|error| error.to_string())
    }

    pub fn set_global_profile(&mut self, key: &str, value: &str) -> Result<(), String> {
        self.profiles
            .set_global(key, value)
            .map_err(|error| error.to_string())
    }

    pub fn set_app_profile(&mut self, exe: &str, key: &str, value: &str) -> Result<(), String> {
        self.profiles
            .set_application(exe, key, value)
            .map_err(|error| error.to_string())
    }
}
