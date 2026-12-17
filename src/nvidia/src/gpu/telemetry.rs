//! Bounded, allocation-free telemetry decoding and WDDM-facing value mapping.
//!
//! This module does not issue RM calls. Callers own the GSP-RM transport and provide reply
//! buffers. Parsers reject truncated replies; variable pointer payloads remain borrowed views.
//!
//! T1 (`docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md` §6): values with no
//! validated source are `None` here and become wire zero only at the KMD
//! boundary, never a hard-coded stand-in.

use super::nvml_policy_model::{NvmlPolicy, PcieGen};
use nv_win_abi::NvStatus;

/// Fixed control IDs present in this repository's RM dispatcher.
///
/// IDs are cross-referenced with `rmapi/controls.rs`; the source headers differ in coverage and
/// some command payloads are intentionally not represented here.
pub mod control {
    /// source: `src/nvidia/src/rmapi/controls.rs`, `NV2080_CTRL_CMD_THERMAL_GET_TEMPERATURE`.
    pub const THERMAL_GET_TEMPERATURE: u32 = 0x2080_0504;
    /// source: `src/nvidia/src/rmapi/controls.rs`, `NV2080_CTRL_CMD_CLK_GET_INFO`.
    pub const CLK_GET_INFO: u32 = 0x2080_1002;
    /// source: `ctrl2080fb.h:490`, `NV2080_CTRL_CMD_FB_GET_INFO_V2`.
    pub const FB_GET_INFO_V2: u32 = 0x2080_1303;
    /// source: `src/nvidia/src/rmapi/controls.rs`, `NV2080_CTRL_CMD_PERF_GET_UTILIZATION`.
    pub const PERF_GET_UTILIZATION: u32 = 0x2080_2083;
    /// source: `src/nvidia/src/rmapi/controls.rs`, `NV2080_CTRL_CMD_PMGR_PWR_MONITOR_GET_STATUS`.
    pub const PMGR_PWR_MONITOR_GET_STATUS: u32 = 0x2080_2604;
    /// source: `src/nvidia/src/rmapi/controls.rs`, `NV2080_CTRL_CMD_FAN_COOLER_GET_STATUS`.
    pub const FAN_COOLER_GET_STATUS: u32 = 0x2080_2702;
    /// source: `ctrl2080gpu.h:3907`, `NV2080_CTRL_CMD_GPU_GET_ENGINE_LOAD_TIMES`.
    pub const GPU_GET_ENGINE_LOAD_TIMES: u32 = 0x2080_019b;
    /// source: `ctrl2080bus.h:637,643`, `NV2080_CTRL_CMD_BUS_GET_INFO_V2`.
    pub const BUS_GET_INFO_V2: u32 = 0x2080_1823;
    /// source: `ctrl2080bus.h:314,449-464`, current PCIe GPU link status index.
    pub const BUS_INFO_PCIE_GPU_LINK_CTRL_STATUS: u32 = 0x07;
    /// source: `ctrl2080fb.h:325,344`, RAM_SIZE and HEAP_FREE info indexes.
    pub const FB_INFO_RAM_SIZE_KB: u32 = 0x07;
    pub const FB_INFO_HEAP_FREE_KB: u32 = 0x16;
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryPoolUsage {
    pub capacity_bytes: u64,
    pub budget_bytes: u64,
    pub used_bytes: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryUsage {
    pub dedicated: Option<MemoryPoolUsage>,
    pub shared: Option<MemoryPoolUsage>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemoryAccountingError {
    BudgetExceedsCapacity,
    UsageExceedsBudget,
    TotalOverflow,
}

/// Validates the two accounting groups before exposing dedicated/shared totals.
///
/// These values must come from VidMm/D3DKMT accounting, not from FB heap capacity alone.
pub const fn memory_usage(
    dedicated: MemoryPoolUsage,
    shared: MemoryPoolUsage,
) -> Result<MemoryUsage, MemoryAccountingError> {
    if dedicated.budget_bytes > dedicated.capacity_bytes
        || shared.budget_bytes > shared.capacity_bytes
    {
        return Err(MemoryAccountingError::BudgetExceedsCapacity);
    }
    if dedicated.used_bytes > dedicated.budget_bytes || shared.used_bytes > shared.budget_bytes {
        return Err(MemoryAccountingError::UsageExceedsBudget);
    }
    if dedicated
        .capacity_bytes
        .checked_add(shared.capacity_bytes)
        .is_none()
        || dedicated
            .budget_bytes
            .checked_add(shared.budget_bytes)
            .is_none()
        || dedicated
            .used_bytes
            .checked_add(shared.used_bytes)
            .is_none()
    {
        return Err(MemoryAccountingError::TotalOverflow);
    }
    Ok(MemoryUsage {
        dedicated: Some(dedicated),
        shared: Some(shared),
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GpuTelemetrySnapshot {
    /// Per-node interval utilization; populated only from scheduler accounting, never inferred
    /// from the separate RM engine-load-time command.
    pub engine_util_percent: [Option<u8>; MAX_GPU_ENGINES],
    /// Main sensor in 0.1 Celsius units.
    pub temperature_deci_c: Option<u32>,
    /// Power-control telemetry, in milliwatts.
    pub power_draw_mw: Option<u32>,
    pub power_limit_mw: Option<u32>,
    /// Power as a fraction of adapter rated power, where 1 = 0.1%; requires a trustworthy source.
    pub power_tenths_percent: Option<u32>,
    pub fan_rpm: Option<u32>,
    pub fan_duty_percent: Option<u32>,
    pub graphics_clock_khz: Option<u32>,
    pub memory_clock_khz: Option<u32>,
    pub max_memory_frequency_hz: Option<u64>,
    pub max_memory_frequency_oc_hz: Option<u64>,
    /// Cumulative bytes read/written by GPU memory engines, when sampled by a supported RM source.
    pub memory_bandwidth_bytes: Option<u64>,
    /// Cumulative bytes transferred over PCIe, when sampled by a supported RM source.
    pub pcie_bandwidth_bytes: Option<u64>,
    /// Physical framebuffer size in KiB; not VidMm allocation usage.
    pub fb_physical_kb: Option<u32>,
    /// RM framebuffer heap free in KiB; not per-process GPU-memory usage.
    pub fb_heap_free_kb: Option<u32>,
    pub gpu_util_percent: Option<u32>,
    pub memory_util_percent: Option<u32>,
    pub encode_util_percent: Option<u32>,
    pub decode_util_percent: Option<u32>,
    pub pcie_link_speed_code: Option<u8>,
    pub pcie_link_width_lanes: Option<u8>,
    pub memory: Option<MemoryUsage>,
}

pub const MAX_GPU_ENGINES: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EngineUtilizationError {
    NodeOutOfRange,
    PercentOutOfRange,
}

impl GpuTelemetrySnapshot {
    pub fn set_engine_utilization(
        &mut self,
        node_ordinal: usize,
        percent: u8,
    ) -> Result<(), EngineUtilizationError> {
        if percent > 100 {
            return Err(EngineUtilizationError::PercentOutOfRange);
        }
        let slot = self
            .engine_util_percent
            .get_mut(node_ordinal)
            .ok_or(EngineUtilizationError::NodeOutOfRange)?;
        *slot = Some(percent);
        Ok(())
    }
}

/// Logical values used to populate WDDM adapter performance information.
///
/// This is deliberately not `repr(C)`: use the WDK's `DXGK_ADAPTER_PERFDATA` layout in the KMD
/// boundary and compile-time layout proofs there. Optional values remain unavailable rather than
/// becoming fabricated zeros.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdapterPerfData {
    pub memory_frequency_hz: Option<u64>,
    pub max_memory_frequency_hz: Option<u64>,
    pub max_memory_frequency_oc_hz: Option<u64>,
    pub memory_bandwidth_bytes: Option<u64>,
    pub pcie_bandwidth_bytes: Option<u64>,
    pub fan_rpm: Option<u32>,
    pub power_tenths_percent: Option<u32>,
    pub temperature_deci_c: Option<u32>,
    pub power_state_override: Option<bool>,
}

pub const fn to_adapter_perfdata(snapshot: &GpuTelemetrySnapshot) -> AdapterPerfData {
    AdapterPerfData {
        memory_frequency_hz: match snapshot.memory_clock_khz {
            Some(khz) => Some(khz as u64 * 1_000),
            None => None,
        },
        max_memory_frequency_hz: snapshot.max_memory_frequency_hz,
        max_memory_frequency_oc_hz: snapshot.max_memory_frequency_oc_hz,
        memory_bandwidth_bytes: snapshot.memory_bandwidth_bytes,
        pcie_bandwidth_bytes: snapshot.pcie_bandwidth_bytes,
        fan_rpm: snapshot.fan_rpm,
        power_tenths_percent: snapshot.power_tenths_percent,
        temperature_deci_c: snapshot.temperature_deci_c,
        power_state_override: None,
    }
}

/// Logical values used to populate WDDM node performance information.
///
/// Mirrors `DXGK_NODE_PERFDATA` units (Hz for frequencies, mV for
/// voltages; `max_transition_latency` unit is unstated on the Learn
/// page). Every field is optional: `None` means no validated live
/// source backs the value and the KMD emits wire zero with an
/// availability marker, never a policy ceiling presented as a current
/// measurement.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NodePerfData {
    pub frequency_hz: Option<u64>,
    /// Static policy graphics ceiling (POLICY, UNVERIFIED per SKU).
    pub max_frequency_hz: Option<u64>,
    /// Static policy graphics ceiling until an OC source exists.
    pub max_frequency_oc_hz: Option<u64>,
    pub voltage_mv: Option<u32>,
    pub voltage_max_mv: Option<u32>,
    pub voltage_max_oc_mv: Option<u32>,
    pub max_transition_latency: Option<u64>,
}

/// T2 builder: map a policy row plus an optional live graphics clock
/// sample into `DXGK_NODE_PERFDATA` logical values.
///
/// - `frequency_hz` comes ONLY from `live_graphics_khz`; `None` or a
///   zero sample is unavailable (never the policy ceiling).
/// - `max_frequency_hz` / `max_frequency_oc_hz` are the labelled policy
///   graphics ceiling (zero policy row -> unavailable). No OC source
///   exists yet, so the OC ceiling mirrors the policy maximum.
/// - Voltage and latency fields stay unavailable until a GSP-RM
///   telemetry source is pinned.
pub fn node_perf_from(policy: &NvmlPolicy, live_graphics_khz: Option<u32>) -> NodePerfData {
    let frequency_hz = match live_graphics_khz {
        Some(khz) if khz != 0 => Some(u64::from(khz) * 1_000),
        _ => None,
    };
    let max_frequency_hz = match policy.clocks.graphics_max_khz {
        0 => None,
        khz => Some(u64::from(khz) * 1_000),
    };
    NodePerfData {
        frequency_hz,
        max_frequency_hz,
        // No OC source exists yet: the policy ceiling is the maximum,
        // never a measured current frequency.
        max_frequency_oc_hz: max_frequency_hz,
        voltage_mv: None,
        voltage_max_mv: None,
        voltage_max_oc_mv: None,
        max_transition_latency: None,
    }
}

/// Convert a live power draw and limit (mW) into `DXGK_ADAPTER_PERFDATA.Power`
/// (tenths of a percent: 1000 = 100%). Checked and fail-closed: `None` when
/// either input is absent, the limit is zero, or the result would overflow
/// the 32-bit wire field. Never substitutes a policy or default percent.
pub fn power_tenths_percent(draw_mw: Option<u32>, limit_mw: Option<u32>) -> Option<u32> {
    let draw_mw = draw_mw?;
    let limit_mw = limit_mw?;
    if limit_mw == 0 {
        return None;
    }
    let scaled = u64::from(draw_mw).checked_mul(1_000)?;
    let tenths = scaled / u64::from(limit_mw);
    u32::try_from(tenths).ok()
}

/// T3 builder: assemble WDDM adapter performance values from a policy
/// row plus live telemetry snapshot fields.
///
/// - Current fields (memory frequency, fan RPM, power, temperature)
///   come only from live snapshot values; absent inputs stay `None`.
/// - `max_memory_frequency_hz` / `max_memory_frequency_oc_hz` use a
///   snapshot maximum if a validated live source supplied one, else
///   the labelled policy ceiling (zero policy row -> unavailable; the
///   OC ceiling mirrors the policy maximum until an OC source exists).
/// - Power percent is derived only when both draw and limit are present
///   (see [`power_tenths_percent`]); bandwidth stays unavailable until a
///   cumulative-counter source is pinned.
pub fn adapter_perfdata_from(
    policy: &NvmlPolicy,
    snapshot: &GpuTelemetrySnapshot,
) -> AdapterPerfData {
    let policy_max_memory_hz = match policy.clocks.memory_max_khz {
        0 => None,
        khz => Some(u64::from(khz) * 1_000),
    };
    let mut perf = to_adapter_perfdata(snapshot);
    if perf.max_memory_frequency_hz.is_none() {
        perf.max_memory_frequency_hz = policy_max_memory_hz;
    }
    if perf.max_memory_frequency_oc_hz.is_none() {
        // No OC source exists yet: mirror the labelled policy maximum.
        perf.max_memory_frequency_oc_hz = policy_max_memory_hz;
    }
    if perf.power_tenths_percent.is_none() {
        perf.power_tenths_percent =
            power_tenths_percent(snapshot.power_draw_mw, snapshot.power_limit_mw);
    }
    perf
}

/// Logical values for `DXGK_ADAPTER_PERFDATACAPS` (public layout:
/// `MaxMemoryBandwidth`, `MaxPCIEBandwidth` in bytes per second;
/// `MaxFanRPM`; `TemperatureMax`/`TemperatureWarning` in deci-Celsius).
///
/// Every field is optional: `None` means no validated source backs the
/// value, and the KMD seat must emit wire zero for it (the struct has
/// no validity bits) while still treating it as unavailable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AdapterPerfDataCaps {
    pub max_memory_bandwidth_bytes: Option<u64>,
    pub max_pcie_bandwidth_bytes: Option<u64>,
    pub max_fan_rpm: Option<u32>,
    pub temperature_max_deci_c: Option<u32>,
    pub temperature_warning_deci_c: Option<u32>,
}

/// T1 builder: derive adapter-perf caps from policy plus a live-probed
/// PCIe link, per the telemetry wiring spec §6/T1.
///
/// - `TemperatureMax`/`TemperatureWarning` pass through the policy
///   thermal trips (`shutdown_deci_c`/`slowdown_deci_c`). These are
///   labelled POLICY values (generation defaults, UNVERIFIED per SKU),
///   never measurements.
/// - `MaxPCIEBandwidth` converts `PcieGen::bandwidth_gbit_s(lanes)`
///   from Gbit/s to bytes/s only when both the generation and the lane
///   count are known live/probed by the caller. The policy row's
///   `max_pcie_gen` ceiling alone never produces a value.
/// - `MaxMemoryBandwidth` and `MaxFanRPM` stay `None`: `policy_for`
///   carries no validated memory bus width or fan maximum, and
///   deriving either from a clock alone would be a fabrication.
/// - A zeroed policy row (no power policy present, e.g. Rubin) yields
///   all `None`: the shared helper's thermal defaults are not a
///   validated row for such an architecture.
pub fn caps_from_policy(
    policy: &NvmlPolicy,
    pcie_gen: Option<PcieGen>,
    lanes: Option<u8>,
) -> AdapterPerfDataCaps {
    if !policy.power.present() {
        return AdapterPerfDataCaps::default();
    }
    let nonzero = |value: u32| (value != 0).then_some(value);
    let max_pcie_bandwidth_bytes = match (pcie_gen, lanes) {
        (Some(pcie_gen), Some(lanes)) if lanes != 0 => {
            let gbit_s = u64::from(pcie_gen.bandwidth_gbit_s(lanes));
            // Gbit/s -> B/s; checked, so an overflowing rate is unavailable.
            gbit_s
                .checked_mul(1_000_000_000)
                .map(|bits| bits / 8)
                .filter(|bytes| *bytes != 0)
        }
        _ => None,
    };
    AdapterPerfDataCaps {
        max_memory_bandwidth_bytes: None,
        max_pcie_bandwidth_bytes,
        max_fan_rpm: None,
        temperature_max_deci_c: nonzero(policy.thermal.shutdown_deci_c),
        temperature_warning_deci_c: nonzero(policy.thermal.slowdown_deci_c),
    }
}

/// Outcome of the pointer-bearing BUS_GET_INFO escape branch, decided
/// purely so the KMD seat stays a thin transporter (spec §2.4.1 as
/// corrected by adversary-4 F2; escape-vs-telemetry composition per
/// B ruling section 30): forwarded data is REAL only when ownership
/// validated, the forward was allowlisted/gate-allowed, a GSP session
/// was live, and the forward returned `OK`. Every other path refuses
/// with a non-OK status and must not copy anything back to the caller
/// buffer — never masked as OK over zero-filled data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BusEscapeOutcome {
    /// RM status to report in the escape reply header.
    pub status: NvStatus,
    /// True only when the live-forwarded buffer may be copied back.
    pub copy_back_live_data: bool,
}

/// Map (ownership ok?, forward allowed?, session live?, forward result
/// status) to the escape outcome, by B ruling section 30 precedence:
///
/// 1. Ownership failure refuses `INVALID_CLIENT` — no forward is made
///    and nothing is copied back (fail-closed; a rejected caller must
///    not touch the caller buffer).
/// 2. Allowlist/gate denial refuses `NOT_SUPPORTED` — no live call,
///    no copy-back.
/// 3. No live session refuses `NOT_SUPPORTED` — no copy-back
///    (telemetry de-fabrication wins over stale OK claims).
/// 4. A forward failure status passes through honestly — never masked
///    to OK, no copy-back.
/// 5. Only `Some(OK)` past every gate counts as live data and may copy
///    back.
///
/// `forward` is the status value the live forward produced (`Ok` and
/// `Err` collapse to the same value here); callers pass `None` when no
/// forward was attempted.
pub const fn bus_escape_outcome(
    ownership_ok: bool,
    forward_allowed: bool,
    session_live: bool,
    forward: Option<NvStatus>,
) -> BusEscapeOutcome {
    if !ownership_ok {
        return BusEscapeOutcome {
            status: NvStatus::INVALID_CLIENT,
            copy_back_live_data: false,
        };
    }
    if !forward_allowed || !session_live {
        return BusEscapeOutcome {
            status: NvStatus::NOT_SUPPORTED,
            copy_back_live_data: false,
        };
    }
    match forward {
        Some(status) if status.0 == NvStatus::OK.0 => BusEscapeOutcome {
            status: NvStatus::OK,
            copy_back_live_data: true,
        },
        Some(status) => BusEscapeOutcome {
            status,
            copy_back_live_data: false,
        },
        None => BusEscapeOutcome {
            status: NvStatus::NOT_SUPPORTED,
            copy_back_live_data: false,
        },
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodeError {
    Truncated,
    UnsupportedCommand,
    InvalidValue,
    CountOutOfRange,
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, DecodeError> {
    let end = offset.checked_add(4).ok_or(DecodeError::Truncated)?;
    let slice = bytes.get(offset..end).ok_or(DecodeError::Truncated)?;
    let raw: [u8; 4] = slice.try_into().map_err(|_| DecodeError::Truncated)?;
    Ok(u32::from_le_bytes(raw))
}

/// Encodes the count plus `(index, output-data)` entries for `FB_GET_INFO_V2`.
/// `output` must have space for exactly the requested prefix; the remaining bytes are untouched.
pub fn encode_fb_info_v2_request(indices: &[u32], output: &mut [u8]) -> Result<usize, DecodeError> {
    if indices.is_empty() {
        return Err(DecodeError::InvalidValue);
    }
    if indices.len() > FbInfoList::MAX_ENTRIES {
        return Err(DecodeError::CountOutOfRange);
    }
    let required = indices
        .len()
        .checked_mul(8)
        .and_then(|size| size.checked_add(4))
        .ok_or(DecodeError::CountOutOfRange)?;
    if output.len() < required {
        return Err(DecodeError::Truncated);
    }
    let out = output.get_mut(..required).ok_or(DecodeError::Truncated)?;
    out.fill(0);
    write_u32(out, 0, indices.len() as u32)?;
    for (i, index) in indices.iter().copied().enumerate() {
        let offset = 4 + i * 8;
        write_u32(out, offset, index)?;
    }
    Ok(required)
}

/// Encodes the fixed-array `BUS_GET_INFO_V2` request for selected indexed values.
pub fn encode_bus_info_v2_request(
    indices: &[u32],
    output: &mut [u8],
) -> Result<usize, DecodeError> {
    const MAX_ENTRIES: usize = 0x34;
    if indices.is_empty() {
        return Err(DecodeError::InvalidValue);
    }
    if indices.len() > MAX_ENTRIES {
        return Err(DecodeError::CountOutOfRange);
    }
    let required = indices
        .len()
        .checked_mul(8)
        .and_then(|size| size.checked_add(4))
        .ok_or(DecodeError::CountOutOfRange)?;
    let out = output.get_mut(..required).ok_or(DecodeError::Truncated)?;
    out.fill(0);
    write_u32(out, 0, indices.len() as u32)?;
    for (i, index) in indices.iter().copied().enumerate() {
        write_u32(out, 4 + i * 8, index)?;
    }
    Ok(required)
}

fn write_u32(bytes: &mut [u8], offset: usize, value: u32) -> Result<(), DecodeError> {
    let end = offset.checked_add(4).ok_or(DecodeError::Truncated)?;
    let field = bytes.get_mut(offset..end).ok_or(DecodeError::Truncated)?;
    field.copy_from_slice(&value.to_le_bytes());
    Ok(())
}

/// Decodes fixed or indexed-list replies in this repository's control shapes.
///
/// `CLK_GET_INFO`, thermal, PMGR, fan, and PERF layouts here are the repo
/// shapes, not asserted as universal NVIDIA SDK ABI layouts. The local
/// dispatcher refuses thermal/PMGR/fan/PERF controls without a live
/// source (T5), so those replies can only arrive via a live GSP-RM
/// forward. Unknown and pointer-bearing replies are not guessed.
pub fn decode_repo_control_reply(
    command: u32,
    bytes: &[u8],
    snapshot: &mut GpuTelemetrySnapshot,
) -> Result<(), DecodeError> {
    match command {
        control::THERMAL_GET_TEMPERATURE => {
            let value = read_u32(bytes, 4)?;
            if value > 125 {
                return Err(DecodeError::InvalidValue);
            }
            snapshot.temperature_deci_c = value.checked_mul(10);
        }
        control::CLK_GET_INFO => {
            let graphics_khz = read_u32(bytes, 4)?;
            let memory_khz = read_u32(bytes, 8)?;
            snapshot.graphics_clock_khz = Some(graphics_khz);
            snapshot.memory_clock_khz = Some(memory_khz);
        }
        control::FB_GET_INFO_V2 => {
            let fb = FbInfoList::decode(bytes)?;
            snapshot.fb_physical_kb = fb.value(control::FB_INFO_RAM_SIZE_KB);
            snapshot.fb_heap_free_kb = fb.value(control::FB_INFO_HEAP_FREE_KB);
        }
        control::BUS_GET_INFO_V2 => {
            let bus = BusInfoList::decode(bytes)?;
            if let Some(link) = bus.value(control::BUS_INFO_PCIE_GPU_LINK_CTRL_STATUS) {
                let speed_code = ((link >> 16) & 0x0f) as u8;
                let width_code = ((link >> 20) & 0x3f) as u8;
                if speed_code > 6 || !matches!(width_code, 0 | 1 | 2 | 4 | 8 | 12 | 16 | 32) {
                    return Err(DecodeError::InvalidValue);
                }
                snapshot.pcie_link_speed_code = (speed_code != 0).then_some(speed_code);
                snapshot.pcie_link_width_lanes = (width_code != 0).then_some(width_code);
            }
        }
        control::PERF_GET_UTILIZATION => {
            if bytes.len() < 16 {
                return Err(DecodeError::Truncated);
            }
            let value = read_u32(bytes, 0)?;
            if value > 100 {
                return Err(DecodeError::InvalidValue);
            }
            snapshot.gpu_util_percent = Some(value);
        }
        control::PMGR_PWR_MONITOR_GET_STATUS => {
            let power_draw_mw = read_u32(bytes, 0)?;
            let power_limit_mw = read_u32(bytes, 4)?;
            let _limit = read_u32(bytes, 8)?;
            snapshot.power_draw_mw = Some(power_draw_mw);
            snapshot.power_limit_mw = Some(power_limit_mw);
        }
        control::FAN_COOLER_GET_STATUS => {
            let duty = read_u32(bytes, 0)?;
            if duty > 100 {
                return Err(DecodeError::InvalidValue);
            }
            let rpm = read_u32(bytes, 4)?;
            snapshot.fan_duty_percent = Some(duty);
            snapshot.fan_rpm = Some(rpm);
        }
        control::GPU_GET_ENGINE_LOAD_TIMES => return Err(DecodeError::UnsupportedCommand),
        _ => return Err(DecodeError::UnsupportedCommand),
    }
    Ok(())
}

/// Borrowed view of the fixed-array `NV2080_CTRL_CMD_GPU_GET_ENGINE_LOAD_TIMES` response.
/// source: `ctrl2080gpu.h:3911-3918` (`engineCount`, `engineList`, aligned `u64` times, init flags).
#[derive(Clone, Copy, Debug)]
pub struct EngineLoadTimes<'a> {
    bytes: &'a [u8],
    count: usize,
}

/// Borrowed `NV2080_CTRL_FB_GET_INFO_V2_PARAMS` list view. Each element is two dwords
/// (`index`, `data`) and the count controls the valid prefix.
/// source: `ctrl2080fb.h:490-496`, `ctrlxxxx.h:71-74`, `controls.rs:558-577`.
#[derive(Clone, Copy, Debug)]
pub struct FbInfoList<'a> {
    bytes: &'a [u8],
    count: usize,
}

/// Borrowed `NV2080_CTRL_BUS_GET_INFO_V2_PARAMS` indexed list view.
/// source: `ctrl2080bus.h:637-643`; entry layout is `NV2080_CTRL_BUS_INFO` (index + data dwords).
#[derive(Clone, Copy, Debug)]
pub struct BusInfoList<'a> {
    bytes: &'a [u8],
    count: usize,
}

impl<'a> BusInfoList<'a> {
    pub const MAX_ENTRIES: usize = 0x34;

    pub fn decode(bytes: &'a [u8]) -> Result<Self, DecodeError> {
        if bytes.len() < 12 {
            return Err(DecodeError::Truncated);
        }
        let count = read_u32(bytes, 0)? as usize;
        if count > Self::MAX_ENTRIES {
            return Err(DecodeError::CountOutOfRange);
        }
        let required = count
            .checked_mul(8)
            .and_then(|size| size.checked_add(4))
            .ok_or(DecodeError::CountOutOfRange)?;
        if bytes.len() < required {
            return Err(DecodeError::Truncated);
        }
        Ok(Self { bytes, count })
    }

    pub fn value(self, index: u32) -> Option<u32> {
        for entry in 0..self.count {
            let offset = 4 + entry * 8;
            if read_u32(self.bytes, offset).ok()? == index {
                return read_u32(self.bytes, offset + 4).ok();
            }
        }
        None
    }
}

impl<'a> FbInfoList<'a> {
    pub const MAX_ENTRIES: usize = 0x80;

    pub fn decode(bytes: &'a [u8]) -> Result<Self, DecodeError> {
        if bytes.len() < 12 {
            return Err(DecodeError::Truncated);
        }
        let count = read_u32(bytes, 0)? as usize;
        if count > Self::MAX_ENTRIES {
            return Err(DecodeError::CountOutOfRange);
        }
        let required = count
            .checked_mul(8)
            .and_then(|size| size.checked_add(4))
            .ok_or(DecodeError::CountOutOfRange)?;
        if bytes.len() < required {
            return Err(DecodeError::Truncated);
        }
        Ok(Self { bytes, count })
    }

    pub fn value(self, index: u32) -> Option<u32> {
        for entry in 0..self.count {
            let offset = 4 + entry * 8;
            if read_u32(self.bytes, offset).ok()? == index {
                return read_u32(self.bytes, offset + 4).ok();
            }
        }
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EngineLoadTime {
    pub engine_descriptor: u32,
    pub load_time: u64,
    pub initialized: bool,
}

impl<'a> EngineLoadTimes<'a> {
    pub const MAX_ENTRIES: usize = 0xcd;
    const ENGINE_IDS_OFFSET: usize = 4;
    const LOAD_TIMES_OFFSET: usize = 0x338;
    // 4-byte count + 0xcd 4-byte IDs = 0x338; 0xcd 8-byte times then end at 0x9a0.
    const INITIALIZED_OFFSET: usize = 0x9a0;
    const REQUIRED_BYTES: usize = 0xa6d;

    pub fn decode(bytes: &'a [u8]) -> Result<Self, DecodeError> {
        if bytes.len() < Self::REQUIRED_BYTES {
            return Err(DecodeError::Truncated);
        }
        let count = read_u32(bytes, 0)? as usize;
        if count > Self::MAX_ENTRIES {
            return Err(DecodeError::CountOutOfRange);
        }
        Ok(Self { bytes, count })
    }

    pub const fn len(self) -> usize {
        self.count
    }

    pub const fn is_empty(self) -> bool {
        self.count == 0
    }

    pub fn get(self, index: usize) -> Option<EngineLoadTime> {
        if index >= self.count {
            return None;
        }
        let id = read_u32(self.bytes, Self::ENGINE_IDS_OFFSET + index * 4).ok()?;
        let time_off = Self::LOAD_TIMES_OFFSET + index * 8;
        let time_bytes = self.bytes.get(time_off..time_off + 8)?;
        let raw_time: [u8; 8] = time_bytes.try_into().ok()?;
        let load_time = u64::from_le_bytes(raw_time);
        let initialized = *self.bytes.get(Self::INITIALIZED_OFFSET + index)? != 0;
        Some(EngineLoadTime {
            engine_descriptor: id,
            load_time,
            initialized,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put32(bytes: &mut [u8], off: usize, value: u32) {
        bytes[off..off + 4].copy_from_slice(&value.to_le_bytes());
    }

    #[test]
    fn decodes_fixed_repo_control_replies_and_maps_wddm_values() {
        let mut s = GpuTelemetrySnapshot::default();
        let mut temperature = [0; 8];
        put32(&mut temperature, 4, 42);
        decode_repo_control_reply(control::THERMAL_GET_TEMPERATURE, &temperature, &mut s).unwrap();
        assert_eq!(s.temperature_deci_c, Some(420));

        let mut clocks = [0; 12];
        put32(&mut clocks, 4, 1_500_000);
        put32(&mut clocks, 8, 7_000_000);
        decode_repo_control_reply(control::CLK_GET_INFO, &clocks, &mut s).unwrap();
        assert_eq!(s.graphics_clock_khz, Some(1_500_000));
        assert_eq!(s.memory_clock_khz, Some(7_000_000));

        let mut fan = [0; 8];
        put32(&mut fan, 0, 35);
        put32(&mut fan, 4, 1_240);
        decode_repo_control_reply(control::FAN_COOLER_GET_STATUS, &fan, &mut s).unwrap();
        assert_eq!(s.fan_rpm, Some(1_240));

        let mut power = [0; 12];
        put32(&mut power, 0, 90_000);
        put32(&mut power, 4, 250_000);
        put32(&mut power, 8, 250_000);
        decode_repo_control_reply(control::PMGR_PWR_MONITOR_GET_STATUS, &power, &mut s).unwrap();
        assert_eq!(s.power_draw_mw, Some(90_000));
        assert_eq!(s.power_limit_mw, Some(250_000));

        let mut util = [0; 16];
        put32(&mut util, 0, 34);
        decode_repo_control_reply(control::PERF_GET_UTILIZATION, &util, &mut s).unwrap();
        assert_eq!(s.gpu_util_percent, Some(34));
        let perf = to_adapter_perfdata(&s);
        assert_eq!(perf.memory_frequency_hz, Some(7_000_000_000));
        assert_eq!(perf.temperature_deci_c, Some(420));
    }

    #[test]
    fn rejects_truncation_invalid_values_and_opaque_controls() {
        let mut s = GpuTelemetrySnapshot::default();
        assert_eq!(
            decode_repo_control_reply(control::CLK_GET_INFO, &[0; 11], &mut s),
            Err(DecodeError::Truncated)
        );
        assert_eq!(
            decode_repo_control_reply(control::PERF_GET_UTILIZATION, &[0; 4], &mut s),
            Err(DecodeError::Truncated)
        );
        let mut invalid = [0; 8];
        put32(&mut invalid, 4, 126);
        assert_eq!(
            decode_repo_control_reply(control::THERMAL_GET_TEMPERATURE, &invalid, &mut s),
            Err(DecodeError::InvalidValue)
        );
        let mut truncated_fb = [0u8; 8];
        put32(&mut truncated_fb, 0, 1);
        assert_eq!(
            decode_repo_control_reply(control::FB_GET_INFO_V2, &truncated_fb, &mut s),
            Err(DecodeError::Truncated)
        );
    }

    #[test]
    fn decodes_engine_load_arrays_with_bounds_checks() {
        let mut wire = [0u8; EngineLoadTimes::REQUIRED_BYTES];
        put32(&mut wire, 0, 1);
        put32(&mut wire, EngineLoadTimes::ENGINE_IDS_OFFSET, 0x1234);
        wire[EngineLoadTimes::LOAD_TIMES_OFFSET..EngineLoadTimes::LOAD_TIMES_OFFSET + 8]
            .copy_from_slice(&0x0102_0304_0506_0708u64.to_le_bytes());
        wire[EngineLoadTimes::INITIALIZED_OFFSET] = 1;
        let view = EngineLoadTimes::decode(&wire).unwrap();
        assert_eq!(
            view.get(0),
            Some(EngineLoadTime {
                engine_descriptor: 0x1234,
                load_time: 0x0102_0304_0506_0708,
                initialized: true,
            })
        );
        assert!(view.get(1).is_none());
        assert_eq!(
            EngineLoadTimes::decode(&wire[..wire.len() - 1]).err(),
            Some(DecodeError::Truncated)
        );
        put32(&mut wire, 0, 0xce);
        assert_eq!(
            EngineLoadTimes::decode(&wire).err(),
            Some(DecodeError::CountOutOfRange)
        );
    }

    #[test]
    fn decodes_fb_info_capacity_without_calling_it_vidmm_usage() {
        let mut reply = [0u8; 20];
        put32(&mut reply, 0, 2);
        put32(&mut reply, 4, control::FB_INFO_RAM_SIZE_KB);
        put32(&mut reply, 8, 8 * 1024 * 1024);
        put32(&mut reply, 12, control::FB_INFO_HEAP_FREE_KB);
        put32(&mut reply, 16, 6 * 1024 * 1024);
        let mut snapshot = GpuTelemetrySnapshot::default();
        decode_repo_control_reply(control::FB_GET_INFO_V2, &reply, &mut snapshot).unwrap();
        assert_eq!(snapshot.fb_physical_kb, Some(8 * 1024 * 1024));
        assert_eq!(snapshot.fb_heap_free_kb, Some(6 * 1024 * 1024));
        assert_eq!(snapshot.memory, None);
        assert_eq!(
            FbInfoList::decode(&reply[..19]).err(),
            Some(DecodeError::Truncated)
        );
    }

    #[test]
    fn encodes_documented_fb_info_index_list_and_checks_capacity() {
        let mut request = [0xaau8; 20];
        let len = encode_fb_info_v2_request(
            &[control::FB_INFO_RAM_SIZE_KB, control::FB_INFO_HEAP_FREE_KB],
            &mut request,
        )
        .unwrap();
        assert_eq!(len, 20);
        assert_eq!(&request[..4], &2u32.to_le_bytes());
        assert_eq!(&request[4..8], &control::FB_INFO_RAM_SIZE_KB.to_le_bytes());
        assert_eq!(
            &request[12..16],
            &control::FB_INFO_HEAP_FREE_KB.to_le_bytes()
        );
        assert_eq!(request[8..12], [0; 4]);
        assert_eq!(
            encode_fb_info_v2_request(&[1], &mut [0; 11]),
            Err(DecodeError::Truncated)
        );
        assert_eq!(
            encode_fb_info_v2_request(&[], &mut [0; 12]),
            Err(DecodeError::InvalidValue)
        );
    }

    #[test]
    fn encodes_and_decodes_pcie_link_status_from_bus_info_list() {
        let mut request = [0u8; 12];
        assert_eq!(
            encode_bus_info_v2_request(
                &[control::BUS_INFO_PCIE_GPU_LINK_CTRL_STATUS],
                &mut request,
            ),
            Ok(12)
        );
        assert_eq!(
            encode_bus_info_v2_request(&[], &mut request),
            Err(DecodeError::InvalidValue)
        );
        assert_eq!(
            &request[4..8],
            &control::BUS_INFO_PCIE_GPU_LINK_CTRL_STATUS.to_le_bytes()
        );

        let mut reply = request;
        let status = (3u32 << 16) | (0x10 << 20); // 8.0 GT/s, x16 per ctrl2080bus.h fields.
        put32(&mut reply, 8, status);
        let mut snapshot = GpuTelemetrySnapshot::default();
        assert_eq!(
            decode_repo_control_reply(control::BUS_GET_INFO_V2, &reply, &mut snapshot),
            Ok(())
        );
        assert_eq!(snapshot.pcie_link_speed_code, Some(3));
        assert_eq!(snapshot.pcie_link_width_lanes, Some(16));
        assert_eq!(
            BusInfoList::decode(&reply[..11]).err(),
            Some(DecodeError::Truncated)
        );
    }

    #[test]
    fn memory_accounting_requires_real_bounded_group_values() {
        let value = memory_usage(
            MemoryPoolUsage {
                capacity_bytes: 10,
                budget_bytes: 8,
                used_bytes: 7,
            },
            MemoryPoolUsage {
                capacity_bytes: 20,
                budget_bytes: 12,
                used_bytes: 5,
            },
        )
        .unwrap();
        assert_eq!(
            value.dedicated,
            Some(MemoryPoolUsage {
                capacity_bytes: 10,
                budget_bytes: 8,
                used_bytes: 7,
            })
        );
        assert_eq!(
            memory_usage(
                MemoryPoolUsage {
                    capacity_bytes: 10,
                    budget_bytes: 8,
                    used_bytes: 9
                },
                MemoryPoolUsage::default(),
            ),
            Err(MemoryAccountingError::UsageExceedsBudget)
        );
    }

    #[test]
    fn caps_from_policy_never_emits_fabricated_constants_for_any_arch() {
        use crate::gpu::chip_arch::ArchFamily;
        use crate::gpu::nvml_policy_model::policy_for;

        // The pre-T1 KMD seat emitted these for every SKU; none may be
        // reachable from the builder for any architecture.
        const FABRICATED_MEM_BW: u64 = 1_792_000_000_000;
        const FABRICATED_PCIE_BW: u64 = 64_000_000_000;
        const FABRICATED_FAN_RPM: u32 = 3200;
        const FABRICATED_TEMP_MAX: u32 = 900;
        const FABRICATED_TEMP_WARN: u32 = 880;

        for arch in [
            ArchFamily::Maxwell1,
            ArchFamily::Maxwell2,
            ArchFamily::Pascal,
            ArchFamily::Volta,
            ArchFamily::Turing,
            ArchFamily::Ampere,
            ArchFamily::Hopper,
            ArchFamily::Ada,
            ArchFamily::Blackwell1,
            ArchFamily::Blackwell2,
            ArchFamily::Rubin,
        ] {
            let policy = policy_for(arch);
            // No live-probed PCIe link in this call: PCIe stays unavailable
            // even though the policy row carries a generation ceiling.
            let caps = caps_from_policy(&policy, None, None);
            assert_ne!(
                caps.max_memory_bandwidth_bytes,
                Some(FABRICATED_MEM_BW),
                "{arch:?}"
            );
            assert_ne!(
                caps.max_pcie_bandwidth_bytes,
                Some(FABRICATED_PCIE_BW),
                "{arch:?}"
            );
            assert_ne!(caps.max_fan_rpm, Some(FABRICATED_FAN_RPM), "{arch:?}");
            assert_ne!(
                caps.temperature_max_deci_c,
                Some(FABRICATED_TEMP_MAX),
                "{arch:?}"
            );
            assert_ne!(
                caps.temperature_warning_deci_c,
                Some(FABRICATED_TEMP_WARN),
                "{arch:?}"
            );
            if policy.power.present() {
                assert_eq!(caps.max_memory_bandwidth_bytes, None, "{arch:?}");
                assert_eq!(caps.max_pcie_bandwidth_bytes, None, "{arch:?}");
                assert_eq!(caps.max_fan_rpm, None, "{arch:?}");
                // Thermal trips pass through from the model's own rows.
                assert_eq!(
                    caps.temperature_max_deci_c,
                    Some(policy.thermal.shutdown_deci_c),
                    "{arch:?}"
                );
                assert_eq!(
                    caps.temperature_warning_deci_c,
                    Some(policy.thermal.slowdown_deci_c),
                    "{arch:?}"
                );
            } else {
                // Zeroed row (Rubin): the power-present guard must keep
                // every field unavailable, including the thermal trips
                // the shared row helper still fills in. This is the pin
                // that kills a guard-drop mutant in this sweep itself.
                assert_eq!(caps, AdapterPerfDataCaps::default(), "{arch:?}");
            }
        }
    }

    #[test]
    fn caps_from_policy_zero_valued_thermal_trips_are_unavailable() {
        use crate::gpu::chip_arch::ArchFamily;
        use crate::gpu::nvml_policy_model::{ClockLimits, NvmlPolicy, PowerPolicy, ThermalPolicy};

        // Present power row with zero-valued trips: a zero trip is
        // unavailable (None), never Some(0). This pins the nonzero()
        // conversion in caps_from_policy.
        let policy = NvmlPolicy {
            arch: ArchFamily::Ampere,
            power: PowerPolicy {
                min_mw: 80_000,
                default_mw: 320_000,
                max_mw: 400_000,
            },
            thermal: ThermalPolicy {
                slowdown_deci_c: 850,
                shutdown_deci_c: 0,
                acoustic_deci_c: None,
            },
            clocks: ClockLimits {
                graphics_max_khz: 1_900_000,
                sm_max_khz: 1_900_000,
                memory_max_khz: 19_500_000,
                video_max_khz: 1_900_000,
            },
            max_pcie_gen: None,
        };
        let caps = caps_from_policy(&policy, None, None);
        assert_eq!(caps.temperature_max_deci_c, None);
        assert_eq!(caps.temperature_warning_deci_c, Some(850));

        let policy = NvmlPolicy {
            thermal: ThermalPolicy {
                slowdown_deci_c: 0,
                shutdown_deci_c: 0,
                acoustic_deci_c: None,
            },
            ..policy
        };
        let caps = caps_from_policy(&policy, None, None);
        assert_eq!(caps.temperature_max_deci_c, None);
        assert_eq!(caps.temperature_warning_deci_c, None);
    }

    #[test]
    fn caps_from_policy_rubin_zero_row_is_all_unavailable() {
        use crate::gpu::chip_arch::ArchFamily;
        use crate::gpu::nvml_policy_model::{policy_for, PcieGen};

        let policy = policy_for(ArchFamily::Rubin);
        assert!(!policy.power.present());
        assert_eq!(
            caps_from_policy(&policy, None, None),
            AdapterPerfDataCaps::default()
        );
        // Even a supplied link cannot resurrect a zeroed policy row.
        assert_eq!(
            caps_from_policy(&policy, Some(PcieGen::Gen5), Some(16)),
            AdapterPerfDataCaps::default()
        );
    }

    #[test]
    fn caps_from_policy_pcie_bandwidth_requires_gen_and_lanes() {
        use crate::gpu::chip_arch::ArchFamily;
        use crate::gpu::nvml_policy_model::{policy_for, PcieGen};

        let policy = policy_for(ArchFamily::Ampere);
        // Gen4 x16 = 256 Gbit/s = 32_000_000_000 B/s (derived, checked).
        assert_eq!(
            caps_from_policy(&policy, Some(PcieGen::Gen4), Some(16)).max_pcie_bandwidth_bytes,
            Some(32_000_000_000)
        );
        // Gen5 x16 = 512 Gbit/s = 64_000_000_000 B/s by arithmetic, not
        // by the old all-SKU constant (Ampere policy above differs).
        assert_eq!(
            caps_from_policy(
                &policy_for(ArchFamily::Blackwell2),
                Some(PcieGen::Gen5),
                Some(16)
            )
            .max_pcie_bandwidth_bytes,
            Some(64_000_000_000)
        );
        // Missing either live input, or zero lanes, stays unavailable.
        for (pcie_gen, lanes) in [
            (None, Some(16)),
            (Some(PcieGen::Gen4), None),
            (Some(PcieGen::Gen4), Some(0)),
            (None, None),
        ] {
            assert_eq!(
                caps_from_policy(&policy, pcie_gen, lanes).max_pcie_bandwidth_bytes,
                None,
                "pcie_gen={pcie_gen:?} lanes={lanes:?}"
            );
        }
    }

    #[test]
    fn bus_escape_outcome_only_live_ok_copies_back() {
        use nv_win_abi::NvStatus;

        // Live session + forward OK: the one REAL path.
        assert_eq!(
            bus_escape_outcome(true, true, true, Some(NvStatus::OK)),
            BusEscapeOutcome {
                status: NvStatus::OK,
                copy_back_live_data: true,
            }
        );
        // Forward failure statuses pass through and copy nothing back;
        // they must never be masked as OK over zero-filled entries.
        for failure in [
            NvStatus::TIMEOUT,
            NvStatus::NOT_SUPPORTED,
            NvStatus::INVALID_ARGUMENT,
        ] {
            assert_eq!(
                bus_escape_outcome(true, true, true, Some(failure)),
                BusEscapeOutcome {
                    status: failure,
                    copy_back_live_data: false,
                },
                "forward={failure:?}"
            );
        }
        assert_eq!(
            bus_escape_outcome(true, true, true, None),
            BusEscapeOutcome {
                status: NvStatus::NOT_SUPPORTED,
                copy_back_live_data: false,
            }
        );
        // No GSP session: refuse even if a stale status claims OK.
        for forward in [None, Some(NvStatus::OK), Some(NvStatus::TIMEOUT)] {
            assert_eq!(
                bus_escape_outcome(true, true, false, forward),
                BusEscapeOutcome {
                    status: NvStatus::NOT_SUPPORTED,
                    copy_back_live_data: false,
                },
                "forward={forward:?}"
            );
        }
    }

    #[test]
    fn bus_escape_outcome_precedence_b_ruling_30() {
        use nv_win_abi::NvStatus;
        // B ruling section 30 precedence (escape-vs-telemetry
        // composition): (1) ownership fail -> INVALID_CLIENT, no copy-back
        // (fail-closed amendment); (2) allowlist/gate deny ->
        // NOT_SUPPORTED, no copy-back; (3) null session -> NOT_SUPPORTED,
        // no copy-back; (4) forward Err captured honestly, never masked
        // to OK; (5) live Ok copies back only via copy_back_live_data.
        // Args: (ownership_ok, forward_allowed, session_live, forward).
        // Rule 1 beats a live OK forward.
        assert_eq!(
            bus_escape_outcome(false, true, true, Some(NvStatus::OK)),
            BusEscapeOutcome {
                status: NvStatus::INVALID_CLIENT,
                copy_back_live_data: false,
            }
        );
        // Rule 1 beats rule 2.
        assert_eq!(
            bus_escape_outcome(false, false, true, Some(NvStatus::OK)),
            BusEscapeOutcome {
                status: NvStatus::INVALID_CLIENT,
                copy_back_live_data: false,
            }
        );
        // Rule 2: allowlist/gate deny refuses even a live OK claim.
        assert_eq!(
            bus_escape_outcome(true, false, true, Some(NvStatus::OK)),
            BusEscapeOutcome {
                status: NvStatus::NOT_SUPPORTED,
                copy_back_live_data: false,
            }
        );
        // Rule 3: null session refuses (telemetry de-fabrication wins).
        assert_eq!(
            bus_escape_outcome(true, true, false, Some(NvStatus::OK)),
            BusEscapeOutcome {
                status: NvStatus::NOT_SUPPORTED,
                copy_back_live_data: false,
            }
        );
        // Rule 4: honest Err capture, never masked to OK.
        assert_eq!(
            bus_escape_outcome(true, true, true, Some(NvStatus::TIMEOUT)),
            BusEscapeOutcome {
                status: NvStatus::TIMEOUT,
                copy_back_live_data: false,
            }
        );
        // Rule 5: live Ok is the only copy-back path.
        assert_eq!(
            bus_escape_outcome(true, true, true, Some(NvStatus::OK)),
            BusEscapeOutcome {
                status: NvStatus::OK,
                copy_back_live_data: true,
            }
        );
    }

    #[test]
    fn node_perf_from_separates_live_current_from_policy_ceiling() {
        use crate::gpu::chip_arch::ArchFamily;
        use crate::gpu::nvml_policy_model::policy_for;

        let ampere = policy_for(ArchFamily::Ampere);
        let expected_max = Some(u64::from(ampere.clocks.graphics_max_khz) * 1_000);

        let live = node_perf_from(&ampere, Some(1_650_000));
        assert_eq!(live.frequency_hz, Some(1_650_000_000));
        assert_eq!(live.max_frequency_hz, expected_max);
        assert_eq!(live.max_frequency_oc_hz, expected_max);
        assert_eq!(live.voltage_mv, None);
        assert_eq!(live.voltage_max_mv, None);
        assert_eq!(live.voltage_max_oc_mv, None);
        assert_eq!(live.max_transition_latency, None);

        let unavailable = node_perf_from(&ampere, None);
        assert_eq!(unavailable.frequency_hz, None);
        assert_eq!(unavailable.max_frequency_hz, expected_max);
        assert_eq!(unavailable.max_frequency_oc_hz, expected_max);
        assert_eq!(node_perf_from(&ampere, Some(0)).frequency_hz, None);

        // Rubin zero row: no policy ceiling and no live sample -> all None.
        let rubin = policy_for(ArchFamily::Rubin);
        assert_eq!(node_perf_from(&rubin, None), NodePerfData::default());
        assert_eq!(
            node_perf_from(&rubin, Some(1_800_000)).frequency_hz,
            Some(1_800_000_000)
        );
        assert_eq!(
            node_perf_from(&rubin, Some(1_800_000)).max_frequency_hz,
            None
        );
    }

    #[test]
    fn power_tenths_percent_is_checked_and_unavailable_on_missing_inputs() {
        assert_eq!(power_tenths_percent(Some(0), Some(575_000)), Some(0));
        assert_eq!(
            power_tenths_percent(Some(575_000), Some(575_000)),
            Some(1000)
        );
        assert_eq!(power_tenths_percent(Some(90_000), Some(250_000)), Some(360));
        // draw * 1000 / 1 overflows the 32-bit wire field -> unavailable.
        assert_eq!(power_tenths_percent(Some(u32::MAX), Some(1)), None);
        // Missing draw/limit or zero limit -> unavailable, never a default.
        assert_eq!(power_tenths_percent(Some(90_000), None), None);
        assert_eq!(power_tenths_percent(None, Some(250_000)), None);
        assert_eq!(power_tenths_percent(Some(90_000), Some(0)), None);
        assert_eq!(power_tenths_percent(None, None), None);
    }

    #[test]
    fn adapter_perfdata_from_keeps_current_live_and_maxima_policy() {
        use crate::gpu::chip_arch::ArchFamily;
        use crate::gpu::nvml_policy_model::policy_for;

        let ampere = policy_for(ArchFamily::Ampere);
        let policy_max = Some(u64::from(ampere.clocks.memory_max_khz) * 1_000);

        let absent = adapter_perfdata_from(&ampere, &GpuTelemetrySnapshot::default());
        assert_eq!(absent.memory_frequency_hz, None);
        assert_eq!(absent.max_memory_frequency_hz, policy_max);
        assert_eq!(absent.max_memory_frequency_oc_hz, policy_max);
        assert_eq!(absent.memory_bandwidth_bytes, None);
        assert_eq!(absent.pcie_bandwidth_bytes, None);
        assert_eq!(absent.fan_rpm, None);
        assert_eq!(absent.power_tenths_percent, None);
        assert_eq!(absent.temperature_deci_c, None);

        let snapshot = GpuTelemetrySnapshot {
            temperature_deci_c: Some(420),
            memory_clock_khz: Some(7_000_000),
            fan_rpm: Some(1240),
            power_draw_mw: Some(90_000),
            power_limit_mw: Some(250_000),
            ..GpuTelemetrySnapshot::default()
        };
        let live = adapter_perfdata_from(&ampere, &snapshot);
        assert_eq!(live.memory_frequency_hz, Some(7_000_000_000));
        assert_eq!(live.max_memory_frequency_hz, policy_max);
        assert_eq!(live.max_memory_frequency_oc_hz, policy_max);
        assert_eq!(live.fan_rpm, Some(1240));
        assert_eq!(live.power_tenths_percent, Some(360));
        assert_eq!(live.temperature_deci_c, Some(420));

        // A live draw without a limit cannot produce a percent.
        let no_limit = GpuTelemetrySnapshot {
            power_draw_mw: Some(90_000),
            ..GpuTelemetrySnapshot::default()
        };
        assert_eq!(
            adapter_perfdata_from(&ampere, &no_limit).power_tenths_percent,
            None
        );

        // Rubin zero row: policy maxima stay unavailable.
        let rubin = policy_for(ArchFamily::Rubin);
        assert_eq!(
            adapter_perfdata_from(&rubin, &GpuTelemetrySnapshot::default()),
            AdapterPerfData::default()
        );
    }

    #[test]
    fn per_engine_utilization_requires_valid_node_and_percent() {
        let mut snapshot = GpuTelemetrySnapshot::default();
        assert_eq!(snapshot.set_engine_utilization(0, 75), Ok(()));
        assert_eq!(snapshot.engine_util_percent[0], Some(75));
        assert_eq!(
            snapshot.set_engine_utilization(0, 101),
            Err(EngineUtilizationError::PercentOutOfRange)
        );
        assert_eq!(
            snapshot.set_engine_utilization(MAX_GPU_ENGINES, 10),
            Err(EngineUtilizationError::NodeOutOfRange)
        );
    }
}
