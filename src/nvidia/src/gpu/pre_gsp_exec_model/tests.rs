use super::*;
use crate::gpu::ada_tensor_unlock::{
    TURING_FEAT_PLM, TURING_SM_SPEED_SELECT_0, TURING_SM_SPEED_SELECT_1,
};

fn base_cfg(family: ArchFamily) -> PreGspBringupConfig {
    let arch_num = match family {
        ArchFamily::Maxwell2 => 0x12,
        ArchFamily::Pascal => 0x13,
        ArchFamily::Volta => 0x14,
        ArchFamily::Turing => 0x16,
        _ => 0x1b,
    };
    PreGspBringupConfig {
        family,
        boot0: 0,
        boot42: arch_num << 24,
        chid: 5,
        runlist_id: 2,
        runqueue: 0,
        inst_pa: 0x0001_0000,
        inst_aperture: Aperture::Video,
        pdb_pa: 0x0002_0000,
        pdb_aperture: Aperture::SystemCoherent,
        va_limit: 1u64 << 40,
        big_page_64k: true,
        userd_pa: 0x0003_0000,
        userd_aperture: Aperture::SystemCoherent,
        gpfifo_gpu_va: 0x0001_0000_0000 & ((1u64 << 40) - 1) | 0x0020_0000,
        gpfifo_bytes: 512,
        runlist_pa: 0x0004_0000,
        runlist_aperture: Aperture::Video,
        privileged: true,
        enable_turing_tensor_unlock: true,
    }
}

#[test]
fn test_inst_mem_pdb_v1_vs_v2_and_subcontext() {
    let mut out = [PreGspRegWrite::empty(); MAX_PRE_GSP_WRITE_LIST];

    // Maxwell MMU v1: NO bit 10, HAS bit 11 (64K), coherent target=2 + volatile bit 2 = 0x806
    let maxwell = InstMemPdbConfig {
        mmu_format: MmuFormat::Ver1,
        subcontext_capable: false,
        pdb_pa: 0x0002_0000,
        pdb_aperture: Aperture::SystemCoherent,
        va_limit: 1u64 << 40,
        big_page_64k: true,
        fault_replay_tex: false,
        fault_replay_gcc: false,
        enable_ats: false,
        pasid: 0,
    };
    let n1 = encode_inst_pdb_writes(&maxwell, &mut out).unwrap();
    assert_eq!(n1, 4);
    assert_eq!(
        out[0],
        PreGspRegWrite {
            offset: 0x0200,
            value: 0x0002_0806
        }
    );
    assert_eq!(
        out[1],
        PreGspRegWrite {
            offset: 0x0204,
            value: 0
        }
    );
    assert_eq!(
        out[2],
        PreGspRegWrite {
            offset: 0x0208,
            value: 0xffff_ffff
        }
    );
    assert_eq!(
        out[3],
        PreGspRegWrite {
            offset: 0x020c,
            value: 0x00ff
        }
    );

    // Volta/Turing MMU v2 + Subcontext: sets bit 10 (VER2=0x400), ATS/PASID at 0x21c, sc 0 at 0x2a0
    let volta = InstMemPdbConfig {
        mmu_format: MmuFormat::Ver2,
        subcontext_capable: true,
        pdb_pa: 0x0010_0000,
        pdb_aperture: Aperture::Video,
        va_limit: 1u64 << 49,
        big_page_64k: true,
        fault_replay_tex: true,
        fault_replay_gcc: true,
        enable_ats: true,
        pasid: 0x1234,
    };
    let n2 = encode_inst_pdb_writes(&volta, &mut out).unwrap();
    assert_eq!(n2, 7);
    // bits: BIT(4)|BIT(5)|BIT(10)|BIT(11) = 0x10 + 0x20 + 0x400 + 0x800 = 0x0c30
    assert_eq!(
        out[0],
        PreGspRegWrite {
            offset: 0x0200,
            value: 0x0010_0c30
        }
    );
    assert_eq!(
        out[4],
        PreGspRegWrite {
            offset: 0x021c,
            value: 0x8000_1234
        }
    );
    assert_eq!(
        out[5],
        PreGspRegWrite {
            offset: 0x02a0,
            value: 0x0010_0c30
        }
    );
}

