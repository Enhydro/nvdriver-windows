//! EDID 1.4 base + CTA-861 extension parser (GA104 monitor discovery).
//!
//! Pure `#![no_std]`, `#![forbid(unsafe_code)]`, no heap, no panics.
//! Every out-of-bounds or malformed input returns `Err(EdidError)` with the
//! byte offset — never panics, unwraps, or indexes without a bounds check.
//!
//! Layout citations (public structure descriptions, no spec text copied):
//! VESA E-EDID 1.4 base block sections: header/magic (0..8), vendor/product
//! (8..18), version/revision (18..20), basic display (20..25), color
//! characteristics (25..35), established timings (35..38), standard timings
//! (38..54), 18-byte descriptors (54..126), extension count (126), checksum
//! (127). CTA-861 extension sections: tag/revision/dtd-offset/flags
//! (0..4), data-block collection (4..dtd_offset), DTDs, checksum (127).
//! DTD 18-byte field order follows the VESA detailed-timing layout. Monitor
//! descriptor tags 0xFC (name), 0xFD (range limits), 0xFF (serial) follow the
//! VESA monitor-descriptor layout. DisplayID extension tag 0x70 is detected
//! and reported as unsupported.
//!
//! VRR range extraction (`[A]`, spec §6.2): CTA-861 data blocks have no
//! standalone "VRR extended tag" in the public CTA-861-G/H data-block
//! collection; the sink VRR range lives in the HDMI Forum VSDB
//! (CTA tag 3, OUI `D8 5D C4`, version 1). Body offsets (body starts
//! after the tag byte): `body[0..3]` OUI, `body[3]` version,
//! `body[8]` = VRR_Min (bits 0..5) + VRR_Max[9:8] (bits 6..7),
//! `body[9]` = VRR_Max[7:0], values in Hz. Cross-checked against the
//! open-source `linux-nouveau` `drivers/gpu/drm/drm_edid.c`
//! `drm_parse_hdmi_gaming_info` path (`db[9]`/`db[10]` with the CTA
//! header byte at `db[0]`) and `open-gpu-kernel-modules`
//! `src/common/modeset/timing/nvt_edidext_861.c` /
//! `nvtiming.h` `NVT_HDMI_FORUM_VSDB_PAYLOAD` (`VRR_min` 6 bits +
//! `VRR_max_high` 2 bits, `VRR_max_low` 8 bits). Spec §6.2 expected a
//! tag-7 extended-tag case; the measured public layout has none, so
//! extraction is in the tag-3 VSDB arm with the OPEN value recorded in
//! the commit/FRAME_PACING_WIRING.md. Range is converted to the
//! `mpo_model::VrrRange` milli-Hz representation and must pass
//! `VrrRange::validate()` (min > 0, max >= min, max <= 540_000 mHz);
//! absent/truncated/inverted/out-of-policy ranges yield `None` and
//! never fail EDID parsing.

use super::mpo_model::VrrRange;

pub const EDID_BLOCK_LEN: usize = 128;
pub const EDID_HEADER_MAGIC: [u8; 8] = [0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x00];
pub const CTA_TAG: u8 = 0x02;
pub const DISPLAYID_TAG: u8 = 0x70;
pub const MAX_STANDARD_TIMINGS: usize = 8;
pub const MAX_DESCRIPTORS: usize = 4;
pub const MAX_CTA_VICS: usize = 64;
pub const MAX_CTA_DTDS: usize = 6;

/// Parser failure with the offending byte offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EdidError {
    ShortBuffer {
        offset: usize,
    },
    BadHeader {
        offset: usize,
    },
    BadChecksum {
        block: usize,
    },
    BadVersion {
        offset: usize,
    },
    BadDescriptor {
        offset: usize,
    },
    BadCta {
        offset: usize,
    },
    BadDataBlock {
        offset: usize,
    },
    UnsupportedDisplayId {
        offset: usize,
    },
    /// Validated block count does not fit the `u8` descriptor-query slice
    /// API (`1 + extension_count > u8::MAX`, e.g. a spec-maximal
    /// 255-extension EDID has 256 blocks). Fail closed, never wrap.
    TooManyBlocks {
        blocks: usize,
    },
}

/// Manufacturer / product identity (bytes 8..18).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EdidVendor {
    pub manuf_chars: [u8; 3],
    pub product_code: u16,
    pub serial: u32,
    pub week: u8,
    pub year: u16,
}

/// Basic display parameters (bytes 20..25).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BasicDisplay {
    pub digital: bool,
    pub bit_depth: u8,
    pub video_interface: u8,
    pub width_cm: u8,
    pub height_cm: u8,
    pub gamma_x100: u16,
    pub features: u8,
}

/// One standard timing (or unused slot).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StandardTiming {
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
}

/// Full detailed timing from an 18-byte DTD.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DetailedTiming {
    pub pixel_clock_khz: u32,
    pub hactive: u32,
    pub hblank: u32,
    pub hsync_offset: u32,
    pub hsync_width: u32,
    pub hsync_positive: bool,
    pub vactive: u32,
    pub vblank: u32,
    pub vsync_offset: u32,
    pub vsync_width: u32,
    pub vsync_positive: bool,
    pub interlaced: bool,
    pub hsize_mm: u32,
    pub vsize_mm: u32,
}

/// Monitor range limits descriptor (tag 0xFD).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RangeLimits {
    pub min_v_hz: u8,
    pub max_v_hz: u8,
    pub min_h_khz: u8,
    pub max_h_khz: u8,
    pub max_pclk_mhz: u8,
}

/// One 18-byte descriptor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Descriptor {
    Detailed(DetailedTiming),
    MonitorName([u8; 13]),
    MonitorSerial([u8; 13]),
    RangeLimits(RangeLimits),
    Reserved,
}

/// Parsed 128-byte base block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BaseBlock {
    pub vendor: EdidVendor,
    pub version: u8,
    pub revision: u8,
    pub basic: BasicDisplay,
    pub established: [u8; 3],
    pub standard: [Option<StandardTiming>; MAX_STANDARD_TIMINGS],
    pub descriptors: [Descriptor; MAX_DESCRIPTORS],
    pub extension_count: u8,
}

/// Parsed CTA-861 extension (subset needed for mode list).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CtaBlock {
    pub revision: u8,
    pub vics: [u8; MAX_CTA_VICS],
    pub vic_count: usize,
    pub native_vic_mask: [u64; 4],
    pub hdmi_vsdb: bool,
    pub hdmi_forum_vsdb: bool,
    pub ycbcr420_cap: u32,
    pub colorimetry: u32,
    pub hdr_static: u32,
    /// Validated sink VRR range from an HDMI Forum VSDB, if present.
    pub vrr_range: Option<VrrRange>,
    pub dtds: [Option<DetailedTiming>; MAX_CTA_DTDS],
    pub dtd_count: usize,
}

fn byte_at(buf: &[u8], off: usize) -> Result<u8, EdidError> {
    match buf.get(off) {
        Some(&b) => Ok(b),
        None => Err(EdidError::ShortBuffer { offset: off }),
    }
}

fn u16le_at(buf: &[u8], off: usize) -> Result<u16, EdidError> {
    let lo = byte_at(buf, off)? as u16;
    let hi = byte_at(buf, off + 1)? as u16;
    Ok(lo | (hi << 8))
}

fn checksum_ok(block: &[u8]) -> bool {
    if block.len() < EDID_BLOCK_LEN {
        return false;
    }
    let mut sum: u32 = 0;
    let mut i = 0;
    while i < EDID_BLOCK_LEN {
        match block.get(i) {
            Some(&b) => sum = sum.wrapping_add(b as u32),
            None => return false,
        }
        i += 1;
    }
    (sum & 0xff) == 0
}

fn decode_manuf(raw: u16) -> [u8; 3] {
    let c0 = ((raw >> 10) & 0x1f) as u8;
    let c1 = ((raw >> 5) & 0x1f) as u8;
    let c2 = (raw & 0x1f) as u8;
    let cvt = |c: u8| {
        if (1..=26).contains(&c) {
            b'A' + (c - 1)
        } else {
            b'?'
        }
    };
    [cvt(c0), cvt(c1), cvt(c2)]
}

