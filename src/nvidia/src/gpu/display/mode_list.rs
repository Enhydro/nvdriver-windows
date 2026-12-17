//! Bounded EDID mode list (no heap, no panics).
//!
//! Builds a deduplicated `<=64` mode list from EDID DTDs, established and
//! standard timings, and CTA VICs. VIC timings follow the public CTA-861
//! VIC table (progressive/interlaced flags and pixel clocks as listed).

use super::edid::{
    cta_vrr_range, established_mode, parse_extension, validate_edid, BaseBlock, CtaBlock,
    Descriptor, DetailedTiming, EdidError, Extension, EDID_BLOCK_LEN,
};
use super::mpo_model::VrrRange;

pub const MAX_MODES: usize = 64;

/// Where a mode came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeSource {
    Dtd,
    Established,
    Standard,
    CtaVic,
    /// Explicitly supplied custom timing validated by `custom_timing_model`.
    Custom,
}

/// One display mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mode {
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
    pub pixel_clock_khz: u32,
    pub hsync_positive: bool,
    pub vsync_positive: bool,
    pub interlaced: bool,
    pub preferred: bool,
    pub source: ModeSource,
}

/// Bounded deduplicated list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModeList {
    pub modes: [Option<Mode>; MAX_MODES],
    pub len: usize,
    /// Sink-declared VRR range recorded next to the mode list (data
    /// only; never enables VRR).
    pub vrr_range: Option<VrrRange>,
}

impl Default for ModeList {
    fn default() -> Self {
        Self::new()
    }
}

impl ModeList {
    pub const fn new() -> Self {
        Self {
            modes: [None; MAX_MODES],
            len: 0,
            vrr_range: None,
        }
    }

