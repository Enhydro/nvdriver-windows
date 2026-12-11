//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` GPU master-enable, PTIMER,
//! WPR/GFW boot-gate, and engine-reset ordering model.
//!
//! Zero MMIO/I/O, zero heap, zero unchecked indexing. All register writes are
//! emitted as plain data ([`BarStep`]); the KMD executes them.
//!
//! Clean-room open-source / repo provenance (read-only):
//! - `linux-nouveau/.../nvkm/subdev/mc/nv04.c:36-45` (`NV_PMC_ENABLE 0x200`
//!   mask disable/enable + readback)
//! - `linux-nouveau/.../nvkm/subdev/mc/ga100.c:37-47,64` (`NV_PMC_DEVICE_ENABLE
//!   0x600` mask enable/disable/enabled + two readbacks; `ga100_mc_init`
//!   writes `0xffffffff` to `0x200` and `0x600`)
//! - `linux-nouveau/.../nvkm/subdev/mc/gp10b.c:30` (`0x200 = 0xffffffff`,
//!   "everything on")
//! - `linux-nouveau/.../nvkm/subdev/mc/gk104.c:35-47` (Kepler per-engine
//!   reset masks: `DISP 0x04000000`, `FIFO 0x00000100`, `BUS 0x10000000`,
//!   `FB 0x08002000`, `LTC 0x02000000`, `PMU 0x01000000`, `TIMER 0x00100000`)
//! - `linux-nouveau/.../nvkm/subdev/mc/gf100.c:44` (`GR 0x00001000`)
//! - `linux-nouveau/.../nvkm/subdev/mc/gp100.c:30,40`
//!   (`DISP 0x04000000`, `TIMER 0x00100000` on Pascal)
//! - `linux-nouveau/.../nvkm/subdev/timer/nv04.c:44-53` (hi-lo-hi `TIME_1` /
//!   `TIME_0` / `TIME_1` retry-stable 64-bit read)
//! - `linux-nouveau/.../nvkm/subdev/timer/regsnv04.h:6-7`
//!   (`TIME_0 0x009400`, `TIME_1 0x009410`)
//! - `linux-nouveau/.../nvkm/subdev/top/ga100.c:74-82` (Ampere engine reset
//!   vocabulary: `GR`, `SEC2`, `NVENC`, `NVDEC`, `CE`, `GSP`, `NVJPG`, `OFA`)
//! - `linux-nouveau/.../nvkm/subdev/gsp/fwsec.c:353-371` (WPR2 region
//!   readback vocabulary, `0x1fa824`/`0x1fa828`)
//! - Repo contracts: `chip_arch.rs` (`ArchFamily`, `is_pre_gsp`,
//!   `requires_gsp`, `live_gsp_boot_supported`), `ga10x_wpr_meta.rs`
//!   (`VERIFIED`), `power_lifecycle_model.rs` (`LifecycleState`,
//!   `LifecycleStep`, `LifecyclePlan`), `pre_gsp_exec_model.rs`
//!   (Pre-GSP fallback vocabulary).
//!
//! Anything beyond the lines cited above — exact numeric per-engine
//! `NV_PMC_DEVICE_ENABLE` (`0x600`) bit IDs on uninspected SKUs, PTIMER tick
//! rate, live firmware behavior — is explicitly UNVERIFIED; see
//! `docs/BAR_ENGINE_INIT_MODEL.md`.

#[cfg(test)]
mod tests;

use super::chip_arch::ArchFamily;
use super::power_lifecycle_model::{LifecyclePlan, LifecycleState, LifecycleStep};

// ---------------------------------------------------------------------------
// Verified register addresses (open-source provenance in the header docs)
// ---------------------------------------------------------------------------

