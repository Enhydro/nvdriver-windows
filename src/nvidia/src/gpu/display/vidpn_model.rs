//! Pure VidPN decision model (no WDK types, no unsafe, no heap).
//!
//! Extracts the monitor/topology/mode-set LOGIC buried in
//! `kernel-wddm/src/dxgk/kmdod/vidpn.rs` and `dxgk.rs` into testable pure
//! functions. The KMD keeps all WDK FFI; this module only decides *what* the
//! KMD should do, as an ordered `VidPnPlan`.
//!
//! WDK public-doc page names cited (no numeric values copied; every numeric
//! WDK enum value is UNVERIFIED and kept out of the plan encoding):
//! "Enumerating child devices of a display adapter",
//! "D3DKMDT_VIDEO_SIGNAL_INFO", "D3DKMDT_VIDEO_PRESENT_SOURCE",
//! "DXGKARG_SETTIMINGSFROMVIDPN", "IsSupportedVidPn",
//! "EnumVidPnCofuncModality", "DxgkDdiRecommendMonitorModes",
//! "DxgkDdiUpdateMonitorLinkInfo", "Monitor source mode set".
//!
//! REA anchors: `docs/VIDPN_STUB_FIXES.md` fixes (4),(5),(3),(2),(1) become
//! the rules `child_policy`, `timing_request`, `supplemental_policy`,
//! `enum_strictness`, `topology_support` below. `[A]` tags mark repo-measured
//! facts; UNVERIFIED marks WDK numeric ABI beyond `vidpn.rs:3-9`.

use super::edid::{BaseBlock, CtaBlock};
use super::mode_list::{build_from_edid, Mode, ModeList, ModeSource};
use super::scaler_model::{plan_viewport, ScaleError, ScaleMode, Size, ViewportPlan};

/// Source IDs and target IDs used by this miniport (single path).
pub const SOURCE_ID_0: u32 = 0;
pub const TARGET_ID_0: u32 = 0x100;

/// Firmware-head compat mode (1280x800@60, from `vidpn.rs` WIDTH/HEIGHT).
pub const FIRMWARE_COMPAT_W: u32 = 1280;
pub const FIRMWARE_COMPAT_H: u32 = 800;
pub const FIRMWARE_COMPAT_HZ: u32 = 60;

/// Default fallback set when EDID is absent or corrupt.
pub const DEFAULT_MODES: [(u32, u32, u32); 5] = [
    (640, 480, 60),
    (800, 600, 60),
    (1024, 768, 60),
    (FIRMWARE_COMPAT_W, FIRMWARE_COMPAT_H, FIRMWARE_COMPAT_HZ),
    (1920, 1080, 60),
];

pub const MAX_PLAN_OPS: usize = 24;

/// Pixel formats the source set may offer. WDK `D3DDDIFORMAT` numeric codes
/// are UNVERIFIED and intentionally not encoded here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    A8R8G8B8,
    X8R8G8B8,
    R8G8B8A8,
    A2R10G10B10,
    Fp16,
}

/// Rotation. WDK `D3DKMDT_VIDPN_PRESENT_PATH_ROTATION` numeric codes UNVERIFIED.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rotation {
    Identity,
    Rotate90,
    Rotate180,
    Rotate270,
}

/// Scaling support. WDK scaling-enum numerics UNVERIFIED.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scaling {
    Uninitialized,
    Identity,
    Centered,
    Stretched,
}

/// What went wrong, as a class (NOT numeric NTSTATUS; the KMD maps these).
/// `DescriptorExhausted` covers the explicitly UNVERIFIED numeric
/// descriptor-exhaustion status: the model reports the class and the KMD
/// chooses the status bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VidPnError {
    NullTopology,
    NullInterface,
    InvalidTopology,
    NoCofunctionalModes,
    DescriptorExhausted,
    InvalidArgument,
}

/// Ordered operations the KMD would perform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanOp {
    CreateSourceModeSet {
        source_id: u32,
    },
    AddSourceModes {
        count: u8,
    },
    PinSourceMode {
        index: u8,
    },
    CreateTargetModeSet {
        target_id: u32,
    },
    AddTargetModes {
        count: u8,
    },
    PinTargetMode {
        index: u8,
    },
    CreateMonitorModeSet {
        target_id: u32,
    },
    AddMonitorModes {
        count: u8,
    },
    SetPath {
        source_id: u32,
        target_id: u32,
    },
    SetVisibility {
        visible: bool,
    },
    /// Fix (4): child is AlwaysConnected (never Polled).
    RecordChildPolicy {
        always_connected: bool,
    },
    /// Fix (5): echo of the timing-request inputs.
    RecordTimingRequest {
        target_id: u32,
        input_flags: u32,
    },
    /// Fix (3): zero supplemental modes when monitor set is cofunctional.
    RecordNoSupplemental,
    /// Fix (1/5): topology gate outcome.
    CheckTopology {
        source_id: u32,
        target_id: u32,
    },
}

