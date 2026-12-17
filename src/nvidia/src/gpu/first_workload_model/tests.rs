//! Focused behavioral tests for the end-to-end offline workload model (`[V]`).

use super::*;
extern crate std;
use std::boxed::Box;

fn buffers() -> Box<WorkloadBuffers> {
    Box::new(WorkloadBuffers::new())
}

#[test]
fn stage_order_and_indices_are_bijective() {
    assert_eq!(WorkloadStage::ORDER.len(), 10);
    for (i, stage) in WorkloadStage::ORDER.iter().copied().enumerate() {
        assert_eq!(stage.index(), i);
        assert_eq!(WorkloadStage::ORDER[stage.index()], stage);
    }
    assert_eq!(WorkloadStage::ORDER[0], WorkloadStage::SegmentPlan);
    assert_eq!(WorkloadStage::ORDER[9], WorkloadStage::DmaUpload);
}

#[test]
fn gsp_happy_path_is_deterministic_and_leaves_no_owned_state() {
    let mut a = buffers();
    let first = run_workload(&mut a, None).unwrap();
    let WorkloadOutcome::Completed(report) = first else {
        panic!("happy path must complete");
    };
    assert_eq!(report.stage_count, WorkloadStage::ORDER.len());
    assert_eq!(report.bytes_copied, UPLOAD_BYTES);
    assert!(report.fill_verified);
    assert_eq!(report.fence_id, FENCE_ID);
    assert!(report.gp_entries_executed >= 2);
    assert_eq!(report.irq_dpc_events, 1);
    assert!(report.hw_queue_handle >= 0x1000);
    assert!(report.dma_spans >= 1);
    assert!(report.compute_words > 0);
    assert!(report.graphics_words > 0);
    assert_eq!(report.rollback.undone_len, 0);
    assert_eq!(report.rollback.gsp_handles_left, 0);
    assert_eq!(report.rollback.hw_queues_left, 0);
    assert!(!report.rollback.vidmm_alloc_live);

    let mut b = buffers();
    let second = run_workload(&mut b, None).unwrap();
    assert_eq!(first, second);
    assert!(a.vram == b.vram);
    assert!(a.sysmem == b.sysmem);
}

#[test]
fn fault_injection_rolls_back_reverse_completed_prefix() {
    let mut at_start = buffers();
    match run_workload(&mut at_start, Some(WorkloadStage::SegmentPlan)).unwrap() {
        WorkloadOutcome::FaultRolledBack { stage, rollback } => {
            assert_eq!(stage, WorkloadStage::SegmentPlan);
            assert_eq!(rollback.undone_len, 0);
            assert!(rollback.undone_slice().is_empty());
        }
        WorkloadOutcome::Completed(_) => panic!("injected fault must fire"),
    }

    let mut mid = buffers();
    let fault = WorkloadStage::GmmuMap;
    match run_workload(&mut mid, Some(fault)).unwrap() {
        WorkloadOutcome::FaultRolledBack { stage, rollback } => {
            assert_eq!(stage, fault);
            assert_eq!(rollback.undone_len, fault.index());
            assert_eq!(
                rollback.undone_slice(),
                &[
                    WorkloadStage::ChannelBringup,
                    WorkloadStage::VidmmAlloc,
                    WorkloadStage::SegmentPlan,
                ]
            );
            assert_eq!(rollback.gsp_handles_left, 0);
            assert_eq!(rollback.hw_queues_left, 0);
            assert!(!rollback.vidmm_alloc_live);
        }
        WorkloadOutcome::Completed(_) => panic!("injected fault must fire"),
    }
}

#[test]
fn pre_gsp_pascal_completes_and_reports_verified_transfer() {
    let mut buf = buffers();
    let outcome = first_workload_pre_gsp(&mut buf, ArchFamily::Pascal, None).unwrap();
    let WorkloadOutcome::Completed(report) = outcome else {
        panic!("Pascal pre-GSP happy path must complete");
    };
    assert_eq!(report.stage_count, WorkloadStage::ORDER.len());
    assert_eq!(report.bytes_copied, UPLOAD_BYTES);
    assert!(report.fill_verified);
    assert!(report.transfer_verified);
    assert_eq!(report.fence_id, FENCE_ID);
    assert_eq!(report.irq_dpc_events, 1);
    assert_eq!(report.mapped_mmu, Some(MmuFormat::Ver2));
    assert!(report.pre_gsp_steps > 0);
    assert!(!report.pre_gsp_usermode_doorbell);
    assert_eq!(report.rollback.undone_len, 0);
    assert_eq!(report.rollback.gsp_handles_left, 0);
    assert_eq!(report.rollback.hw_queues_left, 0);
    assert!(!report.rollback.vidmm_alloc_live);
}

#[test]
fn pre_gsp_unsupported_paths_fail_closed() {
    let mut buf = buffers();
    assert_eq!(
        first_workload_gsp_arch(&mut buf, ArchFamily::Maxwell2, None),
        Err(WorkloadError::UnsupportedPath(
            WorkloadStage::ChannelBringup
        ))
    );
    let mut buf = buffers();
    assert_eq!(
        first_workload_pre_gsp(&mut buf, ArchFamily::Ampere, None),
        Err(WorkloadError::UnsupportedPath(
            WorkloadStage::ChannelBringup
        ))
    );
    let mut buf = buffers();
    assert_eq!(
        run_pre_gsp_tdr_path(&mut buf, ArchFamily::Maxwell2),
        Err(WorkloadError::UnsupportedPath(WorkloadStage::GmmuMap))
    );
}

#[test]
fn tdr_path_detects_hang_recovers_fence_and_roundtrips_power() {
    let mut buf = buffers();
    let report = run_tdr_path(&mut buf).unwrap();
    assert!(report.hung_detected);
    assert!(report.tdr_steps >= 8);
    assert_eq!(report.recovered_fence, 0x2002);
    assert!(report.lifecycle_roundtrip);
}

#[test]
fn capability_and_va_width_tables_fail_closed_for_unpinned_arches() {
    let ampere = arch_capability(ArchFamily::Ampere);
    assert!(ampere.gsp_viable);
    assert!(!ampere.pre_gsp_supported);
    assert_eq!(ampere.mmu, MmuFormat::Ver2);
    assert!(ampere.byte_copy_verified);

    let maxwell = arch_capability(ArchFamily::Maxwell2);
    assert!(!maxwell.gsp_viable);
    assert!(maxwell.pre_gsp_supported);
    assert_eq!(maxwell.mmu, MmuFormat::Ver1);

    assert_eq!(gpu_va_bits_for_arch(ArchFamily::Maxwell2), Some(40));
    assert_eq!(gpu_va_bits_for_arch(ArchFamily::Pascal), Some(47));
    assert_eq!(gpu_va_bits_for_arch(ArchFamily::Ampere), Some(49));
    assert_eq!(gpu_va_bits_for_arch(ArchFamily::Hopper), Some(57));
    assert_eq!(gpu_va_bits_for_arch(ArchFamily::Ada), None);
    assert_eq!(gpu_va_bits_for_arch(ArchFamily::Rubin), None);
    assert_eq!(
        submit_kind_for_arch(ArchFamily::Ampere),
        SubmitKind::CeTransfer
    );
    assert_eq!(submit_kind_for_arch(ArchFamily::Ada), SubmitKind::HostOnly);
}