    /// Resets to empty in place. Building `[None; MAX_MODES]` by value and
    /// assigning it materializes a >1 KiB stack temp when inlined into KMD
    /// init paths under LTO (PE stack gate); per-element stores do not.
    pub fn init_empty(&mut self) {
        for mode in self.modes.iter_mut() {
            *mode = None;
        }
        self.len = 0;
        self.vrr_range = None;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Add with dedup on (w,h,hz,interlaced). First DTD keeps preferred.
    pub fn push(&mut self, mode: Mode) -> bool {
        if mode.width == 0 || mode.height == 0 || mode.refresh_hz == 0 {
            return false;
        }
        for existing in self.modes.iter_mut().take(self.len) {
            if let Some(m) = *existing {
                if m.width == mode.width
                    && m.height == mode.height
                    && m.refresh_hz == mode.refresh_hz
                    && m.interlaced == mode.interlaced
                {
                    // Promote preferred if the new one is preferred.
                    if mode.preferred && !m.preferred {
                        let mut nm = m;
                        nm.preferred = true;
                        *existing = Some(nm);
                    }
                    return true;
                }
            }
        }
        if self.len >= MAX_MODES {
            return false;
        }
        if let Some(slot) = self.modes.get_mut(self.len) {
            *slot = Some(mode);
            self.len += 1;
            return true;
        }
        false
    }

    pub fn get(&self, idx: usize) -> Option<Mode> {
        if idx >= self.len {
            return None;
        }
        self.modes.get(idx).copied().flatten()
    }

    pub fn preferred(&self) -> Option<Mode> {
        for m in self.modes.iter().take(self.len).flatten() {
            if m.preferred {
                return Some(*m);
            }
        }
        self.get(0)
    }
}

/// CTA-861 VIC -> (w,h,hz,pclk_khz,interlaced). Public VIC table subset.
pub const fn vic_timing(vic: u8) -> Option<(u32, u32, u32, u32, bool)> {
    match vic {
        1 => Some((640, 480, 60, 25_175, false)),
        2 => Some((720, 480, 60, 27_000, false)),
        3 => Some((720, 480, 60, 27_000, false)),
        4 => Some((1280, 720, 60, 74_250, false)),
        5 => Some((1920, 1080, 60, 74_250, true)),
        16 => Some((1920, 1080, 60, 148_500, false)),
        17 => Some((720, 576, 50, 27_000, false)),
        18 => Some((720, 576, 50, 27_000, false)),
        19 => Some((1280, 720, 50, 74_250, false)),
        31 => Some((1920, 1080, 50, 148_500, false)),
        32 => Some((1920, 1080, 24, 74_250, false)),
        34 => Some((1920, 1080, 30, 74_250, false)),
        63 => Some((1920, 1080, 120, 297_000, false)),
        64 => Some((1920, 1080, 100, 297_000, false)),
        93 => Some((3840, 2160, 24, 297_000, false)),
        94 => Some((3840, 2160, 25, 297_000, false)),
        95 => Some((3840, 2160, 30, 297_000, false)),
        96 => Some((3840, 2160, 50, 594_000, false)),
        97 => Some((3840, 2160, 60, 594_000, false)),
        98 => Some((4096, 2160, 24, 297_000, false)),
        99 => Some((4096, 2160, 25, 297_000, false)),
        102 => Some((4096, 2160, 60, 594_000, false)),
        107 => Some((3840, 2160, 100, 990_000, false)),
        _ => None,
    }
}

fn dtd_refresh_hz(d: &DetailedTiming) -> u32 {
    let ht = (d.hactive as u64) + (d.hblank as u64);
    let vt = (d.vactive as u64) + (d.vblank as u64);
    if ht == 0 || vt == 0 || d.pixel_clock_khz == 0 {
        return 0;
    }
    let denom = ht * vt;
    if denom == 0 {
        return 0;
    }
    let num = (d.pixel_clock_khz as u64) * 1000;
    if d.interlaced {
        match num.checked_mul(2).map(|n| n / denom) {
            Some(v) if v <= u32::MAX as u64 => v as u32,
            _ => 0,
        }
    } else {
        let v = num / denom;
        if v > u32::MAX as u64 {
            0
        } else {
            v as u32
        }
    }
}

/// Convert one progressive/EDID detailed timing into a bounded-list `Mode`
/// (refresh rate derived from pixel clock and totals; interlaced preserved).
/// Shared with the WI-2 supplemental-offering helper.
pub fn mode_from_dtd(d: &DetailedTiming, preferred: bool) -> Option<Mode> {
    if d.hactive == 0 || d.vactive == 0 {
        return None;
    }
    let hz = dtd_refresh_hz(d);
    if hz == 0 {
        return None;
    }
    Some(Mode {
        width: d.hactive,
        height: d.vactive,
        refresh_hz: hz,
        pixel_clock_khz: d.pixel_clock_khz,
        hsync_positive: d.hsync_positive,
        vsync_positive: d.vsync_positive,
        interlaced: d.interlaced,
        preferred,
        source: ModeSource::Dtd,
    })
}

/// Build a mode list from a parsed base block (+ optional CTA).
pub fn build_from_edid(base: &BaseBlock, cta: Option<&CtaBlock>) -> ModeList {
    let mut list = ModeList::new();
    // DTDs first: first DTD is preferred.
    let mut seen_first = false;
    for d in base.descriptors.iter() {
        if let Descriptor::Detailed(d) = d {
            let preferred = !seen_first;
            seen_first = true;
            if let Some(m) = mode_from_dtd(d, preferred) {
                list.push(m);
            }
        }
    }
    let _ = EDID_BLOCK_LEN;
    // Established timings (bytes 35..37, bit7..bit0 each).
    for (byte, &bits) in base.established.iter().enumerate() {
        for b in 0..8 {
            if (bits >> (7 - b)) & 1 == 1 {
                let bit_index = (byte * 8 + b) as u8;
                if let Some((w, h, hz)) = established_mode(bit_index) {
                    list.push(Mode {
                        width: w,
                        height: h,
                        refresh_hz: hz,
                        pixel_clock_khz: 0,
                        hsync_positive: true,
                        vsync_positive: true,
                        interlaced: hz == 87,
                        preferred: false,
                        source: ModeSource::Established,
                    });
                }
            }
        }
    }
    // Standard timings.
    for &st in base.standard.iter().flatten() {
        list.push(Mode {
            width: st.width,
            height: st.height,
            refresh_hz: st.refresh_hz,
            pixel_clock_khz: 0,
            hsync_positive: true,
            vsync_positive: true,
            interlaced: false,
            preferred: false,
            source: ModeSource::Standard,
        });
    }
    // CTA VICs + CTA DTDs.
    if let Some(c) = cta {
        if let Some(range) = cta_vrr_range(c) {
            list.vrr_range = Some(range);
        }
        let mut v = 0;
        while v < c.vic_count {
            let vic = match c.vics.get(v) {
                Some(&x) => x,
                None => break,
            };
            if let Some((w, h, hz, pclk, inter)) = vic_timing(vic) {
                list.push(Mode {
                    width: w,
                    height: h,
                    refresh_hz: hz,
                    pixel_clock_khz: pclk,
                    hsync_positive: true,
                    vsync_positive: true,
                    interlaced: inter,
                    preferred: false,
                    source: ModeSource::CtaVic,
                });
            }
            v += 1;
        }
        let mut d = 0;
        while d < c.dtd_count {
            if let Some(Some(dt)) = c.dtds.get(d) {
                if let Some(m) = mode_from_dtd(dt, false) {
                    list.push(m);
                }
            }
            d += 1;
        }
    }
    list
}

/// Whole-blob multi-extension builder (ranks 24/25): validates the
/// complete EDID (`validate_edid`: extension count present, every
/// block checksummed), builds base modes first (first DTD
/// preferred), then appends each extension block in order — CTA
/// VICs/DTDs merge through `push` (dedupe + 64 cap), DisplayID and
/// unknown extensions contribute no modes. Any validation error
/// fails the whole build with `Err` (no partial list).
pub fn build_from_edid_blocks(buf: &[u8]) -> Result<ModeList, EdidError> {
    let (base, want) = validate_edid(buf)?;
    let mut list = build_from_edid(&base, None);
    let mut i = 0usize;
    while i < want {
        let off = EDID_BLOCK_LEN * (i + 1);
        let end = off + EDID_BLOCK_LEN;
        let block = match buf.get(off..end) {
            Some(b) => b,
            None => return Err(EdidError::ShortBuffer { offset: off }),
        };
        if let Extension::Cta(cta) = parse_extension(block, i + 1)? {
            if let Some(range) = cta_vrr_range(&cta) {
                list.vrr_range = Some(range);
            }
            let extra = build_from_edid(&base, Some(&cta));
            let mut k = 0usize;
            while k < extra.len() {
                if let Some(m) = extra.get(k) {
                    list.push(m);
                }
                k += 1;
            }
        }
        i += 1;
    }
    Ok(list)
}

/// Nearest mode to (w,h,hz): exact size first, then closest refresh.
pub fn nearest_mode(list: &ModeList, w: u32, h: u32, hz: u32) -> Option<Mode> {
    let mut best: Option<Mode> = None;
    let mut best_score: u64 = u64::MAX;
    for m in list.modes.iter().take(list.len).flatten() {
        let dw = m.width.abs_diff(w) as u64;
        let dh = m.height.abs_diff(h) as u64;
        let dz = m.refresh_hz.abs_diff(hz) as u64;
        let score = match dw.checked_mul(1000)?.checked_add(dh.checked_mul(1000)?) {
            Some(v) => v.saturating_add(dz),
            None => u64::MAX,
        };
        if score < best_score {
            best_score = score;
            best = Some(*m);
        }
    }
    best
}

fn push_byte(out: &mut [u8], pos: usize, b: u8) -> usize {
    match out.get_mut(pos) {
        Some(slot) => {
            *slot = b;
            pos + 1
        }
        None => pos,
    }
}

fn push_str(out: &mut [u8], mut pos: usize, s: &str) -> usize {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes.get(i) {
            Some(&b) => {
                if out.get(pos).is_none() {
                    break;
                }
                pos = push_byte(out, pos, b);
            }
            None => break,
        }
        i += 1;
    }
    pos
}

