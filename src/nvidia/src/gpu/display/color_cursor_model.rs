//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` display color pipeline
//! (1D LUT + 3x4 CSC matrix) and hardware cursor plane model.
//!
//! The KMD owns every LUT upload, CSC register write, and cursor surface
//! bind; this module validates descriptors, plans conversions, and emits
//! the ordered cursor steps the KMD executes.
//!
//! Open-source provenance (clean-room; no proprietary code, no binaries):
//! - 3x4 CSC (`C' = M x [in0,in1,in2,1]`): the API struct is documented
//!   S3.16 (`nvkms-api-types.h`, `NvKmsCscMatrix`), but the hardware
//!   path is S5.16 — `nvkms-evo3.c` programs FMT/OCSC coefficients
//!   verbatim via `DRF_NUM` truncation into 21-bit fields ("generic 3x4
//!   S5.16 coefficient matrix that SW must explicitly configure"), and
//!   the FMT preset table (`nvkms-evo3.c:111-237` in the 620 tree) fits
//!   the signed 21-bit range exactly. FMT preset columns are
//!   `[Cr, Y, Cb, 1]`. Exact values are reproduced as data, never as
//!   copied code. (Resolved T-e follow-up from public OGM 620.85.02
//!   sources; generic-override field width remains UNVERIFIED.)
//! - LUT hardware state shape (`lutEntries`, `vssSegments`,
//!   `nvkms-types.h:594-601`) and cursor HW state (`x, y` + composition
//!   params, `nvkms-types.h:603-608`).
//! - Cursor sizes 64/128/256 (`nvkms-evo3.c:6077-6087`), max cursor pitch
//!   (`nvkms-evo3.c:3198`), cursor HAL move entry
//!   (`nvkms-cursor.c:269`), and per-head cursor interlock flags
//!   (`clc57d.h:154-168`; numeric method offsets UNVERIFIED, never used).
//! - sRGB transfer from public ITU-R BT.601/709/2020 structure descriptions.
//!
//! Evidence: every row `[A]` static analysis only. No VM/HW execution.

use super::hdr_static_model::SinkHdrInfo;
use super::mpo_model::DisplayTiming;

/// Max 1D LUT entries per channel (caller-owned buffer, no heap).
pub const MAX_LUT_ENTRIES: usize = 1024;
/// Max channels per LUT entry (e.g. RGB).
pub const MAX_LUT_CHANNELS: usize = 4;
/// 16-bit LUT code maximum.
pub const LUT_MAX_VALUE: u16 = 0xffff;

/// LUT descriptor/validation failures (NOT numeric status; KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LutError {
    Empty,
    TooLong,
    BadChannels,
    NotMonotonic,
}

/// Validate interleaved 1D LUT samples (`RGBRGB...`, 16-bit per channel).
/// Returns the entry count. Requires 2..=1024 entries, 1..=4 channels,
/// and a non-decreasing ramp per channel.
pub fn validate_lut(samples: &[u16], channels: usize) -> Result<usize, LutError> {
    if channels == 0 || channels > MAX_LUT_CHANNELS {
        return Err(LutError::BadChannels);
    }
    if samples.is_empty() {
        return Err(LutError::Empty);
    }
    if !samples.len().is_multiple_of(channels) {
        return Err(LutError::BadChannels);
    }
    let entries = samples.len() / channels;
    if !(2..=MAX_LUT_ENTRIES).contains(&entries) {
        return Err(LutError::TooLong);
    }
    let mut c = 0;
    while c < channels {
        let mut prev: u16 = 0;
        let mut first = true;
        let mut i = 0;
        while i < entries {
            let idx = match i.checked_mul(channels).and_then(|o| o.checked_add(c)) {
                Some(v) => v,
                None => return Err(LutError::TooLong),
            };
            let v = match samples.get(idx) {
                Some(&v) => v,
                None => return Err(LutError::Empty),
            };
            if !first && v < prev {
                return Err(LutError::NotMonotonic);
            }
            first = false;
            prev = v;
            i += 1;
        }
        c += 1;
    }
    Ok(entries)
}

/// HDR support *as decoded by the caller* from the sink's EDID CTA
/// block / DisplayPort DPCD. This module invents no bit layout: the
/// KMD fills this fact from the measured sink fields (which fields,
/// per sink, remain UNVERIFIED — see `docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md`
/// OQ-5/OQ-10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SinkHdrSupport {
    /// The sink declares static-metadata (HDR10-class) support.
    pub hdr_static: bool,
}

impl SinkHdrSupport {
    /// Build the HDR-metadata gate fact from decoded CTA-861 sink facts.
    ///
    /// Uses [`SinkHdrInfo::supports_hdr10_static`] (PQ + Static Metadata
    /// Type 1) to preserve the existing gate meaning; BT.2020 colorimetry
    /// joins only at the wire path where it is required (W2b/F5 in
    /// `impl-spec-video.md`). Absent or malformed EDID data must be passed
    /// through [`Self::denied`], never constructed as supported.
    pub const fn from_sink_hdr_info(info: &SinkHdrInfo) -> Self {
        Self {
            hdr_static: info.supports_hdr10_static(),
        }
    }

