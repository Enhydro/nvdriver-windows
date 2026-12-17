//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` CTA-861 HDR static
//! metadata and colorimetry data-block decoder.
//!
//! The decoder reads raw EDID or CTA-861 extension bytes and returns
//! typed sink facts. It never touches hardware and has no caller in the
//! kernel path yet; callers must treat any `Err` as "no HDR support"
//! (fail-closed).
//!
//! Layout provenance (`[A]`, public CTA-861 structure descriptions):
//! - CTA-861-G/H section 7.5.13, Table 84 / Table 92: HDR Static
//!   Metadata Data Block (extended tag `0x06`): byte 3 EOTF bits
//!   `ET_0`/`TF_0` traditional gamma SDR, `ET_1`/`TF_1` traditional
//!   gamma HDR, `ET_2`/`TF_2` SMPTE ST 2084 (PQ), `ET_3`/`TF_3` HLG;
//!   byte 4 `SM_0` Static Metadata Type 1; optional bytes 5..7 desired
//!   content max luminance, max frame-average luminance, and min
//!   luminance code values. The data-block length includes the extended
//!   tag byte: `n = 3` has no luminance bytes, `n = 4/5/6` add bytes
//!   5/6/7 in order. A luminance code value of zero means "not
//!   indicated". Luminance units: max and max-frame-average are
//!   `50 * 2^(CV/32)` cd/m^2; min is
//!   `max_luminance * (CV/255)^2 / 100` cd/m^2. This module preserves
//!   the raw code values; it does not perform a WDK-unit conversion.
//! - CTA-861-F/G/H section 7.5.5, Table 56/70/78: Colorimetry Data
//!   Block (extended tag `0x05`, length `0x03`): byte 3 holds the eight
//!   colorimetry flags from `xvYCC601` (bit 0) through `BT2020RGB`
//!   (bit 7); byte 4 bits 0..3 are `MD0..MD3` metadata profile flags.
//!   Byte 4 bits 6..7 are revision-specific (DCI-P3 in CTA-861-G,
//!   ST2113RGB/ICTCP in CTA-861-H) and are preserved raw, never guessed.
//! - DisplayID extensions are skipped by the whole-EDID path; the
//!   existing `edid` parser already reports them as unsupported.
//!
//! Evidence: `[A]` static/public-spec model; `[V]` offline host tests
//! only. No VM, GPU, or bare-metal execution.

use super::advanced_color_model::{
    decide_advanced_color, AdvancedColorInput, BitsPerColor, ChromaSiting, Eotf, NominalRange,
    Primaries,
};
use super::edid::{validate_edid, EdidError};

/// EDID block size (VESA E-EDID 1.4).
pub const EDID_BLOCK_LEN: usize = 128;
/// CTA-861 extension block tag.
pub const CTA_TAG: u8 = 0x02;
/// CTA data-block tag value meaning "extended tag follows".
pub const CTA_DATA_BLOCK_TAG_EXTENDED: u8 = 0x07;
/// CTA extended tag code for the Colorimetry Data Block.
pub const CTA_EXT_TAG_COLORIMETRY: u8 = 0x05;
/// CTA extended tag code for the HDR Static Metadata Data Block.
pub const CTA_EXT_TAG_HDR_STATIC_METADATA: u8 = 0x06;
/// Minimum CTA-861 extension revision carrying the HDR static block.
pub const CTA_MIN_HDR_REVISION: u8 = 3;

const CTA_HEADER_LEN: usize = 4;
const HDR_BLOCK_MIN_LEN: usize = 3;
const HDR_BLOCK_MAX_LEN: usize = 6;
const COLORIMETRY_BLOCK_LEN: usize = 3;

/// Decoder failures. Callers must treat every error as "no HDR support"
/// and must not retain partially decoded fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HdrStaticError {
    /// Input ended before the requested byte offset.
    ShortBuffer { offset: usize },
    /// Base/extension validation failed in the shared EDID parser.
    Edid(EdidError),
    /// CTA block tag or DTD-offset field is invalid.
    BadCta { offset: usize },
    /// CTA block checksum does not sum to zero modulo 256.
    BadChecksum,
    /// CTA extension revision predates the HDR static metadata block.
    BadRevision { revision: u8 },
    /// Data-block header or body crosses `dtd_offset`.
    BadDataBlock { offset: usize },
    /// Extended data block does not carry the expected extended tag.
    BadExtendedTag { offset: usize },
    /// Block body length is outside the CTA-defined length.
    BadLength { offset: usize, len: usize },
    /// Reserved CTA bit was set.
    ReservedBitsSet { offset: usize },
    /// Optional luminance codes contradict each other.
    InconsistentLuminance,
    /// A second HDR-static or colorimetry block appeared in one sink.
    DuplicateBlock { offset: usize },
}