/// Fixed-size klog summary: `edid modes=<n> pref=<WxHxhz> name=<ascii>`.
/// Returns bytes written; truncates silently when `out` is short.
pub fn to_klog(list: &ModeList, monitor_name: Option<[u8; 13]>, out: &mut [u8]) -> usize {
    let mut pos = 0;
    pos = push_str(out, pos, "edid modes=");
    pos = push_decimal(out, pos, list.len as u32);
    pos = push_str(out, pos, " pref=");
    match list.preferred() {
        Some(m) => {
            pos = push_decimal(out, pos, m.width);
            pos = push_byte(out, pos, b'x');
            pos = push_decimal(out, pos, m.height);
            pos = push_byte(out, pos, b'x');
            pos = push_decimal(out, pos, m.refresh_hz);
        }
        None => {
            pos = push_str(out, pos, "none");
        }
    }
    pos = push_str(out, pos, " name=");
    match monitor_name {
        Some(n) => {
            let mut i = 0;
            while i < 13 {
                let c = match n.get(i) {
                    Some(&c) => c,
                    None => break,
                };
                if c == 0x0a || c == 0x0d {
                    break;
                }
                if c == 0x00 || c == 0x20 {
                    // Trim trailing spaces/nulls at the end only; keep inner.
                    // Peek ahead: if rest is all space/null, stop.
                    let mut rest_blank = true;
                    let mut k = i;
                    while k < 13 {
                        match n.get(k) {
                            Some(&d) if d != 0x20 && d != 0x00 && d != 0x0a && d != 0x0d => {
                                rest_blank = false;
                                break;
                            }
                            _ => {}
                        }
                        k += 1;
                    }
                    if rest_blank {
                        break;
                    }
                }
                if !(0x20..=0x7e).contains(&c) {
                    break;
                }
                pos = push_byte(out, pos, c);
                i += 1;
            }
        }
        None => {
            pos = push_str(out, pos, "-");
        }
    }
    pos
}