    /// Fail-closed fact for absent or malformed sink HDR information.
    pub const fn denied() -> Self {
        Self { hdr_static: false }
    }
}

/// HDR metadata blob gate failures (NOT numeric status; KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HdrMetadataError {
    /// The sink did not declare HDR support; the blob is rejected.
    UnsupportedBySink,
    /// A present blob with zero length (absence of metadata is the
    /// caller's `None`/NULL case, never an empty blob).
    EmptyBlob,
}

/// Gate an HDR metadata blob for a sink before any colour-pipeline use.
///
/// Honesty gate, checked first: when `sink` does not declare HDR
/// support the blob is rejected with
/// [`HdrMetadataError::UnsupportedBySink`] regardless of its contents,
/// so HDR metadata is never silently applied to a sink that cannot
/// consume it. The blob's per-type layout is UNVERIFIED (OQ-5), so
/// this gate deliberately never parses blob fields; it only requires
/// a present, non-empty blob (`EmptyBlob` otherwise).
pub fn validate_hdr_metadata_blob_for_sink(
    blob: &[u8],
    sink: SinkHdrSupport,
) -> Result<(), HdrMetadataError> {
    if !sink.hdr_static {
        return Err(HdrMetadataError::UnsupportedBySink);
    }
    if blob.is_empty() {
        return Err(HdrMetadataError::EmptyBlob);
    }
    Ok(())
}

/// Build an identity ramp (`0..0xFFFF` linear) into `out`.
/// Returns the entry count written.
pub fn build_identity_lut(
    out: &mut [u16],
    entries: usize,
    channels: usize,
) -> Result<usize, LutError> {
    if channels == 0 || channels > MAX_LUT_CHANNELS {
        return Err(LutError::BadChannels);
    }
    if !(2..=MAX_LUT_ENTRIES).contains(&entries) {
        return Err(LutError::TooLong);
    }
    match entries.checked_mul(channels) {
        Some(n) if n <= out.len() => {}
        _ => return Err(LutError::TooLong),
    }
    let mut i = 0;
    while i < entries {
        // Exact endpoints; linear ramp between them.
        let v = if i + 1 >= entries {
            LUT_MAX_VALUE
        } else {
            ((i as u32 * LUT_MAX_VALUE as u32) / (entries as u32 - 1)) as u16
        };
        let mut c = 0;
        while c < channels {
            let idx = i * channels + c;
            match out.get_mut(idx) {
                Some(s) => *s = v,
                None => return Err(LutError::TooLong),
            }
            c += 1;
        }
        i += 1;
    }
    Ok(entries)
}

/// sRGB opto-electronic encode of linear `l` in [0,1] (ITU-R BT.709
/// transfer). `powf` is unavailable in `core`, so `x^(1/2.4) = x^(5/12)`
/// is a 60-step f32 binary search: deterministic on x86-64 SSE2, no heap,
/// no panic (all inputs finite, multiply/compare only).
fn pow_5_12(x: f32) -> f32 {
    let x5 = x * x * x * x * x;
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    let mut i = 0;
    while i < 60 {
        let mid = 0.5 * (lo + hi);
        let mut y12 = 1.0f32;
        let mut k = 0;
        while k < 12 {
            y12 *= mid;
            k += 1;
        }
        if y12 <= x5 {
            lo = mid;
        } else {
            hi = mid;
        }
        i += 1;
    }
    lo
}

fn srgb_encode(l: f32) -> f32 {
    if l <= 0.0031308 {
        12.92 * l
    } else {
        1.055 * pow_5_12(l) - 0.055
    }
}

/// Build an sRGB regamma ramp (linear-light in, sRGB code out), quantized
/// to 16 bits. Exact 0 / 0xFFFF endpoints; monotone by construction.
/// NOTE (UNVERIFIED integration): uses f32 arithmetic (SSE2 on x86-64).
/// The KMD must only build LUTs at PASSIVE_LEVEL with extended processor
/// state saved per `docs/KERNEL_COMPAT.md`, or precompute offline.
pub fn build_srgb_lut(out: &mut [u16], entries: usize, channels: usize) -> Result<usize, LutError> {
    if channels == 0 || channels > MAX_LUT_CHANNELS {
        return Err(LutError::BadChannels);
    }
    if !(2..=MAX_LUT_ENTRIES).contains(&entries) {
        return Err(LutError::TooLong);
    }
    match entries.checked_mul(channels) {
        Some(n) if n <= out.len() => {}
        _ => return Err(LutError::TooLong),
    }
    let denom = (entries - 1) as f32;
    let mut i = 0;
    while i < entries {
        let v = if i == 0 {
            0u16
        } else if i + 1 >= entries {
            LUT_MAX_VALUE
        } else {
            let l = i as f32 / denom;
            let s = srgb_encode(l).clamp(0.0, 1.0);
            (s * 65535.0 + 0.5) as u16
        };
        let mut c = 0;
        while c < channels {
            let idx = i * channels + c;
            match out.get_mut(idx) {
                Some(s) => *s = v,
                None => return Err(LutError::TooLong),
            }
            c += 1;
        }
        i += 1;
    }
    Ok(entries)
}

