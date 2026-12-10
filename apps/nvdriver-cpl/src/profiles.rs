use std::collections::{BTreeMap, BTreeSet};

use crate::backend::{BackendError, GpuControlBackend, TuningLimits, TuningRequest, TuningState};

const HEADER: &str = "NVDRIVER-CPL\t1";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileSet {
    pub global: BTreeMap<String, String>,
    pub applications: BTreeMap<String, BTreeMap<String, String>>,
}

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
            if line.starts_with('[') && line.ends_with(']') {
                let section = parse_section(&line[1..line.len() - 1], line_number)?;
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
        self.global.insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    pub fn set_application(
        &mut self,
        executable: &str,
        key: &str,
        value: &str,
    ) -> Result<(), ProfileError> {
        validate_application(executable)?;
        validate_key(key)?;
        validate_value(value)?;
        self.applications
            .entry(executable.to_ascii_lowercase())
            .or_default()
            .insert(key.to_owned(), value.to_owned());
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileError(pub String);

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProfileError {}

enum Section {
    Global,
    Application(String),
}

fn parse_section(value: &str, line_number: usize) -> Result<Section, ProfileError> {
    if value == "global" {
        Ok(Section::Global)
    } else if let Some(application) = value.strip_prefix("app:") {
        let application = unescape(application, line_number)?;
        validate_application(&application)
            .map_err(|message| ProfileError(format!("line {line_number}: {message}")))?;
        Ok(Section::Application(application.to_ascii_lowercase()))
    } else {
        Err(ProfileError(format!("line {line_number}: unknown section")))
    }
}

fn split_setting(line: &str, line_number: usize) -> Result<(&str, String), ProfileError> {
    let mut escaped = false;
    for (index, character) in line.char_indices() {
        if escaped {
            escaped = false;
        } else if character == '\\' {
            escaped = true;
        } else if character == '=' {
            return Ok((&line[..index], unescape(&line[index + 1..], line_number)?));
        }
    }
    Err(ProfileError(format!(
        "line {line_number}: expected key=value"
    )))
}

fn unescape(value: &str, line_number: usize) -> Result<String, ProfileError> {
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

fn escape(value: &str) -> String {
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

fn write_settings(output: &mut String, settings: &BTreeMap<String, String>) {
    for (key, value) in settings {
        output.push_str(key);
        output.push('=');
        output.push_str(&escape(value));
        output.push('\n');
    }
}

fn validate_key(key: &str) -> Result<(), ProfileError> {
    if key.is_empty() || key.len() > 128 {
        return Err(ProfileError(
            "setting key must contain 1 to 128 bytes".to_owned(),
        ));
    }
    if !key
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))
    {
        return Err(ProfileError(
            "setting key contains unsupported characters".to_owned(),
        ));
    }
    Ok(())
}

fn validate_application(executable: &str) -> Result<(), ProfileError> {
    if executable.is_empty() || executable.len() > 260 || executable.contains('\0') {
        return Err(ProfileError(
            "application name must contain 1 to 260 non-NUL bytes".to_owned(),
        ));
    }
    if !executable.to_ascii_lowercase().ends_with(".exe") {
        return Err(ProfileError(
            "per-application profile must name an .exe".to_owned(),
        ));
    }
    Ok(())
}

fn validate_value(value: &str) -> Result<(), ProfileError> {
    if value.len() > 4096 || value.contains('\0') {
        return Err(ProfileError(
            "setting value exceeds 4096 bytes or contains NUL".to_owned(),
        ));
    }
    Ok(())
}

pub fn validate_tuning(request: TuningRequest, limits: TuningLimits) -> Result<(), ProfileError> {
    if limits.min_power_mw == 0 || limits.min_power_mw > limits.max_power_mw {
        return Err(ProfileError(
            "backend supplied invalid power bounds".to_owned(),
        ));
    }
    if request
        .power_limit_mw
        .is_some_and(|value| value < limits.min_power_mw || value > limits.max_power_mw)
    {
        return Err(ProfileError(
            "power limit is outside backend bounds".to_owned(),
        ));
    }
    if request
        .fan_pct
        .is_some_and(|value| value > limits.max_fan_pct || value > 100)
    {
        return Err(ProfileError(
            "fan percentage is outside backend bounds".to_owned(),
        ));
    }
    if request
        .sm_clock_mhz
        .is_some_and(|value| value == 0 || value > limits.max_sm_clock_mhz)
    {
        return Err(ProfileError(
            "SM clock is outside backend bounds".to_owned(),
        ));
    }
    if request
        .mem_clock_mhz
        .is_some_and(|value| value == 0 || value > limits.max_mem_clock_mhz)
    {
        return Err(ProfileError(
            "memory clock is outside backend bounds".to_owned(),
        ));
    }
    Ok(())
}

pub struct TuningRollback<'a, B: GpuControlBackend + ?Sized> {
    backend: &'a mut B,
    adapter_id: u32,
    original: TuningState,
    active: bool,
}

impl<'a, B: GpuControlBackend + ?Sized> TuningRollback<'a, B> {
    pub fn apply(
        backend: &'a mut B,
        adapter_id: u32,
        request: TuningRequest,
    ) -> Result<Self, BackendError> {
        let limits = backend.tuning_limits(adapter_id)?;
        validate_tuning(request, limits).map_err(|error| BackendError(error.0))?;
        let original = backend.tuning_state(adapter_id)?;
        let next = TuningState {
            power_limit_mw: request.power_limit_mw.unwrap_or(original.power_limit_mw),
            fan_pct: request.fan_pct.unwrap_or(original.fan_pct),
            sm_clock_mhz: request.sm_clock_mhz.unwrap_or(original.sm_clock_mhz),
            mem_clock_mhz: request.mem_clock_mhz.unwrap_or(original.mem_clock_mhz),
        };
        backend.set_tuning(adapter_id, next)?;
        Ok(Self {
            backend,
            adapter_id,
            original,
            active: true,
        })
    }

    pub fn rollback(mut self) -> Result<(), BackendError> {
        self.active = false;
        self.backend.set_tuning(self.adapter_id, self.original)
    }

    pub fn commit(mut self) {
        self.active = false;
    }
}

impl<B: GpuControlBackend + ?Sized> Drop for TuningRollback<'_, B> {
    fn drop(&mut self) {
        if self.active {
            let _ = self.backend.set_tuning(self.adapter_id, self.original);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::MockBackend;

    #[test]
    fn profile_round_trip_escapes_and_orders_settings() {
        let mut profiles = ProfileSet::default();
        profiles
            .set_global("vsync", "application=preferred\nmode")
            .unwrap();
        profiles
            .set_application("Game.exe", "power", "prefer maximum performance")
            .unwrap();
        let serialized = profiles.serialize();
        assert_eq!(ProfileSet::parse(&serialized).unwrap(), profiles);
    }

    #[test]
    fn profile_parser_rejects_duplicate_keys_and_unknown_escape() {
        assert!(ProfileSet::parse("NVDRIVER-CPL\t1\n[global]\na=1\na=2\n").is_err());
        assert!(ProfileSet::parse("NVDRIVER-CPL\t1\n[global]\na=\\q\n").is_err());
    }

    #[test]
    fn tuning_guard_restores_on_drop_and_can_commit() {
        let mut backend = MockBackend::default();
        let original = backend.tuning_state(0x0600).unwrap();
        {
            let _guard = TuningRollback::apply(
                &mut backend,
                0x0600,
                TuningRequest {
                    fan_pct: Some(42),
                    ..TuningRequest::default()
                },
            )
            .unwrap();
        }
        assert_eq!(backend.tuning_state(0x0600).unwrap(), original);
        TuningRollback::apply(
            &mut backend,
            0x0600,
            TuningRequest {
                fan_pct: Some(42),
                ..TuningRequest::default()
            },
        )
        .unwrap()
        .commit();
        assert_eq!(backend.tuning_state(0x0600).unwrap().fan_pct, 42);
    }

    #[test]
    fn invalid_tuning_request_is_rejected() {
        let limits = TuningLimits {
            min_power_mw: 100,
            max_power_mw: 200,
            max_fan_pct: 100,
            max_sm_clock_mhz: 1000,
            max_mem_clock_mhz: 1000,
        };
        assert!(validate_tuning(
            TuningRequest {
                power_limit_mw: Some(99),
                ..TuningRequest::default()
            },
            limits
        )
        .is_err());
    }
}
