//! Pure `#![no_std]`, `#![forbid(unsafe_code)]` HDMI / DP-audio model:
//! CEA-861 InfoFrame encoders, HDA ELD encoder, and an I2C-over-DP-AUX
//! segmented E-DDC EDID read sequencer.
//!
//! The KMD owns every InfoFrame register write, ELD buffer handoff, and AUX
//! transaction; this module only builds bytes and decides next operations.
//!
//! Provenance (read-only clean-room sources, no copied text):
//! - ELD 96-byte structure (4-byte header, 76-byte baseline with 15 SADs,
//!   speaker allocation, monitor name, connector type; 16-byte vendor
//!   block) and `NV0073_CTRL_CMD_DFP_SET_ELD_AUDIO_CAPS (0x731144)`: NVIDIA
//!   open headers `ctrl0073dfp.h:295-377`. Exact ELD bit packing follows the
//!   HDA ELD field names and is UNVERIFIED against the HDA ECR; the RM
//!   control is symbolic only and never issued here.
//! - InfoFrame packet shape (HB type/version/length, DB0 checksum, payload)
//!   and CEA-861 field names: public CEA-861/CTA-861 structure descriptions.
//!   Numeric coding-type/frequency/flag values used below are the public
//!   CTA-861 code points; anything not traceable to them is UNVERIFIED.
//! - I2C-over-AUX E-DDC (`0x30` segment pointer, `0x50` DDC offset,
//!   16-byte AUX bursts, `AUX_DEFER`/`I2C_NACK` retries): public VESA DP and
//!   E-DDC structure descriptions. Retry bounds are policy, UNVERIFIED.
//!
//! Evidence: every row `[A]` static analysis only. No VM/HW execution.

use super::hdr_static_model::{HdrStaticInfo, SinkHdrInfo};

/// InfoFrame packet types (public CEA-861 packet numbers).
pub const INFOFRAME_AVI: u8 = 0x82;
pub const INFOFRAME_AUDIO: u8 = 0x84;
pub const INFOFRAME_VENDOR: u8 = 0x81;
pub const INFOFRAME_DRM: u8 = 0x87;

/// HDMI OUI for the Vendor-Specific InfoFrame (public identifier).
pub const HDMI_OUI: [u8; 3] = [0x03, 0x0c, 0x00];

/// Symbolic RM ELD control id (`ctrl0073dfp.h:356`). UNVERIFIED for use;
/// never issued by this module — documented so the KMD lead can wire it.
pub const NV0073_CTRL_CMD_DFP_SET_ELD_AUDIO_CAPS: u32 = 0x731144;

/// ELD buffer size from the RM header (`ctrl0073dfp.h:372`: 96 bytes).
pub const ELD_BUFFER_SIZE: usize = 96;
/// Baseline SAD capacity (`ctrl0073dfp.h`: 15 SADs x 3 bytes).
pub const ELD_MAX_SADS: usize = 15;
/// Monitor-name capacity in the ELD baseline block.
pub const ELD_MAX_NAME: usize = 16;
/// ELD layout version carried in the header. UNVERIFIED exact HDA value.
pub const ELD_VERSION: u8 = 2;

/// Connector type for the ELD (HDA field names; values UNVERIFIED).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EldConnector {
    Hdmi,
    DisplayPort,
}

/// InfoFrame encode errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InfoFrameError {
    BadLength,
    BadVic,
    BadPayload,
    /// HDR-shaped frame rejected: the sink did not declare support.
    UnsupportedBySink,
}

/// HDR support *as decoded by the caller* from the sink's EDID CTA
/// block / DisplayPort DPCD. This module invents no bit layout: the
/// KMD fills this fact from the measured sink fields (which fields,
/// per sink, remain UNVERIFIED — see `docs/MPO_HDR_VRR_KERNEL_WIRING_SPEC.md`
/// OQ-5/OQ-10) and owns every register write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SinkHdrSupport {
    /// The sink declares static-metadata (HDR10-class) support.
    pub hdr10_static: bool,
}

