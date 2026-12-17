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

use nv_win_core::gpu::display::custom_timing_model::{
    add_custom_timing, validate_custom_timing, validate_timing_geometry, CustomLink, CustomTiming,
    CustomTimingError, CustomTimingMerge,
};
use nv_win_core::gpu::display::edid::copy_validated_edid;
use nv_win_core::gpu::display::hdr_static_model::{decode_edid_hdr_info_or_none, SinkHdrInfo};
use nv_win_core::gpu::display::mode_list::{ModeList, MAX_MODES};
use nv_win_core::gpu::display::scaler_model::{Size, ViewportPlan};
use nv_win_core::gpu::display::vidpn_model::{plan_scaling_viewport, Scaling};
use nv_win_core::gpu::display::vrr_range_model::{parse_vrr_range_or_none, DeclaredVrrRange};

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

/// Parsed sink facts from the retained EDID generation. Every field's
/// deny-all value is the default until a validated parse publishes it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SinkFacts {
    /// WI-3 sink HDR facts (`NONE` = deny-all).
    pub hdr: SinkHdrInfo,
    /// WI-4 sink-declared VRR range (`None` = no VRR claim).
    pub vrr: Option<DeclaredVrrRange>,
    /// WI-5 fail-closed DSC caps latch: `true` until a valid DPCD caps read
    /// lands (Phase B); pre-G5 it stays `true` (absent/invalid semantics).
    pub dsc_caps_invalid_or_absent: bool,
}

impl SinkFacts {
    pub const NONE: Self = Self {
        hdr: SinkHdrInfo::NONE,
        vrr: None,
        dsc_caps_invalid_or_absent: true,
    };
}

/// Kernel-owned display state embedded by value in `WddmAdapterContext`.
///
/// Fields are added per WI (never parallel stores).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DisplayState {
    /// WI-1 retained EDID extent.
    pub edid_retained: EdidRetention,
    /// WI-3/WI-4/WI-5 parsed sink facts (deny-all until validated).
    pub sink_facts: SinkFacts,
    /// WI-2 merged custom-mode list (cap 64, initially empty: OPEN-Q3 has no
    /// ingestion surface; tests inject validated timings via
    /// [`DisplayState::add_custom_timing_entry`]).
    pub custom_modes: ModeList,
    /// Raster totals `(h_total, v_total)` parallel to `custom_modes` indices
    /// (from the validated custom timing) for truthful signal serialization.
    pub custom_totals: [(u32, u32); MAX_MODES],
    /// WI-6 validated, unprogrammed viewport plan (diagnostic pre-G5; cleared
    /// on every EDID generation change/mode change; consumed only by Phase C).
    pub viewport_plan: Option<ViewportPlan>,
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
            sink_facts: SinkFacts::NONE,
            custom_modes: ModeList::new(),
            custom_totals: [(0, 0); MAX_MODES],
            viewport_plan: None,
        }
    }

    /// Re-plans the WI-6 viewport store from the requested scaling and
    /// source/target sizes (caller holds `state_lock`). Always clears the
    /// previous plan first: a failed plan leaves `None`, never a stale-mode
    /// viewport. Pure integer math; no allocation/wait.
    pub fn refresh_viewport_plan(&mut self, scaling: Scaling, source: Size, target: Size) -> bool {
        self.viewport_plan = None;
        match plan_scaling_viewport(scaling, source, target) {
            Ok(plan) => {
                self.viewport_plan = Some(plan);
                true
            }
            Err(_) => false,
        }
    }

    /// Clears the viewport store (mode change / disconnect / EDID gen bump).
    pub fn clear_viewport_plan(&mut self) {
        self.viewport_plan = None;
    }

    /// WI-2b custom-timing validation entry: validate against `link` via the
    /// landed model and merge atomically into `custom_modes` (cap 64). A
    /// failed validation leaves the store byte-identical (no partial push).
    /// No user-mode ingestion surface exists pre-gate-5 (OPEN-Q3).
    pub fn add_custom_timing_entry(
        &mut self,
        timing: &CustomTiming,
        link: &CustomLink,
        preferred: bool,
    ) -> Result<CustomTimingMerge, CustomTimingError> {
        let merge = add_custom_timing(&mut self.custom_modes, timing, link, preferred)?;
        let geometry = validate_timing_geometry(timing)?;
        let validated = validate_custom_timing(timing, link)?;
        let mode = validated.mode;
        let target_idx = match merge {
            CustomTimingMerge::Added => self.custom_modes.len().saturating_sub(1),
            CustomTimingMerge::Deduplicated => {
                let mut found = usize::MAX;
                let mut i = 0usize;
                while i < self.custom_modes.len() {
                    if let Some(m) = self.custom_modes.get(i) {
                        if m.width == mode.width
                            && m.height == mode.height
                            && m.refresh_hz == mode.refresh_hz
                        {
                            found = i;
                            break;
                        }
                    }
                    i += 1;
                }
                found
            }
        };
        if target_idx < MAX_MODES {
            if let Some(slot) = self.custom_totals.get_mut(target_idx) {
                *slot = (geometry.htotal, geometry.vtotal);
            }
        }
        Ok(merge)
    }

    /// In-place initialization for the zeroed pool context.
    pub fn init_in_place(&mut self) {
        *self = Self::new();
    }

    /// Clears retained EDID state and all derived facts at the start of a
    /// new device session (anti-stale; nothing survives a restart).
    pub fn reset_for_start(&mut self) {
        self.edid_retained = EdidRetention::EMPTY;
        self.sink_facts = SinkFacts::NONE;
        self.viewport_plan = None;
    }

    /// Validates `bytes` and copies the validated extent into `out` without
    /// touching live retention (rollback-safe prepare step).
    ///
    /// Returns `Some(validated_blocks)` on success; any validation error, a
    /// block count above `u8::MAX`, or an extent above the 3-block retention
    /// cap (OPEN-Q1) fails closed with `None` and leaves `out` zeroed.
    pub fn prepare_edid_candidate(bytes: &[u8], out: &mut [u8; RETAINED_EDID_BYTES]) -> Option<u8> {
        let blocks = copy_validated_edid(bytes, out).ok()?;
        if blocks == 0 || blocks > MAX_RETAINED_EDID_BLOCKS {
            return None;
        }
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
        // WI-3/WI-4 store flow: decode sink facts from the validated snapshot
        // and publish whole values (any decoder Err -> NONE/None, never
        // partial/stale across generations).
        let hdr = decode_edid_hdr_info_or_none(&src[..extent]);
        let vrr = parse_vrr_range_or_none(&src[..extent]);
        self.edid_retained = EdidRetention {
            buf: src,
            validated_blocks: blocks,
            generation: next,
        };
        self.sink_facts.hdr = hdr;
        self.sink_facts.vrr = vrr;
        // New EDID generation invalidates any stale-mode viewport plan.
        self.viewport_plan = None;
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