#[test]
fn test_ramfc_and_runlist_encoding_maxwell_pascal_volta_turing() {
    let mut writes = [PreGspRegWrite::empty(); MAX_PRE_GSP_WRITE_LIST];

    let max_n = encode_ramfc_init_writes(
        &RamfcConfig {
            profile: PreGspProfile::Maxwell,
            chid: 7,
            userd_pa: 0x0003_0000,
            userd_aperture: Aperture::SystemCoherent,
            gpfifo_gpu_va: 0x0020_0000,
            gpfifo_bytes: 512, // 64 entries => log2=6
            devm: 0xfff,
            privileged: true,
        },
        &mut writes,
    )
    .unwrap();
    assert_eq!(max_n, 15);
    assert!(writes[..max_n].contains(&PreGspRegWrite {
        offset: 0x030,
        value: 0xffff_f902
    }));
    assert!(writes[..max_n].contains(&PreGspRegWrite {
        offset: 0x04c,
        value: 6 << 16
    }));
    assert!(writes[..max_n].contains(&PreGspRegWrite {
        offset: 0x0e8,
        value: 7
    }));

    let vol_n = encode_ramfc_init_writes(
        &RamfcConfig {
            profile: PreGspProfile::Volta,
            chid: 9,
            userd_pa: 0x0003_0000,
            userd_aperture: Aperture::Video,
            gpfifo_gpu_va: 0x0020_0000,
            gpfifo_bytes: 1024, // 128 entries => log2=7
            devm: 0xfff,
            privileged: true,
        },
        &mut writes,
    )
    .unwrap();
    assert_eq!(vol_n, 12);
    assert!(writes[..vol_n].contains(&PreGspRegWrite {
        offset: 0x030,
        value: 0x7fff_f902
    }));
    assert!(writes[..vol_n].contains(&PreGspRegWrite {
        offset: 0x04c,
        value: 7 << 16
    }));
    assert!(writes[..vol_n].contains(&PreGspRegWrite {
        offset: 0x0f4,
        value: 0x0000_1100
    }));

    // Runlist formats: GM107 (8B), GP100 (8B + runq<<14), GV100/TU102 (16B)
    let r_max =
        encode_runlist_entry(PreGspProfile::Maxwell, 5, 1, 0x0010_0000, 0x0020_0000).unwrap();
    assert_eq!(r_max, EncodedRunlistEntry::Words2([5, 0x100]));

    let r_pas =
        encode_runlist_entry(PreGspProfile::Pascal, 5, 1, 0x0010_0000, 0x0020_0000).unwrap();
    assert_eq!(r_pas, EncodedRunlistEntry::Words2([5 | (1 << 14), 0x100]));

    let r_vol = encode_runlist_entry(PreGspProfile::Volta, 5, 1, 0x0010_0000, 0x0020_0000).unwrap();
    assert_eq!(
        r_vol,
        EncodedRunlistEntry::Words4([0x0020_0002, 0, 0x0010_0005, 0])
    );
}

