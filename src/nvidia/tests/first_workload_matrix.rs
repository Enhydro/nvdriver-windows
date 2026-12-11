//! Per-architecture workload matrix (P-GEM-11). Evidence `[V]` offline only:
//! fixed fixtures, deterministic replay, no hardware.
//!
//! Pins, for one arch per family, the firmware path selection, page-table
//! format, PMC register selection, doorbell mechanism, and runlist
//! vocabulary from the existing models; executes the GSP path (Ampere) and
//! the Pre-GSP path (Pascal/Volta/Turing, Pascal first as the GTX 1070
//! target); and proves Maxwell fails closed exactly at the MMU-v1 gap.

use nv_win_core::gpu::bar_engine_init_model::PmcRegister;
use nv_win_core::gpu::chip_arch::{ArchFamily, MmuFormat};
use nv_win_core::gpu::first_workload_model::{
    arch_capability, first_workload_pre_gsp, run_pre_gsp_tdr_path, run_workload, WorkloadBuffers,
    WorkloadOutcome, WorkloadStage,
};
use nv_win_core::gpu::pre_gsp_exec_model::{PreGspBringupPlan, PreGspProfile, PreGspStep};

fn is_usermode_doorbell(plan: &PreGspBringupPlan) -> bool {
    plan.as_slice().iter().any(|s| {
        matches!(
            s,
            PreGspStep::ArmDoorbell {
                is_usermode: true,
                ..
            }
        )
    })
}

fn has_runlist_write(plan: &PreGspBringupPlan) -> bool {
    plan.as_slice()
        .iter()
        .any(|s| matches!(s, PreGspStep::WriteRunlistDword { .. }))
}

#[test]
fn matrix_arch_invariants_from_existing_models() {
    // (arch, pre_gsp_ok, mmu, legacy_pmc, usermode_doorbell)
    let rows = [
        (ArchFamily::Maxwell2, true, MmuFormat::Ver1, true, false),
        (ArchFamily::Pascal, true, MmuFormat::Ver2, true, false),
        (ArchFamily::Volta, true, MmuFormat::Ver2, true, true),
        (ArchFamily::Turing, true, MmuFormat::Ver2, true, true),
        (ArchFamily::Ampere, false, MmuFormat::Ver2, false, false),
        (ArchFamily::Ada, false, MmuFormat::Ver2, false, false),
        (ArchFamily::Blackwell1, false, MmuFormat::Ver3, false, false),
    ];
    for (arch, pre_gsp_ok, mmu, legacy_pmc, usermode) in rows {
        let cap = arch_capability(arch);
        assert_eq!(cap.pre_gsp_supported, pre_gsp_ok, "{arch:?}");
        assert_eq!(cap.mmu, mmu, "{arch:?}");
        assert_eq!(
            PreGspProfile::from_arch_family(arch).is_ok(),
            pre_gsp_ok,
            "{arch:?}"
        );
        assert_eq!(arch.mmu_format(), mmu, "{arch:?}");
        let legacy = matches!(PmcRegister::for_arch(arch), PmcRegister::Legacy);
        assert_eq!(legacy, legacy_pmc, "{arch:?}");
        if pre_gsp_ok {
            let profile = PreGspProfile::from_arch_family(arch).unwrap();
            assert_eq!(profile.mmu_format(), mmu, "{arch:?}");
            assert_eq!(profile.uses_usermode_doorbell(), usermode, "{arch:?}");
            assert_eq!(profile.subcontext_capable(), usermode, "{arch:?}");
        }
    }
    // GSP-RM viability per the capability table.
    for arch in [
        ArchFamily::Turing,
        ArchFamily::Ampere,
        ArchFamily::Ada,
        ArchFamily::Blackwell1,
        ArchFamily::Blackwell2,
    ] {
        assert!(arch_capability(arch).gsp_viable, "{arch:?}");
    }
    for arch in [
        ArchFamily::Maxwell1,
        ArchFamily::Maxwell2,
        ArchFamily::Pascal,
        ArchFamily::Volta,
    ] {
        assert!(!arch_capability(arch).gsp_viable, "{arch:?}");
    }
}

#[test]
fn matrix_pre_gsp_plans_carry_runlist_and_doorbell() {
    for (arch, usermode) in [
        (ArchFamily::Pascal, false),
        (ArchFamily::Volta, true),
        (ArchFamily::Turing, true),
    ] {
        let mut plan = PreGspBringupPlan::empty();
        plan.build(&nv_win_core::gpu::first_workload_model::pre_gsp_config_for(
            arch,
        ))
        .unwrap();
        assert!(plan.len > 0, "{arch:?}");
        assert!(has_runlist_write(&plan), "{arch:?}");
        assert_eq!(is_usermode_doorbell(&plan), usermode, "{arch:?}");
    }
}

#[test]
fn matrix_pascal_completes_fence_verified_without_byte_copy() {
    // GTX 1070 target first: full 10 stages, fence verified, no CE transfer.
    let mut buf = WorkloadBuffers::new();
    match first_workload_pre_gsp(&mut buf, ArchFamily::Pascal, None).unwrap() {
        WorkloadOutcome::Completed(rep) => {
            assert_eq!(rep.stage_count, WorkloadStage::ORDER.len());
            assert_eq!(rep.fence_id, 0x1001);
            assert!(rep.gp_entries_executed >= 1);
            assert_eq!(rep.irq_dpc_events, 1);
            assert!(rep.hw_queue_handle >= 0x1000);
            assert!(rep.dma_spans >= 1);
            assert!(rep.compute_words > 0);
            assert!(rep.graphics_words > 0);
            assert!(!rep.transfer_verified);
            assert_eq!(rep.bytes_copied, 0);
            assert!(!rep.fill_verified);
            assert!(rep.pre_gsp_steps > 0);
            assert!(!rep.pre_gsp_usermode_doorbell);
            assert_eq!(rep.rollback.undone_len, 0);
            assert_eq!(rep.rollback.gsp_handles_left, 0);
            assert_eq!(rep.rollback.hw_queues_left, 0);
            assert!(!rep.rollback.vidmm_alloc_live);
        }
        WorkloadOutcome::FaultRolledBack { .. } => panic!("unexpected fault"),
    }
}