/// Hardware LUT entries per stage (`NV_NUM_EVO_LUT_ENTRIES`,
/// `nvkms-types.h`): the HW surface holds 1025 entries (API ramps are
/// `NVKMS_LUT_ARRAY_SIZE = 1024`, `nvkms-api-types.h`).
pub const HW_LUT_ENTRIES: usize = 1025;
/// VSS header size in LUT entries (`NV_LUT_VSS_HEADER_SIZE`).
pub const LUT_VSS_HEADER_ENTRIES: usize = 4;
/// Total entries in one HW LUT stage array (header + entries).
pub const LUT_HW_SURFACE_ENTRIES: usize = LUT_VSS_HEADER_ENTRIES + HW_LUT_ENTRIES;
/// Bytes per HW LUT entry (`NVKMS_LUT_CAPS_LUT_ENTRY_SIZE`): one
/// `{Red, Green, Blue, Unused}` u16 quad (`NVEvoLutEntryRec`).
pub const LUT_ENTRY_BYTES: usize = 8;

/// LUT entry formats (`NvKmsLUTFormat`, `nvkms-api-types.h`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LutEntryFormat {
    /// Normalized fixed point mapping [0,1] to [0x0000, 0xFFFF].
    Unorm16,
    /// Half-precision float entries (kept typed; no FP16 math here).
    Fp16,
    /// 14-bit workaround format for HW bug 813188 (see conversion).
    Unorm14War813188,
}

/// UNORM16 → UNORM14_WAR_813188 conversion, exact open formula:
/// `((unorm16 >> 2) & ~7) + 0x6000` (`nvkms-api-types.h`).
pub const fn unorm16_to_war14(v: u16) -> u16 {
    ((v >> 2) & !7u16).saturating_add(0x6000)
}

/// Pack planar per-component API ramps (`NvKmsLutRamps`: separate
/// red/green/blue arrays of at most [`MAX_LUT_ENTRIES`] u16 each) into
/// HW surface entries `{R, G, B, Unused=0}` interleaved quads.
/// Returns the entry count written.
pub fn pack_lut_hw_entries(
    red: &[u16],
    green: &[u16],
    blue: &[u16],
    out: &mut [u16],
) -> Result<usize, LutError> {
    let entries = red.len();
    if entries == 0 {
        return Err(LutError::Empty);
    }
    if green.len() != entries || blue.len() != entries {
        return Err(LutError::BadChannels);
    }
    if entries > MAX_LUT_ENTRIES {
        return Err(LutError::TooLong);
    }
    match entries.checked_mul(4) {
        Some(n) if n <= out.len() => {}
        _ => return Err(LutError::TooLong),
    }
    let mut i = 0;
    while i < entries {
        let base = i * 4;
        let r = match red.get(i) {
            Some(&v) => v,
            None => return Err(LutError::Empty),
        };
        let g = match green.get(i) {
            Some(&v) => v,
            None => return Err(LutError::Empty),
        };
        let b = match blue.get(i) {
            Some(&v) => v,
            None => return Err(LutError::Empty),
        };
        match out.get_mut(base) {
            Some(o) => *o = r,
            None => return Err(LutError::TooLong),
        }
        match out.get_mut(base + 1) {
            Some(o) => *o = g,
            None => return Err(LutError::TooLong),
        }
        match out.get_mut(base + 2) {
            Some(o) => *o = b,
            None => return Err(LutError::TooLong),
        }
        match out.get_mut(base + 3) {
            Some(o) => *o = 0,
            None => return Err(LutError::TooLong),
        }
        i += 1;
    }
    Ok(entries)
}

/// Validate an HW LUT surface entry count against the stage array
/// capacity (header + [`HW_LUT_ENTRIES`]). Returns total surface
/// entries including the VSS header. VSS segment-count bounds are
/// capability-reported (`NvKmsLUTCaps`) and **UNVERIFIED** here.
pub const fn validate_lut_hw_surface(lut_entries: usize) -> Result<usize, LutError> {
    if lut_entries == 0 {
        Err(LutError::Empty)
    } else if lut_entries > HW_LUT_ENTRIES {
        Err(LutError::TooLong)
    } else {
        Ok(lut_entries + LUT_VSS_HEADER_ENTRIES)
    }
}

/// 3x4 row-major CSC matrix. Stored entries are signed 21-bit S5.16
/// field values (see module header for the S3.16-API-comment vs S5.16-HW
/// discrepancy). Output C' = M x [in0, in1, in2, 1]; for the FMT presets
/// the input vector is `[Cr, Y, Cb, 1]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CscMatrix {
    pub m: [[i32; 4]; 3],
}

/// Identity (RGB passthrough; the open table uses identity for all RGB).
/// Source: `nvkms-evo3.c:111-116`.
pub const CSC_IDENTITY: CscMatrix = CscMatrix {
    m: [[0x10000, 0, 0, 0], [0, 0x10000, 0, 0], [0, 0, 0x10000, 0]],
};

