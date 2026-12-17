//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` DXGI Advanced-Color
//! decision model and Media Foundation color-attribute mapping.
//!
//! This model is policy only and is intentionally unwired: it changes no
//! caps, no UMD surface, and no kernel DDI. It maps sink HDR facts
//! decoded by [`super::hdr_static_model::SinkHdrInfo`] plus the requested
//! model colorimetry/mode depth to:
//! - a set of supported `DXGI_COLOR_SPACE_TYPE` values, and
//! - the Media Foundation color attributes / subtype for the media type.
//!
//! Public contract citations (`[D]`, Microsoft Learn pages fetched
//! 2026-12-16):
//! - `DXGI_COLOR_SPACE_TYPE` numeric values (`dxgicommon.h`) including
//!   `RGB_FULL_G22_NONE_P709 = 0`, `RGB_FULL_G2084_NONE_P2020 = 12`,
//!   `YCBCR_STUDIO_G2084_LEFT_P2020 = 13`,
//!   `YCBCR_STUDIO_G2084_TOPLEFT_P2020 = 16`,
//!   `YCBCR_STUDIO_GHLG_TOPLEFT_P2020 = 18`,
//!   `YCBCR_FULL_GHLG_TOPLEFT_P2020 = 19`; `RESERVED = 4`.
//! - `MFVideoPrimaries`: `BT709 = 2`, `SMPTE170M = 5`, `BT2020 = 9`.
//! - `MFVideoTransferFunction`: `709 = 5`, `2084 = 15`, `HLG = 16`.
//! - `MFVideoTransferMatrix`: `BT709 = 1`, `BT601 = 2`,
//!   `BT2020_10 = 4`, `BT2020_12 = 5`.
//! - `MFNominalRange`: `0_255 = 1`, `16_235 = 2`.
//! - `MFVideoChromaSubsampling` flags: `Unknown = 0`,
//!   `MPEG2 = Horizontally_Cosited | Vertically_AlignedChromaPlanes = 5`,
//!   `Cosited = 0x7`; `MF_MT_VIDEO_CHROMA_SITING` is a bitwise OR of
//!   these flags (LEFT maps to MPEG2/5, TOPLEFT to Cosited/7).
//! - `MFVideoFormat_P010` subtype GUID from mfapi.h
//!   `{30313050-0000-0010-8000-00AA00389B71}` (4:2:0 planar, 10-bit);
//!   `MFVideoFormat_NV12` `{3231564E-0000-0010-8000-00AA00389B71}`
//!   (4:2:0 planar, 8-bit).
//!
//! Honesty rules:
//! - HDR10 (`G2084`/P2020) spaces are produced only when the sink
//!   declares PQ + Static Metadata Type 1 and BT.2020 colorimetry from
//!   the F1 decoder, the content model is PQ + BT.2020, and the mode is
//!   10 or 12 bits per color. An 8-bpc mode never yields G2084.
//! - `DXGI_COLOR_SPACE_RESERVED` (4) is never produced.
//! - HLG DXGI spaces (18/19) are never produced until the HDR10+HLG wire
//!   path exists.
//! - No luminance value is invented here; the model consumes F1 sink
//!   facts only and leaves luminance decoding to F1/OS overrides.
//!
//! Evidence: `[A]` static model; `[V]` offline host tests only. No VM,
//! GPU, or bare-metal execution.

use super::hdr_static_model::SinkHdrInfo;

/// `DXGI_COLOR_SPACE_RESERVED` — must never be produced.
pub const DXGI_COLOR_SPACE_RESERVED_CODE: u32 = 4;
/// HLG DXGI space codes — never produced until the wire path exists.
pub const DXGI_COLOR_SPACE_YCBCR_STUDIO_GHLG_TOPLEFT_P2020_CODE: u32 = 18;
pub const DXGI_COLOR_SPACE_YCBCR_FULL_GHLG_TOPLEFT_P2020_CODE: u32 = 19;

/// Logical mirror of the public `DXGI_COLOR_SPACE_TYPE` (non-custom)
/// values. These are model constants, not a WDK ABI mirror.
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DxgiColorSpace {
    RgbFullG22NoneP709 = 0,
    RgbFullG10NoneP709 = 1,
    RgbStudioG22NoneP709 = 2,
    RgbStudioG22NoneP2020 = 3,
    Reserved = 4,
    YcbcrFullG22NoneP709X601 = 5,
    YcbcrStudioG22LeftP601 = 6,
    YcbcrFullG22LeftP601 = 7,
    YcbcrStudioG22LeftP709 = 8,
    YcbcrFullG22LeftP709 = 9,
    YcbcrStudioG22LeftP2020 = 10,
    YcbcrFullG22LeftP2020 = 11,
    RgbFullG2084NoneP2020 = 12,
    YcbcrStudioG2084LeftP2020 = 13,
    RgbStudioG2084NoneP2020 = 14,
    YcbcrStudioG22TopLeftP2020 = 15,
    YcbcrStudioG2084TopLeftP2020 = 16,
    RgbFullG22NoneP2020 = 17,
    YcbcrStudioGHLGTopLeftP2020 = 18,
    YcbcrFullGHLGTopLeftP2020 = 19,
    RgbStudioG24NoneP709 = 20,
    RgbStudioG24NoneP2020 = 21,
    YcbcrStudioG24LeftP709 = 22,
    YcbcrStudioG24LeftP2020 = 23,
    YcbcrStudioG24TopLeftP2020 = 24,
    Custom = 0xffff_ffff,
}