/// Parse bytes 8..25 (vendor + version + basic display).
fn parse_vendor_basic(buf: &[u8]) -> Result<(EdidVendor, u8, u8, BasicDisplay), EdidError> {
    if buf.len() < 25 {
        return Err(EdidError::ShortBuffer { offset: buf.len() });
    }
    // Magic check first.
    for (i, &want) in EDID_HEADER_MAGIC.iter().enumerate() {
        let b = byte_at(buf, i)?;
        if b != want {
            return Err(EdidError::BadHeader { offset: i });
        }
    }
    let manuf_raw = ((byte_at(buf, 8)? as u16) << 8) | (byte_at(buf, 9)? as u16);
    let product = u16le_at(buf, 10)?;
    let serial = (byte_at(buf, 12)? as u32)
        | ((byte_at(buf, 13)? as u32) << 8)
        | ((byte_at(buf, 14)? as u32) << 16)
        | ((byte_at(buf, 15)? as u32) << 24);
    let week = byte_at(buf, 16)?;
    let year = 1990u16 + byte_at(buf, 17)? as u16;
    let version = byte_at(buf, 18)?;
    let revision = byte_at(buf, 19)?;
    if version != 1 {
        return Err(EdidError::BadVersion { offset: 18 });
    }
    let input = byte_at(buf, 20)?;
    let digital = (input & 0x80) != 0;
    let bit_depth = if digital { (input >> 4) & 0x07 } else { 0 };
    let video_interface = if digital { input & 0x0f } else { 0 };
    let w = byte_at(buf, 21)?;
    let h = byte_at(buf, 22)?;
    let gamma = byte_at(buf, 23)?;
    let gamma_x100 = if gamma == 0xff {
        0
    } else {
        100 + (gamma as u16) * 100 / 128
    };
    let features = byte_at(buf, 24)?;
    Ok((
        EdidVendor {
            manuf_chars: decode_manuf(manuf_raw),
            product_code: product,
            serial,
            week,
            year,
        },
        version,
        revision,
        BasicDisplay {
            digital,
            bit_depth,
            video_interface,
            width_cm: w,
            height_cm: h,
            gamma_x100,
            features,
        },
    ))
}

/// Decode one 2-byte standard timing; `None` = unused slot.
fn decode_standard_timing(b0: u8, b1: u8) -> Option<StandardTiming> {
    if (b0 == 0x01 && b1 == 0x01) || (b0 == 0x00 && b1 == 0x00) {
        return None;
    }
    let width = (b0 as u32 + 31) * 8;
    let aspect = (b1 >> 6) & 0x03;
    let height = match aspect {
        0 => (width * 10) / 16,
        1 => (width * 3) / 4,
        2 => (width * 4) / 5,
        _ => (width * 9) / 16,
    };
    let hz = ((b1 & 0x3f) as u32) + 60;
    if width == 0 || height == 0 || hz == 0 {
        return None;
    }
    Some(StandardTiming {
        width,
        height,
        refresh_hz: hz,
    })
}

/// Decode an 18-byte DTD at `off`. Returns `Err` on short buffer.
fn decode_dtd(buf: &[u8], off: usize) -> Result<DetailedTiming, EdidError> {
    let end = match off.checked_add(18) {
        Some(e) => e,
        None => return Err(EdidError::ShortBuffer { offset: off }),
    };
    if buf.len() < end {
        return Err(EdidError::ShortBuffer { offset: buf.len() });
    }
    let pclk_raw = u16le_at(buf, off)?;
    if pclk_raw == 0 {
        return Err(EdidError::BadDescriptor { offset: off });
    }
    let hactive_lo = byte_at(buf, off + 2)? as u32;
    let hblank_lo = byte_at(buf, off + 3)? as u32;
    let hb = byte_at(buf, off + 4)? as u32;
    let hactive = hactive_lo | ((hb >> 4) & 0x0f) << 8;
    let hblank = hblank_lo | ((hb & 0x0f) << 8);
    let vactive_lo = byte_at(buf, off + 5)? as u32;
    let vblank_lo = byte_at(buf, off + 6)? as u32;
    let vb = byte_at(buf, off + 7)? as u32;
    let vactive = vactive_lo | ((vb >> 4) & 0x0f) << 8;
    let vblank = vblank_lo | ((vb & 0x0f) << 8);
    let hso = byte_at(buf, off + 8)? as u32;
    let hsw = byte_at(buf, off + 9)? as u32;
    let vs = byte_at(buf, off + 10)? as u32;
    let sync = byte_at(buf, off + 11)? as u32;
    let hsync_offset = hso | ((sync >> 6) & 0x03) << 8;
    let hsync_width = hsw | ((sync >> 4) & 0x03) << 8;
    let vsync_offset = ((vs >> 4) & 0x0f) | ((sync >> 2) & 0x03) << 4;
    let vsync_width = (vs & 0x0f) | ((sync & 0x03) << 4);
    let hsize_lo = byte_at(buf, off + 12)? as u32;
    let vsize_lo = byte_at(buf, off + 13)? as u32;
    let sv = byte_at(buf, off + 14)? as u32;
    let hsize_mm = hsize_lo | ((sv >> 4) & 0x0f) << 8;
    let vsize_mm = vsize_lo | ((sv & 0x0f) << 8);
    let flags = byte_at(buf, off + 17)?;
    Ok(DetailedTiming {
        pixel_clock_khz: (pclk_raw as u32) * 10,
        hactive,
        hblank,
        hsync_offset,
        hsync_width,
        hsync_positive: (flags & 0x02) != 0,
        vactive,
        vblank,
        vsync_offset,
        vsync_width,
        vsync_positive: (flags & 0x04) != 0,
        // VESA E-EDID DTD byte 17 bit 7: 1 = interlaced, 0 = progressive.
        interlaced: (flags & 0x80) != 0,
        hsize_mm,
        vsize_mm,
    })
}

fn copy_text13(buf: &[u8], off: usize) -> Result<[u8; 13], EdidError> {
    let mut out = [0u8; 13];
    for (i, slot) in out.iter_mut().enumerate() {
        let src = match off.checked_add(i) {
            Some(o) => o,
            None => return Err(EdidError::ShortBuffer { offset: off }),
        };
        *slot = byte_at(buf, src)?;
    }
    Ok(out)
}

/// Parse one 18-byte descriptor at `off`.
fn parse_descriptor(buf: &[u8], off: usize) -> Result<Descriptor, EdidError> {
    let end = match off.checked_add(18) {
        Some(e) => e,
        None => return Err(EdidError::ShortBuffer { offset: off }),
    };
    if buf.len() < end {
        return Err(EdidError::ShortBuffer { offset: buf.len() });
    }
    // DTD when pixel clock nonzero.
    let pclk = u16le_at(buf, off)?;
    if pclk != 0 {
        let dtd = decode_dtd(buf, off)?;
        return Ok(Descriptor::Detailed(dtd));
    }
    // Monitor descriptor: bytes 0..2 must be zero, byte 4 zero, tag at byte 3.
    if byte_at(buf, off + 2)? != 0 || byte_at(buf, off + 4)? != 0 {
        return Ok(Descriptor::Reserved);
    }
    let tag = byte_at(buf, off + 3)?;
    match tag {
        0xfc => Ok(Descriptor::MonitorName(copy_text13(buf, off + 5)?)),
        0xff => Ok(Descriptor::MonitorSerial(copy_text13(buf, off + 5)?)),
        0xfd => {
            let min_v = byte_at(buf, off + 5)?;
            let max_v = byte_at(buf, off + 6)?;
            let min_h = byte_at(buf, off + 7)?;
            let max_h = byte_at(buf, off + 8)?;
            let max_pclk = byte_at(buf, off + 9)?;
            Ok(Descriptor::RangeLimits(RangeLimits {
                min_v_hz: min_v,
                max_v_hz: max_v,
                min_h_khz: min_h,
                max_h_khz: max_h,
                max_pclk_mhz: max_pclk,
            }))
        }
        _ => Ok(Descriptor::Reserved),
    }
}

/// Parse a 128-byte base block. Validates magic + checksum.
#[inline(never)] // PE stack gate: keep base-block decode frame separate
pub fn parse_base_block(buf: &[u8]) -> Result<BaseBlock, EdidError> {
    if buf.len() < EDID_BLOCK_LEN {
        return Err(EdidError::ShortBuffer { offset: buf.len() });
    }
    if !checksum_ok(buf) {
        return Err(EdidError::BadChecksum { block: 0 });
    }
    let (vendor, version, revision, basic) = parse_vendor_basic(buf)?;
    let established = [byte_at(buf, 35)?, byte_at(buf, 36)?, byte_at(buf, 37)?];
    let mut standard: [Option<StandardTiming>; MAX_STANDARD_TIMINGS] = [None; MAX_STANDARD_TIMINGS];
    for (i, slot) in standard.iter_mut().enumerate() {
        let off = 38 + i * 2;
        let b0 = byte_at(buf, off)?;
        let b1 = byte_at(buf, off + 1)?;
        *slot = decode_standard_timing(b0, b1);
    }
    let mut descriptors: [Descriptor; MAX_DESCRIPTORS] = [Descriptor::Reserved; MAX_DESCRIPTORS];
    for (d, slot) in descriptors.iter_mut().enumerate() {
        *slot = parse_descriptor(buf, 54 + d * 18)?;
    }
    let ext_count = byte_at(buf, 126)?;
    Ok(BaseBlock {
        vendor,
        version,
        revision,
        basic,
        established,
        standard,
        descriptors,
        extension_count: ext_count,
    })
}

/// First DTD in the base block, if any.
pub fn preferred_dtd(base: &BaseBlock) -> Option<DetailedTiming> {
    base.descriptors.iter().find_map(|d| match d {
        Descriptor::Detailed(d) => Some(*d),
        _ => None,
    })
}

/// Monitor name (first 0xFC descriptor), trimmed of trailing spaces/newlines.
pub fn monitor_name(base: &BaseBlock) -> Option<[u8; 13]> {
    base.descriptors.iter().find_map(|d| match d {
        Descriptor::MonitorName(n) => Some(*n),
        _ => None,
    })
}

