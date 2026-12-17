//! Pure, bounded codec for the clean-room `GET_TELEMETRY_SNAPSHOT`
//! diagnostic escape (`[A]` custom versioned envelope, `[V]` host tests;
//! unwired — no KMD escape handler consumes it yet).
//!
//! Design provenance (`[A]`): `docs/TELEMETRY_NVML_KERNEL_WIRING_SPEC.md`
//! §5/§6 T8a. This is **not** NVML ABI and claims no proprietary/client
//! compatibility; it is a fixed, pointer-free, read-only record under the
//! existing internal `NVWN` magic so a client can distinguish a measured
//! value from an unavailable field. The QAI perf-data structs have no
//! validity bits, so a wire zero is ambiguous; here every logical field has
//! an explicit validity bit and an absent field is rejected if its value
//! slot is non-zero.
//!
//! Wire envelope (all little-endian):
//! - Request (12 B): `magic = "NVWN"`, `version = 1`, `subtype = 6`
//!   (`GET_TELEMETRY_SNAPSHOT`). No pointers, no length-bearing payload.
//! - Response header (24 B): `magic`, `version` (supported version is
//!   echoed, including on a wrong-version refusal), `subtype`, `status`
//!   (`NvStatus`), `payload_len` (fixed record size on success, 0 on
//!   refusal), `flags` (reserved, must be 0).
//! - Success payload (424 B, total response 448 B, hard bound 4 KiB):
//!   `flags` (bit 0 = identity missing / fallback arch), `arch` code,
//!   two validity bitmask words (64 bits each), fixed 8-byte value slots,
//!   ECC tri-state fields, memory pools, and 16 engine-utilization bytes.
//!
//! Fail-closed rules:
//! - undersized request or output → `INVALID_PARAMETER`; wrong version →
//!   `NOT_SUPPORTED` with the supported version echoed in the response
//!   header; wrong magic/subtype/length/flags/validity bits → error.
//! - No field may be read when its validity bit is clear; absent slots
//!   must be zero on the wire (a non-zero absent slot is rejected).
//! - A measured zero is encoded with its validity bit set and value zero;
//!   an unavailable field has its bit clear. The two never collapse.
//! - Policy maxima/trips occupy dedicated policy slots (never live
//!   measurement slots), and the ECC section keeps the PT-5 tri-state
//!   (`Unsupported`/`Unavailable`/`Reported`) so a failed read cannot look
//!   like all-zero healthy counters.

use super::chip_arch::ArchFamily;
use super::ecc_report::EccReport;
use super::nvml_policy_model::{
    evaluate_throttle, EccCounters, EccStatus, NvmlPolicy, PcieGen, ThrottleInputs,
};
use super::telemetry::{GpuTelemetrySnapshot, MemoryPoolUsage, MemoryUsage};
use nv_win_abi::wddm::NVWIN_ESCAPE_MAGIC;
use nv_win_abi::{NtStatus, NvStatus};

/// Fixed request length: magic + version + subtype only.
pub const GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE: usize = 12;
/// Supported protocol version.
pub const GET_TELEMETRY_SNAPSHOT_VERSION: u32 = 1;
/// Reserved `NVWN` subtype for the read-only telemetry snapshot.
pub const GET_TELEMETRY_SNAPSHOT_SUBTYPE: u32 = 6;
/// Response header length.
pub const GET_TELEMETRY_SNAPSHOT_HEADER_SIZE: usize = 24;
/// Fixed success payload length.
pub const GET_TELEMETRY_SNAPSHOT_PAYLOAD_SIZE: usize = 424;
/// Fixed success response length (header + payload).
pub const GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE: usize =
    GET_TELEMETRY_SNAPSHOT_HEADER_SIZE + GET_TELEMETRY_SNAPSHOT_PAYLOAD_SIZE;
/// Hard output bound from the spec (§5): the fixed record stays well below it.
pub const GET_TELEMETRY_SNAPSHOT_MAX_OUTPUT_BYTES: usize = 4096;

const _: () =
    assert!(GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE <= GET_TELEMETRY_SNAPSHOT_MAX_OUTPUT_BYTES);

// Response header offsets.
const OFF_MAGIC: usize = 0;
const OFF_VERSION: usize = 4;
const OFF_SUBTYPE: usize = 8;
const OFF_STATUS: usize = 12;
const OFF_PAYLOAD_LEN: usize = 16;
const OFF_HEADER_FLAGS: usize = 20;

// Payload header offsets (absolute in response).
const OFF_IDENTITY_FLAGS: usize = GET_TELEMETRY_SNAPSHOT_HEADER_SIZE; // 24
const OFF_ARCH: usize = 28;
const OFF_VALIDITY0: usize = 32;
const OFF_VALIDITY1: usize = 40;
const OFF_SLOTS: usize = 48;

const fn slot(index: usize) -> usize {
    OFF_SLOTS + index * 8
}

const SLOT_TEMPERATURE: usize = slot(0);
const SLOT_POWER_DRAW: usize = slot(1);
const SLOT_POWER_LIMIT: usize = slot(2);
const SLOT_POWER_TENTHS: usize = slot(3);
const SLOT_FAN_RPM: usize = slot(4);
const SLOT_FAN_DUTY: usize = slot(5);
const SLOT_GRAPHICS_CLOCK: usize = slot(6);
const SLOT_MEMORY_CLOCK: usize = slot(7);
const SLOT_MAX_MEMORY_FREQ: usize = slot(8);
const SLOT_MAX_MEMORY_FREQ_OC: usize = slot(9);
const SLOT_MEMORY_BANDWIDTH: usize = slot(10);
const SLOT_PCIE_BANDWIDTH: usize = slot(11);
const SLOT_FB_PHYSICAL_KB: usize = slot(12);
const SLOT_FB_HEAP_FREE_KB: usize = slot(13);
const SLOT_GPU_UTIL: usize = slot(14);
const SLOT_MEMORY_UTIL: usize = slot(15);
const SLOT_ENCODE_UTIL: usize = slot(16);
const SLOT_DECODE_UTIL: usize = slot(17);
const SLOT_PCIE_SPEED_CODE: usize = slot(18);
const SLOT_PCIE_WIDTH_LANES: usize = slot(19);
const SLOT_THROTTLE_MASK: usize = slot(20);
const SLOT_EFFECTIVE_POWER_LIMIT: usize = slot(21);
const SLOT_PCIE_GEN: usize = slot(22);
const SLOT_PCIE_BW_GBIT_S: usize = slot(23);
const SLOT_POLICY_GRAPHICS_MAX: usize = slot(24);
const SLOT_POLICY_MEMORY_MAX: usize = slot(25);
const SLOT_POLICY_SM_MAX: usize = slot(26);
const SLOT_POLICY_VIDEO_MAX: usize = slot(27);
const SLOT_POLICY_POWER_MIN: usize = slot(28);
const SLOT_POLICY_POWER_DEFAULT: usize = slot(29);
const SLOT_POLICY_POWER_MAX: usize = slot(30);
const SLOT_POLICY_THERMAL_SLOWDOWN: usize = slot(31);
const SLOT_POLICY_THERMAL_SHUTDOWN: usize = slot(32);
const SLOT_POLICY_THERMAL_ACOUSTIC: usize = slot(33);
const SLOT_POLICY_MAX_PCIE_GEN: usize = slot(34);
const SLOT_ECC_STATE: usize = slot(35);
const SLOT_ECC_STATUS: usize = slot(36);
const SLOT_ECC_VOLATILE_SINGLE: usize = slot(37);
const SLOT_ECC_VOLATILE_DOUBLE: usize = slot(38);
const SLOT_ECC_AGGREGATE_SINGLE: usize = slot(39);
const SLOT_ECC_AGGREGATE_DOUBLE: usize = slot(40);
const SLOT_ECC_RETIREMENT_THRESHOLD: usize = slot(41);
const SLOT_MEM_DEDICATED_CAPACITY: usize = slot(42);
const SLOT_MEM_DEDICATED_BUDGET: usize = slot(43);
const SLOT_MEM_DEDICATED_USED: usize = slot(44);
const SLOT_MEM_SHARED_CAPACITY: usize = slot(45);
const SLOT_MEM_SHARED_BUDGET: usize = slot(46);
const SLOT_MEM_SHARED_USED: usize = slot(47);
const OFF_ENGINE_UTIL: usize = SLOT_MEM_SHARED_USED + 8; // 432
const ENGINE_UTIL_SLOTS: usize = 16;
const RESPONSE_END: usize = OFF_ENGINE_UTIL + ENGINE_UTIL_SLOTS; // 448

const _: () = assert!(RESPONSE_END == GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE);

/// Validity bit indices in the first validity word.
pub mod validity {
    pub const ARCH: u32 = 0;
    pub const TEMPERATURE_DECI_C: u32 = 1;
    pub const POWER_DRAW_MW: u32 = 2;
    pub const POWER_LIMIT_MW: u32 = 3;
    pub const POWER_TENTHS_PERCENT: u32 = 4;
    pub const FAN_RPM: u32 = 5;
    pub const FAN_DUTY_PERCENT: u32 = 6;
    pub const GRAPHICS_CLOCK_KHZ: u32 = 7;
    pub const MEMORY_CLOCK_KHZ: u32 = 8;
    pub const MAX_MEMORY_FREQUENCY_HZ: u32 = 9;
    pub const MAX_MEMORY_FREQUENCY_OC_HZ: u32 = 10;
    pub const MEMORY_BANDWIDTH_BYTES: u32 = 11;
    pub const PCIE_BANDWIDTH_BYTES: u32 = 12;
    pub const FB_PHYSICAL_KB: u32 = 13;
    pub const FB_HEAP_FREE_KB: u32 = 14;
    pub const GPU_UTIL_PERCENT: u32 = 15;
    pub const MEMORY_UTIL_PERCENT: u32 = 16;
    pub const ENCODE_UTIL_PERCENT: u32 = 17;
    pub const DECODE_UTIL_PERCENT: u32 = 18;
    pub const PCIE_LINK_SPEED_CODE: u32 = 19;
    pub const PCIE_LINK_WIDTH_LANES: u32 = 20;
    pub const MEMORY_DEDICATED: u32 = 21;
    pub const MEMORY_SHARED: u32 = 22;
    pub const THROTTLE_MASK: u32 = 23;
    pub const EFFECTIVE_POWER_LIMIT_MW: u32 = 24;
    pub const PCIE_GEN: u32 = 25;
    pub const PCIE_BANDWIDTH_GBIT_S: u32 = 26;
    pub const POLICY_GRAPHICS_MAX_KHZ: u32 = 27;
    pub const POLICY_MEMORY_MAX_KHZ: u32 = 28;
    pub const POLICY_SM_MAX_KHZ: u32 = 29;
    pub const POLICY_VIDEO_MAX_KHZ: u32 = 30;
    pub const POLICY_POWER_MIN_MW: u32 = 31;
    pub const POLICY_POWER_DEFAULT_MW: u32 = 32;
    pub const POLICY_POWER_MAX_MW: u32 = 33;
    pub const POLICY_THERMAL_SLOWDOWN_DECI_C: u32 = 34;
    pub const POLICY_THERMAL_SHUTDOWN_DECI_C: u32 = 35;
    pub const POLICY_THERMAL_ACOUSTIC_DECI_C: u32 = 36;
    pub const POLICY_MAX_PCIE_GEN: u32 = 37;
    pub const ECC_COUNTERS: u32 = 38;
    pub const ECC_RETIREMENT_THRESHOLD: u32 = 39;
    /// Engine utilization bits start at word 1 bit 0.
    pub const ENGINE_UTIL_BASE: u32 = 0;
}

