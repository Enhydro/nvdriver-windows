//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` mode-change matrix model
//! for gate 6c (G6-4): given EDID detailed timings and DP link options,
//! decide per-mode feasibility on HBR2/HBR3 links, compute DP stream
//! parameters, derive EVO raster timings, and plan mode A -> B
//! transitions on an already-trained link (reuse vs retrain) with
//! rollback. Evidence: **[A]** open nouveau/nvkms/EVO conventions cited
//! inline; **[V]** offline tests with spec-derived oracles. No I/O.
//!
//! Bandwidth oracle **[A]**: payload = pclk × bpp; DP1.x capacity =
//! raw_rate × lanes × 4/5 (8b/10b) — `dp_link_model::required_mbps` /
//! `available_mbps`. Enhanced framing changes blanking-symbol counts
//! (in the stream calculator), not payload capacity.
//! Stream parameters **[A]**: port of nouveau
//! `nv50_sor_dp_watermark_sst` in [`super::dp_stream_params`], fed at
//! nouveau symbol-rate units via `dp1_symbol_rate_hz` (Z2).
//! Raster derivation **[A]**: `raster_axis` convention from `evo_core`
//! (`nvkms-evo.c:6081-6115`: sync-1, blank-front-1, active+blank-front-1).

use super::dp_link_model::{available_mbps, choose_link, required_mbps, LinkRate};
use super::dp_stream_params::{
    compute_dp_stream_watermark, dp1_symbol_rate_hz, DpStreamError, DpStreamParams, DpStreamTiming,
};
use super::dsc_model::{plan_dsc, DscLink, DscMode, DscVerdict, UNSUPPORTED_DSC_CAPS};
use super::edid::{
    parse_extension, validate_edid, BaseBlock, CtaBlock, Descriptor, DetailedTiming, EdidError,
    Extension, EDID_BLOCK_LEN,
};
use super::evo_core::RasterTiming;
use super::gate5_rm_sequence_model::{
    dp_ctrl_words_full, Plan, SequenceOptions, Step, StepKind, TrainType,
    MAX_STEPS as GATE5_MAX_STEPS, OD_AVI_PACKET_SIZE, OD_GCP_PACKET_SIZE,
};
use super::mode_list::mode_from_dtd as mode_list_from_dtd;
use nv_win_abi::rm_display_ctrl::DscCaps;

/// Max EDID modes considered per matrix input.
pub const MAX_MATRIX_MODES: usize = 16;
/// Default bits per pixel (RGB888).
pub const DEFAULT_BPP: u32 = 24;
/// Matrix link choices per mode: HBR2/HBR3 x1/x2/x4 lanes.
pub const MATRIX_CHOICES: usize = 6;
/// Max feasibility entries (16 modes x 6 choices).
pub const MAX_MATRIX_ENTRIES: usize = MAX_MATRIX_MODES * MATRIX_CHOICES;
/// Max transition plan steps.
pub const MAX_TRANSITION_STEPS: usize = 16;

/// One EDID mode reduced to the fields the matrix needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MatrixMode {
    pub width: u32,
    pub height: u32,
    pub h_total: u32,
    pub v_total: u32,
    pub pixel_clock_khz: u32,
    pub interlaced: bool,
    pub preferred: bool,
}

/// Why a (mode, link) pairing is infeasible.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InfeasibleReason {
    /// Interlaced timings are not programmed by this model.
    Interlaced,
    /// Zero/invalid timing fields in the DTD.
    InvalidTiming,
    /// Payload exceeds 8b/10b link capacity.
    InsufficientBandwidth,
    /// Stream-parameter calculation refused (see `stream_error`).
    StreamCalcFailed,
    /// Raster derivation refused (blank/front/sync geometry).
    UnsupportedRaster,
}

/// Feasibility of one mode on one link choice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeFeasibility {
    pub mode_index: usize,
    pub rate: LinkRate,
    pub lanes: u8,
    pub required_mbps: u64,
    pub available_mbps: u64,
    /// Some iff feasible.
    pub stream: Option<DpStreamParams>,
    /// Some iff feasible.
    pub raster: Option<RasterTiming>,
    pub reason: Option<InfeasibleReason>,
    pub stream_error: Option<DpStreamError>,
    /// WI-5 advisory DSC feasibility column for this (mode, link choice).
    /// `None` only for raw `evaluate_mode_link` outputs; matrix builds fill
    /// it via [`dsc_verdict_for_mode`]. Never changes `feasible()`.
    pub dsc: Option<DscVerdict>,
}

impl ModeFeasibility {
    pub const fn feasible(&self) -> bool {
        self.reason.is_none()
    }
}

/// Bounded feasibility matrix (no heap): entry i = mode (i/6), choice (i%6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FeasibilityMatrix {
    pub modes: [Option<MatrixMode>; MAX_MATRIX_MODES],
    pub mode_count: usize,
    pub entries: [Option<ModeFeasibility>; MAX_MATRIX_ENTRIES],
    pub entry_count: usize,
}