/// Mark a VIC as native in the 256-bit mask.
fn mark_native(mask: &mut [u64; 4], vic: u8) {
    let bit = vic as u32;
    if bit == 0 || bit > 255 {
        return;
    }
    // `bit` is 1..=255 here, so the word index is 0..=3 and the shift is < 64.
    let shift = bit % 64;
    if let Some(word) = mask.get_mut((bit / 64) as usize) {
        *word |= 1u64 << shift;
    }
}

/// Extract the HDMI Forum VSDB VRR range (body bytes 8/9, version 1).
/// Returns `None` for a short block, non-version-1 VSDB, zero/inverted
/// range, or any range failing `VrrRange::validate()`.
fn hdmi_forum_vrr_range(buf: &[u8], body_off: usize, body_len: usize) -> Option<VrrRange> {
    if body_len < 10 {
        return None;
    }
    let version = *buf.get(body_off + 3)?;
    if version != 1 {
        return None;
    }
    let b8 = *buf.get(body_off + 8)?;
    let b9 = *buf.get(body_off + 9)?;
    let min_hz = u16::from(b8 & 0x3f);
    let max_hz = ((u16::from(b8 & 0xc0)) << 2) | u16::from(b9);
    let range = VrrRange {
        min_refresh_millihz: u32::from(min_hz) * 1000,
        max_refresh_millihz: u32::from(max_hz) * 1000,
    };
    range.validate().ok()
}

/// Public VRR-range extractor over a parsed CTA block. Re-validates the
/// stored range fail-closed, so a `Some` result always passes
/// `VrrRange::validate()`.
pub fn cta_vrr_range(cta: &CtaBlock) -> Option<VrrRange> {
    cta.vrr_range.and_then(|range| range.validate().ok())
}

/// Parse one CTA data block body. Updates `cta` in place.
fn parse_cta_data_block(
    cta: &mut CtaBlock,
    buf: &[u8],
    body_off: usize,
    body_len: usize,
    tag: u8,
    ext_tag: Option<u8>,
) -> Result<(), EdidError> {
    match tag {
        2 => {
            // Video Data Block: VIC list, bit7 of each byte = native.
            let mut i = 0;
            while i < body_len {
                let off = match body_off.checked_add(i) {
                    Some(o) => o,
                    None => return Err(EdidError::BadDataBlock { offset: body_off }),
                };
                let b = byte_at(buf, off)?;
                let vic = b & 0x7f;
                // A full VIC list silently drops further VICs (bounded array).
                if vic != 0 {
                    if let Some(slot) = cta.vics.get_mut(cta.vic_count) {
                        *slot = vic;
                        cta.vic_count += 1;
                        if (b & 0x80) != 0 {
                            mark_native(&mut cta.native_vic_mask, vic);
                        }
                    }
                }
                i += 1;
            }
            Ok(())
        }
        3 => {
            // Vendor Specific Data Block: OUI at body[0..3].
            if body_len < 3 {
                return Err(EdidError::BadDataBlock { offset: body_off });
            }
            let o0 = byte_at(buf, body_off)?;
            let o1 = byte_at(buf, body_off + 1)?;
            let o2 = byte_at(buf, body_off + 2)?;
            if o0 == 0x03 && o1 == 0x0c && o2 == 0x00 {
                cta.hdmi_vsdb = true;
            }
            if o0 == 0xd8 && o1 == 0x5d && o2 == 0xc4 {
                cta.hdmi_forum_vsdb = true;
                // VRR_Min/VRR_Max live at body[8]/body[9] of the
                // HDMI Forum VSDB version 1 (see module header).
                if let Some(range) = hdmi_forum_vrr_range(buf, body_off, body_len) {
                    cta.vrr_range = Some(range);
                }
            }
            Ok(())
        }
        7 => {
            match ext_tag {
                Some(4) => {
                    cta.colorimetry = (body_len as u32) & 0xffff;
                    Ok(())
                }
                Some(6) => {
                    cta.hdr_static = (body_len as u32) & 0xffff;
                    Ok(())
                }
                Some(8) => {
                    // YCbCr420 Video Data Block: payload is VIC list.
                    let mut i = 0;
                    while i < body_len {
                        let off = match body_off.checked_add(i) {
                            Some(o) => o,
                            None => return Err(EdidError::BadDataBlock { offset: body_off }),
                        };
                        let _ = byte_at(buf, off)?;
                        i += 1;
                    }
                    Ok(())
                }
                Some(14) => {
                    cta.ycbcr420_cap = (body_len as u32) & 0xffff;
                    Ok(())
                }
                _ => Ok(()),
            }
        }
        _ => Ok(()),
    }
}

/// Parse a 128-byte CTA-861 extension block (tag 0x02).
pub fn parse_cta_block(buf: &[u8]) -> Result<CtaBlock, EdidError> {
    if buf.len() < EDID_BLOCK_LEN {
        return Err(EdidError::ShortBuffer { offset: buf.len() });
    }
    if byte_at(buf, 0)? != CTA_TAG {
        return Err(EdidError::BadCta { offset: 0 });
    }
    if !checksum_ok(buf) {
        return Err(EdidError::BadChecksum { block: 1 });
    }
    let revision = byte_at(buf, 1)?;
    let dtd_off = byte_at(buf, 2)? as usize;
    if dtd_off < 4 {
        return Err(EdidError::BadCta { offset: 2 });
    }
    if dtd_off > 127 {
        return Err(EdidError::BadCta { offset: 2 });
    }
    let mut cta = CtaBlock {
        revision,
        vics: [0u8; MAX_CTA_VICS],
        vic_count: 0,
        native_vic_mask: [0u64; 4],
        hdmi_vsdb: false,
        hdmi_forum_vsdb: false,
        ycbcr420_cap: 0,
        colorimetry: 0,
        hdr_static: 0,
        vrr_range: None,
        dtds: [None; MAX_CTA_DTDS],
        dtd_count: 0,
    };
    // Data-block collection at 4..dtd_off.
    let mut off = 4usize;
    while off < dtd_off {
        let header = byte_at(buf, off)?;
        let tag = (header >> 5) & 0x07;
        let len = (header & 0x1f) as usize;
        let body_off = match off.checked_add(1) {
            Some(o) => o,
            None => return Err(EdidError::BadDataBlock { offset: off }),
        };
        let body_end = match body_off.checked_add(len) {
            Some(e) => e,
            None => return Err(EdidError::BadDataBlock { offset: off }),
        };
        if body_end > dtd_off {
            return Err(EdidError::BadDataBlock { offset: off });
        }
        let mut ext_tag: Option<u8> = None;
        let mut payload_off = body_off;
        let mut payload_len = len;
        if tag == 7 {
            if len < 1 {
                return Err(EdidError::BadDataBlock { offset: off });
            }
            ext_tag = Some(byte_at(buf, body_off)?);
            payload_off = match body_off.checked_add(1) {
                Some(o) => o,
                None => return Err(EdidError::BadDataBlock { offset: off }),
            };
            payload_len = match len.checked_sub(1) {
                Some(l) => l,
                None => return Err(EdidError::BadDataBlock { offset: off }),
            };
        }
        parse_cta_data_block(&mut cta, buf, payload_off, payload_len, tag, ext_tag)?;
        off = match body_end.checked_add(0) {
            Some(_) => body_end,
            None => return Err(EdidError::BadDataBlock { offset: off }),
        };
        // Advance past header byte already accounted: off already at body_end.
        // Loop continues; guard against infinite loop on zero-length header.
        if body_end == off && len == 0 && tag != 0 {
            // Zero-length non-padding block: still advance by header only,
            // which body_end already includes (off+1). No-op here.
        }
    }
    // DTDs from dtd_off to 126 inclusive, 18 bytes each.
    let mut dtd_off_iter = dtd_off;
    while dtd_off_iter + 18 <= 127 && cta.dtd_count < MAX_CTA_DTDS {
        // Stop on padding (18 zero bytes).
        let mut all_zero = true;
        let mut k = 0;
        while k < 18 {
            let o = match dtd_off_iter.checked_add(k) {
                Some(o) => o,
                None => break,
            };
            match buf.get(o) {
                Some(&b) => {
                    if b != 0 {
                        all_zero = false;
                        break;
                    }
                }
                None => {
                    all_zero = false;
                    break;
                }
            }
            k += 1;
        }
        if all_zero {
            break;
        }
        match decode_dtd(buf, dtd_off_iter) {
            Ok(d) => {
                if let Some(slot) = cta.dtds.get_mut(cta.dtd_count) {
                    *slot = Some(d);
                    cta.dtd_count += 1;
                }
            }
            Err(_) => break,
        }
        dtd_off_iter = match dtd_off_iter.checked_add(18) {
            Some(n) => n,
            None => break,
        };
    }
    Ok(cta)
}

/// Extension dispatch for block N (N>=1): CTA parsed, DisplayID detected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum Extension {
    Cta(CtaBlock),
    DisplayIdUnsupported { version: u8 },
    Unknown { tag: u8 },
}