/// Decoded HDR Static Metadata Data Block (CTA-861 extended tag `0x06`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HdrStaticInfo {
    /// `ET_0` / `TF_0`: traditional gamma, SDR luminance range.
    pub eotf_traditional_sdr: bool,
    /// `ET_1` / `TF_1`: traditional gamma, HDR luminance range.
    pub eotf_traditional_hdr: bool,
    /// `ET_2` / `TF_2`: SMPTE ST 2084 (PQ).
    pub eotf_pq: bool,
    /// `ET_3` / `TF_3`: Hybrid Log-Gamma (HLG).
    pub eotf_hlg: bool,
    /// `SM_0`: Static Metadata Type 1.
    pub static_metadata_type1: bool,
    /// Raw byte-5 `CV` code value, or `None` when absent/zero.
    pub desired_content_max_luminance: Option<u8>,
    /// Raw byte-6 `CV` code value, or `None` when absent/zero.
    pub desired_content_max_frame_average_luminance: Option<u8>,
    /// Raw byte-7 `CV` code value, or `None` when absent/zero.
    pub desired_content_min_luminance: Option<u8>,
}

impl HdrStaticInfo {
    /// Empty/deny-all HDR static info.
    pub const NONE: Self = Self {
        eotf_traditional_sdr: false,
        eotf_traditional_hdr: false,
        eotf_pq: false,
        eotf_hlg: false,
        static_metadata_type1: false,
        desired_content_max_luminance: None,
        desired_content_max_frame_average_luminance: None,
        desired_content_min_luminance: None,
    };

    /// True when the sink declares PQ (`TF_2`) support.
    pub const fn supports_pq(&self) -> bool {
        self.eotf_pq
    }

    /// True when the sink declares PQ plus Static Metadata Type 1.
    /// This is only the HDR-static block fact; colorimetry is checked by
    /// the caller / [`SinkHdrInfo::supports_hdr10_output`].
    pub const fn supports_hdr10_static(&self) -> bool {
        self.eotf_pq && self.static_metadata_type1
    }
}

/// Decoded Colorimetry Data Block (CTA-861 extended tag `0x05`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColorimetryInfo {
    /// Byte 3 bit 0: xvYCC601 colorimetry.
    pub xvycc601: bool,
    /// Byte 3 bit 1: xvYCC709 colorimetry.
    pub xvycc709: bool,
    /// Byte 3 bit 2: sYCC601 colorimetry.
    pub sycc601: bool,
    /// Byte 3 bit 3: opYCC601 colorimetry.
    pub opycc601: bool,
    /// Byte 3 bit 4: opRGB colorimetry.
    pub oprgb: bool,
    /// Byte 3 bit 5: BT.2020 constant-luminance YcCbcCrc.
    pub bt2020_cycc: bool,
    /// Byte 3 bit 6: BT.2020 YCbCr.
    pub bt2020_ycc: bool,
    /// Byte 3 bit 7: BT.2020 RGB.
    pub bt2020_rgb: bool,
    /// Byte 4 bits 0..3 (`MD0..MD3` future metadata profile flags).
    pub metadata_profile_flags: u8,
    /// Byte 4 bits 6..7, revision-specific (CTA-861-G DCI-P3 or
    /// CTA-861-H ST2113RGB/ICTCP); preserved raw, not interpreted.
    pub revision_specific_flags: u8,
    /// Raw byte 4 for callers that need an exact round-trip.
    pub raw_byte4: u8,
}

impl ColorimetryInfo {
    /// Empty/deny-all colorimetry block.
    pub const NONE: Self = Self {
        xvycc601: false,
        xvycc709: false,
        sycc601: false,
        opycc601: false,
        oprgb: false,
        bt2020_cycc: false,
        bt2020_ycc: false,
        bt2020_rgb: false,
        metadata_profile_flags: 0,
        revision_specific_flags: 0,
        raw_byte4: 0,
    };

    /// True when any BT.2020 colorimetry flag is set.
    pub const fn supports_bt2020(&self) -> bool {
        self.bt2020_rgb || self.bt2020_ycc || self.bt2020_cycc
    }
}

