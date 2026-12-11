//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` eDP panel
//! power-sequencing (`T1..T12`), Panel Self Refresh, and backlight policy
//! model.
//!
//! The KMD owns every GPIO/regulator/AUX/DPCD transaction; this module
//! decides *what* to do and *how long* to wait. All waits are returned as
//! bounded `WaitUs(u32)` steps the KMD executes — the model never sleeps.
//!
//! Provenance (clean-room; no proprietary code, binaries, or SDKs):
//! - VESA eDP 1.4+ public structure: the panel power sequence shape
//!   (`Off -> VddStable -> AuxReady -> LinkTrained -> BacklightOn`, strict
//!   reverse power-down, `T12` power-cycle cooldown), PSR1/PSR2 DPCD
//!   capability concepts (PSR support, selective-update granularity), and
//!   segmented E-DDC over AUX. Exact numeric panel timings are panel/VBT
//!   data and UNVERIFIED — the model takes timings as KMD-supplied inputs
//!   and enforces structural minima only.
//! - `linux-nouveau` `nouveau_dp.c`: eDP has no hotplug (probe once,
//!   `:217-222`), AUX power is enabled for probing and cut when the
//!   connector is decided disconnected (`:226`, `:291-294`).
//! - `dp_link_model.rs` (this repo): `LinkRate`, `required_mbps`,
//!   `available_mbps` for PBN/bandwidth math.
//! - `power_lifecycle_model.rs` (this repo): adapter-level D3/D0/stop/TDR
//!   ordering this panel sequencer nests inside.
//! - `mpo_model::Rect` (this repo): dirty-rect geometry for PSR exit.
//! - NV_PDISP_SOR_PWM register offsets: not traced; UNVERIFIED, excluded.
//!
//! Evidence: every row `[A]` static analysis only. No VM/HW execution.

use super::dp_link_model::{available_mbps, required_mbps, LinkRate};
use super::mpo_model::Rect;

/// eDP panel power-sequence timings in microseconds, KMD-supplied from the
/// panel VBT/DCB. Exact numeric defaults are panel data and UNVERIFIED.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdpTimings {
    pub t1_vdd_to_hpd: u32,
    pub t2_hpd_to_aux: u32,
    pub t3_aux_to_train: u32,
    pub t4_train_to_video: u32,
    pub t5_video_to_bl_enable: u32,
    pub t6_bl_enable_to_pwm: u32,
    pub t7_pwm_to_image: u32,
    pub t8_image_to_bl_off: u32,
    pub t9_bl_off_to_link_off: u32,
    pub t10_link_off_to_idle: u32,
    pub t11_idle_to_vdd_off: u32,
    pub t12_power_cycle_cooldown: u32,
}

/// Sanity cap for any single timing (catches garbage/uninit VBT reads).
pub const TIMING_SANITY_CAP_US: u32 = 60_000_000;
/// Conservative T12 power-cycle floor (UNVERIFIED; the panel VBT governs).
pub const T12_MIN_US: u32 = 100_000;

/// Timing validation failures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimingError {
    Absurd,
    CooldownTooShort,
}

/// Validate KMD-supplied timings: every field within sanity, and the
/// T12 power-cycle cooldown at or above its conservative floor.
pub fn validate_timings(t: &EdpTimings) -> Result<(), TimingError> {
    let all = [
        t.t1_vdd_to_hpd,
        t.t2_hpd_to_aux,
        t.t3_aux_to_train,
        t.t4_train_to_video,
        t.t5_video_to_bl_enable,
        t.t6_bl_enable_to_pwm,
        t.t7_pwm_to_image,
        t.t8_image_to_bl_off,
        t.t9_bl_off_to_link_off,
        t.t10_link_off_to_idle,
        t.t11_idle_to_vdd_off,
        t.t12_power_cycle_cooldown,
    ];
    let mut i = 0;
    while i < 12 {
        match all.get(i) {
            Some(&v) if v > TIMING_SANITY_CAP_US => return Err(TimingError::Absurd),
            Some(_) => {}
            None => return Err(TimingError::Absurd),
        }
        i += 1;
    }
    if t.t12_power_cycle_cooldown < T12_MIN_US {
        return Err(TimingError::CooldownTooShort);
    }
    Ok(())
}