impl FeasibilityMatrix {
    pub const fn empty() -> Self {
        Self {
            modes: [None; MAX_MATRIX_MODES],
            mode_count: 0,
            entries: [None; MAX_MATRIX_ENTRIES],
            entry_count: 0,
        }
    }
    /// Entry for (mode_index, rate, lanes), if computed.
    pub fn entry(&self, mode_index: usize, rate: LinkRate, lanes: u8) -> Option<ModeFeasibility> {
        let mut i = 0;
        while i < self.entry_count.min(MAX_MATRIX_ENTRIES) {
            if let Some(Some(e)) = self.entries.get(i) {
                if e.mode_index == mode_index && e.rate == rate && e.lanes == lanes {
                    return Some(*e);
                }
            }
            i += 1;
        }
        None
    }
    /// First feasible (lowest lanes, then lowest rate) choice for a mode.
    pub fn first_feasible(&self, mode_index: usize) -> Option<ModeFeasibility> {
        let mut best: Option<ModeFeasibility> = None;
        for e in self.entries.iter().flatten() {
            if e.mode_index != mode_index || !e.feasible() {
                continue;
            }
            best = match best {
                None => Some(*e),
                Some(b) => {
                    if (e.lanes, e.rate as u8) < (b.lanes, b.rate as u8) {
                        Some(*e)
                    } else {
                        Some(b)
                    }
                }
            };
        }
        best
    }
}

/// The six matrix link choices in deterministic order.
pub const fn matrix_choices() -> [(LinkRate, u8); MATRIX_CHOICES] {
    [
        (LinkRate::Hbr2, 1),
        (LinkRate::Hbr2, 2),
        (LinkRate::Hbr2, 4),
        (LinkRate::Hbr3, 1),
        (LinkRate::Hbr3, 2),
        (LinkRate::Hbr3, 4),
    ]
}

fn mode_from_dtd(d: &DetailedTiming, preferred: bool) -> Option<MatrixMode> {
    if d.hactive == 0 || d.vactive == 0 || d.pixel_clock_khz == 0 {
        return None;
    }
    let h_total = d.hactive.checked_add(d.hblank)?;
    let v_total = d.vactive.checked_add(d.vblank)?;
    if h_total == 0 || v_total == 0 {
        return None;
    }
    Some(MatrixMode {
        width: d.hactive,
        height: d.vactive,
        h_total,
        v_total,
        pixel_clock_khz: d.pixel_clock_khz,
        interlaced: d.interlaced,
        preferred,
    })
}

/// Build matrix modes directly from detailed timings (first = preferred
/// when `preferred_flags` says so; here: index 0 preferred).
pub fn modes_from_dtds(dtds: &[DetailedTiming]) -> [Option<MatrixMode>; MAX_MATRIX_MODES] {
    let mut out = [None; MAX_MATRIX_MODES];
    let mut n = 0usize;
    let mut first = true;
    for d in dtds.iter() {
        if n >= MAX_MATRIX_MODES {
            break;
        }
        if let Some(m) = mode_from_dtd(d, first) {
            first = false;
            if let Some(slot) = out.get_mut(n) {
                *slot = Some(m);
            }
            n += 1;
        }
    }
    out
}

/// Build matrix modes from parsed EDID blocks (base DTDs, then CTA DTDs).
pub fn modes_from_edid(
    base: &BaseBlock,
    cta: Option<&CtaBlock>,
) -> [Option<MatrixMode>; MAX_MATRIX_MODES] {
    let mut dtds: [DetailedTiming; MAX_MATRIX_MODES] = [DetailedTiming {
        pixel_clock_khz: 0,
        hactive: 0,
        hblank: 0,
        hsync_offset: 0,
        hsync_width: 0,
        hsync_positive: true,
        vactive: 0,
        vblank: 0,
        vsync_offset: 0,
        vsync_width: 0,
        vsync_positive: true,
        interlaced: false,
        hsize_mm: 0,
        vsize_mm: 0,
    }; MAX_MATRIX_MODES];
    let mut n = 0usize;
    for d in base.descriptors.iter() {
        if let Descriptor::Detailed(dt) = d {
            if n < MAX_MATRIX_MODES {
                if let Some(slot) = dtds.get_mut(n) {
                    *slot = *dt;
                }
                n += 1;
            }
        }
    }
    if let Some(c) = cta {
        for d in c.dtds.iter().flatten() {
            if n >= MAX_MATRIX_MODES {
                break;
            }
            if let Some(slot) = dtds.get_mut(n) {
                *slot = *d;
            }
            n += 1;
        }
    }
    match dtds.get(..n) {
        Some(slice) => modes_from_dtds(slice),
        None => [None; MAX_MATRIX_MODES],
    }
}

fn raster_axis(active: u32, blank: u32, front: u32, sync: u32) -> Option<(u16, u16, u16)> {
    // `evo_core::raster_axis` convention (nvkms-evo.c:6081-6115).
    if sync == 0 || blank < front.checked_add(sync)? {
        return None;
    }
    let after_front = blank - front;
    let sync_end = u16::try_from(sync - 1).ok()?;
    let blank_end = u16::try_from(after_front - 1).ok()?;
    let blank_start = u16::try_from(active.checked_add(after_front)? - 1).ok()?;
    Some((sync_end, blank_end, blank_start))
}

/// EVO raster timing for a DTD (None on unsupported geometry/overflow).
pub fn raster_from_dtd(d: &DetailedTiming) -> Option<RasterTiming> {
    if d.hactive > u16::MAX as u32 || d.vactive > u16::MAX as u32 {
        return None;
    }
    let total_width = d.hactive.checked_add(d.hblank)?;
    let total_height = d.vactive.checked_add(d.vblank)?;
    if total_width > u16::MAX as u32 || total_height > u16::MAX as u32 {
        return None;
    }
    let (h_sync_end, h_blank_end, h_blank_start) =
        raster_axis(d.hactive, d.hblank, d.hsync_offset, d.hsync_width)?;
    let (v_sync_end, v_blank_end, v_blank_start) =
        raster_axis(d.vactive, d.vblank, d.vsync_offset, d.vsync_width)?;
    Some(RasterTiming {
        active_width: d.hactive as u16,
        active_height: d.vactive as u16,
        total_width: total_width as u16,
        total_height: total_height as u16,
        h_sync_end,
        v_sync_end,
        h_blank_end,
        v_blank_end,
        h_blank_start,
        v_blank_start,
        pixel_clock_khz: d.pixel_clock_khz,
    })
}

