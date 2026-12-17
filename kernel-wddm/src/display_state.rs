//! Per-adapter retained display facts (kernel-side storage only).
//!
//! Pure decisions (EDID validation/parsing, sink-fact decode, viewport and
//! gamma planning) stay in `nv_win_core`; this module only stores and copies
//! fixed-size values inside `WddmAdapterContext` (non-paged pool), so the
//! `#![forbid(unsafe_code)]` core stays free of kernel types.
//!
//! IRQL: fields are read/written only under the adapter `state_lock`
//! (callers raise to DISPATCH for the brief copy-in); no allocation, RPC, or
//! wait under the lock. Evidence `[A]` design + `[V]` host pins; no VM/GPU
//! claim (Phase A store slice, caps-neutral).

use nv_win_core::gpu::display::edid::{validated_blocks_for_extent, validated_extent, EdidError};

/// Retained EDID byte capacity: 3 blocks (WI-1 OPEN-Q1 starting bound).
pub const RETAINED_EDID_BYTES: usize = 384;
/// One E-EDID block.
pub const RETAINED_EDID_BLOCK: usize = 128;
/// Retained block cap derived from [`RETAINED_EDID_BYTES`].
pub const MAX_RETAINED_EDID_BLOCKS: u8 = (RETAINED_EDID_BYTES / RETAINED_EDID_BLOCK) as u8;

/// Fixed-size retained EDID bytes plus the validated triple.
///
/// Invariant (`docs/impl-spec-display.md` §3): `validated_blocks * 128 <=
/// buf.len()`; `generation == 0` iff `validated_blocks == 0` iff no
/// descriptor byte may be served from retention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdidRetention {
    pub buf: [u8; RETAINED_EDID_BYTES],
    pub validated_blocks: u8,
    pub generation: u32,
}

impl EdidRetention {
    /// Empty retention: no block may be served from it.
    pub const EMPTY: Self = Self {
        buf: [0u8; RETAINED_EDID_BYTES],
        validated_blocks: 0,
        generation: 0,
    };

    /// Validated byte extent covered by the retained blocks.
    pub const fn extent(&self) -> usize {
        self.validated_blocks as usize * RETAINED_EDID_BLOCK
    }

    /// True when the invariant triple permits serving retention bytes.
    pub const fn is_servable(&self) -> bool {
        self.generation != 0 && self.validated_blocks != 0 && self.extent() <= RETAINED_EDID_BYTES
    }
}

/// Kernel-owned display state embedded by value in `WddmAdapterContext`.
///
/// Fields are added per WI (never parallel stores).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayState {
    /// WI-1 retained EDID extent.
    pub edid_retained: EdidRetention,
}

impl Default for DisplayState {
    fn default() -> Self {
        Self::new()
    }
}

impl DisplayState {
    /// Zero/empty state (used by tests and initial construction).
    pub const fn new() -> Self {
        Self {
            edid_retained: EdidRetention::EMPTY,
        }
    }

    /// In-place initialization for the zeroed pool context.
    pub fn init_in_place(&mut self) {
        *self = Self::new();
    }

    /// Clears retained EDID state at the start of a new device session.
    pub fn reset_for_start(&mut self) {
        self.edid_retained = EdidRetention::EMPTY;
    }

    /// Validates `bytes` and copies the validated extent into `out` without
    /// touching live retention (rollback-safe prepare step).
    ///
    /// Returns `Some(validated_blocks)` on success; any validation error, a
    /// block count above `u8::MAX`, or an extent above the 3-block retention
    /// cap (OPEN-Q1) fails closed with `None` and leaves `out` zeroed.
    pub fn prepare_edid_candidate(bytes: &[u8], out: &mut [u8; RETAINED_EDID_BYTES]) -> Option<u8> {
        let blocks = match validated_blocks_for_extent(bytes) {
            Ok(b) => b,
            Err(EdidError::TooManyBlocks { .. }) => return None,
            Err(_) => return None,
        };
        if blocks == 0 || blocks > MAX_RETAINED_EDID_BLOCKS {
            return None;
        }
        let extent = match validated_extent(bytes) {
            Ok(ext) => ext,
            Err(_) => return None,
        };
        if extent != usize::from(blocks) * RETAINED_EDID_BLOCK || extent > RETAINED_EDID_BYTES {
            return None;
        }
        let src = bytes.get(..extent)?;
        out.fill(0);
        let dst = out.get_mut(..extent)?;
        dst.copy_from_slice(src);
        Some(blocks)
    }

    /// Publishes a fully validated candidate atomically under the caller's
    /// `state_lock` hold. Never reuses generation numbers (0 stays invalid).
    ///
    /// Returns `false` and leaves the previous triple untouched when the
    /// generation counter would wrap or the shape invariant is violated.
    pub fn publish_prepared_edid(
        &mut self,
        candidate: &[u8; RETAINED_EDID_BYTES],
        blocks: u8,
    ) -> bool {
        if blocks == 0 || blocks > MAX_RETAINED_EDID_BLOCKS {
            return false;
        }
        let extent = usize::from(blocks) * RETAINED_EDID_BLOCK;
        if extent > RETAINED_EDID_BYTES {
            return false;
        }
        let current = self.edid_retained.generation;
        let next = if current == 0 {
            1
        } else {
            match current.checked_add(1) {
                Some(g) if g != 0 => g,
                _ => return false,
            }
        };
        let mut src = [0u8; RETAINED_EDID_BYTES];
        src.copy_from_slice(candidate);
        self.edid_retained = EdidRetention {
            buf: src,
            validated_blocks: blocks,
            generation: next,
        };
        true
    }

    /// Convenience one-shot publish for a complete EDID buffer (caller holds
    /// the state lock or is single-threaded initialization).
    pub fn publish_edid(&mut self, bytes: &[u8]) -> bool {
        let mut candidate = [0u8; RETAINED_EDID_BYTES];
        match Self::prepare_edid_candidate(bytes, &mut candidate) {
            Some(blocks) => self.publish_prepared_edid(&candidate, blocks),
            None => false,
        }
    }

    /// Snapshot of the servable descriptor source, or `(0, &[])` when
    /// retention is empty/invalid (fail-closed).
    pub fn retained_descriptor_source(&self) -> (u8, &[u8]) {
        let ret = &self.edid_retained;
        if ret.is_servable() {
            (ret.validated_blocks, &ret.buf[..])
        } else {
            (0, &[])
        }
    }
}