/// Rec.601 limited-range, shared across 8/10/12bpc.
/// Source: `nvkms-evo3.c:118-122`.
pub const CSC_601_LTD: CscMatrix = CscMatrix {
    m: [
        [0x19A29, 0x12B3C, 0, 0x1F2038u32 as i32],
        [0x1F2F14u32 as i32, 0x12B3C, 0x1F9B52u32 as i32, 0x8819],
        [0, 0x12B3C, 0x20668, 0x1EEA18u32 as i32],
    ],
};

/// Rec.601 full-range 8bpc. Source: `nvkms-evo3.c:125-129`.
pub const CSC_601_FULL_8: CscMatrix = CscMatrix {
    m: [
        [0x1684C, 0x100FD, 0, 0x1F4D42u32 as i32],
        [0x1F487Au32 as i32, 0x100FD, 0x1FA790u32 as i32, 0x86EB],
        [0, 0x100FD, 0x1C762, 0x1F1E16u32 as i32],
    ],
};

/// Rec.601 full-range 10bpc. Source: `nvkms-evo3.c:139-143`.
pub const CSC_601_FULL_10: CscMatrix = CscMatrix {
    m: [
        [0x1673E, 0x1003C, 0, 0x1F4CBBu32 as i32],
        [0x1F4903u32 as i32, 0x1003C, 0x1FA7D2u32 as i32, 0x8751],
        [0, 0x1003C, 0x1C60C, 0x1F1D6Bu32 as i32],
    ],
};

/// Rec.601 full-range 12bpc. Source: `nvkms-evo3.c:153-157`.
pub const CSC_601_FULL_12: CscMatrix = CscMatrix {
    m: [
        [0x166FA, 0x1000C, 0, 0x1F4C99u32 as i32],
        [0x1F4926u32 as i32, 0x1000C, 0x1FA7E3u32 as i32, 0x876B],
        [0, 0x1000C, 0x1C5B7, 0x1F1D41u32 as i32],
    ],
};

/// Rec.709 limited-range, shared across 8/10/12bpc.
/// Source: `nvkms-evo3.c:160-164`.
pub const CSC_709_LTD: CscMatrix = CscMatrix {
    m: [
        [0x1CCB7, 0x12B3C, 0, 0x1F06F1u32 as i32],
        [0x1F770Cu32 as i32, 0x12B3C, 0x1FC933u32 as i32, 0x4D2D],
        [0, 0x12B3C, 0x21EDD, 0x1EDDDEu32 as i32],
    ],
};

/// Rec.709 full-range 8bpc. Source: `nvkms-evo3.c:167-171`.
pub const CSC_709_FULL_8: CscMatrix = CscMatrix {
    m: [
        [0x194B4, 0x100FD, 0, 0x1F373Au32 as i32],
        [0x1F87B3u32 as i32, 0x100FD, 0x1FCFDCu32 as i32, 0x5390],
        [0, 0x100FD, 0x1DCDE, 0x1F136Eu32 as i32],
    ],
};

/// Rec.709 full-range 10bpc. Source: `nvkms-evo3.c:181-185`.
pub const CSC_709_FULL_10: CscMatrix = CscMatrix {
    m: [
        [0x19385, 0x1003C, 0, 0x1F36A3u32 as i32],
        [0x1F880Du32 as i32, 0x1003C, 0x1FD000u32 as i32, 0x53CF],
        [0, 0x1003C, 0x1DB78, 0x1F12BBu32 as i32],
    ],
};

/// Rec.709 full-range 12bpc. Source: `nvkms-evo3.c:195-199`.
pub const CSC_709_FULL_12: CscMatrix = CscMatrix {
    m: [
        [0x19339, 0x1000C, 0, 0x1F367Du32 as i32],
        [0x1F8823u32 as i32, 0x1000C, 0x1FD009u32 as i32, 0x53DF],
        [0, 0x1000C, 0x1DB1F, 0x1F128Eu32 as i32],
    ],
};

/// Rec.2020 limited-range, shared across 8/10/12bpc.
/// Source: `nvkms-evo3.c:202-206`.
pub const CSC_2020_LTD: CscMatrix = CscMatrix {
    m: [
        [0x1AF66, 0x12B3C, 0, 0x1F1599u32 as i32],
        [0x1F58D9u32 as i32, 0x12B3C, 0x1FCFDCu32 as i32, 0x58F2],
        [0, 0x12B3C, 0x22669, 0x1EDA18u32 as i32],
    ],
};

/// Rec.2020 full-range 8bpc. Source: `nvkms-evo3.c:209-213`.
pub const CSC_2020_FULL_8: CscMatrix = CscMatrix {
    m: [
        [0x17AF4, 0x100FD, 0, 0x1F4401u32 as i32],
        [0x1F6D2Bu32 as i32, 0x100FD, 0x1FD5B6u32 as i32, 0x5DD2],
        [0, 0x100FD, 0x1E37F, 0x1F1024u32 as i32],
    ],
};