/// Evaluate one (mode, link) pairing. `bpp` 24 = RGB888.
pub fn evaluate_mode_link(
    mode_index: usize,
    mode: &MatrixMode,
    dtd: Option<&DetailedTiming>,
    rate: LinkRate,
    lanes: u8,
    bpp: u32,
) -> ModeFeasibility {
    let required = required_mbps(mode.pixel_clock_khz, bpp);
    let available = available_mbps(rate, lanes);
    let base = ModeFeasibility {
        mode_index,
        rate,
        lanes,
        required_mbps: required,
        available_mbps: available,
        stream: None,
        raster: None,
        reason: None,
        stream_error: None,
        dsc: None,
    };
    if mode.interlaced {
        return ModeFeasibility {
            reason: Some(InfeasibleReason::Interlaced),
            ..base
        };
    }
    if mode.width == 0
        || mode.height == 0
        || mode.pixel_clock_khz == 0
        || mode.h_total <= mode.width
    {
        return ModeFeasibility {
            reason: Some(InfeasibleReason::InvalidTiming),
            ..base
        };
    }
    if required > available {
        return ModeFeasibility {
            reason: Some(InfeasibleReason::InsufficientBandwidth),
            ..base
        };
    }
    let sym_rate = match dp1_symbol_rate_hz(rate.dpcd_code() as u32) {
        Some(v) => v,
        None => {
            return ModeFeasibility {
                reason: Some(InfeasibleReason::StreamCalcFailed),
                stream_error: Some(DpStreamError::UnknownLinkRate),
                ..base
            }
        }
    };
    let timing = DpStreamTiming {
        pixel_clock_hz: u64::from(mode.pixel_clock_khz) * 1000,
        surface_width: mode.width,
        raster_width: mode.h_total,
        bits_per_component: bpp / 3,
        enhanced_framing: true,
        increased_watermark: false,
    };
    let stream = match compute_dp_stream_watermark(&timing, sym_rate, u32::from(lanes)) {
        Ok(sp) => sp,
        Err(e) => {
            return ModeFeasibility {
                reason: Some(InfeasibleReason::StreamCalcFailed),
                stream_error: Some(e),
                ..base
            }
        }
    };
    let raster = match dtd.and_then(raster_from_dtd) {
        Some(r) => r,
        None => {
            return ModeFeasibility {
                reason: Some(InfeasibleReason::UnsupportedRaster),
                stream: Some(stream),
                ..base
            }
        }
    };
    ModeFeasibility {
        stream: Some(stream),
        raster: Some(raster),
        ..base
    }
}

/// Evaluate the advisory DSC column for one (mode, link choice) pairing.
///
/// Pure planner call (`dsc_model::plan_dsc`): `required_format_bit` must be a
/// caller-pinned single bit matching the sink mask; `fec_supported` is the
/// sink/link FEC capability. The uncompressed-first short-circuit means an
/// unsupported/zero `caps` never changes whether an uncompressed mode fits.
pub fn dsc_verdict_for_mode(
    mode: &MatrixMode,
    rate: LinkRate,
    lanes: u8,
    bpp: u32,
    caps: &DscCaps,
    required_format_bit: u32,
    fec_supported: bool,
) -> DscVerdict {
    plan_dsc(
        &DscMode {
            width: mode.width,
            pixel_clock_khz: mode.pixel_clock_khz,
            uncompressed_bpp: bpp,
        },
        &DscLink {
            rate,
            lanes,
            fec_supported,
        },
        caps,
        required_format_bit,
    )
}

fn build_feasibility_matrix(
    modes: &[Option<MatrixMode>; MAX_MATRIX_MODES],
    dtds: &[DetailedTiming],
    bpp: u32,
    caps: &DscCaps,
    required_format_bit: u32,
    fec_supported: bool,
) -> FeasibilityMatrix {
    let mut m = FeasibilityMatrix::empty();
    let mut mi = 0usize;
    while mi < MAX_MATRIX_MODES {
        if let Some(Some(mode)) = modes.get(mi) {
            if let Some(slot) = m.modes.get_mut(m.mode_count) {
                *slot = Some(*mode);
            }
            let dtd = dtds.get(mi);
            for (rate, lanes) in matrix_choices() {
                if m.entry_count >= MAX_MATRIX_ENTRIES {
                    break;
                }
                let mut e = evaluate_mode_link(mi, mode, dtd, rate, lanes, bpp);
                e.dsc = Some(dsc_verdict_for_mode(
                    mode,
                    rate,
                    lanes,
                    bpp,
                    caps,
                    required_format_bit,
                    fec_supported,
                ));
                if let Some(slot) = m.entries.get_mut(m.entry_count) {
                    *slot = Some(e);
                }
                m.entry_count += 1;
            }
            m.mode_count += 1;
        }
        mi += 1;
    }
    m
}

