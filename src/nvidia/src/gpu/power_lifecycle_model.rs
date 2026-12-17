//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` GPU + display power,
//! sleep-resume, stop-device, and TDR teardown lifecycle model.
//!
//! Deterministic state machine for the WDDM adapter lifecycle
//! (`DdiStartDevice`, `DdiSetPowerState(D3/D0)`, `DdiStopDevice`,
//! `DdiNotifySurpriseRemoval`, `DdiResetFromTimeout`/`DdiRestartFromTimeout`)
//! with ordered bring-up / strict reverse-order teardown plans across
//! subsystems, quiescent-drain rules, display save/blank/restore, and a
//! surprise-removal no-MMIO invariant.
//!
//! Zero WDK pointers, zero MMIO, zero heap, zero unchecked indexing.
//! Every numeric WDK status/IRP value is excluded by design; failures are
//! plain error classes the KMD maps. WDK public-doc pages cited by name:
//! `DxgkDdiStartDevice`, `DxgkDdiSetPowerState`, `DxgkDdiStopDevice`,
//! `DxgkDdiNotifySurpriseRemoval`, `DxgkDdiResetFromTimeout`,
//! `DxgkDdiRestartFromTimeout`.
//!
//! Evidence: every row `[A]` static analysis only. No VM/HW execution.

pub const MAX_LIFECYCLE_STEPS: usize = 16;
pub const DRAIN_TIMEOUT_MS: u32 = 5_000;

/// Adapter lifecycle states.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleState {
    Uninitialized,
    Starting,
    RunningD0,
    TransitioningD3,
    SleepingD3,
    ResumingD0,
    Stopping,
    Stopped,
    SurpriseRemoved,
    TdrResetting,
}

/// DDI-level events driving the machine. Completion events model the OS
/// finishing an asynchronous phase (power IRP, stop drain).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleEvent {
    StartDevice,
    StartComplete,
    SetPowerD3,
    SetPowerD0,
    PowerComplete,
    StopDevice,
    StopComplete,
    SurpriseRemoval,
    TdrReset,
    TdrRestart,
}

/// Transition failures (NOT numeric NTSTATUS; the KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleError {
    BadTransition,
    PlanOverflow,
}

/// Decoded `POWER_ACTION` values from the public Microsoft Learn
/// `POWER_ACTION` page (`wdm.h`, `ne-wdm-power_action`), in enum order:
/// `PowerActionNone=0`, `PowerActionReserved=1`, `PowerActionSleep=2`,
/// `PowerActionHibernate=3`, `PowerActionShutdown=4`,
/// `PowerActionShutdownReset=5`, `PowerActionShutdownOff=6`,
/// `PowerActionWarmEject=7`, `PowerActionDisplayOff=8`. Raw 0 keeps the
/// WI-06 variant name `PowerActionUnspecified` (the public enum calls it
/// `PowerActionNone`); any other raw value is `Unknown(raw)`, never a
/// nearest match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerActionKind {
    PowerActionUnspecified,
    PowerActionReserved,
    PowerActionSleep,
    PowerActionHibernate,
    PowerActionShutdown,
    PowerActionShutdownReset,
    PowerActionShutdownOff,
    PowerActionWarmEject,
    PowerActionDisplayOff,
    Unknown(u32),
}

/// Decode a raw `POWER_ACTION` value. Total and fail-closed: unknown
/// values keep the raw value in `Unknown(raw)`.
pub const fn decode_power_action(raw: u32) -> PowerActionKind {
    match raw {
        0 => PowerActionKind::PowerActionUnspecified,
        1 => PowerActionKind::PowerActionReserved,
        2 => PowerActionKind::PowerActionSleep,
        3 => PowerActionKind::PowerActionHibernate,
        4 => PowerActionKind::PowerActionShutdown,
        5 => PowerActionKind::PowerActionShutdownReset,
        6 => PowerActionKind::PowerActionShutdownOff,
        7 => PowerActionKind::PowerActionWarmEject,
        8 => PowerActionKind::PowerActionDisplayOff,
        other => PowerActionKind::Unknown(other),
    }
}

/// High-bit flag used when packing an unknown action raw value into a
/// klog word; named action values use codes 0..=8 directly.
pub const POWER_ACTION_UNKNOWN_LOG_BIT: u64 = 1 << 63;

