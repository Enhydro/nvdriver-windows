use super::*;
use crate::gpu::chip_arch::BootId;
use crate::gpu::gsp_rpc::GspAbiVersion;

fn ampere(boot42: u32) -> Option<ProbedIdentity> {
    Some(ProbedIdentity {
        boot0: 0,
        boot42,
        boot_id: BootId::decode(0, boot42),
        arch_family: ArchFamily::Ampere,
        gsp_abi: GspAbiVersion::R620,
        gsp_firmware: Some("gsp_ga10x.bin"),
    })
}

#[test]
fn ga104_is_not_reported_as_ga102_rtx_3090() {
    // PMC_BOOT_42 read from a live RTX 3070 (GA104 rev A1) in a VFIO VM: 0x174a1000.
    let s = chip_specs(ampere(0x174a_1000));
    assert_eq!(s.short_name, b"GA104\0");
    assert_eq!(s.name, b"NVIDIA GeForce RTX 3070\0");
    assert_eq!(s.pci_device_id, 0x2484);
    assert_eq!(
        (s.vram_mb, s.bus_width_bits, s.sm_count),
        (8 * 1024, 256, 46)
    );
    assert_eq!((s.cc_major, s.cc_minor), (8, 6));
}

#[test]
fn t5_telemetry_controls_refuse_without_live_source() {
    // T5 (spec §6): every telemetry control with no live source in
    // the local dispatcher must return NOT_SUPPORTED and leave the
    // params untouched, for any identity (including none). The
    // pre-T5 handlers wrote fabricated constants here (38 C, 1 %
    // util, P0, per-chip power, 30 %/1200 RPM fan, ECC OK zeros);
    // the sentinel fill proves no value is written now.
    let cases: &[(u32, usize)] = &[
        (cmd::NV2080_CTRL_CMD_THERMAL_GET_TEMPERATURE, 8),
        (cmd::NV2080_CTRL_CMD_THERMAL_SYSTEM_EXECUTE_V2, 8),
        (cmd::NV2080_CTRL_CMD_PERF_GET_CURRENT_PSTATE, 4),
        (cmd::NV2080_CTRL_CMD_PERF_GET_UTILIZATION, 16),
        (cmd::NV2080_CTRL_CMD_PMGR_PWR_MONITOR_GET_STATUS, 12),
        (cmd::NV2080_CTRL_CMD_PMGR_PWR_POLICY_LIMIT_GET, 12),
        (cmd::NV2080_CTRL_CMD_FAN_COOLER_GET_STATUS, 8),
        (cmd::NV2080_CTRL_CMD_ECC_GET_AGGREGATE_ERROR_COUNTS, 16),
        (cmd::NV2080_CTRL_CMD_CLK_GET_INFO, 12),
        (cmd::NV2080_CTRL_CMD_CLK_GET_PSTATES2_INFO, 12),
    ];
    for identity in [ampere(0x174a_1000), None] {
        for &(control, len) in cases {
            let mut params = [0xaau8; 16];
            assert_eq!(
                dispatch_rm_control(identity, control, &mut params[..len]),
                NvStatus::NOT_SUPPORTED,
                "control {control:#010x} identity={identity:?}"
            );
            assert_eq!(
                params, [0xaau8; 16],
                "control {control:#010x} must not write fabricated params"
            );
        }
    }
    // Undersized params still fail closed on shape, not data (the
    // ECC arm has no minimum-length check and refuses at any size).
    for &(control, len) in cases {
        let mut short = [0xaau8; 16];
        if len <= 4 || control == cmd::NV2080_CTRL_CMD_ECC_GET_AGGREGATE_ERROR_COUNTS {
            continue;
        }
        assert_eq!(
            dispatch_rm_control(ampere(0x174a_1000), control, &mut short[..4]),
            NvStatus::INVALID_ARGUMENT,
            "control {control:#010x} short params"
        );
    }
    // Pointer-bearing 16-byte CLK_GET_INFO shape (listSize > 0) must
    // refuse NOT_SUPPORTED without touching params or returning an
    // empty-list OK.
    let mut clk_list = [0xaau8; 16];
    clk_list[4..8].copy_from_slice(&2u32.to_le_bytes());
    let clk_before = clk_list;
    assert_eq!(
        dispatch_rm_control(
            ampere(0x174a_1000),
            cmd::NV2080_CTRL_CMD_CLK_GET_INFO,
            &mut clk_list
        ),
        NvStatus::NOT_SUPPORTED
    );
    assert_eq!(clk_list, clk_before);
}

#[test]
fn ga102_and_ga100_keep_their_specs() {
    let ga102 = chip_specs(ampere(0x172a_1000)); // arch 0x17, impl 2
    assert_eq!(ga102.short_name, b"GA102\0");
    let ga100 = chip_specs(ampere(0x170a_1000)); // arch 0x17, impl 0
    assert_eq!(ga100.short_name, b"GA100\0");
}
