use std::collections::BTreeMap;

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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileError(pub String);

impl std::fmt::Display for ProfileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ProfileError {}

pub(super) fn validate_key(key: &str) -> Result<(), ProfileError> {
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

pub(super) fn validate_application(executable: &str) -> Result<(), ProfileError> {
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

pub(super) fn validate_value(value: &str) -> Result<(), ProfileError> {
    if value.len() > 4096 || value.contains('\0') {
        return Err(ProfileError(
            "setting value exceeds 4096 bytes or contains NUL".to_owned(),
        ));
    }
    Ok(())
}
