use crate::backend::BackendError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Rgb8,
    Rgb10,
    ScRgb16Float,
    Other(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayMode {
    pub width: u32,
    pub height: u32,
    pub refresh_num: u32,
    pub refresh_den: u32,
    pub format: PixelFormat,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplaySource {
    pub source_id: u32,
    pub target_id: u32,
    pub name: String,
    pub active: bool,
    pub mode: DisplayMode,
    pub hdr_enabled: bool,
    pub vrr_enabled: bool,
    pub advanced_color_supported: Option<bool>,
    pub advanced_color_enabled: Option<bool>,
    pub wide_color_enforced: Option<bool>,
    pub bits_per_color_channel: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DisplayTopology {
    pub sources: Vec<DisplaySource>,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_sample_mode_and_topology() {
        let topology = sample_topology();
        topology.validate().unwrap();
        assert_eq!(
            format_mode(topology.sources[0].mode),
            "1920x1080 @ 60.000 Hz Rgb8"
        );
    }

    #[test]
    fn rejects_invalid_refresh_and_hdr_format() {
        let mut topology = sample_topology();
        topology.sources[0].mode.refresh_den = 0;
        assert!(topology.validate().is_err());
        topology.sources[0].mode.refresh_den = 1;
        topology.sources[0].hdr_enabled = true;
        assert!(topology.validate().is_err());
        topology.sources[0].mode.format = PixelFormat::ScRgb16Float;
        topology.validate().unwrap();
    }

    #[test]
    fn rejects_duplicate_active_targets() {
        let mut topology = sample_topology();
        let mut second = topology.sources[0].clone();
        second.source_id = 1;
        topology.sources.push(second);
        assert!(topology.validate().is_err());
    }

    #[test]
    fn permits_clone_paths_that_share_a_source() {
        let mut topology = sample_topology();
        let mut second = topology.sources[0].clone();
        second.target_id = 257;
        topology.sources.push(second);
        assert!(topology.validate().is_ok());
    }
}
