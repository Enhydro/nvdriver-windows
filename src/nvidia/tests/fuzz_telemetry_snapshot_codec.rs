//! Deterministic robustness suite for the pure `telemetry_snapshot_codec`
//! module (PT-3) plus source pins that no fabricated legacy telemetry path
//! is revived. Offline `[V]` only; no hardware/VM/KMD execution.

#[path = "support/source_pins.rs"]
mod source_pins;

use nv_win_abi::NvStatus;
use nv_win_core::gpu::chip_arch::ArchFamily;
use nv_win_core::gpu::ecc_report::EccReport;
use nv_win_core::gpu::nvml_policy_model::{policy_for, EccCounters};
use nv_win_core::gpu::telemetry::{GpuTelemetrySnapshot, MemoryPoolUsage, MemoryUsage};
use nv_win_core::gpu::telemetry_snapshot_codec::decode::{
    decode_snapshot_response, DecodedSnapshotResponse,
};
use nv_win_core::gpu::telemetry_snapshot_codec::decode_sections::DECODED_SECTION_COUNT;
use nv_win_core::gpu::telemetry_snapshot_codec::encode::encode_snapshot_response;
use nv_win_core::gpu::telemetry_snapshot_codec::error::SnapshotRequestError;
use nv_win_core::gpu::telemetry_snapshot_codec::request::{
    encode_snapshot_refusal, encode_snapshot_request, parse_snapshot_request,
};
use nv_win_core::gpu::telemetry_snapshot_codec::snapshot_payload::{
    PolicyLimits, TelemetrySnapshotPayload,
};
use nv_win_core::gpu::telemetry_snapshot_codec::wire_layout::{
    GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE, GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE,
};

struct XorShift(u64);

impl XorShift {
    fn new(seed: u64) -> Self {
        Self(seed | 1)
    }
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn byte(&mut self) -> u8 {
        (self.next_u64() >> 32) as u8
    }
    fn below(&mut self, bound: usize) -> usize {
        (self.next_u64() % bound as u64) as usize
    }
}

#[test]
fn codec_wire_sections_are_registered() {
    let sections = DECODED_SECTION_COUNT;
    assert_eq!(sections, 5);
}

fn sample_payload() -> TelemetrySnapshotPayload {
    let mut snapshot = GpuTelemetrySnapshot {
        temperature_deci_c: Some(700),
        power_draw_mw: Some(200_000),
        power_limit_mw: Some(450_000),
        fan_rpm: Some(1_500),
        graphics_clock_khz: Some(2_400_000),
        memory_clock_khz: Some(10_500_000),
        pcie_link_speed_code: Some(4),
        pcie_link_width_lanes: Some(16),
        memory: Some(MemoryUsage {
            dedicated: Some(MemoryPoolUsage {
                capacity_bytes: 16 << 30,
                budget_bytes: 15 << 30,
                used_bytes: 2 << 30,
            }),
            shared: None,
        }),
        ..GpuTelemetrySnapshot::default()
    };
    snapshot.set_engine_utilization(1, 37).unwrap();
    snapshot.set_engine_utilization(2, 0).unwrap();
    TelemetrySnapshotPayload::from_snapshot(
        Some(ArchFamily::Ada),
        false,
        snapshot,
        &policy_for(ArchFamily::Ada),
        EccReport::reported(
            EccCounters {
                volatile_single_bit: 1,
                aggregate_double_bit: 1,
                ..EccCounters::default()
            },
            None,
        ),
    )
}