/// Parse extension block at `buf` (exactly 128 bytes slice).
pub fn parse_extension(buf: &[u8], block_index: usize) -> Result<Extension, EdidError> {
    if buf.len() < EDID_BLOCK_LEN {
        return Err(EdidError::ShortBuffer { offset: buf.len() });
    }
    let tag = byte_at(buf, 0)?;
    if tag == CTA_TAG {
        Ok(Extension::Cta(parse_cta_block(buf)?))
    } else if tag == DISPLAYID_TAG {
        if !checksum_ok(buf) {
            return Err(EdidError::BadChecksum { block: block_index });
        }
        let version = byte_at(buf, 1)?;
        Ok(Extension::DisplayIdUnsupported { version })
    } else {
        // Unknown extension: validate checksum so overlong/garbage is still
        // caught, then report tag for the caller to skip.
        if !checksum_ok(buf) {
            return Err(EdidError::BadChecksum { block: block_index });
        }
        Ok(Extension::Unknown { tag })
    }
}

/// Whole-EDID validator: base + `ext_bytes` (multiple of 128).
/// Returns `(base, ext_count_validated)`. Checks every block checksum and
/// that the base extension count matches the supplied blocks.
#[inline(never)] // PE stack gate: keep EDID validation frame separate from callers
pub fn validate_edid(buf: &[u8]) -> Result<(BaseBlock, usize), EdidError> {
    let base = parse_base_block(buf)?;
    let want = base.extension_count as usize;
    let have = match buf.len().checked_sub(EDID_BLOCK_LEN) {
        Some(r) => r / EDID_BLOCK_LEN,
        None => 0,
    };
    if have < want {
        return Err(EdidError::ShortBuffer { offset: buf.len() });
    }
    let mut i = 0;
    while i < want {
        let off = match EDID_BLOCK_LEN.checked_add(i * EDID_BLOCK_LEN) {
            Some(o) => o,
            None => return Err(EdidError::ShortBuffer { offset: i }),
        };
        let end = match off.checked_add(EDID_BLOCK_LEN) {
            Some(e) => e,
            None => return Err(EdidError::ShortBuffer { offset: off }),
        };
        if buf.len() < end {
            return Err(EdidError::ShortBuffer { offset: buf.len() });
        }
        let block = match buf.get(off..end) {
            Some(b) => b,
            None => return Err(EdidError::ShortBuffer { offset: off }),
        };
        // Validate by dispatch; DisplayID counts as validated-but-unsupported.
        let _ = parse_extension(block, i + 1)?;
        i += 1;
    }
    Ok((base, want))
}

/// Total validated EDID extent in bytes: `128 × (1 + ext_count)`
/// after whole-buffer validation (`validate_edid`). Fail-closed on
/// any bad checksum, missing extension block, or short buffer —
/// no partial extent is ever returned. Extra trailing bytes past
/// the validated extent are ignored by the extent (the caller
/// slices to this length). The enabling descriptor seat converts
/// extent to a block count for `child_model::query_descriptor`;
/// a count above the u8 slice API parameter must be refused
/// there, never wrapped (see EDID_DESCRIPTOR_MODELIST_DESIGN.md).
pub fn validated_extent(buf: &[u8]) -> Result<usize, EdidError> {
    let (_base, want) = validate_edid(buf)?;
    match 1usize.checked_add(want) {
        Some(blocks) => Ok(EDID_BLOCK_LEN * blocks),
        None => Err(EdidError::ShortBuffer { offset: buf.len() }),
    }
}

/// Validated block count (`1 + extension_count`) for the `u8`
/// `child_model::query_descriptor` `validated_blocks` parameter.
///
/// Runs whole-buffer validation first and propagates any error unchanged
/// (fail-closed: no partial extent). A count above `u8::MAX` (a
/// spec-maximal 255-extension EDID needs 256 blocks) is refused with
/// [`EdidError::TooManyBlocks`] rather than wrapped or saturated, per
/// `docs/EDID_DESCRIPTOR_MODELIST_DESIGN.md` §3.
pub fn validated_blocks_for_extent(buf: &[u8]) -> Result<u8, EdidError> {
    let (_base, want) = validate_edid(buf)?;
    match want.checked_add(1) {
        Some(blocks) if blocks <= u8::MAX as usize => Ok(blocks as u8),
        _ => Err(EdidError::TooManyBlocks {
            blocks: want.saturating_add(1),
        }),
    }
}

/// Validates a whole EDID buffer and copies exactly its validated extent
/// into the zero-filled destination window `dst`.
///
/// Returns the validated block count (`1..=u8::MAX`). Fail-closed: any
/// validation error propagates unchanged; a valid EDID whose validated
/// extent does not fit `dst` is refused with [`EdidError::TooManyBlocks`]
/// (never truncated or wrapped). The caller's destination is zeroed before
/// copying, so a failed call never leaves unvalidated bytes behind. Used by
/// the GSP cache widening (single-block byte-identical) and kernel retention.
pub fn copy_validated_edid(src: &[u8], dst: &mut [u8]) -> Result<u8, EdidError> {
    dst.fill(0);
    let blocks = validated_blocks_for_extent(src)?;
    let extent = validated_extent(src)?;
    let expected = usize::from(blocks) * EDID_BLOCK_LEN;
    if blocks == 0 || expected != extent || extent > dst.len() {
        return Err(EdidError::TooManyBlocks {
            blocks: usize::from(blocks),
        });
    }
    let copy = src
        .get(..extent)
        .ok_or(EdidError::ShortBuffer { offset: extent })?;
    let out = dst
        .get_mut(..extent)
        .ok_or(EdidError::ShortBuffer { offset: extent })?;
    for (d, s) in out.iter_mut().zip(copy.iter()) {
        *d = *s;
    }
    Ok(blocks)
}