/// Panel power states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelState {
    Off,
    VddStable,
    AuxReady,
    LinkTrained,
    BacklightOn,
    PoweringDown,
}

/// Panel events (KMD-observed signals and wait completions).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelEvent {
    PowerOn,
    HpdHigh,
    HpdTimeout,
    AuxUp,
    LinkOk,
    LinkFailed,
    VideoStable,
    PowerOff,
    TickUs(u32),
}

/// Panel failures (NOT numeric status; the KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelError {
    BadTransition,
    CooldownActive,
    HpdLost,
    LinkDown,
    BadTimings,
}

/// Ordered panel operations for the KMD (GPIO/regulator/AUX/DPCD/backlight
/// actions happen there; numeric register offsets UNVERIFIED, excluded).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PanelOp {
    AssertVdd,
    DeassertVdd,
    WaitUs(u32),
    EnableAux,
    TrainLink,
    EnableVideo,
    SaveBacklight,
    EnableBacklight,
    DisableBacklight,
    RestoreBacklight,
    StartCooldown(u32),
}

pub const MAX_PANEL_OPS: usize = 12;

/// Deterministic panel plan: fixed array + length, byte-encodable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelPlan {
    pub ops: [Option<PanelOp>; MAX_PANEL_OPS],
    pub len: usize,
}

impl PanelPlan {
    pub const fn empty() -> Self {
        Self {
            ops: [None; MAX_PANEL_OPS],
            len: 0,
        }
    }

    pub fn push(&mut self, op: PanelOp) -> Result<(), PanelError> {
        if self.len >= MAX_PANEL_OPS {
            return Err(PanelError::BadTransition);
        }
        match self.ops.get_mut(self.len) {
            Some(slot) => {
                *slot = Some(op);
                self.len += 1;
                Ok(())
            }
            None => Err(PanelError::BadTransition),
        }
    }
}

/// Panel sequencer: state plus T12 cooldown and link-retry budget.
/// `link_retries` bounds re-training without a full power cycle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelSequencer {
    pub state: PanelState,
    pub cooldown_us: u32,
    pub link_retries: u8,
}

/// Bounded link-training retries before falling back to power-off.
/// Retry budget is policy, UNVERIFIED.
pub const MAX_LINK_RETRIES: u8 = 3;

impl Default for PanelSequencer {
    fn default() -> Self {
        Self::new()
    }
}

impl PanelSequencer {
    pub const fn new() -> Self {
        Self {
            state: PanelState::Off,
            cooldown_us: 0,
            link_retries: MAX_LINK_RETRIES,
        }
    }

    pub const fn in_cooldown(&self) -> bool {
        self.cooldown_us > 0
    }

    /// Feed elapsed microseconds into the T12 cooldown.
    pub fn tick(&mut self, us: u32) {
        self.cooldown_us = self.cooldown_us.saturating_sub(us);
    }