impl SinkHdrSupport {
    /// Build the HDR10-static DRM gate fact from decoded CTA-861 sink facts.
    ///
    /// Uses [`SinkHdrInfo::supports_hdr10_static`] (PQ + Static Metadata
    /// Type 1) to preserve the existing gate meaning; BT.2020 colorimetry
    /// joins only at the wire path where it is required (W2b/F5 in
    /// `impl-spec-video.md`). Absent or malformed EDID data must be passed
    /// through [`Self::denied`], never constructed as supported.
    pub const fn from_sink_hdr_info(info: &SinkHdrInfo) -> Self {
        Self {
            hdr10_static: info.supports_hdr10_static(),
        }
    }

    /// Fail-closed fact for absent or malformed sink HDR information.
    pub const fn denied() -> Self {
        Self {
            hdr10_static: false,
        }
    }
}

/// Packed InfoFrame: 4 header bytes + payload, with used length.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InfoPacket {
    pub bytes: [u8; 32],
    pub len: usize,
}

/// Generic packer: HB(type, version, payload len) + checksum + payload.
/// Payload is capped at 27 bytes (largest CEA-861 InfoFrame body).
pub fn pack_infoframe(
    frame_type: u8,
    version: u8,
    payload: &[u8],
) -> Result<InfoPacket, InfoFrameError> {
    if payload.len() > 27 {
        return Err(InfoFrameError::BadPayload);
    }
    let mut bytes = [0u8; 32];
    match bytes.get_mut(0..4) {
        Some(h) => {
            h[0] = frame_type;
            h[1] = version;
            h[2] = payload.len() as u8;
            h[3] = 0; // checksum filled below
        }
        None => return Err(InfoFrameError::BadPayload),
    }
    let mut i = 0;
    while i < payload.len() {
        let b = match payload.get(i) {
            Some(&b) => b,
            None => return Err(InfoFrameError::BadPayload),
        };
        match bytes.get_mut(4 + i) {
            Some(slot) => *slot = b,
            None => return Err(InfoFrameError::BadPayload),
        }
        i += 1;
    }
    // Checksum over HB0..HB2 + DB1..DBn: DB0 = (256 - sum) mod 256.
    let mut sum: u32 = 0;
    let mut k = 0;
    let total = 4 + payload.len();
    while k < total {
        // Skip DB0 (index 3) in the accumulation.
        if k != 3 {
            match bytes.get(k) {
                Some(&b) => sum = sum.wrapping_add(b as u32),
                None => return Err(InfoFrameError::BadPayload),
            }
        }
        k += 1;
    }
    let crc = (256 - (sum & 0xff)) as u8;
    match bytes.get_mut(3) {
        Some(slot) => *slot = crc,
        None => return Err(InfoFrameError::BadPayload),
    }
    Ok(InfoPacket {
        bytes,
        len: 4 + payload.len(),
    })
}

/// Verify a packed frame's checksum.
pub fn verify_infoframe(packet: &InfoPacket) -> bool {
    if packet.len < 4 || packet.len > 32 {
        return false;
    }
    let mut sum: u32 = 0;
    let mut i = 0;
    while i < packet.len {
        match packet.bytes.get(i) {
            Some(&b) => sum = sum.wrapping_add(b as u32),
            None => return false,
        }
        i += 1;
    }
    (sum & 0xff) == 0
}

/// AVI colorspace (public CTA-861 Y-field codes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AviColorspace {
    Rgb,
    YcbCr422,
    YcbCr444,
}

/// AVI encoding for one mode: VIC (CTA-861 code), aspect, quantization,
/// colorimetry, and pixel repetition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AviParams {
    pub vic: u8,
    pub ycbcr420: bool,
    pub colorspace: AviColorspace,
    pub aspect_16_9: bool,
    pub full_range: bool,
    pub colorimetry_709: bool,
    pub pixel_repeat: u8,
}

