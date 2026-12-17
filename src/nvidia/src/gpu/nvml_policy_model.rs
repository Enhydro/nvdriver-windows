//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` NVML / `nvidia-smi`
//! policy model: per-architecture power-limit clamp, P-state and
//! clock-domain limits, thermal trip policy, PCIe link descriptors,
//! ECC / retired-page accounting, and the throttle-reason evaluator.
//!
//! Zero WDK pointers, zero MMIO/I/O, zero heap, zero unchecked indexing.
//! Unlock parity: clamps apply only the caller-supplied policy bounds
//! (VBIOS/GSP values at runtime); no artificial NVML, power, or clock
//! restriction is introduced here.
//!
//! Clean-room open-header provenance (read-only
//! `~/nvdriver-ref/open-gpu-kernel-modules`):
//! - `src/common/sdk/nvidia/inc/class/cl00de.h:67-77`
//!   (`RUSD_CLK_THROTTLE_REASON_*` bits 0..10), `:99-106` (public clock
//!   domains Graphics/Memory/Video/SM), `:165,173` (`reasonMask`),
//!   `:176-181` (`RUSD_MEM_ERROR_COUNTS` volatile/aggregate
//!   corrected/uncorrected layout)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080perf.h:893`
//!   (`NV2080_CTRL_CMD_PERF_GET_CURRENT_PSTATE = 0x20802068`)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080ecc.h:37,85-110`
//!   (ECC volatile/aggregate counter commands and fields)
//! - `src/common/sdk/nvidia/inc/ctrl/ctrl2080/ctrl2080fb.h:364`
//!   (`NV2080_CTRL_FB_INFO_INDEX_ALLOW_PAGE_RETIREMENT`)
//! - Repo contracts: `telemetry.rs` (`GpuTelemetrySnapshot`, deci-Celsius
//!   temperature, mW power, kHz clocks, PCIe speed/width codes per
//!   `ctrl2080bus.h` fields), `chip_arch.rs` (`ArchFamily`)
//!
//! Per-SKU VBIOS/GSP power and thermal limit *values* are not present
//! in the open headers; the generation defaults below are explicitly
//! UNVERIFIED placeholders (see docs/NVML_POLICY_MODEL.md). Runtime
//! values must come from the VBIOS/GSP policy source.

#[cfg(test)]
mod tests;

use super::chip_arch::ArchFamily;
use super::telemetry::GpuTelemetrySnapshot;

// ---------------------------------------------------------------------------
// Throttle reasons (cl00de.h:67-77, NVBIT(n) = 1 << n)
// ---------------------------------------------------------------------------
pub const THROTTLE_REASON_GPU_IDLE: u64 = 1 << 0;
pub const THROTTLE_REASON_APPLICATION_CLOCK_SETTING: u64 = 1 << 1;
pub const THROTTLE_REASON_SW_POWER_CAP: u64 = 1 << 2;
pub const THROTTLE_REASON_HW_SLOWDOWN: u64 = 1 << 3;
pub const THROTTLE_REASON_SYNC_BOOST: u64 = 1 << 4;
pub const THROTTLE_REASON_SW_THERMAL_SLOWDOWN: u64 = 1 << 5;
pub const THROTTLE_REASON_HW_THERMAL_SLOWDOWN: u64 = 1 << 6;
pub const THROTTLE_REASON_HW_POWER_BRAKES_SLOWDOWN: u64 = 1 << 7;
pub const THROTTLE_REASON_DISPLAY_CLOCK_SETTING: u64 = 1 << 8;
pub const THROTTLE_REASON_BOARD_LIMIT: u64 = 1 << 9;
pub const THROTTLE_REASON_RELIABILITY: u64 = 1 << 10;

pub const THROTTLE_THERMAL_MASK: u64 =
    THROTTLE_REASON_SW_THERMAL_SLOWDOWN | THROTTLE_REASON_HW_THERMAL_SLOWDOWN;

// ---------------------------------------------------------------------------
// Clock domains (cl00de.h:99-106 RUSD_CLK_PUBLIC_DOMAIN_* order)
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClockDomain {
    Graphics,
    Memory,
    Video,
    Sm,
}