    /// One deterministic transition: event + validated timings ->
    /// (new state, KMD plan). Order and T12 are always enforced.
    pub fn advance(
        &mut self,
        event: PanelEvent,
        timings: &EdpTimings,
    ) -> Result<PanelPlan, PanelError> {
        if validate_timings(timings).is_err() {
            return Err(PanelError::BadTimings);
        }
        let mut plan = PanelPlan::empty();
        match (self.state, event) {
            (PanelState::Off, PanelEvent::PowerOn) => {
                if self.in_cooldown() {
                    return Err(PanelError::CooldownActive);
                }
                plan.push(PanelOp::AssertVdd)?;
                plan.push(PanelOp::WaitUs(timings.t1_vdd_to_hpd))?;
                self.state = PanelState::VddStable;
                self.link_retries = MAX_LINK_RETRIES;
                Ok(plan)
            }
            (PanelState::VddStable, PanelEvent::HpdHigh) => {
                plan.push(PanelOp::WaitUs(timings.t2_hpd_to_aux))?;
                plan.push(PanelOp::EnableAux)?;
                plan.push(PanelOp::WaitUs(timings.t3_aux_to_train))?;
                self.state = PanelState::AuxReady;
                Ok(plan)
            }
            (PanelState::VddStable, PanelEvent::HpdTimeout) => {
                plan.push(PanelOp::DeassertVdd)?;
                self.state = PanelState::Off;
                Ok(plan)
            }
            (PanelState::AuxReady, PanelEvent::AuxUp) => {
                plan.push(PanelOp::TrainLink)?;
                plan.push(PanelOp::WaitUs(timings.t4_train_to_video))?;
                Ok(plan)
            }
            (PanelState::AuxReady, PanelEvent::LinkOk) => {
                self.state = PanelState::LinkTrained;
                Ok(plan)
            }
            (PanelState::AuxReady, PanelEvent::LinkFailed) => {
                if self.link_retries > 0 {
                    self.link_retries -= 1;
                    plan.push(PanelOp::TrainLink)?;
                    plan.push(PanelOp::WaitUs(timings.t4_train_to_video))?;
                    Ok(plan)
                } else {
                    plan.push(PanelOp::DeassertVdd)?;
                    self.state = PanelState::Off;
                    Ok(plan)
                }
            }
            (PanelState::LinkTrained, PanelEvent::VideoStable) => {
                plan.push(PanelOp::SaveBacklight)?;
                plan.push(PanelOp::WaitUs(timings.t5_video_to_bl_enable))?;
                plan.push(PanelOp::EnableBacklight)?;
                plan.push(PanelOp::WaitUs(timings.t6_bl_enable_to_pwm))?;
                plan.push(PanelOp::WaitUs(timings.t7_pwm_to_image))?;
                self.state = PanelState::BacklightOn;
                Ok(plan)
            }
            (PanelState::BacklightOn, PanelEvent::PowerOff) => {
                plan.push(PanelOp::DisableBacklight)?;
                plan.push(PanelOp::WaitUs(timings.t8_image_to_bl_off))?;
                plan.push(PanelOp::WaitUs(
                    timings
                        .t9_bl_off_to_link_off
                        .saturating_add(timings.t10_link_off_to_idle),
                ))?;
                plan.push(PanelOp::WaitUs(timings.t11_idle_to_vdd_off))?;
                plan.push(PanelOp::DeassertVdd)?;
                plan.push(PanelOp::StartCooldown(timings.t12_power_cycle_cooldown))?;
                self.cooldown_us = timings.t12_power_cycle_cooldown;
                self.state = PanelState::PoweringDown;
                Ok(plan)
            }
            (PanelState::PoweringDown, PanelEvent::TickUs(_)) => {
                self.state = PanelState::Off;
                Ok(plan)
            }
            _ => Err(PanelError::BadTransition),
        }
    }
}

/// PSR mode: full-frame PSR1 or selective-update PSR2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PsrMode {
    Disabled,
    Psr1,
    Psr2SelectiveUpdate,
}

/// PSR link states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PsrState {
    Inactive,
    Entering,
    Active,
    Exiting,
}

/// DPCD sink PSR capabilities (VESA eDP PSR block concept; exact bit
/// positions UNVERIFIED, so the model takes parsed booleans, not bytes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PsrCaps {
    pub psr_supported: bool,
    pub su_granularity_required: bool,
    pub su_y_coord_required: bool,
}

/// PSR events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PsrEvent {
    Enable(PsrMode),
    FrameLock,
    DirtyRect(Rect),
    FullUpdate,
    Disable,
    LinkLost,
}

/// PSR failures (NOT numeric status; the KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PsrError {
    BadTransition,
    CapsUnsupported,
    AlreadyActive,
}

/// Ordered PSR operations for the KMD (DPCD writes happen there).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PsrOp {
    WriteDpcdEnable { psr2: bool },
    WaitCapture { frames: u8 },
    MainLinkOff,
    MainLinkOn,
    FastRetrain,
    SelectiveUpdate { x: u32, y: u32, w: u32, h: u32 },
    WriteDpcdDisable,
}