/// Build the full feasibility matrix (bpp=24) for modes paired with
/// their source DTDs (same indexing as `modes`).
///
/// The DSC column is computed with [`UNSUPPORTED_DSC_CAPS`] (default sink:
/// no DSC declared), so no mode's base feasibility changes by default and
/// every DSC verdict is `UncompressedFits` or `Infeasible(UnsupportedBySink)`
/// for valid modes. Call [`feasibility_matrix_with_dsc`] for sink-declared
/// caps; the column stays advisory (never flips `feasible()`).
pub fn feasibility_matrix(
    modes: &[Option<MatrixMode>; MAX_MATRIX_MODES],
    dtds: &[DetailedTiming],
    bpp: u32,
) -> FeasibilityMatrix {
    build_feasibility_matrix(modes, dtds, bpp, &UNSUPPORTED_DSC_CAPS, 0, false)
}

/// Build the feasibility matrix with a sink-declared DSC cap set and
/// caller-pinned format/FEC inputs for the advisory DSC column.
pub fn feasibility_matrix_with_dsc(
    modes: &[Option<MatrixMode>; MAX_MATRIX_MODES],
    dtds: &[DetailedTiming],
    bpp: u32,
    caps: &DscCaps,
    required_format_bit: u32,
    fec_supported: bool,
) -> FeasibilityMatrix {
    build_feasibility_matrix(modes, dtds, bpp, caps, required_format_bit, fec_supported)
}

/// Cap on driver-originated supplemental monitor modes (ports the bounded
/// `mode_list::MAX_MODES` cap; kernel supplies the output storage).
pub const MAX_SUPPLEMENTAL_MODES: usize = 64;

/// One driver-originated supplemental monitor timing with full raster
/// geometry (for the WDK video-signal info serialization).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SupplementalMode {
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
    pub pixel_clock_khz: u32,
    pub h_total: u32,
    pub v_total: u32,
    pub preferred: bool,
}

/// Empty/default signal used only as zeroed array storage.
impl SupplementalMode {
    pub const EMPTY: Self = Self {
        width: 0,
        height: 0,
        refresh_hz: 0,
        pixel_clock_khz: 0,
        h_total: 0,
        v_total: 0,
        preferred: false,
    };
}

fn push_dtd_supplemental(
    dtd: &DetailedTiming,
    preferred: bool,
    bpp: u32,
    out: &mut [SupplementalMode],
    len: &mut usize,
) {
    let Some(mode) = mode_list_from_dtd(dtd, preferred) else {
        return;
    };
    if mode.interlaced {
        return;
    }
    let (Some(h_total), Some(v_total)) = (
        dtd.hactive.checked_add(dtd.hblank),
        dtd.vactive.checked_add(dtd.vblank),
    ) else {
        return;
    };
    if h_total <= dtd.hactive || v_total <= dtd.vactive {
        return;
    }
    let mm = MatrixMode {
        width: dtd.hactive,
        height: dtd.vactive,
        h_total,
        v_total,
        pixel_clock_khz: dtd.pixel_clock_khz,
        interlaced: false,
        preferred,
    };
    // Feasibility gate via the base matrix column only (DSC column stays
    // advisory and must never offer a mode by itself; WI-5/WI-2).
    let feasible = matrix_choices()
        .iter()
        .any(|&(rate, lanes)| evaluate_mode_link(0, &mm, Some(dtd), rate, lanes, bpp).feasible());
    if !feasible {
        return;
    }
    // Dedupe on (width, height, refresh_hz) like ModeList::push, promoting
    // preferred onto an existing duplicate.
    let mut i = 0usize;
    while i < *len && i < out.len() {
        if let Some(existing) = out.get_mut(i) {
            if existing.width == mode.width
                && existing.height == mode.height
                && existing.refresh_hz == mode.refresh_hz
            {
                existing.preferred = existing.preferred || preferred;
                return;
            }
        }
        i += 1;
    }
    if *len < out.len() {
        if let Some(slot) = out.get_mut(*len) {
            *slot = SupplementalMode {
                width: mode.width,
                height: mode.height,
                refresh_hz: mode.refresh_hz,
                pixel_clock_khz: mode.pixel_clock_khz,
                h_total,
                v_total,
                preferred,
            };
            *len += 1;
        }
    }
}

fn collect_base_dtd_supplementals(
    base: &BaseBlock,
    bpp: u32,
    out: &mut [SupplementalMode],
    len: &mut usize,
) {
    let mut first = true;
    for d in base.descriptors.iter() {
        if let Descriptor::Detailed(dt) = d {
            let preferred = first;
            first = false;
            push_dtd_supplemental(dt, preferred, bpp, out, len);
        }
    }
}

fn collect_cta_supplementals(
    cta: &CtaBlock,
    bpp: u32,
    out: &mut [SupplementalMode],
    len: &mut usize,
) {
    for d in cta.dtds.iter().flatten() {
        push_dtd_supplemental(d, false, bpp, out, len);
    }
}

