//! Public constants, source/range types, and error classes for `vrr_range_model`.
//!
//! **[A]** Static types only; no I/O or hardware behavior.

use super::super::mpo_model::{MpoError, VrrRange};

/// EDID block size in bytes.
pub const EDID_BLOCK_LEN: usize = 128;
/// EDID base-block header magic bytes 0..8.
pub const EDID_HEADER_MAGIC: [u8; 8] = [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00];
/// EDID extension tag for CTA-861.
pub const CTA_EXTENSION_TAG: u8 = 0x02;
/// EDID extension tag for DisplayID.
pub const DISPLAYID_EXTENSION_TAG: u8 = 0x70;
/// HDMI Forum VSDB IEEE OUI bytes as stored in CTA data-block body order.
pub const HDMI_FORUM_VSDB_OUI: [u8; 3] = [0xd8, 0x5d, 0xc4];
/// DisplayID 2.0 Dynamic Video Timing Range Limits data-block tag.
pub const DISPLAYID20_BLOCK_RANGE_LIMITS: u8 = 0x25;
/// DisplayID 2.0 Adaptive-Sync data-block tag.
pub const DISPLAYID20_BLOCK_ADAPTIVE_SYNC: u8 = 0x2b;
/// DisplayID 1.x Video Timing Range Limits data-block tag.
pub const DISPLAYID1X_BLOCK_RANGE_LIMITS: u8 = 9;
/// Model-policy upper refresh ceiling in Hz (matches `mpo_model::VrrRange`).
pub const MAX_POLICY_REFRESH_HZ: u32 = 540;

/// Which sink declaration produced the range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VrrRangeSource {
    /// DisplayID 2.0 Adaptive-Sync data block (0x2B).
    DisplayId20AdaptiveSync,
    /// DisplayID 2.0 Range Limits data block (0x25) with seamless-change bit set.
    DisplayId20RangeLimits,
    /// DisplayID 1.x Video Timing Range Limits block (type 9).
    DisplayId1xRangeLimits,
    /// CTA-861 HDMI Forum VSDB VRR_Min/VRR_Max fields.
    CtaHdmiForumVsdb,
    /// More than one declaration was present and all agreed on the same range.
    MultipleAgreeing,
}

/// Validated sink-declared VRR range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeclaredVrrRange {
    /// Sink-declared minimum refresh rate in Hz.
    pub min_refresh_hz: u16,
    /// Sink-declared maximum refresh rate in Hz.
    pub max_refresh_hz: u16,
    /// Existing millihertz model form; already policy-validated.
    pub range: VrrRange,
    /// EDID declaration source (never a proprietary enablement claim).
    pub source: VrrRangeSource,
}

/// Fail-closed parser error. Callers must treat any `Err` as "no range claimed".
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VrrRangeError {
    /// Input shorter than the 128-byte EDID base block.
    ShortBuffer,
    /// Base EDID header magic did not match.
    BadBaseHeader,
    /// Base EDID version byte was not EDID 1.x.
    BadBaseVersion,
    /// Modulo-256 EDID block checksum failed (block 0 = base).
    BadChecksum { block: usize },
    /// Base extension count needs more bytes than supplied.
    ExtensionCountExceedsBuffer,
    /// CTA extension DTD-offset field out of range.
    BadCta { block: usize },
    /// Malformed CTA data-block length/offset or truncated HF-VSDB.
    BadCtaBlock { block: usize, offset: usize },
    /// CTA revision predates HDMI Forum VSDB support.
    UnsupportedCtaRevision { block: usize, revision: u8 },
    /// HF-VSDB version other than 1 is not decoded.
    UnsupportedVendorBlockVersion { block: usize, version: u8 },
    /// DisplayID extension structural error (e.g. section size).
    BadDisplayId { block: usize },
    /// DisplayID version byte is not supported by this parser.
    UnsupportedDisplayIdVersion { block: usize, version: u8 },
    /// DisplayID block revision is not supported by this parser.
    UnsupportedDisplayIdRevision { block: usize },
    /// Malformed DisplayID data-block length, bounds, or reserved bits.
    BadDisplayIdBlock { block: usize, offset: usize },
    /// Declared range is zero, inverted, or otherwise invalid.
    InvalidRange,
    /// Sink range exceeds the 540 Hz model-policy ceiling (no clamping).
    RangeExceedsPolicyCeiling,
    /// Multiple declared ranges disagree; fail closed instead of choosing.
    ConflictingVrrDeclarations,
}

impl DeclaredVrrRange {
    /// Validate an explicit flip duration against this sink-declared range via
    /// `mpo_model::VrrRange::validate_flip_duration_100ns`. Never enables VRR.
    pub fn validate_flip_duration_100ns(&self, duration_100ns: u64) -> Result<u32, MpoError> {
        self.range.validate_flip_duration_100ns(duration_100ns)
    }
}