const VALIDITY0_MASK: u64 = (1u64 << 40) - 1;
const VALIDITY1_MASK: u64 = (1u64 << ENGINE_UTIL_SLOTS) - 1;
const IDENTITY_FLAG_MISSING: u32 = 1;
const IDENTITY_FLAGS_MASK: u32 = IDENTITY_FLAG_MISSING;

fn bit_mask(bit: u32) -> u64 {
    1u64 << bit
}

/// Policy-sourced maxima/trips, kept in dedicated labelled slots so a
/// client can never mistake a policy ceiling for a live clock reading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PolicyLimits {
    pub graphics_max_khz: Option<u32>,
    pub memory_max_khz: Option<u32>,
    pub sm_max_khz: Option<u32>,
    pub video_max_khz: Option<u32>,
    pub power_min_mw: Option<u32>,
    pub power_default_mw: Option<u32>,
    pub power_max_mw: Option<u32>,
    pub thermal_slowdown_deci_c: Option<u32>,
    pub thermal_shutdown_deci_c: Option<u32>,
    pub thermal_acoustic_deci_c: Option<u32>,
    pub max_pcie_gen: Option<PcieGen>,
}

const fn nonzero(value: u32) -> Option<u32> {
    if value == 0 {
        None
    } else {
        Some(value)
    }
}

impl PolicyLimits {
    /// Extract policy labels from the generation policy row. A zeroed row
    /// (Rubin, `!power.present()`) yields all `None`: the shared thermal
    /// defaults on that row are not a validated policy for the arch.
    pub const fn from_policy(policy: &NvmlPolicy) -> Self {
        if !policy.power.present() {
            return Self {
                graphics_max_khz: None,
                memory_max_khz: None,
                sm_max_khz: None,
                video_max_khz: None,
                power_min_mw: None,
                power_default_mw: None,
                power_max_mw: None,
                thermal_slowdown_deci_c: None,
                thermal_shutdown_deci_c: None,
                thermal_acoustic_deci_c: None,
                max_pcie_gen: None,
            };
        }
        Self {
            graphics_max_khz: nonzero(policy.clocks.graphics_max_khz),
            memory_max_khz: nonzero(policy.clocks.memory_max_khz),
            sm_max_khz: nonzero(policy.clocks.sm_max_khz),
            video_max_khz: nonzero(policy.clocks.video_max_khz),
            power_min_mw: nonzero(policy.power.min_mw),
            power_default_mw: nonzero(policy.power.default_mw),
            power_max_mw: nonzero(policy.power.max_mw),
            thermal_slowdown_deci_c: nonzero(policy.thermal.slowdown_deci_c),
            thermal_shutdown_deci_c: nonzero(policy.thermal.shutdown_deci_c),
            thermal_acoustic_deci_c: match policy.thermal.acoustic_deci_c {
                Some(value) if value != 0 => Some(value),
                _ => None,
            },
            max_pcie_gen: policy.max_pcie_gen,
        }
    }
}

/// Logical snapshot record carried by the codec. Every optional field keeps
/// its `Option` distinction; `None` becomes validity=0 with a zero slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TelemetrySnapshotPayload {
    /// Decoded architecture; `None` when identity was unavailable.
    pub arch: Option<ArchFamily>,
    /// True when the adapter identity was absent and the arch is a fallback
    /// flag, never a claimed probed identity.
    pub identity_missing: bool,
    pub snapshot: GpuTelemetrySnapshot,
    /// Derived throttle mask from `evaluate_throttle`; `None` when policy is
    /// unavailable so a zero cannot be mistaken for "no known reason".
    pub throttle_mask: Option<u64>,
    /// Effective power limit only when backed by a validated source; the
    /// builder does not promote a policy default into this field.
    pub effective_power_limit_mw: Option<u32>,
    pub pcie_gen: Option<PcieGen>,
    pub pcie_bandwidth_gbit_s: Option<u32>,
    pub policy: PolicyLimits,
    pub ecc: EccReport,
}

impl Default for TelemetrySnapshotPayload {
    fn default() -> Self {
        Self {
            arch: None,
            identity_missing: false,
            snapshot: GpuTelemetrySnapshot::default(),
            throttle_mask: None,
            effective_power_limit_mw: None,
            pcie_gen: None,
            pcie_bandwidth_gbit_s: None,
            policy: PolicyLimits::default(),
            ecc: EccReport::unavailable(),
        }
    }
}

impl TelemetrySnapshotPayload {
    /// Pure composition helper from a snapshot + policy + ECC report.
    ///
    /// - Live sensor fields come only from `snapshot` (never policy).
    /// - Policy fields go through `PolicyLimits::from_policy` (zero row →
    ///   all absent).
    /// - `effective_power_limit_mw` is only `snapshot.power_limit_mw`
    ///   (never the generation policy default).
    /// - `throttle_mask` is evaluated only when the policy row is present,
    ///   and only thermal/power inputs are fed; hardware-slowdown/idle live
    ///   sources are currently unknown, so those bits are not claimed.
    pub fn from_snapshot(
        arch: Option<ArchFamily>,
        identity_missing: bool,
        snapshot: GpuTelemetrySnapshot,
        policy: &NvmlPolicy,
        ecc: EccReport,
    ) -> Self {
        let policy_limits = PolicyLimits::from_policy(policy);
        let throttle_mask = if policy.power.present() {
            Some(evaluate_throttle(
                policy.thermal,
                ThrottleInputs {
                    temperature_deci_c: snapshot.temperature_deci_c,
                    power_draw_mw: snapshot.power_draw_mw,
                    power_limit_mw: snapshot.power_limit_mw,
                    hw_slowdown: false,
                    idle: false,
                },
            ))
        } else {
            None
        };
        let pcie_gen = snapshot
            .pcie_link_speed_code
            .and_then(PcieGen::from_speed_code);
        let pcie_bandwidth_gbit_s = match (pcie_gen, snapshot.pcie_link_width_lanes) {
            (Some(generation), Some(lanes)) => Some(generation.bandwidth_gbit_s(lanes)),
            _ => None,
        };
        Self {
            arch,
            identity_missing,
            snapshot,
            throttle_mask,
            effective_power_limit_mw: snapshot.power_limit_mw,
            pcie_gen,
            pcie_bandwidth_gbit_s,
            policy: policy_limits,
            ecc,
        }
    }
}

/// Validated request fields. No pointers or caller addresses are ever parsed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SnapshotRequest {
    pub version: u32,
    pub subtype: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotRequestError {
    TooShort,
    BadMagic,
    UnsupportedVersion { received: u32 },
    UnsupportedSubtype { received: u32 },
}

impl SnapshotRequestError {
    /// Inner NVWN envelope status (the existing native escape header uses
    /// NV status words): `INVALID_ARGUMENT` for a malformed/undersized
    /// request maps to `NtStatus::INVALID_PARAMETER` at the DDI boundary.
    pub const fn status(self) -> NvStatus {
        match self {
            Self::TooShort | Self::BadMagic => NvStatus::INVALID_ARGUMENT,
            Self::UnsupportedVersion { .. } | Self::UnsupportedSubtype { .. } => {
                NvStatus::NOT_SUPPORTED
            }
        }
    }

    /// DDI-facing mapping: undersized/malformed → `STATUS_INVALID_PARAMETER`,
    /// wrong version/subtype → `STATUS_NOT_SUPPORTED`.
    pub const fn nt_status(self) -> NtStatus {
        NtStatus::from_nv_status(self.status())
    }