pub const MAX_PSR_OPS: usize = 8;

/// Deterministic PSR plan: fixed array + length, byte-encodable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PsrPlan {
    pub ops: [Option<PsrOp>; MAX_PSR_OPS],
    pub len: usize,
}

impl PsrPlan {
    pub const fn empty() -> Self {
        Self {
            ops: [None; MAX_PSR_OPS],
            len: 0,
        }
    }

    pub fn push(&mut self, op: PsrOp) -> Result<(), PsrError> {
        if self.len >= MAX_PSR_OPS {
            return Err(PsrError::BadTransition);
        }
        match self.ops.get_mut(self.len) {
            Some(slot) => {
                *slot = Some(op);
                self.len += 1;
                Ok(())
            }
            None => Err(PsrError::BadTransition),
        }
    }
}

/// PSR controller: mode, state, and sink caps.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PsrController {
    pub mode: PsrMode,
    pub state: PsrState,
    pub caps: PsrCaps,
}

impl PsrController {
    pub const fn new(caps: PsrCaps) -> Self {
        Self {
            mode: PsrMode::Disabled,
            state: PsrState::Inactive,
            caps,
        }
    }

    /// One deterministic transition. Caps are validated on enable:
    /// PSR1 needs `psr_supported`; PSR2 additionally needs the sink's
    /// selective-update granularity support.
    pub fn advance(&mut self, event: PsrEvent) -> Result<PsrPlan, PsrError> {
        let mut plan = PsrPlan::empty();
        match (self.state, event) {
            (PsrState::Inactive, PsrEvent::Enable(PsrMode::Disabled)) => Ok(plan),
            (PsrState::Inactive, PsrEvent::Enable(mode)) => {
                match mode {
                    PsrMode::Disabled => return Ok(plan),
                    PsrMode::Psr1 => {
                        if !self.caps.psr_supported {
                            return Err(PsrError::CapsUnsupported);
                        }
                    }
                    PsrMode::Psr2SelectiveUpdate => {
                        if !self.caps.psr_supported || !self.caps.su_granularity_required {
                            return Err(PsrError::CapsUnsupported);
                        }
                    }
                }
                plan.push(PsrOp::WriteDpcdEnable {
                    psr2: matches!(mode, PsrMode::Psr2SelectiveUpdate),
                })?;
                plan.push(PsrOp::WaitCapture { frames: 2 })?;
                self.mode = mode;
                self.state = PsrState::Entering;
                Ok(plan)
            }
            (PsrState::Entering, PsrEvent::FrameLock) => {
                // PSR1 parks the main link off (AUX wake + fast retrain on
                // exit); PSR2 keeps the link up for selective updates.
                if matches!(self.mode, PsrMode::Psr1) {
                    plan.push(PsrOp::MainLinkOff)?;
                }
                self.state = PsrState::Active;
                Ok(plan)
            }
            (PsrState::Active, PsrEvent::DirtyRect(r)) => {
                if r.width == 0 || r.height == 0 {
                    return Ok(plan);
                }
                match self.mode {
                    PsrMode::Psr2SelectiveUpdate => {
                        plan.push(PsrOp::SelectiveUpdate {
                            x: r.x as u32,
                            y: r.y as u32,
                            w: r.width,
                            h: r.height,
                        })?;
                        Ok(plan)
                    }
                    _ => {
                        // Full-frame modes (and disabled) exit to re-drive.
                        plan.push(PsrOp::MainLinkOn)?;
                        plan.push(PsrOp::FastRetrain)?;
                        self.state = PsrState::Exiting;
                        Ok(plan)
                    }
                }
            }
            (PsrState::Active, PsrEvent::FullUpdate) => {
                plan.push(PsrOp::MainLinkOn)?;
                plan.push(PsrOp::FastRetrain)?;
                self.state = PsrState::Exiting;
                Ok(plan)
            }
            (PsrState::Exiting, PsrEvent::FrameLock) => {
                if matches!(self.mode, PsrMode::Psr1) {
                    plan.push(PsrOp::MainLinkOff)?;
                }
                self.state = PsrState::Active;
                Ok(plan)
            }
            (_, PsrEvent::Disable) => {
                if self.state != PsrState::Inactive {
                    plan.push(PsrOp::WriteDpcdDisable)?;
                    plan.push(PsrOp::MainLinkOn)?;
                }
                self.mode = PsrMode::Disabled;
                self.state = PsrState::Inactive;
                Ok(plan)
            }
            (_, PsrEvent::LinkLost) => {
                plan.push(PsrOp::MainLinkOn)?;
                self.state = PsrState::Inactive;
                Ok(plan)
            }
            _ => Err(PsrError::BadTransition),
        }
    }
}

