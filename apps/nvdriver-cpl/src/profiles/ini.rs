use std::collections::{BTreeMap, BTreeSet};

use super::schema::{
    normalize_application_key, validate_application, validate_key, validate_setting,
    validate_value, ProfileError, ProfileSet, ResolvedSetting, SettingOrigin,
};

pub(super) const HEADER: &str = "NVDRIVER-CPL\t1";

impl ProfileSet {
    pub fn parse(input: &str) -> Result<Self, ProfileError> {
        let mut lines = input.lines();
        if lines.next() != Some(HEADER) {
            return Err(ProfileError(
                "missing NVDRIVER-CPL version 1 header".to_owned(),
            ));
        }
        let mut result = Self::default();
        let mut current: Option<Section> = None;
        let mut seen_sections = BTreeSet::new();
        for (index, raw_line) in lines.enumerate() {
            let line_number = index + 2;
            let line = raw_line.trim_end_matches('\r');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some(section_name) = line
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
            {
                let section = parse_section(section_name, line_number)?;
                let section_key = match &section {
                    Section::Global => "global".to_owned(),
                    Section::Application(name) => format!("app:{name}"),
                };
                if !seen_sections.insert(section_key) {
                    return Err(ProfileError(format!(
                        "line {line_number}: duplicate section"
                    )));
                }
                current = Some(section);
                continue;
            }
            let section = current.as_ref().ok_or_else(|| {
                ProfileError(format!("line {line_number}: setting before section"))
            })?;
            let (key, value) = split_setting(line, line_number)?;
            validate_key(key)
                .map_err(|message| ProfileError(format!("line {line_number}: {message}")))?;
            validate_setting(key, &value)
                .map_err(|error| ProfileError(format!("line {line_number}: {}", error.0)))?;
            let settings = match section {
                Section::Global => &mut result.global,
                Section::Application(name) => result.applications.entry(name.clone()).or_default(),
            };
            if settings.insert(key.to_owned(), value).is_some() {
                return Err(ProfileError(format!(
                    "line {line_number}: duplicate setting {key}"
                )));
            }
        }
        Ok(result)
    }

    pub fn serialize(&self) -> String {
        let mut output = String::from(HEADER);
        output.push_str("\n[global]\n");
        write_settings(&mut output, &self.global);
        for (application, settings) in &self.applications {
            output.push_str("\n[app:");
            output.push_str(&escape(application));
            output.push_str("]\n");
            write_settings(&mut output, settings);
        }
        output
    }

    pub fn set_global(&mut self, key: &str, value: &str) -> Result<(), ProfileError> {
        validate_key(key)?;
        validate_value(value)?;
        validate_setting(key, value)?;
        self.global.insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    pub fn set_application(
        &mut self,
        executable: &str,
        key: &str,
        value: &str,
    ) -> Result<(), ProfileError> {
        let executable = normalize_application_key(executable)?;
        validate_key(key)?;
        validate_value(value)?;
        validate_setting(key, value)?;
        self.applications
            .entry(executable)
            .or_default()
            .insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    pub fn application_names(&self) -> Vec<&str> {
        self.applications.keys().map(String::as_str).collect()
    }

    pub fn resolve_effective(
        &self,
        executable: &str,
    ) -> Result<(String, BTreeMap<String, ResolvedSetting>), ProfileError> {
        let app = normalize_application_key(executable)?;
        let overrides = self.applications.get(&app);
        let mut resolved = BTreeMap::new();
        for (key, value) in &self.global {
            if let Some(override_value) = overrides.and_then(|settings| settings.get(key)) {
                resolved.insert(
                    key.clone(),
                    ResolvedSetting {
                        value: override_value.clone(),
                        origin: SettingOrigin::Application,
                    },
                );
            } else {
                resolved.insert(
                    key.clone(),
                    ResolvedSetting {
                        value: value.clone(),
                        origin: SettingOrigin::Global,
                    },
                );
            }
        }
        if let Some(overrides) = overrides {
            for (key, value) in overrides {
                resolved
                    .entry(key.clone())
                    .or_insert_with(|| ResolvedSetting {
                        value: value.clone(),
                        origin: SettingOrigin::Application,
                    });
            }
        }
        Ok((app, resolved))
    }
}

pub(super) enum Section {
    Global,
    Application(String),
}

pub(super) fn parse_section(value: &str, line_number: usize) -> Result<Section, ProfileError> {
    if value == "global" {
        Ok(Section::Global)
    } else if let Some(application) = value.strip_prefix("app:") {
        let application = unescape(application, line_number)?;
        validate_application(&application)
            .map_err(|message| ProfileError(format!("line {line_number}: {message}")))?;
        Ok(Section::Application(normalize_application_key(
            &application,
        )?))
    } else {
        Err(ProfileError(format!("line {line_number}: unknown section")))
    }
}

pub(super) fn split_setting(
    line: &str,
    line_number: usize,
) -> Result<(&str, String), ProfileError> {
    let mut escaped = false;
    for (index, character) in line.char_indices() {
        if escaped {
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == '=' {
            let (Some(key), Some(value)) = (line.get(..index), line.get(index + 1..)) else {
                return Err(ProfileError(format!(
                    "line {line_number}: expected key=value"
                )));
            };
            return Ok((key, unescape(value, line_number)?));
        }
    }
    Err(ProfileError(format!(
        "line {line_number}: expected key=value"
    )))
}

pub(super) fn unescape(value: &str, line_number: usize) -> Result<String, ProfileError> {
    let mut result = String::with_capacity(value.len());
    let mut chars = value.chars();
    while let Some(character) = chars.next() {
        if character != '\\' {
            result.push(character);
            continue;
        }
        let escaped = chars
            .next()
            .ok_or_else(|| ProfileError(format!("line {line_number}: trailing escape")))?;
        match escaped {
            '\\' => result.push('\\'),
            'n' => result.push('\n'),
            'r' => result.push('\r'),
            '=' => result.push('='),
            '[' => result.push('['),
            ']' => result.push(']'),
            _ => {
                return Err(ProfileError(format!(
                    "line {line_number}: invalid escape \\{escaped}"
                )))
            }
        }
    }
    validate_value(&result)
        .map_err(|message| ProfileError(format!("line {line_number}: {message}")))?;
    Ok(result)
}

pub(super) fn escape(value: &str) -> String {
    let mut result = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => result.push_str("\\\\"),
            '\n' => result.push_str("\\n"),
            '\r' => result.push_str("\\r"),
            '=' => result.push_str("\\="),
            '[' => result.push_str("\\["),
            ']' => result.push_str("\\]"),
            _ => result.push(character),
        }
    }
    result
}

pub(super) fn write_settings(output: &mut String, settings: &BTreeMap<String, String>) {
    for (key, value) in settings {
        output.push_str(key);
        output.push('=');
        output.push_str(&escape(value));
        output.push('\n');
    }
}
