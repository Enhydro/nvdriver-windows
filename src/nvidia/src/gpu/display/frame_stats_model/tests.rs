//! Host tests for `frame_stats_model` (`[A]` public DXGI semantics, `[V]`
//! host-only, no VM/GPU/HW). Pins first-read/mode-change disjoint,
//! monotonicity, `SyncGPUTime == 0`, hardware-input-only advance, and the
//! OQ-P1 default 32-bit wrap behavior.

use super::*;

fn input(
    epoch: u64,
    present: u64,
    present_refresh: u64,
    sync_refresh: u64,
    qpc: u64,
) -> FrameStatsInput {
    FrameStatsInput {
        mode_epoch: epoch,
        present_count: present,
        present_refresh_count: present_refresh,
        sync_refresh_count: sync_refresh,
        sync_qpc_time: qpc,
    }
}

#[test]
fn zeroed_matches_default_and_zeroes_gpu_time() {
    let z = FrameStats::zeroed();
    assert_eq!(z, FrameStats::default());
    assert_eq!(z.present_count, 0);
    assert_eq!(z.present_refresh_count, 0);
    assert_eq!(z.sync_refresh_count, 0);
    assert_eq!(z.sync_qpc_time, 0);
    assert_eq!(z.sync_gpu_time, 0);
}

#[test]
fn first_read_is_disjoint_and_maps_fields() {
    let mut m = FrameStatsModel::new();
    let snap = m
        .snapshot(input(1, 7, 11, 12, 0x1234_5678))
        .expect("first sample accepted");
    assert!(snap.disjoint);
    assert_eq!(
        snap.stats,
        FrameStats {
            present_count: 7,
            present_refresh_count: 11,
            sync_refresh_count: 12,
            sync_qpc_time: 0x1234_5678,
            sync_gpu_time: 0,
        }
    );
}

#[test]
fn sync_gpu_time_always_zero_across_reads() {
    let mut m = FrameStatsModel::new();
    for n in 0..8u64 {
        let snap = m.snapshot(input(5, n, n, n, 1000 + n)).unwrap();
        assert_eq!(snap.stats.sync_gpu_time, 0);
        assert_eq!(snap.stats.sync_gpu_time, SYNC_GPU_TIME);
    }
}

#[test]
fn monotonic_counters_are_not_disjoint_after_first_read() {
    let mut m = FrameStatsModel::new();
    let first = m.snapshot(input(1, 1, 10, 10, 1000)).unwrap();
    assert!(first.disjoint);
    let second = m.snapshot(input(1, 2, 11, 12, 1016)).unwrap();
    assert!(!second.disjoint);
    assert_eq!(second.stats.present_count, 2);
    assert_eq!(second.stats.present_refresh_count, 11);
    assert_eq!(second.stats.sync_refresh_count, 12);
    assert_eq!(second.stats.sync_qpc_time, 1016);
    // Equal sample is monotonic and not disjoint.
    let third = m.snapshot(input(1, 2, 11, 12, 1016)).unwrap();
    assert!(!third.disjoint);
    assert_eq!(third.stats, second.stats);
}

#[test]
fn counters_never_advance_without_new_input() {
    let mut m = FrameStatsModel::new();
    let a = m.snapshot(input(1, 5, 5, 5, 500)).unwrap();
    let b = m.snapshot(input(1, 5, 5, 5, 500)).unwrap();
    assert_eq!(a.stats, b.stats);
    assert!(!b.disjoint);
}