impl PowerActionKind {
    /// Stable numeric klog code (named values 0..=8; `Unknown(raw)` is
    /// `POWER_ACTION_UNKNOWN_LOG_BIT | raw`). Documentation only: never
    /// used to drive power behaviour.
    pub const fn log_code(self) -> u64 {
        match self {
            Self::PowerActionUnspecified => 0,
            Self::PowerActionReserved => 1,
            Self::PowerActionSleep => 2,
            Self::PowerActionHibernate => 3,
            Self::PowerActionShutdown => 4,
            Self::PowerActionShutdownReset => 5,
            Self::PowerActionShutdownOff => 6,
            Self::PowerActionWarmEject => 7,
            Self::PowerActionDisplayOff => 8,
            Self::Unknown(raw) => POWER_ACTION_UNKNOWN_LOG_BIT | raw as u64,
        }
    }
}

/// `DeviceUid` classification for `DxgkDdiSetPowerState`: the adapter
/// itself uses `DISPLAY_ADAPTER_HW_ID` (`video.h`, mirrored in
/// `nv_win_abi::wddm_args::DISPLAY_ADAPTER_HW_ID`); every other value is
/// a child-device UID preserved verbatim in `Other(uid)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceUidKind {
    IsDisplayAdapterHwId,
    Other(u32),
}

/// Decode a raw `DeviceUid`.
pub const fn decode_device_uid(uid: u32) -> DeviceUidKind {
    if uid == nv_win_abi::wddm_args::DISPLAY_ADAPTER_HW_ID {
        DeviceUidKind::IsDisplayAdapterHwId
    } else {
        DeviceUidKind::Other(uid)
    }
}

/// High-bit flag used when packing a child UID into a klog word; adapter
/// UID uses code 0 and child UID is `DEVICE_UID_OTHER_LOG_BIT | uid`.
pub const DEVICE_UID_OTHER_LOG_BIT: u64 = 1 << 63;

impl DeviceUidKind {
    /// Stable numeric klog code for the decoded UID kind.
    pub const fn log_code(self) -> u64 {
        match self {
            Self::IsDisplayAdapterHwId => 0,
            Self::Other(uid) => DEVICE_UID_OTHER_LOG_BIT | uid as u64,
        }
    }
}

/// Decoded decision inputs of `DxgkDdiSetPowerState` (log-only; no
/// branch in the handler may depend on these fields). `device_state_raw`
/// stays raw; existing `wddm_state` range handling is unchanged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerDecisionFields {
    pub action: PowerActionKind,
    pub uid: DeviceUidKind,
    pub device_state_raw: u32,
}

/// Decode the three SetPowerState inputs into decision fields.
pub const fn decode_power_decision(
    raw_action: u32,
    uid: u32,
    device_state_raw: u32,
) -> PowerDecisionFields {
    PowerDecisionFields {
        action: decode_power_action(raw_action),
        uid: decode_device_uid(uid),
        device_state_raw,
    }
}

/// One ordered lifecycle operation. Zero hardware touch: the KMD executes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LifecycleStep {
    // Bring-up (strict order below; teardown is its exact reverse).
    MapPciBars,
    EnableInterrupts,
    BootGspRm,
    InitVidMm,
    InitFences,
    InitChannels,
    InitVidSch,
    InitDisplayEvo,
    // Quiescence and power.
    QuiesceSubmissions,
    DrainFences { timeout_ms: u32 },
    ForcePreempt,
    AbandonFences,
    SaveHeadState,
    BlankHeads,
    PowerDownToD3,
    PowerUpToD0,
    RestoreHeadState,
    UnblankHeads,
    ResumeSubmissions,
    // Teardown (strict reverse of bring-up).
    TeardownDisplay,
    TeardownChannels,
    TeardownVidMm,
    TeardownGspRm,
    DisableInterrupts,
    UnmapBars,
    // TDR + removal bookkeeping (CPU-side only).
    ResetGspRm,
    ReinitializeChannels,
    ReleaseCpuState,
    NotifyOsStopped,
}