pub fn encode_avi(p: &AviParams) -> Result<InfoPacket, InfoFrameError> {
    if p.vic == 0 || p.pixel_repeat > 15 {
        return Err(InfoFrameError::BadVic);
    }
    let y = match p.colorspace {
        AviColorspace::Rgb => 0u8,
        AviColorspace::YcbCr422 => 1u8,
        AviColorspace::YcbCr444 => 2u8,
    };
    let mut db = [0u8; 13];
    db[0] = (y << 5) | 0x10; // A0 active-format present, S = overscan
    db[1] = (u8::from(p.colorimetry_709) << 6)
        | (u8::from(p.aspect_16_9) << 4)
        | (u8::from(p.full_range) << 2);
    db[2] = p.vic;
    db[3] = p.pixel_repeat & 0x0f;
    pack_infoframe(INFOFRAME_AVI, 2, &db)
}

/// Audio coding type (public CTA-861 CT codes).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioCoding {
    Pcm,
    Ac3,
    Mpeg1,
    Mp3,
    Mpeg2,
    Aac,
    Dts,
}

impl AudioCoding {
    pub const fn code(self) -> u8 {
        match self {
            Self::Pcm => 1,
            Self::Ac3 => 2,
            Self::Mpeg1 => 3,
            Self::Mp3 => 4,
            Self::Mpeg2 => 5,
            Self::Aac => 6,
            Self::Dts => 7,
        }
    }
}

/// Audio InfoFrame parameters (public CTA-861 field names).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioParams {
    pub channels: u8, // 1..8
    pub coding: AudioCoding,
    pub sample_freq_code: u8, // SF2..SF0 public codes: 0=stream,3=48kHz...
    pub sample_size_code: u8, // SS1..SS0: 0=stream,1=16b,2=20b,3=24b
    pub channel_allocation: u8,
}

pub fn encode_audio(p: &AudioParams) -> Result<InfoPacket, InfoFrameError> {
    if p.channels == 0 || p.channels > 8 {
        return Err(InfoFrameError::BadPayload);
    }
    if p.sample_freq_code > 7 || p.sample_size_code > 3 {
        return Err(InfoFrameError::BadPayload);
    }
    let mut db = [0u8; 10];
    db[0] = (p.coding.code() << 4) | (p.channels - 1);
    db[1] = (p.sample_freq_code << 2) | p.sample_size_code;
    db[3] = p.channel_allocation;
    pack_infoframe(INFOFRAME_AUDIO, 1, &db)
}

/// HDMI Vendor-Specific InfoFrame: OUI + format + optional HDMI VIC.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VsifParams {
    pub hdmi_vic: u8, // 0 = no VIC byte (plain format field only)
}

pub fn encode_vsif(p: &VsifParams) -> Result<InfoPacket, InfoFrameError> {
    if p.hdmi_vic == 0 {
        let db = [HDMI_OUI[0], HDMI_OUI[1], HDMI_OUI[2], 0x00];
        pack_infoframe(INFOFRAME_VENDOR, 1, &db)
    } else {
        let db = [HDMI_OUI[0], HDMI_OUI[1], HDMI_OUI[2], 0x20, p.hdmi_vic];
        pack_infoframe(INFOFRAME_VENDOR, 1, &db)
    }
}

/// HDR Dynamic Range + Mastering InfoFrame (public CTA-861 field names).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DrmParams {
    pub eotf: u8,            // 0=SDR,1=HDR10/ST2084,2=HLG...
    pub metadata_type: u8,   // 0=static type 1
    pub primaries: [u16; 6], // R/G/B x/y in 0..50000
    pub white_point: [u16; 2],
    pub max_luminance: u16, // cd/m^2
    pub min_luminance: u16, // 0.0001 cd/m^2 units
}

/// HDR10-static CTA CV -> DRM parameter conversion failures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HdrWireError {
    /// The decoded sink HDR block is not HDR10-static (PQ + Static
    /// Metadata Type 1); SDR-only, HLG-only, and dynamic-metadata (v2)
    /// shapes fail closed here.
    NotHdr10Static,
    /// A color primary or white point lies outside the CTA xy range
    /// `0..=50000` (`encode_drm` revalidates the same bound).
    BadPrimaries,
    /// Luminance CVs are inconsistent or their conversion saturates the
    /// DRM/u16 representation; never wrap or truncate silently.
    LuminanceInconsistent,
}