/// Brightness in millipercent (0..=100_000). Zero means panel-black.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Brightness {
    pub millipercent: u32,
}

pub const BRIGHTNESS_MAX: u32 = 100_000;

/// Backlight failures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BacklightError {
    OutOfRange,
    ZeroStep,
    PlanFull,
}

pub const fn validate_brightness(mp: u32) -> Result<Brightness, BacklightError> {
    if mp > BRIGHTNESS_MAX {
        return Err(BacklightError::OutOfRange);
    }
    Ok(Brightness { millipercent: mp })
}

/// Level in nits for a `max_nits` panel (informational; saturating).
pub const fn brightness_nits(level: Brightness, max_nits: u32) -> u32 {
    let scaled = (level.millipercent as u64 * max_nits as u64) / BRIGHTNESS_MAX as u64;
    if scaled > u32::MAX as u64 {
        u32::MAX
    } else {
        scaled as u32
    }
}

/// Ordered backlight operations for the KMD (numeric PWM register offsets
/// UNVERIFIED and excluded; the KMD translates levels to duty cycles).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BacklightOp {
    SetLevel { millipercent: u32 },
}

pub const MAX_BACKLIGHT_OPS: usize = 16;

/// Deterministic brightness ramp: steps of at most `max_step_mp`,
/// monotone toward the target. A zero step can never converge and is
/// rejected (`ZeroStep` guard).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BacklightPlan {
    pub ops: [Option<BacklightOp>; MAX_BACKLIGHT_OPS],
    pub len: usize,
}

impl BacklightPlan {
    pub const fn empty() -> Self {
        Self {
            ops: [None; MAX_BACKLIGHT_OPS],
            len: 0,
        }
    }

    pub fn push(&mut self, op: BacklightOp) -> Result<(), BacklightError> {
        if self.len >= MAX_BACKLIGHT_OPS {
            return Err(BacklightError::PlanFull);
        }
        match self.ops.get_mut(self.len) {
            Some(slot) => {
                *slot = Some(op);
                self.len += 1;
                Ok(())
            }
            None => Err(BacklightError::PlanFull),
        }
    }
}

pub fn plan_brightness_ramp(
    from_mp: u32,
    to_mp: u32,
    max_step_mp: u32,
) -> Result<BacklightPlan, BacklightError> {
    let from = validate_brightness(from_mp)?;
    let to = validate_brightness(to_mp)?;
    if max_step_mp == 0 {
        return Err(BacklightError::ZeroStep);
    }
    let mut plan = BacklightPlan::empty();
    let mut cur = from.millipercent;
    while cur != to.millipercent {
        if cur < to.millipercent {
            let room = to.millipercent - cur;
            let step = if room < max_step_mp {
                room
            } else {
                max_step_mp
            };
            cur += step;
        } else {
            let room = cur - to.millipercent;
            let step = if room < max_step_mp {
                room
            } else {
                max_step_mp
            };
            cur -= step;
        }
        plan.push(BacklightOp::SetLevel { millipercent: cur })?;
    }
    Ok(plan)
}

/// Stable byte encoding of any plan with u32-mapped ops.
fn push_u32(out: &mut [u8], pos: usize, v: u32) -> usize {
    if pos.saturating_add(4) > out.len() {
        return pos;
    }
    match out.get_mut(pos..pos + 4) {
        Some(slot) => {
            let b = v.to_le_bytes();
            slot[0] = b[0];
            slot[1] = b[1];
            slot[2] = b[2];
            slot[3] = b[3];
            pos + 4
        }
        None => pos,
    }
}

