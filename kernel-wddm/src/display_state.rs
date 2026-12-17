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

use nv_win_core::gpu::display::child_model::{
    validate_edid_stamp, EdidStamp, HotplugError, HotplugFsm, HotplugOutcome, HotplugState,
    HpdAwareness, HpdSignal, HPD_DEFAULT_DEBOUNCE_TICKS,
};
use nv_win_core::gpu::display::color_cursor_model::{
    CscBpc, CscError, CscMatrix, LutError, SinkHdrSupport,
};
use nv_win_core::gpu::display::custom_timing_model::{
    add_custom_timing, validate_custom_timing, validate_timing_geometry, CustomLink, CustomTiming,
    CustomTimingError, CustomTimingMerge,
};
use nv_win_core::gpu::display::edid::{copy_validated_edid, parse_base_block, preferred_dtd};
use nv_win_core::gpu::display::gamma_csc_model::{
    generate_csc_preset, generate_identity_lut_plan, generate_range_lut_plan, CscPreset,
    GammaError, RangeMapping,
};
use nv_win_core::gpu::display::hdr_static_model::{decode_edid_hdr_info_or_none, SinkHdrInfo};
use nv_win_core::gpu::display::mode_list::{ModeList, MAX_MODES};
use nv_win_core::gpu::display::scaler_model::{Size, ViewportPlan};
use nv_win_core::gpu::display::vidpn_model::{
    plan_commit_viewport, plan_scaling_viewport, Scaling,
};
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

/// Fixed-buffer gamma/CSC plan (WI-8 store; validated, unprogrammed until
/// Phase C). `lut` holds `lut_values` u16 values in `lut_channels` interleaved
/// channels (`entries * channels <= 1024 * 3`, the OPEN-Q8 shape bound).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GammaPlan {
    pub lut: [u16; 1024 * 3],
    pub lut_values: usize,
    pub lut_channels: usize,
    pub csc: Option<CscMatrix>,
}

impl GammaPlan {
    pub const fn empty() -> Self {
        Self {
            lut: [0u16; 1024 * 3],
            lut_values: 0,
            lut_channels: 0,
            csc: None,
        }
    }
}

/// Gamma store request (caller-supplied policy; `white_nits` has no invented
/// default and must be supplied explicitly by any future production caller).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GammaLutRequest {
    Identity,
    SrgbToPq { white_nits: u32 },
    Range { mapping: RangeMapping, bpc: CscBpc },
}

/// Gamma store failures (diagnostic counter only in the Store phase; no DDI
/// status is surfaced by WI-0/WI-8 until Phase C).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GammaStoreError {
    Lut(GammaError),
    Csc(CscError),
    /// OPEN-Q7: the sRGB→PQ generator uses f32; kernel-side generation stays
    /// refused fail-closed until FP legality is proven (core helper remains
    /// host-tested).
    PqRefusedOpenQ7,
    Shape(LutError),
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
    /// WI-7 per-connector hotplug FSM (head 0 only pre-G5; constructed with
    /// `HpdAwareness::AlwaysConnected` so existing answers stay byte-identical).
    pub hotplug: HotplugFsm,
    /// WI-8 validated gamma/CSC plan (`None` until a valid generation; cleared
    /// on new EDID generation/start/mode change; single-use diagnostic pre-G5).
    pub gamma_plan: Option<GammaPlan>,
}

impl DisplayState {
    /// Encodes an FSM EDID generation into the nonzero `u32` retention
    /// generation (1-based; 0 remains the invalid/no-bytes marker).
    fn encode_retention_generation(fsm_generation: u64) -> Option<u32> {
        let encoded = fsm_generation.checked_add(1)?;
        if encoded == 0 || encoded > u64::from(u32::MAX) {
            return None;
        }
        Some(encoded as u32)
    }