/// Combined sink HDR facts decoded from one or more CTA blocks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SinkHdrInfo {
    /// Decoded HDR Static Metadata Data Block, if present.
    pub hdr_static: Option<HdrStaticInfo>,
    /// Decoded Colorimetry Data Block, if present.
    pub colorimetry: Option<ColorimetryInfo>,
}

impl SinkHdrInfo {
    /// Empty/deny-all sink facts.
    pub const NONE: Self = Self {
        hdr_static: None,
        colorimetry: None,
    };

    /// True when the sink declares PQ + Static Metadata Type 1.
    pub const fn supports_pq(&self) -> bool {
        match self.hdr_static {
            Some(h) => h.supports_pq(),
            None => false,
        }
    }

    /// True when the sink declares PQ + Static Metadata Type 1.
    pub const fn supports_hdr10_static(&self) -> bool {
        match self.hdr_static {
            Some(h) => h.supports_hdr10_static(),
            None => false,
        }
    }

    /// True when the sink's Colorimetry Data Block declares BT.2020.
    pub const fn supports_bt2020(&self) -> bool {
        match self.colorimetry {
            Some(c) => c.supports_bt2020(),
            None => false,
        }
    }

    /// True only when the sink declares both HDR10-static (PQ + SM1) and
    /// BT.2020 colorimetry. Colorimetry absence fails closed.
    pub const fn supports_hdr10_output(&self) -> bool {
        self.supports_hdr10_static() && self.supports_bt2020()
    }
}

fn byte_at(buf: &[u8], off: usize) -> Result<u8, HdrStaticError> {
    match buf.get(off) {
        Some(&b) => Ok(b),
        None => Err(HdrStaticError::ShortBuffer { offset: off }),
    }
}

fn nonzero_code(code: Option<&u8>) -> Option<u8> {
    match code {
        Some(&0) | None => None,
        Some(&v) => Some(v),
    }
}

fn block_checksum_ok(block: &[u8]) -> bool {
    let mut sum: u32 = 0;
    let mut i = 0usize;
    while i < EDID_BLOCK_LEN {
        match block.get(i) {
            Some(&b) => sum = sum.wrapping_add(u32::from(b)),
            None => return false,
        }
        i += 1;
    }
    (sum & 0xff) == 0
}

/// Decode one HDR Static Metadata Data Block body.
///
/// `body` starts at the extended-tag byte (`0x06`) and includes every
/// byte counted by the CTA data-block length field (extended tag, EOTF
/// byte, static-metadata byte, and any optional luminance bytes). Valid
/// lengths are 3..=6; shorter, longer, reserved-bit, or inconsistent
/// bodies fail closed with an error.
pub fn decode_hdr_static_metadata_block(body: &[u8]) -> Result<HdrStaticInfo, HdrStaticError> {
    let ext = byte_at(body, 0)?;
    if ext != CTA_EXT_TAG_HDR_STATIC_METADATA {
        return Err(HdrStaticError::BadExtendedTag { offset: 0 });
    }
    let len = body.len();
    if !(HDR_BLOCK_MIN_LEN..=HDR_BLOCK_MAX_LEN).contains(&len) {
        return Err(HdrStaticError::BadLength { offset: 0, len });
    }
    let eotf = byte_at(body, 1)?;
    // Bits 6..7 are F37/F36=0; bits 4..5 (ET_4/ET_5) are reserved 0.
    if (eotf & 0xf0) != 0 {
        return Err(HdrStaticError::ReservedBitsSet { offset: 1 });
    }
    let sm = byte_at(body, 2)?;
    // SM_1..SM_7 are reserved 0.
    if (sm & 0xfe) != 0 {
        return Err(HdrStaticError::ReservedBitsSet { offset: 2 });
    }

    let max = nonzero_code(body.get(3));
    let max_frame = nonzero_code(body.get(4));
    let min = nonzero_code(body.get(5));

    // Min luminance is defined relative to the desired max luminance.
    if min.is_some() && max.is_none() {
        return Err(HdrStaticError::InconsistentLuminance);
    }
    // The luminance mapping is monotonic in CV, so a frame-average code
    // above the max code would claim a brighter average than peak.
    if let (Some(max_cv), Some(frame_cv)) = (max, max_frame) {
        if frame_cv > max_cv {
            return Err(HdrStaticError::InconsistentLuminance);
        }
    }

    Ok(HdrStaticInfo {
        eotf_traditional_sdr: (eotf & 0x01) != 0,
        eotf_traditional_hdr: (eotf & 0x02) != 0,
        eotf_pq: (eotf & 0x04) != 0,
        eotf_hlg: (eotf & 0x08) != 0,
        static_metadata_type1: (sm & 0x01) != 0,
        desired_content_max_luminance: max,
        desired_content_max_frame_average_luminance: max_frame,
        desired_content_min_luminance: min,
    })
}