fn panel_op_code(op: &PanelOp) -> (u32, u32) {
    match *op {
        PanelOp::AssertVdd => (1, 0),
        PanelOp::DeassertVdd => (2, 0),
        PanelOp::WaitUs(us) => (3, us),
        PanelOp::EnableAux => (4, 0),
        PanelOp::TrainLink => (5, 0),
        PanelOp::EnableVideo => (6, 0),
        PanelOp::SaveBacklight => (7, 0),
        PanelOp::EnableBacklight => (8, 0),
        PanelOp::DisableBacklight => (9, 0),
        PanelOp::RestoreBacklight => (10, 0),
        PanelOp::StartCooldown(us) => (11, us),
    }
}

/// Byte encoding of a panel plan for determinism checks.
pub fn encode_panel_plan(plan: &PanelPlan, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < plan.len {
        let op = match plan.ops.get(i) {
            Some(Some(o)) => *o,
            _ => break,
        };
        let (tag, arg) = panel_op_code(&op);
        pos = push_u32(out, pos, tag);
        pos = push_u32(out, pos, arg);
        i += 1;
    }
    pos
}

fn psr_op_code(op: &PsrOp) -> (u32, u32, u32) {
    match *op {
        PsrOp::WriteDpcdEnable { psr2 } => (1, psr2 as u32, 0),
        PsrOp::WaitCapture { frames } => (2, frames as u32, 0),
        PsrOp::MainLinkOff => (3, 0, 0),
        PsrOp::MainLinkOn => (4, 0, 0),
        PsrOp::FastRetrain => (5, 0, 0),
        // Rect-carrying op: tag only here; x/y/w/h follow in the encoder.
        PsrOp::SelectiveUpdate { .. } => (6, 0, 0),
        PsrOp::WriteDpcdDisable => (7, 0, 0),
    }
}

/// Byte encoding of a PSR plan for determinism checks.
pub fn encode_psr_plan(plan: &PsrPlan, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < plan.len {
        let op = match plan.ops.get(i) {
            Some(Some(o)) => *o,
            _ => break,
        };
        match op {
            PsrOp::SelectiveUpdate { x, y, w, h } => {
                pos = push_u32(out, pos, 6);
                pos = push_u32(out, pos, x);
                pos = push_u32(out, pos, y);
                pos = push_u32(out, pos, w);
                pos = push_u32(out, pos, h);
            }
            _ => {
                let (tag, a, b) = psr_op_code(&op);
                pos = push_u32(out, pos, tag);
                pos = push_u32(out, pos, a);
                pos = push_u32(out, pos, b);
            }
        }
        i += 1;
    }
    pos
}

fn backlight_op_code(op: &BacklightOp) -> (u32, u32) {
    match *op {
        BacklightOp::SetLevel { millipercent } => (1, millipercent),
    }
}

/// Byte encoding of a backlight plan for determinism checks.
pub fn encode_backlight_plan(plan: &BacklightPlan, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < plan.len {
        let op = match plan.ops.get(i) {
            Some(Some(o)) => *o,
            _ => break,
        };
        let (tag, arg) = backlight_op_code(&op);
        pos = push_u32(out, pos, tag);
        pos = push_u32(out, pos, arg);
        i += 1;
    }
    pos
}

/// PBN for one eDP stream (delegates to `dp_link_model`).
pub fn stream_pbn_edp(pixel_clock_khz: u32, bpp: u32, rate: LinkRate, lanes: u8, fec: bool) -> u64 {
    let need = required_mbps(pixel_clock_khz, bpp);
    let mut avail = available_mbps(rate, lanes);
    if fec {
        avail = avail * 250 / 256;
    }
    if avail == 0 {
        return u64::MAX;
    }
    let pbn = (need * 64).div_ceil(avail);
    if pbn == 0 {
        1
    } else {
        pbn
    }
}

#[cfg(test)]
#[path = "panel_edp_psr_model/tests.rs"]
mod tests;