impl LifecycleStep {
    /// True when executing the step needs a live GPU (register/RM/firmware
    /// access of any kind). The surprise-removal plan must contain no such
    /// step (see `plan_for_event` + the invariant test).
    pub const fn requires_gpu(self) -> bool {
        !matches!(
            self,
            Self::MapPciBars
                | Self::UnmapBars
                | Self::QuiesceSubmissions
                | Self::DrainFences { .. }
                | Self::ForcePreempt
                | Self::AbandonFences
                | Self::ReleaseCpuState
                | Self::NotifyOsStopped
                | Self::ResumeSubmissions
        )
    }
}

/// Ordered step plan: fixed array + length, byte-encodable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LifecyclePlan {
    pub steps: [Option<LifecycleStep>; MAX_LIFECYCLE_STEPS],
    pub len: usize,
}

impl LifecyclePlan {
    pub const fn empty() -> Self {
        Self {
            steps: [None; MAX_LIFECYCLE_STEPS],
            len: 0,
        }
    }

    pub fn push(&mut self, step: LifecycleStep) -> Result<(), LifecycleError> {
        if self.len >= MAX_LIFECYCLE_STEPS {
            return Err(LifecycleError::PlanOverflow);
        }
        match self.steps.get_mut(self.len) {
            Some(slot) => {
                *slot = Some(step);
                self.len += 1;
                Ok(())
            }
            None => Err(LifecycleError::PlanOverflow),
        }
    }
}

/// Bring-up order: PCI/interrupts -> GSP-RM -> VidMm/fences -> channels ->
/// display. Teardown is its strict reverse (see `teardown_steps`).
const BRING_UP: [LifecycleStep; 8] = [
    LifecycleStep::MapPciBars,
    LifecycleStep::EnableInterrupts,
    LifecycleStep::BootGspRm,
    LifecycleStep::InitVidMm,
    LifecycleStep::InitFences,
    LifecycleStep::InitChannels,
    LifecycleStep::InitVidSch,
    LifecycleStep::InitDisplayEvo,
];

/// Subsystem tag for order checks: PCI/interrupts = 1, GSP-RM = 2,
/// VidMm/fences = 3, channels/VidSch = 4, display/EVO = 5, other = 0.
/// Teardown must emit these tags in the strict reverse of bring-up.
pub const fn subsystem(step: LifecycleStep) -> u8 {
    match step {
        LifecycleStep::MapPciBars
        | LifecycleStep::EnableInterrupts
        | LifecycleStep::DisableInterrupts
        | LifecycleStep::UnmapBars => 1,
        LifecycleStep::BootGspRm | LifecycleStep::TeardownGspRm | LifecycleStep::ResetGspRm => 2,
        LifecycleStep::InitVidMm | LifecycleStep::InitFences | LifecycleStep::TeardownVidMm => 3,
        LifecycleStep::InitChannels
        | LifecycleStep::InitVidSch
        | LifecycleStep::TeardownChannels
        | LifecycleStep::ReinitializeChannels => 4,
        LifecycleStep::InitDisplayEvo
        | LifecycleStep::TeardownDisplay
        | LifecycleStep::SaveHeadState
        | LifecycleStep::BlankHeads
        | LifecycleStep::RestoreHeadState
        | LifecycleStep::UnblankHeads => 5,
        _ => 0,
    }
}

fn push_bring_up(plan: &mut LifecyclePlan) -> Result<(), LifecycleError> {
    let mut i = 0;
    while i < BRING_UP.len() {
        match BRING_UP.get(i) {
            Some(&s) => plan.push(s)?,
            None => return Err(LifecycleError::PlanOverflow),
        }
        i += 1;
    }
    Ok(())
}

fn push_teardown(plan: &mut LifecyclePlan) -> Result<(), LifecycleError> {
    plan.push(LifecycleStep::TeardownDisplay)?;
    plan.push(LifecycleStep::TeardownChannels)?;
    plan.push(LifecycleStep::TeardownVidMm)?;
    plan.push(LifecycleStep::TeardownGspRm)?;
    plan.push(LifecycleStep::DisableInterrupts)?;
    plan.push(LifecycleStep::UnmapBars)?;
    Ok(())
}