/// Collect matrix-feasible supplemental monitor modes from a validated
/// multi-block EDID (WI-2 base-list offering).
///
/// Only timing-complete DTDs (base descriptors + CTA DTDs) are eligible:
/// VIC/established/standard entries without blanking cannot be serialized
/// as a truthful video-signal raster, and DisplayID mode parsing is OPEN-Q2
/// (fail-closed: no guessed modes). Each candidate is gated on the base
/// uncompressed matrix feasibility across the canonical HBR2/HBR3 link
/// choices (the advisory DSC column is deliberately ignored). Output is
/// deduplicated on (w, h, hz) and capped at `out.len()`; returns the count
/// written. Any EDID validation error propagates (fail-closed).
#[inline(never)] // PE stack gate: keep this frame separate from recommend_monitor_modes
pub fn collect_edid_supplemental_modes(
    edid: &[u8],
    bpp: u32,
    out: &mut [SupplementalMode],
) -> Result<usize, EdidError> {
    let want = {
        let (base, want) = validate_edid(edid)?;
        let mut len = 0usize;
        collect_base_dtd_supplementals(&base, bpp, out, &mut len);
        (want, len)
    };
    let (ext_count, mut len) = want;
    let mut i = 0usize;
    while i < ext_count {
        let off = EDID_BLOCK_LEN
            .checked_mul(i + 1)
            .ok_or(EdidError::ShortBuffer { offset: edid.len() })?;
        let end = off
            .checked_add(EDID_BLOCK_LEN)
            .ok_or(EdidError::ShortBuffer { offset: off })?;
        let block = edid
            .get(off..end)
            .ok_or(EdidError::ShortBuffer { offset: off })?;
        if let Extension::Cta(cta) = parse_extension(block, i + 1)? {
            collect_cta_supplementals(&cta, bpp, out, &mut len);
        }
        i += 1;
    }
    Ok(len)
}

/// Currently trained link the panel is running on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrainedLink {
    pub rate: LinkRate,
    pub lanes: u8,
}

/// Transition strategy chosen for mode A -> B.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransitionKind {
    /// B fits the already-trained link: blank, reconfigure stream, unblank.
    ReuseLink,
    /// B needs a different link config: blank, retrain (Gate5a), unblank.
    RetrainLink,
}

/// Why transition planning refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatrixError {
    TargetInfeasible,
    SourceOrTargetInterlaced,
    InvalidTiming,
    BadDpCtrlWord,
}

/// A planned A -> B transition on an already-trained link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TransitionPlan {
    pub kind: TransitionKind,
    pub target_rate: LinkRate,
    pub target_lanes: u8,
    pub target_stream: Option<DpStreamParams>,
    pub steps: Plan,
}

/// Plan A -> B. Reuse when `current` link carries B (no DP_CTRL train);
/// otherwise retrain at the minimal sufficient link (`choose_link`).
/// Order mirrors the gate-5 envelope: GCP AVMute blank first, train
/// bracket (retrain only), stream config, AVI, GCP unblank last.
/// Rollback for any prefix: `gate5_rm_sequence_model::rollback_plan`.
pub fn plan_transition(
    current: &TrainedLink,
    from: &MatrixMode,
    to: &MatrixMode,
    to_dtd: Option<&DetailedTiming>,
    display_id: u32,
    head_idx: u32,
    sor_number: u32,
) -> Result<TransitionPlan, MatrixError> {
    if from.interlaced || to.interlaced {
        return Err(MatrixError::SourceOrTargetInterlaced);
    }
    if to.width == 0 || to.pixel_clock_khz == 0 || to.h_total <= to.width {
        return Err(MatrixError::InvalidTiming);
    }
    let cur_entry = evaluate_mode_link(0, to, to_dtd, current.rate, current.lanes, DEFAULT_BPP);
    let (kind, rate, lanes, stream) = if cur_entry.feasible() {
        (
            TransitionKind::ReuseLink,
            current.rate,
            current.lanes,
            cur_entry.stream,
        )
    } else {
        let (r, l) = choose_link(to.pixel_clock_khz, DEFAULT_BPP, LinkRate::Hbr3, 4)
            .ok_or(MatrixError::TargetInfeasible)?;
        let e = evaluate_mode_link(0, to, to_dtd, r, l, DEFAULT_BPP);
        if !e.feasible() {
            return Err(MatrixError::TargetInfeasible);
        }
        (TransitionKind::RetrainLink, r, l, e.stream)
    };
    let _ = display_id;
    let mut steps = [Step {
        kind: StepKind::GetSupported,
        arg: 0,
        arg2: 0,
    }; GATE5_MAX_STEPS];
    let mut n = 0usize;
    let mut push = |kind: StepKind, arg: u32, arg2: u32| {
        if n < MAX_TRANSITION_STEPS {
            if let Some(slot) = steps.get_mut(n) {
                *slot = Step { kind, arg, arg2 };
            }
            n += 1;
        }
    };
    push(
        StepKind::OdPacketGcpAvMuteEnable,
        OD_GCP_PACKET_SIZE,
        head_idx,
    );
    if kind == TransitionKind::RetrainLink {
        let (cmd, data) = dp_ctrl_words_full(
            lanes as u32,
            rate.dpcd_code() as u32,
            TrainType::Normal,
            false,
            false,
        )
        .map_err(|_| MatrixError::BadDpCtrlWord)?;
        push(StepKind::NotifyLtStart, 1, 0);
        push(StepKind::DpCtrlTrain, cmd, data);
        push(StepKind::NotifyLtEnd, 0, 0);
    }
    push(StepKind::DpConfigStream, head_idx, sor_number);
    push(StepKind::OdPacketAviEnable, OD_AVI_PACKET_SIZE, head_idx);
    push(
        StepKind::OdPacketGcpAvMuteDisable,
        OD_GCP_PACKET_SIZE,
        head_idx,
    );
    let _ = from;
    Ok(TransitionPlan {
        kind,
        target_rate: rate,
        target_lanes: lanes,
        target_stream: stream,
        steps: Plan { steps, len: n },
    })
}