/// Rec.2020 full-range 10bpc. Source: `nvkms-evo3.c:223-227`.
pub const CSC_2020_FULL_10: CscMatrix = CscMatrix {
    m: [
        [0x179D8, 0x1003C, 0, 0x1F4372u32 as i32],
        [0x1F6D99u32 as i32, 0x1003C, 0x1FD5D6u32 as i32, 0x5E19],
        [0, 0x1003C, 0x1E214, 0x1F0F6Eu32 as i32],
    ],
};

/// Rec.2020 full-range 12bpc. Source: `nvkms-evo3.c:237-241`.
pub const CSC_2020_FULL_12: CscMatrix = CscMatrix {
    m: [
        [0x17991, 0x1000C, 0, 0x1F434Fu32 as i32],
        [0x1F6DB5u32 as i32, 0x1000C, 0x1FD5DEu32 as i32, 0x5E2B],
        [0, 0x1000C, 0x1E1BA, 0x1F0F41u32 as i32],
    ],
};

/// Input colorimetry selector (public ITU-R BT.601/709/2020 names).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Colorimetry {
    Bt601,
    Bt709,
    Bt2020,
}

/// Input range: the LTD/FULL distinction lives on the YUV input side;
/// RGB output is always full range (open table comment, nvkms-evo3.c).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CscRange {
    Limited,
    Full,
}

/// Input bit depth selects the FULL-table variant (LTD rows are shared).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CscBpc {
    Bpc8,
    Bpc10,
    Bpc12,
}

/// Conversion input: RGB passes through, YUV selects a matrix.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CscInput {
    Rgb,
    Yuv {
        std: Colorimetry,
        range: CscRange,
        bpc: CscBpc,
    },
}

/// Plan the conversion matrix. RGB input is always identity.
pub const fn select_csc(input: CscInput) -> &'static CscMatrix {
    match input {
        CscInput::Rgb => &CSC_IDENTITY,
        CscInput::Yuv {
            std: Colorimetry::Bt601,
            range: CscRange::Limited,
            ..
        } => &CSC_601_LTD,
        CscInput::Yuv {
            std: Colorimetry::Bt601,
            range: CscRange::Full,
            bpc: CscBpc::Bpc8,
        } => &CSC_601_FULL_8,
        CscInput::Yuv {
            std: Colorimetry::Bt601,
            range: CscRange::Full,
            bpc: CscBpc::Bpc10,
        } => &CSC_601_FULL_10,
        CscInput::Yuv {
            std: Colorimetry::Bt601,
            range: CscRange::Full,
            bpc: CscBpc::Bpc12,
        } => &CSC_601_FULL_12,
        CscInput::Yuv {
            std: Colorimetry::Bt709,
            range: CscRange::Limited,
            ..
        } => &CSC_709_LTD,
        CscInput::Yuv {
            std: Colorimetry::Bt709,
            range: CscRange::Full,
            bpc: CscBpc::Bpc8,
        } => &CSC_709_FULL_8,
        CscInput::Yuv {
            std: Colorimetry::Bt709,
            range: CscRange::Full,
            bpc: CscBpc::Bpc10,
        } => &CSC_709_FULL_10,
        CscInput::Yuv {
            std: Colorimetry::Bt709,
            range: CscRange::Full,
            bpc: CscBpc::Bpc12,
        } => &CSC_709_FULL_12,
        CscInput::Yuv {
            std: Colorimetry::Bt2020,
            range: CscRange::Limited,
            ..
        } => &CSC_2020_LTD,
        CscInput::Yuv {
            std: Colorimetry::Bt2020,
            range: CscRange::Full,
            bpc: CscBpc::Bpc8,
        } => &CSC_2020_FULL_8,
        CscInput::Yuv {
            std: Colorimetry::Bt2020,
            range: CscRange::Full,
            bpc: CscBpc::Bpc10,
        } => &CSC_2020_FULL_10,
        CscInput::Yuv {
            std: Colorimetry::Bt2020,
            range: CscRange::Full,
            bpc: CscBpc::Bpc12,
        } => &CSC_2020_FULL_12,
    }
}

const fn sat_i32(v: i64) -> i32 {
    if v > i32::MAX as i64 {
        i32::MAX
    } else if v < i32::MIN as i64 {
        i32::MIN
    } else {
        v as i32
    }
}

/// Sign-extend a stored 21-bit S5.16 field value (HW programming
/// truncates via `DRF_NUM`; presets use the full 21-bit range,
/// including negative coefficients encoded above `0x10_0000`).
const fn sx21(v: i32) -> i32 {
    let x = v & 0x001F_FFFF;
    if x & 0x0010_0000 != 0 {
        x - 0x0020_0000
    } else {
        x
    }
}

const fn mul_s5_16(a: i32, b: i32) -> i32 {
    sat_i32(((a as i64 * b as i64) + 0x8000) >> 16)
}

const fn dot(a0: i32, a1: i32, a2: i32, a3: i32, r: i32, g: i32, b: i32) -> i32 {
    let acc = mul_s5_16(sx21(a0), r) as i64
        + mul_s5_16(sx21(a1), g) as i64
        + mul_s5_16(sx21(a2), b) as i64
        + sx21(a3) as i64;
    sat_i32(acc)
}