fn push_u16_le(db: &mut [u8], off: usize, v: u16) -> bool {
    match db.get_mut(off..off + 2) {
        Some(slot) => {
            let b = v.to_le_bytes();
            slot[0] = b[0];
            slot[1] = b[1];
            true
        }
        None => false,
    }
}

pub fn encode_drm(p: &DrmParams) -> Result<InfoPacket, InfoFrameError> {
    let mut db = [0u8; 26];
    db[0] = p.eotf;
    db[1] = p.metadata_type;
    let mut i = 0;
    while i < 6 {
        let v = match p.primaries.get(i) {
            Some(&v) if v <= 50000 => v,
            _ => return Err(InfoFrameError::BadPayload),
        };
        if !push_u16_le(&mut db, 2 + i * 2, v) {
            return Err(InfoFrameError::BadPayload);
        }
        i += 1;
    }
    let w0 = match p.white_point.first() {
        Some(&v) if v <= 50000 => v,
        _ => return Err(InfoFrameError::BadPayload),
    };
    let w1 = match p.white_point.get(1) {
        Some(&v) if v <= 50000 => v,
        _ => return Err(InfoFrameError::BadPayload),
    };
    if !push_u16_le(&mut db, 14, w0) || !push_u16_le(&mut db, 16, w1) {
        return Err(InfoFrameError::BadPayload);
    }
    if !push_u16_le(&mut db, 18, p.max_luminance) || !push_u16_le(&mut db, 20, p.min_luminance) {
        return Err(InfoFrameError::BadPayload);
    }
    pack_infoframe(INFOFRAME_DRM, 1, &db)
}

/// Encode a DRM InfoFrame only for a sink that declares HDR support.
///
/// Honesty gate, checked before payload validation: an HDR-shaped
/// frame (`eotf != 0`; `0` is the SDR/traditional value) is rejected
/// with [`InfoFrameError::UnsupportedBySink`] when `sink` does not
/// declare static-metadata support, so HDR metadata is never silently
/// framed for a sink that cannot consume it. An `eotf == 0` frame is
/// not HDR-shaped and passes this gate (payload validation in
/// [`encode_drm`] still applies). When the sink declares support the
/// result is byte-identical to [`encode_drm`].
pub fn encode_drm_for_sink(
    p: &DrmParams,
    sink: SinkHdrSupport,
) -> Result<InfoPacket, InfoFrameError> {
    if p.eotf != 0 && !sink.hdr10_static {
        return Err(InfoFrameError::UnsupportedBySink);
    }
    encode_drm(p)
}

/// Convert CTA-861 HDR10-static luminance code values and caller/model
/// color primaries into DRM InfoFrame parameters.
///
/// Public CTA-861 formulas (documented in `hdr_static_model.rs`, `[A]`):
/// max and frame-average luminance are `50 * 2^(CV/32)` cd/m^2; minimum
/// luminance is `max * (CV/255)^2 / 100` cd/m^2. `DrmParams` stores max in
/// cd/m^2 and min in 0.0001 cd/m^2 units. Conversion is integer-only
/// (no float, kernel-safe); a code value of `None` maps to `0` ("not
/// indicated"), and the sink gate still decides applicability. WDK
/// `DXGK_COLORIMETRY` 1/10000-nit conversion is deliberately out of scope
/// (OQ pin owed); raw CVs stay in `HdrStaticInfo`.
pub fn drm_params_from_hdr10(
    info: &HdrStaticInfo,
    primaries: [u16; 6],
    white_point: [u16; 2],
) -> Result<DrmParams, HdrWireError> {
    if !info.supports_hdr10_static() || info.eotf_hlg {
        return Err(HdrWireError::NotHdr10Static);
    }
    if primaries.iter().any(|&v| v > 50_000) || white_point.iter().any(|&v| v > 50_000) {
        return Err(HdrWireError::BadPrimaries);
    }

    let max_info = info.desired_content_max_luminance;
    let frame_info = info.desired_content_max_frame_average_luminance;
    let min_info = info.desired_content_min_luminance;
    if max_info.is_none() && (frame_info.is_some() || min_info.is_some()) {
        return Err(HdrWireError::LuminanceInconsistent);
    }
    if let (Some(max_cv), Some(frame_cv)) = (max_info, frame_info) {
        if frame_cv > max_cv {
            return Err(HdrWireError::LuminanceInconsistent);
        }
    }

    let (max_luminance, min_luminance) = convert_hdr10_luminance(max_info, min_info)?;
    Ok(DrmParams {
        eotf: 1,          // HDR10 / SMPTE ST 2084 (DrmParams comment).
        metadata_type: 0, // static type 1
        primaries,
        white_point,
        max_luminance,
        min_luminance,
    })
}

