//! Wire offsets, field validity bits, and little-endian codec helpers for
//! the fixed `GET_TELEMETRY_SNAPSHOT` record (`[A]` custom versioned
//! clean-room layout, `[V]` host tests; unwired). All offsets are absolute
//! in the fixed response; see `telemetry_snapshot_codec` module docs.

use super::error::SnapshotCodecError;
use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::nvml_policy_model::{EccStatus, PcieGen};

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
pub(super) const OFF_MAGIC: usize = 0;
pub(super) const OFF_VERSION: usize = 4;
pub(super) const OFF_SUBTYPE: usize = 8;
pub(super) const OFF_STATUS: usize = 12;
pub(super) const OFF_PAYLOAD_LEN: usize = 16;
pub(super) const OFF_HEADER_FLAGS: usize = 20;

// Payload header offsets (absolute in response).
pub(super) const OFF_IDENTITY_FLAGS: usize = GET_TELEMETRY_SNAPSHOT_HEADER_SIZE; // 24
pub(super) const OFF_ARCH: usize = 28;
pub(super) const OFF_VALIDITY0: usize = 32;
pub(super) const OFF_VALIDITY1: usize = 40;
pub(super) const OFF_SLOTS: usize = 48;

pub(super) const fn slot(index: usize) -> usize {
    OFF_SLOTS + index * 8
}

pub(super) const SLOT_TEMPERATURE: usize = slot(0);
pub(super) const SLOT_POWER_DRAW: usize = slot(1);
pub(super) const SLOT_POWER_LIMIT: usize = slot(2);
pub(super) const SLOT_POWER_TENTHS: usize = slot(3);
pub(super) const SLOT_FAN_RPM: usize = slot(4);
pub(super) const SLOT_FAN_DUTY: usize = slot(5);
pub(super) const SLOT_GRAPHICS_CLOCK: usize = slot(6);
pub(super) const SLOT_MEMORY_CLOCK: usize = slot(7);
pub(super) const SLOT_MAX_MEMORY_FREQ: usize = slot(8);
pub(super) const SLOT_MAX_MEMORY_FREQ_OC: usize = slot(9);
pub(super) const SLOT_MEMORY_BANDWIDTH: usize = slot(10);
pub(super) const SLOT_PCIE_BANDWIDTH: usize = slot(11);
pub(super) const SLOT_FB_PHYSICAL_KB: usize = slot(12);
pub(super) const SLOT_FB_HEAP_FREE_KB: usize = slot(13);
pub(super) const SLOT_GPU_UTIL: usize = slot(14);
pub(super) const SLOT_MEMORY_UTIL: usize = slot(15);
pub(super) const SLOT_ENCODE_UTIL: usize = slot(16);
pub(super) const SLOT_DECODE_UTIL: usize = slot(17);
pub(super) const SLOT_PCIE_SPEED_CODE: usize = slot(18);
pub(super) const SLOT_PCIE_WIDTH_LANES: usize = slot(19);
pub(super) const SLOT_THROTTLE_MASK: usize = slot(20);
pub(super) const SLOT_EFFECTIVE_POWER_LIMIT: usize = slot(21);
pub(super) const SLOT_PCIE_GEN: usize = slot(22);
pub(super) const SLOT_PCIE_BW_GBIT_S: usize = slot(23);
pub(super) const SLOT_POLICY_GRAPHICS_MAX: usize = slot(24);
pub(super) const SLOT_POLICY_MEMORY_MAX: usize = slot(25);
pub(super) const SLOT_POLICY_SM_MAX: usize = slot(26);
pub(super) const SLOT_POLICY_VIDEO_MAX: usize = slot(27);
pub(super) const SLOT_POLICY_POWER_MIN: usize = slot(28);
pub(super) const SLOT_POLICY_POWER_DEFAULT: usize = slot(29);
pub(super) const SLOT_POLICY_POWER_MAX: usize = slot(30);
pub(super) const SLOT_POLICY_THERMAL_SLOWDOWN: usize = slot(31);
pub(super) const SLOT_POLICY_THERMAL_SHUTDOWN: usize = slot(32);
pub(super) const SLOT_POLICY_THERMAL_ACOUSTIC: usize = slot(33);
pub(super) const SLOT_POLICY_MAX_PCIE_GEN: usize = slot(34);
pub(super) const SLOT_ECC_STATE: usize = slot(35);
pub(super) const SLOT_ECC_STATUS: usize = slot(36);
pub(super) const SLOT_ECC_VOLATILE_SINGLE: usize = slot(37);
pub(super) const SLOT_ECC_VOLATILE_DOUBLE: usize = slot(38);
pub(super) const SLOT_ECC_AGGREGATE_SINGLE: usize = slot(39);
pub(super) const SLOT_ECC_AGGREGATE_DOUBLE: usize = slot(40);
pub(super) const SLOT_ECC_RETIREMENT_THRESHOLD: usize = slot(41);
pub(super) const SLOT_MEM_DEDICATED_CAPACITY: usize = slot(42);
pub(super) const SLOT_MEM_DEDICATED_BUDGET: usize = slot(43);
pub(super) const SLOT_MEM_DEDICATED_USED: usize = slot(44);
pub(super) const SLOT_MEM_SHARED_CAPACITY: usize = slot(45);
pub(super) const SLOT_MEM_SHARED_BUDGET: usize = slot(46);
pub(super) const SLOT_MEM_SHARED_USED: usize = slot(47);
pub(super) const OFF_ENGINE_UTIL: usize = SLOT_MEM_SHARED_USED + 8; // 432
pub(super) const ENGINE_UTIL_SLOTS: usize = 16;
pub(super) const RESPONSE_END: usize = OFF_ENGINE_UTIL + ENGINE_UTIL_SLOTS; // 448