/// Legacy master enable/reset register (`nv04.c:36-45`, `ga100.c:64`).
pub const NV_PMC_ENABLE: u32 = 0x0000_0200;
/// Ampere+ per-device engine enable register (`ga100.c:37-47`).
pub const NV_PMC_DEVICE_ENABLE: u32 = 0x0000_0600;
/// Legacy "everything on" init value (`ga100.c:64`, `gp10b.c:30`).
pub const PMC_ENABLE_ALL: u32 = 0xffff_ffff;
/// PTIMER low 32 bits (`regsnv04.h:6`).
pub const NV_PTIMER_TIME_0: u32 = 0x0000_9400;
/// PTIMER high 32 bits (`regsnv04.h:7`).
pub const NV_PTIMER_TIME_1: u32 = 0x0000_9410;
/// Maximum hi-lo-hi PTIMER stabilization retries before fail-closed.
pub const MAX_TIMER_RETRIES: usize = 8;
/// Maximum steps in a BAR init/reset plan.
pub const MAX_BAR_STEPS: usize = 48;
/// Maximum per-plan engine reset requests.
pub const MAX_ENGINE_RESETS: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarError {
    InvalidArgument,
    UnknownEngine,
    MissingMask,
    TableFull,
    PlanCapacityExceeded,
    BufferTooSmall,
    UnstableTimerRead,
    WprNotReady,
    UnsupportedArch,
    BadLifecycleState,
    ArithmeticOverflow,
}

/// Engines addressable by the reset/enable model.
///
/// Numeric enable-bit IDs are caller-provided for Ampere+ (UNVERIFIED on
/// uninspected SKUs); only the legacy `NV_PMC_ENABLE` subset in
/// [`verified_legacy_mask`] carries verified values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineId {
    Pgraph,
    Fifo,
    Disp,
    Timer,
    Bus,
    Fb,
    Ltc,
    Pmu,
    Ce(u8),
    Nvdec,
    Nvenc,
    Gsp,
    Sec2,
}

impl EngineId {
    pub const fn is_copy(self) -> bool {
        matches!(self, Self::Ce(_))
    }
}

/// Verified legacy (`NV_PMC_ENABLE 0x200`) reset masks.
///
/// Values cited to `gk104.c:35-47`, `gf100.c:44`, `gp100.c:30,40`.
/// Engines without a verified mask in the inspected open sources return
/// `Err(UnknownEngine)` (their bit IDs are UNVERIFIED).
pub const fn verified_legacy_mask(engine: EngineId) -> Result<u32, BarError> {
    match engine {
        EngineId::Pgraph => Ok(0x0000_1000),
        EngineId::Fifo => Ok(0x0000_0100),
        EngineId::Disp => Ok(0x0400_0000),
        EngineId::Timer => Ok(0x0010_0000),
        EngineId::Bus => Ok(0x1000_0000),
        EngineId::Fb => Ok(0x0800_2000),
        EngineId::Ltc => Ok(0x0200_0000),
        EngineId::Pmu => Ok(0x0100_0000),
        EngineId::Ce(_) | EngineId::Nvdec | EngineId::Nvenc | EngineId::Gsp | EngineId::Sec2 => {
            Err(BarError::UnknownEngine)
        }
    }
}

/// One caller-described engine reset: the Ampere+ `0x600` mask is
/// caller-provided (UNVERIFIED on uninspected SKUs) and must be nonzero.
/// The legacy path ignores this field (verified table used) but still
/// requires nonzero so a missing Ampere+ mask cannot silently become zero.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineResetRequest {
    pub engine: EngineId,
    pub device_enable_mask: u32,
}

impl EngineResetRequest {
    pub const fn new(engine: EngineId, device_enable_mask: u32) -> Result<Self, BarError> {
        if device_enable_mask == 0 {
            return Err(BarError::MissingMask);
        }
        if let EngineId::Ce(idx) = engine {
            if idx >= 10 {
                return Err(BarError::InvalidArgument);
            }
        }
        Ok(Self {
            engine,
            device_enable_mask,
        })
    }
}

/// One BAR-domain init/reset action (plan only, no MMIO).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarStep {
    None,
    /// Masked register write: `reg = (reg & !mask) | (value & mask)`.
    MaskedWrite {
        addr: u32,
        mask: u32,
        value: u32,
    },
    /// MMIO readback (posts the preceding write).
    Readback {
        addr: u32,
    },
    /// Reset one engine via its enable mask on the active PMC register.
    ResetEngine {
        mask: u32,
    },
    /// Re-enable one engine via its enable mask.
    EnableEngine {
        mask: u32,
    },
    /// Stall `ticks` PTIMER ticks (KMD-implemented delay).
    StallTicks {
        ticks: u64,
    },
    /// Verify the PTIMER advances (KMD compares two timer reads).
    VerifyTimer,
}