/// Decode one Colorimetry Data Block body.
///
/// `body` starts at the extended-tag byte (`0x05`). CTA-861 defines an
/// exact length of 3 bytes (extended tag + colorimetry flags + metadata
/// flags); any other length fails closed.
pub fn decode_colorimetry_block(body: &[u8]) -> Result<ColorimetryInfo, HdrStaticError> {
    let ext = byte_at(body, 0)?;
    if ext != CTA_EXT_TAG_COLORIMETRY {
        return Err(HdrStaticError::BadExtendedTag { offset: 0 });
    }
    if body.len() != COLORIMETRY_BLOCK_LEN {
        return Err(HdrStaticError::BadLength {
            offset: 0,
            len: body.len(),
        });
    }
    let byte3 = byte_at(body, 1)?;
    let byte4 = byte_at(body, 2)?;
    // CTA-861-F/G/H reserve bits 4..5 as zero.
    if (byte4 & 0x30) != 0 {
        return Err(HdrStaticError::ReservedBitsSet { offset: 2 });
    }
    Ok(ColorimetryInfo {
        xvycc601: (byte3 & 0x01) != 0,
        xvycc709: (byte3 & 0x02) != 0,
        sycc601: (byte3 & 0x04) != 0,
        opycc601: (byte3 & 0x08) != 0,
        oprgb: (byte3 & 0x10) != 0,
        bt2020_cycc: (byte3 & 0x20) != 0,
        bt2020_ycc: (byte3 & 0x40) != 0,
        bt2020_rgb: (byte3 & 0x80) != 0,
        metadata_profile_flags: byte4 & 0x0f,
        revision_specific_flags: (byte4 >> 6) & 0x03,
        raw_byte4: byte4,
    })
}

fn scan_cta_block(cta_block: &[u8], info: &mut SinkHdrInfo) -> Result<(), HdrStaticError> {
    if cta_block.len() < EDID_BLOCK_LEN {
        return Err(HdrStaticError::ShortBuffer {
            offset: cta_block.len(),
        });
    }
    if cta_block.len() != EDID_BLOCK_LEN {
        return Err(HdrStaticError::BadLength {
            offset: 0,
            len: cta_block.len(),
        });
    }
    if byte_at(cta_block, 0)? != CTA_TAG {
        return Err(HdrStaticError::BadCta { offset: 0 });
    }
    if !block_checksum_ok(cta_block) {
        return Err(HdrStaticError::BadChecksum);
    }
    let revision = byte_at(cta_block, 1)?;
    if revision < CTA_MIN_HDR_REVISION {
        return Err(HdrStaticError::BadRevision { revision });
    }
    let dtd_offset = usize::from(byte_at(cta_block, 2)?);
    if !(CTA_HEADER_LEN..=127).contains(&dtd_offset) {
        return Err(HdrStaticError::BadCta { offset: 2 });
    }

    let mut off = CTA_HEADER_LEN;
    while off < dtd_offset {
        let header = byte_at(cta_block, off)?;
        let tag = (header >> 5) & 0x07;
        let len = usize::from(header & 0x1f);
        let body_off = match off.checked_add(1) {
            Some(v) => v,
            None => return Err(HdrStaticError::BadDataBlock { offset: off }),
        };
        let body_end = match body_off.checked_add(len) {
            Some(v) => v,
            None => return Err(HdrStaticError::BadDataBlock { offset: off }),
        };
        if body_end > dtd_offset {
            return Err(HdrStaticError::BadDataBlock { offset: off });
        }
        if tag == CTA_DATA_BLOCK_TAG_EXTENDED {
            if len == 0 {
                return Err(HdrStaticError::BadDataBlock { offset: off });
            }
            let body = match cta_block.get(body_off..body_end) {
                Some(b) => b,
                None => return Err(HdrStaticError::BadDataBlock { offset: off }),
            };
            let ext = byte_at(body, 0)?;
            if ext == CTA_EXT_TAG_HDR_STATIC_METADATA {
                let decoded = decode_hdr_static_metadata_block(body)?;
                if info.hdr_static.is_some() {
                    return Err(HdrStaticError::DuplicateBlock { offset: off });
                }
                info.hdr_static = Some(decoded);
            } else if ext == CTA_EXT_TAG_COLORIMETRY {
                let decoded = decode_colorimetry_block(body)?;
                if info.colorimetry.is_some() {
                    return Err(HdrStaticError::DuplicateBlock { offset: off });
                }
                info.colorimetry = Some(decoded);
            }
        }
        off = body_end;
    }
    Ok(())
}

