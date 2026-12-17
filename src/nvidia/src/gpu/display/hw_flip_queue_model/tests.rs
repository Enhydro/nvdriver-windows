//! Host tests for `hw_flip_queue_model` (`[A]` spec §8, `[V]` offline
//! only). Pins per-plane monotonicity, boundary expiry, most-recent
//! selection/tie-break, cancel ranges, drain classes, and caps 0.

use super::*;

fn entry(token: u32, target: u64, plane: u8, source: u32) -> HwFlipEntry {
    HwFlipEntry {
        token,
        target_flip_time: target,
        duration_100ns: 0,
        plane,
        source,
    }
}

#[test]
fn enqueue_monotonic_per_plane_and_equal_batch() {
    let mut q = HwFlipQueueModel::new();
    assert_eq!(q.len(), 0);
    assert!(q.is_empty());
    q.enqueue(entry(1, 100, 0, 0)).unwrap();
    assert!(!q.is_empty());
    // Equal target is allowed (same-tick batch).
    q.enqueue(entry(2, 100, 0, 0)).unwrap();
    // Backwards on the same plane is refused unchanged.
    assert_eq!(
        q.enqueue(entry(3, 99, 0, 0)),
        Err(HwFlipError::NonMonotonicTarget)
    );
    assert_eq!(q.len(), 2);
    // Plane B is unaffected by plane A's last target.
    q.enqueue(entry(4, 1, 1, 0)).unwrap();
    assert_eq!(q.len(), 3);
    // Bad plane/source sentinels are refused unchanged.
    assert_eq!(q.enqueue(entry(5, 200, 4, 0)), Err(HwFlipError::BadEntry));
    assert_eq!(
        q.enqueue(entry(6, 200, 0, INVALID_SOURCE_SENTINEL)),
        Err(HwFlipError::BadEntry)
    );
    assert_eq!(q.len(), 3);
}

#[test]
fn out_of_range_plane_is_bad_entry_without_state_change() {
    let mut q = HwFlipQueueModel::new();
    q.enqueue(entry(1, 10, 0, 0)).unwrap();
    let before = q;
    for plane in [MAX_PLANES as u8, MAX_PLANES as u8 + 1, 255] {
        assert_eq!(
            q.enqueue(entry(2, 20, plane, 0)),
            Err(HwFlipError::BadEntry),
            "plane={plane}"
        );
        assert_eq!(q, before, "out-of-range plane leaves state unchanged");
    }
}

#[test]
fn queue_full_is_refused_without_state_change() {
    let mut q = HwFlipQueueModel::new();
    for i in 0..MAX_HW_FLIP_QUEUE_ENTRIES as u32 {
        q.enqueue(entry(i + 1, u64::from(i), 0, 0)).unwrap();
    }
    assert_eq!(q.len(), MAX_HW_FLIP_QUEUE_ENTRIES);
    assert_eq!(q.enqueue(entry(99, 100, 0, 0)), Err(HwFlipError::QueueFull));
    assert_eq!(q.len(), MAX_HW_FLIP_QUEUE_ENTRIES);
}

#[test]
fn expired_set_boundaries_and_indices() {
    let mut q = HwFlipQueueModel::new();
    q.enqueue(entry(1, 10, 0, 0)).unwrap();
    q.enqueue(entry(2, 20, 0, 0)).unwrap();
    q.enqueue(entry(3, 30, 0, 0)).unwrap();

    // Just before the first target: none expired.
    let v = q.expired(9);
    assert_eq!(v.count, 0);
    // Exactly at boundary: now >= target expired.
    let v = q.expired(10);
    assert_eq!(v.count, 1);
    assert_eq!(v.indices[0], 0);
    let v = q.expired(20);
    assert_eq!(v.count, 2);
    assert_eq!(&v.indices[..2], &[0, 1]);
    // All expired.
    let v = q.expired(30);
    assert_eq!(v.count, 3);
    assert_eq!(&v.indices[..3], &[0, 1, 2]);
    // None expired.
    let v = q.expired(0);
    assert_eq!(v.count, 0);
}

