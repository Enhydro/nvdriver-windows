//! Pure sink-declared VRR range parser over raw EDID bytes.
//!
//! Clean-room `#![no_std]`, `#![forbid(unsafe_code)]`, heap-free parser. It validates
//! the base EDID block + every declared extension block and extracts a sink-declared
//! variable-refresh range from:
//!
//! * CTA-861 HDMI Forum VSDB VRR_Min / VRR_Max (`D8 5D C4` OUI, version 1) — public
//!   CTA-861 / HDMI Forum block layout as used by the open nouveau `drm_edid.c`
//!   `drm_parse_hdmi_gaming_info` path (`db[9]` low 6 bits = VRR_Min, `db[9]` high 2
//!   bits + `db[10]` = VRR_Max);
//! * DisplayID 2.0 Adaptive-Sync data block (`0x2B`) refresh-range descriptors
//!   (`min_refresh_rate`, 10-bit `max_refresh_rate + 1`), layout pinned against the
//!   open-source `open-gpu-kernel-modules` `displayid20.h` / `nvt_displayid20.c`
//!   descriptors;
//! * DisplayID 2.0 Dynamic Video Timing Range Limits data block (`0x25`) only when
//!   its `seamless_dynamic_video_timing_change` bit is set, matching the open
//!   `nvt_util.c` DP Adaptive-Sync range-limits path;
//! * DisplayID 1.x Video Timing Range Limits data block (`block type 9`) vertical
//!   refresh min/max, matching the open `nvt_edidext_displayid.c` / `nvt_util.c` DP
//!   Adaptive-Sync range-limits convention.
//!
//! It does NOT claim G-SYNC/FreeSync/Adaptive-Sync *enablement* or any proprietary
//! surface: it only reports what the sink's EDID bytes declare. DPCD Adaptive-Sync
//! capability bits are not parsed here (raw EDID bytes only). The returned range is
//! converted to the existing `mpo_model::VrrRange` millihertz representation and
//! validated against its 540 Hz model-policy ceiling without clamping.
//!
//! Fail-closed rules: malformed/short EDID, bad checksums, malformed CTA/DisplayID
//! block bounds, unknown DisplayID versions/revisions, reserved-bit violations,
//! zero/inverted ranges, ranges above the policy ceiling, and conflicting range
//! declarations all return `Err`/no claim. Multi-source EDID declarations that agree
//! byte-for-byte are reported as `VrrRangeSource::MultipleAgreeing`; AMD/NVIDIA
//! vendor-specific VSDBs and the base monitor range-limits descriptor are
//! intentionally ignored (not VRR-specific declarations here; OPEN question for a
//! future clean-room spec-pinned slice).
//!
//! Evidence **[A]** static spec/open-header analysis; **[V]** offline synthetic-byte
//! tests only. No VM/hardware execution and no KMD wiring in this module.

mod common;
mod cta;
mod displayid;
mod displayid1x;
mod displayid20;
mod displayid20_adaptive;
mod displayid20_range;
mod types;

pub use types::*;

use common::{byte_at, checksum_ok, finish_candidate, Candidate};
use cta::parse_cta_extension;
use displayid::parse_displayid_extension;

/// Parse a raw EDID byte buffer (base block + declared extensions) and return the
/// sink-declared VRR range, or `Ok(None)` when the sink declares no supported
/// range. Any malformed EDID/block or conflicting declaration is `Err`.
pub fn parse_vrr_range(edid: &[u8]) -> Result<Option<DeclaredVrrRange>, VrrRangeError> {
    if edid.len() < EDID_BLOCK_LEN {
        return Err(VrrRangeError::ShortBuffer);
    }
    let base = match edid.get(..EDID_BLOCK_LEN) {
        Some(b) => b,
        None => return Err(VrrRangeError::ShortBuffer),
    };
    for (i, &want) in EDID_HEADER_MAGIC.iter().enumerate() {
        match byte_at(base, i) {
            Some(b) if b == want => {}
            _ => return Err(VrrRangeError::BadBaseHeader),
        }
    }
    if byte_at(base, 18) != Some(1) {
        return Err(VrrRangeError::BadBaseVersion);
    }
    if !checksum_ok(base) {
        return Err(VrrRangeError::BadChecksum { block: 0 });
    }
    let ext_count = byte_at(base, 126).ok_or(VrrRangeError::ShortBuffer)? as usize;
    let needed = match ext_count
        .checked_add(1)
        .and_then(|n| n.checked_mul(EDID_BLOCK_LEN))
    {
        Some(v) => v,
        None => return Err(VrrRangeError::ExtensionCountExceedsBuffer),
    };
    if edid.len() < needed {
        return Err(VrrRangeError::ExtensionCountExceedsBuffer);
    }
    let mut acc: Option<Candidate> = None;
    let mut i = 0usize;
    while i < ext_count {
        let off = match EDID_BLOCK_LEN.checked_mul(i + 1) {
            Some(v) => v,
            None => return Err(VrrRangeError::ExtensionCountExceedsBuffer),
        };
        let end = match off.checked_add(EDID_BLOCK_LEN) {
            Some(v) => v,
            None => return Err(VrrRangeError::ExtensionCountExceedsBuffer),
        };
        let block = match edid.get(off..end) {
            Some(b) => b,
            None => return Err(VrrRangeError::ExtensionCountExceedsBuffer),
        };
        let block_index = i + 1;
        if !checksum_ok(block) {
            return Err(VrrRangeError::BadChecksum { block: block_index });
        }
        let tag = byte_at(block, 0).ok_or(VrrRangeError::ShortBuffer)?;
        match tag {
            CTA_EXTENSION_TAG => parse_cta_extension(block, block_index, &mut acc)?,
            DISPLAYID_EXTENSION_TAG => parse_displayid_extension(block, block_index, &mut acc)?,
            _ => {}
        }
        i += 1;
    }
    match acc {
        Some(candidate) => Ok(Some(finish_candidate(candidate)?)),
        None => Ok(None),
    }
}

/// Store-side VRR parse: `Ok(Some(range))` -> `Some(range)`; `Ok(None)`,
/// multiple-source disagreement, or any malformed-EDID error -> `None`
/// (no claim). The kernel never merges sources itself; the landed parser is
/// the sole source of truth (EDID paths only pre-Phase B; DPCD offsets stay
/// unverified/deferred). Anti-stale: callers re-run this on every new EDID
/// generation and publish the whole `Option` at once.
pub fn parse_vrr_range_or_none(edid: &[u8]) -> Option<DeclaredVrrRange> {
    match parse_vrr_range(edid) {
        Ok(Some(range)) => Some(range),
        _ => None,
    }
}

#[cfg(test)]
#[path = "vrr_range_model/tests.rs"]
mod tests;
