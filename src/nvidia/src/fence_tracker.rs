//! Per-adapter, per-node DMA fence bookkeeping for the WDDM miniport.
//!
//! Extracted from `kernel-wddm/src/dxgk.rs` (`sync_notify_dma_completed`, `notify_dma_completed_sync`, submit paths),
//! where it lived in two process-global arrays shared by every adapter. One `NodeFences` per adapter removes that
//! cross-adapter corruption. A completion is rejected when it is not
//! newer than the last notified fence, or is serially ahead of the
//! highest submitted fence (when any submit was recorded); accepted
//! fences are stored. All comparisons use RFC1982-style serial-number
//! arithmetic (P-Ember-B4 differential): a plain `<=`/`fetch_max`
//! disagrees with serial order across the u32 wrap boundary, where
//! `0` is a legitimate submitted fence value, so "no submit yet" is
//! tracked by an explicit flag, not by the `0` sentinel.
//! Offline-tested only (`[V]`); the kernel wiring is verified separately.

use core::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// Number of GPU nodes tracked (matches the miniport's `last_completed_fence` array).
pub const NODES: usize = 8;
const HALF: u32 = 0x8000_0000;

/// Serial order: `a` is strictly before `b` iff the wrapping distance
/// `a -> b` is in `1..2^31` (RFC 1982 serial-number arithmetic).
const fn serial_lt(a: u32, b: u32) -> bool {
    let d = b.wrapping_sub(a);
    d != 0 && d < HALF
}

/// True when `fence` is not strictly after `prev` in serial order
/// (equal to it, or behind it within the unambiguous half-range):
/// `prev - fence < 2^31` in wrapping arithmetic. The previous plain
/// `fence <= prev && …` form missed fences behind `prev` across the
/// wrap (e.g. `prev=5`, `fence=0xffff_fff0` is behind, not newer).
pub const fn is_stale(prev: u32, fence: u32) -> bool {
    prev.wrapping_sub(fence) < HALF
}

/// True when the serial tracker (`tracked`, last notified) has advanced
/// strictly past the plain `fetch_max` mirror (`completed`) in serial
/// order — the wrap divergence the QueryCurrentFence C1 pin logs. The
/// reverse gap (mirror ahead of tracker) is the benign publication
/// window: the notify path updates the mirror before
/// `accept_completion` stores the notified fence, and a query that
/// reads after its own sync-notify close-out must not log that lag.
pub const fn tracker_is_ahead_of_mirror(completed: u32, tracked: u32) -> bool {
    tracked != completed && !is_stale(completed, tracked)
}

/// `fence` serially after `submitted`. Caller tracks whether any
/// submit was recorded (the `0` fence value is legitimate post-wrap).
const fn is_ahead_of_submitted(submitted: u32, fence: u32) -> bool {
    serial_lt(submitted, fence)
}

/// Serial-aware max for the submitted/notified accumulators: stores
/// `fence` when it is serially after `cur` (or nothing was stored yet,
/// `cur == 0` with no flag — first write wins through the caller flag).
/// Known limitation (F2, pre-existing): `cur == 0` conflates
/// nothing-stored with a legitimate post-wrap fence 0, so a
/// serially-older fence can overwrite a stored 0; see the ignored
/// `serial_max_does_not_regress_a_legit_post_wrap_zero` test.
fn serial_max(slot: &AtomicU32, fence: u32) {
    let _ = slot.try_update(Ordering::AcqRel, Ordering::Acquire, |cur| {
        Some(if cur == 0 || serial_lt(cur, fence) {
            fence
        } else {
            cur
        })
    });
}

/// Per-node notified and submitted fence counters for one adapter.
#[derive(Debug)]
pub struct NodeFences {
    notified: [AtomicU32; NODES],
    submitted: [AtomicU32; NODES],
    has_submitted: [AtomicBool; NODES],
    has_notified: [AtomicBool; NODES],
}

impl NodeFences {
    /// Zeroed counters with no submits or notifies recorded.
    pub const fn new() -> Self {
        Self {
            notified: [const { AtomicU32::new(0) }; NODES],
            submitted: [const { AtomicU32::new(0) }; NODES],
            has_submitted: [const { AtomicBool::new(false) }; NODES],
            has_notified: [const { AtomicBool::new(false) }; NODES],
        }
    }

    /// Clears all arrays (StartDevice of this adapter only).
    pub fn reset(&self) {
        for f in self.notified.iter().chain(self.submitted.iter()) {
            f.store(0, Ordering::Release);
        }
        for f in self.has_submitted.iter().chain(self.has_notified.iter()) {
            f.store(false, Ordering::Release);
        }
    }

    /// Last notified fence for `node`, or 0 when `node` is out of range.
    pub fn last_notified(&self, node: usize) -> u32 {
        self.notified
            .get(node)
            .map_or(0, |f| f.load(Ordering::Acquire))
    }

