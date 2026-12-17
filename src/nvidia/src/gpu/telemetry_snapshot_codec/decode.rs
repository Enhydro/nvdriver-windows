//! Bounded `GET_TELEMETRY_SNAPSHOT` response decoder: envelope validation,
//! header-only refusal decoding, and live snapshot field decoding.

use nv_win_abi::wddm::NVWIN_ESCAPE_MAGIC;
use nv_win_abi::NvStatus;

use super::decode_sections::{
    decode_ecc, decode_engine_utilization, decode_memory, decode_pcie_gen, decode_policy,
};
use super::error::SnapshotCodecError;
use super::snapshot_payload::TelemetrySnapshotPayload;
use super::wire_layout::*;
use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::telemetry::GpuTelemetrySnapshot;

// The fixed 448-byte success payload is carried inline so the codec stays
// `Copy` and allocation-free; the refusal variant is tiny by comparison.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DecodedSnapshotResponse {
    /// Valid success response decoded to the logical payload.
    Snapshot(TelemetrySnapshotPayload),
    /// Header-only refusal response; the supported version is echoed.
    Refused {
        /// NV status reported by the refusal header.
        status: NvStatus,
        /// Protocol version echoed by the refusal header.
        supported_version: u32,
    },
}

struct DecodedIdentity {
    identity_missing: bool,
    arch: Option<ArchFamily>,
    validity: (u64, u64),
}

fn decode_identity(bytes: &[u8]) -> Result<DecodedIdentity, SnapshotCodecError> {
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
    let arch = if (valid0 & bit_mask(validity::ARCH)) == 0 {
        if arch_code != 0 {
            return Err(SnapshotCodecError::AbsentFieldNonZero);
        }
        None
    } else {
        Some(arch_from_code(arch_code).ok_or(SnapshotCodecError::InvalidValue)?)
    };
    Ok(DecodedIdentity {
        identity_missing,
        arch,
        validity: (valid0, valid1),
    })
}

fn decode_thermal_clock_fields(
    bytes: &[u8],
    valid: (u64, u64),
    snapshot: &mut GpuTelemetrySnapshot,
) -> Result<(), SnapshotCodecError> {
    snapshot.temperature_deci_c =
        get_opt_u32(bytes, valid, validity::TEMPERATURE_DECI_C, SLOT_TEMPERATURE)?;
    snapshot.power_draw_mw = get_opt_u32(bytes, valid, validity::POWER_DRAW_MW, SLOT_POWER_DRAW)?;
    snapshot.power_limit_mw =
        get_opt_u32(bytes, valid, validity::POWER_LIMIT_MW, SLOT_POWER_LIMIT)?;
    snapshot.power_tenths_percent = get_opt_u32(
        bytes,
        valid,
        validity::POWER_TENTHS_PERCENT,
        SLOT_POWER_TENTHS,
    )?;
    snapshot.fan_rpm = get_opt_u32(bytes, valid, validity::FAN_RPM, SLOT_FAN_RPM)?;
    snapshot.fan_duty_percent =
        get_opt_u32(bytes, valid, validity::FAN_DUTY_PERCENT, SLOT_FAN_DUTY)?;
    snapshot.graphics_clock_khz = get_opt_u32(
        bytes,
        valid,
        validity::GRAPHICS_CLOCK_KHZ,
        SLOT_GRAPHICS_CLOCK,
    )?;
    snapshot.memory_clock_khz =
        get_opt_u32(bytes, valid, validity::MEMORY_CLOCK_KHZ, SLOT_MEMORY_CLOCK)?;
    Ok(())
}

