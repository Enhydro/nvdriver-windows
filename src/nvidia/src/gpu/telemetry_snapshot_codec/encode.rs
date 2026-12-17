//! `GET_TELEMETRY_SNAPSHOT` response encoder split into small per-section
//! helpers: header, live snapshot fields, report fields, memory, labelled
//! policy fields, ECC tri-state, and per-node engine utilization.

use nv_win_abi::wddm::NVWIN_ESCAPE_MAGIC;
use nv_win_abi::NvStatus;

use super::error::SnapshotCodecError;
use super::snapshot_payload::{PolicyLimits, TelemetrySnapshotPayload};
use super::wire_layout::*;
use crate::gpu::ecc_report::EccReport;
use crate::gpu::telemetry::GpuTelemetrySnapshot;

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

fn encode_header(
    payload: &TelemetrySnapshotPayload,
    dst: &mut [u8],
) -> Result<(), SnapshotCodecError> {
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
    Ok(())
}

fn encode_thermal_clock_fields(
    valid: &mut (u64, u64),
    snapshot: &GpuTelemetrySnapshot,
    dst: &mut [u8],
) -> Result<(), SnapshotCodecError> {
    set_opt_u32(
        valid,
        validity::TEMPERATURE_DECI_C,
        snapshot.temperature_deci_c,
        dst,
        SLOT_TEMPERATURE,
    )?;
    set_opt_u32(
        valid,
        validity::POWER_DRAW_MW,
        snapshot.power_draw_mw,
        dst,
        SLOT_POWER_DRAW,
    )?;
    set_opt_u32(
        valid,
        validity::POWER_LIMIT_MW,
        snapshot.power_limit_mw,
        dst,
        SLOT_POWER_LIMIT,
    )?;
    set_opt_u32(
        valid,
        validity::POWER_TENTHS_PERCENT,
        snapshot.power_tenths_percent,
        dst,
        SLOT_POWER_TENTHS,
    )?;
    set_opt_u32(
        valid,
        validity::FAN_RPM,
        snapshot.fan_rpm,
        dst,
        SLOT_FAN_RPM,
    )?;
    set_opt_u32(
        valid,
        validity::FAN_DUTY_PERCENT,
        snapshot.fan_duty_percent,
        dst,
        SLOT_FAN_DUTY,
    )?;
    set_opt_u32(
        valid,
        validity::GRAPHICS_CLOCK_KHZ,
        snapshot.graphics_clock_khz,
        dst,
        SLOT_GRAPHICS_CLOCK,
    )?;
    set_opt_u32(
        valid,
        validity::MEMORY_CLOCK_KHZ,
        snapshot.memory_clock_khz,
        dst,
        SLOT_MEMORY_CLOCK,
    )?;
    Ok(())
}

fn encode_bandwidth_util_fields(
    valid: &mut (u64, u64),
    snapshot: &GpuTelemetrySnapshot,
    dst: &mut [u8],
) -> Result<(), SnapshotCodecError> {
    set_opt_u64(
        valid,
        validity::MAX_MEMORY_FREQUENCY_HZ,
        snapshot.max_memory_frequency_hz,
        dst,
        SLOT_MAX_MEMORY_FREQ,
    )?;
    set_opt_u64(
        valid,
        validity::MAX_MEMORY_FREQUENCY_OC_HZ,
        snapshot.max_memory_frequency_oc_hz,
        dst,
        SLOT_MAX_MEMORY_FREQ_OC,
    )?;
    set_opt_u64(
        valid,
        validity::MEMORY_BANDWIDTH_BYTES,
        snapshot.memory_bandwidth_bytes,
        dst,
        SLOT_MEMORY_BANDWIDTH,
    )?;
    set_opt_u64(
        valid,
        validity::PCIE_BANDWIDTH_BYTES,
        snapshot.pcie_bandwidth_bytes,
        dst,
        SLOT_PCIE_BANDWIDTH,
    )?;
    set_opt_u32(
        valid,
        validity::FB_PHYSICAL_KB,
        snapshot.fb_physical_kb,
        dst,
        SLOT_FB_PHYSICAL_KB,
    )?;
    set_opt_u32(
        valid,
        validity::FB_HEAP_FREE_KB,
        snapshot.fb_heap_free_kb,
        dst,
        SLOT_FB_HEAP_FREE_KB,
    )?;
    set_opt_u32(
        valid,
        validity::GPU_UTIL_PERCENT,
        snapshot.gpu_util_percent,
        dst,
        SLOT_GPU_UTIL,
    )?;
    set_opt_u32(
        valid,
        validity::MEMORY_UTIL_PERCENT,
        snapshot.memory_util_percent,
        dst,
        SLOT_MEMORY_UTIL,
    )?;
    set_opt_u32(
        valid,
        validity::ENCODE_UTIL_PERCENT,
        snapshot.encode_util_percent,
        dst,
        SLOT_ENCODE_UTIL,
    )?;
    set_opt_u32(
        valid,
        validity::DECODE_UTIL_PERCENT,
        snapshot.decode_util_percent,
        dst,
        SLOT_DECODE_UTIL,
    )?;
    set_opt_u32(
        valid,
        validity::PCIE_LINK_SPEED_CODE,
        snapshot.pcie_link_speed_code.map(u32::from),
        dst,
        SLOT_PCIE_SPEED_CODE,
    )?;
    set_opt_u32(
        valid,
        validity::PCIE_LINK_WIDTH_LANES,
        snapshot.pcie_link_width_lanes.map(u32::from),
        dst,
        SLOT_PCIE_WIDTH_LANES,
    )?;
    Ok(())
}