/// Quiescent drain before stop/D3: bounded fence wait, then forced
/// preemption + abandonment when hung. This is the plan the shutdown-hang
/// investigation executes first: a hang here (rather than past it) means
/// the GPU never went idle.
pub fn plan_quiesce(plan: &mut LifecyclePlan, timeout_ms: u32) -> Result<(), LifecycleError> {
    plan.push(LifecycleStep::QuiesceSubmissions)?;
    plan.push(LifecycleStep::DrainFences { timeout_ms })?;
    plan.push(LifecycleStep::ForcePreempt)?;
    plan.push(LifecycleStep::AbandonFences)?;
    Ok(())
}

/// Display suspend across D3: save head state, then blank.
pub fn plan_display_suspend(plan: &mut LifecyclePlan) -> Result<(), LifecycleError> {
    plan.push(LifecycleStep::SaveHeadState)?;
    plan.push(LifecycleStep::BlankHeads)?;
    plan.push(LifecycleStep::PowerDownToD3)?;
    Ok(())
}

/// Display resume across D0: power up, restore, unblank, resume.
pub fn plan_display_resume(plan: &mut LifecyclePlan) -> Result<(), LifecycleError> {
    plan.push(LifecycleStep::PowerUpToD0)?;
    plan.push(LifecycleStep::RestoreHeadState)?;
    plan.push(LifecycleStep::UnblankHeads)?;
    plan.push(LifecycleStep::ResumeSubmissions)?;
    Ok(())
}

/// Surprise-removal plan: CPU-side bookkeeping only. By construction no
/// emitted step may require the GPU (invariant test enforces this).
pub fn plan_surprise_removal(plan: &mut LifecyclePlan) -> Result<(), LifecycleError> {
    plan.push(LifecycleStep::QuiesceSubmissions)?;
    plan.push(LifecycleStep::AbandonFences)?;
    plan.push(LifecycleStep::ReleaseCpuState)?;
    plan.push(LifecycleStep::NotifyOsStopped)?;
    Ok(())
}

/// TDR reset plan: preempt, abandon, reset GSP-RM, rebuild channels.
pub fn plan_tdr_reset(plan: &mut LifecyclePlan) -> Result<(), LifecycleError> {
    plan.push(LifecycleStep::ForcePreempt)?;
    plan.push(LifecycleStep::AbandonFences)?;
    plan.push(LifecycleStep::ResetGspRm)?;
    plan.push(LifecycleStep::ReinitializeChannels)?;
    plan.push(LifecycleStep::RestoreHeadState)?;
    Ok(())
}

/// New submissions are accepted only in `RunningD0`: once Stopping,
/// in D3, surprise-removed, or resetting, the KMD must reject at the DDI.
pub const fn submissions_allowed(state: LifecycleState) -> bool {
    matches!(state, LifecycleState::RunningD0)
}

