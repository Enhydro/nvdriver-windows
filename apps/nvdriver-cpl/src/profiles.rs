use std::collections::{BTreeMap, BTreeSet};

use crate::backend::{BackendError, GpuControlBackend, TuningLimits, TuningRequest, TuningState};

const HEADER: &str = "NVDRIVER-CPL\t1";

/// Clean-room user-facing settings catalog; values are profile data only and are not NVAPI IDs.
pub const SETTING_SCHEMA: &[(&str, &str)] = &[
    (
        "power_management_mode",
        "enum: application_controlled, optimal_power, adaptive, prefer_maximum_performance",
    ),
    ("low_latency_mode", "enum: off, on, ultra"),
    ("max_frame_rate", "integer: 0..1000 (0 disables the limit)"),
    (
        "vertical_sync",
        "enum: application_controlled, off, on, adaptive, adaptive_half_refresh_rate, fast",
    ),
    (
        "texture_filtering_quality",
        "enum: high_performance, performance, quality, high_quality",
    ),
    (
        "anisotropic_filtering",
        "enum: application_controlled, off, 2x, 4x, 8x, 16x",
    ),
    ("threaded_optimization", "enum: auto, off, on"),
    (
        "shader_cache_size",
        "enum: driver_default, disabled, unlimited, 128_mb, 256_mb, 512_mb, 1_gb, 5_gb, 10_gb",
    ),
    (
        "cuda_gpus",
        "all, none, or comma-separated non-negative adapter IDs",
    ),
    (
        "vulkan_opengl_present_method",
        "enum: auto, prefer_native, prefer_layered",
    ),
    ("triple_buffering", "enum: off, on"),
    ("vr_pre_rendered_frames", "integer: 1..4"),
];

/// Local profile defaults; these do not claim parity with a vendor driver's defaults.
pub const SETTING_DEFAULTS: &[(&str, &str)] = &[
    ("power_management_mode", "application_controlled"),
    ("low_latency_mode", "off"),
    ("max_frame_rate", "0"),
    ("vertical_sync", "application_controlled"),
    ("texture_filtering_quality", "quality"),
    ("anisotropic_filtering", "application_controlled"),
    ("threaded_optimization", "auto"),
    ("shader_cache_size", "driver_default"),
    ("cuda_gpus", "all"),
    ("vulkan_opengl_present_method", "auto"),
    ("triple_buffering", "off"),
    ("vr_pre_rendered_frames", "1"),
];

pub fn validate_setting(key: &str, value: &str) -> Result<(), ProfileError> {
    let allowed: Option<&[&str]> = match key {
        "power_management_mode" => Some(&[
            "application_controlled",
            "optimal_power",
            "adaptive",
            "prefer_maximum_performance",
        ]),
        "low_latency_mode" => Some(&["off", "on", "ultra"]),
        "vertical_sync" => Some(&[
            "application_controlled",
            "off",
            "on",
            "adaptive",
            "adaptive_half_refresh_rate",
            "fast",
        ]),
        "texture_filtering_quality" => {
            Some(&["high_performance", "performance", "quality", "high_quality"])
        }
        "anisotropic_filtering" => {
            Some(&["application_controlled", "off", "2x", "4x", "8x", "16x"])
        }
        "threaded_optimization" => Some(&["auto", "off", "on"]),
        "shader_cache_size" => Some(&[
            "driver_default",
            "disabled",
            "unlimited",
            "128_mb",
            "256_mb",
            "512_mb",
            "1_gb",
            "5_gb",
            "10_gb",
        ]),
        "vulkan_opengl_present_method" => Some(&["auto", "prefer_native", "prefer_layered"]),
        "triple_buffering" => Some(&["off", "on"]),
        _ => None,
    };
    if let Some(values) = allowed {
        if !values.contains(&value) {
            return Err(ProfileError(format!(
                "invalid value for {key}; allowed: {}",
                values.join(", ")
            )));
        }
    } else if key == "max_frame_rate" {
        let value = value.parse::<u32>().map_err(|_| {
            ProfileError("max_frame_rate must be an integer from 0 to 1000".to_owned())
        })?;
        if value > 1000 {
            return Err(ProfileError(
                "max_frame_rate must be from 0 to 1000".to_owned(),
            ));
        }
    } else if key == "vr_pre_rendered_frames" {
        let value = value.parse::<u8>().map_err(|_| {
            ProfileError("vr_pre_rendered_frames must be an integer from 1 to 4".to_owned())
        })?;
        if !(1..=4).contains(&value) {
            return Err(ProfileError(
                "vr_pre_rendered_frames must be from 1 to 4".to_owned(),
            ));
        }
    } else if key == "cuda_gpus"
        && value != "all"
        && value != "none"
        && (value.is_empty() || value.split(',').any(|id| id.trim().parse::<u32>().is_err()))
    {
        return Err(ProfileError(
            "cuda_gpus must be all, none, or comma-separated unsigned IDs".to_owned(),
        ));
    }
    Ok(())
}

