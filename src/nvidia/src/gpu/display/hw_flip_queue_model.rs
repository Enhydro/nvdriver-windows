//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` hardware flip-queue
//! model (P6 of the pacing plan, spec §8.1).
//!
//! Public contract modeled `[D]` (Microsoft Learn, read 2026-12-16;
//! no proprietary NVIDIA code, headers, SDK, NVAPI, or binaries):
//! WDDM hardware flip queue entries carry a target flip time
//! (`TargetFlipTime`) and an optional `Duration` (public
//! `DxgkDdiSetVidPnSourceAddressWithMultiPlaneOverlay3` page); the
//! drain-need steering classes mirror the public hardware flip queue
//! contract named in spec §8.1 (`HwFlipQueueDrainNeeded{,AllPlanes,
//! AllSources}`). No WDK numeric encodings are baked here.
//!
//! State machine (pinned in tests/fuzz):
//! `Empty -> enqueue -> Queued; Queued -> (now >= target) Expired;
//! Expired -> retire -> removed; any -> cancel_range + retire-each ->
//! removed`. Expiry convention: an entry is expired iff
//! `now_qpc >= target_flip_time` (exactly-at boundary is expired).
//! Monotonicity is per plane: `target >= last_target[plane]` required
//! (equal allowed for a same-tick batch); a backwards target is
//! `NonMonotonicTarget` with state unchanged. `pick_most_recent_expired`
//! is the expired entry with max `(target_flip_time, enqueue_seq)`;
//! array order is oldest-to-newest, so a later index breaks equal-target
//! ties.
//!
//! `Duration` is stored verbatim (record-only, WI-8 rules); queued
//! WDDM 3.1 custom-duration serialization changes are out of scope.
//!
//! OPEN OQ-P6 items: the WDDM 2.6 -> 3.0 bump authorization, DDI slot
//! registration, and HWSCH requirement are unruled; `STATUS_RETRY` with
//! nothing pending (the invalid-parameter trap) is encoded as
//! `EmptyRetire` at the model layer, and IRQL steering is not modeled.
//!
//! Caps decision: [`max_hw_queued_flips_advertised`] is pinned to 0
//! (today's honest `MaxHwQueuedFlips = 0`); the live value (>1) may
//! only be produced by the §11.5 commit after OQ-P6 closes.
//!
//! Evidence `[A]` static contract; `[V]` host unit + fuzz tests only.
//! Unwired: no DDI/caps change.

/// Maximum queued hardware-flip entries (fixed storage, no heap).
pub const MAX_HW_FLIP_QUEUE_ENTRIES: usize = 8;
/// Modeled planes (`last_target` map size).
const MAX_PLANES: usize = 4;
/// Reserved source sentinel rejected as `BadEntry`.
const INVALID_SOURCE_SENTINEL: u32 = u32::MAX;

/// One hardware flip-queue entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HwFlipEntry {
    /// Flip-model/WDDM token (caller-supplied).
    pub token: u32,
    /// QPC ticks; the OS guarantees monotonic order per plane.
    pub target_flip_time: u64,
    /// Flip duration in 100-ns units; 0 = default (WI-8 classify).
    pub duration_100ns: u64,
    /// Plane index (`0..MAX_PLANES`).
    pub plane: u8,
    /// Display source id (`u32::MAX` is the rejected sentinel).
    pub source: u32,
}

/// Fail-closed model errors (state unchanged on every `Err`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HwFlipError {
    /// `target_flip_time < last_target[plane]`.
    NonMonotonicTarget,
    /// `MAX_HW_FLIP_QUEUE_ENTRIES` reached.
    QueueFull,
    /// Retire/peek/cancel on an empty queue (or absent token/source).
    EmptyRetire,
    /// Plane outside `0..MAX_PLANES` or reserved source sentinel.
    BadEntry,
}

/// Drain steering class for one queried plane.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrainClass {
    None,
    Plane(u8),
    AllPlanes,
    AllSources,
}

/// Borrowed-free expired-entry view: indices into enqueue order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExpiredView {
    pub indices: [usize; MAX_HW_FLIP_QUEUE_ENTRIES],
    pub count: usize,
}

/// Fixed-size hardware flip-queue model with per-plane monotonic gate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HwFlipQueueModel {
    entries: [Option<HwFlipEntry>; MAX_HW_FLIP_QUEUE_ENTRIES],
    len: usize,
    last_target: [u64; MAX_PLANES],
}

impl Default for HwFlipQueueModel {
    fn default() -> Self {
        Self::new()
    }
}

impl HwFlipQueueModel {
    /// Empty queue; every plane's last-accepted target starts at 0.
    pub const fn new() -> Self {
        Self {
            entries: [None; MAX_HW_FLIP_QUEUE_ENTRIES],
            len: 0,
            last_target: [0; MAX_PLANES],
        }
    }

    /// Append one entry at the newest end. Validates plane/source
    /// sentinel misuse, per-plane target monotonicity, then capacity.
    pub fn enqueue(&mut self, entry: HwFlipEntry) -> Result<(), HwFlipError> {
        let plane = usize::from(entry.plane);
        if plane >= MAX_PLANES || entry.source == INVALID_SOURCE_SENTINEL {
            return Err(HwFlipError::BadEntry);
        }
        let Some(&last_target) = self.last_target.get(plane) else {
            return Err(HwFlipError::BadEntry);
        };
        if entry.target_flip_time < last_target {
            return Err(HwFlipError::NonMonotonicTarget);
        }
        if self.len >= MAX_HW_FLIP_QUEUE_ENTRIES {
            return Err(HwFlipError::QueueFull);
        }
        let Some(slot) = self.entries.get_mut(self.len) else {
            return Err(HwFlipError::QueueFull);
        };
        *slot = Some(entry);
        self.len += 1;
        let Some(last_target_slot) = self.last_target.get_mut(plane) else {
            return Err(HwFlipError::BadEntry);
        };
        *last_target_slot = entry.target_flip_time;
        Ok(())
    }