fn push_decimal(out: &mut [u8], mut pos: usize, mut v: u32) -> usize {
    if v == 0 {
        return push_byte(out, pos, b'0');
    }
    let mut buf = [0u8; 10];
    let mut n = 0;
    for slot in buf.iter_mut() {
        if v == 0 {
            break;
        }
        *slot = b'0' + (v % 10) as u8;
        v /= 10;
        n += 1;
    }
    while n > 0 {
        n -= 1;
        match buf.get(n) {
            Some(&c) => pos = push_byte(out, pos, c),
            None => break,
        }
    }
    pos
}

#[cfg(test)]
mod tests {
    use super::super::edid as edid_mod;
    use super::*;

    #[test]
    fn init_empty_clears_filled_list() {
        let mut list = ModeList::new();
        let mode = Mode {
            width: 1920,
            height: 1080,
            refresh_hz: 60,
            pixel_clock_khz: 148_500,
            hsync_positive: true,
            vsync_positive: true,
            interlaced: false,
            preferred: true,
            source: ModeSource::Dtd,
        };
        assert!(list.push(mode));
        assert_eq!(list.len(), 1);
        list.init_empty();
        assert_eq!(list.len(), 0);
        assert!(list.is_empty());
        assert!(list.modes.iter().all(Option::is_none));
        assert!(list.vrr_range.is_none());
    }

    fn fix_sum(block: &mut [u8]) {
        let mut sum: u32 = 0;
        let mut i = 0;
        while i < 127 {
            sum = sum.wrapping_add(block[i] as u32);
            i += 1;
        }
        block[127] = (256 - (sum & 0xff)) as u8;
    }

    fn base_with_dtd_1080p() -> [u8; 128] {
        // [A] Hand-built 1080p60 base (same DTD layout as edid tests).
        let mut b = [0u8; 128];
        b[0..8].copy_from_slice(&edid_mod::EDID_HEADER_MAGIC);
        b[18] = 1;
        b[19] = 4;
        b[20] = 0xa5;
        b[35] = 0x21;
        b[38] = 0xd1;
        b[39] = 0xc0;
        let pclk: u16 = 14850;
        let off = 54;
        b[off] = (pclk & 0xff) as u8;
        b[off + 1] = (pclk >> 8) as u8;
        b[off + 2] = 0x80;
        b[off + 3] = 0x18;
        b[off + 4] = 0x71;
        b[off + 5] = 0x38;
        b[off + 6] = 0x2d;
        b[off + 7] = 0x40;
        b[off + 8] = 0x58;
        b[off + 9] = 0x2c;
        b[off + 10] = 0x45;
        b[off + 17] = 0x06; // VESA DTD byte 17: progressive, +hsync, +vsync
        b[126] = 1;
        fix_sum(&mut b);
        b
    }

    fn cta_vic_list(vics: &[u8]) -> [u8; 128] {
        // [A] Hand-built CTA VDB from the CTA-861 data-block layout.
        let mut b = [0u8; 128];
        b[0] = 0x02;
        b[1] = 3;
        let n = vics.len().min(27);
        b[2] = (4 + 1 + n) as u8;
        b[4] = (2 << 5) | (n as u8 & 0x1f);
        let mut i = 0;
        while i < n {
            b[5 + i] = vics[i];
            i += 1;
        }
        fix_sum(&mut b);
        b
    }