/// Ordered, deterministic BAR init/reset plan over fixed storage.
pub struct BarInitPlan {
    pub steps: [BarStep; MAX_BAR_STEPS],
    pub len: usize,
}

impl BarInitPlan {
    pub const fn empty() -> Self {
        Self {
            steps: [BarStep::None; MAX_BAR_STEPS],
            len: 0,
        }
    }

    pub fn clear(&mut self) {
        self.steps.fill(BarStep::None);
        self.len = 0;
    }

    pub fn push(&mut self, step: BarStep) -> Result<(), BarError> {
        let slot = self
            .steps
            .get_mut(self.len)
            .ok_or(BarError::PlanCapacityExceeded)?;
        *slot = step;
        self.len += 1;
        Ok(())
    }

    pub fn as_slice(&self) -> &[BarStep] {
        self.steps.get(..self.len).unwrap_or(&[])
    }
}

impl Default for BarInitPlan {
    fn default() -> Self {
        Self::empty()
    }
}

/// Which PMC register a plan targets for an architecture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PmcRegister {
    /// Legacy `NV_PMC_ENABLE 0x200` (Maxwell/Pascal/Volta/Turing).
    Legacy,
    /// `NV_PMC_DEVICE_ENABLE 0x600` (Ampere and newer).
    DeviceEnable,
}

impl PmcRegister {
    pub const fn addr(self) -> u32 {
        match self {
            Self::Legacy => NV_PMC_ENABLE,
            Self::DeviceEnable => NV_PMC_DEVICE_ENABLE,
        }
    }

    pub const fn for_arch(family: ArchFamily) -> Self {
        match family {
            ArchFamily::Maxwell1
            | ArchFamily::Maxwell2
            | ArchFamily::Pascal
            | ArchFamily::Volta
            | ArchFamily::Turing => Self::Legacy,
            ArchFamily::Ampere
            | ArchFamily::Hopper
            | ArchFamily::Ada
            | ArchFamily::Blackwell1
            | ArchFamily::Blackwell2
            | ArchFamily::Rubin => Self::DeviceEnable,
        }
    }
}

/// Resolve the enable mask for one engine on one architecture.
///
/// Legacy path uses verified masks; the `DeviceEnable` path uses the
/// caller-provided mask (`MissingMask` when zero).
pub const fn resolve_engine_mask(
    family: ArchFamily,
    req: EngineResetRequest,
) -> Result<u32, BarError> {
    match PmcRegister::for_arch(family) {
        PmcRegister::Legacy => verified_legacy_mask(req.engine),
        PmcRegister::DeviceEnable => {
            if req.device_enable_mask == 0 {
                return Err(BarError::MissingMask);
            }
            Ok(req.device_enable_mask)
        }
    }
}

/// Emit the disable/reset/enable sequence for one engine mask.
///
/// Mirrors `nvkm_mc_reset` ordering (`mc/base.c:74-77`): disable, then
/// re-enable (reset = off-then-on); each masked write is followed by a
/// readback post.
pub fn emit_engine_reset(
    plan: &mut BarInitPlan,
    pmc: PmcRegister,
    mask: u32,
) -> Result<(), BarError> {
    if mask == 0 {
        return Err(BarError::MissingMask);
    }
    plan.push(BarStep::MaskedWrite {
        addr: pmc.addr(),
        mask,
        value: 0,
    })?;
    plan.push(BarStep::Readback { addr: pmc.addr() })?;
    plan.push(BarStep::ResetEngine { mask })?;
    plan.push(BarStep::MaskedWrite {
        addr: pmc.addr(),
        mask,
        value: mask,
    })?;
    plan.push(BarStep::Readback { addr: pmc.addr() })?;
    plan.push(BarStep::EnableEngine { mask })?;
    Ok(())
}