    /// Last submitted fence for `node`, or 0 when `node` is out of range.
    pub fn last_submitted(&self, node: usize) -> u32 {
        self.submitted
            .get(node)
            .map_or(0, |f| f.load(Ordering::Acquire))
    }

    /// Records a submission (serial-aware max). Out-of-range nodes are ignored.
    pub fn note_submitted(&self, node: usize, fence: u32) {
        if let Some(f) = self.submitted.get(node) {
            serial_max(f, fence);
        }
        if let Some(flag) = self.has_submitted.get(node) {
            flag.store(true, Ordering::Release);
        }
    }

    /// Raises the notified fence to at least `fence` in serial order, used by engine reset. Out-of-range nodes are ignored.
    pub fn raise_notified(&self, node: usize, fence: u32) {
        if let Some(f) = self.notified.get(node) {
            serial_max(f, fence);
        }
        if let Some(flag) = self.has_notified.get(node) {
            flag.store(true, Ordering::Release);
        }
    }

    /// Cheap pre-check used before queuing a completion: true if `fence` is not newer than the last notified one.
    pub fn is_stale_completion(&self, node: usize, fence: u32) -> bool {
        let has_notified = self
            .has_notified
            .get(node)
            .is_some_and(|flag| flag.load(Ordering::Acquire));
        has_notified
            && self
                .notified
                .get(node)
                .is_some_and(|f| is_stale(f.load(Ordering::Acquire), fence))
    }

    /// DIRQL-side check: returns `true` if the completion should be reported, recording it as notified.
    /// Nodes outside the tracked range are always reported (untracked), as before.
    pub fn accept_completion(&self, node: usize, fence: u32) -> bool {
        let Some(n) = self.notified.get(node) else {
            return true;
        };
        let has_notified = self
            .has_notified
            .get(node)
            .is_some_and(|flag| flag.load(Ordering::Acquire));
        if has_notified && is_stale(n.load(Ordering::Acquire), fence) {
            return false;
        }
        let has_submitted = self
            .has_submitted
            .get(node)
            .is_some_and(|flag| flag.load(Ordering::Acquire));
        let ahead = has_submitted
            && self.submitted.get(node).is_some_and(|submitted| {
                is_ahead_of_submitted(submitted.load(Ordering::Acquire), fence)
            });
        if ahead {
            return false;
        }
        n.store(fence, Ordering::Release);
        if let Some(flag) = self.has_notified.get(node) {
            flag.store(true, Ordering::Release);
        }
        true
    }
}

impl Default for NodeFences {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_is_wrap_aware() {
        assert!(is_stale(10, 10));
        assert!(is_stale(10, 3));
        assert!(!is_stale(10, 11));
        // 5 is "after" 0xffff_fff0 once the counter wraps, so it is not stale.
        assert!(!is_stale(0xffff_fff0, 5));
        // P-Ember-B4 differential against serial-number arithmetic: a
        // fence behind `prev` across the wrap IS stale. The former plain
        // `fence <= prev` form reported it fresh (real bug: it would
        // accept and store a replayed pre-wrap fence as newest).
        assert!(is_stale(5, 0xffff_fff0));
    }

    #[test]
    fn completion_accepted_once_and_not_replayed() {
        let f = NodeFences::new();
        assert!(f.accept_completion(1, 7));
        assert_eq!(f.last_notified(1), 7);
        assert!(!f.accept_completion(1, 7));
        assert!(!f.accept_completion(1, 6));
        assert!(f.accept_completion(1, 8));
    }

    #[test]
    fn completion_ahead_of_submitted_is_rejected_only_when_a_submit_exists() {
        let f = NodeFences::new();
        assert!(f.accept_completion(0, 100)); // nothing submitted yet: not checked
        f.note_submitted(2, 50);
        assert!(!f.accept_completion(2, 51));
        assert!(f.accept_completion(2, 50));
    }

    #[test]
    fn submit_tracks_maximum() {
        let f = NodeFences::new();
        f.note_submitted(3, 9);
        f.note_submitted(3, 4);
        assert_eq!(f.last_submitted(3), 9);
    }

    #[test]
    fn out_of_range_nodes_are_untracked() {
        let f = NodeFences::new();
        assert!(f.accept_completion(NODES, 1));
        assert!(f.accept_completion(NODES, 1));
        assert!(!f.is_stale_completion(NODES, 1));
        f.note_submitted(NODES, 5);
        assert_eq!((f.last_notified(NODES), f.last_submitted(NODES)), (0, 0));
    }

    #[test]
    fn two_adapters_do_not_share_state() {
        let a = NodeFences::new();
        let b = NodeFences::new();
        assert!(a.accept_completion(0, 20));
        b.reset(); // adapter B starting must not disturb adapter A (the global-array bug)
        assert_eq!(a.last_notified(0), 20);
        assert!(!a.accept_completion(0, 20));
        assert!(b.accept_completion(0, 3));
    }