    #[test]
    fn dtd_preferred_and_dedup() {
        let raw = base_with_dtd_1080p();
        let base = edid_mod::parse_base_block(&raw).unwrap();
        let list = build_from_edid(&base, None);
        assert!(list.len() >= 3);
        let pref = list.preferred().unwrap();
        assert_eq!((pref.width, pref.height), (1920, 1080));
        assert_eq!(pref.source, ModeSource::Dtd);
        // Dedup: pushing the same mode twice does not grow the list.
        let mut l2 = ModeList::new();
        let m = Mode {
            width: 640,
            height: 480,
            refresh_hz: 60,
            pixel_clock_khz: 0,
            hsync_positive: true,
            vsync_positive: true,
            interlaced: false,
            preferred: false,
            source: ModeSource::Established,
        };
        assert!(l2.push(m));
        assert!(l2.push(m));
        assert_eq!(l2.len(), 1);
    }

    #[test]
    fn vic_table_covers_required_set() {
        // [A] Required VICs 1-5,16-19,31,32,34,63,64,93-99,102,107 present.
        let required: [u8; 24] = [
            1, 2, 3, 4, 5, 16, 17, 18, 19, 31, 32, 34, 63, 64, 93, 94, 95, 96, 97, 98, 99, 102,
            107, 31,
        ];
        let mut i = 0;
        while i < required.len() {
            assert!(vic_timing(required[i]).is_some(), "vic {}", required[i]);
            i += 1;
        }
        assert_eq!(vic_timing(16).unwrap().0, 1920);
        assert_eq!(vic_timing(97).unwrap().2, 60);
    }

    #[test]
    fn cta_4k60_vic_builds_mode() {
        let raw = base_with_dtd_1080p();
        let base = edid_mod::parse_base_block(&raw).unwrap();
        let ext = cta_vic_list(&[0x80 | 97, 16]);
        let cta = edid_mod::parse_cta_block(&ext).unwrap();
        let list = build_from_edid(&base, Some(&cta));
        let m = nearest_mode(&list, 3840, 2160, 60).unwrap();
        assert_eq!((m.width, m.height, m.refresh_hz), (3840, 2160, 60));
        assert_eq!(m.source, ModeSource::CtaVic);
    }

    #[test]
    fn nearest_and_klog() {
        let raw = base_with_dtd_1080p();
        let base = edid_mod::parse_base_block(&raw).unwrap();
        let list = build_from_edid(&base, None);
        let m = nearest_mode(&list, 1920, 1080, 60).unwrap();
        assert_eq!(m.width, 1920);
        let mut out = [0u8; 128];
        let n = to_klog(&list, edid_mod::monitor_name(&base), &mut out);
        let s = core::str::from_utf8(&out[..n]).unwrap();
        assert!(s.contains("edid modes="));
        assert!(s.contains("1920x1080x"));
        let mut small = [0u8; 10];
        let m2 = to_klog(&list, None, &mut small);
        assert!(m2 <= 10);
        assert!(nearest_mode(&ModeList::new(), 640, 480, 60).is_none());
    }

    #[test]
    fn bounded_at_64() {
        let mut list = ModeList::new();
        let mut i = 0u32;
        while i < 200 {
            list.push(Mode {
                width: 640 + i,
                height: 480,
                refresh_hz: 60,
                pixel_clock_khz: 0,
                hsync_positive: true,
                vsync_positive: true,
                interlaced: false,
                preferred: false,
                source: ModeSource::Standard,
            });
            i += 1;
        }
        assert_eq!(list.len(), MAX_MODES);
    }

    fn mode(width: u32) -> Mode {
        Mode {
            width,
            height: 480,
            refresh_hz: 60,
            pixel_clock_khz: 0,
            hsync_positive: true,
            vsync_positive: true,
            interlaced: false,
            preferred: false,
            source: ModeSource::Standard,
        }
    }

    #[test]
    fn out_of_range_len_never_panics() {
        // [A] `len` is public: a list whose `len` exceeds the array (or its
        // filled entries) must fail closed instead of indexing out of bounds.
        let mut over = ModeList {
            modes: [None; MAX_MODES],
            len: MAX_MODES + 5,
            vrr_range: None,
        };
        assert!(!over.push(mode(640)));
        assert_eq!(
            over.len,
            MAX_MODES + 5,
            "rejected push leaves len untouched"
        );
        assert_eq!(nearest_mode(&over, 640, 480, 60), None);

        let mut hollow = ModeList {
            modes: [None; MAX_MODES],
            len: 3,
            vrr_range: None,
        };
        // `len` at/below capacity with empty slots: the push lands at slot `len`.
        assert!(hollow.push(mode(640)));
        assert_eq!(hollow.len, 4);
        assert_eq!(hollow.get(2), None);
        assert_eq!(hollow.get(3).map(|m| m.width), Some(640));
        // No preferred entry, and the slot-0 fallback is empty.
        assert_eq!(hollow.preferred(), None);
    }