/// CSC coefficient envelope = the signed 21-bit S5.16 field range
/// `[-0x20_0000, 0x1F_FFFF]` ([-32.0, 32.0) at 16 fractional bits):
/// every entry of the open FMT preset tables lies inside it, and HW
/// programming truncates to this field (`DRF_NUM` in `nvkms-evo3.c`).
/// The API header's S3.16 comment does not describe the FMT/HW path
/// (see module header); generic-override field width is UNVERIFIED.
pub const CSC_COEF_MIN: i32 = -0x0020_0000;
/// See [`CSC_COEF_MIN`].
pub const CSC_COEF_MAX: i32 = 0x001F_FFFF;

/// CSC validation failures (NOT numeric status; KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CscError {
    CoefOutOfRange,
}

/// Validate all 12 entries (3x3 coefficients + offset column) against the
/// [`CSC_COEF_MIN`]..=[`CSC_COEF_MAX`] envelope. All 13 preset matrices
/// (identity + 12 YUV tables) pass by construction.
pub fn validate_csc(m: &CscMatrix) -> Result<(), CscError> {
    let mut r = 0;
    while r < 3 {
        let mut c = 0;
        while c < 4 {
            let v = match m.m.get(r).and_then(|row| row.get(c)) {
                Some(&v) => v,
                None => return Err(CscError::CoefOutOfRange),
            };
            if !(CSC_COEF_MIN..=CSC_COEF_MAX).contains(&v) {
                return Err(CscError::CoefOutOfRange);
            }
            c += 1;
        }
        r += 1;
    }
    Ok(())
}

/// Apply a matrix to coded inputs `(in0, in1, in2)` in matrix column
/// order (for the FMT presets: `(Cr, Y, Cb)`), with `1.0 = 0x10000` and
/// coefficients/offsets decoded as signed 21-bit S5.16. Saturating;
/// panic-free.
pub const fn apply_csc(m: &CscMatrix, r: i32, g: i32, b: i32) -> [i32; 3] {
    let [[a00, a01, a02, a03], [a10, a11, a12, a13], [a20, a21, a22, a23]] = m.m;
    [
        dot(a00, a01, a02, a03, r, g, b),
        dot(a10, a11, a12, a13, r, g, b),
        dot(a20, a21, a22, a23, r, g, b),
    ]
}

/// Hardware cursor dimensions in pixels (`nvkms-evo3.c:6077-6087`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorSize {
    S64,
    S128,
    S256,
}

impl CursorSize {
    pub const fn pixels(self) -> u16 {
        match self {
            Self::S64 => 64,
            Self::S128 => 128,
            Self::S256 => 256,
        }
    }

    pub const fn from_pixels(px: u16) -> Option<Self> {
        match px {
            64 => Some(Self::S64),
            128 => Some(Self::S128),
            256 => Some(Self::S256),
            _ => None,
        }
    }
}

/// Cursor surface format. `XorMask` is the legacy 1bpp path, UNVERIFIED
/// against current silicon (kept for the KMD to reject or handle).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorFormat {
    Argb8888,
    PremulArgb8888,
    XorMask,
}

/// Cursor pointer: size, format, hotspot, and an opaque KMD surface id
/// (never a GPU address; the KMD binds the allocation).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorPointer {
    pub size: CursorSize,
    pub format: CursorFormat,
    pub hot_x: u16,
    pub hot_y: u16,
    pub surface: u64,
}

/// Cursor failures (NOT numeric status; the KMD maps them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorError {
    BadSize,
    BadHotspot,
    NoSurface,
    NotVisible,
    BadPitch,
}

/// Validate a pointer: known size, hotspot strictly inside (`< size`),
/// nonzero surface.
pub const fn validate_pointer(
    size_px: u16,
    format: CursorFormat,
    hot_x: u16,
    hot_y: u16,
    surface: u64,
) -> Result<CursorPointer, CursorError> {
    let size = match CursorSize::from_pixels(size_px) {
        Some(s) => s,
        None => return Err(CursorError::BadSize),
    };
    if hot_x >= size_px || hot_y >= size_px {
        return Err(CursorError::BadHotspot);
    }
    if surface == 0 {
        return Err(CursorError::NoSurface);
    }
    Ok(CursorPointer {
        size,
        format,
        hot_x,
        hot_y,
        surface,
    })
}

/// On-screen classification against the active mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorVisibility {
    FullyVisible,
    PartiallyVisible,
    OffScreen,
}

/// Visible clip rectangle, clamped to the mode (empty when off-screen).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClipRect {
    pub x0: u32,
    pub y0: u32,
    pub x1: u32,
    pub y1: u32,
}