impl ClockDomain {
    pub const ALL: [ClockDomain; 4] = [
        ClockDomain::Graphics,
        ClockDomain::Memory,
        ClockDomain::Video,
        ClockDomain::Sm,
    ];

    pub const fn rusd_index(self) -> u32 {
        match self {
            Self::Graphics => 0,
            Self::Memory => 1,
            Self::Video => 2,
            Self::Sm => 3,
        }
    }

    pub const fn from_rusd(index: u32) -> Option<Self> {
        match index {
            0 => Some(Self::Graphics),
            1 => Some(Self::Memory),
            2 => Some(Self::Video),
            3 => Some(Self::Sm),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------
// P-state (P0 highest performance .. P15 lowest; currentPstate source
// NV2080_CTRL_CMD_PERF_GET_CURRENT_PSTATE, ctrl2080perf.h:893. The raw
// peripheral encoding of that field beyond the 0..=15 range is
// documented UNVERIFIED in docs/NVML_POLICY_MODEL.md.)
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PState {
    index: u8,
}

impl PState {
    pub const MAX_INDEX: u8 = 15;

    pub const fn new(index: u8) -> Option<Self> {
        if index <= Self::MAX_INDEX {
            Some(Self { index })
        } else {
            None
        }
    }

    pub const fn from_raw(value: u32) -> Option<Self> {
        match value {
            0..=15 => Some(Self { index: value as u8 }),
            _ => None,
        }
    }

    pub const fn index(self) -> u8 {
        self.index
    }
}

/// Fail-closed decoder for the raw `PERF_GET_CURRENT_PSTATE`
/// (`0x2080_2068`) reply word.
///
/// Repo wave evidence (`[O]`-repo, documented in
/// `docs/NVML_POLICY_MODEL.md`) says the live word is a bitmask `1 << N`;
/// the raw encoding beyond 0..=15 is marked UNVERIFIED in this model.
/// This decoder accepts only the intersection of both: exactly one bit
/// set within bits 0..=15. Zero, multi-bit masks, and bits >= 16 fail
/// closed to `None` instead of guessing a nearest P-state. Source id:
/// `ctrl2080perf.h:893` (`NV2080_CTRL_CMD_PERF_GET_CURRENT_PSTATE`).
pub const fn decode_pstate_reply(mask: u32) -> Option<PState> {
    const LOW_BITS_MASK: u32 = 0x0000_FFFF;
    let low = mask & LOW_BITS_MASK;
    if low == 0 || !low.is_power_of_two() || mask != low {
        return None;
    }
    PState::new(low.trailing_zeros() as u8)
}

// ---------------------------------------------------------------------------
// PCIe link descriptors (standard rate table; speed codes follow the
// ctrl2080bus.h field semantics already decoded by telemetry.rs:
// code 3 = 8.0 GT/s, code 4 = 16 GT/s, code 5 = 32 GT/s)
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PcieGen {
    Gen1,
    Gen2,
    Gen3,
    Gen4,
    Gen5,
}

impl PcieGen {
    pub const ALL: [PcieGen; 5] = [
        PcieGen::Gen1,
        PcieGen::Gen2,
        PcieGen::Gen3,
        PcieGen::Gen4,
        PcieGen::Gen5,
    ];

    pub const fn from_speed_code(code: u8) -> Option<Self> {
        match code {
            1 => Some(Self::Gen1),
            2 => Some(Self::Gen2),
            3 => Some(Self::Gen3),
            4 => Some(Self::Gen4),
            5 => Some(Self::Gen5),
            _ => None,
        }
    }

    /// Link rate in tenths of a GT/s (25 = 2.5 GT/s).
    pub const fn gt_s_x10(self) -> u32 {
        match self {
            Self::Gen1 => 25,
            Self::Gen2 => 50,
            Self::Gen3 => 80,
            Self::Gen4 => 160,
            Self::Gen5 => 320,
        }
    }

    /// Raw theoretical bandwidth in Gbit/s at the given lane width
    /// (1 bit per lane per transfer; encoding overhead not deducted).
    pub const fn bandwidth_gbit_s(self, lanes: u8) -> u32 {
        self.gt_s_x10() * (lanes as u32) / 10
    }
}

// ---------------------------------------------------------------------------
// Per-architecture policy rows
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerPolicy {
    pub min_mw: u32,
    pub default_mw: u32,
    pub max_mw: u32,
}

impl PowerPolicy {
    pub const fn present(self) -> bool {
        self.max_mw > 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ThermalPolicy {
    pub slowdown_deci_c: u32,
    pub shutdown_deci_c: u32,
    pub acoustic_deci_c: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClockLimits {
    pub graphics_max_khz: u32,
    pub sm_max_khz: u32,
    pub memory_max_khz: u32,
    pub video_max_khz: u32,
}

impl ClockLimits {
    pub const fn for_domain(self, domain: ClockDomain) -> u32 {
        match domain {
            ClockDomain::Graphics => self.graphics_max_khz,
            ClockDomain::Memory => self.memory_max_khz,
            ClockDomain::Video => self.video_max_khz,
            ClockDomain::Sm => self.sm_max_khz,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvmlPolicy {
    pub arch: ArchFamily,
    pub power: PowerPolicy,
    pub thermal: ThermalPolicy,
    pub clocks: ClockLimits,
    pub max_pcie_gen: Option<PcieGen>,
}

/// Generation policy rows. Power/thermal/clock *values* are generation
/// reference defaults and are UNVERIFIED per SKU (VBIOS/GSP supplies
/// the runtime values); structure, clamps, and PCIe generation
/// ceilings follow the provenance above.
pub const fn policy_for(arch: ArchFamily) -> NvmlPolicy {
    const fn row(
        arch: ArchFamily,
        power: PowerPolicy,
        clocks: ClockLimits,
        max_pcie_gen: Option<PcieGen>,
    ) -> NvmlPolicy {
        NvmlPolicy {
            arch,
            power,
            thermal: ThermalPolicy {
                slowdown_deci_c: 850,
                shutdown_deci_c: 950,
                acoustic_deci_c: None,
            },
            clocks,
            max_pcie_gen,
        }
    }
    const fn power(min_mw: u32, default_mw: u32, max_mw: u32) -> PowerPolicy {
        PowerPolicy {
            min_mw,
            default_mw,
            max_mw,
        }
    }
    const fn clocks(graphics: u32, memory: u32, video: u32) -> ClockLimits {
        ClockLimits {
            graphics_max_khz: graphics,
            sm_max_khz: graphics,
            memory_max_khz: memory,
            video_max_khz: video,
        }
    }
    match arch {
        ArchFamily::Maxwell1 => row(
            arch,
            power(10_000, 60_000, 60_000),
            clocks(1_350_000, 7_001_000, 1_350_000),
            Some(PcieGen::Gen3),
        ),
        ArchFamily::Maxwell2 => row(
            arch,
            power(50_000, 215_000, 250_000),
            clocks(1_400_000, 7_010_000, 1_400_000),
            Some(PcieGen::Gen3),
        ),
        ArchFamily::Pascal => row(
            arch,
            power(50_000, 180_000, 250_000),
            clocks(1_900_000, 10_010_000, 1_900_000),
            Some(PcieGen::Gen3),
        ),
        ArchFamily::Volta => row(
            arch,
            power(50_000, 250_000, 300_000),
            clocks(1_600_000, 900_000, 1_600_000),
            Some(PcieGen::Gen3),
        ),
        ArchFamily::Turing => row(
            arch,
            power(50_000, 215_000, 260_000),
            clocks(1_800_000, 14_000_000, 1_800_000),
            Some(PcieGen::Gen3),
        ),
        ArchFamily::Ampere => row(
            arch,
            power(80_000, 320_000, 400_000),
            clocks(1_900_000, 19_500_000, 1_900_000),
            Some(PcieGen::Gen4),
        ),
        ArchFamily::Hopper => row(
            arch,
            power(100_000, 350_000, 350_000),
            clocks(2_000_000, 3_000_000, 2_000_000),
            Some(PcieGen::Gen5),
        ),
        ArchFamily::Ada => row(
            arch,
            power(100_000, 450_000, 450_000),
            clocks(2_800_000, 21_000_000, 2_800_000),
            Some(PcieGen::Gen4),
        ),
        ArchFamily::Blackwell1 => row(
            arch,
            power(100_000, 700_000, 1_000_000),
            clocks(2_000_000, 8_000_000, 2_000_000),
            Some(PcieGen::Gen5),
        ),
        ArchFamily::Blackwell2 => row(
            arch,
            power(100_000, 575_000, 575_000),
            clocks(2_800_000, 28_000_000, 2_800_000),
            Some(PcieGen::Gen5),
        ),
        ArchFamily::Rubin => row(arch, power(0, 0, 0), clocks(0, 0, 0), None),
    }
}

/// Clamp `requested_mw` into the policy range `[min_mw, max_mw]`.
/// Requests inside the range pass through unchanged (no artificial
/// restriction); `None` when the row carries no power policy.
pub const fn clamp_power_limit(requested_mw: u32, policy: PowerPolicy) -> Option<u32> {
    if !policy.present() {
        return None;
    }
    if requested_mw < policy.min_mw {
        Some(policy.min_mw)
    } else if requested_mw > policy.max_mw {
        Some(policy.max_mw)
    } else {
        Some(requested_mw)
    }
}

// ---------------------------------------------------------------------------
// Throttle evaluator
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ThrottleInputs {
    pub temperature_deci_c: Option<u32>,
    pub power_draw_mw: Option<u32>,
    pub power_limit_mw: Option<u32>,
    pub hw_slowdown: bool,
    pub idle: bool,
}

/// Evaluate the throttle-reason mask for one sample. Rules (model
/// semantics, documented in docs/NVML_POLICY_MODEL.md): temperature at
/// or above the slowdown trip sets SW thermal; at or above the
/// shutdown trip also sets HW thermal; draw above limit sets SW power
/// cap; the hardware slowdown input sets HW slowdown; idle sets the
/// idle bit only when no other reason is active.
pub const fn evaluate_throttle(thermal: ThermalPolicy, inputs: ThrottleInputs) -> u64 {
    let mut mask = 0u64;
    if let Some(temp) = inputs.temperature_deci_c {
        if temp >= thermal.shutdown_deci_c {
            mask |= THROTTLE_REASON_SW_THERMAL_SLOWDOWN | THROTTLE_REASON_HW_THERMAL_SLOWDOWN;
        } else if temp >= thermal.slowdown_deci_c {
            mask |= THROTTLE_REASON_SW_THERMAL_SLOWDOWN;
        }
    }
    if let (Some(draw), Some(limit)) = (inputs.power_draw_mw, inputs.power_limit_mw) {
        if draw > limit {
            mask |= THROTTLE_REASON_SW_POWER_CAP;
        }
    }
    if inputs.hw_slowdown {
        mask |= THROTTLE_REASON_HW_SLOWDOWN;
    }
    if inputs.idle && mask == 0 {
        mask |= THROTTLE_REASON_GPU_IDLE;
    }
    mask
}

/// Clamp a requested clock to the domain ceiling, and additionally to
/// `slowdown_cap_khz` while any thermal throttle bit is active.
pub const fn clamp_clock_khz(
    requested_khz: u32,
    domain: ClockDomain,
    limits: ClockLimits,
    reasons: u64,
    slowdown_cap_khz: u32,
) -> u32 {
    let ceiling = limits.for_domain(domain);
    let mut value = if requested_khz > ceiling {
        ceiling
    } else {
        requested_khz
    };
    if (reasons & THROTTLE_THERMAL_MASK) != 0 && slowdown_cap_khz < value {
        value = slowdown_cap_khz;
    }
    value
}

// ---------------------------------------------------------------------------
// ECC / retired-page accounting (cl00de.h RUSD_MEM_ERROR_COUNTS layout:
// corrected = single-bit, uncorrected = double-bit; volatile counters
// are cleared by reset_volatile, aggregate counters and retired pages
// persist. Retirement policy: each recorded double-bit error retires
// one page; reaching the threshold raises RetirementThresholdExceeded.
// ---------------------------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EccVolatility {
    Volatile,
    Aggregate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EccStatus {
    Healthy,
    Degraded,
    RetirementThresholdExceeded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NvmlPolicyError {
    ArithmeticOverflow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct EccCounters {
    pub volatile_single_bit: u64,
    pub volatile_double_bit: u64,
    pub aggregate_single_bit: u64,
    pub aggregate_double_bit: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EccState {
    pub counters: EccCounters,
    pub retired_pages: u32,
    pub retirement_threshold: u32,
}

impl EccState {
    pub const fn new(retirement_threshold: u32) -> Self {
        Self {
            counters: EccCounters {
                volatile_single_bit: 0,
                volatile_double_bit: 0,
                aggregate_single_bit: 0,
                aggregate_double_bit: 0,
            },
            retired_pages: 0,
            retirement_threshold,
        }
    }

    pub fn record(
        &mut self,
        volatility: EccVolatility,
        single_bit_delta: u64,
        double_bit_delta: u64,
    ) -> Result<EccStatus, NvmlPolicyError> {
        let retired_delta =
            u32::try_from(double_bit_delta).map_err(|_| NvmlPolicyError::ArithmeticOverflow)?;
        let retired_next = if retired_delta == 0 {
            self.retired_pages
        } else {
            self.retired_pages
                .checked_add(retired_delta)
                .ok_or(NvmlPolicyError::ArithmeticOverflow)?
        };
        let (single_next, double_next) = match volatility {
            EccVolatility::Volatile => (
                self.counters
                    .volatile_single_bit
                    .checked_add(single_bit_delta)
                    .ok_or(NvmlPolicyError::ArithmeticOverflow)?,
                self.counters
                    .volatile_double_bit
                    .checked_add(double_bit_delta)
                    .ok_or(NvmlPolicyError::ArithmeticOverflow)?,
            ),
            EccVolatility::Aggregate => (
                self.counters
                    .aggregate_single_bit
                    .checked_add(single_bit_delta)
                    .ok_or(NvmlPolicyError::ArithmeticOverflow)?,
                self.counters
                    .aggregate_double_bit
                    .checked_add(double_bit_delta)
                    .ok_or(NvmlPolicyError::ArithmeticOverflow)?,
            ),
        };
        match volatility {
            EccVolatility::Volatile => {
                self.counters.volatile_single_bit = single_next;
                self.counters.volatile_double_bit = double_next;
            }
            EccVolatility::Aggregate => {
                self.counters.aggregate_single_bit = single_next;
                self.counters.aggregate_double_bit = double_next;
            }
        }
        self.retired_pages = retired_next;
        Ok(self.status())
    }

    /// Clear volatile counters only; aggregate counters and the
    /// retired-page total persist across the reset.
    pub const fn reset_volatile(&mut self) {
        self.counters.volatile_single_bit = 0;
        self.counters.volatile_double_bit = 0;
    }

    pub const fn status(&self) -> EccStatus {
        if self.retirement_threshold > 0 && self.retired_pages >= self.retirement_threshold {
            EccStatus::RetirementThresholdExceeded
        } else if self.counters.aggregate_double_bit > 0 || self.counters.volatile_double_bit > 0 {
            EccStatus::Degraded
        } else {
            EccStatus::Healthy
        }
    }
}

// ---------------------------------------------------------------------------
// Telemetry seam
// ---------------------------------------------------------------------------

/// Where a reported power limit comes from. Policy rows are generation
/// defaults, UNVERIFIED per SKU (`docs/NVML_POLICY_MODEL.md`), so they
/// are labelled separately and never promoted into a live current value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerLimitSource {
    Live,
    PolicyDefault,
    Unavailable,
}

/// Source-separated power-limit report. `current_mw` is strictly a live
/// snapshot sample; the `policy_*` triple is labelled POLICY data only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerLimitReport {
    pub current_mw: Option<u32>,
    pub source: PowerLimitSource,
    pub policy_min_mw: Option<u32>,
    pub policy_default_mw: Option<u32>,
    pub policy_max_mw: Option<u32>,
}

/// Build the source-separated power-limit report for one policy row and
/// optional live snapshot limit. Zero-power policy rows (Rubin) expose no
/// policy triple and report `Unavailable` when no live value exists.
pub fn power_limit_report(policy: &NvmlPolicy, live_limit_mw: Option<u32>) -> PowerLimitReport {
    let policy_present = policy.power.present();
    let policy_triple = if policy_present {
        (
            Some(policy.power.min_mw),
            Some(policy.power.default_mw),
            Some(policy.power.max_mw),
        )
    } else {
        (None, None, None)
    };
    match live_limit_mw {
        Some(limit) => PowerLimitReport {
            current_mw: Some(limit),
            source: PowerLimitSource::Live,
            policy_min_mw: policy_triple.0,
            policy_default_mw: policy_triple.1,
            policy_max_mw: policy_triple.2,
        },
        None if policy_present => PowerLimitReport {
            current_mw: None,
            source: PowerLimitSource::PolicyDefault,
            policy_min_mw: policy_triple.0,
            policy_default_mw: policy_triple.1,
            policy_max_mw: policy_triple.2,
        },
        None => PowerLimitReport {
            current_mw: None,
            source: PowerLimitSource::Unavailable,
            policy_min_mw: None,
            policy_default_mw: None,
            policy_max_mw: None,
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NvmlReport {
    pub arch: ArchFamily,
    pub throttle_mask: u64,
    pub temperature_deci_c: Option<u32>,
    pub power_draw_mw: Option<u32>,
    /// Live snapshot limit only; never a policy default.
    pub effective_power_limit_mw: Option<u32>,
    /// Source label for the power-limit report.
    pub power_limit_source: PowerLimitSource,
    /// Source-separated power-limit report (policy bounds labelled POLICY).
    pub policy_power_limit: PowerLimitReport,
    pub graphics_clock_khz: Option<u32>,
    pub memory_clock_khz: Option<u32>,
    pub pcie_gen: Option<PcieGen>,
    pub pcie_lanes: Option<u8>,
    pub pcie_bandwidth_gbit_s: Option<u32>,
}

/// Build an NVML report from a telemetry snapshot. The effective power
/// limit is the live snapshot limit only (no policy fallback); throttle
/// evaluation uses the live limit and generation thermal trips.
pub fn report_from_snapshot(
    arch: ArchFamily,
    snapshot: &GpuTelemetrySnapshot,
    hw_slowdown: bool,
    idle: bool,
) -> NvmlReport {
    let policy = policy_for(arch);
    let power_limit = power_limit_report(&policy, snapshot.power_limit_mw);
    let effective_limit = snapshot.power_limit_mw;
    let throttle_mask = evaluate_throttle(
        policy.thermal,
        ThrottleInputs {
            temperature_deci_c: snapshot.temperature_deci_c,
            power_draw_mw: snapshot.power_draw_mw,
            power_limit_mw: effective_limit,
            hw_slowdown,
            idle,
        },
    );
    let pcie_gen = snapshot
        .pcie_link_speed_code
        .and_then(PcieGen::from_speed_code);
    let bandwidth = match (pcie_gen, snapshot.pcie_link_width_lanes) {
        (Some(generation), Some(lanes)) => Some(generation.bandwidth_gbit_s(lanes)),
        _ => None,
    };
    NvmlReport {
        arch,
        throttle_mask,
        temperature_deci_c: snapshot.temperature_deci_c,
        power_draw_mw: snapshot.power_draw_mw,
        effective_power_limit_mw: effective_limit,
        power_limit_source: power_limit.source,
        policy_power_limit: power_limit,
        graphics_clock_khz: snapshot.graphics_clock_khz,
        memory_clock_khz: snapshot.memory_clock_khz,
        pcie_gen,
        pcie_lanes: snapshot.pcie_link_width_lanes,
        pcie_bandwidth_gbit_s: bandwidth,
    }
}
