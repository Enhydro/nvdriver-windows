//! End-to-end offline `first_workload` integration tests (P-GEM-10).
//! Evidence `[V]` offline only: no hardware, no external crates, fixed
//! fixtures, deterministic replay.
//!
//! The scenario lives in `nv_win_core::gpu::first_workload_model`; these
//! tests assert pipeline ordering, per-stage fault-injection rollback, byte
//! determinism, and the TDR + power-lifecycle recovery path.

use nv_win_core::gpu::first_workload_model::{
    run_tdr_path, run_workload, WorkloadBuffers, WorkloadOutcome, WorkloadStage,
};

fn boxed_buffers() -> Box<WorkloadBuffers> {
    // ~530 KiB fixture: heap-allocate so the 2 MiB default test-thread
    // stacks never overflow; the driver model itself stays heap-free.
    Box::new(WorkloadBuffers::new())
}

#[test]
fn happy_path_completes_with_expected_digests() {
    let mut buf = boxed_buffers();
    match run_workload(&mut buf, None).unwrap() {
        WorkloadOutcome::Completed(rep) => {
            assert_eq!(rep.stage_count, WorkloadStage::ORDER.len());
            assert_eq!(rep.bytes_copied, 4096);
            assert!(rep.fill_verified);
            assert_eq!(rep.fence_id, 0x1001);
            assert!(rep.gp_entries_executed >= 2);
            assert_eq!(rep.irq_dpc_events, 1);
            assert!(rep.hw_queue_handle >= 0x1000);
            assert!(rep.dma_spans >= 1);
            assert!(rep.compute_words > 0);
            assert!(rep.graphics_words > 0);
            assert_eq!(rep.rollback.undone_len, 0);
            assert_eq!(rep.rollback.gsp_handles_left, 0);
            assert_eq!(rep.rollback.hw_queues_left, 0);
            assert!(!rep.rollback.vidmm_alloc_live);
        }
        WorkloadOutcome::FaultRolledBack { .. } => panic!("unexpected fault"),
    }
}

#[test]
fn fault_at_every_stage_rolls_back_in_reverse_order() {
    for (k, stage) in WorkloadStage::ORDER.iter().copied().enumerate() {
        let mut buf = boxed_buffers();
        match run_workload(&mut buf, Some(stage)).unwrap() {
            WorkloadOutcome::FaultRolledBack {
                stage: got,
                rollback,
            } => {
                assert_eq!(got, stage);
                // Undone stages are exactly the completed prefix, reversed.
                assert_eq!(rollback.undone_len, k);
                for (i, undone) in rollback.undone_slice().iter().copied().enumerate() {
                    assert_eq!(undone, WorkloadStage::ORDER[k - 1 - i]);
                }
                // Reverse teardown leaves zero persistent state behind.
                assert_eq!(rollback.gsp_handles_left, 0);
                assert_eq!(rollback.hw_queues_left, 0);
                assert!(!rollback.vidmm_alloc_live);
            }
            WorkloadOutcome::Completed(_) => panic!("fault at {:?} did not fire", stage),
        }
    }
}

#[test]
fn two_runs_are_byte_identical() {
    let mut a = boxed_buffers();
    let mut b = boxed_buffers();
    let ra = run_workload(&mut a, None).unwrap();
    let rb = run_workload(&mut b, None).unwrap();
    assert_eq!(ra, rb);
}

#[test]
fn tdr_path_recovers_and_roundtrips_power() {
    let mut buf = boxed_buffers();
    let rep = run_tdr_path(&mut buf).unwrap();
    assert!(rep.hung_detected);
    assert!(rep.tdr_steps >= 8);
    assert_eq!(rep.recovered_fence, 0x2002);
    assert!(rep.lifecycle_roundtrip);
}
