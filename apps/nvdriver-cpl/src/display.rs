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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayModePlan {
    pub mode: DisplayMode,
    pub hdr10: bool,
    pub wide_color: bool,
    pub vrr: bool,
}

pub trait CcdApplier {
    fn capture_current(&mut self) -> Result<(), String>;
    fn validate_plan(&mut self, plan: DisplayModePlan) -> Result<(), String>;
    fn apply_plan(&mut self, plan: DisplayModePlan) -> Result<(), String>;
    fn rollback(&mut self) -> Result<(), String>;
    fn discard_snapshot(&mut self);
}

pub struct DisplayApplyGuard<'a, A: CcdApplier + ?Sized> {
    applier: &'a mut A,
    active: bool,
}

impl<'a, A: CcdApplier + ?Sized> DisplayApplyGuard<'a, A> {
    pub fn validate_only(applier: &mut A, plan: DisplayModePlan) -> Result<(), String> {
        plan.validate().map_err(|error| error.to_string())?;
        applier.capture_current()?;
        let validation = applier.validate_plan(plan);
        applier.discard_snapshot();
        validation?;
        Ok(())
    }

    pub fn begin(applier: &'a mut A, plan: DisplayModePlan) -> Result<Self, String> {
        plan.validate().map_err(|error| error.to_string())?;
        applier.capture_current()?;
        if let Err(error) = applier.validate_plan(plan) {
            applier.discard_snapshot();
            return Err(error);
        }
        if let Err(error) = applier.apply_plan(plan) {
            let restore = applier.rollback();
            return Err(restore.err().map_or(error.clone(), |restore| {
                format!("{error}; rollback failed: {restore}")
            }));
        }
        Ok(Self {
            applier,
            active: true,
        })
    }

    pub fn rollback(mut self) -> Result<(), String> {
        self.active = false;
        self.applier.rollback()
    }

    pub fn commit(mut self) {
        self.active = false;
    }
}

impl<A: CcdApplier + ?Sized> Drop for DisplayApplyGuard<'_, A> {
    fn drop(&mut self) {
        if self.active {
            let _ = self.applier.rollback();
        }
    }
}

#[derive(Clone, Debug)]
pub struct MockCcdApplier {
    pub topology: DisplayTopology,
    previous: Option<DisplayTopology>,
    pub applied_count: usize,
    pub fail_after_apply: bool,
}

impl Default for MockCcdApplier {
    fn default() -> Self {
        Self {
            topology: sample_topology(),
            previous: None,
            applied_count: 0,
            fail_after_apply: false,
        }
    }
}

impl CcdApplier for MockCcdApplier {
    fn capture_current(&mut self) -> Result<(), String> {
        self.previous = Some(self.topology.clone());
        Ok(())
    }
    fn validate_plan(&mut self, plan: DisplayModePlan) -> Result<(), String> {
        plan.validate().map_err(|error| error.to_string())?;
        self.topology.validate().map_err(|error| error.to_string())
    }
    fn apply_plan(&mut self, plan: DisplayModePlan) -> Result<(), String> {
        let source = self
            .topology
            .sources
            .iter_mut()
            .find(|source| source.active)
            .ok_or("no active display path")?;
        source.mode = plan.mode;
        source.hdr_enabled = plan.hdr10;
        source.vrr_enabled = plan.vrr;
        self.applied_count += 1;
        if self.fail_after_apply {
            return Err("mock partial apply failure".to_owned());
        }
        Ok(())
    }
    fn rollback(&mut self) -> Result<(), String> {
        if let Some(previous) = self.previous.take() {
            self.topology = previous;
        }
        Ok(())
    }
    fn discard_snapshot(&mut self) {
        self.previous = None;
    }
}

impl DisplayModePlan {
    pub fn validate(self) -> Result<(), DisplayValidationError> {
        validate_mode(self.mode)?;
        if self.hdr10 && self.mode.format != PixelFormat::Rgb10 {
            return Err(DisplayValidationError(
                "HDR10 plans require an RGB10 mode".to_owned(),
            ));
        }
        Ok(())
    }
}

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

    #[test]
    fn validates_mode_plans_without_applying_them() {
        let plan = parse_mode_plan("3840x2160@120", Some("hdr10"), Some("vrr=on")).unwrap();
        assert!(plan.hdr10 && plan.vrr);
        assert!(parse_mode_plan("1920x1080@60", Some("sdr"), Some("vrr=off")).is_ok());
        assert!(parse_mode_plan("1920x1080@60", Some("hdr10"), Some("vrr=maybe")).is_err());
        assert!(parse_mode_plan("10x10@60", None, None).is_err());
    }

    #[test]
    fn apply_guard_defaults_to_validation_and_rolls_back_uncommitted_changes() {
        let plan = parse_mode_plan("2560x1440@144", None, None).unwrap();
        let mut applier = MockCcdApplier::default();
        let original = applier.topology.clone();
        DisplayApplyGuard::validate_only(&mut applier, plan).unwrap();
        assert_eq!(applier.topology, original);
        assert_eq!(applier.applied_count, 0);
        {
            let guard = DisplayApplyGuard::begin(&mut applier, plan).unwrap();
            assert_eq!(guard.applier.topology.sources[0].mode.width, 2560);
        }
        assert_eq!(applier.topology, original);
    }

    #[test]
    fn apply_guard_can_commit_and_restores_after_partial_failure() {
        let plan = parse_mode_plan("1280x720@60", None, None).unwrap();
        let mut applier = MockCcdApplier::default();
        DisplayApplyGuard::begin(&mut applier, plan)
            .unwrap()
            .commit();
        assert_eq!(applier.topology.sources[0].mode.width, 1280);
        let before_failure = applier.topology.clone();
        applier.fail_after_apply = true;
        assert!(DisplayApplyGuard::begin(
            &mut applier,
            parse_mode_plan("1600x900@60", None, None).unwrap()
        )
        .is_err());
        assert_eq!(applier.topology, before_failure);
    }
}