/// Convert max and min CTA luminance CVs to DRM units, failing closed on
/// inconsistency or u16 saturation.
fn convert_hdr10_luminance(
    max_cv: Option<u8>,
    min_cv: Option<u8>,
) -> Result<(u16, u16), HdrWireError> {
    let max_cd_m2 = match max_cv {
        Some(cv) => cv_to_cd_m2(cv),
        None => 0,
    };
    let max_luminance = match u16::try_from(max_cd_m2) {
        Ok(v) => v,
        Err(_) => return Err(HdrWireError::LuminanceInconsistent),
    };
    let min_luminance = match min_cv {
        None => 0,
        Some(cv) => {
            if max_cv.is_none() {
                return Err(HdrWireError::LuminanceInconsistent);
            }
            // 0.0001 cd/m^2 units: max_cd * (cv/255)^2 / 100 * 10000
            // = max_cd * cv^2 * 100 / 65025. Floor division is
            // deterministic and exact for the golden CVs.
            let cv = u64::from(cv);
            let numerator = u64::from(max_cd_m2) * cv * cv * 100;
            let units = numerator / (255u64 * 255u64);
            match u16::try_from(units) {
                Ok(v) => v,
                Err(_) => return Err(HdrWireError::LuminanceInconsistent),
            }
        }
    };
    Ok((max_luminance, min_luminance))
}

/// CTA-861 max/frame-average luminance code value to cd/m^2:
/// `floor(50 * 2^(CV/32))`, integer-only and table-free.
fn cv_to_cd_m2(cv: u8) -> u32 {
    let whole = cv / 32;
    let frac = cv % 32;
    // 2^(frac/32) in Q16 via five integer square roots of 2^frac.
    // 2^frac * 2^16 fits u64 (frac <= 31), and each Q16 sqrt uses
    // (value << 16) <= 2^63, so no overflow and no float.
    let mut v = (1u64 << frac) << 16;
    let mut i = 0;
    while i < 5 {
        v = isqrt_u64(v << 16);
        i += 1;
    }
    let scaled = v * 50 * (1u64 << whole);
    (scaled >> 16) as u32
}

/// Fixed-iteration integer square root for `n < 2^64`.
fn isqrt_u64(n: u64) -> u64 {
    let mut lo = 0u64;
    let mut hi = 1u64 << 32;
    let mut i = 0;
    while i < 32 {
        let mid = (lo + hi) / 2;
        if mid * mid <= n {
            lo = mid;
        } else {
            hi = mid;
        }
        i += 1;
    }
    lo
}

/// One CTA-861 Short Audio Descriptor (public 3-byte SAD layout).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ShortAudioDesc {
    pub format_code: u8,  // public CTA-861 format codes (1 = LPCM)
    pub max_channels: u8, // 1..8
    pub freq_bitmap: u8,  // bit6=192k..bit0=32k
    pub detail: u8,       // LPCM: bit-depth flags; else format-dependent byte
}

impl ShortAudioDesc {
    pub const fn is_lpcm(self) -> bool {
        self.format_code == 1
    }
}

