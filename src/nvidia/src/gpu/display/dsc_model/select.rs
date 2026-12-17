//! Deterministic DSC slice/bpp selection for a fixed link capacity.
//!
//! The candidate slice counts are powers of two up to the model cap
//! because `DscCaps` exposes only a numeric `max_slices` ceiling, not the
//! DPCD slice-capability bitmap or max slice width (OPEN).

use super::{
    dsc_required_mbps, DscMode, DscSelection, DSC_MAX_MODEL_SLICES, DSC_MAX_PPS_BPP_X16,
    DSC_MIN_BPP_X16,
};

/// Model slice-count candidates (public DPCD slice capability values).
const CANDIDATE_SLICE_COUNTS: [u32; 5] = [1, 2, 4, 8, 16];

/// Highest feasible `(bpp_x16, required_mbps)` for one slice count, or
/// `None` when even the 6.0 bpp floor does not fit.
fn best_bpp_for_slices(
    mode: &DscMode,
    slice_count: u32,
    dsc_capacity_mbps: u64,
    upper_bpp_x16: u32,
) -> Option<(u32, u64)> {
    let mut bpp_x16 = upper_bpp_x16.min(DSC_MAX_PPS_BPP_X16);
    loop {
        if let Some(required) =
            dsc_required_mbps(mode.pixel_clock_khz, mode.width, slice_count, bpp_x16)
        {
            if required <= dsc_capacity_mbps {
                return Some((bpp_x16, required));
            }
        }
        if bpp_x16 == DSC_MIN_BPP_X16 {
            return None;
        }
        bpp_x16 -= 1;
    }
}

/// Prefer higher bpp (quality/rate), then fewer slices (less overhead).
fn is_better(candidate: &DscSelection, previous: &DscSelection) -> bool {
    candidate.bpp_x16 > previous.bpp_x16
        || (candidate.bpp_x16 == previous.bpp_x16 && candidate.slice_count < previous.slice_count)
}

/// Best feasible selection across candidate slice counts, if any.
pub(super) fn best_selection(
    mode: &DscMode,
    max_slices: u32,
    upper_bpp_x16: u32,
    dsc_capacity_mbps: u64,
    link_available_mbps: u64,
) -> Option<DscSelection> {
    let slice_limit = max_slices.min(DSC_MAX_MODEL_SLICES).min(mode.width);
    let mut best: Option<DscSelection> = None;
    for slice_count in CANDIDATE_SLICE_COUNTS {
        if slice_count > slice_limit {
            continue;
        }
        let Some((bpp_x16, required_mbps)) =
            best_bpp_for_slices(mode, slice_count, dsc_capacity_mbps, upper_bpp_x16)
        else {
            continue;
        };
        let candidate = DscSelection {
            slice_count,
            bpp_x16,
            required_mbps,
            dsc_capacity_mbps,
            link_available_mbps,
        };
        let replace = match &best {
            None => true,
            Some(previous) => is_better(&candidate, previous),
        };
        if replace {
            best = Some(candidate);
        }
    }
    best
}
