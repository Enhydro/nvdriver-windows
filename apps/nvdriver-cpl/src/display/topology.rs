use super::mode::{DisplayMode, DisplayModePlan, DisplaySource, DisplayTopology, PixelFormat};
use crate::backend::BackendError;

pub fn parse_mode_plan(
    spec: &str,
    color: Option<&str>,
    vrr: Option<&str>,
) -> Result<DisplayModePlan, DisplayValidationError> {
    let (resolution, hz) = spec
        .split_once('@')
        .ok_or_else(|| DisplayValidationError("expected WIDTHxHEIGHT@HZ".to_owned()))?;
    let (width, height) = resolution
        .split_once('x')
        .ok_or_else(|| DisplayValidationError("expected WIDTHxHEIGHT@HZ".to_owned()))?;
    let width = width
        .parse::<u32>()
        .map_err(|_| DisplayValidationError("invalid mode width".to_owned()))?;
    let height = height
        .parse::<u32>()
        .map_err(|_| DisplayValidationError("invalid mode height".to_owned()))?;
    let refresh = hz
        .parse::<u32>()
        .map_err(|_| DisplayValidationError("refresh must be an integer Hz value".to_owned()))?;
    let (format, hdr10, wide_color) = match color.unwrap_or("sdr") {
        "sdr" => (PixelFormat::Rgb8, false, false),
        "hdr10" => (PixelFormat::Rgb10, true, true),
        "wcg" => (PixelFormat::ScRgb16Float, false, true),
        _ => {
            return Err(DisplayValidationError(
                "color must be sdr, hdr10, or wcg".to_owned(),
            ))
        }
    };
    let vrr = match vrr.unwrap_or("off") {
        "on" | "vrr=on" => true,
        "off" | "vrr=off" => false,
        _ => {
            return Err(DisplayValidationError(
                "VRR option must be vrr=on or vrr=off".to_owned(),
            ))
        }
    };
    let plan = DisplayModePlan {
        mode: DisplayMode {
            width,
            height,
            refresh_num: refresh,
            refresh_den: 1,
            format,
        },
        hdr10,
        wide_color,
        vrr,
    };
    plan.validate()?;
    Ok(plan)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayValidationError(pub String);

impl std::fmt::Display for DisplayValidationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DisplayValidationError {}

impl DisplayTopology {
    pub fn validate(&self) -> Result<(), DisplayValidationError> {
        let mut paths = std::collections::BTreeSet::new();
        let mut active_targets = std::collections::BTreeSet::new();
        for source in &self.sources {
            if !paths.insert((source.source_id, source.target_id)) {
                return Err(DisplayValidationError(format!(
                    "duplicate source/target path {} -> {}",
                    source.source_id, source.target_id
                )));
            }
            if source.active && !active_targets.insert(source.target_id) {
                return Err(DisplayValidationError(format!(
                    "active target {} is bound more than once",
                    source.target_id
                )));
            }
            validate_mode(source.mode)?;
            if source.hdr_enabled
                && !matches!(
                    source.mode.format,
                    PixelFormat::Rgb10 | PixelFormat::ScRgb16Float
                )
            {
                return Err(DisplayValidationError(format!(
                    "source {} enables HDR without a 10-bit or scRGB mode",
                    source.source_id
                )));
            }
            if source.vrr_enabled && source.mode.refresh_num == 0 {
                return Err(DisplayValidationError(format!(
                    "source {} enables VRR without a refresh rate",
                    source.source_id
                )));
            }
        }
        Ok(())
    }
}

pub fn validate_mode(mode: DisplayMode) -> Result<(), DisplayValidationError> {
    if !(320..=16_384).contains(&mode.width) || !(200..=16_384).contains(&mode.height) {
        return Err(DisplayValidationError(
            "mode dimensions are outside safe bounds".to_owned(),
        ));
    }
    if mode.refresh_num == 0 || mode.refresh_den == 0 {
        return Err(DisplayValidationError(
            "refresh rate numerator and denominator must be nonzero".to_owned(),
        ));
    }
    let refresh_millihz = u64::from(mode.refresh_num)
        .checked_mul(1000)
        .ok_or_else(|| DisplayValidationError("refresh rate overflow".to_owned()))?
        / u64::from(mode.refresh_den);
    if !(10_000..=1_000_000).contains(&refresh_millihz) {
        return Err(DisplayValidationError(
            "refresh rate is outside 10–1000 Hz".to_owned(),
        ));
    }
    Ok(())
}

pub fn sample_topology() -> DisplayTopology {
    DisplayTopology {
        sources: vec![DisplaySource {
            source_id: 0,
            target_id: 256,
            name: "Mock DisplayPort monitor".to_owned(),
            active: true,
            mode: DisplayMode {
                width: 1920,
                height: 1080,
                refresh_num: 60,
                refresh_den: 1,
                format: PixelFormat::Rgb8,
            },
            hdr_enabled: false,
            vrr_enabled: false,
            advanced_color_supported: None,
            advanced_color_enabled: None,
            wide_color_enforced: None,
            bits_per_color_channel: None,
        }],
    }
}

pub fn format_mode(mode: DisplayMode) -> String {
    let hz_milli = u64::from(mode.refresh_num) * 1000 / u64::from(mode.refresh_den.max(1));
    format!(
        "{}x{} @ {}.{:03} Hz {:?}",
        mode.width,
        mode.height,
        hz_milli / 1000,
        hz_milli % 1000,
        mode.format
    )
}

pub fn unavailable_ccd_error(status: &'static str) -> BackendError {
    BackendError(status.to_owned())
}