/// Bit set of supported DXGI color spaces, indexed by the public enum
/// numeric code. Codes outside 0..31 (including `Custom`) are never set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct DxgiColorSpaceSet(u32);

impl DxgiColorSpaceSet {
    /// Empty set.
    pub const EMPTY: Self = Self(0);

    /// Raw bit mask (bit N = color space code N).
    pub const fn bits(self) -> u32 {
        self.0
    }

    /// True when the set contains no color space.
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// True when `space` is present.
    pub const fn contains(self, space: DxgiColorSpace) -> bool {
        let code = space as u32;
        if code >= 32 {
            false
        } else {
            (self.0 & (1u32 << code)) != 0
        }
    }

    fn insert(&mut self, space: DxgiColorSpace) {
        let code = space as u32;
        if code < 32 {
            self.0 |= 1u32 << code;
        }
    }
}

/// Logical color primaries of the model/content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primaries {
    Bt601,
    Bt709,
    Bt2020,
}

/// Logical electro-optical transfer function of the model/content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Eotf {
    /// Traditional gamma / SDR family (DXGI G22).
    Gamma22,
    /// SMPTE ST 2084 (PQ).
    Pq,
    /// Hybrid Log-Gamma (mapped to MF attributes, never to DXGI HLG).
    Hlg,
}

/// Nominal range of the model/content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NominalRange {
    Full,
    Studio,
}

/// Chroma siting of the model/content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromaSiting {
    None,
    Left,
    TopLeft,
}

/// Bits per color of the mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitsPerColor {
    Bpc8,
    Bpc10,
    Bpc12,
}

/// Input to the Advanced-Color decision model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdvancedColorInput {
    pub sink: SinkHdrInfo,
    pub primaries: Primaries,
    pub eotf: Eotf,
    pub range: NominalRange,
    pub siting: ChromaSiting,
    pub bits_per_color: BitsPerColor,
}

/// `MFVideoPrimaries` numeric values (mfobjects.h).
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MfVideoPrimaries {
    Bt709 = 2,
    Smpte170M = 5,
    Bt2020 = 9,
}

impl MfVideoPrimaries {
    /// Public `MFVideoPrimaries` value.
    pub const fn code(self) -> u32 {
        self as u32
    }
}

/// `MFVideoTransferFunction` numeric values (mfobjects.h).
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MfVideoTransferFunction {
    Bt709 = 5,
    Smpte2084 = 15,
    Hlg = 16,
}

impl MfVideoTransferFunction {
    /// Public `MFVideoTransferFunction` value.
    pub const fn code(self) -> u32 {
        self as u32
    }
}

/// `MFVideoTransferMatrix` numeric values (mfobjects.h).
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MfVideoTransferMatrix {
    Bt709 = 1,
    Bt601 = 2,
    Bt2020_10 = 4,
    Bt2020_12 = 5,
}

impl MfVideoTransferMatrix {
    /// Public `MFVideoTransferMatrix` value.
    pub const fn code(self) -> u32 {
        self as u32
    }
}

/// `MFNominalRange` numeric values (mfobjects.h).
#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MfNominalRange {
    Full = 1,
    Studio = 2,
}

impl MfNominalRange {
    /// Public `MFNominalRange` value.
    pub const fn code(self) -> u32 {
        self as u32
    }
}

/// Media Foundation video subtype GUIDs needed by this model.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MfVideoSubtype {
    /// `MFVideoFormat_NV12`, 4:2:0 planar 8-bit.
    Nv12,
    /// `MFVideoFormat_P010`, 4:2:0 planar 10-bit in 16-bit containers.
    P010,
}

impl MfVideoSubtype {
    /// GUID bytes in Windows `GUID` memory order (Data1/2/3 little-endian).
    pub const fn guid_bytes(self) -> [u8; 16] {
        match self {
            Self::Nv12 => [
                0x4e, 0x56, 0x31, 0x32, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38,
                0x9b, 0x71,
            ],
            Self::P010 => [
                0x50, 0x30, 0x31, 0x30, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38,
                0x9b, 0x71,
            ],
        }
    }
}

/// `MF_MT_VIDEO_CHROMA_SITING` attribute values used by the model.
pub const MF_VIDEO_CHROMA_SITING_UNKNOWN: u32 = 0x0;
pub const MF_VIDEO_CHROMA_SITING_LEFT: u32 = 0x5; // MPEG2 = H cosited | V aligned planes
pub const MF_VIDEO_CHROMA_SITING_TOPLEFT: u32 = 0x7; // Cosited = H | V | aligned planes

