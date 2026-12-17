use nv_win_abi::{NtStatus, NvStatus};

use super::wire_layout::*;
use super::*;
use crate::gpu::chip_arch::ArchFamily;
use crate::gpu::ecc_report::EccReport;
use crate::gpu::nvml_policy_model::{policy_for, EccCounters, EccStatus, EccVolatility};
use crate::gpu::telemetry::{GpuTelemetrySnapshot, MemoryPoolUsage, MemoryUsage};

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