/// Classify + clip a cursor at `(x, y)` (hotspot-relative top-left).
/// Panic-free for any i32 position (saturating, clamped).
pub fn clip_cursor(
    mode: &DisplayTiming,
    size_px: u16,
    x: i32,
    y: i32,
) -> (CursorVisibility, ClipRect) {
    let w = mode.width as i32;
    let h = mode.height as i32;
    let s = size_px as i32;
    let x1 = x.saturating_add(s);
    let y1 = y.saturating_add(s);
    let cx0 = x.max(0).min(w);
    let cy0 = y.max(0).min(h);
    let cx1 = x1.max(0).min(w);
    let cy1 = y1.max(0).min(h);
    let empty = cx1 <= cx0 || cy1 <= cy0;
    if empty {
        return (
            CursorVisibility::OffScreen,
            ClipRect {
                x0: 0,
                y0: 0,
                x1: 0,
                y1: 0,
            },
        );
    }
    let full = x >= 0 && y >= 0 && x1 <= w && y1 <= h;
    (
        if full {
            CursorVisibility::FullyVisible
        } else {
            CursorVisibility::PartiallyVisible
        },
        ClipRect {
            x0: cx0 as u32,
            y0: cy0 as u32,
            x1: cx1 as u32,
            y1: cy1 as u32,
        },
    )
}

/// Bytes per cursor pixel for a format (ARGB/premul = 4 B stored;
/// XorMask = 1 bpp legacy path, UNVERIFIED on current silicon).
pub const fn cursor_bytes_per_pixel(format: CursorFormat) -> u32 {
    match format {
        CursorFormat::Argb8888 | CursorFormat::PremulArgb8888 => 4,
        CursorFormat::XorMask => 1,
    }
}

/// Minimum row pitch in bytes for a cursor surface of `size_px` in
/// `format`: `width * bpp` for byte formats, `ceil(width / 8)` for the
/// 1 bpp XorMask. Strides above the minimum (padding) are accepted by
/// [`validate_cursor_pitch`]; the hardware maximum pitch cited in the
/// module header (`nvkms-evo3.c:3198`) is **UNVERIFIED** here and is
/// deliberately not invented.
pub const fn cursor_min_pitch_bytes(size: CursorSize, format: CursorFormat) -> u32 {
    let w = size.pixels() as u32;
    match format {
        CursorFormat::XorMask => w.div_ceil(8),
        _ => w.saturating_mul(cursor_bytes_per_pixel(format)),
    }
}

/// Validate a cursor row pitch: must be at least the format minimum for
/// the pointer size. Returns the accepted pitch.
pub const fn validate_cursor_pitch(
    size: CursorSize,
    format: CursorFormat,
    pitch_bytes: u32,
) -> Result<u32, CursorError> {
    if pitch_bytes < cursor_min_pitch_bytes(size, format) {
        Err(CursorError::BadPitch)
    } else {
        Ok(pitch_bytes)
    }
}

/// Cursor top-left coordinate for a hotspot position: `pos - hotspot`,
/// saturating (panic-free for `i32::MIN`/`MAX` positions).
pub const fn cursor_top_left(pos: i32, hot: u16) -> i32 {
    pos.saturating_sub(hot as i32)
}

/// Semantic cursor position plan (T-e): raw screen point plus its
/// hotspot-derived top-left and visibility/clip classification. The
/// single EVO word encoder (`evo_method_stream::build_cursor_hotspot_
/// stream`, G5-2 owned — this module deliberately contains no second
/// word encoder) consumes the **raw** point (`pos_x`/`pos_y`) with no
/// hotspot adjustment, per G5-2's Nouveau trail
/// (`dispnv50/wndw.c:365-368`, `cursc37a.c:41-45`); whether that point
/// is semantically top-left or hotspot anchor is **UNVERIFIED** in the
/// open sources, so both values travel explicitly and the KMD picks —
/// never a second offset inside the encoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorPositionPlan {
    pub pos_x: i32,
    pub pos_y: i32,
    pub top_left_x: i32,
    pub top_left_y: i32,
    pub visibility: CursorVisibility,
    pub clip: ClipRect,
}

/// Plan a cursor position for the currently programmed pointer: applies
/// the pointer's hotspot offset, then clips against `mode`. Requires a
/// programmed pointer (else `NotVisible`, blink-rule style); does not
/// mutate `state` (the KMD applies the plan, then records via
/// [`plan_move`]).
pub fn plan_cursor_position(
    state: &CursorState,
    mode: &DisplayTiming,
    pos_x: i32,
    pos_y: i32,
) -> Result<CursorPositionPlan, CursorError> {
    let pointer = match state.pointer {
        Some(p) => p,
        None => return Err(CursorError::NotVisible),
    };
    let top_left_x = cursor_top_left(pos_x, pointer.hot_x);
    let top_left_y = cursor_top_left(pos_y, pointer.hot_y);
    let (visibility, clip) = clip_cursor(mode, pointer.size.pixels(), top_left_x, top_left_y);
    Ok(CursorPositionPlan {
        pos_x,
        pos_y,
        top_left_x,
        top_left_y,
        visibility,
        clip,
    })
}

/// Ordered cursor operations for the KMD (Evo cursor programming happens
/// there; numeric method offsets UNVERIFIED and excluded).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CursorOp {
    SetPointer {
        size_px: u16,
        premul: bool,
        hot_x: u16,
        hot_y: u16,
        surface: u64,
    },
    Show,
    Hide,
    Move {
        x: i32,
        y: i32,
    },
}