/// Decision result: supported DXGI color spaces plus MF color mapping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdvancedColorDecision {
    /// True only when HDR10 PQ/P2020 output was admitted.
    pub hdr_allowed: bool,
    /// Supported `DXGI_COLOR_SPACE_TYPE` set for this sink/mode/model.
    pub supported_dxgi_spaces: DxgiColorSpaceSet,
    /// `MF_MT_VIDEO_PRIMARIES` value.
    pub mf_primaries: u32,
    /// `MF_MT_TRANSFER_FUNCTION` value.
    pub mf_transfer: u32,
    /// `MF_MT_YUV_MATRIX` value.
    pub mf_matrix: u32,
    /// `MF_MT_VIDEO_NOMINAL_RANGE` value.
    pub mf_nominal_range: u32,
    /// `MF_MT_VIDEO_CHROMA_SITING` flag bits.
    pub mf_chroma_siting: u32,
    /// MF video subtype GUID; `None` where no verified subtype exists
    /// (currently 12 bpc has no verified MF subtype in scope).
    pub subtype: Option<MfVideoSubtype>,
}

/// Decide Advanced-Color support and MF color attributes.
///
/// HDR10 is admitted only when the intersection of sink facts, mode
/// bit depth, and model colorimetry all permit it; otherwise the result
/// is the SDR G22/P709-family fallback. HLG is never admitted as a DXGI
/// color space.
pub fn decide_advanced_color(input: AdvancedColorInput) -> AdvancedColorDecision {
    let hdr_allowed = input.eotf == Eotf::Pq
        && input.primaries == Primaries::Bt2020
        && matches!(
            input.bits_per_color,
            BitsPerColor::Bpc10 | BitsPerColor::Bpc12
        )
        && input.sink.supports_hdr10_static()
        && input.sink.supports_bt2020();

    let mut spaces = DxgiColorSpaceSet::EMPTY;
    // SDR G22/P709 baseline is always available as the fallback.
    spaces.insert(DxgiColorSpace::RgbFullG22NoneP709);
    spaces.insert(DxgiColorSpace::RgbStudioG22NoneP709);
    // Only LEFT has a P709 DXGI YCbCr encoding; TOPLEFT is represented
    // only in the P2020 HDR table below, so never claim a shifted one.
    if input.siting == ChromaSiting::Left {
        match input.range {
            NominalRange::Full => spaces.insert(DxgiColorSpace::YcbcrFullG22LeftP709),
            NominalRange::Studio => spaces.insert(DxgiColorSpace::YcbcrStudioG22LeftP709),
        }
    }

    if hdr_allowed {
        spaces.insert(DxgiColorSpace::RgbFullG2084NoneP2020);
        spaces.insert(DxgiColorSpace::RgbStudioG2084NoneP2020);
        match input.siting {
            ChromaSiting::Left => spaces.insert(DxgiColorSpace::YcbcrStudioG2084LeftP2020),
            ChromaSiting::TopLeft => spaces.insert(DxgiColorSpace::YcbcrStudioG2084TopLeftP2020),
            ChromaSiting::None => {}
        }
    }

    let mf_primaries = match input.primaries {
        Primaries::Bt601 => MfVideoPrimaries::Smpte170M,
        Primaries::Bt709 => MfVideoPrimaries::Bt709,
        Primaries::Bt2020 => MfVideoPrimaries::Bt2020,
    };
    let mf_transfer = match input.eotf {
        Eotf::Gamma22 => MfVideoTransferFunction::Bt709,
        Eotf::Pq => MfVideoTransferFunction::Smpte2084,
        Eotf::Hlg => MfVideoTransferFunction::Hlg,
    };
    let mf_matrix = match input.primaries {
        Primaries::Bt601 => MfVideoTransferMatrix::Bt601,
        Primaries::Bt709 => MfVideoTransferMatrix::Bt709,
        Primaries::Bt2020 => match input.bits_per_color {
            BitsPerColor::Bpc12 => MfVideoTransferMatrix::Bt2020_12,
            BitsPerColor::Bpc8 | BitsPerColor::Bpc10 => MfVideoTransferMatrix::Bt2020_10,
        },
    };
    let mf_nominal_range = match input.range {
        NominalRange::Full => MfNominalRange::Full,
        NominalRange::Studio => MfNominalRange::Studio,
    };
    let mf_chroma_siting = match input.siting {
        ChromaSiting::None => MF_VIDEO_CHROMA_SITING_UNKNOWN,
        ChromaSiting::Left => MF_VIDEO_CHROMA_SITING_LEFT,
        ChromaSiting::TopLeft => MF_VIDEO_CHROMA_SITING_TOPLEFT,
    };
    let subtype = match input.bits_per_color {
        BitsPerColor::Bpc8 => Some(MfVideoSubtype::Nv12),
        BitsPerColor::Bpc10 => Some(MfVideoSubtype::P010),
        BitsPerColor::Bpc12 => None,
    };

    AdvancedColorDecision {
        hdr_allowed,
        supported_dxgi_spaces: spaces,
        mf_primaries: mf_primaries.code(),
        mf_transfer: mf_transfer.code(),
        mf_matrix: mf_matrix.code(),
        mf_nominal_range: mf_nominal_range.code(),
        mf_chroma_siting,
        subtype,
    }
}

#[cfg(test)]
mod tests;