/// Cold-boot plan: enable-all init (`ga100_mc_init` style: `0xffffffff` to
/// the PMC register), per-engine reset ordering, then timer verification.
///
/// Legacy engines resolve via verified masks; Ampere+ engines must carry
/// caller-provided `device_enable_mask`s.
pub fn plan_cold_boot(
    family: ArchFamily,
    engines: &[EngineResetRequest],
    out: &mut BarInitPlan,
) -> Result<(), BarError> {
    out.clear();
    if engines.len() > MAX_ENGINE_RESETS {
        return Err(BarError::TableFull);
    }
    let pmc = PmcRegister::for_arch(family);
    out.push(BarStep::MaskedWrite {
        addr: pmc.addr(),
        mask: PMC_ENABLE_ALL,
        value: PMC_ENABLE_ALL,
    })?;
    out.push(BarStep::Readback { addr: pmc.addr() })?;
    for req in engines.iter() {
        let mask = resolve_engine_mask(family, *req)?;
        emit_engine_reset(out, pmc, mask)?;
    }
    out.push(BarStep::VerifyTimer)?;
    Ok(())
}

/// TDR plan: selective per-engine reset + re-enable (no enable-all rewrite,
/// so unrelated engines keep their state), then timer verification.
pub fn plan_tdr_reset(
    family: ArchFamily,
    engines: &[EngineResetRequest],
    out: &mut BarInitPlan,
) -> Result<(), BarError> {
    out.clear();
    if engines.is_empty() || engines.len() > MAX_ENGINE_RESETS {
        return Err(BarError::InvalidArgument);
    }
    let pmc = PmcRegister::for_arch(family);
    for req in engines.iter() {
        let mask = resolve_engine_mask(family, *req)?;
        emit_engine_reset(out, pmc, mask)?;
    }
    out.push(BarStep::VerifyTimer)?;
    Ok(())
}

/// D3-resume plan: re-enable the listed engines without touching firmware
/// state (no reset pulses, no enable-all rewrite).
pub fn plan_d3_resume(
    family: ArchFamily,
    engines: &[EngineResetRequest],
    out: &mut BarInitPlan,
) -> Result<(), BarError> {
    out.clear();
    if engines.len() > MAX_ENGINE_RESETS {
        return Err(BarError::TableFull);
    }
    let pmc = PmcRegister::for_arch(family);
    for req in engines.iter() {
        let mask = resolve_engine_mask(family, *req)?;
        out.push(BarStep::MaskedWrite {
            addr: pmc.addr(),
            mask,
            value: mask,
        })?;
        out.push(BarStep::Readback { addr: pmc.addr() })?;
        out.push(BarStep::EnableEngine { mask })?;
    }
    out.push(BarStep::VerifyTimer)?;
    Ok(())
}

/// Deterministic 16-byte-per-step encoding of a [`BarInitPlan`].
///
/// Layout per step (little-endian): `tag u32` + `a u32` + `b u32` + `c u32`.
/// `MaskedWrite` carries `(addr, mask, value)`; `ResetEngine`/`EnableEngine`
/// carry `(mask, 0, 0)` (the KMD applies the arch-selected PMC register);
/// `Readback` carries `(addr, 0, 0)`; `StallTicks` carries
/// `(ticks_lo, ticks_hi, 0)`; `VerifyTimer` is zero besides its tag.
pub fn encode_bar_plan(plan: &BarInitPlan, out: &mut [u8]) -> Result<usize, BarError> {
    let need = plan
        .len
        .checked_mul(16)
        .ok_or(BarError::PlanCapacityExceeded)?;
    if out.len() < need {
        return Err(BarError::BufferTooSmall);
    }
    for (i, step) in plan.as_slice().iter().enumerate() {
        let (tag, a, b, c) = match *step {
            BarStep::None => (0u32, 0u32, 0u32, 0u32),
            BarStep::MaskedWrite { addr, mask, value } => (1u32, addr, mask, value),
            BarStep::Readback { addr } => (2u32, addr, 0u32, 0u32),
            BarStep::ResetEngine { mask } => (3u32, mask, 0u32, 0u32),
            BarStep::EnableEngine { mask } => (4u32, mask, 0u32, 0u32),
            BarStep::StallTicks { ticks } => (5u32, ticks as u32, (ticks >> 32) as u32, 0u32),
            BarStep::VerifyTimer => (6u32, 0u32, 0u32, 0u32),
        };
        let base = i * 16;
        for (off, word) in [(0, tag), (4, a), (8, b), (12, c)] {
            let slot = out
                .get_mut(base + off..base + off + 4)
                .ok_or(BarError::BufferTooSmall)?;
            slot.copy_from_slice(&word.to_le_bytes());
        }
    }
    Ok(need)
}