/// Deterministic plan: fixed array + length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VidPnPlan {
    pub ops: [Option<PlanOp>; MAX_PLAN_OPS],
    pub len: usize,
    pub target_modes: u8,
    pub monitor_modes: u8,
    pub supplemental_modes: u8,
    pub preferred_w: u32,
    pub preferred_h: u32,
    pub preferred_hz: u32,
}

impl VidPnPlan {
    pub const fn empty() -> Self {
        Self {
            ops: [None; MAX_PLAN_OPS],
            len: 0,
            target_modes: 0,
            monitor_modes: 0,
            supplemental_modes: 0,
            preferred_w: 0,
            preferred_h: 0,
            preferred_hz: 0,
        }
    }

    pub fn push(&mut self, op: PlanOp) -> Result<(), VidPnError> {
        if self.len >= MAX_PLAN_OPS {
            return Err(VidPnError::DescriptorExhausted);
        }
        match self.ops.get_mut(self.len) {
            Some(slot) => {
                *slot = Some(op);
                self.len += 1;
                Ok(())
            }
            None => Err(VidPnError::DescriptorExhausted),
        }
    }
}

/// Budget for mode-set creation (stubbed in tests to force exhaustion).
pub trait ModeBudget {
    fn max_source_modes(&self) -> usize;
    fn max_target_modes(&self) -> usize;
    fn max_monitor_modes(&self) -> usize;
}

/// Production budget: everything the parser produced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Unlimited;

impl ModeBudget for Unlimited {
    fn max_source_modes(&self) -> usize {
        8
    }
    fn max_target_modes(&self) -> usize {
        super::mode_list::MAX_MODES
    }
    fn max_monitor_modes(&self) -> usize {
        super::mode_list::MAX_MODES
    }
}

/// Inputs to the recommender. No WDK pointers; plain data only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecommendInputs {
    pub topology_present: bool,
    pub interface_present: bool,
    pub want_source: u32,
    pub want_target: u32,
    pub timing_target: u32,
    pub timing_input_flags: u32,
    pub allow_firmware_compat: bool,
    pub edid_present: bool,
}

/// Fix (4): child policy is AlwaysConnected. `[A]` measured serialized
/// descriptor in `dxgk.rs` says AlwaysConnected; the Polled comment is stale.
pub const fn child_policy_always_connected() -> bool {
    true
}

/// The six documented `D3DKMDT_VIDPN_HW_CAPABILITY` bits
/// (rotation/scaling/cloning/color-convert/linked-output/remote);
/// Reserved bits must be zero [D].
pub const VIDPN_HW_CAP_KNOWN_MASK: u32 = 0x3f;

/// Derive the `DxgkDdiQueryVidPnHwCapability` answer word [D]:
/// a SET bit means the driver emulates that transform in software
/// via the graphics engine; CLEAR means display-pipeline hardware
/// generates it directly. The function reports *hardware*
/// capability, so on this adapter (EVO pipeline generates
/// rotation/scaling/cloning natively, display on-device) the
/// honest word for the implemented emulation set (empty) is 0.
/// Reserved input bits are masked out so the word can never
/// violate the Reserved=0 rule [D].
pub const fn vidpn_hw_capability_word(emulated_mask: u32) -> u32 {
    emulated_mask & VIDPN_HW_CAP_KNOWN_MASK
}

/// Fix (5): decode timing-request inputs (activity/update kinds travel in
/// `input_flags`; exact WDK bit masks UNVERIFIED, echoed opaquely).
pub const fn decode_timing_request(target_id: u32, input_flags: u32) -> PlanOp {
    PlanOp::RecordTimingRequest {
        target_id,
        input_flags,
    }
}

/// Fix (1/5): topology gate. Empty topology => success+TRUE; single
/// 0 -> 0x100 => success+TRUE; second path or wrong endpoints =>
/// `InvalidTopology`; the KMD maps the class to a status.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopologyVerdict {
    Supported,
    InvalidTopology,
}

pub const fn topology_support(
    topology_present: bool,
    path_count: usize,
    source_id: u32,
    target_id: u32,
) -> Result<TopologyVerdict, VidPnError> {
    if !topology_present {
        return Err(VidPnError::NullTopology);
    }
    if path_count == 0 {
        return Ok(TopologyVerdict::Supported);
    }
    if path_count > 1 {
        return Ok(TopologyVerdict::InvalidTopology);
    }
    if source_id == SOURCE_ID_0 && target_id == TARGET_ID_0 {
        Ok(TopologyVerdict::Supported)
    } else {
        Ok(TopologyVerdict::InvalidTopology)
    }
}