/// Established-timings bit -> (width, height, hz). VESA EDID 1.4 s3.9.
/// Bit index 0..23 covering bytes 35,36,37 in order (bit7..bit0 each).
pub const fn established_mode(bit: u8) -> Option<(u32, u32, u32)> {
    match bit {
        0 => Some((720, 400, 70)),
        1 => Some((720, 400, 88)),
        2 => Some((640, 480, 60)),
        3 => Some((640, 480, 67)),
        4 => Some((640, 480, 72)),
        5 => Some((640, 480, 75)),
        6 => Some((800, 600, 56)),
        7 => Some((800, 600, 60)),
        8 => Some((800, 600, 72)),
        9 => Some((800, 600, 75)),
        10 => Some((832, 624, 75)),
        11 => Some((1024, 768, 87)),
        12 => Some((1024, 768, 60)),
        13 => Some((1024, 768, 70)),
        14 => Some((1024, 768, 75)),
        15 => Some((1280, 1024, 75)),
        16 => Some((1152, 870, 75)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fix_checksum(block: &mut [u8]) {
        let mut sum: u32 = 0;
        let mut i = 0;
        while i < 127 {
            sum = sum.wrapping_add(block[i] as u32);
            i += 1;
        }
        block[127] = (256 - (sum & 0xff)) as u8;
    }

    fn write_dtd_1080p60(buf: &mut [u8], off: usize) {
        // [A] Hand-built from the VESA DTD layout: 148.50 MHz, 1920x1080.
        let pclk: u16 = 14850;
        buf[off] = (pclk & 0xff) as u8;
        buf[off + 1] = (pclk >> 8) as u8;
        buf[off + 2] = 0x80; // hactive lo (1920)
        buf[off + 3] = 0x18; // hblank lo (280)
        buf[off + 4] = 0x71; // hi nibbles 7/1
        buf[off + 5] = 0x38; // vactive lo (1080)
        buf[off + 6] = 0x2d; // vblank lo (45)
        buf[off + 7] = 0x40; // hi nibbles 4/0
        buf[off + 8] = 0x58; // hsync off 88
        buf[off + 9] = 0x2c; // hsync w 44
        buf[off + 10] = 0x45; // vsync 4/5
        buf[off + 11] = 0x00;
        buf[off + 12] = 0x0f; // hsize lo
        buf[off + 13] = 0x28; // vsize lo
        buf[off + 14] = 0x00;
        buf[off + 15] = 0x00;
        buf[off + 16] = 0x00;
        buf[off + 17] = 0x06; // bit7=0 progressive, +hsync, +vsync (VESA E-EDID DTD byte 17)
    }

    fn base_1080p60() -> [u8; 128] {
        // [A] Hand-built 1080p60 base block from the EDID 1.4 layout.
        let mut b = [0u8; 128];
        b[0..8].copy_from_slice(&EDID_HEADER_MAGIC);
        b[8] = 0x04;
        b[9] = 0x43; // manuf "ABC"
        b[10] = 0x01;
        b[11] = 0x00;
        b[16] = 1;
        b[17] = 30; // 2020
        b[18] = 1;
        b[19] = 4;
        b[20] = 0xa5; // digital DP
        b[21] = 60;
        b[22] = 34;
        b[23] = 120; // gamma 2.2
        b[24] = 0x06;
        b[35] = 0x21; // established: 640x480@60 + 1024x768@60
        b[38] = 0xd1; // standard 1920x1080@60 (16:9)
        b[39] = 0xc0;
        write_dtd_1080p60(&mut b, 54);
        // Monitor name "TEST-1080P" at descriptor 1.
        b[72] = 0;
        b[73] = 0;
        b[74] = 0;
        b[75] = 0xfc;
        b[76] = 0;
        let name = b"TEST-1080P   ";
        let mut i = 0;
        while i < 13 {
            b[77 + i] = name[i];
            i += 1;
        }
        b[126] = 0;
        fix_checksum(&mut b);
        b
    }

    fn cta_with_vic97() -> [u8; 128] {
        // [A] Hand-built CTA-861 block: VDB with native VIC 97 (4K60).
        let mut b = [0u8; 128];
        b[0] = CTA_TAG;
        b[1] = 3;
        b[2] = 6; // dtd_offset: header(4) + VDB(2)
        b[3] = 0x00;
        b[4] = 0x41; // video tag, len 1
        b[5] = 0x80 | 97;
        fix_checksum(&mut b);
        b
    }

    #[test]
    fn base_1080p60_parses() {
        let b = base_1080p60();
        let base = parse_base_block(&b).unwrap();
        assert_eq!(base.version, 1);
        assert!(base.basic.digital);
        let pref = preferred_dtd(&base).unwrap();
        assert_eq!(pref.hactive, 1920);
        assert_eq!(pref.vactive, 1080);
        assert_eq!(pref.pixel_clock_khz, 148_500);
        assert!(pref.hsync_positive);
        assert!(pref.vsync_positive);
        assert!(!(pref.interlaced));
        assert_eq!(base.standard[0].unwrap().width, 1920);
        let name = monitor_name(&base).unwrap();
        assert_eq!(&name[0..4], b"TEST");
    }

    #[test]
    fn dtd_interlaced_flag_is_bit7_per_vesa() {
        // [A] VESA E-EDID detailed-timing byte 17 bit 7: 1 = interlaced,
        // 0 = progressive. Regression test for the inverted-bit parser bug
        // (0x06 progressive previously decoded as interlaced, doubling the
        // computed refresh to 120 Hz in mode_list).
        let prog = parse_base_block(&base_1080p60()).unwrap();
        let pref = preferred_dtd(&prog).unwrap();
        assert!(!pref.interlaced);

        let mut inter = base_1080p60();
        inter[54 + 17] = 0x86; // bit7 set, +hsync, +vsync
        fix_checksum(&mut inter);
        let inter_base = parse_base_block(&inter).unwrap();
        let ipref = preferred_dtd(&inter_base).unwrap();
        assert!(ipref.interlaced);

        // [V] Field-rate rule: halving the pixel clock on the interlaced
        // variant (74.25 MHz, 2200x1125) is 60 fields/s, matching the
        // mode_list convention (frame rate doubled for interlaced).
        let pclk: u16 = 7425;
        inter[54] = (pclk & 0xff) as u8;
        inter[55] = (pclk >> 8) as u8;
        fix_checksum(&mut inter);
        let inter_base = parse_base_block(&inter).unwrap();
        let list = crate::gpu::display::mode_list::build_from_edid(&inter_base, None);
        let m = list.get(0).unwrap();
        assert!(m.interlaced);
        assert_eq!(m.refresh_hz, 60);
        assert_eq!(m.pixel_clock_khz, 74_250);
    }

    #[test]
    fn cta_vic97_parses() {
        let b = cta_with_vic97();
        let cta = parse_cta_block(&b).unwrap();
        assert_eq!(cta.vic_count, 1);
        assert_eq!(cta.vics[0], 97);
        assert_eq!((cta.native_vic_mask[1] >> (97 - 64)) & 1, 1);
    }

    #[test]
    fn vdb_overflow_is_bounded_at_64_vics() {
        // [A] Three 31-entry Video Data Blocks (93 VICs, all flagged native):
        // the 64-slot list fills and the remaining 29 VICs are dropped.
        let mut b = [0u8; 128];
        b[0] = CTA_TAG;
        b[1] = 3;
        b[2] = (4 + 3 * 32) as u8; // dtd_offset: header(4) + three VDBs of 32
        let mut vic = 1u8;
        let mut off = 4;
        while off < 4 + 3 * 32 {
            b[off] = (2 << 5) | 31;
            let mut k = 0;
            while k < 31 {
                b[off + 1 + k] = 0x80 | vic;
                vic += 1;
                k += 1;
            }
            off += 32;
        }
        fix_checksum(&mut b);
        let cta = parse_cta_block(&b).unwrap();
        assert_eq!(cta.vic_count, MAX_CTA_VICS);
        assert_eq!(cta.vics[MAX_CTA_VICS - 1], 64);
        assert_eq!(cta.native_vic_mask[1] & 1, 1, "VIC 64 is marked native");
        assert_eq!(
            (cta.native_vic_mask[1] >> 1) & 1,
            0,
            "dropped VIC stays unmarked"
        );
    }

    #[test]
    fn dtds_fill_all_six_slots() {
        // [A] DTDs start at offset 4, so six 18-byte DTDs fit before the checksum byte.
        let mut b = [0u8; 128];
        b[0] = CTA_TAG;
        b[1] = 3;
        b[2] = 4;
        let mut k = 0;
        while k < MAX_CTA_DTDS {
            write_dtd_1080p60(&mut b, 4 + k * 18);
            k += 1;
        }
        fix_checksum(&mut b);
        let cta = parse_cta_block(&b).unwrap();
        assert_eq!(cta.dtd_count, MAX_CTA_DTDS);
        assert!(cta.dtds.iter().all(|d| d.is_some()));
    }

    #[test]
    fn corrupted_checksum_rejected() {
        // [A] Corrupted checksum must Err, never panic.
        let mut b = base_1080p60();
        b[127] = b[127].wrapping_add(1);
        assert_eq!(
            parse_base_block(&b),
            Err(EdidError::BadChecksum { block: 0 })
        );
        let mut c = cta_with_vic97();
        c[100] = c[100].wrapping_add(7);
        // Checksum now wrong unless it accidentally still sums to 0.
        if (c.iter().fold(0u32, |a, &x| a.wrapping_add(x as u32)) & 0xff) != 0 {
            assert!(parse_cta_block(&c).is_err());
        }
    }

    #[test]
    fn truncated_inputs_fail_closed() {
        // [A] Every truncated length 0..=256 fails closed, never panics.
        let full = base_1080p60();
        let mut len = 0usize;
        while len <= 256 {
            let take = if len < 128 { len } else { 128 };
            let r = parse_base_block(&full[..take.min(len)]);
            if len < 128 {
                assert!(r.is_err(), "len {len} should err");
            }
            len += 1;
        }
        let cta = cta_with_vic97();
        let mut len = 0usize;
        while len <= 128 {
            let r = parse_cta_block(&cta[..len.min(128)]);
            if len < 128 {
                assert!(r.is_err(), "cta len {len} should err");
            }
            len += 1;
        }
        // Overlong base slice parses first block only (extension ignored).
        assert!(parse_base_block(&[0u8; 300][..128]).is_err());
    }

    #[test]
    fn displayid_only_detected_unsupported() {
        // [A] DisplayID extension tag 0x70 detected and skipped as unsupported.
        let mut b = base_1080p60();
        b[126] = 1;
        fix_checksum(&mut b);
        let mut ext = [0u8; 128];
        ext[0] = DISPLAYID_TAG;
        ext[1] = 0x12;
        fix_checksum(&mut ext);
        let mut full = [0u8; 256];
        full[0..128].copy_from_slice(&b);
        full[128..256].copy_from_slice(&ext);
        let (base, n) = validate_edid(&full).unwrap();
        assert_eq!(n, 1);
        assert_eq!(base.extension_count, 1);
        match parse_extension(&ext, 1).unwrap() {
            Extension::DisplayIdUnsupported { version } => assert_eq!(version, 0x12),
            _ => panic!("expected displayid"),
        }
    }

    #[test]
    fn single_byte_corruptions_never_panic() {
        // [A] Property-style: every single-byte corruption is Ok or Err, never panic.
        let base = base_1080p60();
        let cta = cta_with_vic97();
        let mut idx = 0usize;
        while idx < 128 {
            let mut b = base;
            b[idx] ^= 0xff;
            let _ = parse_base_block(&b);
            let mut c = cta;
            c[idx] ^= 0x01;
            let _ = parse_cta_block(&c);
            idx += 1;
        }
    }

    fn blob(blocks: &[[u8; 128]]) -> [u8; 512] {
        // [A] Concatenate 128-byte blocks into a fixed 512-byte buf.
        let mut out = [0u8; 512];
        let mut i = 0;
        while i < blocks.len() {
            let off = i * 128;
            out[off..off + 128].copy_from_slice(&blocks[i]);
            i += 1;
        }
        out
    }

    #[test]
    fn copy_validated_edid_single_block_is_byte_identical_and_zero_pads() {
        // [A]/[V] GSP cache widening regression guard: for a 1-block EDID the
        // widened 384-byte destination holds the exact old 128-byte copy and
        // zeroes the tail; 2/3-block extents copy their whole extent; a
        // 4-block EDID into the 3-block window refuses, never truncates.
        let mut base0 = base_1080p60();
        base0[126] = 0;
        fix_checksum(&mut base0);
        let mut dst = [0xAAu8; 384];
        assert_eq!(copy_validated_edid(&base0, &mut dst), Ok(1));
        assert_eq!(&dst[..128], &base0[..128]);
        assert!(dst[128..].iter().all(|&b| b == 0));
        // Same bytes as the pre-widening single-block copy path.
        let mut old_style = [0u8; 384];
        old_style[..128].copy_from_slice(&base0[..128]);
        assert_eq!(dst, old_style);

        let mut base1 = base_1080p60();
        base1[126] = 1;
        fix_checksum(&mut base1);
        let cta = cta_with_vic97();
        let mut blob256 = [0u8; 256];
        blob256[..128].copy_from_slice(&base1);
        blob256[128..].copy_from_slice(&cta);
        let mut dst2 = [0x55u8; 384];
        assert_eq!(copy_validated_edid(&blob256, &mut dst2), Ok(2));
        assert_eq!(&dst2[..256], &blob256[..]);
        assert!(dst2[256..].iter().all(|&b| b == 0));

        // 4 declared blocks do not fit the 3-block destination: fail closed.
        let mut base3 = base_1080p60();
        base3[126] = 3;
        fix_checksum(&mut base3);
        let mut blob512 = [0u8; 512];
        blob512[..128].copy_from_slice(&base3);
        let mut ext = cta_with_vic97();
        let mut i = 1usize;
        while i < 4 {
            blob512[i * 128..(i + 1) * 128].copy_from_slice(&ext);
            i += 1;
        }
        let _ = &mut ext;
        let mut small = [0x77u8; 384];
        assert_eq!(
            copy_validated_edid(&blob512, &mut small),
            Err(EdidError::TooManyBlocks { blocks: 4 })
        );
        assert!(small.iter().all(|&b| b == 0));
        // Invalid checksum propagates as an error with no stale bytes.
        let mut bad = base0;
        bad[20] ^= 0x01;
        let mut dst3 = [0x33u8; 384];
        assert_eq!(
            copy_validated_edid(&bad, &mut dst3),
            Err(EdidError::BadChecksum { block: 0 })
        );
    }

    #[test]
    fn validated_extent_multi_block() {
        // [A] Rank 24 pure-model groundwork: validated whole-EDID extent.
        let mut base0 = base_1080p60();
        base0[126] = 0;
        fix_checksum(&mut base0);
        assert_eq!(validated_extent(&blob(&[base0])[..128]), Ok(128));

        let mut base1 = base_1080p60();
        base1[126] = 1;
        fix_checksum(&mut base1);
        let cta = cta_with_vic97();
        assert_eq!(validated_extent(&blob(&[base1, cta])[..256]), Ok(256));

        let mut base2 = base_1080p60();
        base2[126] = 2;
        fix_checksum(&mut base2);
        assert_eq!(validated_extent(&blob(&[base2, cta, cta])[..384]), Ok(384));

        // DisplayID extension counts toward extent (validated, no modes).
        let mut did = [0u8; 128];
        did[0] = DISPLAYID_TAG;
        did[1] = 0x12;
        fix_checksum(&mut did);
        assert_eq!(validated_extent(&blob(&[base1, did])[..256]), Ok(256));

        // Bad checksum in extension block 2 fails the whole extent.
        let mut bad = blob(&[base2, cta, cta]);
        bad[300] = bad[300].wrapping_add(1);
        assert!(validated_extent(&bad[..384]).is_err());

        // Declared 2 extensions but only 1 supplied fails closed.
        assert!(validated_extent(&blob(&[base2, cta])[..256]).is_err());
    }

    fn base_1080p60_with_ext_count(ext_count: u8) -> [u8; 128] {
        let mut b = base_1080p60();
        b[126] = ext_count;
        fix_checksum(&mut b);
        b
    }

    #[test]
    fn validated_blocks_for_extent_counts_validated_blocks() {
        // [A] u8 block-count helper for the query_descriptor slice API:
        // base-only = 1, base+CTA = 2, base+2xCTA = 3.
        let base0 = base_1080p60_with_ext_count(0);
        assert_eq!(validated_blocks_for_extent(&blob(&[base0])[..128]), Ok(1));

        let base1 = base_1080p60_with_ext_count(1);
        let cta = cta_with_vic97();
        assert_eq!(
            validated_blocks_for_extent(&blob(&[base1, cta])[..256]),
            Ok(2)
        );

        let base2 = base_1080p60_with_ext_count(2);
        assert_eq!(
            validated_blocks_for_extent(&blob(&[base2, cta, cta])[..384]),
            Ok(3)
        );

        // DisplayID extension counts as a validated block (no modes).
        let mut did = [0u8; 128];
        did[0] = DISPLAYID_TAG;
        did[1] = 0x12;
        fix_checksum(&mut did);
        assert_eq!(
            validated_blocks_for_extent(&blob(&[base1, did])[..256]),
            Ok(2)
        );
    }

    #[test]
    fn validated_blocks_for_extent_fails_closed_at_u8_limit() {
        // [A] Bad checksum, missing block, and short input all Err rather
        // than returning a partial count.
        let base1 = base_1080p60_with_ext_count(1);
        let base2 = base_1080p60_with_ext_count(2);
        let cta = cta_with_vic97();
        let mut bad = blob(&[base2, cta, cta]);
        bad[300] = bad[300].wrapping_add(1);
        assert!(validated_blocks_for_extent(&bad[..384]).is_err());
        assert!(validated_blocks_for_extent(&blob(&[base2, cta])[..256]).is_err());
        assert!(validated_blocks_for_extent(&[]).is_err());
        assert!(validated_blocks_for_extent(&base1[..64]).is_err());

        // Spec-maximal 255 extensions = 256 blocks > u8::MAX: refused,
        // never wrapped to 0 or saturated to 255.
        let mut max_edid = [0u8; 256 * EDID_BLOCK_LEN];
        let base255 = base_1080p60_with_ext_count(255);
        max_edid[..EDID_BLOCK_LEN].copy_from_slice(&base255);
        let mut ext = [0u8; EDID_BLOCK_LEN];
        ext[0] = 0x6d; // unknown extension: checksum-validated then skipped
        ext[1] = 0x01;
        fix_checksum(&mut ext);
        let mut i = 1usize;
        while i < 256 {
            let off = i * EDID_BLOCK_LEN;
            max_edid[off..off + EDID_BLOCK_LEN].copy_from_slice(&ext);
            i += 1;
        }
        assert_eq!(validated_extent(&max_edid), Ok(256 * EDID_BLOCK_LEN));
        assert_eq!(
            validated_blocks_for_extent(&max_edid),
            Err(EdidError::TooManyBlocks { blocks: 256 })
        );
    }

    #[test]
    fn base_error_ordering_short_checksum_header_version() {
        // [A] Precedence in parse_base_block: length, checksum, magic,
        // version. A fault fixed in isolation surfaces its own class.
        let short = [0xffu8; 10];
        assert_eq!(
            parse_base_block(&short),
            Err(EdidError::ShortBuffer { offset: 10 })
        );
        // Bad magic AND bad checksum -> checksum wins.
        let mut both_bad = base_1080p60();
        both_bad[1] = 0x00;
        assert_eq!(
            parse_base_block(&both_bad),
            Err(EdidError::BadChecksum { block: 0 })
        );
        // Bad magic with the checksum repaired -> BadHeader at byte 1.
        fix_checksum(&mut both_bad);
        assert_eq!(
            parse_base_block(&both_bad),
            Err(EdidError::BadHeader { offset: 1 })
        );
        // Bad version with the checksum repaired -> BadVersion at 18.
        let mut bad_ver = base_1080p60();
        bad_ver[18] = 2;
        fix_checksum(&mut bad_ver);
        assert_eq!(
            parse_base_block(&bad_ver),
            Err(EdidError::BadVersion { offset: 18 })
        );
        // Every magic position is checked: corrupt each in turn.
        for pos in 0usize..8 {
            let mut b = base_1080p60();
            b[pos] ^= 0xff;
            fix_checksum(&mut b);
            assert_eq!(
                parse_base_block(&b),
                Err(EdidError::BadHeader { offset: pos }),
                "magic byte {pos}"
            );
        }
    }

    #[test]
    fn established_mode_boundaries() {
        // [A] Bits 0..=16 map to the VESA table; 17..=255 are None.
        assert_eq!(established_mode(0), Some((720, 400, 70)));
        assert_eq!(established_mode(2), Some((640, 480, 60)));
        assert_eq!(established_mode(16), Some((1152, 870, 75)));
        let mut bit = 17u8;
        loop {
            assert_eq!(established_mode(bit), None, "bit {bit}");
            if bit == 255 {
                break;
            }
            bit += 1;
        }
    }

    #[test]
    fn vendor_basic_decode_boundaries() {
        let base = parse_base_block(&base_1080p60()).unwrap();
        assert_eq!(&base.vendor.manuf_chars, b"ABC");
        assert_eq!(base.vendor.week, 1);
        assert_eq!(base.vendor.year, 2020);
        assert!(base.basic.digital);
        // 0xa5 = 1010_0101: bit depth 2 (8 bpc), interface 5.
        assert_eq!(base.basic.bit_depth, 2);
        assert_eq!(base.basic.video_interface, 5);
        // gamma byte 120 -> 100 + 120*100/128 = 193.
        assert_eq!(base.basic.gamma_x100, 193);
        // Analog input: depth/interface forced to 0; gamma 0xff -> 0.
        let mut analog = base_1080p60();
        analog[20] = 0x7f;
        analog[23] = 0xff;
        fix_checksum(&mut analog);
        let ab = parse_base_block(&analog).unwrap();
        assert!(!ab.basic.digital);
        assert_eq!(ab.basic.bit_depth, 0);
        assert_eq!(ab.basic.video_interface, 0);
        assert_eq!(ab.basic.gamma_x100, 0);
    }

    #[test]
    fn standard_timing_unused_slots_and_aspects() {
        // [A] (0,0) and (1,1) slots are unused; aspect bits 7..6 pick
        // the height ratio on width (b0+31)*8.
        let mut b = base_1080p60();
        for i in 0..8 {
            b[38 + i * 2] = 0x01;
            b[38 + i * 2 + 1] = 0x01;
        }
        fix_checksum(&mut b);
        let base = parse_base_block(&b).unwrap();
        assert!(base.standard.iter().all(|s| s.is_none()));
        // Width 1920 (b0=0xd1): aspects give 1200/1440/1536/1080.
        let expect_h = [1200u32, 1440, 1536, 1080];
        let mut aspect = 0u8;
        while aspect < 4 {
            let mut blk = base_1080p60();
            blk[38] = 0xd1;
            blk[39] = aspect << 6;
            fix_checksum(&mut blk);
            let base = parse_base_block(&blk).unwrap();
            let st = base.standard[0].unwrap();
            assert_eq!(
                (st.width, st.height, st.refresh_hz),
                (1920, expect_h[aspect as usize], 60)
            );
            aspect += 1;
        }
    }

    #[test]
    fn descriptor_kinds_and_absent_preferred() {
        // [A] Serial 0xFF, range-limits 0xFD, reserved shapes, and the
        // no-DTD / no-name absence paths.
        let mut b = base_1080p60();
        // Slot 0: monitor serial "SN-123" at off 54.
        for i in 0..18 {
            b[54 + i] = 0;
        }
        b[54 + 3] = 0xff;
        let serial = b"SN-123       ";
        let mut i = 0;
        while i < 13 {
            b[54 + 5 + i] = serial[i];
            i += 1;
        }
        // Slot 1: range limits at off 72.
        for i in 0..18 {
            b[72 + i] = 0;
        }
        b[72 + 3] = 0xfd;
        b[72 + 5] = 48;
        b[72 + 6] = 75;
        b[72 + 7] = 83;
        b[72 + 8] = 160;
        b[72 + 9] = 60; // 600 MHz in 10 MHz units
                        // Slot 2: nonzero byte 2 with zero clock -> Reserved.
        for i in 0..18 {
            b[90 + i] = 0;
        }
        b[90 + 2] = 1;
        // Slot 3: keep the name? No: zero it so name lookup is absent
        // only if slot order says so -- slot 1 here replaces the name.
        fix_checksum(&mut b);
        let base = parse_base_block(&b).unwrap();
        assert_eq!(base.descriptors[0], Descriptor::MonitorSerial(*serial));
        assert_eq!(
            base.descriptors[1],
            Descriptor::RangeLimits(RangeLimits {
                min_v_hz: 48,
                max_v_hz: 75,
                min_h_khz: 83,
                max_h_khz: 160,
                max_pclk_mhz: 60,
            })
        );
        assert_eq!(base.descriptors[2], Descriptor::Reserved);
        assert!(monitor_name(&base).is_none());
        // Minimal block: no DTD, no name, no standard timings.
        let mut minb = [0u8; 128];
        minb[0..8].copy_from_slice(&EDID_HEADER_MAGIC);
        minb[18] = 1;
        minb[19] = 4;
        for i in 0..8 {
            minb[38 + i * 2] = 0;
            minb[38 + i * 2 + 1] = 0;
        }
        fix_checksum(&mut minb);
        let minbase = parse_base_block(&minb).unwrap();
        assert!(preferred_dtd(&minbase).is_none());
        assert!(monitor_name(&minbase).is_none());
    }

    #[test]
    fn cta_dtd_offset_boundaries() {
        // [A] dtd_off must satisfy 4 <= dtd_off <= 127 (doc: DTDs sit
        // after the data-block collection, checksum at 127).
        for off in [0u8, 1, 2, 3, 128, 255] {
            let mut b = [0u8; 128];
            b[0] = CTA_TAG;
            b[1] = 3;
            b[2] = off;
            fix_checksum(&mut b);
            assert_eq!(
                parse_cta_block(&b),
                Err(EdidError::BadCta { offset: 2 }),
                "dtd_off {off}"
            );
        }
        for off in [4u8, 127] {
            let mut b = [0u8; 128];
            b[0] = CTA_TAG;
            b[1] = 3;
            b[2] = off;
            fix_checksum(&mut b);
            let cta = parse_cta_block(&b).unwrap();
            assert_eq!(cta.vic_count, 0);
            assert_eq!(cta.dtd_count, 0);
        }
        // Wrong tag beats everything in the CTA parser.
        let base = base_1080p60();
        assert_eq!(parse_cta_block(&base), Err(EdidError::BadCta { offset: 0 }));
        assert_eq!(
            parse_cta_block(&base[..64]),
            Err(EdidError::ShortBuffer { offset: 64 })
        );
    }

    #[test]
    fn cta_datablock_crossing_and_short_vsdb_rejected() {
        // [A] Doc: overlong data blocks crossing the DTD offset are
        // rejected; a VSDB shorter than its 3-byte OUI is rejected.
        let mut cross = [0u8; 128];
        cross[0] = CTA_TAG;
        cross[1] = 3;
        cross[2] = 6; // collection ends at 6
        cross[4] = (2 << 5) | 31; // VDB claims 31 body bytes
        fix_checksum(&mut cross);
        assert_eq!(
            parse_cta_block(&cross),
            Err(EdidError::BadDataBlock { offset: 4 })
        );
        let mut short_vsdb = [0u8; 128];
        short_vsdb[0] = CTA_TAG;
        short_vsdb[1] = 3;
        short_vsdb[2] = 7; // header + 2 body bytes
        short_vsdb[4] = (3 << 5) | 2;
        fix_checksum(&mut short_vsdb);
        assert_eq!(
            parse_cta_block(&short_vsdb),
            Err(EdidError::BadDataBlock { offset: 5 })
        );
        // Zero-length extended-tag block is also rejected.
        let mut empty_ext = [0u8; 128];
        empty_ext[0] = CTA_TAG;
        empty_ext[1] = 3;
        empty_ext[2] = 5;
        empty_ext[4] = 7 << 5;
        fix_checksum(&mut empty_ext);
        assert_eq!(
            parse_cta_block(&empty_ext),
            Err(EdidError::BadDataBlock { offset: 4 })
        );
    }

    #[test]
    fn cta_vsdb_ouis_and_extended_tags() {
        // [A] HDMI VSDB OUI 00-0C-03 and HDMI Forum VSDB OUI C4-5D-D8
        // set their presence bits; other OUIs set neither. Extended
        // tags record payload length (colorimetry / HDR static).
        let mut b = [0u8; 128];
        b[0] = CTA_TAG;
        b[1] = 3;
        // VSDB HDMI: header 4, len 3 -> off 4..8.
        b[4] = (3 << 5) | 3;
        b[5] = 0x03;
        b[6] = 0x0c;
        b[7] = 0x00;
        // VSDB Forum: header 8, len 3 -> off 8..12.
        b[8] = (3 << 5) | 3;
        b[9] = 0xd8;
        b[10] = 0x5d;
        b[11] = 0xc4;
        // Extended tag 4 (colorimetry), payload 2: header 12, len 3.
        b[12] = (7 << 5) | 3;
        b[13] = 4;
        b[16] = (7 << 5) | 2;
        b[17] = 6;
        b[2] = 20; // dtd_offset
        fix_checksum(&mut b);
        let cta = parse_cta_block(&b).unwrap();
        assert!(cta.hdmi_vsdb);
        assert!(cta.hdmi_forum_vsdb);
        assert_eq!(cta.colorimetry, 2);
        assert_eq!(cta.hdr_static, 1);
        // Unknown OUI sets neither presence bit.
        let mut u = [0u8; 128];
        u[0] = CTA_TAG;
        u[1] = 3;
        u[2] = 8;
        u[4] = (3 << 5) | 3;
        u[5] = 0xaa;
        u[6] = 0xbb;
        u[7] = 0xcc;
        fix_checksum(&mut u);
        let cta2 = parse_cta_block(&u).unwrap();
        assert!(!cta2.hdmi_vsdb);
        assert!(!cta2.hdmi_forum_vsdb);
    }

    #[test]
    fn cta_vic_zero_skipped_native_mask_boundaries() {
        // [A] VIC 0 (native bit set or not) is dropped; VIC 127 marks
        // the top bit of word 1 in the 256-bit mask; VIC 1 word 0.
        let mut b = [0u8; 128];
        b[0] = CTA_TAG;
        b[1] = 3;
        b[2] = 9; // header(4) + VDB(1 + 4)
        b[4] = (2 << 5) | 4;
        b[5] = 0x00;
        b[6] = 0x80;
        b[7] = 0x80 | 1;
        b[8] = 0x80 | 0x7f;
        fix_checksum(&mut b);
        let cta = parse_cta_block(&b).unwrap();
        assert_eq!(cta.vic_count, 2);
        assert_eq!(cta.vics[0], 1);
        assert_eq!(cta.vics[1], 127);
        assert_eq!(cta.native_vic_mask[0] & 0b10, 0b10);
        assert_eq!((cta.native_vic_mask[1] >> (127 - 64)) & 1, 1);
    }

    #[test]
    fn validate_edid_short_and_unknown_extension() {
        // [A] Fewer blocks than the base extension count -> ShortBuffer;
        // an unknown tag with a good checksum is reported, with a bad
        // checksum rejected at its block index.
        let mut base = base_1080p60();
        base[126] = 2;
        fix_checksum(&mut base);
        assert_eq!(
            validate_edid(&base),
            Err(EdidError::ShortBuffer { offset: 128 })
        );
        let mut full = [0u8; 256];
        full[0..128].copy_from_slice(&base);
        // Only 1 of 2 extensions present.
        assert!(validate_edid(&full).is_err());
        let mut ext = [0u8; 128];
        ext[0] = 0x6d;
        ext[1] = 0x01;
        fix_checksum(&mut ext);
        assert_eq!(
            parse_extension(&ext, 3),
            Ok(Extension::Unknown { tag: 0x6d })
        );
        ext[10] = ext[10].wrapping_add(1);
        assert_eq!(
            parse_extension(&ext, 3),
            Err(EdidError::BadChecksum { block: 3 })
        );
        // DisplayID with a bad checksum is rejected, not unsupported.
        let mut did = [0u8; 128];
        did[0] = DISPLAYID_TAG;
        did[1] = 0x12;
        did[5] = 0x01;
        assert_eq!(
            parse_extension(&did, 1),
            Err(EdidError::BadChecksum { block: 1 })
        );
    }

    fn hf_vsdb_body(min_hz: u8, max_hz: u16) -> [u8; 10] {
        let mut body = [0u8; 10];
        body[0] = 0xd8;
        body[1] = 0x5d;
        body[2] = 0xc4;
        body[3] = 1;
        body[8] = (min_hz & 0x3f) | (((max_hz >> 8) as u8 & 0x03) << 6);
        body[9] = (max_hz & 0xff) as u8;
        body
    }

    fn cta_with_blocks(blocks: &[(u8, [u8; 10], usize)]) -> [u8; 128] {
        let mut b = [0u8; 128];
        b[0] = CTA_TAG;
        b[1] = 3;
        let mut off = 4usize;
        for &(tag, body, len) in blocks {
            b[off] = (tag << 5) | (len as u8);
            b[off + 1..off + 1 + len].copy_from_slice(&body[..len]);
            off += 1 + len;
        }
        b[2] = off as u8;
        fix_checksum(&mut b);
        b
    }

    #[test]
    fn cta_vrr_range_extracts_hdmi_forum_vsdb_milli_hz_pair() {
        let body = hf_vsdb_body(48, 144);
        let b = cta_with_blocks(&[(3, body, 10)]);
        let cta = parse_cta_block(&b).unwrap();
        assert!(cta.hdmi_forum_vsdb);
        let range = cta_vrr_range(&cta).unwrap();
        assert_eq!(range.min_refresh_millihz, 48_000);
        assert_eq!(range.max_refresh_millihz, 144_000);
        assert_eq!(cta.vrr_range, Some(range));
        // Max above 255 Hz uses the high 2 bits in body[8] bits 6..7.
        let body = hf_vsdb_body(48, 300);
        let b = cta_with_blocks(&[(3, body, 10)]);
        let cta = parse_cta_block(&b).unwrap();
        let range = cta_vrr_range(&cta).unwrap();
        assert_eq!(range.min_refresh_millihz, 48_000);
        assert_eq!(range.max_refresh_millihz, 300_000);
    }

    #[test]
    fn cta_vrr_range_absent_is_none() {
        let cta = parse_cta_block(&cta_with_blocks(&[])).unwrap();
        assert_eq!(cta.vrr_range, None);
        assert_eq!(cta_vrr_range(&cta), None);
        // A non-VRR VSDB block also leaves it absent.
        let mut body = [0u8; 10];
        body[0] = 0xaa;
        body[1] = 0xbb;
        body[2] = 0xcc;
        let cta = parse_cta_block(&cta_with_blocks(&[(3, body, 10)])).unwrap();
        assert_eq!(cta.vrr_range, None);
    }

    #[test]
    fn cta_vrr_range_truncated_prefixes_are_none_and_rest_parses() {
        // Prefix lengths 0..=2 are rejected as a malformed VSDB by the
        // landed parser; once the 3-byte OUI exists, a truncated VRR
        // payload must yield None without failing the CTA parse.
        let body = hf_vsdb_body(48, 144);
        for len in 3..=9usize {
            let mut b = [0u8; 128];
            b[0] = CTA_TAG;
            b[1] = 3;
            let block1_len = 1 + len;
            let vdb_off = 4 + block1_len;
            b[4] = (3 << 5) | (len as u8);
            b[5..5 + len].copy_from_slice(&body[..len]);
            // A following VDB (VIC 16) must still parse.
            b[vdb_off] = (2 << 5) | 1;
            b[vdb_off + 1] = 16;
            b[2] = (vdb_off + 2) as u8;
            fix_checksum(&mut b);
            let cta = parse_cta_block(&b).unwrap();
            assert_eq!(cta.vrr_range, None, "len={len}");
            assert_eq!(cta.vic_count, 1, "len={len}");
            assert_eq!(cta.vics[0], 16, "len={len}");
        }
    }

    #[test]
    fn cta_vrr_range_inverted_zero_and_over_policy_are_none() {
        let cases = [(60u8, 48u16), (0, 144), (48, 0), (48, 541), (60, 600)];
        for (min, max) in cases {
            let body = hf_vsdb_body(min, max);
            let cta = parse_cta_block(&cta_with_blocks(&[(3, body, 10)])).unwrap();
            assert_eq!(cta.vrr_range, None, "min={min} max={max}");
        }
        // Wrong VSDB version yields None.
        let mut body = hf_vsdb_body(48, 144);
        body[3] = 2;
        let cta = parse_cta_block(&cta_with_blocks(&[(3, body, 10)])).unwrap();
        assert_eq!(cta.vrr_range, None);
    }

    #[test]
    fn cta_vrr_range_checksum_error_not_masked() {
        let body = hf_vsdb_body(48, 144);
        let mut b = cta_with_blocks(&[(3, body, 10)]);
        b[127] = b[127].wrapping_add(1);
        assert_eq!(
            parse_cta_block(&b),
            Err(EdidError::BadChecksum { block: 1 })
        );
    }

    #[test]
    fn cta_vrr_range_repeated_blocks_last_valid_wins() {
        let first = hf_vsdb_body(48, 120);
        let second = hf_vsdb_body(60, 144);
        let cta = parse_cta_block(&cta_with_blocks(&[(3, first, 10), (3, second, 10)])).unwrap();
        let range = cta_vrr_range(&cta).unwrap();
        assert_eq!(range.min_refresh_millihz, 60_000);
        assert_eq!(range.max_refresh_millihz, 144_000);

        // A following invalid block does not erase the last valid range.
        let third = hf_vsdb_body(0, 100);
        let cta = parse_cta_block(&cta_with_blocks(&[(3, first, 10), (3, third, 10)])).unwrap();
        let range = cta_vrr_range(&cta).unwrap();
        assert_eq!(range.min_refresh_millihz, 48_000);
        assert_eq!(range.max_refresh_millihz, 120_000);
    }

    #[test]
    fn mode_list_records_vrr_range_next_to_modes() {
        let mut base = base_1080p60();
        base[126] = 1;
        fix_checksum(&mut base);
        let cta = cta_with_blocks(&[(3, hf_vsdb_body(48, 144), 10)]);
        let mut blob = [0u8; 256];
        blob[..128].copy_from_slice(&base);
        blob[128..].copy_from_slice(&cta);
        let list = crate::gpu::display::mode_list::build_from_edid_blocks(&blob).unwrap();
        assert_eq!(
            list.vrr_range,
            Some(VrrRange {
                min_refresh_millihz: 48_000,
                max_refresh_millihz: 144_000,
            })
        );
        let parsed_cta = parse_cta_block(&cta).unwrap();
        let from_edid = crate::gpu::display::mode_list::build_from_edid(
            &parse_base_block(&base).unwrap(),
            Some(&parsed_cta),
        );
        assert_eq!(from_edid.vrr_range, list.vrr_range);
    }

    #[test]
    fn cta_vrr_range_revalidates_stored_value() {
        let body = hf_vsdb_body(48, 144);
        let mut cta = parse_cta_block(&cta_with_blocks(&[(3, body, 10)])).unwrap();
        assert!(cta_vrr_range(&cta).is_some());
        cta.vrr_range = Some(VrrRange {
            min_refresh_millihz: 0,
            max_refresh_millihz: 144_000,
        });
        assert_eq!(cta_vrr_range(&cta), None);
    }
}