#[test]
fn matrix_volta_turing_complete_with_usermode_doorbell() {
    for arch in [ArchFamily::Volta, ArchFamily::Turing] {
        let mut buf = WorkloadBuffers::new();
        match first_workload_pre_gsp(&mut buf, arch, None).unwrap() {
            WorkloadOutcome::Completed(rep) => {
                assert_eq!(rep.fence_id, 0x1001);
                assert!(rep.pre_gsp_steps > 0);
                assert!(rep.pre_gsp_usermode_doorbell, "{arch:?}");
                assert!(!rep.transfer_verified);
            }
            WorkloadOutcome::FaultRolledBack { .. } => panic!("unexpected fault {arch:?}"),
        }
    }
}

#[test]
fn matrix_maxwell_fails_closed_at_gmmu_map() {
    for arch in [ArchFamily::Maxwell1, ArchFamily::Maxwell2] {
        let mut buf = WorkloadBuffers::new();
        let err = first_workload_pre_gsp(&mut buf, arch, None).unwrap_err();
        assert_eq!(
            err,
            nv_win_core::gpu::first_workload_model::WorkloadError::UnsupportedPath(
                WorkloadStage::GmmuMap
            ),
            "{arch:?}"
        );
        // A fault injected before the gap still rolls back the prefix.
        let mut buf2 = WorkloadBuffers::new();
        match first_workload_pre_gsp(&mut buf2, arch, Some(WorkloadStage::ChannelBringup)).unwrap()
        {
            WorkloadOutcome::FaultRolledBack { stage, rollback } => {
                assert_eq!(stage, WorkloadStage::ChannelBringup);
                assert_eq!(
                    rollback.undone_slice(),
                    &[WorkloadStage::VidmmAlloc, WorkloadStage::SegmentPlan]
                );
                assert_eq!(rollback.gsp_handles_left, 0);
                assert!(!rollback.vidmm_alloc_live);
            }
            WorkloadOutcome::Completed(_) => panic!("Maxwell must not complete"),
        }
    }
}

#[test]
fn matrix_gsp_unsupported_arch_rejected_at_channel_bringup() {
    let mut buf = WorkloadBuffers::new();
    let err = first_workload_pre_gsp(&mut buf, ArchFamily::Ampere, None).unwrap_err();
    assert_eq!(
        err,
        nv_win_core::gpu::first_workload_model::WorkloadError::UnsupportedPath(
            WorkloadStage::ChannelBringup
        )
    );
}

#[test]
fn matrix_gsp_path_stays_byte_verified_on_ampere() {
    assert!(arch_capability(ArchFamily::Ampere).byte_copy_verified);
    let mut buf = WorkloadBuffers::new();
    match run_workload(&mut buf, None).unwrap() {
        WorkloadOutcome::Completed(rep) => {
            assert!(rep.transfer_verified);
            assert_eq!(rep.bytes_copied, 4096);
            assert_eq!(rep.pre_gsp_steps, 0);
        }
        WorkloadOutcome::FaultRolledBack { .. } => panic!("unexpected fault"),
    }
}

#[test]
fn matrix_pre_gsp_fault_loop_and_determinism() {
    // Same ordering + rollback guarantees as the GSP path, on Pascal.
    for (k, stage) in WorkloadStage::ORDER.iter().copied().enumerate() {
        let mut buf = WorkloadBuffers::new();
        match first_workload_pre_gsp(&mut buf, ArchFamily::Pascal, Some(stage)).unwrap() {
            WorkloadOutcome::FaultRolledBack {
                stage: got,
                rollback,
            } => {
                assert_eq!(got, stage);
                assert_eq!(rollback.undone_len, k);
            }
            WorkloadOutcome::Completed(_) => panic!("fault at {stage:?} did not fire"),
        }
    }
    let mut a = WorkloadBuffers::new();
    let mut b = WorkloadBuffers::new();
    assert_eq!(
        first_workload_pre_gsp(&mut a, ArchFamily::Pascal, None).unwrap(),
        first_workload_pre_gsp(&mut b, ArchFamily::Pascal, None).unwrap()
    );
}

#[test]
fn matrix_pre_gsp_tdr_path_recovers() {
    let mut buf = WorkloadBuffers::new();
    let rep = run_pre_gsp_tdr_path(&mut buf, ArchFamily::Pascal).unwrap();
    assert!(rep.hung_detected);
    assert!(rep.tdr_steps >= 8);
    assert_eq!(rep.recovered_fence, 0x3002);
    assert!(rep.lifecycle_roundtrip);

    let mut buf = WorkloadBuffers::new();
    let err = run_pre_gsp_tdr_path(&mut buf, ArchFamily::Maxwell2).unwrap_err();
    assert_eq!(
        err,
        nv_win_core::gpu::first_workload_model::WorkloadError::UnsupportedPath(
            WorkloadStage::GmmuMap
        )
    );
}