/// Parse SADs from a CTA audio data block (tag 1) payload slice.
pub fn parse_sads(payload: &[u8], out: &mut [ShortAudioDesc]) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i + 3 <= payload.len() {
        if n >= out.len() {
            break;
        }
        let b0 = match payload.get(i) {
            Some(&b) => b,
            None => break,
        };
        let b1 = match payload.get(i + 1) {
            Some(&b) => b,
            None => break,
        };
        let b2 = match payload.get(i + 2) {
            Some(&b) => b,
            None => break,
        };
        let sad = ShortAudioDesc {
            format_code: (b0 >> 3) & 0x0f,
            max_channels: (b0 & 0x07) + 1,
            freq_bitmap: b1 & 0x7f,
            detail: b2,
        };
        if sad.format_code != 0 && sad.max_channels >= 1 {
            if let Some(slot) = out.get_mut(n) {
                *slot = sad;
                n += 1;
            }
        }
        i += 3;
    }
    n
}

/// ELD inputs assembled from EDID + CTA descriptors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EldInputs {
    pub cea_edid_ver: u8,
    pub connector: EldConnector,
    pub support_hdcp: bool,
    pub support_ai: bool,
    pub speaker_bitmap24: u32, // CTA speaker-allocation payload (3 bytes)
    pub sad_count: usize,
}

impl EldInputs {
    /// KMD-side constructor (docs/CONTENT_PROTECTION_SPEC.md rule E1 /
    /// Step 4): hard-forces `support_hdcp = false` unconditionally until a
    /// real, gated OPM/HDCP link implementation exists. The ELD advertises
    /// sink audio capabilities only and must not assert link encryption this
    /// driver does not perform. Flipping the bit later requires both a real
    /// HDCP link path and a per-connector capability source (E4).
    pub const fn for_kmd(
        cea_edid_ver: u8,
        connector: EldConnector,
        support_ai: bool,
        speaker_bitmap24: u32,
        sad_count: usize,
    ) -> Self {
        Self {
            cea_edid_ver,
            connector,
            support_hdcp: false,
            support_ai,
            speaker_bitmap24,
            sad_count,
        }
    }
}

/// 96-byte ELD buffer with its used length (`baseline_eld_len`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EldBuffer {
    pub bytes: [u8; ELD_BUFFER_SIZE],
    pub len: usize,
}