const _: () = assert!(RESPONSE_END == GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE);

/// Validity bit indices in the first validity word.
/// Field validity bit indices in the two 64-bit payload validity words.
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

pub(super) const VALIDITY0_MASK: u64 = (1u64 << 40) - 1;
pub(super) const VALIDITY1_MASK: u64 = (1u64 << ENGINE_UTIL_SLOTS) - 1;
pub(super) const IDENTITY_FLAG_MISSING: u32 = 1;
pub(super) const IDENTITY_FLAGS_MASK: u32 = IDENTITY_FLAG_MISSING;

pub(super) fn bit_mask(bit: u32) -> u64 {
    1u64 << bit
}

pub(super) const fn arch_to_code(arch: ArchFamily) -> u32 {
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

pub(super) const fn arch_from_code(code: u32) -> Option<ArchFamily> {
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

pub(super) const fn pcie_gen_to_code(generation: PcieGen) -> u32 {
    match generation {
        PcieGen::Gen1 => 1,
        PcieGen::Gen2 => 2,
        PcieGen::Gen3 => 3,
        PcieGen::Gen4 => 4,
        PcieGen::Gen5 => 5,
    }
}

pub(super) const fn pcie_gen_from_code(code: u32) -> Option<PcieGen> {
    match code {
        1 => Some(PcieGen::Gen1),
        2 => Some(PcieGen::Gen2),
        3 => Some(PcieGen::Gen3),
        4 => Some(PcieGen::Gen4),
        5 => Some(PcieGen::Gen5),
        _ => None,
    }
}

pub(super) const fn ecc_status_to_code(status: EccStatus) -> u32 {
    match status {
        EccStatus::Healthy => 0,
        EccStatus::Degraded => 1,
        EccStatus::RetirementThresholdExceeded => 2,
    }
}

pub(super) const fn ecc_status_from_code(code: u32) -> Option<EccStatus> {
    match code {
        0 => Some(EccStatus::Healthy),
        1 => Some(EccStatus::Degraded),
        2 => Some(EccStatus::RetirementThresholdExceeded),
        _ => None,
    }
}

pub(super) fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, SnapshotCodecError> {
    let end = offset.checked_add(4).ok_or(SnapshotCodecError::Truncated)?;
    let slice = bytes
        .get(offset..end)
        .ok_or(SnapshotCodecError::Truncated)?;
    let raw: [u8; 4] = slice
        .try_into()
        .map_err(|_| SnapshotCodecError::Truncated)?;
    Ok(u32::from_le_bytes(raw))
}

pub(super) fn read_u64(bytes: &[u8], offset: usize) -> Result<u64, SnapshotCodecError> {
    let end = offset.checked_add(8).ok_or(SnapshotCodecError::Truncated)?;
    let slice = bytes
        .get(offset..end)
        .ok_or(SnapshotCodecError::Truncated)?;
    let raw: [u8; 8] = slice
        .try_into()
        .map_err(|_| SnapshotCodecError::Truncated)?;
    Ok(u64::from_le_bytes(raw))
}

pub(super) fn write_u32(
    bytes: &mut [u8],
    offset: usize,
    value: u32,
) -> Result<(), SnapshotCodecError> {
    let end = offset.checked_add(4).ok_or(SnapshotCodecError::Truncated)?;
    let slice = bytes
        .get_mut(offset..end)
        .ok_or(SnapshotCodecError::OutputTooSmall)?;
    slice.copy_from_slice(&value.to_le_bytes());
    Ok(())
}

pub(super) fn write_u64(
    bytes: &mut [u8],
    offset: usize,
    value: u64,
) -> Result<(), SnapshotCodecError> {
    let end = offset.checked_add(8).ok_or(SnapshotCodecError::Truncated)?;
    let slice = bytes
        .get_mut(offset..end)
        .ok_or(SnapshotCodecError::OutputTooSmall)?;
    slice.copy_from_slice(&value.to_le_bytes());
    Ok(())
}

pub(super) fn get_opt_u32(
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

pub(super) fn get_opt_u64(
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