#[test]
fn pick_most_recent_expired_and_tie_break() {
    let mut q = HwFlipQueueModel::new();
    assert_eq!(q.pick_most_recent_expired(100), None);
    q.enqueue(entry(1, 10, 0, 0)).unwrap();
    q.enqueue(entry(2, 20, 0, 0)).unwrap();
    q.enqueue(entry(3, 20, 1, 0)).unwrap();
    // Only #1 expired.
    assert_eq!(q.pick_most_recent_expired(10), Some(entry(1, 10, 0, 0)));
    // #2 and #3 tie at 20: later enqueue (#3) wins.
    assert_eq!(q.pick_most_recent_expired(20), Some(entry(3, 20, 1, 0)));
    // #2 becomes the most recent once #3 is retired.
    q.retire(3).unwrap();
    assert_eq!(q.pick_most_recent_expired(20), Some(entry(2, 20, 0, 0)));
}

#[test]
fn retire_preserves_order_and_empty_retire_fails_closed() {
    let mut q = HwFlipQueueModel::new();
    assert_eq!(q.retire(1), Err(HwFlipError::EmptyRetire));
    q.enqueue(entry(1, 1, 0, 0)).unwrap();
    q.enqueue(entry(2, 2, 0, 0)).unwrap();
    q.enqueue(entry(3, 3, 0, 0)).unwrap();
    assert_eq!(q.retire(2), Ok(entry(2, 2, 0, 0)));
    assert_eq!(q.len(), 2);
    // Remaining entries keep enqueue order: #1 then #3.
    let v = q.expired(100);
    assert_eq!(v.count, 2);
    assert_eq!(&v.indices[..2], &[0, 1]);
    assert_eq!(q.pick_most_recent_expired(100), Some(entry(3, 3, 0, 0)));
    assert_eq!(q.retire(2), Err(HwFlipError::EmptyRetire));
    assert_eq!(q.len(), 2);
}

#[test]
fn cancel_range_empty_single_and_full_source() {
    let mut q = HwFlipQueueModel::new();
    assert_eq!(q.cancel_range(0), Err(HwFlipError::EmptyRetire));
    q.enqueue(entry(1, 1, 0, 0)).unwrap();
    assert_eq!(q.cancel_range(0), Ok((0, 0)));
    assert_eq!(q.cancel_range(1), Err(HwFlipError::EmptyRetire));
    q.enqueue(entry(2, 2, 0, 0)).unwrap();
    q.enqueue(entry(3, 3, 1, 0)).unwrap();
    assert_eq!(q.cancel_range(0), Ok((0, 2)));
    // Interleaved second source returns its own inclusive span.
    q.enqueue(entry(4, 4, 1, 1)).unwrap();
    assert_eq!(q.cancel_range(1), Ok((3, 3)));
    // Retiring each matching token leaves zero entries.
    for token in [1u32, 2, 3] {
        q.retire(token).unwrap();
    }
    assert_eq!(q.cancel_range(0), Err(HwFlipError::EmptyRetire));
    assert_eq!(q.len(), 1);
}

#[test]
fn drain_classes_zero_one_two_planes_one_two_sources() {
    let mut q = HwFlipQueueModel::new();
    assert_eq!(q.drain_class(0), DrainClass::None);

    q.enqueue(entry(1, 1, 0, 0)).unwrap();
    assert_eq!(q.drain_class(0), DrainClass::Plane(0));
    // Entries exist only on plane 0, not queried plane 1 -> AllPlanes.
    assert_eq!(q.drain_class(1), DrainClass::AllPlanes);

    q.enqueue(entry(2, 2, 1, 0)).unwrap();
    assert_eq!(q.drain_class(0), DrainClass::AllPlanes);

    // A second source anywhere upgrades to AllSources.
    q.enqueue(entry(3, 3, 0, 1)).unwrap();
    assert_eq!(q.drain_class(0), DrainClass::AllSources);
    assert_eq!(q.drain_class(1), DrainClass::AllSources);
}

#[test]
fn caps_decision_is_pinned_zero() {
    assert_eq!(max_hw_queued_flips_advertised(), 0);
}