/// Encode the ELD: 4-byte header + SADs (3 bytes each, up to 15) +
/// speaker/CEA/monitor fields + zero padding to a 4-byte length.
/// Exact HDA bit packing is UNVERIFIED; field order follows the RM header's
/// description (`ctrl0073dfp.h:295`) and the HDA ELD field names.
///
/// SAD honesty (docs/CONTENT_PROTECTION_SPEC.md E2): this is a pure encoder
/// of the caller's sink-declared CTA audio-block SADs only. It emits exactly
/// `inputs.sad_count` descriptors from `sads` and never synthesizes one; a
/// sink whose CTA block declares no audio yields `sad_count == 0` and an
/// empty SAD list. The `support_hdcp` input bit is clamped clear (E1).
pub fn encode_eld(
    inputs: &EldInputs,
    sads: &[ShortAudioDesc],
    monitor_name: &[u8],
    out: &mut EldBuffer,
) -> Result<usize, InfoFrameError> {
    if inputs.sad_count > ELD_MAX_SADS || sads.len() < inputs.sad_count {
        return Err(InfoFrameError::BadPayload);
    }
    let mut name_len = monitor_name.len();
    if name_len > ELD_MAX_NAME {
        name_len = ELD_MAX_NAME;
    }
    // Layout: [0]=version, [1]=baseline len (filled at end), [2]=CEA ver,
    // [3]=conn/support flags, [4]=sad count, [5..7]=speaker bitmap,
    // [8..24)=monitor name, SADs follow, zero-padded to 4 bytes.
    // Total must stay within the 96-byte RM buffer.
    let mut pos = 25usize;
    let mut i = 0;
    while i < inputs.sad_count {
        let sad = match sads.get(i) {
            Some(&s) => s,
            None => return Err(InfoFrameError::BadPayload),
        };
        let end = match pos.checked_add(3) {
            Some(e) => e,
            None => return Err(InfoFrameError::BadPayload),
        };
        if end > ELD_BUFFER_SIZE {
            return Err(InfoFrameError::BadPayload);
        }
        let ch = sad
            .max_channels
            .checked_sub(1)
            .ok_or(InfoFrameError::BadPayload)?;
        let b0 = ((sad.format_code & 0x0f) << 3) | (ch & 0x07);
        match out.bytes.get_mut(pos..end) {
            Some(slot) => {
                slot[0] = b0;
                slot[1] = sad.freq_bitmap;
                slot[2] = sad.detail;
            }
            None => return Err(InfoFrameError::BadPayload),
        }
        pos = end;
        i += 1;
    }
    // Round used length up to a 4-byte boundary (`baseline_eld_len`).
    let mut len = pos;
    while !len.is_multiple_of(4) {
        match out.bytes.get_mut(len) {
            Some(slot) => *slot = 0,
            None => return Err(InfoFrameError::BadPayload),
        }
        len += 1;
    }
    if !(4..=ELD_BUFFER_SIZE).contains(&len) {
        return Err(InfoFrameError::BadPayload);
    }
    match out.bytes.get_mut(0..25) {
        Some(h) => {
            h[0] = ELD_VERSION;
            h[1] = len as u8;
            h[2] = inputs.cea_edid_ver;
            // Content-protection rule E1 (docs/CONTENT_PROTECTION_SPEC.md):
            // this driver performs no HDCP link encryption, so the ELD
            // support_hdcp bit (header byte 3 bit 3) is forced clear at the
            // encode entry regardless of `inputs.support_hdcp` — an input
            // `true` can never reach the wire bytes. Flipping it later needs
            // both a real gated HDCP link path and a per-connector source (E4).
            h[3] = (match inputs.connector {
                EldConnector::Hdmi => 0u8,
                EldConnector::DisplayPort => 1u8,
            }) | (u8::from(inputs.support_ai) << 2);
            h[4] = inputs.sad_count as u8;
            h[5] = (inputs.speaker_bitmap24 & 0xff) as u8;
            h[6] = ((inputs.speaker_bitmap24 >> 8) & 0xff) as u8;
            // Speaker byte 3 lives with the monitor-name length below.
            h[7] = ((inputs.speaker_bitmap24 >> 16) & 0xff) as u8;
            h[8] = name_len as u8;
            let mut npos = 9usize;
            let mut k = 0;
            while k < ELD_MAX_NAME {
                let c = if k < name_len {
                    match monitor_name.get(k) {
                        Some(&c) if (0x20..=0x7e).contains(&c) => c,
                        _ => b' ',
                    }
                } else {
                    0
                };
                match h.get_mut(npos) {
                    Some(slot) => *slot = c,
                    None => return Err(InfoFrameError::BadPayload),
                }
                npos += 1;
                k += 1;
            }
        }
        None => return Err(InfoFrameError::BadPayload),
    }
    out.len = len;
    Ok(len)
}

/// Decode the SAD count + speaker bitmap + name length back (round-trip).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EldSummary {
    pub version: u8,
    pub len: u8,
    pub sad_count: u8,
    pub speaker_bitmap24: u32,
    pub name_len: u8,
}

pub fn decode_eld_summary(buf: &[u8]) -> Result<EldSummary, InfoFrameError> {
    if buf.len() < 25 {
        return Err(InfoFrameError::BadPayload);
    }
    let get = |off: usize| match buf.get(off) {
        Some(&b) => Ok(b),
        None => Err(InfoFrameError::BadPayload),
    };
    let version = get(0)?;
    let len = get(1)?;
    if len as usize > buf.len() || len < 4 {
        return Err(InfoFrameError::BadPayload);
    }
    let sad_count = get(4)?;
    if sad_count as usize > ELD_MAX_SADS {
        return Err(InfoFrameError::BadPayload);
    }
    let spk = get(5)? as u32 | ((get(6)? as u32) << 8) | ((get(7)? as u32) << 16);
    let name_len = get(8)?;
    if name_len as usize > ELD_MAX_NAME {
        return Err(InfoFrameError::BadPayload);
    }
    Ok(EldSummary {
        version,
        len,
        sad_count,
        speaker_bitmap24: spk,
        name_len,
    })
}