    /// Entries whose `target_flip_time <= now_qpc` (indices in enqueue
    /// order; borrowed-free).
    pub fn expired(&self, now_qpc: u64) -> ExpiredView {
        let mut view = ExpiredView {
            indices: [0; MAX_HW_FLIP_QUEUE_ENTRIES],
            count: 0,
        };
        let mut i = 0usize;
        while i < self.len {
            if let Some(Some(entry)) = self.entries.get(i) {
                if now_qpc >= entry.target_flip_time {
                    if let Some(slot) = view.indices.get_mut(view.count) {
                        *slot = i;
                        view.count += 1;
                    }
                }
            }
            i += 1;
        }
        view
    }

    /// The entry to latch now: expired entry with max
    /// `(target_flip_time, enqueue_seq)` (later index wins ties), else
    /// `None`.
    pub fn pick_most_recent_expired(&self, now_qpc: u64) -> Option<HwFlipEntry> {
        let mut best: Option<HwFlipEntry> = None;
        let mut i = 0usize;
        while i < self.len {
            if let Some(Some(entry)) = self.entries.get(i) {
                if now_qpc >= entry.target_flip_time {
                    let replace = match best {
                        None => true,
                        Some(current) => entry.target_flip_time >= current.target_flip_time,
                    };
                    if replace {
                        best = Some(*entry);
                    }
                }
            }
            i += 1;
        }
        best
    }

    /// Remove the entry with `token` (in-order preservation). An absent
    /// token or empty queue returns `EmptyRetire` with state unchanged.
    pub fn retire(&mut self, token: u32) -> Result<HwFlipEntry, HwFlipError> {
        let mut found_idx: Option<usize> = None;
        let mut found: Option<HwFlipEntry> = None;
        let mut i = 0usize;
        while i < self.len {
            if let Some(Some(entry)) = self.entries.get(i) {
                if entry.token == token {
                    found_idx = Some(i);
                    found = Some(*entry);
                    break;
                }
            }
            i += 1;
        }
        let (Some(idx), Some(entry)) = (found_idx, found) else {
            return Err(HwFlipError::EmptyRetire);
        };
        let mut j = idx;
        while j + 1 < self.len {
            let next = match self.entries.get(j + 1) {
                Some(value) => *value,
                None => None,
            };
            if let Some(slot) = self.entries.get_mut(j) {
                *slot = next;
            }
            j += 1;
        }
        if let Some(slot) = self.entries.get_mut(self.len - 1) {
            *slot = None;
        }
        self.len -= 1;
        Ok(entry)
    }

    /// Inclusive `[first, last]` enqueue-order index range for entries
    /// of `source`; `Err(EmptyRetire)` when that source has nothing
    /// queued. Callers retire the matching-source tokens (the range may
    /// span other sources if entries were interleaved).
    pub fn cancel_range(&self, source: u32) -> Result<(usize, usize), HwFlipError> {
        let mut first: Option<usize> = None;
        let mut last: Option<usize> = None;
        let mut i = 0usize;
        while i < self.len {
            if let Some(Some(entry)) = self.entries.get(i) {
                if entry.source == source {
                    if first.is_none() {
                        first = Some(i);
                    }
                    last = Some(i);
                }
            }
            i += 1;
        }
        match (first, last) {
            (Some(a), Some(b)) => Ok((a, b)),
            _ => Err(HwFlipError::EmptyRetire),
        }
    }

    /// Drain steering class for `plane`: empty -> `None`; entries exist
    /// only on the queried plane -> `Plane(plane)`; otherwise any
    /// multi-source set -> `AllSources`, else `AllPlanes`.
    pub fn drain_class(&self, plane: u8) -> DrainClass {
        if self.len == 0 {
            return DrainClass::None;
        }
        let mut occupied_planes: u8 = 0;
        let mut first_source: Option<u32> = None;
        let mut multi_source = false;
        let mut i = 0usize;
        while i < self.len {
            if let Some(Some(entry)) = self.entries.get(i) {
                if entry.plane < MAX_PLANES as u8 {
                    occupied_planes |= 1u8 << entry.plane;
                }
                match first_source {
                    None => first_source = Some(entry.source),
                    Some(src) if src != entry.source => multi_source = true,
                    Some(_) => {}
                }
            }
            i += 1;
        }
        let queried_bit = if plane < MAX_PLANES as u8 {
            1u8 << plane
        } else {
            0
        };
        if queried_bit != 0 && occupied_planes == queried_bit {
            return DrainClass::Plane(plane);
        }
        if multi_source {
            return DrainClass::AllSources;
        }
        DrainClass::AllPlanes
    }

    pub const fn len(&self) -> usize {
        self.len
    }

    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

/// Caps decision pinned to today's honest answer: `MaxHwQueuedFlips = 0`.
/// The live value (>1) may only be produced by the §11.5 commit after
/// OQ-P6 closes.
pub const fn max_hw_queued_flips_advertised() -> u32 {
    0
}

#[cfg(test)]
#[path = "hw_flip_queue_model/tests.rs"]
mod tests;