// ---------------------------------------------------------------------------
// PTIMER lockless 64-bit read (`timer/nv04.c:44-53`, `regsnv04.h:6-7`)
// ---------------------------------------------------------------------------

/// One hi-lo-hi PTIMER sample triple: `(TIME_1, TIME_0, TIME_1')`.
///
/// The KMD gathers these with three MMIO reads; this model only decodes
/// caller-provided triples (zero I/O).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimerSample {
    pub hi: u32,
    pub lo: u32,
    pub hi_retry: u32,
}

impl TimerSample {
    pub const fn new(hi: u32, lo: u32, hi_retry: u32) -> Self {
        Self { hi, lo, hi_retry }
    }

    /// Stable when the two high halves agree (`nv04.c:51` loop condition).
    pub const fn is_stable(self) -> bool {
        self.hi == self.hi_retry
    }

    pub const fn value(self) -> u64 {
        ((self.hi as u64) << 32) | (self.lo as u64)
    }
}

/// Decode the first stable sample in `samples`, trying at most
/// `MAX_TIMER_RETRIES` entries; fail closed with `UnstableTimerRead` when no
/// sample stabilizes (mirrors the `nv04.c:49-51` retry loop with a bound).
pub fn read_timer_from_samples(samples: &[TimerSample]) -> Result<u64, BarError> {
    if samples.is_empty() {
        return Err(BarError::InvalidArgument);
    }
    let budget = samples.len().min(MAX_TIMER_RETRIES);
    let window = samples.get(..budget).ok_or(BarError::InvalidArgument)?;
    for s in window.iter() {
        if s.is_stable() {
            return Ok(s.value());
        }
    }
    Err(BarError::UnstableTimerRead)
}

/// Wrap-safe elapsed ticks between two 64-bit timer values.
pub const fn timer_elapsed_ticks(start: u64, end: u64) -> u64 {
    end.wrapping_sub(start)
}

/// Elapsed nanoseconds for a tick delta at `ticks_per_sec`.
///
/// The PTIMER rate is UNVERIFIED from the inspected open sources, so the
/// frequency is a caller input (zero or overflow fails closed).
pub const fn timer_elapsed_ns(start: u64, end: u64, ticks_per_sec: u64) -> Result<u64, BarError> {
    if ticks_per_sec == 0 {
        return Err(BarError::InvalidArgument);
    }
    let delta = timer_elapsed_ticks(start, end);
    let nanos = match delta.checked_mul(1_000_000_000) {
        Some(n) => n,
        None => return Err(BarError::ArithmeticOverflow),
    };
    Ok(nanos / ticks_per_sec)
}

// ---------------------------------------------------------------------------
// Cold-boot / resume boot-gate (`select_boot_firmware_path`)
// ---------------------------------------------------------------------------

/// WPR/GFW readiness state (vocabulary: `ga10x_wpr_meta.rs::VERIFIED`,
/// `gsp/fwsec.c:353-371` WPR2 region readback).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WprState {
    Absent,
    Staged,
    Verified,
}

/// Which firmware bring-up path owns the GPU after the gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootPath {
    /// Pre-GSP direct channel bring-up (`pre_gsp_exec_model`).
    PreGspDirect,
    /// GSP-RM managed bring-up (`channel_alloc_model` + GSP boot).
    GspRm,
}

/// Why the gate ran: cold boot, D3 resume, or TDR recovery.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BootReason {
    ColdBoot,
    D3Resume,
    TdrReset,
}