fn default_list() -> ModeList {
    let mut list = ModeList::new();
    let mut i = 0;
    while i < DEFAULT_MODES.len() {
        let (w, h, hz) = match DEFAULT_MODES.get(i) {
            Some(&v) => v,
            None => break,
        };
        let preferred = w == FIRMWARE_COMPAT_W && h == FIRMWARE_COMPAT_H;
        list.push(Mode {
            width: w,
            height: h,
            refresh_hz: hz,
            pixel_clock_khz: 0,
            hsync_positive: true,
            vsync_positive: true,
            interlaced: false,
            preferred,
            source: ModeSource::Standard,
        });
        i += 1;
    }
    list
}

fn ensure_firmware_compat(list: &mut ModeList) {
    let mut i = 0;
    let mut found = false;
    while i < list.len() {
        match list.get(i) {
            Some(m) if m.width == FIRMWARE_COMPAT_W && m.height == FIRMWARE_COMPAT_H => {
                found = true;
                break;
            }
            _ => {}
        }
        i += 1;
    }
    if !found {
        list.push(Mode {
            width: FIRMWARE_COMPAT_W,
            height: FIRMWARE_COMPAT_H,
            refresh_hz: FIRMWARE_COMPAT_HZ,
            pixel_clock_khz: 0,
            hsync_positive: true,
            vsync_positive: true,
            interlaced: false,
            preferred: false,
            source: ModeSource::Standard,
        });
    }
}

/// Deterministic functional-VidPN recommender. Pure, heap-free, no panics:
/// every bounds failure returns `Err` instead of indexing out of range.
pub fn recommend_functional_vidpn<B: ModeBudget>(
    budget: &B,
    inputs: &RecommendInputs,
    base: Option<&BaseBlock>,
    cta: Option<&CtaBlock>,
) -> Result<(VidPnPlan, ModeList), VidPnError> {
    // Fix (2): strict enum — null topology/interface is an error, never a
    // silent success with empty sets.
    if !inputs.topology_present {
        return Err(VidPnError::NullTopology);
    }
    if !inputs.interface_present {
        return Err(VidPnError::NullInterface);
    }
    // Fix (1/5): wrong endpoints are invalid before any mode work.
    if inputs.want_source != SOURCE_ID_0 || inputs.want_target != TARGET_ID_0 {
        return Err(VidPnError::InvalidTopology);
    }

    // Mode source: EDID when present, else the default set (covers corrupt
    // EDID: the caller passes None after a parse failure).
    let mut modes = match (inputs.edid_present, base) {
        (true, Some(b)) => build_from_edid(b, cta),
        _ => default_list(),
    };
    if inputs.allow_firmware_compat {
        ensure_firmware_compat(&mut modes);
    }
    if modes.is_empty() {
        return Err(VidPnError::NoCofunctionalModes);
    }

    // Fix (3): supplemental policy — zero when the monitor set already has
    // a cofunctional mode; the KMD logs RecordNoSupplemental (KdNoMon).
    let supplemental: u8 = 0;

    // Budgets bound the advertised sets (stubbed small in exhaustion tests).
    let take_target = modes.len().min(budget.max_target_modes());
    let take_monitor = modes.len().min(budget.max_monitor_modes());
    if take_target == 0 || take_monitor == 0 {
        return Err(VidPnError::DescriptorExhausted);
    }
    if take_target < modes.len() || take_monitor < modes.len() {
        return Err(VidPnError::DescriptorExhausted);
    }

    let mut plan = VidPnPlan::empty();
    plan.push(PlanOp::RecordChildPolicy {
        always_connected: child_policy_always_connected(),
    })?;
    plan.push(decode_timing_request(
        inputs.timing_target,
        inputs.timing_input_flags,
    ))?;
    plan.push(PlanOp::CheckTopology {
        source_id: inputs.want_source,
        target_id: inputs.want_target,
    })?;
    plan.push(PlanOp::CreateSourceModeSet {
        source_id: SOURCE_ID_0,
    })?;
    plan.push(PlanOp::AddSourceModes { count: 1 })?;
    plan.push(PlanOp::PinSourceMode { index: 0 })?;
    plan.push(PlanOp::CreateTargetModeSet {
        target_id: TARGET_ID_0,
    })?;
    plan.push(PlanOp::AddTargetModes {
        count: take_target.min(255) as u8,
    })?;
    plan.push(PlanOp::PinTargetMode { index: 0 })?;
    plan.push(PlanOp::CreateMonitorModeSet {
        target_id: TARGET_ID_0,
    })?;
    plan.push(PlanOp::AddMonitorModes {
        count: take_monitor.min(255) as u8,
    })?;
    plan.push(PlanOp::SetPath {
        source_id: SOURCE_ID_0,
        target_id: TARGET_ID_0,
    })?;
    plan.push(PlanOp::SetVisibility { visible: true })?;
    plan.push(PlanOp::RecordNoSupplemental)?;

    if take_target > 255 || take_monitor > 255 {
        return Err(VidPnError::DescriptorExhausted);
    }
    plan.target_modes = take_target as u8;
    plan.monitor_modes = take_monitor as u8;
    plan.supplemental_modes = supplemental;
    if let Some(pref) = modes.preferred() {
        plan.preferred_w = pref.width;
        plan.preferred_h = pref.height;
        plan.preferred_hz = pref.refresh_hz;
    }
    Ok((plan, modes))
}

