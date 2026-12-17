//! Wire section decoders for the `GET_TELEMETRY_SNAPSHOT` payload
//! (memory pools, policy labels, ECC tri-state, engine utilization, PCIe
//! generation). Each keeps absent fields zero and fails closed on malformed
//! values.

use super::error::SnapshotCodecError;
use super::snapshot_payload::PolicyLimits;
use super::wire_layout::*;
use crate::gpu::ecc_report::EccReport;
use crate::gpu::nvml_policy_model::{EccCounters, PcieGen};
use crate::gpu::telemetry::{MemoryPoolUsage, MemoryUsage};

/// Number of fixed wire sections decoded by this module.
pub const DECODED_SECTION_COUNT: usize = 5;

pub(super) fn decode_memory(
    bytes: &[u8],
    valid: (u64, u64),
) -> Result<Option<MemoryUsage>, SnapshotCodecError> {
    let dedicated = if (valid.0 & bit_mask(validity::MEMORY_DEDICATED)) == 0 {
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
    let shared = if (valid.0 & bit_mask(validity::MEMORY_SHARED)) == 0 {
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
    Ok(memory)
}

pub(super) fn decode_policy(
    bytes: &[u8],
    valid: (u64, u64),
) -> Result<PolicyLimits, SnapshotCodecError> {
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
        max_pcie_gen: if (valid.0 & bit_mask(validity::POLICY_MAX_PCIE_GEN)) == 0 {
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
    Ok(policy)
}

pub(super) fn decode_ecc(bytes: &[u8], valid: (u64, u64)) -> Result<EccReport, SnapshotCodecError> {
    let ecc_state = read_u64(bytes, SLOT_ECC_STATE)?;
    let ecc_status_raw = read_u64(bytes, SLOT_ECC_STATUS)?;
    let ecc = match ecc_state {
        0 | 1 => {
            if (valid.0 & bit_mask(validity::ECC_COUNTERS)) != 0
                || (valid.0 & bit_mask(validity::ECC_RETIREMENT_THRESHOLD)) != 0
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
            if (valid.0 & bit_mask(validity::ECC_COUNTERS)) == 0 {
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
            let threshold = if (valid.0 & bit_mask(validity::ECC_RETIREMENT_THRESHOLD)) == 0 {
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
    Ok(ecc)
}

pub(super) fn decode_engine_utilization(
    bytes: &[u8],
    valid: (u64, u64),
) -> Result<[Option<u8>; crate::gpu::telemetry::MAX_GPU_ENGINES], SnapshotCodecError> {
    let mut engine_util_percent = [None; crate::gpu::telemetry::MAX_GPU_ENGINES];
    for (node, slot_value) in engine_util_percent.iter_mut().enumerate() {
        let byte = *bytes
            .get(OFF_ENGINE_UTIL + node)
            .ok_or(SnapshotCodecError::Truncated)?;
        let bit_set = (valid.1 & bit_mask(validity::ENGINE_UTIL_BASE + node as u32)) != 0;
        if bit_set {
            if byte > 100 {
                return Err(SnapshotCodecError::InvalidValue);
            }
            *slot_value = Some(byte);
        } else if byte != 0 {
            return Err(SnapshotCodecError::AbsentFieldNonZero);
        }
    }
    Ok(engine_util_percent)
}

pub(super) fn decode_pcie_gen(
    bytes: &[u8],
    valid: (u64, u64),
) -> Result<Option<PcieGen>, SnapshotCodecError> {
    let pcie_gen = if (valid.0 & bit_mask(validity::PCIE_GEN)) == 0 {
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
    Ok(pcie_gen)
}