fn encode_report_fields(
    valid: &mut (u64, u64),
    payload: &TelemetrySnapshotPayload,
    dst: &mut [u8],
) -> Result<(), SnapshotCodecError> {
    set_opt_u64(
        valid,
        validity::THROTTLE_MASK,
        payload.throttle_mask,
        dst,
        SLOT_THROTTLE_MASK,
    )?;
    set_opt_u32(
        valid,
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
        valid,
        validity::PCIE_BANDWIDTH_GBIT_S,
        payload.pcie_bandwidth_gbit_s,
        dst,
        SLOT_PCIE_BW_GBIT_S,
    )?;
    Ok(())
}

fn encode_memory_fields(
    valid: &mut (u64, u64),
    snapshot: &GpuTelemetrySnapshot,
    dst: &mut [u8],
) -> Result<(), SnapshotCodecError> {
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
    Ok(())
}

fn encode_policy_fields(
    valid: &mut (u64, u64),
    policy: &PolicyLimits,
    dst: &mut [u8],
) -> Result<(), SnapshotCodecError> {
    set_opt_u32(
        valid,
        validity::POLICY_GRAPHICS_MAX_KHZ,
        policy.graphics_max_khz,
        dst,
        SLOT_POLICY_GRAPHICS_MAX,
    )?;
    set_opt_u32(
        valid,
        validity::POLICY_MEMORY_MAX_KHZ,
        policy.memory_max_khz,
        dst,
        SLOT_POLICY_MEMORY_MAX,
    )?;
    set_opt_u32(
        valid,
        validity::POLICY_SM_MAX_KHZ,
        policy.sm_max_khz,
        dst,
        SLOT_POLICY_SM_MAX,
    )?;
    set_opt_u32(
        valid,
        validity::POLICY_VIDEO_MAX_KHZ,
        policy.video_max_khz,
        dst,
        SLOT_POLICY_VIDEO_MAX,
    )?;
    set_opt_u32(
        valid,
        validity::POLICY_POWER_MIN_MW,
        policy.power_min_mw,
        dst,
        SLOT_POLICY_POWER_MIN,
    )?;
    set_opt_u32(
        valid,
        validity::POLICY_POWER_DEFAULT_MW,
        policy.power_default_mw,
        dst,
        SLOT_POLICY_POWER_DEFAULT,
    )?;
    set_opt_u32(
        valid,
        validity::POLICY_POWER_MAX_MW,
        policy.power_max_mw,
        dst,
        SLOT_POLICY_POWER_MAX,
    )?;
    set_opt_u32(
        valid,
        validity::POLICY_THERMAL_SLOWDOWN_DECI_C,
        policy.thermal_slowdown_deci_c,
        dst,
        SLOT_POLICY_THERMAL_SLOWDOWN,
    )?;
    set_opt_u32(
        valid,
        validity::POLICY_THERMAL_SHUTDOWN_DECI_C,
        policy.thermal_shutdown_deci_c,
        dst,
        SLOT_POLICY_THERMAL_SHUTDOWN,
    )?;
    set_opt_u32(
        valid,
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
    Ok(())
}

fn encode_ecc_fields(
    valid: &mut (u64, u64),
    ecc: EccReport,
    dst: &mut [u8],
) -> Result<(), SnapshotCodecError> {
    // ECC tri-state: state is always encoded (0 unsupported, 1 unavailable,
    // 2 reported); reported fields carry their own validity bits.
    match ecc {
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
    Ok(())
}

fn encode_engine_util_fields(
    valid: &mut (u64, u64),
    snapshot: &GpuTelemetrySnapshot,
    dst: &mut [u8],
) -> Result<(), SnapshotCodecError> {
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

    encode_header(payload, dst)?;
    let mut valid = (0u64, 0u64);
    if payload.arch.is_some() {
        valid.0 |= bit_mask(validity::ARCH);
    }
    encode_thermal_clock_fields(&mut valid, &payload.snapshot, dst)?;
    encode_bandwidth_util_fields(&mut valid, &payload.snapshot, dst)?;
    encode_report_fields(&mut valid, payload, dst)?;
    encode_memory_fields(&mut valid, &payload.snapshot, dst)?;
    encode_policy_fields(&mut valid, &payload.policy, dst)?;
    encode_ecc_fields(&mut valid, payload.ecc, dst)?;
    encode_engine_util_fields(&mut valid, &payload.snapshot, dst)?;
    write_u64(dst, OFF_VALIDITY0, valid.0)?;
    write_u64(dst, OFF_VALIDITY1, valid.1)?;
    Ok(GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE)
}