    /// Wrong-version refusals echo the supported version in the response
    /// header. Other requests carry it too; this helper states the spec
    /// requirement explicitly.
    pub const fn echoes_supported_version(self) -> Option<u32> {
        match self {
            Self::UnsupportedVersion { .. } => Some(GET_TELEMETRY_SNAPSHOT_VERSION),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotCodecError {
    OutputTooSmall,
    Truncated,
    InvalidMagic,
    UnsupportedVersion { received: u32 },
    InvalidSubtype { received: u32 },
    InvalidHeaderFlags,
    InvalidStatus,
    InvalidPayloadLength,
    InvalidFlags,
    ReservedValidityBits,
    AbsentFieldNonZero,
    InvalidValue,
    InvalidEcc,
}

impl SnapshotCodecError {
    pub const fn status(self) -> NvStatus {
        match self {
            Self::UnsupportedVersion { .. } => NvStatus::NOT_SUPPORTED,
            _ => NvStatus::INVALID_ARGUMENT,
        }
    }

    pub const fn nt_status(self) -> NtStatus {
        NtStatus::from_nv_status(self.status())
    }
}

// The fixed 448-byte success payload is carried inline so the codec stays
// `Copy` and allocation-free; the refusal variant is tiny by comparison.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodedSnapshotResponse {
    Snapshot(TelemetrySnapshotPayload),
    Refused {
        status: NvStatus,
        supported_version: u32,
    },
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, SnapshotCodecError> {
    let end = offset.checked_add(4).ok_or(SnapshotCodecError::Truncated)?;
    let slice = bytes
        .get(offset..end)
        .ok_or(SnapshotCodecError::Truncated)?;
    let raw: [u8; 4] = slice
        .try_into()
        .map_err(|_| SnapshotCodecError::Truncated)?;
    Ok(u32::from_le_bytes(raw))
}

fn read_u64(bytes: &[u8], offset: usize) -> Result<u64, SnapshotCodecError> {
    let end = offset.checked_add(8).ok_or(SnapshotCodecError::Truncated)?;
    let slice = bytes
        .get(offset..end)
        .ok_or(SnapshotCodecError::Truncated)?;
    let raw: [u8; 8] = slice
        .try_into()
        .map_err(|_| SnapshotCodecError::Truncated)?;
    Ok(u64::from_le_bytes(raw))
}

fn write_u32(bytes: &mut [u8], offset: usize, value: u32) -> Result<(), SnapshotCodecError> {
    let end = offset.checked_add(4).ok_or(SnapshotCodecError::Truncated)?;
    let slice = bytes
        .get_mut(offset..end)
        .ok_or(SnapshotCodecError::OutputTooSmall)?;
    slice.copy_from_slice(&value.to_le_bytes());
    Ok(())
}

fn write_u64(bytes: &mut [u8], offset: usize, value: u64) -> Result<(), SnapshotCodecError> {
    let end = offset.checked_add(8).ok_or(SnapshotCodecError::Truncated)?;
    let slice = bytes
        .get_mut(offset..end)
        .ok_or(SnapshotCodecError::OutputTooSmall)?;
    slice.copy_from_slice(&value.to_le_bytes());
    Ok(())
}

const fn arch_to_code(arch: ArchFamily) -> u32 {
    match arch {
        ArchFamily::Maxwell1 => 0,
        ArchFamily::Maxwell2 => 1,
        ArchFamily::Pascal => 2,
        ArchFamily::Volta => 3,
        ArchFamily::Turing => 4,
        ArchFamily::Ampere => 5,
        ArchFamily::Hopper => 6,
        ArchFamily::Ada => 7,
        ArchFamily::Blackwell1 => 8,
        ArchFamily::Blackwell2 => 9,
        ArchFamily::Rubin => 10,
    }
}

const fn arch_from_code(code: u32) -> Option<ArchFamily> {
    match code {
        0 => Some(ArchFamily::Maxwell1),
        1 => Some(ArchFamily::Maxwell2),
        2 => Some(ArchFamily::Pascal),
        3 => Some(ArchFamily::Volta),
        4 => Some(ArchFamily::Turing),
        5 => Some(ArchFamily::Ampere),
        6 => Some(ArchFamily::Hopper),
        7 => Some(ArchFamily::Ada),
        8 => Some(ArchFamily::Blackwell1),
        9 => Some(ArchFamily::Blackwell2),
        10 => Some(ArchFamily::Rubin),
        _ => None,
    }
}

const fn pcie_gen_to_code(generation: PcieGen) -> u32 {
    match generation {
        PcieGen::Gen1 => 1,
        PcieGen::Gen2 => 2,
        PcieGen::Gen3 => 3,
        PcieGen::Gen4 => 4,
        PcieGen::Gen5 => 5,
    }
}

const fn pcie_gen_from_code(code: u32) -> Option<PcieGen> {
    match code {
        1 => Some(PcieGen::Gen1),
        2 => Some(PcieGen::Gen2),
        3 => Some(PcieGen::Gen3),
        4 => Some(PcieGen::Gen4),
        5 => Some(PcieGen::Gen5),
        _ => None,
    }
}

const fn ecc_status_to_code(status: EccStatus) -> u32 {
    match status {
        EccStatus::Healthy => 0,
        EccStatus::Degraded => 1,
        EccStatus::RetirementThresholdExceeded => 2,
    }
}

const fn ecc_status_from_code(code: u32) -> Option<EccStatus> {
    match code {
        0 => Some(EccStatus::Healthy),
        1 => Some(EccStatus::Degraded),
        2 => Some(EccStatus::RetirementThresholdExceeded),
        _ => None,
    }
}

/// Encode the fixed 12-byte request (`magic`, `version`, `subtype`).
pub fn encode_snapshot_request(out: &mut [u8]) -> Result<usize, SnapshotCodecError> {
    if out.len() < GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE {
        return Err(SnapshotCodecError::OutputTooSmall);
    }
    let dst = out
        .get_mut(..GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE)
        .ok_or(SnapshotCodecError::OutputTooSmall)?;
    dst.fill(0);
    write_u32(dst, 0, NVWIN_ESCAPE_MAGIC)?;
    write_u32(dst, 4, GET_TELEMETRY_SNAPSHOT_VERSION)?;
    write_u32(dst, 8, GET_TELEMETRY_SNAPSHOT_SUBTYPE)?;
    Ok(GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE)
}

/// Parse/validate a `GET_TELEMETRY_SNAPSHOT` request prefix. Extra trailing
/// bytes are ignored because the request carries no length/pointer fields.
pub fn parse_snapshot_request(bytes: &[u8]) -> Result<SnapshotRequest, SnapshotRequestError> {
    if bytes.len() < GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE {
        return Err(SnapshotRequestError::TooShort);
    }
    let magic = read_u32(bytes, 0).map_err(|_| SnapshotRequestError::TooShort)?;
    if magic != NVWIN_ESCAPE_MAGIC {
        return Err(SnapshotRequestError::BadMagic);
    }
    let version = read_u32(bytes, 4).map_err(|_| SnapshotRequestError::TooShort)?;
    if version != GET_TELEMETRY_SNAPSHOT_VERSION {
        return Err(SnapshotRequestError::UnsupportedVersion { received: version });
    }
    let subtype = read_u32(bytes, 8).map_err(|_| SnapshotRequestError::TooShort)?;
    if subtype != GET_TELEMETRY_SNAPSHOT_SUBTYPE {
        return Err(SnapshotRequestError::UnsupportedSubtype { received: subtype });
    }
    Ok(SnapshotRequest { version, subtype })
}

/// Encode a fail-closed refusal header. Always echoes the supported version
/// (the wrong-version rule) and writes `payload_len = 0`; leaves bytes past
/// the 24-byte header untouched.
pub fn encode_snapshot_refusal(
    error: SnapshotRequestError,
    out: &mut [u8],
) -> Result<usize, SnapshotCodecError> {
    if out.len() < GET_TELEMETRY_SNAPSHOT_HEADER_SIZE {
        return Err(SnapshotCodecError::OutputTooSmall);
    }
    let dst = out
        .get_mut(..GET_TELEMETRY_SNAPSHOT_HEADER_SIZE)
        .ok_or(SnapshotCodecError::OutputTooSmall)?;
    dst.fill(0);
    write_u32(dst, OFF_MAGIC, NVWIN_ESCAPE_MAGIC)?;
    write_u32(dst, OFF_VERSION, GET_TELEMETRY_SNAPSHOT_VERSION)?;
    write_u32(dst, OFF_SUBTYPE, GET_TELEMETRY_SNAPSHOT_SUBTYPE)?;
    write_u32(dst, OFF_STATUS, error.status().0)?;
    write_u32(dst, OFF_PAYLOAD_LEN, 0)?;
    write_u32(dst, OFF_HEADER_FLAGS, 0)?;
    Ok(GET_TELEMETRY_SNAPSHOT_HEADER_SIZE)
}

fn validate_payload_for_encode(
    payload: &TelemetrySnapshotPayload,
) -> Result<(), SnapshotCodecError> {
    let snapshot = &payload.snapshot;
    for percent in snapshot.engine_util_percent.iter().flatten() {
        if *percent > 100 {
            return Err(SnapshotCodecError::InvalidValue);
        }
    }
    match payload.ecc {
        EccReport::Reported(reported) => {
            if let Some(threshold) = reported.retirement_threshold() {
                if threshold == 0 {
                    return Err(SnapshotCodecError::InvalidEcc);
                }
            }
        }
        EccReport::Unsupported | EccReport::Unavailable => {}
    }
    Ok(())
}

fn set_opt_u32(
    valid: &mut (u64, u64),
    bit: u32,
    value: Option<u32>,
    bytes: &mut [u8],
    offset: usize,
) -> Result<(), SnapshotCodecError> {
    if let Some(value) = value {
        valid.0 |= bit_mask(bit);
        write_u64(bytes, offset, u64::from(value))?;
    }
    Ok(())
}

fn set_opt_u64(
    valid: &mut (u64, u64),
    bit: u32,
    value: Option<u64>,
    bytes: &mut [u8],
    offset: usize,
) -> Result<(), SnapshotCodecError> {
    if let Some(value) = value {
        valid.0 |= bit_mask(bit);
        write_u64(bytes, offset, value)?;
    }
    Ok(())
}

/// Encode a fixed success response. Undersized output fails without touching
/// the caller buffer.
pub fn encode_snapshot_response(
    payload: &TelemetrySnapshotPayload,
    out: &mut [u8],
) -> Result<usize, SnapshotCodecError> {
    if out.len() < GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE {
        return Err(SnapshotCodecError::OutputTooSmall);
    }
    validate_payload_for_encode(payload)?;

    let dst = out
        .get_mut(..GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE)
        .ok_or(SnapshotCodecError::OutputTooSmall)?;
    dst.fill(0);

    write_u32(dst, OFF_MAGIC, NVWIN_ESCAPE_MAGIC)?;
    write_u32(dst, OFF_VERSION, GET_TELEMETRY_SNAPSHOT_VERSION)?;
    write_u32(dst, OFF_SUBTYPE, GET_TELEMETRY_SNAPSHOT_SUBTYPE)?;
    write_u32(dst, OFF_STATUS, NvStatus::OK.0)?;
    write_u32(
        dst,
        OFF_PAYLOAD_LEN,
        GET_TELEMETRY_SNAPSHOT_PAYLOAD_SIZE as u32,
    )?;
    write_u32(dst, OFF_HEADER_FLAGS, 0)?;

    let identity_flags = if payload.identity_missing {
        IDENTITY_FLAG_MISSING
    } else {
        0
    };
    write_u32(dst, OFF_IDENTITY_FLAGS, identity_flags)?;
    if let Some(arch) = payload.arch {
        write_u32(dst, OFF_ARCH, arch_to_code(arch))?;
    }

    let mut valid = (0u64, 0u64);
    if let Some(arch) = payload.arch {
        let _ = arch;
        valid.0 |= bit_mask(validity::ARCH);
    }

    let snapshot = &payload.snapshot;
    set_opt_u32(
        &mut valid,
        validity::TEMPERATURE_DECI_C,
        snapshot.temperature_deci_c,
        dst,
        SLOT_TEMPERATURE,
    )?;
    set_opt_u32(
        &mut valid,
        validity::POWER_DRAW_MW,
        snapshot.power_draw_mw,
        dst,
        SLOT_POWER_DRAW,
    )?;
    set_opt_u32(
        &mut valid,
        validity::POWER_LIMIT_MW,
        snapshot.power_limit_mw,
        dst,
        SLOT_POWER_LIMIT,
    )?;
    set_opt_u32(
        &mut valid,
        validity::POWER_TENTHS_PERCENT,
        snapshot.power_tenths_percent,
        dst,
        SLOT_POWER_TENTHS,
    )?;
    set_opt_u32(
        &mut valid,
        validity::FAN_RPM,
        snapshot.fan_rpm,
        dst,
        SLOT_FAN_RPM,
    )?;
    set_opt_u32(
        &mut valid,
        validity::FAN_DUTY_PERCENT,
        snapshot.fan_duty_percent,
        dst,
        SLOT_FAN_DUTY,
    )?;
    set_opt_u32(
        &mut valid,
        validity::GRAPHICS_CLOCK_KHZ,
        snapshot.graphics_clock_khz,
        dst,
        SLOT_GRAPHICS_CLOCK,
    )?;
    set_opt_u32(
        &mut valid,
        validity::MEMORY_CLOCK_KHZ,
        snapshot.memory_clock_khz,
        dst,
        SLOT_MEMORY_CLOCK,
    )?;
    set_opt_u64(
        &mut valid,
        validity::MAX_MEMORY_FREQUENCY_HZ,
        snapshot.max_memory_frequency_hz,
        dst,
        SLOT_MAX_MEMORY_FREQ,
    )?;
    set_opt_u64(
        &mut valid,
        validity::MAX_MEMORY_FREQUENCY_OC_HZ,
        snapshot.max_memory_frequency_oc_hz,
        dst,
        SLOT_MAX_MEMORY_FREQ_OC,
    )?;
    set_opt_u64(
        &mut valid,
        validity::MEMORY_BANDWIDTH_BYTES,
        snapshot.memory_bandwidth_bytes,
        dst,
        SLOT_MEMORY_BANDWIDTH,
    )?;
    set_opt_u64(
        &mut valid,
        validity::PCIE_BANDWIDTH_BYTES,
        snapshot.pcie_bandwidth_bytes,
        dst,
        SLOT_PCIE_BANDWIDTH,
    )?;
    set_opt_u32(
        &mut valid,
        validity::FB_PHYSICAL_KB,
        snapshot.fb_physical_kb,
        dst,
        SLOT_FB_PHYSICAL_KB,
    )?;
    set_opt_u32(
        &mut valid,
        validity::FB_HEAP_FREE_KB,
        snapshot.fb_heap_free_kb,
        dst,
        SLOT_FB_HEAP_FREE_KB,
    )?;
    set_opt_u32(
        &mut valid,
        validity::GPU_UTIL_PERCENT,
        snapshot.gpu_util_percent,
        dst,
        SLOT_GPU_UTIL,
    )?;
    set_opt_u32(
        &mut valid,
        validity::MEMORY_UTIL_PERCENT,
        snapshot.memory_util_percent,
        dst,
        SLOT_MEMORY_UTIL,
    )?;
    set_opt_u32(
        &mut valid,
        validity::ENCODE_UTIL_PERCENT,
        snapshot.encode_util_percent,
        dst,
        SLOT_ENCODE_UTIL,
    )?;
    set_opt_u32(
        &mut valid,
        validity::DECODE_UTIL_PERCENT,
        snapshot.decode_util_percent,
        dst,
        SLOT_DECODE_UTIL,
    )?;
    set_opt_u32(
        &mut valid,
        validity::PCIE_LINK_SPEED_CODE,
        snapshot.pcie_link_speed_code.map(u32::from),
        dst,
        SLOT_PCIE_SPEED_CODE,
    )?;
    set_opt_u32(
        &mut valid,
        validity::PCIE_LINK_WIDTH_LANES,
        snapshot.pcie_link_width_lanes.map(u32::from),
        dst,
        SLOT_PCIE_WIDTH_LANES,
    )?;
    set_opt_u64(
        &mut valid,
        validity::THROTTLE_MASK,
        payload.throttle_mask,
        dst,
        SLOT_THROTTLE_MASK,
    )?;
    set_opt_u32(
        &mut valid,
        validity::EFFECTIVE_POWER_LIMIT_MW,
        payload.effective_power_limit_mw,
        dst,
        SLOT_EFFECTIVE_POWER_LIMIT,
    )?;
    if let Some(generation) = payload.pcie_gen {
        valid.0 |= bit_mask(validity::PCIE_GEN);
        write_u64(dst, SLOT_PCIE_GEN, u64::from(pcie_gen_to_code(generation)))?;
    }
    set_opt_u32(
        &mut valid,
        validity::PCIE_BANDWIDTH_GBIT_S,
        payload.pcie_bandwidth_gbit_s,
        dst,
        SLOT_PCIE_BW_GBIT_S,
    )?;

    if let Some(memory) = snapshot.memory {
        if let Some(dedicated) = memory.dedicated {
            valid.0 |= bit_mask(validity::MEMORY_DEDICATED);
            write_u64(dst, SLOT_MEM_DEDICATED_CAPACITY, dedicated.capacity_bytes)?;
            write_u64(dst, SLOT_MEM_DEDICATED_BUDGET, dedicated.budget_bytes)?;
            write_u64(dst, SLOT_MEM_DEDICATED_USED, dedicated.used_bytes)?;
        }
        if let Some(shared) = memory.shared {
            valid.0 |= bit_mask(validity::MEMORY_SHARED);
            write_u64(dst, SLOT_MEM_SHARED_CAPACITY, shared.capacity_bytes)?;
            write_u64(dst, SLOT_MEM_SHARED_BUDGET, shared.budget_bytes)?;
            write_u64(dst, SLOT_MEM_SHARED_USED, shared.used_bytes)?;
        }
    }

    let policy = &payload.policy;
    set_opt_u32(
        &mut valid,
        validity::POLICY_GRAPHICS_MAX_KHZ,
        policy.graphics_max_khz,
        dst,
        SLOT_POLICY_GRAPHICS_MAX,
    )?;
    set_opt_u32(
        &mut valid,
        validity::POLICY_MEMORY_MAX_KHZ,
        policy.memory_max_khz,
        dst,
        SLOT_POLICY_MEMORY_MAX,
    )?;
    set_opt_u32(
        &mut valid,
        validity::POLICY_SM_MAX_KHZ,
        policy.sm_max_khz,
        dst,
        SLOT_POLICY_SM_MAX,
    )?;
    set_opt_u32(
        &mut valid,
        validity::POLICY_VIDEO_MAX_KHZ,
        policy.video_max_khz,
        dst,
        SLOT_POLICY_VIDEO_MAX,
    )?;
    set_opt_u32(
        &mut valid,
        validity::POLICY_POWER_MIN_MW,
        policy.power_min_mw,
        dst,
        SLOT_POLICY_POWER_MIN,
    )?;
    set_opt_u32(
        &mut valid,
        validity::POLICY_POWER_DEFAULT_MW,
        policy.power_default_mw,
        dst,
        SLOT_POLICY_POWER_DEFAULT,
    )?;
    set_opt_u32(
        &mut valid,
        validity::POLICY_POWER_MAX_MW,
        policy.power_max_mw,
        dst,
        SLOT_POLICY_POWER_MAX,
    )?;
    set_opt_u32(
        &mut valid,
        validity::POLICY_THERMAL_SLOWDOWN_DECI_C,
        policy.thermal_slowdown_deci_c,
        dst,
        SLOT_POLICY_THERMAL_SLOWDOWN,
    )?;
    set_opt_u32(
        &mut valid,
        validity::POLICY_THERMAL_SHUTDOWN_DECI_C,
        policy.thermal_shutdown_deci_c,
        dst,
        SLOT_POLICY_THERMAL_SHUTDOWN,
    )?;
    set_opt_u32(
        &mut valid,
        validity::POLICY_THERMAL_ACOUSTIC_DECI_C,
        policy.thermal_acoustic_deci_c,
        dst,
        SLOT_POLICY_THERMAL_ACOUSTIC,
    )?;
    if let Some(generation) = policy.max_pcie_gen {
        valid.0 |= bit_mask(validity::POLICY_MAX_PCIE_GEN);
        write_u64(
            dst,
            SLOT_POLICY_MAX_PCIE_GEN,
            u64::from(pcie_gen_to_code(generation)),
        )?;
    }

    // ECC tri-state: state is always encoded (0 unsupported, 1 unavailable,
    // 2 reported); reported fields carry their own validity bits.
    match payload.ecc {
        EccReport::Unsupported => {
            write_u64(dst, SLOT_ECC_STATE, 0)?;
        }
        EccReport::Unavailable => {
            write_u64(dst, SLOT_ECC_STATE, 1)?;
        }
        EccReport::Reported(reported) => {
            valid.0 |= bit_mask(validity::ECC_COUNTERS);
            write_u64(dst, SLOT_ECC_STATE, 2)?;
            write_u64(
                dst,
                SLOT_ECC_STATUS,
                u64::from(ecc_status_to_code(reported.status())),
            )?;
            let counters = reported.counters();
            write_u64(dst, SLOT_ECC_VOLATILE_SINGLE, counters.volatile_single_bit)?;
            write_u64(dst, SLOT_ECC_VOLATILE_DOUBLE, counters.volatile_double_bit)?;
            write_u64(
                dst,
                SLOT_ECC_AGGREGATE_SINGLE,
                counters.aggregate_single_bit,
            )?;
            write_u64(
                dst,
                SLOT_ECC_AGGREGATE_DOUBLE,
                counters.aggregate_double_bit,
            )?;
            if let Some(threshold) = reported.retirement_threshold() {
                if threshold == 0 {
                    return Err(SnapshotCodecError::InvalidEcc);
                }
                valid.0 |= bit_mask(validity::ECC_RETIREMENT_THRESHOLD);
                write_u64(dst, SLOT_ECC_RETIREMENT_THRESHOLD, u64::from(threshold))?;
            }
        }
    }

    // Per-node engine utilization: value byte + validity bit per node.
    for (node, slot_value) in snapshot.engine_util_percent.iter().enumerate() {
        if let Some(percent) = slot_value {
            valid.1 |= bit_mask(validity::ENGINE_UTIL_BASE + node as u32);
            let offset = OFF_ENGINE_UTIL + node;
            let dst_byte = dst
                .get_mut(offset)
                .ok_or(SnapshotCodecError::OutputTooSmall)?;
            *dst_byte = *percent;
        }
    }

    write_u64(dst, OFF_VALIDITY0, valid.0)?;
    write_u64(dst, OFF_VALIDITY1, valid.1)?;
    Ok(GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE)
}

fn get_opt_u32(
    bytes: &[u8],
    valid: (u64, u64),
    bit: u32,
    offset: usize,
) -> Result<Option<u32>, SnapshotCodecError> {
    let raw = read_u64(bytes, offset)?;
    if (valid.0 & bit_mask(bit)) == 0 {
        if raw != 0 {
            return Err(SnapshotCodecError::AbsentFieldNonZero);
        }
        return Ok(None);
    }
    let value = u32::try_from(raw).map_err(|_| SnapshotCodecError::InvalidValue)?;
    Ok(Some(value))
}

fn get_opt_u64(
    bytes: &[u8],
    valid: (u64, u64),
    bit: u32,
    offset: usize,
) -> Result<Option<u64>, SnapshotCodecError> {
    let raw = read_u64(bytes, offset)?;
    if (valid.0 & bit_mask(bit)) == 0 {
        if raw != 0 {
            return Err(SnapshotCodecError::AbsentFieldNonZero);
        }
        return Ok(None);
    }
    Ok(Some(raw))
}

fn decode_payload(bytes: &[u8]) -> Result<TelemetrySnapshotPayload, SnapshotCodecError> {
    let identity_flags = read_u32(bytes, OFF_IDENTITY_FLAGS)?;
    if (identity_flags & !IDENTITY_FLAGS_MASK) != 0 {
        return Err(SnapshotCodecError::InvalidFlags);
    }
    let identity_missing = (identity_flags & IDENTITY_FLAG_MISSING) != 0;
    let arch_code = read_u32(bytes, OFF_ARCH)?;
    let valid0 = read_u64(bytes, OFF_VALIDITY0)?;
    let valid1 = read_u64(bytes, OFF_VALIDITY1)?;
    if (valid0 & !VALIDITY0_MASK) != 0 || (valid1 & !VALIDITY1_MASK) != 0 {
        return Err(SnapshotCodecError::ReservedValidityBits);
    }
    let valid = (valid0, valid1);

    let arch = if (valid0 & bit_mask(validity::ARCH)) == 0 {
        if arch_code != 0 {
            return Err(SnapshotCodecError::AbsentFieldNonZero);
        }
        None
    } else {
        Some(arch_from_code(arch_code).ok_or(SnapshotCodecError::InvalidValue)?)
    };

    let temperature_deci_c =
        get_opt_u32(bytes, valid, validity::TEMPERATURE_DECI_C, SLOT_TEMPERATURE)?;
    let power_draw_mw = get_opt_u32(bytes, valid, validity::POWER_DRAW_MW, SLOT_POWER_DRAW)?;
    let power_limit_mw = get_opt_u32(bytes, valid, validity::POWER_LIMIT_MW, SLOT_POWER_LIMIT)?;
    let power_tenths_percent = get_opt_u32(
        bytes,
        valid,
        validity::POWER_TENTHS_PERCENT,
        SLOT_POWER_TENTHS,
    )?;
    let fan_rpm = get_opt_u32(bytes, valid, validity::FAN_RPM, SLOT_FAN_RPM)?;
    let fan_duty_percent = get_opt_u32(bytes, valid, validity::FAN_DUTY_PERCENT, SLOT_FAN_DUTY)?;
    let graphics_clock_khz = get_opt_u32(
        bytes,
        valid,
        validity::GRAPHICS_CLOCK_KHZ,
        SLOT_GRAPHICS_CLOCK,
    )?;
    let memory_clock_khz =
        get_opt_u32(bytes, valid, validity::MEMORY_CLOCK_KHZ, SLOT_MEMORY_CLOCK)?;
    let max_memory_frequency_hz = get_opt_u64(
        bytes,
        valid,
        validity::MAX_MEMORY_FREQUENCY_HZ,
        SLOT_MAX_MEMORY_FREQ,
    )?;
    let max_memory_frequency_oc_hz = get_opt_u64(
        bytes,
        valid,
        validity::MAX_MEMORY_FREQUENCY_OC_HZ,
        SLOT_MAX_MEMORY_FREQ_OC,
    )?;
    let memory_bandwidth_bytes = get_opt_u64(
        bytes,
        valid,
        validity::MEMORY_BANDWIDTH_BYTES,
        SLOT_MEMORY_BANDWIDTH,
    )?;
    let pcie_bandwidth_bytes = get_opt_u64(
        bytes,
        valid,
        validity::PCIE_BANDWIDTH_BYTES,
        SLOT_PCIE_BANDWIDTH,
    )?;
    let fb_physical_kb = get_opt_u32(bytes, valid, validity::FB_PHYSICAL_KB, SLOT_FB_PHYSICAL_KB)?;
    let fb_heap_free_kb = get_opt_u32(
        bytes,
        valid,
        validity::FB_HEAP_FREE_KB,
        SLOT_FB_HEAP_FREE_KB,
    )?;
    let gpu_util_percent = get_opt_u32(bytes, valid, validity::GPU_UTIL_PERCENT, SLOT_GPU_UTIL)?;
    let memory_util_percent = get_opt_u32(
        bytes,
        valid,
        validity::MEMORY_UTIL_PERCENT,
        SLOT_MEMORY_UTIL,
    )?;
    let encode_util_percent = get_opt_u32(
        bytes,
        valid,
        validity::ENCODE_UTIL_PERCENT,
        SLOT_ENCODE_UTIL,
    )?;
    let decode_util_percent = get_opt_u32(
        bytes,
        valid,
        validity::DECODE_UTIL_PERCENT,
        SLOT_DECODE_UTIL,
    )?;
    let pcie_link_speed_code = get_opt_u32(
        bytes,
        valid,
        validity::PCIE_LINK_SPEED_CODE,
        SLOT_PCIE_SPEED_CODE,
    )?
    .map(|value| u8::try_from(value).map_err(|_| SnapshotCodecError::InvalidValue))
    .transpose()?;
    let pcie_link_width_lanes = get_opt_u32(
        bytes,
        valid,
        validity::PCIE_LINK_WIDTH_LANES,
        SLOT_PCIE_WIDTH_LANES,
    )?
    .map(|value| u8::try_from(value).map_err(|_| SnapshotCodecError::InvalidValue))
    .transpose()?;

    let throttle_mask = get_opt_u64(bytes, valid, validity::THROTTLE_MASK, SLOT_THROTTLE_MASK)?;
    let effective_power_limit_mw = get_opt_u32(
        bytes,
        valid,
        validity::EFFECTIVE_POWER_LIMIT_MW,
        SLOT_EFFECTIVE_POWER_LIMIT,
    )?;

    let pcie_gen = if (valid0 & bit_mask(validity::PCIE_GEN)) == 0 {
        let raw = read_u64(bytes, SLOT_PCIE_GEN)?;
        if raw != 0 {
            return Err(SnapshotCodecError::AbsentFieldNonZero);
        }
        None
    } else {
        let raw = read_u64(bytes, SLOT_PCIE_GEN)?;
        let code = u32::try_from(raw).map_err(|_| SnapshotCodecError::InvalidValue)?;
        Some(pcie_gen_from_code(code).ok_or(SnapshotCodecError::InvalidValue)?)
    };
    let pcie_bandwidth_gbit_s = get_opt_u32(
        bytes,
        valid,
        validity::PCIE_BANDWIDTH_GBIT_S,
        SLOT_PCIE_BW_GBIT_S,
    )?;

    let dedicated = if (valid0 & bit_mask(validity::MEMORY_DEDICATED)) == 0 {
        for offset in [
            SLOT_MEM_DEDICATED_CAPACITY,
            SLOT_MEM_DEDICATED_BUDGET,
            SLOT_MEM_DEDICATED_USED,
        ] {
            if read_u64(bytes, offset)? != 0 {
                return Err(SnapshotCodecError::AbsentFieldNonZero);
            }
        }
        None
    } else {
        Some(MemoryPoolUsage {
            capacity_bytes: read_u64(bytes, SLOT_MEM_DEDICATED_CAPACITY)?,
            budget_bytes: read_u64(bytes, SLOT_MEM_DEDICATED_BUDGET)?,
            used_bytes: read_u64(bytes, SLOT_MEM_DEDICATED_USED)?,
        })
    };
    let shared = if (valid0 & bit_mask(validity::MEMORY_SHARED)) == 0 {
        for offset in [
            SLOT_MEM_SHARED_CAPACITY,
            SLOT_MEM_SHARED_BUDGET,
            SLOT_MEM_SHARED_USED,
        ] {
            if read_u64(bytes, offset)? != 0 {
                return Err(SnapshotCodecError::AbsentFieldNonZero);
            }
        }
        None
    } else {
        Some(MemoryPoolUsage {
            capacity_bytes: read_u64(bytes, SLOT_MEM_SHARED_CAPACITY)?,
            budget_bytes: read_u64(bytes, SLOT_MEM_SHARED_BUDGET)?,
            used_bytes: read_u64(bytes, SLOT_MEM_SHARED_USED)?,
        })
    };
    let memory = if dedicated.is_some() || shared.is_some() {
        Some(MemoryUsage { dedicated, shared })
    } else {
        None
    };

    let policy = PolicyLimits {
        graphics_max_khz: get_opt_u32(
            bytes,
            valid,
            validity::POLICY_GRAPHICS_MAX_KHZ,
            SLOT_POLICY_GRAPHICS_MAX,
        )?,
        memory_max_khz: get_opt_u32(
            bytes,
            valid,
            validity::POLICY_MEMORY_MAX_KHZ,
            SLOT_POLICY_MEMORY_MAX,
        )?,
        sm_max_khz: get_opt_u32(
            bytes,
            valid,
            validity::POLICY_SM_MAX_KHZ,
            SLOT_POLICY_SM_MAX,
        )?,
        video_max_khz: get_opt_u32(
            bytes,
            valid,
            validity::POLICY_VIDEO_MAX_KHZ,
            SLOT_POLICY_VIDEO_MAX,
        )?,
        power_min_mw: get_opt_u32(
            bytes,
            valid,
            validity::POLICY_POWER_MIN_MW,
            SLOT_POLICY_POWER_MIN,
        )?,
        power_default_mw: get_opt_u32(
            bytes,
            valid,
            validity::POLICY_POWER_DEFAULT_MW,
            SLOT_POLICY_POWER_DEFAULT,
        )?,
        power_max_mw: get_opt_u32(
            bytes,
            valid,
            validity::POLICY_POWER_MAX_MW,
            SLOT_POLICY_POWER_MAX,
        )?,
        thermal_slowdown_deci_c: get_opt_u32(
            bytes,
            valid,
            validity::POLICY_THERMAL_SLOWDOWN_DECI_C,
            SLOT_POLICY_THERMAL_SLOWDOWN,
        )?,
        thermal_shutdown_deci_c: get_opt_u32(
            bytes,
            valid,
            validity::POLICY_THERMAL_SHUTDOWN_DECI_C,
            SLOT_POLICY_THERMAL_SHUTDOWN,
        )?,
        thermal_acoustic_deci_c: get_opt_u32(
            bytes,
            valid,
            validity::POLICY_THERMAL_ACOUSTIC_DECI_C,
            SLOT_POLICY_THERMAL_ACOUSTIC,
        )?,
        max_pcie_gen: if (valid0 & bit_mask(validity::POLICY_MAX_PCIE_GEN)) == 0 {
            let raw = read_u64(bytes, SLOT_POLICY_MAX_PCIE_GEN)?;
            if raw != 0 {
                return Err(SnapshotCodecError::AbsentFieldNonZero);
            }
            None
        } else {
            let raw = read_u64(bytes, SLOT_POLICY_MAX_PCIE_GEN)?;
            let code = u32::try_from(raw).map_err(|_| SnapshotCodecError::InvalidValue)?;
            Some(pcie_gen_from_code(code).ok_or(SnapshotCodecError::InvalidValue)?)
        },
    };

    let ecc_state = read_u64(bytes, SLOT_ECC_STATE)?;
    let ecc_status_raw = read_u64(bytes, SLOT_ECC_STATUS)?;
    let ecc = match ecc_state {
        0 | 1 => {
            if (valid0 & bit_mask(validity::ECC_COUNTERS)) != 0
                || (valid0 & bit_mask(validity::ECC_RETIREMENT_THRESHOLD)) != 0
                || ecc_status_raw != 0
            {
                return Err(SnapshotCodecError::InvalidEcc);
            }
            for offset in [
                SLOT_ECC_VOLATILE_SINGLE,
                SLOT_ECC_VOLATILE_DOUBLE,
                SLOT_ECC_AGGREGATE_SINGLE,
                SLOT_ECC_AGGREGATE_DOUBLE,
                SLOT_ECC_RETIREMENT_THRESHOLD,
            ] {
                if read_u64(bytes, offset)? != 0 {
                    return Err(SnapshotCodecError::InvalidEcc);
                }
            }
            if ecc_state == 0 {
                EccReport::Unsupported
            } else {
                EccReport::Unavailable
            }
        }
        2 => {
            if (valid0 & bit_mask(validity::ECC_COUNTERS)) == 0 {
                return Err(SnapshotCodecError::InvalidEcc);
            }
            let status_code =
                u32::try_from(ecc_status_raw).map_err(|_| SnapshotCodecError::InvalidEcc)?;
            let status = ecc_status_from_code(status_code).ok_or(SnapshotCodecError::InvalidEcc)?;
            let counters = EccCounters {
                volatile_single_bit: read_u64(bytes, SLOT_ECC_VOLATILE_SINGLE)?,
                volatile_double_bit: read_u64(bytes, SLOT_ECC_VOLATILE_DOUBLE)?,
                aggregate_single_bit: read_u64(bytes, SLOT_ECC_AGGREGATE_SINGLE)?,
                aggregate_double_bit: read_u64(bytes, SLOT_ECC_AGGREGATE_DOUBLE)?,
            };
            let threshold = if (valid0 & bit_mask(validity::ECC_RETIREMENT_THRESHOLD)) == 0 {
                let raw = read_u64(bytes, SLOT_ECC_RETIREMENT_THRESHOLD)?;
                if raw != 0 {
                    return Err(SnapshotCodecError::InvalidEcc);
                }
                None
            } else {
                let raw = read_u64(bytes, SLOT_ECC_RETIREMENT_THRESHOLD)?;
                let value = u32::try_from(raw).map_err(|_| SnapshotCodecError::InvalidEcc)?;
                if value == 0 {
                    return Err(SnapshotCodecError::InvalidEcc);
                }
                Some(value)
            };
            EccReport::reported_validated(counters, status, threshold)
                .ok_or(SnapshotCodecError::InvalidEcc)?
        }
        _ => return Err(SnapshotCodecError::InvalidEcc),
    };

    let mut engine_util_percent = [None; super::telemetry::MAX_GPU_ENGINES];
    for (node, slot_value) in engine_util_percent.iter_mut().enumerate() {
        let byte = *bytes
            .get(OFF_ENGINE_UTIL + node)
            .ok_or(SnapshotCodecError::Truncated)?;
        let bit_set = (valid1 & bit_mask(validity::ENGINE_UTIL_BASE + node as u32)) != 0;
        if bit_set {
            if byte > 100 {
                return Err(SnapshotCodecError::InvalidValue);
            }
            *slot_value = Some(byte);
        } else if byte != 0 {
            return Err(SnapshotCodecError::AbsentFieldNonZero);
        }
    }

    Ok(TelemetrySnapshotPayload {
        arch,
        identity_missing,
        snapshot: GpuTelemetrySnapshot {
            engine_util_percent,
            temperature_deci_c,
            power_draw_mw,
            power_limit_mw,
            power_tenths_percent,
            fan_rpm,
            fan_duty_percent,
            graphics_clock_khz,
            memory_clock_khz,
            max_memory_frequency_hz,
            max_memory_frequency_oc_hz,
            memory_bandwidth_bytes,
            pcie_bandwidth_bytes,
            fb_physical_kb,
            fb_heap_free_kb,
            gpu_util_percent,
            memory_util_percent,
            encode_util_percent,
            decode_util_percent,
            pcie_link_speed_code,
            pcie_link_width_lanes,
            memory,
        },
        throttle_mask,
        effective_power_limit_mw,
        pcie_gen,
        pcie_bandwidth_gbit_s,
        policy,
        ecc,
    })
}

/// Decode and validate a fixed response. Refusal responses are header-only
/// (24 bytes) with `payload_len = 0`; success responses must be exactly the
/// fixed 448-byte record. Any malformed/truncated/trailing bytes fail
/// closed.
pub fn decode_snapshot_response(
    bytes: &[u8],
) -> Result<DecodedSnapshotResponse, SnapshotCodecError> {
    if bytes.len() < GET_TELEMETRY_SNAPSHOT_HEADER_SIZE {
        return Err(SnapshotCodecError::Truncated);
    }
    if read_u32(bytes, OFF_MAGIC)? != NVWIN_ESCAPE_MAGIC {
        return Err(SnapshotCodecError::InvalidMagic);
    }
    let version = read_u32(bytes, OFF_VERSION)?;
    if version != GET_TELEMETRY_SNAPSHOT_VERSION {
        return Err(SnapshotCodecError::UnsupportedVersion { received: version });
    }
    let subtype = read_u32(bytes, OFF_SUBTYPE)?;
    if subtype != GET_TELEMETRY_SNAPSHOT_SUBTYPE {
        return Err(SnapshotCodecError::InvalidSubtype { received: subtype });
    }
    if read_u32(bytes, OFF_HEADER_FLAGS)? != 0 {
        return Err(SnapshotCodecError::InvalidHeaderFlags);
    }
    let status_raw = read_u32(bytes, OFF_STATUS)?;
    let payload_len = read_u32(bytes, OFF_PAYLOAD_LEN)? as usize;
    if status_raw != NvStatus::OK.0 {
        if payload_len != 0 {
            return Err(SnapshotCodecError::InvalidPayloadLength);
        }
        if bytes.len() != GET_TELEMETRY_SNAPSHOT_HEADER_SIZE {
            return Err(SnapshotCodecError::InvalidPayloadLength);
        }
        return Ok(DecodedSnapshotResponse::Refused {
            status: NvStatus(status_raw),
            supported_version: version,
        });
    }
    if payload_len != GET_TELEMETRY_SNAPSHOT_PAYLOAD_SIZE
        || bytes.len() != GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE
    {
        return Err(SnapshotCodecError::InvalidPayloadLength);
    }
    let payload = decode_payload(bytes)?;
    Ok(DecodedSnapshotResponse::Snapshot(payload))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::nvml_policy_model::{policy_for, EccVolatility};

    fn zeros_response() -> [u8; GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE] {
        [0u8; GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE]
    }

    fn full_payload() -> TelemetrySnapshotPayload {
        let mut snapshot = GpuTelemetrySnapshot {
            temperature_deci_c: Some(730),
            power_draw_mw: Some(184_000),
            power_limit_mw: Some(575_000),
            power_tenths_percent: Some(320),
            fan_rpm: Some(1_350),
            fan_duty_percent: Some(42),
            graphics_clock_khz: Some(2_610_000),
            memory_clock_khz: Some(14_000_000),
            max_memory_frequency_hz: Some(28_000_000_000),
            max_memory_frequency_oc_hz: Some(28_500_000_000),
            memory_bandwidth_bytes: Some(1_000_000_000_000),
            pcie_bandwidth_bytes: Some(2_000_000_000),
            fb_physical_kb: Some(32_000_000),
            fb_heap_free_kb: Some(30_000_000),
            gpu_util_percent: Some(65),
            memory_util_percent: Some(40),
            encode_util_percent: Some(12),
            decode_util_percent: Some(7),
            pcie_link_speed_code: Some(5),
            pcie_link_width_lanes: Some(16),
            memory: Some(MemoryUsage {
                dedicated: Some(MemoryPoolUsage {
                    capacity_bytes: 32_000_000_000,
                    budget_bytes: 30_000_000_000,
                    used_bytes: 8_000_000_000,
                }),
                shared: Some(MemoryPoolUsage {
                    capacity_bytes: 64_000_000_000,
                    budget_bytes: 32_000_000_000,
                    used_bytes: 1_000_000_000,
                }),
            }),
            ..GpuTelemetrySnapshot::default()
        };
        snapshot.set_engine_utilization(0, 0).unwrap();
        snapshot.set_engine_utilization(3, 100).unwrap();
        snapshot.set_engine_utilization(15, 50).unwrap();
        let ecc = EccReport::reported(
            EccCounters {
                volatile_single_bit: 2,
                volatile_double_bit: 1,
                aggregate_single_bit: 9,
                aggregate_double_bit: 3,
            },
            Some(4),
        );
        let mut payload = TelemetrySnapshotPayload::from_snapshot(
            Some(ArchFamily::Blackwell2),
            false,
            snapshot,
            &policy_for(ArchFamily::Blackwell2),
            ecc,
        );
        payload.throttle_mask = Some(0x1u64 << 5);
        payload
    }

    #[test]
    fn request_roundtrip_and_fail_closed_status_mapping() {
        let mut request = [0u8; GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE];
        assert_eq!(
            encode_snapshot_request(&mut request),
            Ok(GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE)
        );
        assert_eq!(
            parse_snapshot_request(&request),
            Ok(SnapshotRequest {
                version: GET_TELEMETRY_SNAPSHOT_VERSION,
                subtype: GET_TELEMETRY_SNAPSHOT_SUBTYPE,
            })
        );
        // Trailing bytes are ignored: no pointer/length request fields.
        let mut padded = [0u8; GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE + 4];
        padded[..12].copy_from_slice(&request);
        assert!(parse_snapshot_request(&padded).is_ok());

        for len in 0..GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE {
            let error = parse_snapshot_request(&request[..len]).unwrap_err();
            assert_eq!(error, SnapshotRequestError::TooShort);
            assert_eq!(error.status(), NvStatus::INVALID_ARGUMENT);
            assert_eq!(error.nt_status(), NtStatus::INVALID_PARAMETER);
        }

        let mut bad_magic = request;
        write_u32(&mut bad_magic, 0, 0x1234_5678).unwrap();
        assert_eq!(
            parse_snapshot_request(&bad_magic),
            Err(SnapshotRequestError::BadMagic)
        );

        for version in [0u32, 2, u32::MAX] {
            let mut bad_version = request;
            write_u32(&mut bad_version, 4, version).unwrap();
            let error = parse_snapshot_request(&bad_version).unwrap_err();
            assert_eq!(
                error,
                SnapshotRequestError::UnsupportedVersion { received: version }
            );
            assert_eq!(error.status(), NvStatus::NOT_SUPPORTED);
            assert_eq!(error.nt_status(), NtStatus::NOT_SUPPORTED);
            assert_eq!(
                error.echoes_supported_version(),
                Some(GET_TELEMETRY_SNAPSHOT_VERSION)
            );

            let mut refusal = [0xAAu8; GET_TELEMETRY_SNAPSHOT_HEADER_SIZE + 8];
            assert_eq!(
                encode_snapshot_refusal(error, &mut refusal),
                Ok(GET_TELEMETRY_SNAPSHOT_HEADER_SIZE)
            );
            assert_eq!(&refusal[24..], &[0xAAu8; 8]);
            assert_eq!(
                read_u32(&refusal, OFF_VERSION).unwrap(),
                GET_TELEMETRY_SNAPSHOT_VERSION,
                "wrong-version refusal echoes supported version"
            );
            assert_eq!(
                read_u32(&refusal, OFF_STATUS).unwrap(),
                NvStatus::NOT_SUPPORTED.0
            );
            assert_eq!(read_u32(&refusal, OFF_PAYLOAD_LEN).unwrap(), 0);
            assert_eq!(
                decode_snapshot_response(&refusal[..GET_TELEMETRY_SNAPSHOT_HEADER_SIZE]),
                Ok(DecodedSnapshotResponse::Refused {
                    status: NvStatus::NOT_SUPPORTED,
                    supported_version: GET_TELEMETRY_SNAPSHOT_VERSION,
                })
            );
        }

        for subtype in [0u32, 5, 7, u32::MAX] {
            let mut bad_subtype = request;
            write_u32(&mut bad_subtype, 8, subtype).unwrap();
            assert_eq!(
                parse_snapshot_request(&bad_subtype),
                Err(SnapshotRequestError::UnsupportedSubtype { received: subtype })
            );
        }

        let mut too_small = [0x55u8; GET_TELEMETRY_SNAPSHOT_HEADER_SIZE - 1];
        assert_eq!(
            encode_snapshot_refusal(SnapshotRequestError::TooShort, &mut too_small),
            Err(SnapshotCodecError::OutputTooSmall)
        );
        assert!(too_small.iter().all(|byte| *byte == 0x55));
    }

    #[test]
    fn full_payload_roundtrips_with_validity_bits() {
        let payload = full_payload();
        let mut bytes = zeros_response();
        let len = encode_snapshot_response(&payload, &mut bytes).unwrap();
        assert_eq!(len, GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE);
        assert!(len <= GET_TELEMETRY_SNAPSHOT_MAX_OUTPUT_BYTES);
        assert_eq!(
            read_u32(&bytes, OFF_VERSION).unwrap(),
            GET_TELEMETRY_SNAPSHOT_VERSION
        );
        assert_eq!(
            read_u32(&bytes, OFF_PAYLOAD_LEN).unwrap(),
            GET_TELEMETRY_SNAPSHOT_PAYLOAD_SIZE as u32
        );
        let valid0 = read_u64(&bytes, OFF_VALIDITY0).unwrap();
        let valid1 = read_u64(&bytes, OFF_VALIDITY1).unwrap();
        assert_eq!(
            valid0 & bit_mask(validity::TEMPERATURE_DECI_C),
            bit_mask(validity::TEMPERATURE_DECI_C)
        );
        assert_eq!(valid0 & bit_mask(validity::ARCH), bit_mask(validity::ARCH));
        assert_eq!(
            valid0 & bit_mask(validity::ECC_COUNTERS),
            bit_mask(validity::ECC_COUNTERS)
        );
        assert_eq!(
            valid0 & bit_mask(validity::ECC_RETIREMENT_THRESHOLD),
            bit_mask(validity::ECC_RETIREMENT_THRESHOLD)
        );
        assert_eq!(valid1, (1 << 0) | (1 << 3) | (1 << 15));

        let decoded = decode_snapshot_response(&bytes).unwrap();
        assert_eq!(decoded, DecodedSnapshotResponse::Snapshot(payload));
    }

    #[test]
    fn default_payload_encodes_all_absent_and_never_collapses_measured_zero() {
        let default_payload = TelemetrySnapshotPayload::default();
        assert_eq!(default_payload.ecc, EccReport::Unavailable);
        let mut absent = zeros_response();
        encode_snapshot_response(&default_payload, &mut absent).unwrap();
        assert_eq!(read_u64(&absent, OFF_VALIDITY0).unwrap(), 0);
        assert_eq!(read_u64(&absent, OFF_VALIDITY1).unwrap(), 0);
        // Every value slot is zero when absent; the ECC state slot is the
        // always-encoded tri-state discriminant (1 = unavailable).
        for offset in (OFF_SLOTS..OFF_ENGINE_UTIL).step_by(8) {
            if offset == SLOT_ECC_STATE {
                assert_eq!(read_u64(&absent, offset).unwrap(), 1);
            } else {
                assert_eq!(read_u64(&absent, offset).unwrap(), 0, "slot {offset}");
            }
        }
        assert_eq!(
            decode_snapshot_response(&absent),
            Ok(DecodedSnapshotResponse::Snapshot(default_payload))
        );

        // Measured zeros set their bits while leaving value slots zero.
        let mut measured_zero = default_payload;
        measured_zero.snapshot.temperature_deci_c = Some(0);
        measured_zero.snapshot.power_draw_mw = Some(0);
        measured_zero.snapshot.fan_rpm = Some(0);
        measured_zero.snapshot.engine_util_percent[2] = Some(0);
        measured_zero.snapshot.memory = Some(MemoryUsage {
            dedicated: Some(MemoryPoolUsage {
                capacity_bytes: 0,
                budget_bytes: 0,
                used_bytes: 0,
            }),
            shared: None,
        });
        let mut zero_bytes = zeros_response();
        encode_snapshot_response(&measured_zero, &mut zero_bytes).unwrap();
        let valid0 = read_u64(&zero_bytes, OFF_VALIDITY0).unwrap();
        assert_eq!(
            valid0 & bit_mask(validity::TEMPERATURE_DECI_C),
            bit_mask(validity::TEMPERATURE_DECI_C)
        );
        assert_eq!(
            valid0 & bit_mask(validity::POWER_DRAW_MW),
            bit_mask(validity::POWER_DRAW_MW)
        );
        assert_eq!(
            valid0 & bit_mask(validity::FAN_RPM),
            bit_mask(validity::FAN_RPM)
        );
        assert_eq!(
            valid0 & bit_mask(validity::MEMORY_DEDICATED),
            bit_mask(validity::MEMORY_DEDICATED)
        );
        assert_eq!(read_u64(&zero_bytes, OFF_VALIDITY1).unwrap(), 1 << 2);
        // Slots are still physically zero, yet decode yields Some(0).
        assert_eq!(read_u64(&zero_bytes, SLOT_TEMPERATURE).unwrap(), 0);
        let decoded = decode_snapshot_response(&zero_bytes).unwrap();
        assert_eq!(decoded, DecodedSnapshotResponse::Snapshot(measured_zero));
        let DecodedSnapshotResponse::Snapshot(decoded_payload) = decoded else {
            panic!("expected snapshot");
        };
        assert_eq!(decoded_payload.snapshot.temperature_deci_c, Some(0));
        assert_ne!(decoded_payload.snapshot.temperature_deci_c, None);
        assert_eq!(decoded_payload.snapshot.power_draw_mw, Some(0));
        assert_eq!(decoded_payload.snapshot.engine_util_percent[2], Some(0));
        assert_ne!(decoded_payload.snapshot.memory, None);
    }

    #[test]
    fn truncated_malformed_and_undersized_inputs_fail_closed() {
        let payload = full_payload();
        let mut valid = zeros_response();
        encode_snapshot_response(&payload, &mut valid).unwrap();

        for len in 0..GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE {
            assert!(
                decode_snapshot_response(&valid[..len]).is_err(),
                "truncated response len {len} must be rejected"
            );
        }
        let mut extra = [0u8; GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE + 1];
        extra[..GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE].copy_from_slice(&valid);
        assert_eq!(
            decode_snapshot_response(&extra),
            Err(SnapshotCodecError::InvalidPayloadLength)
        );

        let mut case = valid;
        write_u32(&mut case, OFF_MAGIC, 0x1111_2222).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::InvalidMagic)
        );

        let mut case = valid;
        write_u32(&mut case, OFF_VERSION, 2).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::UnsupportedVersion { received: 2 })
        );