pub const MAX_CURSOR_OPS: usize = 8;

/// Deterministic cursor plan: fixed array + length, byte-encodable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorPlan {
    pub ops: [Option<CursorOp>; MAX_CURSOR_OPS],
    pub len: usize,
}

impl CursorPlan {
    pub const fn empty() -> Self {
        Self {
            ops: [None; MAX_CURSOR_OPS],
            len: 0,
        }
    }

    pub fn push(&mut self, op: CursorOp) -> Result<(), CursorError> {
        if self.len >= MAX_CURSOR_OPS {
            return Err(CursorError::NoSurface);
        }
        match self.ops.get_mut(self.len) {
            Some(slot) => {
                *slot = Some(op);
                self.len += 1;
                Ok(())
            }
            None => Err(CursorError::NoSurface),
        }
    }
}

/// Live cursor state machine (KMD-owned; pure transitions here).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CursorState {
    pub pointer: Option<CursorPointer>,
    pub x: i32,
    pub y: i32,
    pub visible: bool,
}

impl Default for CursorState {
    fn default() -> Self {
        Self::new()
    }
}

impl CursorState {
    pub const fn new() -> Self {
        Self {
            pointer: None,
            x: 0,
            y: 0,
            visible: false,
        }
    }
}

/// Plan a pointer commit: validate, then SetPointer (+ Show when asked).
/// Never reports visible without a programmed surface (blink-rule style).
pub fn plan_set_pointer(
    state: &mut CursorState,
    size_px: u16,
    format: CursorFormat,
    hot_x: u16,
    hot_y: u16,
    surface: u64,
    show: bool,
) -> Result<CursorPlan, CursorError> {
    let pointer = validate_pointer(size_px, format, hot_x, hot_y, surface)?;
    let mut plan = CursorPlan::empty();
    plan.push(CursorOp::SetPointer {
        size_px,
        premul: matches!(format, CursorFormat::PremulArgb8888),
        hot_x,
        hot_y,
        surface,
    })?;
    if show {
        plan.push(CursorOp::Show)?;
    }
    state.pointer = Some(pointer);
    state.visible = show;
    Ok(plan)
}

/// Plan show: requires a programmed pointer (else `NotVisible`).
pub fn plan_show(state: &mut CursorState) -> Result<CursorPlan, CursorError> {
    match state.pointer {
        Some(_) => {}
        None => return Err(CursorError::NotVisible),
    }
    let mut plan = CursorPlan::empty();
    plan.push(CursorOp::Show)?;
    state.visible = true;
    Ok(plan)
}

/// Plan hide: always legal, idempotent.
pub fn plan_hide(state: &mut CursorState) -> Result<CursorPlan, CursorError> {
    let mut plan = CursorPlan::empty();
    plan.push(CursorOp::Hide)?;
    state.visible = false;
    Ok(plan)
}

/// Plan a move: always legal; clipping is evaluated at latch time.
pub fn plan_move(state: &mut CursorState, x: i32, y: i32) -> Result<CursorPlan, CursorError> {
    let mut plan = CursorPlan::empty();
    plan.push(CursorOp::Move { x, y })?;
    state.x = x;
    state.y = y;
    Ok(plan)
}

/// Stable byte encoding of a cursor plan for determinism checks.
pub fn encode_plan(plan: &CursorPlan, out: &mut [u8]) -> usize {
    let mut pos = 0usize;
    let mut i = 0;
    while i < plan.len {
        let op = match plan.ops.get(i) {
            Some(Some(o)) => *o,
            _ => break,
        };
        let (tag, a, b, c) = op_code(&op);
        pos = push_u32(out, pos, tag);
        pos = push_u32(out, pos, a);
        pos = push_u32(out, pos, b);
        pos = push_u32(out, pos, c);
        i += 1;
    }
    pos
}

fn op_code(op: &CursorOp) -> (u32, u32, u32, u32) {
    match *op {
        CursorOp::SetPointer {
            size_px,
            premul,
            hot_x,
            hot_y,
            surface,
        } => (
            1,
            size_px as u32,
            ((premul as u32) << 16) | ((hot_x as u32) << 8) | hot_y as u32,
            surface as u32,
        ),
        CursorOp::Show => (2, 0, 0, 0),
        CursorOp::Hide => (3, 0, 0, 0),
        CursorOp::Move { x, y } => (4, x as u32, y as u32, 0),
    }
}

fn push_u32(out: &mut [u8], pos: usize, v: u32) -> usize {
    if pos.saturating_add(4) > out.len() {
        return pos;
    }
    match out.get_mut(pos..pos + 4) {
        Some(slot) => {
            let b = v.to_le_bytes();
            slot[0] = b[0];
            slot[1] = b[1];
            slot[2] = b[2];
            slot[3] = b[3];
            pos + 4
        }
        None => pos,
    }
}

#[cfg(test)]
#[path = "color_cursor_model/tests.rs"]
mod tests;