/// Gate decision: firmware path plus the reason that selected it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BootDecision {
    pub path: BootPath,
    pub reason: BootReason,
}

impl BootDecision {
    pub const fn new(path: BootPath, reason: BootReason) -> Self {
        Self { path, reason }
    }

    /// Pre-GSP generations never need the GSP-RM path selected.
    pub const fn uses_gsp_rm(self) -> bool {
        matches!(self.path, BootPath::GspRm)
    }
}

/// Map a [`LifecycleState`] to its boot-gate reason. Only states that own a
/// firmware decision are accepted; everything else fails closed.
pub const fn boot_reason_for_lifecycle(state: LifecycleState) -> Result<BootReason, BarError> {
    match state {
        LifecycleState::Starting => Ok(BootReason::ColdBoot),
        LifecycleState::ResumingD0 => Ok(BootReason::D3Resume),
        LifecycleState::TdrResetting => Ok(BootReason::TdrReset),
        _ => Err(BarError::BadLifecycleState),
    }
}

/// Select the firmware bring-up path for `(arch, wpr, lifecycle)`.
///
/// - Pre-GSP-capable families (`chip_arch.rs::is_pre_gsp`: Maxwell1/2,
///   Pascal, Volta) route to [`BootPath::PreGspDirect`] regardless of WPR.
/// - All other families require staged WPR metadata, and require `Verified`
///   WPR for the GSP-RM path; otherwise fail closed with `WprNotReady`.
/// - The lifecycle state must carry a firmware decision
///   (`Starting`/`ResumingD0`/`TdrResetting`); other states fail closed.
pub fn select_boot_firmware_path(
    family: ArchFamily,
    wpr: WprState,
    lifecycle: LifecycleState,
) -> Result<BootDecision, BarError> {
    let reason = boot_reason_for_lifecycle(lifecycle)?;
    if family.is_pre_gsp() {
        return Ok(BootDecision::new(BootPath::PreGspDirect, reason));
    }
    match wpr {
        WprState::Verified => Ok(BootDecision::new(BootPath::GspRm, reason)),
        WprState::Absent | WprState::Staged => Err(BarError::WprNotReady),
    }
}

/// Append the lifecycle-level steps for a boot decision to a
/// [`LifecyclePlan`]. Cold boot runs the full bring-up prefix through
/// `BootGspRm` (GSP-RM path) or `InitChannels` (Pre-GSP path, which needs no
/// `BootGspRm`); D3 resume and TDR recovery reuse the resume/restart tails.
pub fn append_boot_lifecycle_steps(
    decision: BootDecision,
    plan: &mut LifecyclePlan,
) -> Result<(), BarError> {
    let steps: &[LifecycleStep] = match (decision.path, decision.reason) {
        (BootPath::PreGspDirect, BootReason::ColdBoot) => &[
            LifecycleStep::MapPciBars,
            LifecycleStep::EnableInterrupts,
            LifecycleStep::InitVidMm,
            LifecycleStep::InitFences,
            LifecycleStep::InitChannels,
            LifecycleStep::InitVidSch,
            LifecycleStep::InitDisplayEvo,
        ],
        (BootPath::GspRm, BootReason::ColdBoot) => &[
            LifecycleStep::MapPciBars,
            LifecycleStep::EnableInterrupts,
            LifecycleStep::BootGspRm,
            LifecycleStep::InitVidMm,
            LifecycleStep::InitFences,
            LifecycleStep::InitChannels,
            LifecycleStep::InitVidSch,
            LifecycleStep::InitDisplayEvo,
        ],
        (_, BootReason::D3Resume) => &[
            LifecycleStep::PowerUpToD0,
            LifecycleStep::RestoreHeadState,
            LifecycleStep::UnblankHeads,
            LifecycleStep::ResumeSubmissions,
        ],
        (_, BootReason::TdrReset) => &[
            LifecycleStep::ResetGspRm,
            LifecycleStep::ReinitializeChannels,
            LifecycleStep::ResumeSubmissions,
        ],
    };
    for step in steps.iter() {
        plan.push(*step)
            .map_err(|_| BarError::PlanCapacityExceeded)?;
    }
    Ok(())
}