/// Decode HDR/colorimetry facts from one 128-byte CTA-861 extension
/// block. Validates tag, checksum, revision, DTD offset, and every
/// data-block length in `4..dtd_offset`; malformed or overlong blocks
/// fail closed.
pub fn decode_cta_hdr_info(cta_block: &[u8]) -> Result<SinkHdrInfo, HdrStaticError> {
    let mut info = SinkHdrInfo::NONE;
    scan_cta_block(cta_block, &mut info)?;
    Ok(info)
}

/// Decode HDR/colorimetry facts from a complete raw EDID buffer.
///
/// The base block and every declared extension are validated by
/// `edid::validate_edid` (header, checksums, extension count). All
/// validated CTA-861 extensions are scanned; DisplayID and unknown
/// extension tags are skipped. No HDR block is `Ok(SinkHdrInfo::NONE)`;
/// a malformed CTA/HDR/colorimetry block is an error (fail-closed).
pub fn decode_edid_hdr_info(edid: &[u8]) -> Result<SinkHdrInfo, HdrStaticError> {
    let (_base, ext_count) = validate_edid(edid).map_err(HdrStaticError::Edid)?;
    let mut info = SinkHdrInfo::NONE;
    let mut index = 0usize;
    while index < ext_count {
        let block_no = match index.checked_add(1) {
            Some(v) => v,
            None => return Err(HdrStaticError::ShortBuffer { offset: edid.len() }),
        };
        let off = match EDID_BLOCK_LEN.checked_mul(block_no) {
            Some(v) => v,
            None => return Err(HdrStaticError::ShortBuffer { offset: edid.len() }),
        };
        let end = match off.checked_add(EDID_BLOCK_LEN) {
            Some(v) => v,
            None => return Err(HdrStaticError::ShortBuffer { offset: off }),
        };
        let block = match edid.get(off..end) {
            Some(b) => b,
            None => return Err(HdrStaticError::ShortBuffer { offset: edid.len() }),
        };
        if byte_at(block, 0)? == CTA_TAG {
            scan_cta_block(block, &mut info)?;
        }
        index += 1;
    }
    Ok(info)
}

/// Store-side whole-EDID decode: any decoder error maps to the deny-all
/// [`SinkHdrInfo::NONE`] (never a partial struct), so a corrupt CTA block or
/// duplicate/reserved-bit error cannot leave a stale HDR claim for a new sink
/// (WI-3 anti-stale rule; mirrors WI-7 generation discipline).
pub fn decode_edid_hdr_info_or_none(edid: &[u8]) -> SinkHdrInfo {
    match decode_edid_hdr_info(edid) {
        Ok(info) => info,
        Err(_) => SinkHdrInfo::NONE,
    }
}

/// Pure HDR10 output admission: sink-declared HDR10-static (PQ + SM1) AND
/// BT.2020 colorimetry AND 10/12-bit mode depth, composed fail-closed with
/// [`decide_advanced_color`]; disagreement between the direct predicate and
/// the Advanced-Color decision yields `false` (logical AND).
///
/// Store-slice decision only: caps claim no HDR until the WI-3P Program slice
/// lands with `[VM]` evidence.
pub fn hdr10_output_allowed(sink: &SinkHdrInfo, bits_per_color: BitsPerColor) -> bool {
    let bpc_ok = matches!(bits_per_color, BitsPerColor::Bpc10 | BitsPerColor::Bpc12);
    let decision = decide_advanced_color(AdvancedColorInput {
        sink: *sink,
        primaries: Primaries::Bt2020,
        eotf: Eotf::Pq,
        range: NominalRange::Studio,
        siting: ChromaSiting::Left,
        bits_per_color,
    });
    sink.supports_hdr10_static()
        && sink.supports_bt2020()
        && bpc_ok
        && decision.hdr_allowed
}

#[cfg(test)]
mod tests;