/// One deterministic transition: event + state -> (new state, plan).
pub fn transition(
    state: LifecycleState,
    event: LifecycleEvent,
) -> Result<(LifecycleState, LifecyclePlan), LifecycleError> {
    let mut plan = LifecyclePlan::empty();
    match (state, event) {
        (LifecycleState::Uninitialized, LifecycleEvent::StartDevice) => {
            push_bring_up(&mut plan)?;
            Ok((LifecycleState::Starting, plan))
        }
        (LifecycleState::Starting, LifecycleEvent::StartComplete) => {
            Ok((LifecycleState::RunningD0, plan))
        }
        (LifecycleState::RunningD0, LifecycleEvent::SetPowerD3) => {
            plan_quiesce(&mut plan, DRAIN_TIMEOUT_MS)?;
            plan_display_suspend(&mut plan)?;
            Ok((LifecycleState::TransitioningD3, plan))
        }
        (LifecycleState::TransitioningD3, LifecycleEvent::PowerComplete) => {
            Ok((LifecycleState::SleepingD3, plan))
        }
        (LifecycleState::SleepingD3, LifecycleEvent::SetPowerD0) => {
            plan_display_resume(&mut plan)?;
            Ok((LifecycleState::ResumingD0, plan))
        }
        (LifecycleState::ResumingD0, LifecycleEvent::PowerComplete) => {
            Ok((LifecycleState::RunningD0, plan))
        }
        // Idempotent power requests: already there -> no work.
        (LifecycleState::SleepingD3, LifecycleEvent::SetPowerD3) => {
            Ok((LifecycleState::SleepingD3, plan))
        }
        (LifecycleState::RunningD0, LifecycleEvent::SetPowerD0) => {
            Ok((LifecycleState::RunningD0, plan))
        }
        (LifecycleState::RunningD0, LifecycleEvent::StopDevice)
        | (LifecycleState::SleepingD3, LifecycleEvent::StopDevice)
        | (LifecycleState::TdrResetting, LifecycleEvent::StopDevice) => {
            plan_quiesce(&mut plan, DRAIN_TIMEOUT_MS)?;
            push_teardown(&mut plan)?;
            plan.push(LifecycleStep::NotifyOsStopped)?;
            Ok((LifecycleState::Stopping, plan))
        }
        (LifecycleState::Stopping, LifecycleEvent::StopComplete) => {
            Ok((LifecycleState::Stopped, plan))
        }
        (LifecycleState::RunningD0, LifecycleEvent::TdrReset) => {
            plan_tdr_reset(&mut plan)?;
            Ok((LifecycleState::TdrResetting, plan))
        }
        (LifecycleState::TdrResetting, LifecycleEvent::TdrRestart) => {
            plan.push(LifecycleStep::UnblankHeads)?;
            plan.push(LifecycleStep::ResumeSubmissions)?;
            Ok((LifecycleState::RunningD0, plan))
        }
        // Surprise removal wins from any live state.
        (
            LifecycleState::Starting
            | LifecycleState::RunningD0
            | LifecycleState::TransitioningD3
            | LifecycleState::SleepingD3
            | LifecycleState::ResumingD0
            | LifecycleState::Stopping
            | LifecycleState::TdrResetting,
            LifecycleEvent::SurpriseRemoval,
        ) => {
            plan_surprise_removal(&mut plan)?;
            Ok((LifecycleState::SurpriseRemoved, plan))
        }
        _ => Err(LifecycleError::BadTransition),
    }
}

/// Stable byte encoding of a plan for determinism checks.
pub fn encode_plan(plan: &LifecyclePlan, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < plan.len {
        let step = match plan.steps.get(i) {
            Some(Some(s)) => *s,
            _ => break,
        };
        let (tag, arg) = step_code(&step);
        pos = push_u32(out, pos, tag);
        pos = push_u32(out, pos, arg);
        i += 1;
    }
    pos
}

fn step_code(step: &LifecycleStep) -> (u32, u32) {
    match *step {
        LifecycleStep::MapPciBars => (1, 0),
        LifecycleStep::EnableInterrupts => (2, 0),
        LifecycleStep::BootGspRm => (3, 0),
        LifecycleStep::InitVidMm => (4, 0),
        LifecycleStep::InitFences => (5, 0),
        LifecycleStep::InitChannels => (6, 0),
        LifecycleStep::InitVidSch => (7, 0),
        LifecycleStep::InitDisplayEvo => (8, 0),
        LifecycleStep::QuiesceSubmissions => (9, 0),
        LifecycleStep::DrainFences { timeout_ms } => (10, timeout_ms),
        LifecycleStep::ForcePreempt => (11, 0),
        LifecycleStep::AbandonFences => (12, 0),
        LifecycleStep::SaveHeadState => (13, 0),
        LifecycleStep::BlankHeads => (14, 0),
        LifecycleStep::PowerDownToD3 => (15, 0),
        LifecycleStep::PowerUpToD0 => (16, 0),
        LifecycleStep::RestoreHeadState => (17, 0),
        LifecycleStep::UnblankHeads => (18, 0),
        LifecycleStep::ResumeSubmissions => (19, 0),
        LifecycleStep::TeardownDisplay => (20, 0),
        LifecycleStep::TeardownChannels => (21, 0),
        LifecycleStep::TeardownVidMm => (22, 0),
        LifecycleStep::TeardownGspRm => (23, 0),
        LifecycleStep::DisableInterrupts => (24, 0),
        LifecycleStep::UnmapBars => (25, 0),
        LifecycleStep::ResetGspRm => (26, 0),
        LifecycleStep::ReinitializeChannels => (27, 0),
        LifecycleStep::ReleaseCpuState => (28, 0),
        LifecycleStep::NotifyOsStopped => (29, 0),
    }
}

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

#[cfg(test)]
#[path = "power_lifecycle_model/tests.rs"]
mod tests;