fn decode_bandwidth_util_fields(
    bytes: &[u8],
    valid: (u64, u64),
    snapshot: &mut GpuTelemetrySnapshot,
) -> Result<(), SnapshotCodecError> {
    snapshot.max_memory_frequency_hz = get_opt_u64(
        bytes,
        valid,
        validity::MAX_MEMORY_FREQUENCY_HZ,
        SLOT_MAX_MEMORY_FREQ,
    )?;
    snapshot.max_memory_frequency_oc_hz = get_opt_u64(
        bytes,
        valid,
        validity::MAX_MEMORY_FREQUENCY_OC_HZ,
        SLOT_MAX_MEMORY_FREQ_OC,
    )?;
    snapshot.memory_bandwidth_bytes = get_opt_u64(
        bytes,
        valid,
        validity::MEMORY_BANDWIDTH_BYTES,
        SLOT_MEMORY_BANDWIDTH,
    )?;
    snapshot.pcie_bandwidth_bytes = get_opt_u64(
        bytes,
        valid,
        validity::PCIE_BANDWIDTH_BYTES,
        SLOT_PCIE_BANDWIDTH,
    )?;
    snapshot.fb_physical_kb =
        get_opt_u32(bytes, valid, validity::FB_PHYSICAL_KB, SLOT_FB_PHYSICAL_KB)?;
    snapshot.fb_heap_free_kb = get_opt_u32(
        bytes,
        valid,
        validity::FB_HEAP_FREE_KB,
        SLOT_FB_HEAP_FREE_KB,
    )?;
    snapshot.gpu_util_percent =
        get_opt_u32(bytes, valid, validity::GPU_UTIL_PERCENT, SLOT_GPU_UTIL)?;
    snapshot.memory_util_percent = get_opt_u32(
        bytes,
        valid,
        validity::MEMORY_UTIL_PERCENT,
        SLOT_MEMORY_UTIL,
    )?;
    snapshot.encode_util_percent = get_opt_u32(
        bytes,
        valid,
        validity::ENCODE_UTIL_PERCENT,
        SLOT_ENCODE_UTIL,
    )?;
    snapshot.decode_util_percent = get_opt_u32(
        bytes,
        valid,
        validity::DECODE_UTIL_PERCENT,
        SLOT_DECODE_UTIL,
    )?;
    snapshot.pcie_link_speed_code = get_opt_u32(
        bytes,
        valid,
        validity::PCIE_LINK_SPEED_CODE,
        SLOT_PCIE_SPEED_CODE,
    )?
    .map(|value| u8::try_from(value).map_err(|_| SnapshotCodecError::InvalidValue))
    .transpose()?;
    snapshot.pcie_link_width_lanes = get_opt_u32(
        bytes,
        valid,
        validity::PCIE_LINK_WIDTH_LANES,
        SLOT_PCIE_WIDTH_LANES,
    )?
    .map(|value| u8::try_from(value).map_err(|_| SnapshotCodecError::InvalidValue))
    .transpose()?;
    Ok(())
}

fn decode_payload(bytes: &[u8]) -> Result<TelemetrySnapshotPayload, SnapshotCodecError> {
    let identity = decode_identity(bytes)?;
    let valid = identity.validity;

    let mut snapshot = GpuTelemetrySnapshot::default();
    decode_thermal_clock_fields(bytes, valid, &mut snapshot)?;
    decode_bandwidth_util_fields(bytes, valid, &mut snapshot)?;

    let throttle_mask = get_opt_u64(bytes, valid, validity::THROTTLE_MASK, SLOT_THROTTLE_MASK)?;
    let effective_power_limit_mw = get_opt_u32(
        bytes,
        valid,
        validity::EFFECTIVE_POWER_LIMIT_MW,
        SLOT_EFFECTIVE_POWER_LIMIT,
    )?;
    let pcie_gen = decode_pcie_gen(bytes, valid)?;
    let pcie_bandwidth_gbit_s = get_opt_u32(
        bytes,
        valid,
        validity::PCIE_BANDWIDTH_GBIT_S,
        SLOT_PCIE_BW_GBIT_S,
    )?;
    snapshot.memory = decode_memory(bytes, valid)?;
    snapshot.engine_util_percent = decode_engine_utilization(bytes, valid)?;
    let policy = decode_policy(bytes, valid)?;
    let ecc = decode_ecc(bytes, valid)?;

    Ok(TelemetrySnapshotPayload {
        arch: identity.arch,
        identity_missing: identity.identity_missing,
        snapshot,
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
