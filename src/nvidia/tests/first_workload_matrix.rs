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
    arch_capability, first_workload_gsp_arch, first_workload_pre_gsp, gpu_va_bits_for_arch,
    run_pre_gsp_tdr_path, run_workload, submit_kind_for_arch, SubmitKind, WorkloadBuffers,
    WorkloadError, WorkloadOutcome, WorkloadStage,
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
    // VA widths from the open nouveau VMM page tables (40/47/49/57); Ada
    // and Rubin are unpinned and fail closed.
    assert_eq!(gpu_va_bits_for_arch(ArchFamily::Maxwell2), Some(40));
    assert_eq!(gpu_va_bits_for_arch(ArchFamily::Pascal), Some(47));
    assert_eq!(gpu_va_bits_for_arch(ArchFamily::Volta), Some(47));
    assert_eq!(gpu_va_bits_for_arch(ArchFamily::Turing), Some(47));
    assert_eq!(gpu_va_bits_for_arch(ArchFamily::Ampere), Some(49));
    assert_eq!(gpu_va_bits_for_arch(ArchFamily::Hopper), Some(57));
    assert_eq!(gpu_va_bits_for_arch(ArchFamily::Blackwell1), Some(57));
    assert_eq!(gpu_va_bits_for_arch(ArchFamily::Ada), None);
    assert_eq!(gpu_va_bits_for_arch(ArchFamily::Rubin), None);
    // Byte-verified copies: everywhere a CE transfer executes with an
    // arch-correct class (Maxwell..Ampere pre-GSP/GSP, Hopper GSP).
    for arch in [
        ArchFamily::Maxwell1,
        ArchFamily::Maxwell2,
        ArchFamily::Pascal,
        ArchFamily::Volta,
        ArchFamily::Turing,
        ArchFamily::Ampere,
        ArchFamily::Hopper,
    ] {
        assert!(arch_capability(arch).byte_copy_verified, "{arch:?}");
    }
    for arch in [
        ArchFamily::Ada,
        ArchFamily::Blackwell1,
        ArchFamily::Blackwell2,
    ] {
        assert!(!arch_capability(arch).byte_copy_verified, "{arch:?}");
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

fn boxed_buffers() -> Box<WorkloadBuffers> {
    // ~530 KiB fixture: heap-allocate so the 2 MiB default test-thread
    // stacks never overflow; the driver model itself stays heap-free.
    Box::new(WorkloadBuffers::new())
}

#[test]
fn matrix_pascal_completes_with_byte_verified_copy() {
    // GTX 1070 target first: full 10 stages, arch-correct 0xC0B5 CE copy
    // verified byte-for-byte, 47-bit VA window enforced.
    let mut buf = boxed_buffers();
    match first_workload_pre_gsp(&mut buf, ArchFamily::Pascal, None).unwrap() {
        WorkloadOutcome::Completed(rep) => {
            assert_eq!(rep.stage_count, WorkloadStage::ORDER.len());
            assert_eq!(rep.fence_id, 0x1001);
            assert!(rep.gp_entries_executed >= 2);
            assert_eq!(rep.irq_dpc_events, 1);
            assert!(rep.hw_queue_handle >= 0x1000);
            assert!(rep.dma_spans >= 1);
            assert!(rep.compute_words > 0);
            assert!(rep.graphics_words > 0);
            assert!(rep.transfer_verified);
            assert_eq!(rep.bytes_copied, 4096);
            assert!(rep.fill_verified);
            assert_eq!(rep.mapped_mmu, Some(MmuFormat::Ver2));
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
        let mut buf = boxed_buffers();
        match first_workload_pre_gsp(&mut buf, arch, None).unwrap() {
            WorkloadOutcome::Completed(rep) => {
                assert_eq!(rep.fence_id, 0x1001);
                assert!(rep.pre_gsp_steps > 0);
                assert!(rep.pre_gsp_usermode_doorbell, "{arch:?}");
                assert!(rep.transfer_verified, "{arch:?}");
                assert_eq!(rep.bytes_copied, 4096, "{arch:?}");
                assert_eq!(rep.mapped_mmu, Some(MmuFormat::Ver2), "{arch:?}");
            }
            WorkloadOutcome::FaultRolledBack { .. } => panic!("unexpected fault {arch:?}"),
        }
    }
}

#[test]
fn matrix_maxwell_completes_via_v1_mapping() {
    // Maxwell maps the upload through the v1 page tables (walk-verified,
    // valid bit pinned) and executes an arch-correct 0xB0B5 Copy Engine
    // transfer through the sim transport: fence + bytes verified.
    for arch in [ArchFamily::Maxwell1, ArchFamily::Maxwell2] {
        let mut buf = boxed_buffers();
        match first_workload_pre_gsp(&mut buf, arch, None).unwrap() {
            WorkloadOutcome::Completed(rep) => {
                assert_eq!(rep.stage_count, WorkloadStage::ORDER.len(), "{arch:?}");
                assert_eq!(rep.fence_id, 0x1001, "{arch:?}");
                assert!(rep.gp_entries_executed >= 2, "{arch:?}");
                assert_eq!(rep.irq_dpc_events, 1, "{arch:?}");
                assert_eq!(rep.mapped_mmu, Some(MmuFormat::Ver1), "{arch:?}");
                assert_ne!(rep.v1_upload_pte, [0, 0], "{arch:?}");
                assert_eq!(rep.v1_upload_pte[0] & 0x1, 0x1, "{arch:?}");
                assert!(rep.transfer_verified, "{arch:?}");
                assert_eq!(rep.bytes_copied, 4096, "{arch:?}");
                assert!(rep.fill_verified, "{arch:?}");
                assert_eq!(rep.rollback.undone_len, 0, "{arch:?}");
                assert_eq!(rep.rollback.gsp_handles_left, 0, "{arch:?}");
                assert!(!rep.rollback.vidmm_alloc_live, "{arch:?}");
            }
            WorkloadOutcome::FaultRolledBack { .. } => panic!("Maxwell must complete {arch:?}"),
        }
        // Fault injection still rolls back the completed prefix in order.
        let mut buf2 = boxed_buffers();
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
            WorkloadOutcome::Completed(_) => panic!("fault must fire {arch:?}"),
        }
    }
}

#[test]
fn matrix_gsp_unsupported_arch_rejected_at_channel_bringup() {
    let mut buf = boxed_buffers();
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
    let mut buf = boxed_buffers();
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
        let mut buf = boxed_buffers();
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
    let mut a = boxed_buffers();
    let mut b = boxed_buffers();
    assert_eq!(
        first_workload_pre_gsp(&mut a, ArchFamily::Pascal, None).unwrap(),
        first_workload_pre_gsp(&mut b, ArchFamily::Pascal, None).unwrap()
    );
}

#[test]
fn matrix_pre_gsp_tdr_path_recovers() {
    let mut buf = boxed_buffers();
    let rep = run_pre_gsp_tdr_path(&mut buf, ArchFamily::Pascal).unwrap();
    assert!(rep.hung_detected);
    assert!(rep.tdr_steps >= 8);
    assert_eq!(rep.recovered_fence, 0x3002);
    assert!(rep.lifecycle_roundtrip);

    let mut buf = boxed_buffers();
    let err = run_pre_gsp_tdr_path(&mut buf, ArchFamily::Maxwell2).unwrap_err();
    assert_eq!(
        err,
        nv_win_core::gpu::first_workload_model::WorkloadError::UnsupportedPath(
            WorkloadStage::GmmuMap
        )
    );
}

#[test]
fn matrix_submit_kind_per_arch() {
    // Copy Engine transfers where the class + offsets are open-verified.
    for arch in [
        ArchFamily::Maxwell1,
        ArchFamily::Maxwell2,
        ArchFamily::Pascal,
        ArchFamily::Volta,
        ArchFamily::Turing,
        ArchFamily::Ampere,
        ArchFamily::Hopper,
    ] {
        assert_eq!(
            submit_kind_for_arch(arch),
            SubmitKind::CeTransfer,
            "{arch:?}"
        );
    }
    // Blackwell compute NOP (0xCDC0 offsets verified); copy is ID-only.
    for arch in [ArchFamily::Blackwell1, ArchFamily::Blackwell2] {
        assert_eq!(
            submit_kind_for_arch(arch),
            SubmitKind::ComputeNop,
            "{arch:?}"
        );
    }
    // Ada (no copy class; compute ID-only) and Rubin (nothing verified)
    // fall back to the class-free host-only stream.
    for arch in [ArchFamily::Ada, ArchFamily::Rubin] {
        assert_eq!(submit_kind_for_arch(arch), SubmitKind::HostOnly, "{arch:?}");
    }
}

#[test]
fn matrix_gsp_arch_hopper_completes_with_v3_mapping() {
    // RTX lab relevance: Hopper executes a 0xC8B5 Copy Engine transfer,
    // verified byte-for-byte, with the upload mapped through the v3 builder
    // (walk-verified, PTE pinned) under the 57-bit VA window.
    let mut buf = boxed_buffers();
    match first_workload_gsp_arch(&mut buf, ArchFamily::Hopper, None).unwrap() {
        WorkloadOutcome::Completed(rep) => {
            assert_eq!(rep.stage_count, WorkloadStage::ORDER.len());
            assert_eq!(rep.fence_id, 0x1001);
            assert!(rep.gp_entries_executed >= 2);
            assert_eq!(rep.irq_dpc_events, 1);
            assert!(rep.transfer_verified);
            assert_eq!(rep.bytes_copied, 4096);
            assert!(rep.fill_verified);
            assert_eq!(rep.mapped_mmu, Some(MmuFormat::Ver3));
            assert_ne!(rep.v3_upload_pte, 0);
            assert_eq!(rep.v3_upload_pte & 0x1, 0x1);
            assert_eq!(rep.rollback.undone_len, 0);
            assert_eq!(rep.rollback.gsp_handles_left, 0);
            assert!(!rep.rollback.vidmm_alloc_live);
        }
        WorkloadOutcome::FaultRolledBack { .. } => panic!("Hopper must complete"),
    }
}

#[test]
fn matrix_gsp_arch_blackwell_completes_fence_only() {
    // Blackwell copy offsets are ID-only (UNVERIFIED), so the submit is a
    // 0xCDC0 compute NOP + host fence: fence verified, no byte copy.
    for arch in [ArchFamily::Blackwell1, ArchFamily::Blackwell2] {
        let mut buf = boxed_buffers();
        match first_workload_gsp_arch(&mut buf, arch, None).unwrap() {
            WorkloadOutcome::Completed(rep) => {
                assert_eq!(rep.fence_id, 0x1001, "{arch:?}");
                assert!(rep.gp_entries_executed >= 1, "{arch:?}");
                assert_eq!(rep.mapped_mmu, Some(MmuFormat::Ver3), "{arch:?}");
                assert_ne!(rep.v3_upload_pte, 0, "{arch:?}");
                assert!(!rep.transfer_verified, "{arch:?}");
                assert_eq!(rep.bytes_copied, 0, "{arch:?}");
                assert_eq!(rep.rollback.gsp_handles_left, 0, "{arch:?}");
            }
            WorkloadOutcome::FaultRolledBack { .. } => panic!("Blackwell must complete {arch:?}"),
        }
    }
}

#[test]
fn matrix_gsp_arch_ada_completes_host_only() {
    // Ada: v2 sim transport, but no verified copy class and ID-only compute
    // class, so the submit is a class-free host stream: fence verified,
    // no byte copy, Ver2 mapping.
    let mut buf = boxed_buffers();
    match first_workload_gsp_arch(&mut buf, ArchFamily::Ada, None).unwrap() {
        WorkloadOutcome::Completed(rep) => {
            assert_eq!(rep.fence_id, 0x1001);
            assert!(rep.gp_entries_executed >= 1);
            assert_eq!(rep.mapped_mmu, Some(MmuFormat::Ver2));
            assert!(!rep.transfer_verified);
            assert_eq!(rep.bytes_copied, 0);
            assert_eq!(rep.rollback.gsp_handles_left, 0);
        }
        WorkloadOutcome::FaultRolledBack { .. } => panic!("Ada must complete"),
    }
}

#[test]
fn matrix_gsp_arch_rejects_non_gsp_archs() {
    // Maxwell/Pascal/Volta predate GSP hardware: the GSP path fails closed.
    for arch in [
        ArchFamily::Maxwell1,
        ArchFamily::Maxwell2,
        ArchFamily::Pascal,
        ArchFamily::Volta,
    ] {
        let mut buf = boxed_buffers();
        let err = first_workload_gsp_arch(&mut buf, arch, None).unwrap_err();
        assert_eq!(
            err,
            WorkloadError::UnsupportedPath(WorkloadStage::ChannelBringup),
            "{arch:?}"
        );
    }
    // Turing carries a GSP as well: the GSP path completes with a
    // Ver2 mapping and arch-correct 0xC5B5 transfer.
    let mut buf = boxed_buffers();
    match first_workload_gsp_arch(&mut buf, ArchFamily::Turing, None).unwrap() {
        WorkloadOutcome::Completed(rep) => {
            assert!(rep.transfer_verified);
            assert_eq!(rep.bytes_copied, 4096);
            assert_eq!(rep.mapped_mmu, Some(MmuFormat::Ver2));
        }
        WorkloadOutcome::FaultRolledBack { .. } => panic!("Turing GSP must complete"),
    }
}

#[test]
fn matrix_gsp_arch_fault_loop_and_determinism() {
    for (k, stage) in WorkloadStage::ORDER.iter().copied().enumerate() {
        let mut buf = boxed_buffers();
        match first_workload_gsp_arch(&mut buf, ArchFamily::Hopper, Some(stage)).unwrap() {
            WorkloadOutcome::FaultRolledBack {
                stage: got,
                rollback,
            } => {
                assert_eq!(got, stage);
                assert_eq!(rollback.undone_len, k);
                assert_eq!(rollback.gsp_handles_left, 0);
                assert_eq!(rollback.hw_queues_left, 0);
                assert!(!rollback.vidmm_alloc_live);
            }
            WorkloadOutcome::Completed(_) => panic!("fault at {stage:?} did not fire"),
        }
    }
    let mut a = boxed_buffers();
    let mut b = boxed_buffers();
    assert_eq!(
        first_workload_gsp_arch(&mut a, ArchFamily::Hopper, None).unwrap(),
        first_workload_gsp_arch(&mut b, ArchFamily::Hopper, None).unwrap()
    );
}