#[test]
fn fuzz_decode_rejects_or_returns_without_panicking() {
    let mut rng = XorShift::new(0x7E1E_0001);
    // Arbitrary short buffers for request/response decoders.
    for len in 0..=GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE + 32 {
        let mut buf = vec![0u8; len];
        for byte in &mut buf {
            *byte = rng.byte();
        }
        let _ = parse_snapshot_request(&buf);
        let _ = decode_snapshot_response(&buf);
    }

    let payload = sample_payload();
    let mut valid = [0u8; GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE];
    assert_eq!(
        encode_snapshot_response(&payload, &mut valid),
        Ok(GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE)
    );

    // Single-bit and single-byte mutations: never panic, and when decoding
    // succeeds the payload must satisfy the same encode/decode idempotence.
    for index in 0..GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE {
        for bit in 0..8u32 {
            let mut corrupted = valid;
            corrupted[index] ^= 1u8 << bit;
            if let Ok(decoded) = decode_snapshot_response(&corrupted) {
                match decoded {
                    DecodedSnapshotResponse::Snapshot(decoded_payload) => {
                        let mut reencoded = [0u8; GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE];
                        assert_eq!(
                            encode_snapshot_response(&decoded_payload, &mut reencoded),
                            Ok(GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE)
                        );
                        assert_eq!(
                            decode_snapshot_response(&reencoded),
                            Ok(DecodedSnapshotResponse::Snapshot(decoded_payload))
                        );
                    }
                    DecodedSnapshotResponse::Refused { .. } => {}
                }
            }
        }
        let mut randomized = valid;
        randomized[index] = rng.byte();
        let _ = decode_snapshot_response(&randomized);
    }

    // Random buffers that begin with the correct envelope still never panic.
    for _ in 0..4096 {
        let mut buf = [0u8; GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE];
        for byte in &mut buf {
            *byte = rng.byte();
        }
        buf[..4].copy_from_slice(&valid[..4]);
        buf[4..8].copy_from_slice(&valid[4..8]);
        buf[8..12].copy_from_slice(&valid[8..12]);
        buf[12..16].copy_from_slice(&NvStatus::OK.0.to_le_bytes());
        buf[16..20].copy_from_slice(&(424u32).to_le_bytes());
        let _ = decode_snapshot_response(&buf);
    }

    // Request encoder/decoder fuzz.
    for _ in 0..2048 {
        let len = rng.below(GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE + 8);
        let mut buf = vec![0u8; len];
        for byte in &mut buf {
            *byte = rng.byte();
        }
        let _ = parse_snapshot_request(&buf);
    }
    let mut req = [0u8; GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE];
    assert_eq!(
        encode_snapshot_request(&mut req),
        Ok(GET_TELEMETRY_SNAPSHOT_REQUEST_SIZE)
    );
    for index in 0..req.len() {
        let mut corrupted = req;
        corrupted[index] ^= 0x80;
        let _ = parse_snapshot_request(&corrupted);
    }
    let mut refusal = [0u8; 24];
    let err: SnapshotRequestError = parse_snapshot_request(&req[..11]).unwrap_err();
    assert_eq!(encode_snapshot_refusal(err, &mut refusal), Ok(24));
    assert_eq!(
        decode_snapshot_response(&refusal),
        Ok(DecodedSnapshotResponse::Refused {
            status: NvStatus::INVALID_ARGUMENT,
            supported_version: 1,
        })
    );
}

#[test]
fn fuzz_roundtrip_random_payloads() {
    let mut rng = XorShift::new(0x7E1E_0002);
    for _ in 0..512 {
        let opt = |rng: &mut XorShift| -> Option<u32> {
            if rng.next_u64() & 1 == 0 {
                None
            } else {
                Some(rng.next_u64() as u32)
            }
        };
        let mut snapshot = GpuTelemetrySnapshot {
            temperature_deci_c: opt(&mut rng),
            power_draw_mw: opt(&mut rng),
            power_limit_mw: opt(&mut rng),
            power_tenths_percent: opt(&mut rng),
            fan_rpm: opt(&mut rng),
            fan_duty_percent: opt(&mut rng),
            graphics_clock_khz: opt(&mut rng),
            memory_clock_khz: opt(&mut rng),
            max_memory_frequency_hz: if rng.next_u64() & 1 == 0 {
                None
            } else {
                Some(rng.next_u64())
            },
            max_memory_frequency_oc_hz: if rng.next_u64() & 1 == 0 {
                None
            } else {
                Some(rng.next_u64())
            },
            memory_bandwidth_bytes: if rng.next_u64() & 1 == 0 {
                None
            } else {
                Some(rng.next_u64())
            },
            pcie_bandwidth_bytes: if rng.next_u64() & 1 == 0 {
                None
            } else {
                Some(rng.next_u64())
            },
            fb_physical_kb: opt(&mut rng),
            fb_heap_free_kb: opt(&mut rng),
            gpu_util_percent: opt(&mut rng),
            memory_util_percent: opt(&mut rng),
            encode_util_percent: opt(&mut rng),
            decode_util_percent: opt(&mut rng),
            pcie_link_speed_code: (rng.next_u64() & 1 != 0).then_some((rng.next_u64() % 7) as u8),
            pcie_link_width_lanes: (rng.next_u64() & 1 != 0).then_some((rng.next_u64() % 33) as u8),
            memory: match rng.next_u64() % 4 {
                0 => None,
                1 => Some(MemoryUsage {
                    dedicated: Some(MemoryPoolUsage {
                        capacity_bytes: rng.next_u64(),
                        budget_bytes: rng.next_u64(),
                        used_bytes: rng.next_u64(),
                    }),
                    shared: None,
                }),
                2 => Some(MemoryUsage {
                    dedicated: None,
                    shared: Some(MemoryPoolUsage {
                        capacity_bytes: rng.next_u64(),
                        budget_bytes: rng.next_u64(),
                        used_bytes: rng.next_u64(),
                    }),
                }),
                _ => Some(MemoryUsage {
                    dedicated: Some(MemoryPoolUsage::default()),
                    shared: Some(MemoryPoolUsage::default()),
                }),
            },
            ..GpuTelemetrySnapshot::default()
        };
        for node in 0..16 {
            if rng.next_u64() & 1 == 0 {
                let percent = (rng.next_u64() % 101) as u8;
                snapshot.set_engine_utilization(node, percent).unwrap();
            }
        }
        let arch = match rng.next_u64() % 12 {
            0 => None,
            1 => Some(ArchFamily::Maxwell1),
            2 => Some(ArchFamily::Maxwell2),
            3 => Some(ArchFamily::Pascal),
            4 => Some(ArchFamily::Volta),
            5 => Some(ArchFamily::Turing),
            6 => Some(ArchFamily::Ampere),
            7 => Some(ArchFamily::Hopper),
            8 => Some(ArchFamily::Ada),
            9 => Some(ArchFamily::Blackwell1),
            10 => Some(ArchFamily::Blackwell2),
            _ => Some(ArchFamily::Rubin),
        };
        let ecc = match rng.next_u64() % 4 {
            0 => EccReport::Unsupported,
            1 => EccReport::Unavailable,
            2 => EccReport::reported(
                EccCounters {
                    volatile_single_bit: rng.next_u64(),
                    volatile_double_bit: 0,
                    aggregate_single_bit: rng.next_u64(),
                    aggregate_double_bit: 0,
                },
                None,
            ),
            _ => EccReport::reported(
                EccCounters {
                    volatile_single_bit: rng.next_u64(),
                    volatile_double_bit: 1 + (rng.next_u64() % 3),
                    aggregate_single_bit: rng.next_u64(),
                    aggregate_double_bit: 1 + (rng.next_u64() % 3),
                },
                (rng.next_u64() & 1 != 0).then_some(1 + (rng.next_u64() % 32) as u32),
            ),
        };
        let payload = TelemetrySnapshotPayload {
            arch,
            identity_missing: rng.next_u64() & 1 != 0,
            snapshot,
            throttle_mask: (rng.next_u64() & 1 != 0).then_some(rng.next_u64()),
            effective_power_limit_mw: opt(&mut rng),
            pcie_gen: if rng.next_u64() & 1 == 0 {
                None
            } else {
                Some(match rng.next_u64() % 5 {
                    0 => nv_win_core::gpu::nvml_policy_model::PcieGen::Gen1,
                    1 => nv_win_core::gpu::nvml_policy_model::PcieGen::Gen2,
                    2 => nv_win_core::gpu::nvml_policy_model::PcieGen::Gen3,
                    3 => nv_win_core::gpu::nvml_policy_model::PcieGen::Gen4,
                    _ => nv_win_core::gpu::nvml_policy_model::PcieGen::Gen5,
                })
            },
            pcie_bandwidth_gbit_s: opt(&mut rng),
            policy: PolicyLimits {
                graphics_max_khz: opt(&mut rng),
                memory_max_khz: opt(&mut rng),
                sm_max_khz: opt(&mut rng),
                video_max_khz: opt(&mut rng),
                power_min_mw: opt(&mut rng),
                power_default_mw: opt(&mut rng),
                power_max_mw: opt(&mut rng),
                thermal_slowdown_deci_c: opt(&mut rng),
                thermal_shutdown_deci_c: opt(&mut rng),
                thermal_acoustic_deci_c: opt(&mut rng),
                max_pcie_gen: if rng.next_u64() & 1 == 0 {
                    None
                } else {
                    Some(nv_win_core::gpu::nvml_policy_model::PcieGen::Gen3)
                },
            },
            ecc,
        };
        let mut bytes = [0u8; GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE];
        assert_eq!(
            encode_snapshot_response(&payload, &mut bytes),
            Ok(GET_TELEMETRY_SNAPSHOT_RESPONSE_SIZE)
        );
        assert_eq!(
            decode_snapshot_response(&bytes),
            Ok(DecodedSnapshotResponse::Snapshot(payload))
        );
    }
}