#[test]
fn test_full_pre_gsp_bringup_plans_and_unlock_parity() {
    for family in [
        ArchFamily::Maxwell2,
        ArchFamily::Pascal,
        ArchFamily::Volta,
        ArchFamily::Turing,
    ] {
        let mut plan = PreGspBringupPlan::empty();
        let cfg = base_cfg(family);
        plan.build(&cfg).unwrap();
        assert_eq!(plan.unlocks.verify_no_locks(), Ok(()));

        let steps = plan.as_slice();
        assert!(steps.len() >= 25);

        // First step verifies chip identity & unlock policy
        assert!(matches!(
            steps[0],
            PreGspStep::VerifyIdentityAndUnlocks { .. }
        ));

        // Turing fallback includes SM Speed-Select FP32 unlock writes + (runlist<<16)|chid doorbell
        if family == ArchFamily::Turing {
            assert!(steps.contains(&PreGspStep::UnlockTuringTensorReg {
                offset: TURING_FEAT_PLM,
                value: PLM_WRITE_LEVEL0_ENABLE,
            }));
            assert!(steps.contains(&PreGspStep::UnlockTuringTensorReg {
                offset: TURING_SM_SPEED_SELECT_0,
                value: SS0_FULL_RATE,
            }));
            assert!(steps.contains(&PreGspStep::UnlockTuringTensorReg {
                offset: TURING_SM_SPEED_SELECT_1,
                value: SS1_FULL_RATE,
            }));
            assert_eq!(
                steps[steps.len() - 1],
                PreGspStep::ArmDoorbell {
                    is_usermode: true,
                    offset: NV_USERMODE_NOTIFY_CHANNEL_PENDING,
                    token: (u32::from(cfg.runlist_id) << 16) | u32::from(cfg.chid),
                }
            );
        } else if family == ArchFamily::Volta {
            assert_eq!(
                steps[steps.len() - 1],
                PreGspStep::ArmDoorbell {
                    is_usermode: true,
                    offset: NV_USERMODE_NOTIFY_CHANNEL_PENDING,
                    token: u32::from(cfg.chid),
                }
            );
        } else {
            assert_eq!(
                steps[steps.len() - 1],
                PreGspStep::ArmDoorbell {
                    is_usermode: false,
                    offset: USERD_GP_PUT as u32,
                    token: 0,
                }
            );
        }

        // Verify NV_PFIFO_RUNLIST_SUBMIT precedes doorbell
        let submit_pos = steps
            .iter()
            .position(|s| {
                matches!(
                    s,
                    PreGspStep::MmioWrite32 {
                        reg_offset: NV_PFIFO_RUNLIST_SUBMIT,
                        ..
                    }
                )
            })
            .unwrap();
        assert!(submit_pos < steps.len() - 1);
    }
}

#[test]
fn test_rejects_gsp_only_archs_mismatches_and_bad_args() {
    let mut plan = PreGspBringupPlan::empty();
    for unsupported in [
        ArchFamily::Ampere,
        ArchFamily::Ada,
        ArchFamily::Hopper,
        ArchFamily::Blackwell1,
        ArchFamily::Blackwell2,
        ArchFamily::Rubin,
    ] {
        let mut cfg = base_cfg(ArchFamily::Turing);
        cfg.family = unsupported;
        cfg.boot42 = 0;
        assert_eq!(plan.build(&cfg), Err(PreGspError::UnsupportedArchitecture));
    }

    // Boot42 mismatch rejected
    let mut mismatch = base_cfg(ArchFamily::Pascal);
    mismatch.boot42 = 0x140 << 20; // Volta boot42
    assert_eq!(plan.build(&mismatch), Err(PreGspError::BootIdMismatch));

    // Peer aperture & unaligned PDB rejected
    let mut out = [PreGspRegWrite::empty(); MAX_PRE_GSP_WRITE_LIST];
    assert_eq!(
        encode_inst_pdb_writes(
            &InstMemPdbConfig {
                mmu_format: MmuFormat::Ver2,
                subcontext_capable: false,
                pdb_pa: 0x1001,
                pdb_aperture: Aperture::Video,
                va_limit: 1u64 << 40,
                big_page_64k: true,
                fault_replay_tex: false,
                fault_replay_gcc: false,
                enable_ats: false,
                pasid: 0,
            },
            &mut out
        ),
        Err(PreGspError::AddressOutOfRange)
    );

    // Determinism check
    let mut plan_a = PreGspBringupPlan::empty();
    let mut plan_b = PreGspBringupPlan::empty();
    let cfg = base_cfg(ArchFamily::Volta);
    plan_a.build(&cfg).unwrap();
    plan_b.build(&cfg).unwrap();
    assert_eq!(plan_a.as_slice(), plan_b.as_slice());
}