/// Stable byte encoding of a plan for determinism checks.
pub fn encode_plan(plan: &VidPnPlan, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < plan.len {
        let op = match plan.ops.get(i) {
            Some(Some(o)) => *o,
            _ => break,
        };
        let (tag, a, b) = plan_op_code(&op);
        pos = push_u32(out, pos, tag);
        pos = push_u32(out, pos, a);
        pos = push_u32(out, pos, b);
        i += 1;
    }
    pos
}

fn plan_op_code(op: &PlanOp) -> (u32, u32, u32) {
    match *op {
        PlanOp::CreateSourceModeSet { source_id } => (1, source_id, 0),
        PlanOp::AddSourceModes { count } => (2, count as u32, 0),
        PlanOp::PinSourceMode { index } => (3, index as u32, 0),
        PlanOp::CreateTargetModeSet { target_id } => (4, target_id, 0),
        PlanOp::AddTargetModes { count } => (5, count as u32, 0),
        PlanOp::PinTargetMode { index } => (6, index as u32, 0),
        PlanOp::CreateMonitorModeSet { target_id } => (7, target_id, 0),
        PlanOp::AddMonitorModes { count } => (8, count as u32, 0),
        PlanOp::SetPath {
            source_id,
            target_id,
        } => (9, source_id, target_id),
        PlanOp::SetVisibility { visible } => (10, visible as u32, 0),
        PlanOp::RecordChildPolicy { always_connected } => (11, always_connected as u32, 0),
        PlanOp::RecordTimingRequest {
            target_id,
            input_flags,
        } => (12, target_id, input_flags),
        PlanOp::RecordNoSupplemental => (13, 0, 0),
        PlanOp::CheckTopology {
            source_id,
            target_id,
        } => (14, source_id, target_id),
    }
}

fn push_u32_le(out: &mut [u8], pos: usize, v: u32) -> usize {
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

fn push_u32(out: &mut [u8], pos: usize, v: u32) -> usize {
    push_u32_le(out, pos, v)
}

/// Store-slice VidPN scaling mapping (WI-6): translates the requested
/// `vidpn_model::Scaling` into the pure scaler viewport planner.
///
/// WDK scaling-enum numerics are UNVERIFIED (OPEN-Q9): an unambiguous
/// integer-scaling request is therefore not decoded here and falls into the
/// same fail-closed `AspectFit` path as an uninitialized/unknown request,
/// producing `integer_factor: None` (never claiming integer/nearest-neighbor
/// semantics). `Identity` is only meaningful when source == target size
/// (1:1 centered); any other request is refused with `SourceExceedsTarget`
/// rather than silently scaling. Rotation x integer combos are deferred.
pub fn plan_scaling_viewport(
    scaling: Scaling,
    source: Size,
    target: Size,
) -> Result<ViewportPlan, ScaleError> {
    let mode = match scaling {
        Scaling::Stretched => ScaleMode::Stretched,
        Scaling::Centered => ScaleMode::Centered,
        Scaling::Identity => {
            if source.width == target.width && source.height == target.height {
                ScaleMode::Centered
            } else {
                return Err(ScaleError::SourceExceedsTarget);
            }
        }
        // Integer/unknown request: fail-closed AspectFit with no integer claim.
        Scaling::Uninitialized => ScaleMode::AspectFit,
    };
    plan_viewport(mode, source, target)
}

/// Pure CommitVidPn store-transition decision (WI-9): clear-then-plan for
/// the incoming mode. A powered-off path never plans (returns `None`); a
/// missing/unavailable target native size or a planner error also yields
/// `None`, never the previous mode's viewport. Callers assign the whole
/// `Option` (diagnostic store pre-G5; nothing programs).
pub fn plan_commit_viewport(
    source: Size,
    target_native: Option<Size>,
    powered_off: bool,
    scaling: Scaling,
) -> Option<ViewportPlan> {
    if powered_off {
        return None;
    }
    let target = target_native?;
    plan_scaling_viewport(scaling, source, target).ok()
}

#[cfg(test)]
#[path = "vidpn_model/tests.rs"]
mod tests;