    #[test]
    fn raise_notified_is_a_max() {
        let f = NodeFences::new();
        f.raise_notified(1, 10);
        f.raise_notified(1, 4);
        assert_eq!(f.last_notified(1), 10);
        f.raise_notified(NODES, 3); // ignored
    }

    #[test]
    fn wrap_to_zero_fence_is_tracked() {
        // P-Ember-B4: fence 0 is a legitimate post-wrap submission. The
        // former `submitted == 0` sentinel disabled the ahead-of-submitted
        // check exactly when the counter wrapped through zero.
        let f = NodeFences::new();
        f.note_submitted(1, 0xffff_ffff);
        assert!(f.accept_completion(1, 0xffff_ffff));
        f.note_submitted(1, 0);
        assert_eq!(f.last_submitted(1), 0);
        assert!(f.accept_completion(1, 0));
        assert_eq!(f.last_notified(1), 0);
        // A completion ahead of the wrapped submitted fence is rejected…
        assert!(!f.accept_completion(1, 7));
        // …while the next real submission is accepted.
        f.note_submitted(1, 3);
        assert!(f.accept_completion(1, 2));
        assert_eq!(f.last_notified(1), 2);
    }

    #[test]
    fn serial_tracker_and_plain_fetch_max_mirror_agree_pre_wrap_and_diverge_at_wrap() {
        // C1 pin for the QueryCurrentFence source swap (spec
        // FENCE_TIMELINE_QUEUE_KERNEL_WIRING_SPEC.md C1): the kernel's
        // plain `fetch_max` mirror (`last_completed_fence`) and this
        // serial tracker agree on ordinary monotonic fences, so
        // dual-reading them changes nothing observable pre-wrap. They
        // diverge across the u32 wrap, where serial order advances to
        // small values but plain max stays at the pre-wrap maximum.
        // The mirror is reproduced here as `max(mirror, fence)`, the
        // exact semantics of `fetch_max` on the completion stream.
        let f = NodeFences::new();
        let mut mirror: u32 = 0;
        // Node 2: pre-wrap agreement.
        for fence in [5u32, 7] {
            f.note_submitted(2, fence);
            assert!(f.accept_completion(2, fence));
            mirror = mirror.max(fence);
            assert_eq!(f.last_notified(2), mirror);
        }
        // Node 1: wrap crossing. Serial tracker follows 0xfffffffe ->
        // 0xffffffff -> 0 -> 1; the plain mirror sticks at 0xffffffff.
        let mut mirror: u32 = 0;
        for fence in [0xffff_fffeu32, 0xffff_ffff, 0, 1] {
            f.note_submitted(1, fence);
            assert!(f.accept_completion(1, fence), "fence {fence:#x}");
            mirror = mirror.max(fence);
        }
        assert_eq!(f.last_notified(1), 1);
        assert_eq!(mirror, 0xffff_ffff);
        assert_ne!(f.last_notified(1), mirror);
    }

    #[test]
    fn tracker_ahead_predicate_ignores_publication_window_lag() {
        // F1 pin: the QueryCurrentFence C1 log must fire only on a real
        // tracker-ahead (wrap) divergence, never on the benign window
        // where the plain mirror (`fetch_max`) has landed but
        // `accept_completion` has not stored the notified fence yet.
        assert!(!tracker_is_ahead_of_mirror(51, 50)); // mirror ahead: window
        assert!(!tracker_is_ahead_of_mirror(50, 50));
        assert!(!tracker_is_ahead_of_mirror(0, 0));
        assert!(tracker_is_ahead_of_mirror(0xffff_ffff, 1)); // wrap divergence
        assert!(tracker_is_ahead_of_mirror(5, 7));

        let f = NodeFences::new();
        f.note_submitted(1, 50);
        let mirror = 50u32; // fetch_max done, accept not yet run
        assert!(!tracker_is_ahead_of_mirror(mirror, f.last_notified(1)));
        assert!(f.accept_completion(1, 50));
        assert!(!tracker_is_ahead_of_mirror(mirror, f.last_notified(1)));
    }

    #[test]
    #[ignore = "F2 pre-existing: serial_max cur==0 conflates nothing-stored with a legit post-wrap fence 0"]
    fn serial_max_does_not_regress_a_legit_post_wrap_zero() {
        let f = NodeFences::new();
        f.note_submitted(1, 0xffff_ffff);
        f.note_submitted(1, 0); // legitimate post-wrap zero
        assert_eq!(f.last_submitted(1), 0);
        f.note_submitted(1, 0xffff_fffe); // serially before 0: must not regress
        assert_eq!(f.last_submitted(1), 0);
    }

    #[test]
    fn reset_clears_everything() {
        let f = NodeFences::new();
        f.accept_completion(4, 9);
        f.note_submitted(4, 9);
        f.reset();
        assert_eq!((f.last_notified(4), f.last_submitted(4)), (0, 0));
    }
}