#[test]
fn source_pin_legacy_telemetry_controls_remain_refused() {
    let controls = source_pins::source("src/nvidia/src/rmapi/controls.rs");
    let start = controls
        .find("cmd::NV2080_CTRL_CMD_ECC_GET_AGGREGATE_ERROR_COUNTS => {")
        .expect("ECC arm missing");
    let end = controls[start..]
        .find("cmd::NV90F1_CTRL_CMD_VASPACE_GET_GMMU_FORMAT")
        .expect("next arm missing");
    assert!(controls[start..start + end].contains("NvStatus::NOT_SUPPORTED"));

    let mod_rs = source_pins::source("src/nvidia/src/rmapi/mod.rs");
    let telemetry_arm_start = mod_rs
        .find("esc_id::KMD_NVML_GET_TELEMETRY => {")
        .expect("legacy telemetry arm missing");
    let tail = &mod_rs[telemetry_arm_start..];
    let next_arm = tail[1..]
        .find("\n            esc_id::")
        .expect("next legacy arm missing")
        + 1;
    let arm = &tail[..next_arm];
    assert!(
        arm.contains("Err(NvStatus::NOT_SUPPORTED)"),
        "legacy KMD_NVML_GET_TELEMETRY must stay refused"
    );
    assert!(
        !arm.contains("NvStatus::OK"),
        "legacy KMD_NVML_GET_TELEMETRY must not return fabricated OK"
    );

    let utilization_arm_start = mod_rs
        .find("esc_id::KMD_NVML_GET_UTILIZATION => {")
        .expect("legacy utilization arm missing");
    let util_tail = &mod_rs[utilization_arm_start..];
    let util_next = util_tail[1..]
        .find("\n            esc_id::")
        .expect("next utilization arm missing")
        + 1;
    assert!(util_tail[..util_next].contains("Err(NvStatus::NOT_SUPPORTED)"));
}