pub fn apply_preset(profile: &mut ProfileSet, name: &str) -> Result<(), ProfileError> {
    let values: &[(&str, &str)] = match name {
        "balanced" => &[
            ("power_management_mode", "optimal_power"),
            ("low_latency_mode", "off"),
            ("texture_filtering_quality", "quality"),
            ("threaded_optimization", "auto"),
            ("vertical_sync", "application_controlled"),
        ],
        "performance" => &[
            ("power_management_mode", "prefer_maximum_performance"),
            ("low_latency_mode", "off"),
            ("texture_filtering_quality", "performance"),
            ("threaded_optimization", "auto"),
            ("vertical_sync", "off"),
        ],
        "quality" => &[
            ("power_management_mode", "optimal_power"),
            ("low_latency_mode", "off"),
            ("texture_filtering_quality", "high_quality"),
            ("anisotropic_filtering", "16x"),
            ("vertical_sync", "application_controlled"),
        ],
        "low_latency" => &[
            ("power_management_mode", "prefer_maximum_performance"),
            ("low_latency_mode", "ultra"),
            ("texture_filtering_quality", "quality"),
            ("vertical_sync", "off"),
        ],
        _ => {
            return Err(ProfileError(
                "preset must be balanced, performance, quality, or low_latency".to_owned(),
            ))
        }
    };
    for (key, value) in values {
        profile.set_global(key, value)?;
    }
    Ok(())
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProfileSet {
    pub global: BTreeMap<String, String>,
    pub applications: BTreeMap<String, BTreeMap<String, String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingOrigin {
    Global,
    Application,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedSetting {
    pub value: String,
    pub origin: SettingOrigin,
}

pub fn normalize_application_key(executable: &str) -> Result<String, ProfileError> {
    validate_application(executable)?;
    let normalized_path = executable.replace('\\', "/");
    let name = normalized_path.rsplit('/').next().unwrap_or_default();
    if name.is_empty() || name == "." || name == ".." {
        return Err(ProfileError(
            "application path must end in an .exe name".to_owned(),
        ));
    }
    Ok(name.to_ascii_lowercase())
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
        Ok(Section::Application(normalize_application_key(
            &application,
        )?))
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
    if !executable
        .replace('\\', "/")
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
        .ends_with(".exe")
    {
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
    fn parser_rejects_incomplete_section_and_setting_lines() {
        // [V] A lone "[" is not a section header and a setting needs its value side.
        assert!(ProfileSet::parse("NVDRIVER-CPL\t1\n[global\n").is_err());
        assert!(ProfileSet::parse("NVDRIVER-CPL\t1\n[]\n").is_err());
        assert!(ProfileSet::parse("NVDRIVER-CPL\t1\n[global]\nkeywithoutvalue\n").is_err());
        assert!(ProfileSet::parse("NVDRIVER-CPL\t1\n[global]\n=value\n").is_err());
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

    #[test]
    fn known_settings_use_typed_validation_and_custom_keys_remain_supported() {
        let mut profile = ProfileSet::default();
        profile.set_global("low_latency_mode", "ultra").unwrap();
        profile.set_global("max_frame_rate", "240").unwrap();
        profile.set_global("custom_vendor_note", "kept").unwrap();
        assert!(profile.set_global("low_latency_mode", "sometimes").is_err());
        assert!(profile.set_global("vr_pre_rendered_frames", "0").is_err());
        assert_eq!(ProfileSet::parse(&profile.serialize()).unwrap(), profile);
    }

    #[test]
    fn named_presets_apply_only_validated_local_settings() {
        let mut profile = ProfileSet::default();
        apply_preset(&mut profile, "low_latency").unwrap();
        assert_eq!(
            profile.global.get("low_latency_mode").map(String::as_str),
            Some("ultra")
        );
        assert!(apply_preset(&mut profile, "turbo").is_err());
    }

    #[test]
    fn gui_profile_defaults_validate_against_the_documented_schema() {
        for (key, value) in SETTING_DEFAULTS {
            assert!(
                validate_setting(key, value).is_ok(),
                "invalid default for {key}"
            );
        }
        assert_eq!(SETTING_DEFAULTS.len(), SETTING_SCHEMA.len());
    }

    #[test]
    fn application_key_normalization_and_effective_origin_resolution_are_stable() {
        let mut profile = ProfileSet::default();
        profile.set_global("low_latency_mode", "off").unwrap();
        profile.set_global("vertical_sync", "on").unwrap();
        profile
            .set_application(r"C:\Games\Example.EXE", "low_latency_mode", "ultra")
            .unwrap();
        profile
            .set_application("D:/Apps/Other.exe", "max_frame_rate", "120")
            .unwrap();
        assert_eq!(
            normalize_application_key(r"c:\games\EXAMPLE.exe").unwrap(),
            "example.exe"
        );
        let (app, settings) = profile
            .resolve_effective("C:/Different/EXAMPLE.EXE")
            .unwrap();
        assert_eq!(app, "example.exe");
        assert_eq!(settings["low_latency_mode"].value, "ultra");
        assert_eq!(
            settings["low_latency_mode"].origin,
            SettingOrigin::Application
        );
        assert_eq!(settings["vertical_sync"].value, "on");
        assert_eq!(settings["vertical_sync"].origin, SettingOrigin::Global);
        let (_, other) = profile.resolve_effective("other.exe").unwrap();
        assert_eq!(other["max_frame_rate"].origin, SettingOrigin::Application);
        assert_eq!(
            profile.application_names(),
            vec!["example.exe", "other.exe"]
        );
        let parsed = ProfileSet::parse(&profile.serialize()).unwrap();
        assert_eq!(parsed, profile);
        assert!(profile.resolve_effective("not-an-executable.txt").is_err());
    }
}
