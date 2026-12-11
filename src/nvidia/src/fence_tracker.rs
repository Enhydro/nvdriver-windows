//! Per-adapter, per-node DMA fence bookkeeping for the WDDM miniport.
//!
//! Extracted from `kernel-wddm/src/dxgk.rs` (`sync_notify_dma_completed`, `notify_dma_completed_sync`, submit paths),
//! where it lived in two process-global arrays shared by every adapter. One `NodeFences` per adapter removes that
//! cross-adapter corruption. Semantics are copied from the existing code, not changed: a completion is rejected when it is
//! not newer than the last notified fence (wrap-aware) or is newer than the highest submitted fence (when any submit was
//! recorded); accepted fences are stored; submits use a plain `fetch_max`.
//! Offline-tested only (`[V]`); the kernel wiring is verified separately.

use core::sync::atomic::{AtomicU32, Ordering};

/// Number of GPU nodes tracked (matches the miniport's `last_completed_fence` array).
pub const NODES: usize = 8;
const HALF: u32 = 0x8000_0000;

/// `fence <= prev` in wrapping 32-bit order (`prev - fence < 2^31`), as in the miniport.
pub const fn is_stale(prev: u32, fence: u32) -> bool {
    fence <= prev && prev.wrapping_sub(fence) < HALF
}

/// `fence > submitted` in wrapping order, with `submitted == 0` meaning "none recorded".
const fn is_ahead_of_submitted(submitted: u32, fence: u32) -> bool {
    submitted != 0 && fence > submitted && fence.wrapping_sub(submitted) < HALF
}

#[derive(Debug)]
pub struct NodeFences {
    notified: [AtomicU32; NODES],
    submitted: [AtomicU32; NODES],
}

impl NodeFences {
    pub const fn new() -> Self {
        Self {
            notified: [const { AtomicU32::new(0) }; NODES],
            submitted: [const { AtomicU32::new(0) }; NODES],
        }
    }

    /// Clears both arrays (StartDevice of this adapter only).
    pub fn reset(&self) {
        for f in self.notified.iter().chain(self.submitted.iter()) {
            f.store(0, Ordering::Release);
        }
    }

    pub fn last_notified(&self, node: usize) -> u32 {
        self.notified
            .get(node)
            .map_or(0, |f| f.load(Ordering::Acquire))
    }

    pub fn last_submitted(&self, node: usize) -> u32 {
        self.submitted
            .get(node)
            .map_or(0, |f| f.load(Ordering::Acquire))
    }

    /// Records a submission (`fetch_max`). Out-of-range nodes are ignored.
    pub fn note_submitted(&self, node: usize, fence: u32) {
        if let Some(f) = self.submitted.get(node) {
            f.fetch_max(fence, Ordering::AcqRel);
        }
    }

    /// Raises the notified fence to at least `fence` (`fetch_max`), used by engine reset. Out-of-range nodes are ignored.
    pub fn raise_notified(&self, node: usize, fence: u32) {
        if let Some(f) = self.notified.get(node) {
            f.fetch_max(fence, Ordering::AcqRel);
        }
    }

    /// Cheap pre-check used before queuing a completion: true if `fence` is not newer than the last notified one.
    pub fn is_stale_completion(&self, node: usize, fence: u32) -> bool {
        self.notified
            .get(node)
            .is_some_and(|f| is_stale(f.load(Ordering::Acquire), fence))
    }

    /// DIRQL-side check: returns `true` if the completion should be reported, recording it as notified.
    /// Nodes outside the tracked range are always reported (untracked), as before.
    pub fn accept_completion(&self, node: usize, fence: u32) -> bool {
        let Some(n) = self.notified.get(node) else {
            return true;
        };
        if is_stale(n.load(Ordering::Acquire), fence) {
            return false;
        }
        let ahead = self.submitted.get(node).is_some_and(|submitted| {
            is_ahead_of_submitted(submitted.load(Ordering::Acquire), fence)
        });
        if ahead {
            return false;
        }
        n.store(fence, Ordering::Release);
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
        // Faithful to the original expression: `fence <= prev` is a plain compare, so a numerically larger fence
        // is never reported stale even if it is "behind" across a wrap (existing behavior, deliberately unchanged).
        assert!(!is_stale(5, 0xffff_fff0));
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
    fn reset_clears_everything() {
        let f = NodeFences::new();
        f.accept_completion(4, 9);
        f.note_submitted(4, 9);
        f.reset();
        assert_eq!((f.last_notified(4), f.last_submitted(4)), (0, 0));
    }
}