/// Options type re-export anchor: transitions always use the GSP_RM
/// (no serializer main-link bracket) convention of OQ-2.
pub const TRANSITION_OPTIONS_GSP_RM: SequenceOptions = SequenceOptions::GSP_RM;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::display::gate5_rm_sequence_model::rollback_plan;

    #[allow(clippy::too_many_arguments)]
    fn dtd(
        pclk: u32,
        w: u32,
        hb: u32,
        hf: u32,
        hs: u32,
        h: u32,
        vb: u32,
        vf: u32,
        vs: u32,
    ) -> DetailedTiming {
        DetailedTiming {
            pixel_clock_khz: pclk,
            hactive: w,
            hblank: hb,
            hsync_offset: hf,
            hsync_width: hs,
            hsync_positive: true,
            vactive: h,
            vblank: vb,
            vsync_offset: vf,
            vsync_width: vs,
            vsync_positive: true,
            interlaced: false,
            hsize_mm: 0,
            vsize_mm: 0,
        }
    }
    fn mode_1080p60() -> (DetailedTiming, MatrixMode) {
        let d = dtd(148_500, 1920, 280, 88, 44, 1080, 45, 4, 5);
        (d, mode_from_dtd(&d, true).unwrap())
    }

    #[test]
    fn oracle_table_bandwidth_and_stream() {
        // Oracles restated from contracts: payload = pclk*bpp/1000 Mbps;
        // capacity = raw*lanes*4/5 (8b/10b); stream = nouveau SST math.
        let (d, m) = mode_1080p60();
        let e = evaluate_mode_link(0, &m, Some(&d), LinkRate::Hbr2, 1, 24);
        assert!(e.feasible());
        assert_eq!(e.required_mbps, 3564); // 148.5MHz*24/1000
        assert_eq!(e.available_mbps, 4320); // 5400*1*4/5
        let sp = e.stream.unwrap();
        assert_eq!(
            (sp.watermark, sp.h_blank_sym, sp.v_blank_sym),
            (20, 947, 6796)
        );
        let r = e.raster.unwrap();
        assert_eq!(
            (r.h_sync_end, r.h_blank_end, r.h_blank_start),
            (43, 191, 2111)
        );
        assert_eq!((r.total_width, r.total_height), (2200, 1125));

        // 4K60: need 14256 Mbps. HBR2x1 (4320) no; HBR3x2 (12960) no;
        // HBR2x4 (17280) yes; HBR3x4 (25920) yes.
        let d4 = dtd(594_000, 3840, 560, 176, 88, 2160, 90, 8, 10);
        let m4 = mode_from_dtd(&d4, false).unwrap();
        assert_eq!(required_mbps(594_000, 24), 14_256);
        assert!(!evaluate_mode_link(0, &m4, Some(&d4), LinkRate::Hbr2, 1, 24).feasible());
        assert!(!evaluate_mode_link(0, &m4, Some(&d4), LinkRate::Hbr3, 2, 24).feasible());
        assert!(evaluate_mode_link(0, &m4, Some(&d4), LinkRate::Hbr2, 4, 24).feasible());
        assert!(evaluate_mode_link(0, &m4, Some(&d4), LinkRate::Hbr3, 4, 24).feasible());

        // 1440p60 (241.5MHz): need 5796. HBR2x1 (4320) no; HBR2x2 yes.
        let d1440 = dtd(241_500, 2560, 160, 48, 32, 1440, 41, 3, 5);
        let m1440 = mode_from_dtd(&d1440, false).unwrap();
        assert!(!evaluate_mode_link(0, &m1440, Some(&d1440), LinkRate::Hbr2, 1, 24).feasible());
        assert!(evaluate_mode_link(0, &m1440, Some(&d1440), LinkRate::Hbr2, 2, 24).feasible());

        // 720p60 + 1080p50/30 + odd 1280x800 all fit HBR2x1.
        for dt in [
            dtd(74_250, 1280, 370, 110, 40, 720, 30, 5, 5),
            dtd(123_750, 1920, 280, 88, 44, 1080, 45, 4, 5),
            dtd(74_250, 1920, 280, 88, 44, 1080, 45, 4, 5),
            dtd(83_500, 1280, 320, 48, 32, 800, 100, 3, 6),
        ] {
            let mm = mode_from_dtd(&dt, false).unwrap();
            assert!(
                evaluate_mode_link(0, &mm, Some(&dt), LinkRate::Hbr2, 1, 24).feasible(),
                "{}x{}@{}kHz",
                mm.width,
                mm.height,
                mm.pixel_clock_khz
            );
        }
        // Interlaced refuses as Interlaced (not bandwidth).
        let mut di = mode_1080p60().0;
        di.interlaced = true;
        let mi = mode_from_dtd(&di, false).unwrap();
        assert_eq!(
            evaluate_mode_link(0, &mi, Some(&di), LinkRate::Hbr3, 4, 24).reason,
            Some(InfeasibleReason::Interlaced)
        );
    }

    #[test]
    fn feasibility_monotonic_in_lanes_and_rate() {
        let (d, m) = mode_1080p60();
        // Any feasible (rate,lanes) stays feasible at more lanes / higher rate.
        for (r1, l1) in matrix_choices() {
            if !evaluate_mode_link(0, &m, Some(&d), r1, l1, 24).feasible() {
                continue;
            }
            assert!(evaluate_mode_link(0, &m, Some(&d), r1, 4, 24).feasible());
            assert!(evaluate_mode_link(0, &m, Some(&d), LinkRate::Hbr3, l1, 24).feasible());
        }
        // Matrix build: 2 modes x 6 choices, first-feasible picks HBR2x1.
        let d720 = dtd(74_250, 1280, 370, 110, 40, 720, 30, 5, 5);
        let modes = modes_from_dtds(&[d, d720]);
        let mx = feasibility_matrix(&modes, &[d, d720], 24);
        assert_eq!((mx.mode_count, mx.entry_count), (2, 12));
        let f = mx.first_feasible(0).unwrap();
        assert_eq!((f.rate, f.lanes), (LinkRate::Hbr2, 1));
        assert!(mx.entry(1, LinkRate::Hbr2, 1).unwrap().feasible());
    }

    fn expected_undo(forward: StepKind) -> Option<StepKind> {
        // Restated from gate5 rollback semantics (reverse, prefix-only).
        match forward {
            StepKind::OdPacketGcpAvMuteEnable | StepKind::OdPacketAviEnable => {
                Some(StepKind::RbOdPacketDisable)
            }
            StepKind::NotifyLtStart => Some(StepKind::NotifyLtEnd),
            StepKind::DpCtrlTrain => Some(StepKind::RbDpCtrlDisableLinkConfig),
            StepKind::DpConfigStream => Some(StepKind::RbDpConfigStreamDisable),
            _ => None,
        }
    }

    #[test]
    fn transition_reuse_vs_retrain_and_rollback_property() {
        let (d1080, m1080) = mode_1080p60();
        let d720 = dtd(74_250, 1280, 370, 110, 40, 720, 30, 5, 5);
        let m720 = mode_from_dtd(&d720, false).unwrap();
        let d4 = dtd(594_000, 3840, 560, 176, 88, 2160, 90, 8, 10);
        let m4 = mode_from_dtd(&d4, false).unwrap();

        // 1080p60 (link HBR3x4 untrained-change) -> 720p60: reuse.
        let cur = TrainedLink {
            rate: LinkRate::Hbr3,
            lanes: 4,
        };
        let t = plan_transition(&cur, &m1080, &m720, Some(&d720), 0x800, 0, 0).unwrap();
        assert_eq!(t.kind, TransitionKind::ReuseLink);
        assert!(t.steps.steps[..t.steps.len]
            .iter()
            .all(|s| s.kind != StepKind::DpCtrlTrain));
        assert_eq!(t.steps.steps[0].kind, StepKind::OdPacketGcpAvMuteEnable);
        assert_eq!(
            t.steps.steps[t.steps.len - 1].kind,
            StepKind::OdPacketGcpAvMuteDisable
        );

        // 720p60 on HBR2x1 -> 4K60: retrain at minimal link (HBR2x4:
        // choose_link walks lanes 1,2 then HBR2x4=17280 >= 14256).
        let cur = TrainedLink {
            rate: LinkRate::Hbr2,
            lanes: 1,
        };
        let t = plan_transition(&cur, &m720, &m4, Some(&d4), 0x800, 0, 0).unwrap();
        assert_eq!(t.kind, TransitionKind::RetrainLink);
        assert_eq!((t.target_rate, t.target_lanes), (LinkRate::Hbr2, 4));
        let pos = |k: StepKind| {
            t.steps.steps[..t.steps.len]
                .iter()
                .position(|s| s.kind == k)
                .unwrap()
        };
        assert!(pos(StepKind::OdPacketGcpAvMuteEnable) < pos(StepKind::DpCtrlTrain));
        assert!(pos(StepKind::DpCtrlTrain) < pos(StepKind::DpConfigStream));
        assert!(pos(StepKind::OdPacketAviEnable) < pos(StepKind::OdPacketGcpAvMuteDisable));
        assert!(t.target_stream.is_some());

        // Failure-at-every-step: rollback == reverse mapped prefix.
        for plan in [t.steps] {
            for cut in 0..=plan.len {
                let mut done = [false; 32];
                for slot in done.iter_mut().take(cut) {
                    *slot = true;
                }
                let rb = rollback_plan(&plan, &done);
                let mut want: [Option<StepKind>; 16] = [None; 16];
                let mut wn = 0usize;
                let mut i = cut;
                while i > 0 {
                    i -= 1;
                    if let Some(u) = plan.steps.get(i).and_then(|s| expected_undo(s.kind)) {
                        if let Some(slot) = want.get_mut(wn) {
                            *slot = Some(u);
                        }
                        wn += 1;
                    }
                }
                assert_eq!(rb.len, wn, "cut {cut}");
                for (j, s) in rb.steps.iter().take(rb.len).enumerate() {
                    assert_eq!(Some(s.kind), want[j], "cut {cut} undo {j}");
                }
            }
        }
        let _ = d1080;
    }

    #[test]
    fn wi5_dsc_column_default_golden_and_advisory_with_caps() {
        use super::super::dsc_model::{DscInfeasibleReason, DscVerdict, UNSUPPORTED_DSC_CAPS};
        use nv_win_abi::rm_display_ctrl::DscCaps;
        let (d1080, m1080) = mode_1080p60();
        // 4K60 needs 14256 Mbps: HBR3x2 (12960) is uncompressed-infeasible
        // but DSC-possible with declared caps.
        let d4k = dtd(594_000, 3840, 560, 176, 88, 2160, 90, 8, 10);
        let m4k = mode_from_dtd(&d4k, false).unwrap();
        // 8K-class pclk exceeds even HBR3x4 uncompressed capacity (25920).
        let d8k = dtd(2_376_000, 7680, 1600, 400, 200, 4320, 400, 40, 40);
        let _m8k = mode_from_dtd(&d8k, false).unwrap();
        let modes = modes_from_dtds(&[d1080, d4k, d8k]);
        let mx = feasibility_matrix(&modes, &[d1080, d4k, d8k], 24);

        // Golden diff vs base semantics: the base (uncompressed) feasibility
        // and reason of every entry equals a direct evaluate_mode_link call —
        // the DSC column changes nothing.
        for mi in 0..mx.mode_count {
            for (rate, lanes) in matrix_choices() {
                let e = mx.entry(mi, rate, lanes).unwrap();
                let mode = mx.modes[mi].unwrap();
                let dtd = [d1080, d4k, d8k][mi];
                let base = evaluate_mode_link(mi, &mode, Some(&dtd), rate, lanes, 24);
                assert_eq!(e.feasible(), base.feasible(), "mode {mi} {rate:?}x{lanes}");
                assert_eq!(e.reason, base.reason);
                assert_eq!(e.required_mbps, base.required_mbps);
                assert_eq!(e.available_mbps, base.available_mbps);
                assert!(e.dsc.is_some(), "matrix fills the advisory DSC column");
            }
        }
        // Default unsupported caps: every valid-mode verdict is either
        // UncompressedFits or Infeasible(UnsupportedBySink) — never a new
        // feasible offer.
        for e in mx.entries.iter().flatten() {
            match e.dsc.unwrap() {
                DscVerdict::UncompressedFits { .. } => assert!(e.feasible()),
                DscVerdict::Infeasible(DscInfeasibleReason::UnsupportedBySink) => {
                    assert_eq!(e.required_mbps > e.available_mbps, !e.feasible());
                }
                other => panic!("unexpected default-caps DSC verdict {other:?}"),
            }
        }
        assert!(matches!(
            mx.entry(0, LinkRate::Hbr2, 1).unwrap().dsc,
            Some(DscVerdict::UncompressedFits { .. })
        ));
        assert_eq!(
            mx.entry(2, LinkRate::Hbr3, 4).unwrap().dsc,
            Some(DscVerdict::Infeasible(
                DscInfeasibleReason::UnsupportedBySink
            ))
        );

        // Sink-declared caps: 4K60/HBR3x2 gains a DscRequiredFeasible column
        // verdict while the base feasibility stays false (advisory only).
        let caps = DscCaps {
            supported: true,
            format_mask: 0x1,
            line_buf_kb: 1,
            rate_buf_kb: 1,
            bpp_precision: 4,
            max_slices: 16,
            line_buf_depth: 1,
        };
        let with = feasibility_matrix_with_dsc(&modes, &[d1080, d4k, d8k], 24, &caps, 0x1, true);
        let e4k = with.entry(1, LinkRate::Hbr3, 2).unwrap();
        assert!(
            !e4k.feasible(),
            "base uncompressed feasibility must stay false"
        );
        assert!(
            matches!(e4k.dsc, Some(DscVerdict::DscRequiredFeasible(_))),
            "expected DSC-required-feasible column, got {:?}",
            e4k.dsc
        );
        // Ambiguous format mask -> infeasible, never a guessed pick.
        let ambiguous = DscCaps {
            format_mask: 0x3,
            ..caps
        };
        let amb =
            feasibility_matrix_with_dsc(&modes, &[d1080, d4k, d8k], 24, &ambiguous, 0x1, true);
        assert_eq!(
            amb.entry(1, LinkRate::Hbr3, 2).unwrap().dsc,
            Some(DscVerdict::Infeasible(
                DscInfeasibleReason::AmbiguousFormatMask
            ))
        );
        // FEC required-but-absent -> FecUnavailable.
        let no_fec = feasibility_matrix_with_dsc(&modes, &[d1080, d4k, d8k], 24, &caps, 0x1, false);
        assert_eq!(
            no_fec.entry(1, LinkRate::Hbr3, 2).unwrap().dsc,
            Some(DscVerdict::Infeasible(DscInfeasibleReason::FecUnavailable))
        );
        // Zero-caps helper equals the default matrix column.
        assert_eq!(
            dsc_verdict_for_mode(&m4k, LinkRate::Hbr3, 2, 24, &UNSUPPORTED_DSC_CAPS, 0, false),
            DscVerdict::Infeasible(DscInfeasibleReason::UnsupportedBySink)
        );
        // Invalid mode fails closed in the column too.
        let bad = MatrixMode { width: 0, ..m1080 };
        assert_eq!(
            dsc_verdict_for_mode(&bad, LinkRate::Hbr2, 1, 24, &caps, 0x1, true),
            DscVerdict::Infeasible(DscInfeasibleReason::InvalidMode)
        );
    }

    #[test]
    fn fuzz_malformed_edid_and_timings_no_panic() {
        let mut state: u64 = 0xED1D_0001;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..500 {
            let mut buf = [0u8; 128];
            for b in buf.iter_mut() {
                *b = next() as u8;
            }
            if let Ok(base) = super::super::edid::parse_base_block(&buf) {
                let modes = modes_from_edid(&base, None);
                let mx = feasibility_matrix(&modes, &[], 24);
                let _ = mx.mode_count;
            }
            // Random DTD fields through the evaluators.
            let dt = dtd(
                (next() % 1_000_000) as u32,
                (next() % 8000) as u32,
                (next() % 1000) as u32,
                (next() % 200) as u32,
                (next() % 100) as u32,
                (next() % 5000) as u32,
                (next() % 500) as u32,
                (next() % 50) as u32,
                (next() % 50) as u32,
            );
            if let Some(m) = mode_from_dtd(&dt, false) {
                for (r, l) in matrix_choices() {
                    let _ = evaluate_mode_link(0, &m, Some(&dt), r, l, 24);
                }
            }
            let _ = raster_from_dtd(&dt);
        }
    }
}