        let mut case = valid;
        write_u32(&mut case, OFF_SUBTYPE, 7).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::InvalidSubtype { received: 7 })
        );

        let mut case = valid;
        write_u32(&mut case, OFF_HEADER_FLAGS, 1).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::InvalidHeaderFlags)
        );

        let mut case = valid;
        write_u32(&mut case, OFF_PAYLOAD_LEN, 1).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::InvalidPayloadLength)
        );

        let mut case = valid;
        write_u32(&mut case, OFF_STATUS, 0).unwrap();
        write_u32(&mut case, OFF_PAYLOAD_LEN, 0).unwrap();
        assert!(decode_snapshot_response(&case).is_err());

        // Undersized output is rejected without touching the buffer.
        let mut tiny = [0x77u8; GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE - 1];
        assert_eq!(
            encode_snapshot_response(&payload, &mut tiny),
            Err(SnapshotCodecError::OutputTooSmall)
        );
        assert!(tiny.iter().all(|byte| *byte == 0x77));

        // Oversized utilization percent rejected before mutating output.
        let mut bad = payload;
        bad.snapshot.engine_util_percent[4] = Some(101);
        let mut untouched = [0x66u8; GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE];
        assert_eq!(
            encode_snapshot_response(&bad, &mut untouched),
            Err(SnapshotCodecError::InvalidValue)
        );
        assert!(untouched.iter().all(|byte| *byte == 0x66));
    }

    #[test]
    fn absent_fields_must_be_zero_and_reserved_bits_rejected() {
        let default_payload = TelemetrySnapshotPayload::default();
        let mut bytes = zeros_response();
        encode_snapshot_response(&default_payload, &mut bytes).unwrap();

        // Absent temperature slot non-zero.
        let mut case = bytes;
        write_u64(&mut case, SLOT_TEMPERATURE, 1).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::AbsentFieldNonZero)
        );

        // Absent arch code non-zero.
        let mut case = bytes;
        write_u32(&mut case, OFF_ARCH, 1).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::AbsentFieldNonZero)
        );

        // Absent memory slot non-zero.
        let mut case = bytes;
        write_u64(&mut case, SLOT_MEM_DEDICATED_USED, 5).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::AbsentFieldNonZero)
        );

        // Absent engine utilization byte non-zero.
        let mut case = bytes;
        case[OFF_ENGINE_UTIL + 1] = 1;
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::AbsentFieldNonZero)
        );

        // Reserved validity bits are rejected in either word.
        let mut case = bytes;
        write_u64(&mut case, OFF_VALIDITY0, 1u64 << 63).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::ReservedValidityBits)
        );
        let mut case = bytes;
        write_u64(&mut case, OFF_VALIDITY1, 1u64 << 63).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::ReservedValidityBits)
        );

        // Payload identity flags: only bit 0 is known.
        let mut case = bytes;
        write_u32(&mut case, OFF_IDENTITY_FLAGS, 2).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::InvalidFlags)
        );
        // Bit 0 marks identity missing / fallback arch and roundtrips.
        let mut flagged = default_payload;
        flagged.identity_missing = true;
        let mut flagged_bytes = zeros_response();
        encode_snapshot_response(&flagged, &mut flagged_bytes).unwrap();
        assert_eq!(
            decode_snapshot_response(&flagged_bytes),
            Ok(DecodedSnapshotResponse::Snapshot(flagged))
        );
    }

    #[test]
    fn invalid_arch_pcie_and_engine_values_fail_closed() {
        let default_payload = TelemetrySnapshotPayload::default();
        let mut bytes = zeros_response();
        encode_snapshot_response(&default_payload, &mut bytes).unwrap();

        // Arch bit set + out-of-range code.
        let mut case = bytes;
        write_u64(&mut case, OFF_VALIDITY0, bit_mask(validity::ARCH)).unwrap();
        write_u32(&mut case, OFF_ARCH, 11).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::InvalidValue)
        );

        // PCIe gen bit set + code 0 or 6.
        for code in [0u64, 6, u64::MAX] {
            let mut case = bytes;
            write_u64(&mut case, OFF_VALIDITY0, bit_mask(validity::PCIE_GEN)).unwrap();
            write_u64(&mut case, SLOT_PCIE_GEN, code).unwrap();
            assert_eq!(
                decode_snapshot_response(&case),
                Err(SnapshotCodecError::InvalidValue)
            );
        }

        // Engine utilization > 100 with bit set.
        let mut case = bytes;
        write_u64(&mut case, OFF_VALIDITY1, 1).unwrap();
        case[OFF_ENGINE_UTIL] = 101;
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::InvalidValue)
        );

        // u32 slot with high dword non-zero.
        let mut case = bytes;
        write_u64(&mut case, OFF_VALIDITY0, bit_mask(validity::FAN_RPM)).unwrap();
        write_u64(&mut case, SLOT_FAN_RPM, 1u64 << 32).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::InvalidValue)
        );
    }

    #[test]
    fn ecc_wire_tristate_preserves_absence_and_rejects_zero_fill_healthy() {
        let mut base = TelemetrySnapshotPayload {
            ecc: EccReport::Unsupported,
            ..TelemetrySnapshotPayload::default()
        };
        let mut bytes = zeros_response();
        encode_snapshot_response(&base, &mut bytes).unwrap();
        assert_eq!(read_u64(&bytes, SLOT_ECC_STATE).unwrap(), 0);
        assert_eq!(
            decode_snapshot_response(&bytes),
            Ok(DecodedSnapshotResponse::Snapshot(base))
        );

        base.ecc = EccReport::Unavailable;
        encode_snapshot_response(&base, &mut bytes).unwrap();
        assert_eq!(read_u64(&bytes, SLOT_ECC_STATE).unwrap(), 1);
        assert_eq!(
            decode_snapshot_response(&bytes),
            Ok(DecodedSnapshotResponse::Snapshot(base))
        );

        // Reported all-zero is distinct from unavailable.
        base.ecc = EccReport::reported(EccCounters::default(), None);
        encode_snapshot_response(&base, &mut bytes).unwrap();
        assert_eq!(read_u64(&bytes, SLOT_ECC_STATE).unwrap(), 2);
        assert_eq!(
            decode_snapshot_response(&bytes),
            Ok(DecodedSnapshotResponse::Snapshot(base))
        );
        assert_ne!(bytes, {
            let mut absent = zeros_response();
            let p = TelemetrySnapshotPayload {
                ecc: EccReport::Unavailable,
                ..TelemetrySnapshotPayload::default()
            };
            encode_snapshot_response(&p, &mut absent).unwrap();
            absent
        });

        // Unknown ECC state discriminant.
        let mut case = bytes;
        write_u64(&mut case, SLOT_ECC_STATE, 3).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::InvalidEcc)
        );

        // Reported without counters bit set.
        let mut case = bytes;
        let without_counters =
            read_u64(&case, OFF_VALIDITY0).unwrap() & !bit_mask(validity::ECC_COUNTERS);
        write_u64(&mut case, OFF_VALIDITY0, without_counters).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::InvalidEcc)
        );

        // Zero-filled "healthy" with an uncorrected count is rejected.
        let mut case = bytes;
        write_u64(&mut case, SLOT_ECC_VOLATILE_DOUBLE, 1).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::InvalidEcc)
        );

        // Reported with status=Degraded but no double-bit errors is rejected.
        let mut case = bytes;
        write_u64(&mut case, SLOT_ECC_STATUS, 1).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::InvalidEcc)
        );

        // Threshold exceeded requires a known threshold label.
        let mut case = bytes;
        write_u64(&mut case, SLOT_ECC_STATUS, 2).unwrap();
        write_u64(&mut case, SLOT_ECC_VOLATILE_DOUBLE, 1).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::InvalidEcc)
        );

        // Threshold bit set with zero value rejected.
        let mut thresholded = base;
        thresholded.ecc = EccReport::reported(
            EccCounters {
                volatile_double_bit: 1,
                ..EccCounters::default()
            },
            Some(8),
        );
        let mut threshold_bytes = zeros_response();
        encode_snapshot_response(&thresholded, &mut threshold_bytes).unwrap();
        let mut case = threshold_bytes;
        write_u64(&mut case, SLOT_ECC_RETIREMENT_THRESHOLD, 0).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::InvalidEcc)
        );
        assert_eq!(
            decode_snapshot_response(&threshold_bytes),
            Ok(DecodedSnapshotResponse::Snapshot(thresholded))
        );

        // Unsupported/Unavailable must not carry ECC counter bits or slots.
        let mut unsupported_bytes = zeros_response();
        let unsupported = TelemetrySnapshotPayload {
            ecc: EccReport::Unsupported,
            ..TelemetrySnapshotPayload::default()
        };
        encode_snapshot_response(&unsupported, &mut unsupported_bytes).unwrap();
        let mut case = unsupported_bytes;
        write_u64(&mut case, SLOT_ECC_VOLATILE_SINGLE, 1).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::InvalidEcc)
        );
        let mut case = unsupported_bytes;
        write_u64(&mut case, OFF_VALIDITY0, bit_mask(validity::ECC_COUNTERS)).unwrap();
        assert_eq!(
            decode_snapshot_response(&case),
            Err(SnapshotCodecError::InvalidEcc)
        );
    }

    #[test]
    fn policy_labels_and_builder_keep_policy_separate_from_live() {
        let amd = policy_for(ArchFamily::Ada);
        let limits = PolicyLimits::from_policy(&amd);
        assert_eq!(limits.graphics_max_khz, Some(amd.clocks.graphics_max_khz));
        assert_eq!(limits.memory_max_khz, Some(amd.clocks.memory_max_khz));
        assert_eq!(limits.sm_max_khz, Some(amd.clocks.sm_max_khz));
        assert_eq!(limits.video_max_khz, Some(amd.clocks.video_max_khz));
        assert_eq!(limits.power_min_mw, Some(amd.power.min_mw));
        assert_eq!(limits.power_default_mw, Some(amd.power.default_mw));
        assert_eq!(limits.power_max_mw, Some(amd.power.max_mw));
        assert_eq!(
            limits.thermal_slowdown_deci_c,
            Some(amd.thermal.slowdown_deci_c)
        );
        assert_eq!(
            limits.thermal_shutdown_deci_c,
            Some(amd.thermal.shutdown_deci_c)
        );
        assert_eq!(limits.thermal_acoustic_deci_c, None);
        assert_eq!(limits.max_pcie_gen, amd.max_pcie_gen);

        let rubin = policy_for(ArchFamily::Rubin);
        assert_eq!(PolicyLimits::from_policy(&rubin), PolicyLimits::default());

        // Builder: absent live limit is not promoted from policy default;
        // absent policy is not turned into throttle mask zero.
        let snapshot = GpuTelemetrySnapshot::default();
        let payload = TelemetrySnapshotPayload::from_snapshot(
            Some(ArchFamily::Ada),
            false,
            snapshot,
            &amd,
            EccReport::capability_unknown(),
        );
        assert_eq!(payload.snapshot.graphics_clock_khz, None);
        assert_eq!(payload.snapshot.memory_clock_khz, None);
        assert_eq!(payload.effective_power_limit_mw, None);
        assert_eq!(payload.throttle_mask, Some(0));
        assert_eq!(payload.policy, limits);
        assert_eq!(payload.ecc, EccReport::Unavailable);
        let mut bytes = zeros_response();
        encode_snapshot_response(&payload, &mut bytes).unwrap();
        assert_eq!(
            decode_snapshot_response(&bytes),
            Ok(DecodedSnapshotResponse::Snapshot(payload))
        );

        let rubin_payload = TelemetrySnapshotPayload::from_snapshot(
            Some(ArchFamily::Rubin),
            false,
            GpuTelemetrySnapshot::default(),
            &rubin,
            EccReport::Unsupported,
        );
        assert_eq!(rubin_payload.policy, PolicyLimits::default());
        assert_eq!(rubin_payload.throttle_mask, None);
        assert_eq!(
            rubin_payload.pcie_bandwidth_gbit_s, None,
            "policy ceiling must not invent live PCIe bandwidth"
        );
    }

    #[test]
    fn ecc_model_adapter_roundtrips_through_wire() {
        let mut state = crate::gpu::nvml_policy_model::EccState::new(2);
        state.record(EccVolatility::Aggregate, 1, 1).unwrap();
        let payload = TelemetrySnapshotPayload {
            ecc: EccReport::reported_from_model_state(&state),
            ..TelemetrySnapshotPayload::default()
        };
        let mut bytes = zeros_response();
        encode_snapshot_response(&payload, &mut bytes).unwrap();
        let decoded = decode_snapshot_response(&bytes).unwrap();
        let DecodedSnapshotResponse::Snapshot(decoded) = decoded else {
            panic!("expected snapshot");
        };
        assert_eq!(decoded.ecc, payload.ecc);
        assert_eq!(decoded.ecc.status(), Some(EccStatus::Degraded));
    }
}