/// I2C-over-DP-AUX E-DDC sequencer: segment pointer `0x30`, DDC `0x50`,
/// 16-byte AUX bursts, bounded DEFER/NACK retries (public VESA DP + E-DDC
/// structure; retry bounds are policy, UNVERIFIED).
pub const AUX_I2C_ADDR_SEGMENT: u8 = 0x30;
pub const AUX_I2C_ADDR_EDDC: u8 = 0x50;
pub const AUX_BURST_LEN: usize = 16;
pub const AUX_CHUNKS_PER_BLOCK: usize = 8;
pub const MAX_DEFER_RETRIES: u8 = 5;

/// AUX transaction result injected by the KMD (no I/O here).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuxResult {
    Ack,
    Defer,
    Nack,
    Timeout,
}

/// Next AUX operation for the KMD to execute.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuxOp {
    WriteSegment { segment: u8 },
    ReadChunk { addr: u8, offset: u8, len: u8 },
}

/// Sequencer failure (bounded retries exhausted or NACK/timeout).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EddcError {
    DeferExhausted,
    Nacked,
    TimedOut,
    BlocksExhausted,
}

/// Segmented E-DDC read state. The KMD owns the byte buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EddcReader {
    pub blocks_wanted: u8,
    pub blocks_done: u8,
    pub chunk: u8,
    pub segment: u8,
    pub segment_set: bool,
    pub retries: u8,
    pub failed: bool,
}

impl EddcReader {
    pub const fn new(blocks_wanted: u8) -> Self {
        Self {
            blocks_wanted,
            blocks_done: 0,
            chunk: 0,
            segment: 0,
            segment_set: false,
            retries: 0,
            failed: false,
        }
    }

    pub const fn done(&self) -> bool {
        self.blocks_done >= self.blocks_wanted || self.blocks_wanted == 0
    }

    const fn want_segment(&self) -> u8 {
        self.blocks_done / 2
    }

    const fn chunk_offset(&self) -> u8 {
        (self.blocks_done % 2)
            .saturating_mul(128)
            .saturating_add(self.chunk.saturating_mul(16))
    }

    /// Next operation, or `None` when finished/failed.
    pub const fn next_op(&self) -> Option<AuxOp> {
        if self.failed || self.done() {
            return None;
        }
        if !self.segment_set || self.segment != self.want_segment() {
            return Some(AuxOp::WriteSegment {
                segment: self.want_segment(),
            });
        }
        Some(AuxOp::ReadChunk {
            addr: AUX_I2C_ADDR_EDDC,
            offset: self.chunk_offset(),
            len: AUX_BURST_LEN as u8,
        })
    }

    /// Feed back the KMD's transaction result. Pure state advance.
    pub fn submit(&mut self, op: AuxOp, result: AuxResult) -> Result<(), EddcError> {
        if self.failed || self.done() {
            return Err(EddcError::BlocksExhausted);
        }
        match (op, result) {
            (AuxOp::WriteSegment { segment }, AuxResult::Ack) => {
                self.segment = segment;
                self.segment_set = true;
                self.retries = 0;
                Ok(())
            }
            (AuxOp::ReadChunk { .. }, AuxResult::Ack) => {
                self.retries = 0;
                self.chunk += 1;
                if self.chunk as usize >= AUX_CHUNKS_PER_BLOCK {
                    self.chunk = 0;
                    self.blocks_done += 1;
                }
                Ok(())
            }
            (_, AuxResult::Defer) => {
                self.retries += 1;
                if self.retries > MAX_DEFER_RETRIES {
                    self.failed = true;
                    Err(EddcError::DeferExhausted)
                } else {
                    Ok(())
                }
            }
            (_, AuxResult::Nack) => {
                self.failed = true;
                Err(EddcError::Nacked)
            }
            (_, AuxResult::Timeout) => {
                self.failed = true;
                Err(EddcError::TimedOut)
            }
        }
    }
}

#[cfg(test)]
#[path = "hdmi_audio_model/tests.rs"]
mod tests;