#[test]
fn mode_change_is_disjoint_once_and_rebases() {
    let mut m = FrameStatsModel::new();
    let first = m.snapshot(input(1, 100, 200, 200, 9000)).unwrap();
    assert!(first.disjoint);

    // New mode epoch: disjoint even though counters reset/rewind.
    let changed = m.snapshot(input(2, 0, 0, 0, 100)).unwrap();
    assert!(changed.disjoint);
    assert_eq!(changed.stats.present_count, 0);
    assert_eq!(changed.stats.present_refresh_count, 0);
    assert_eq!(changed.stats.sync_refresh_count, 0);
    assert_eq!(changed.stats.sync_qpc_time, 100);

    // Subsequent read in the new epoch is normal.
    let next = m.snapshot(input(2, 1, 1, 2, 116)).unwrap();
    assert!(!next.disjoint);
    assert_eq!(next.stats.present_count, 1);

    // Any epoch value change counts, even moving backwards.
    let back = m.snapshot(input(1, 50, 50, 50, 50)).unwrap();
    assert!(back.disjoint);
}

#[test]
fn non_monotonic_same_epoch_is_refused_without_state_change() {
    let mut m = FrameStatsModel::new();
    m.snapshot(input(3, 10, 20, 30, 4000)).unwrap();
    assert_eq!(
        m.snapshot(input(3, 9, 20, 30, 4000)),
        Err(FrameStatsError::NonMonotonic)
    );
    assert_eq!(
        m.snapshot(input(3, 10, 19, 30, 4000)),
        Err(FrameStatsError::NonMonotonic)
    );
    assert_eq!(
        m.snapshot(input(3, 10, 20, 29, 4000)),
        Err(FrameStatsError::NonMonotonic)
    );
    assert_eq!(
        m.snapshot(input(3, 10, 20, 30, 3999)),
        Err(FrameStatsError::NonMonotonic)
    );
    // Baseline survived the rejected samples.
    let ok = m.snapshot(input(3, 11, 21, 31, 4001)).unwrap();
    assert!(!ok.disjoint);
    assert_eq!(ok.stats.present_count, 11);
}

#[test]
fn u32_present_count_wrap_is_disjoint_once_then_rebased() {
    let mut m = FrameStatsModel::new();
    let before = m
        .snapshot(input(1, u64::from(u32::MAX), 10, 10, 100))
        .unwrap();
    assert!(before.disjoint); // first read
    assert_eq!(before.stats.present_count, u32::MAX);

    // Continuing the previous epoch across the UINT boundary.
    let wrapped = m
        .snapshot(input(1, u64::from(u32::MAX) + 1, 11, 11, 101))
        .unwrap();
    assert!(wrapped.disjoint);
    assert_eq!(wrapped.stats.present_count, 0);
    assert_eq!(wrapped.stats.present_refresh_count, 11);

    // Rebased: simple monotonic read afterward, no repeated disjoint.
    let after = m
        .snapshot(input(1, u64::from(u32::MAX) + 2, 12, 12, 102))
        .unwrap();
    assert!(!after.disjoint);
    assert_eq!(after.stats.present_count, 1);
}

#[test]
fn u32_refresh_count_wrap_is_disjoint() {
    let mut m = FrameStatsModel::new();
    m.snapshot(input(1, 1, 1, 1, 1)).unwrap();
    let wrapped = m
        .snapshot(input(
            1,
            2,
            u64::from(u32::MAX) + 1,
            u64::from(u32::MAX) + 1,
            2,
        ))
        .unwrap();
    assert!(wrapped.disjoint);
    assert_eq!(wrapped.stats.present_refresh_count, 0);
    assert_eq!(wrapped.stats.sync_refresh_count, 0);
    assert_eq!(wrapped.stats.sync_qpc_time, 2);
}

#[test]
fn u64_high_bits_do_not_mark_wrap_without_low32_wrap() {
    let mut m = FrameStatsModel::new();
    m.snapshot(input(1, 0x1_0000_0000, 0x1_0000_0000, 0x1_0000_0000, 1))
        .unwrap();
    let next = m
        .snapshot(input(1, 0x1_0000_0005, 0x1_0000_0006, 0x1_0000_0007, 2))
        .unwrap();
    assert!(!next.disjoint);
    assert_eq!(next.stats.present_count, 5);
    assert_eq!(next.stats.present_refresh_count, 6);
    assert_eq!(next.stats.sync_refresh_count, 7);
}