    #[test]
    fn get_and_preferred_respect_len() {
        // [A] Entries at or beyond `len` are invisible even though the slots hold data.
        let mut l = ModeList::new();
        assert!(l.push(mode(640)));
        let mut trimmed = l;
        trimmed.len = 0;
        assert_eq!(trimmed.get(0), None);
        assert_eq!(trimmed.preferred(), None);
        assert_eq!(nearest_mode(&trimmed, 640, 480, 60), None);
        let mut promoted = ModeList::new();
        assert!(promoted.push(mode(640)));
        let mut pref = mode(800);
        pref.preferred = true;
        assert!(promoted.push(pref));
        assert_eq!(promoted.len(), 2);
        assert_eq!(promoted.preferred().map(|m| m.width), Some(800));
        // Same mode pushed again with preferred=true promotes the stored entry.
        let mut again = mode(640);
        again.preferred = true;
        assert!(promoted.push(again));
        assert_eq!(promoted.len(), 2);
        assert_eq!(promoted.get(0).map(|m| m.preferred), Some(true));
    }

    #[test]
    fn push_decimal_covers_full_u32() {
        // [A] 10-digit value fills every scratch slot; short output truncates.
        let mut out = [0u8; 16];
        let n = push_decimal(&mut out, 0, u32::MAX);
        assert_eq!(core::str::from_utf8(&out[..n]), Ok("4294967295"));
        let mut tiny = [0u8; 3];
        assert_eq!(push_decimal(&mut tiny, 0, u32::MAX), 3);
        assert_eq!(&tiny, b"429");
    }

    fn blob3() -> [u8; 384] {
        // [A] Base (ext_count=2) + CTA(VIC4) + CTA(VIC97) concatenated.
        let mut base = base_with_dtd_1080p();
        base[126] = 2;
        fix_sum(&mut base);
        let mut out = [0u8; 384];
        out[0..128].copy_from_slice(&base);
        out[128..256].copy_from_slice(&cta_vic_list(&[4, 16]));
        out[256..384].copy_from_slice(&cta_vic_list(&[97, 4]));
        out
    }

    fn count_mode(list: &ModeList, w: u32, h: u32, hz: u32) -> usize {
        let mut n = 0;
        for m in list.modes.iter().flatten() {
            if m.width == w && m.height == h && m.refresh_hz == hz {
                n += 1;
            }
        }
        n
    }

    #[test]
    fn build_from_edid_blocks_merges_extensions() {
        // [A] Rank 24/25: modes from BOTH CTA extensions merge, deduped,
        // preferred stays the first base DTD.
        let list = build_from_edid_blocks(&blob3()).unwrap();
        assert_eq!(
            list.preferred().map(|m| (m.width, m.height)),
            Some((1920, 1080))
        );
        // VIC 4 (1280x720p60) appears in both CTA blocks: exactly once.
        assert_eq!(count_mode(&list, 1280, 720, 60), 1);
        // VIC 97 (3840x2160p60) only in the second extension: present.
        assert_eq!(count_mode(&list, 3840, 2160, 60), 1);
        let second = list
            .modes
            .iter()
            .flatten()
            .find(|m| m.width == 3840 && m.source == ModeSource::CtaVic)
            .expect("second-extension VIC mode present");
        assert_eq!(second.source, ModeSource::CtaVic);
    }

    #[test]
    fn build_from_edid_blocks_rejects_bad_extension() {
        // [A] Bad checksum in extension block 2: whole build fails.
        let mut blob = blob3();
        blob[300] = blob[300].wrapping_add(1);
        assert!(build_from_edid_blocks(&blob).is_err());
        // Declared 2 extensions, only 1 supplied: fails closed.
        assert!(build_from_edid_blocks(&blob[..256]).is_err());
    }

    #[test]
    fn push_caps_at_64_unique_modes() {
        // [A] Rank 25 cap: the 65th unique mode is refused; duplicates
        // still dedupe (return true) even at the cap.
        let mut list = ModeList::new();
        let mut w = 640u32;
        while w < 640 + 64 * 16 {
            assert!(list.push(mode(w)));
            w += 16;
        }
        assert_eq!(list.len(), MAX_MODES);
        assert!(!list.push(mode(8192)));
        assert_eq!(list.len(), MAX_MODES);
        assert!(list.push(mode(640)), "duplicate at cap still dedupes");
    }
}