    /// Decodes a nonzero retention generation back to the FSM generation.
    fn decode_retention_generation(stored: u32) -> Option<u64> {
        stored.checked_sub(1).map(u64::from)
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

    /// Preferred-mode active size from the current validated retained EDID
    /// (respecting the WI-7 generation gate). Pure parse of fixed structs,
    /// no allocation; caller holds `state_lock`.
    fn preferred_target_size(&self) -> Option<(u32, u32)> {
        let (blocks, src) = self.retained_descriptor_source();
        if blocks == 0 {
            return None;
        }
        let extent = usize::from(blocks) * RETAINED_EDID_BLOCK;
        let bytes = src.get(..extent)?;
        let base = parse_base_block(bytes).ok()?;
        let dtd = preferred_dtd(&base)?;
        if dtd.hactive == 0 || dtd.vactive == 0 {
            return None;
        }
        Some((dtd.hactive, dtd.vactive))
    }

    /// WI-9 CommitVidPn store consumption (caller holds `state_lock`):
    /// clear stale viewport/gamma plans for the incoming mode, then compute
    /// the WI-6 viewport plan from (source mode, target native) using the
    /// fail-closed `Scaling::Uninitialized` AspectFit fallback (requested
    /// VidPN scaling numerics UNVERIFIED, OPEN-Q9). Powered-off skips
    /// planning (stays None). The WI-8 gamma plan is computed only when a
    /// validated request exists in store; pre-G5 no request source exists, so
    /// the step clears to None (no invented request). Returns whether a
    /// viewport plan was stored. Pure integer math; no allocation/wait.
    pub fn commit_stores_for_mode(
        &mut self,
        source_width: u32,
        source_height: u32,
        powered_off: bool,
    ) -> bool {
        self.viewport_plan = None;
        self.gamma_plan = None;
        let Some((target_width, target_height)) = self.preferred_target_size() else {
            return false;
        };
        let source = Size {
            width: source_width,
            height: source_height,
        };
        let target = Some(Size {
            width: target_width,
            height: target_height,
        });
        match plan_commit_viewport(source, target, powered_off, Scaling::Uninitialized) {
            Some(plan) => {
                self.viewport_plan = Some(plan);
                true
            }
            None => false,
        }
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

    /// In-place initialization for the zeroed pool context. Returns `false`
    /// only if the FSM constructor refuses its fixed policy (cannot happen
    /// with the nonzero default debounce; caller fails allocation closed).
    #[inline(never)] // PE stack gate: keep this frame separate from add_device
    pub fn init_in_place(&mut self) -> bool {
        let Ok(hotplug) =
            HotplugFsm::new(HpdAwareness::AlwaysConnected, HPD_DEFAULT_DEBOUNCE_TICKS)
        else {
            return false;
        };
        self.edid_retained = EdidRetention::EMPTY;
        self.sink_facts = SinkFacts::NONE;
        self.custom_modes.init_empty();
        self.custom_totals = [(0, 0); MAX_MODES];
        self.viewport_plan = None;
        self.hotplug = hotplug;
        self.gamma_plan = None;
        true
    }

    /// Clears retained EDID state, derived facts and plans at the start of a
    /// new device session (anti-stale; nothing survives a restart), and
    /// re-initializes the AlwaysConnected FSM at generation 0.
    pub fn reset_for_start(&mut self) {
        self.edid_retained = EdidRetention::EMPTY;
        self.sink_facts = SinkFacts::NONE;
        self.viewport_plan = None;
        self.gamma_plan = None;
        if let Ok(hotplug) =
            HotplugFsm::new(HpdAwareness::AlwaysConnected, HPD_DEFAULT_DEBOUNCE_TICKS)
        {
            self.hotplug = hotplug;
        }
    }

    /// WI-7 hotplug observation entry: applies `observe` and clears all
    /// derived retained state on a stable disconnect transition (never
    /// serves a previous sink's bytes/facts). Errors leave state unchanged
    /// (landed FSM fail-closed contract; caller bumps its klog counter).
    /// Caller holds `state_lock`; pure model call, no allocation/wait.
    pub fn observe_hotplug(
        &mut self,
        signal: HpdSignal,
        now: u32,
    ) -> Result<HotplugOutcome, HotplugError> {
        let outcome = self.hotplug.observe(signal, now)?;
        if outcome.transition == Some(false) {
            self.edid_retained = EdidRetention::EMPTY;
            self.sink_facts = SinkFacts::NONE;
            self.viewport_plan = None;
            self.gamma_plan = None;
        }
        Ok(outcome)
    }

    /// WI-8 store pipeline (caller holds `state_lock` or is in tests; PASSIVE
    /// only conceptually for PQ, integer-only in KMD per OPEN-Q7). Generates
    /// into the caller-owned `GammaPlan` buffer after shape checks, validates
    /// every LUT via `validate_gamma_lut` (`validate_lut` monotonicity) and
    /// publishes only on full success; any failure clears the plan to `None`
    /// (never a partial/stale LUT). CSC accepts presets only (`generate_csc_preset`);
    /// generic matrices are unrepresentable here by construction. `white_nits`
    /// is caller policy (identity/range ignore it); PQ is refused in kernel
    /// (OPEN-Q7 f32 legality).
    pub fn plan_gamma_store(
        &mut self,
        request: GammaLutRequest,
        _sink: SinkHdrSupport,
        entries: usize,
        channels: usize,
        csc_preset: Option<CscPreset>,
    ) -> Result<(), GammaStoreError> {
        // Validate-all-then-publish: clear first so failure leaves None.
        self.gamma_plan = None;
        if channels == 0 {
            return Err(GammaStoreError::Shape(LutError::BadChannels));
        }
        if !(2..=1024).contains(&entries) {
            return Err(GammaStoreError::Shape(LutError::TooLong));
        }
        let values = entries
            .checked_mul(channels)
            .ok_or(GammaStoreError::Shape(LutError::TooLong))?;
        if values > 1024 * 3 {
            return Err(GammaStoreError::Shape(LutError::TooLong));
        }
        let csc = match csc_preset {
            Some(preset) => Some(generate_csc_preset(preset).map_err(GammaStoreError::Csc)?),
            None => None,
        };
        if matches!(request, GammaLutRequest::SrgbToPq { .. }) {
            // OPEN-Q7 fail-closed ruling: never call the f32 generator from
            // KMD code until FP safety is proven (core plan helper remains
            // host-tested with its sink/white-nits gates).
            return Err(GammaStoreError::PqRefusedOpenQ7);
        }
        self.gamma_plan = Some(GammaPlan::empty());
        let Some(plan) = self.gamma_plan.as_mut() else {
            return Err(GammaStoreError::Shape(LutError::Empty));
        };
        let out = plan.lut.as_mut_slice();
        let generated = match request {
            GammaLutRequest::Identity => {
                generate_identity_lut_plan(out, entries, channels).map_err(GammaStoreError::Lut)
            }
            GammaLutRequest::Range { mapping, bpc } => {
                generate_range_lut_plan(out, entries, channels, mapping, bpc)
                    .map_err(GammaStoreError::Lut)
            }
            GammaLutRequest::SrgbToPq { .. } => Err(GammaStoreError::PqRefusedOpenQ7),
        };
        match generated {
            Ok(produced) => {
                plan.lut_values = produced.saturating_mul(channels);
                plan.lut_channels = channels;
                plan.csc = csc;
                Ok(())
            }
            Err(e) => {
                self.gamma_plan = None;
                Err(e)
            }
        }
    }

    /// Clears the gamma/CSC plan store (mode change / EDID gen bump).
    pub fn clear_gamma_plan(&mut self) {
        self.gamma_plan = None;
    }

    /// Stable last-answer connection state for QueryChildStatus (never a
    /// guessed transient): AlwaysConnected/Connected -> true, Disconnected ->
    /// false. Debouncing uses the FSM's last stable answer per contract.
    pub fn stable_connected(&self) -> bool {
        matches!(self.hotplug.stable_state(), HotplugState::Connected)
    }

    /// Head-0 QueryChildStatus answer derived from `connector_input`
    /// (`AlwaysConnected` -> `(true, true)` as today). While debouncing the
    /// FSM reports `InvalidState`; answer with the last stable state, never a
    /// guessed transition. Any other FSM error fails closed to disconnected.
    /// Caller holds `state_lock`; pure model call.
    pub fn child_connected_for_query(&self) -> bool {
        match self.hotplug.connector_input(0, None) {
            Ok(input) => input.polled && input.present,
            Err(HotplugError::InvalidState) => self.stable_connected(),
            Err(_) => false,
        }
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
        // WI-7 generation publish: accept the EDID stamp for the current FSM
        // generation only after a stable Connected state (always true for
        // AlwaysConnected); stale/not-connected fetches fail closed and leave
        // the previous retention triple untouched.
        let fsm_generation = self.hotplug.edid_generation();
        let Some(next) = Self::encode_retention_generation(fsm_generation) else {
            return false;
        };
        let stamp = EdidStamp {
            generation: fsm_generation,
            blocks,
            tag: 0,
        };
        if self.hotplug.accept_edid(stamp).is_err() {
            return false;
        }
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
        // New EDID generation invalidates any stale-mode viewport/gamma plans.
        self.viewport_plan = None;
        self.gamma_plan = None;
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
        if !ret.is_servable() {
            return (0, &[]);
        }
        let Some(stamp_generation) = Self::decode_retention_generation(ret.generation) else {
            return (0, &[]);
        };
        let stamp = EdidStamp {
            generation: stamp_generation,
            blocks: ret.validated_blocks,
            tag: 0,
        };
        if validate_edid_stamp(self.hotplug.edid_generation(), stamp).is_err() {
            // Stale-generation snapshot: fail closed exactly like no source
            // (WI-1 synthetic fallback / exhaustion path).
            return (0, &[]);
        }
        (ret.validated_blocks, &ret.buf[..])
    }
}
