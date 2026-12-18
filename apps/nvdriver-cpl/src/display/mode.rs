use super::topology::{sample_topology, validate_mode, DisplayValidationError};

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
    pub(super) applier: &'a mut A,
    pub(super) active: bool,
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
