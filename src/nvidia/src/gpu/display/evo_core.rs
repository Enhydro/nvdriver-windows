#![forbid(unsafe_code)]

//! Bounded single-head/single-SOR NvDisplay Core-channel modeset encoder.
//!
//! This emits method words only. It does not perform RM allocation, DP link training,
//! hardware submission, synchronization, or WDDM callback integration.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EncodeError {
    BufferTooSmall,
    InvalidHead,
    InvalidWindow,
    InvalidTiming,
    InvalidPixelClock,
    InvalidProtocol,
    InvalidScaler,
    InvalidMethodValue,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Generation {
    /// GA10x NvDisplay C6 family, 0x400-byte head method stride.
    Ampere,
    /// GB202 NvDisplay C9+ family, 0x800-byte head method stride.
    Blackwell,
}

/// Timing values are coordinates in pixels/lines, following the sibling reference encoder.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RasterTiming {
    pub active_width: u16,
    pub active_height: u16,
    pub total_width: u16,
    pub total_height: u16,
    pub h_sync_end: u16,
    pub v_sync_end: u16,
    pub h_blank_end: u16,
    pub v_blank_end: u16,
    pub h_blank_start: u16,
    pub v_blank_start: u16,
    pub pixel_clock_khz: u32,
}

/// Fields whose hardware meanings are caller-owned/REA-validated rather than guessed here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoreModeset {
    pub generation: Generation,
    pub head: u8,
    pub sor: u8,
    pub sor_protocol: u8,
    pub display_id: u32,
    pub window: u8,
    pub window_format_usage_bounds: u32,
    pub window_usage_bounds: u32,
    pub control_or: u32,
    pub head_control: u32,
    pub output_scaler: u32,
    pub output_adjust_x: u16,
    pub output_adjust_y: u16,
    pub update_flags: u32,
    pub timing: RasterTiming,
}

// source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:inc_method_hdr
pub(super) const fn header(method: u32) -> u32 {
    (1 << 18) | (method & 0xfffc)
}
// source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:SOR_SET_CONTROL_BASE, SOR_STRIDE, pack_sor_set_control
const SOR_CONTROL_BASE: u32 = 0x0300;
const SOR_STRIDE: u32 = 0x20;
// source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:WIN_CONTROL_BASE, WIN_CONTROL_STRIDE, win_format_usage_bounds_off, win_usage_bounds_off
const WINDOW_CONTROL_BASE: u32 = 0x1000;
const WINDOW_STRIDE: u32 = 0x80;
const WINDOW_FORMAT_BOUNDS_ADD: u32 = 0x04;
const WINDOW_USAGE_BOUNDS_ADD: u32 = 0x10;
// source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:HEAD_BASE, HEAD_STRIDE_LEGACY, HEAD_STRIDE_BLACKWELL
const HEAD_BASE: u32 = 0x2000;
const HEAD_STRIDE_AMPERE: u32 = 0x400;
const HEAD_STRIDE_BLACKWELL: u32 = 0x800;
// source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:HEAD_SET_* method constants
const HEAD_CONTROL_OR: u32 = 0x004;
const HEAD_CONTROL: u32 = 0x008;
const HEAD_PIXEL_CLOCK: u32 = 0x00c;
const HEAD_OUTPUT_SCALER: u32 = 0x014;
const HEAD_PIXEL_CLOCK_CFG: u32 = 0x01c;
const HEAD_DISPLAY_ID: u32 = 0x020;
const HEAD_PIXEL_CLOCK_MAX: u32 = 0x028;
const HEAD_VIEWPORT_POINT_IN: u32 = 0x048;
const HEAD_VIEWPORT_SIZE_IN: u32 = 0x04c;
const HEAD_VIEWPORT_SIZE_OUT: u32 = 0x058;
const HEAD_VIEWPORT_POINT_OUT_ADJUST: u32 = 0x05c;
const HEAD_RASTER_SIZE: u32 = 0x064;
const HEAD_RASTER_SYNC_END: u32 = 0x068;
const HEAD_RASTER_BLANK_END: u32 = 0x06c;
const HEAD_RASTER_BLANK_START: u32 = 0x070;
const HEAD_PIXEL_CLOCK_HI: u32 = 0x0c0;
const HEAD_PIXEL_CLOCK_MAX_HI: u32 = 0x0c4;
// source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:CORE_UPDATE, pack_sor_set_control, OUTPUT_SCALER_TAPS_2
// source: clc67d.h:80,91; clca7d.h:80,91
const NVC67D_UPDATE: u32 = 0x0200;
const NVCA7D_UPDATE: u32 = 0x0200;
const NVC67D_UPDATE_RELEASE_ELV_TRUE: u32 = 1;
const NVCA7D_UPDATE_RELEASE_ELV_TRUE: u32 = 1;

pub(super) fn release_elv(generation: Generation) -> u32 {
    match generation {
        Generation::Ampere => NVC67D_UPDATE_RELEASE_ELV_TRUE,
        Generation::Blackwell => NVCA7D_UPDATE_RELEASE_ELV_TRUE,
    }
}
const OUTPUT_SCALER_TAPS_2: u32 = 0x11;
const PIXEL_CLOCK_CFG_DEFAULT: u32 = 0;

// source: clc67d.h:153,185–186; clca7d.h:153,185–186
const NVC67D_SET_INTERLOCK_FLAGS: u32 = 0x0218;
const NVC67D_SET_WINDOW_INTERLOCK_FLAGS: u32 = 0x021c;
const NVCA7D_SET_INTERLOCK_FLAGS: u32 = 0x0218;
const NVCA7D_SET_WINDOW_INTERLOCK_FLAGS: u32 = 0x021c;

pub(super) fn window_interlock(generation: Generation, window: u8) -> Option<[u32; 4]> {
    Some(interlock(generation, 1u32.checked_shl(u32::from(window))?))
}

pub(super) fn interlock(generation: Generation, window_mask: u32) -> [u32; 4] {
    let (flags, windows) = match generation {
        Generation::Ampere => (
            NVC67D_SET_INTERLOCK_FLAGS,
            NVC67D_SET_WINDOW_INTERLOCK_FLAGS,
        ),
        Generation::Blackwell => (
            NVCA7D_SET_INTERLOCK_FLAGS,
            NVCA7D_SET_WINDOW_INTERLOCK_FLAGS,
        ),
    };
    // No cursor or immediate participants.
    [header(flags), 0, header(windows), window_mask]
}

fn push(out: &mut [u32], n: &mut usize, method: u32, value: u32) -> Result<(), EncodeError> {
    let pair = out.get_mut(*n..*n + 2).ok_or(EncodeError::BufferTooSmall)?;
    pair[0] = header(method);
    pair[1] = value;
    *n += 2;
    Ok(())
}

fn xy15(x: u16, y: u16) -> u32 {
    (((y as u32) & 0x7fff) << 16) | ((x as u32) & 0x7fff)
}
fn xy16(x: u16, y: u16) -> u32 {
    ((y as u32) << 16) | x as u32
}

/// Emits one ordered modeset packet. `window_format_usage_bounds`, protocol, and control
/// payloads must come from a verified mode/output setup; the encoder rejects unknown protocol
/// and scaler enum values instead of constructing guessed values.
pub fn encode_core_modeset(out: &mut [u32], mode: &CoreModeset) -> Result<usize, EncodeError> {
    let is_blackwell = mode.generation == Generation::Blackwell;
    let words_needed = if is_blackwell { 44 } else { 40 };
    if out.len() < words_needed {
        return Err(EncodeError::BufferTooSmall);
    }
    if mode.head >= 8 {
        return Err(EncodeError::InvalidHead);
    }
    if mode.window >= 32 {
        return Err(EncodeError::InvalidWindow);
    }
    if !matches!(mode.sor_protocol, 0x0 | 0x1 | 0x2 | 0x5 | 0x8 | 0x9 | 0xc) {
        return Err(EncodeError::InvalidProtocol);
    }
    if mode.output_scaler != OUTPUT_SCALER_TAPS_2 && mode.output_scaler != 0x44 {
        return Err(EncodeError::InvalidScaler);
    }
    let t = mode.timing;
    if t.active_width == 0
        || t.active_height == 0
        || t.total_width == 0
        || t.total_height == 0
        || t.total_width > 0x7fff
        || t.total_height > 0x7fff
        || t.h_sync_end > 0x7fff
        || t.v_sync_end > 0x7fff
        || t.h_blank_end > 0x7fff
        || t.v_blank_end > 0x7fff
        || t.h_blank_start > 0x7fff
        || t.v_blank_start > 0x7fff
        || t.active_width > 0x7fff
        || t.active_height > 0x7fff
        || t.pixel_clock_khz == 0
    {
        return Err(EncodeError::InvalidTiming);
    }
    let pclk_hz = (t.pixel_clock_khz as u64)
        .checked_mul(1000)
        .ok_or(EncodeError::InvalidPixelClock)?;
    if pclk_hz >> 35 != 0 || (!is_blackwell && pclk_hz >> 31 != 0) {
        return Err(EncodeError::InvalidPixelClock);
    }
    let head_base = HEAD_BASE
        + mode.head as u32
            * if is_blackwell {
                HEAD_STRIDE_BLACKWELL
            } else {
                HEAD_STRIDE_AMPERE
            };
    let sor_method = SOR_CONTROL_BASE + mode.sor as u32 * SOR_STRIDE;
    let win_base = WINDOW_CONTROL_BASE + mode.window as u32 * WINDOW_STRIDE;
    if sor_method > 0xfffc || win_base + WINDOW_USAGE_BOUNDS_ADD > 0xfffc {
        return Err(EncodeError::InvalidMethodValue);
    }
    let mut n = 0;

    // source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:encode_core_modeset, CoreEncoder::set_sor_control
    let owner_mask = 1u32 << mode.head;
    push(
        out,
        &mut n,
        sor_method,
        ((mode.sor_protocol as u32 & 0xf) << 8) | owner_mask,
    )?;
    // source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:CoreEncoder::set_window_owner, set_window_usage_bounds
    push(out, &mut n, win_base, mode.head as u32 & 0xf)?;
    push(
        out,
        &mut n,
        win_base + WINDOW_FORMAT_BOUNDS_ADD,
        mode.window_format_usage_bounds,
    )?;
    push(
        out,
        &mut n,
        win_base + WINDOW_USAGE_BOUNDS_ADD,
        mode.window_usage_bounds,
    )?;
    // source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:encode_core_modeset; HEAD_SET_DISPLAY_ID_0, HEAD_SET_CONTROL_OR, HEAD_SET_CONTROL
    push(out, &mut n, head_base + HEAD_DISPLAY_ID, mode.display_id)?;
    push(out, &mut n, head_base + HEAD_CONTROL_OR, mode.control_or)?;
    push(out, &mut n, head_base + HEAD_CONTROL, mode.head_control)?;
    // source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:encode_core_modeset; HEAD_SET_RASTER_*
    push(
        out,
        &mut n,
        head_base + HEAD_RASTER_SIZE,
        xy15(t.total_width, t.total_height),
    )?;
    push(
        out,
        &mut n,
        head_base + HEAD_RASTER_SYNC_END,
        xy15(t.h_sync_end, t.v_sync_end),
    )?;
    push(
        out,
        &mut n,
        head_base + HEAD_RASTER_BLANK_END,
        xy15(t.h_blank_end, t.v_blank_end),
    )?;
    push(
        out,
        &mut n,
        head_base + HEAD_RASTER_BLANK_START,
        xy15(t.h_blank_start, t.v_blank_start),
    )?;
    // source: clc67d.h:838–841; clca7d.h:989–992
    // Neither class defines a raster write at head + 0x74.
    // source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:CoreEncoder::set_head_pixel_clock, split_pclk_hz
    let lo = (pclk_hz as u32) & 0x7fff_ffff;
    let hi = (pclk_hz >> 31) as u32 & 0xf;
    push(out, &mut n, head_base + HEAD_PIXEL_CLOCK, lo)?;
    if is_blackwell {
        push(out, &mut n, head_base + HEAD_PIXEL_CLOCK_HI, hi)?;
    }
    push(
        out,
        &mut n,
        head_base + HEAD_PIXEL_CLOCK_CFG,
        PIXEL_CLOCK_CFG_DEFAULT,
    )?;
    push(out, &mut n, head_base + HEAD_PIXEL_CLOCK_MAX, lo)?;
    if is_blackwell {
        push(out, &mut n, head_base + HEAD_PIXEL_CLOCK_MAX_HI, hi)?;
    }
    // source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:encode_core_modeset; output scaler and viewport methods
    push(
        out,
        &mut n,
        head_base + HEAD_OUTPUT_SCALER,
        mode.output_scaler,
    )?;
    push(out, &mut n, head_base + HEAD_VIEWPORT_POINT_IN, 0)?;
    push(
        out,
        &mut n,
        head_base + HEAD_VIEWPORT_SIZE_IN,
        xy15(t.active_width, t.active_height),
    )?;
    push(
        out,
        &mut n,
        head_base + HEAD_VIEWPORT_SIZE_OUT,
        xy15(t.active_width, t.active_height),
    )?;
    push(
        out,
        &mut n,
        head_base + HEAD_VIEWPORT_POINT_OUT_ADJUST,
        xy16(mode.output_adjust_x, mode.output_adjust_y),
    )?;
    // source: nvdriver/src/nvidia/src/gpu/nvdisp_pushbuf.rs:CoreEncoder::update
    let update = if is_blackwell {
        NVCA7D_UPDATE
    } else {
        NVC67D_UPDATE
    };
    push(out, &mut n, update, mode.update_flags)?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hdr(m: u32) -> u32 {
        (1 << 18) | (m & 0xfffc)
    }
    fn sample(generation: Generation) -> CoreModeset {
        CoreModeset {
            generation,
            head: 1,
            sor: 2,
            sor_protocol: 8,
            display_id: 4,
            window: 2,
            window_format_usage_bounds: u32::MAX,
            window_usage_bounds: 0x0012_0000,
            control_or: 0x41,
            head_control: 0,
            output_scaler: 0x11,
            output_adjust_x: 0,
            output_adjust_y: 0,
            update_flags: 1,
            timing: RasterTiming {
                active_width: 3840,
                active_height: 2160,
                total_width: 4400,
                total_height: 2250,
                h_sync_end: 88,
                v_sync_end: 10,
                h_blank_end: 384,
                v_blank_end: 82,
                h_blank_start: 4224,
                v_blank_start: 2242,
                pixel_clock_khz: 594_000,
            },
        }
    }
    #[test]
    fn push_and_encode_fail_closed_on_short_buffer() {
        // [V] A one-word buffer rejects the pair without advancing the cursor.
        let mut out = [0u32; 1];
        let mut n = 0usize;
        assert_eq!(
            push(&mut out, &mut n, 0x10, 1),
            Err(EncodeError::BufferTooSmall)
        );
        assert_eq!(n, 0);
        let mut short = [0u32; 39];
        assert_eq!(
            encode_core_modeset(&mut short, &sample(Generation::Ampere)),
            Err(EncodeError::BufferTooSmall)
        );
    }

    #[test]
    fn ampere_packet_matches_sibling_oracle_golden_vector() {
        let mut out = [0; 40];
        let n = encode_core_modeset(&mut out, &sample(Generation::Ampere)).unwrap();
        assert_eq!(n, 40);
        assert_eq!(
            out,
            [
                hdr(0x340),
                0x802,
                hdr(0x1100),
                1,
                hdr(0x1104),
                u32::MAX,
                hdr(0x1110),
                0x120000,
                hdr(0x2420),
                4,
                hdr(0x2404),
                0x41,
                hdr(0x2408),
                0,
                hdr(0x2464),
                0x08ca_1130,
                hdr(0x2468),
                0x000a_0058,
                hdr(0x246c),
                0x0052_0180,
                hdr(0x2470),
                0x08c2_1080,
                hdr(0x240c),
                594_000_000,
                hdr(0x241c),
                0,
                hdr(0x2428),
                594_000_000,
                hdr(0x2414),
                0x11,
                hdr(0x2448),
                0,
                hdr(0x244c),
                0x0870_0f00,
                hdr(0x2458),
                0x0870_0f00,
                hdr(0x245c),
                0,
                hdr(0x200),
                1,
            ]
        );
    }
    #[test]
    fn blackwell_uses_c9_stride_and_clock_hi_methods() {
        let mut mode = sample(Generation::Blackwell);
        mode.timing.pixel_clock_khz = 2_400_000;
        let mut out = [0; 44];
        let n = encode_core_modeset(&mut out, &mode).unwrap();
        assert_eq!(n, 44);
        assert_eq!(
            &out[..8],
            &[
                hdr(0x340),
                0x802,
                hdr(0x1100),
                1,
                hdr(0x1104),
                u32::MAX,
                hdr(0x1110),
                0x120000
            ]
        );
        assert_eq!(
            &out[8..14],
            &[hdr(0x2820), 4, hdr(0x2804), 0x41, hdr(0x2808), 0]
        );
        assert_eq!(
            &out[22..32],
            &[
                hdr(0x280c),
                2_400_000_000u32 & 0x7fff_ffff,
                hdr(0x28c0),
                1,
                hdr(0x281c),
                0,
                hdr(0x2828),
                2_400_000_000u32 & 0x7fff_ffff,
                hdr(0x28c4),
                1
            ]
        );
        assert_eq!(&out[42..], &[hdr(0x200), 1]);
    }
    #[test]
    fn invalid_modes_and_small_buffers_fail_without_writing() {
        let mode = sample(Generation::Ampere);
        let mut short = [0xdead_beef; 39];
        assert_eq!(
            encode_core_modeset(&mut short, &mode),
            Err(EncodeError::BufferTooSmall)
        );
        assert!(short.iter().all(|x| *x == 0xdead_beef));
        let mut invalid = mode;
        invalid.sor_protocol = 3;
        let mut out = [0xdead_beef; 40];
        assert_eq!(
            encode_core_modeset(&mut out, &invalid),
            Err(EncodeError::InvalidProtocol)
        );
        assert!(out.iter().all(|x| *x == 0xdead_beef));
    }
}

/// Rate of an already trained legacy DisplayPort link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DpRate {
    Rbr,
    Hbr2,
    Hbr3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TrainedDpLink {
    pub rate: DpRate,
    pub lanes: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstModeError {
    InvalidEdid,
    UnsupportedTiming,
    InsufficientLink,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FirstDpMode {
    pub timing: RasterTiming,
    pub hsync_negative: bool,
    pub vsync_negative: bool,
}

impl FirstDpMode {
    /// Decode the first preferred DTD from the checksum-validated EDID base block.
    /// Scope is the recorded 148.50 MHz 1080p60 progressive first-pixel mode.
    pub fn from_edid(base: &[u8], link: TrainedDpLink) -> Result<Self, FirstModeError> {
        let base = base
            .first_chunk::<128>()
            .ok_or(FirstModeError::InvalidEdid)?;
        if base[..8] != [0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]
            || base.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) != 0
            || base[24] & 2 == 0
        {
            return Err(FirstModeError::InvalidEdid);
        }
        // VESA E-EDID base block DTD at byte 54. Accept progressive separate sync.
        let dtd = &base[54..72];
        if dtd[17] & 0x98 != 0x18 || dtd[15] != 0 || dtd[16] != 0 {
            return Err(FirstModeError::UnsupportedTiming);
        }
        let pixel_clock_khz = u32::from(u16::from_le_bytes([dtd[0], dtd[1]])) * 10;
        let width = u16::from(dtd[2]) | (u16::from(dtd[4] & 0xf0) << 4);
        let height = u16::from(dtd[5]) | (u16::from(dtd[7] & 0xf0) << 4);
        let h_blank = u16::from(dtd[3]) | (u16::from(dtd[4] & 0x0f) << 8);
        let v_blank = u16::from(dtd[6]) | (u16::from(dtd[7] & 0x0f) << 8);
        let h_front = u16::from(dtd[8]) | (u16::from(dtd[11] & 0xc0) << 2);
        let h_sync = u16::from(dtd[9]) | (u16::from(dtd[11] & 0x30) << 4);
        let v_front = u16::from(dtd[10] >> 4) | (u16::from(dtd[11] & 0x0c) << 2);
        let v_sync = u16::from(dtd[10] & 0x0f) | (u16::from(dtd[11] & 3) << 4);
        let total_width = width + h_blank;
        let total_height = height + v_blank;
        if (width, height, pixel_clock_khz) != (1920, 1080, 148_500)
            || (total_width, total_height) != (2200, 1125)
        {
            return Err(FirstModeError::UnsupportedTiming);
        }
        let (h_sync_end, h_blank_end, h_blank_start) =
            raster_axis(width, h_blank, h_front, h_sync)?;
        let (v_sync_end, v_blank_end, v_blank_start) =
            raster_axis(height, v_blank, v_front, v_sync)?;
        validate_dp_payload(pixel_clock_khz, link)?;
        Ok(Self {
            timing: RasterTiming {
                active_width: width,
                active_height: height,
                total_width,
                total_height,
                h_sync_end,
                v_sync_end,
                h_blank_end,
                v_blank_end,
                h_blank_start,
                v_blank_start,
                pixel_clock_khz,
            },
            hsync_negative: dtd[17] & 2 == 0,
            vsync_negative: dtd[17] & 4 == 0,
        })
    }

    /// Preserve independently read back 1280×800 head timing. A 1280×800
    /// firmware Window alone cannot attest that the head has this timing.
    pub fn inherited_1280x800(self, link: TrainedDpLink) -> Result<Self, FirstModeError> {
        let t = self.timing;
        if (t.active_width, t.active_height) != (1280, 800)
            || !valid_inherited_axis(
                t.active_width,
                t.total_width,
                t.h_sync_end,
                t.h_blank_end,
                t.h_blank_start,
            )
            || !valid_inherited_axis(
                t.active_height,
                t.total_height,
                t.v_sync_end,
                t.v_blank_end,
                t.v_blank_start,
            )
            || t.pixel_clock_khz == 0
        {
            return Err(FirstModeError::UnsupportedTiming);
        }
        validate_dp_payload(t.pixel_clock_khz, link)?;
        Ok(self)
    }
}

fn valid_inherited_axis(
    active: u16,
    total: u16,
    sync_end: u16,
    blank_end: u16,
    blank_start: u16,
) -> bool {
    sync_end <= blank_end
        && blank_start < total
        && blank_start.checked_sub(blank_end) == Some(active)
}

fn raster_axis(
    active: u16,
    blank: u16,
    front: u16,
    sync: u16,
) -> Result<(u16, u16, u16), FirstModeError> {
    // source: nvkms-evo.c:6081–6115. The hardware adds one to the position fields.
    let after_front = blank
        .checked_sub(front)
        .filter(|blank| *blank >= sync && sync > 0)
        .ok_or(FirstModeError::UnsupportedTiming)?;
    Ok((sync - 1, after_front - 1, active + after_front - 1))
}

// source: ctrl0073dp.h:517,523. Legacy DP link rate units are 270 Mbit/s.
const NV0073_CTRL_DP_DATA_SET_LINK_BW_1_62GBPS: u32 = 0x06;
const NV0073_CTRL_DP_DATA_SET_LINK_BW_5_40GBPS: u32 = 0x14;
const NV0073_CTRL_DP_DATA_SET_LINK_BW_8_10GBPS: u32 = 0x1e;

fn validate_dp_payload(clock_khz: u32, link: TrainedDpLink) -> Result<(), FirstModeError> {
    // source: ctrl0073dp.h:517,523–524 (RBR/HBR2/HBR3). Legacy DP uses 8b/10b.
    let rate = match link.rate {
        DpRate::Rbr => NV0073_CTRL_DP_DATA_SET_LINK_BW_1_62GBPS,
        DpRate::Hbr2 => NV0073_CTRL_DP_DATA_SET_LINK_BW_5_40GBPS,
        DpRate::Hbr3 => NV0073_CTRL_DP_DATA_SET_LINK_BW_8_10GBPS,
    };
    let raw_kbps = u64::from(rate) * 270_000;
    if !matches!(link.lanes, 1 | 2 | 4)
        || u64::from(clock_khz) * 24 > raw_kbps * u64::from(link.lanes) * 8 / 10
    {
        return Err(FirstModeError::InsufficientLink);
    }
    Ok(())
}

/// CPU-side XRGB8888 test rows. The caller owns upload, tiling and producer fences.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TestPattern {
    Vertical,
    Horizontal,
}

impl TestPattern {
    pub fn fill_row(
        self,
        mode: &RasterTiming,
        y: u16,
        x: u16,
        pixels: &mut [u32],
    ) -> Result<(), FirstModeError> {
        if y >= mode.active_height
            || usize::from(x).saturating_add(pixels.len()) > usize::from(mode.active_width)
        {
            return Err(FirstModeError::UnsupportedTiming);
        }
        for (i, pixel) in pixels.iter_mut().enumerate() {
            *pixel = match self {
                Self::Vertical if usize::from(x) + i < usize::from(mode.active_width) / 2 => {
                    0x00ff_0000
                }
                Self::Vertical => 0x0000_00ff,
                Self::Horizontal if y < mode.active_height / 2 => 0x0000_ff00,
                Self::Horizontal => 0x00ff_ffff,
            };
        }
        Ok(())
    }
}

#[cfg(test)]
mod boundary_tests {
    use super::*;

    fn sample(generation: Generation) -> CoreModeset {
        CoreModeset {
            generation,
            head: 1,
            sor: 2,
            sor_protocol: 8,
            display_id: 4,
            window: 2,
            window_format_usage_bounds: u32::MAX,
            window_usage_bounds: 0x0012_0000,
            control_or: 0x41,
            head_control: 0,
            output_scaler: 0x11,
            output_adjust_x: 0,
            output_adjust_y: 0,
            update_flags: 1,
            timing: RasterTiming {
                active_width: 1920,
                active_height: 1080,
                total_width: 2200,
                total_height: 1125,
                h_sync_end: 43,
                v_sync_end: 4,
                h_blank_end: 191,
                v_blank_end: 40,
                h_blank_start: 2111,
                v_blank_start: 1120,
                pixel_clock_khz: 148_500,
            },
        }
    }

    fn method_value(words: &[u32], method: u32) -> Option<u32> {
        let pairs = words.as_chunks::<2>().0;
        for pair in pairs {
            let [hdr, val] = *pair;
            if hdr & 0x3ffc == method & 0x3ffc {
                return Some(val);
            }
        }
        None
    }

    #[test]
    fn header_contract_matches_open_c67d_and_ca7d_fields() {
        // [A] open-gpu-doc/classes/display/clc67d.h:59-66 (MIT):
        // DMA_OPCODE_METHOD 31:29=0, METHOD_COUNT 27:18, METHOD_OFFSET
        // 13:2. clca7d.h:59-66: same except METHOD_OFFSET 15:2.
        // Header = count one at bit 18 | byte offset within the field.
        assert_eq!(header(0x0200), (1 << 18) | 0x0200);
        assert_eq!(header(0x0341), (1 << 18) | 0x0340); // low bits masked
        assert_eq!(header(0x5800), (1 << 18) | 0x5800);
        for method in [0u32, 0x200, 0x340, 0x3ffc, 0x4000, 0xfffc] {
            let h = header(method);
            assert_eq!(h >> 29, 0, "METHOD opcode clc67d.h:59");
            assert_eq!((h >> 18) & 0x3ff, 1, "count one clc67d.h:64");
            assert_eq!(h & 0xfffc, method & 0xfffc);
            assert_eq!(h & 0x3, 0);
        }
        // Every valid (head, window, SOR) Core packet keeps each header's
        // offset inside the class field: C67D 13:2 / CA7D 15:2.
        for generation in [Generation::Ampere, Generation::Blackwell] {
            let is_blackwell = generation == Generation::Blackwell;
            let words_needed = if is_blackwell { 44 } else { 40 };
            for head in 0..8u8 {
                for window in 0..32u8 {
                    for sor in [0u8, 1, 7, 15, 255] {
                        let mut mode = sample(generation);
                        mode.head = head;
                        mode.window = window;
                        mode.sor = sor;
                        let mut out = [0xdead_beefu32; 64];
                        let n = match encode_core_modeset(&mut out, &mode) {
                            Ok(n) => n,
                            Err(e) => panic!("unexpected encode error {e:?}"),
                        };
                        assert_eq!(n, words_needed);
                        let pairs = out.get(..n).unwrap_or(&[]).as_chunks::<2>().0;
                        for pair in pairs {
                            let [hdr, _value] = *pair;
                            assert_eq!(hdr >> 29, 0);
                            assert_eq!((hdr >> 18) & 0x3ff, 1);
                            let allowed = (1u32 << 18) | if is_blackwell { 0xfffc } else { 0x3ffc };
                            assert_eq!(
                                hdr & !allowed,
                                0,
                                "reserved/out-of-field header bits gen={generation:?} head={head} win={window} sor={sor}"
                            );
                        }
                        assert!(out
                            .get(n..)
                            .is_some_and(|tail| tail.iter().all(|&w| w == 0xdead_beef)));
                    }
                }
            }
            for window in 0..32u8 {
                let expected_mask = 1u32.checked_shl(u32::from(window));
                assert!(expected_mask.is_some());
                let Some(interlock_words) = window_interlock(generation, window) else {
                    panic!("valid window {window} returned None");
                };
                assert_eq!(interlock_words.len(), 4);
                assert_eq!(interlock_words.last().copied(), expected_mask);
            }
            assert_eq!(window_interlock(generation, 32), None);
            assert_eq!(window_interlock(generation, 255), None);
        }
    }

    fn assert_encode_err(mode: &CoreModeset, expected: EncodeError) {
        let mut out = [0xdead_beefu32; 64];
        assert_eq!(encode_core_modeset(&mut out, mode), Err(expected));
        assert!(out.iter().all(|&w| w == 0xdead_beef));
    }

    #[test]
    fn invalid_fields_fail_closed_without_writing() {
        let base = sample(Generation::Ampere);
        for head in [8u8, 9, 255] {
            assert_encode_err(&CoreModeset { head, ..base }, EncodeError::InvalidHead);
        }
        for window in [32u8, 33, 255] {
            assert_encode_err(&CoreModeset { window, ..base }, EncodeError::InvalidWindow);
        }
        for protocol in [3u8, 4, 6, 7, 10, 11, 13, 14, 15, 16, 255] {
            assert_encode_err(
                &CoreModeset {
                    sor_protocol: protocol,
                    ..base
                },
                EncodeError::InvalidProtocol,
            );
        }
        for scaler in [0u32, 0x10, 0x12, 0x43, 0x45, u32::MAX] {
            assert_encode_err(
                &CoreModeset {
                    output_scaler: scaler,
                    ..base
                },
                EncodeError::InvalidScaler,
            );
        }
        let b = base.timing;
        let invalid_timings = [
            RasterTiming {
                active_width: 0,
                ..b
            },
            RasterTiming {
                active_height: 0,
                ..b
            },
            RasterTiming {
                total_width: 0,
                ..b
            },
            RasterTiming {
                total_height: 0,
                ..b
            },
            RasterTiming {
                active_width: 0x8000,
                ..b
            },
            RasterTiming {
                active_height: 0x8000,
                ..b
            },
            RasterTiming {
                total_width: 0x8000,
                ..b
            },
            RasterTiming {
                total_height: 0x8000,
                ..b
            },
            RasterTiming {
                h_sync_end: 0x8000,
                ..b
            },
            RasterTiming {
                v_sync_end: 0x8000,
                ..b
            },
            RasterTiming {
                h_blank_end: 0x8000,
                ..b
            },
            RasterTiming {
                v_blank_end: 0x8000,
                ..b
            },
            RasterTiming {
                h_blank_start: 0x8000,
                ..b
            },
            RasterTiming {
                v_blank_start: 0x8000,
                ..b
            },
            RasterTiming {
                pixel_clock_khz: 0,
                ..b
            },
        ];
        for timing in invalid_timings {
            assert_encode_err(&CoreModeset { timing, ..base }, EncodeError::InvalidTiming);
        }
        // Open class limit: C67D low clock is < 2^31 Hz; CA7D adds
        // 4 high bits (31-bit low + 4-bit high split, clca7d.h:989-992).
        let mut a = sample(Generation::Ampere);
        a.timing.pixel_clock_khz = 2_147_484;
        assert_encode_err(&a, EncodeError::InvalidPixelClock);
        let mut bw = sample(Generation::Blackwell);
        bw.timing.pixel_clock_khz = 34_359_739;
        assert_encode_err(&bw, EncodeError::InvalidPixelClock);
        let mut huge = sample(Generation::Blackwell);
        huge.timing.pixel_clock_khz = u32::MAX;
        assert_encode_err(&huge, EncodeError::InvalidPixelClock);
    }

    #[test]
    fn pixel_clock_split_exact_boundaries() {
        // [A] clc67d.h/clca7d.h: 31-bit low + 4-bit high split for CA7D;
        // C67D accepts only clocks < 2^31 Hz (clc67d.h:691, clca7d.h:989).
        let mut amax = sample(Generation::Ampere);
        amax.head = 1;
        amax.timing.pixel_clock_khz = 2_147_483;
        let mut out = [0u32; 40];
        let n = match encode_core_modeset(&mut out, &amax) {
            Ok(n) => n,
            Err(e) => panic!("ampere max clock rejected: {e:?}"),
        };
        let pclk_hz = 2_147_483u64 * 1000;
        let want_lo = (pclk_hz as u32) & 0x7fff_ffff;
        let base = 0x2000 + 0x400;
        assert_eq!(method_value(&out[..n], base + 0x00c), Some(want_lo));
        assert_eq!(method_value(&out[..n], base + 0x028), Some(want_lo));
        assert_eq!(method_value(&out[..n], base + 0x01c), Some(0));

        let mut bmax = sample(Generation::Blackwell);
        bmax.head = 7;
        bmax.timing.pixel_clock_khz = 34_359_738;
        let mut outb = [0u32; 44];
        let nb = match encode_core_modeset(&mut outb, &bmax) {
            Ok(n) => n,
            Err(e) => panic!("blackwell max clock rejected: {e:?}"),
        };
        let pb = 34_359_738u64 * 1000;
        let expected_lo = (pb as u32) & 0x7fff_ffff;
        let expected_hi = ((pb >> 31) & 0xf) as u32;
        let baseb = 0x2000 + 7 * 0x800;
        assert_eq!(method_value(&outb[..nb], baseb + 0x00c), Some(expected_lo));
        assert_eq!(method_value(&outb[..nb], baseb + 0x0c0), Some(expected_hi));
        assert_eq!(method_value(&outb[..nb], baseb + 0x028), Some(expected_lo));
        assert_eq!(method_value(&outb[..nb], baseb + 0x0c4), Some(expected_hi));
    }

    const HBR2: TrainedDpLink = TrainedDpLink {
        rate: DpRate::Hbr2,
        lanes: 1,
    };
    const RBR4: TrainedDpLink = TrainedDpLink {
        rate: DpRate::Rbr,
        lanes: 4,
    };

    fn edid_1080p60(dtd_flags: u8) -> [u8; 128] {
        // [A] VESA E-EDID 1.4 base block layout (header, checksum, DTD at
        // byte 54) already used by edid.rs tests.
        let mut e = [0u8; 128];
        e[..8].copy_from_slice(&[0, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0]);
        e[24] = 2;
        e[54..72].copy_from_slice(&[
            0x02, 0x3a, 0x80, 0x18, 0x71, 0x38, 0x2d, 0x40, 0x58, 0x2c, 0x45, 0, 0, 0, 0, 0, 0,
            dtd_flags,
        ]);
        let sum = e[..127].iter().fold(0u8, |acc, b| acc.wrapping_add(*b));
        e[127] = 0u8.wrapping_sub(sum);
        e
    }

    #[test]
    fn first_dp_mode_edid_boundaries_and_link_budget() {
        // [A] VESA E-EDID DTD at byte 54; raster Axis conversion per
        // nvkms-evo.c:6081-6115 (hardware adds one to position fields).
        let edid = edid_1080p60(0x1e);
        let mode = match FirstDpMode::from_edid(&edid, HBR2) {
            Ok(m) => m,
            Err(e) => panic!("valid EDID rejected: {e:?}"),
        };
        assert_eq!(mode.timing.active_width, 1920);
        assert_eq!(mode.timing.active_height, 1080);
        assert_eq!(mode.timing.total_width, 2200);
        assert_eq!(mode.timing.total_height, 1125);
        assert_eq!(mode.timing.h_sync_end, 43);
        assert_eq!(mode.timing.v_sync_end, 4);
        assert_eq!(mode.timing.h_blank_end, 191);
        assert_eq!(mode.timing.v_blank_end, 40);
        assert_eq!(mode.timing.h_blank_start, 2111);
        assert_eq!(mode.timing.v_blank_start, 1120);
        assert_eq!(mode.timing.pixel_clock_khz, 148_500);
        assert!(!mode.hsync_negative && !mode.vsync_negative);

        // Sync polarity bits in DTD byte 17: positive bit set => not negative.
        for (flags, hneg, vneg) in [
            (0x18u8, true, true),
            (0x1au8, false, true),
            (0x1cu8, true, false),
            (0x1eu8, false, false),
        ] {
            let e = edid_1080p60(flags);
            let m = match FirstDpMode::from_edid(&e, HBR2) {
                Ok(m) => m,
                Err(err) => panic!("flags {flags:#x} rejected: {err:?}"),
            };
            assert_eq!(m.hsync_negative, hneg, "flags {flags:#x}");
            assert_eq!(m.vsync_negative, vneg, "flags {flags:#x}");
        }
        // Every truncation below the 128-byte base block fails closed.
        for len in 0..128 {
            assert_eq!(
                FirstDpMode::from_edid(&edid[..len], HBR2),
                Err(FirstModeError::InvalidEdid),
                "len {len}"
            );
        }
        let mut bad = edid;
        bad[0] = 1;
        assert_eq!(
            FirstDpMode::from_edid(&bad, HBR2),
            Err(FirstModeError::InvalidEdid)
        );
        let mut bad_sum = edid;
        bad_sum[127] = bad_sum[127].wrapping_add(1);
        assert_eq!(
            FirstDpMode::from_edid(&bad_sum, HBR2),
            Err(FirstModeError::InvalidEdid)
        );
        // Unsupported timing/DTD shapes fail closed as UnsupportedTiming.
        for (mutator, name) in [
            (0u8, "clock"),
            (1, "interlace"),
            (2, "width"),
            (3, "hblank"),
            (4, "vblank"),
        ] {
            let mut e = edid;
            match mutator {
                0 => e[54] = 0x03,
                1 => e[71] = 0x9e,
                2 => e[56] = 0x70,
                3 => e[57] = 0x00,
                _ => e[60] = 0x00,
            }
            // Re-fix the base checksum so the DTD semantic check is reached.
            let sum = e[..127].iter().fold(0u8, |acc, b| acc.wrapping_add(*b));
            e[127] = 0u8.wrapping_sub(sum);
            assert_eq!(
                FirstDpMode::from_edid(&e, HBR2),
                Err(FirstModeError::UnsupportedTiming),
                "case {name}"
            );
        }
        // Link budget: 1920x1080x24 = 3564 Mbps required with M=8/10.
        assert_eq!(FirstDpMode::from_edid(&edid, HBR2), Ok(mode));
        assert!(FirstDpMode::from_edid(&edid, RBR4).is_ok());
        for bad_link in [
            TrainedDpLink {
                rate: DpRate::Rbr,
                lanes: 2,
            },
            TrainedDpLink {
                rate: DpRate::Hbr2,
                lanes: 0,
            },
            TrainedDpLink {
                rate: DpRate::Hbr2,
                lanes: 3,
            },
            TrainedDpLink {
                rate: DpRate::Hbr2,
                lanes: 5,
            },
        ] {
            assert_eq!(
                FirstDpMode::from_edid(&edid, bad_link),
                Err(FirstModeError::InsufficientLink),
                "link {bad_link:?}"
            );
        }
        // inherited_1280x800: valid fallback + every axis/link refusal.
        let valid = FirstDpMode {
            timing: RasterTiming {
                active_width: 1280,
                active_height: 800,
                total_width: 1440,
                total_height: 823,
                h_sync_end: 31,
                v_sync_end: 5,
                h_blank_end: 111,
                v_blank_end: 19,
                h_blank_start: 1391,
                v_blank_start: 819,
                pixel_clock_khz: 71_107,
            },
            hsync_negative: false,
            vsync_negative: false,
        };
        assert_eq!(valid.inherited_1280x800(RBR4), Ok(valid));
        assert_eq!(
            valid.inherited_1280x800(TrainedDpLink {
                rate: DpRate::Rbr,
                lanes: 1
            }),
            Err(FirstModeError::InsufficientLink)
        );
        for bad_mode in [
            FirstDpMode {
                timing: RasterTiming {
                    active_width: 1281,
                    ..valid.timing
                },
                ..valid
            },
            FirstDpMode {
                timing: RasterTiming {
                    active_height: 801,
                    ..valid.timing
                },
                ..valid
            },
            FirstDpMode {
                timing: RasterTiming {
                    total_width: 1391,
                    ..valid.timing
                },
                ..valid
            },
            FirstDpMode {
                timing: RasterTiming {
                    h_sync_end: 112,
                    ..valid.timing
                },
                ..valid
            },
            FirstDpMode {
                timing: RasterTiming {
                    v_blank_end: 20,
                    ..valid.timing
                },
                ..valid
            },
            FirstDpMode {
                timing: RasterTiming {
                    pixel_clock_khz: 0,
                    ..valid.timing
                },
                ..valid
            },
        ] {
            assert_eq!(
                bad_mode.inherited_1280x800(RBR4),
                Err(FirstModeError::UnsupportedTiming)
            );
        }
    }

    #[test]
    fn test_pattern_fill_row_boundaries() {
        // [V] CPU XRGB8888 test rows: vertical splits at active_width/2
        // (left red 0x00ff0000, right blue 0x000000ff), horizontal at
        // active_height/2 (top green 0x0000ff00, bottom white 0x00ffffff).
        let mut timing = sample(Generation::Ampere).timing;
        timing.active_width = 5;
        timing.active_height = 4;
        let mut row = [0u32; 5];
        assert_eq!(
            TestPattern::Vertical.fill_row(&timing, 0, 0, &mut row),
            Ok(())
        );
        assert_eq!(
            row,
            [
                0x00ff_0000,
                0x00ff_0000,
                0x0000_00ff,
                0x0000_00ff,
                0x0000_00ff
            ]
        );
        for (y, want) in [
            (0u16, 0x0000_ff00u32),
            (1, 0x0000_ff00),
            (2, 0x00ff_ffff),
            (3, 0x00ff_ffff),
        ] {
            let mut r = [0u32; 5];
            assert_eq!(
                TestPattern::Horizontal.fill_row(&timing, y, 0, &mut r),
                Ok(())
            );
            assert!(r.iter().all(|&p| p == want), "y={y}");
        }
        // Bounds fail closed before writing anything, including u16::MAX x.
        let mut untouched = [0xdead_beefu32; 4];
        assert_eq!(
            TestPattern::Vertical.fill_row(&timing, 4, 0, &mut untouched),
            Err(FirstModeError::UnsupportedTiming)
        );
        assert!(untouched.iter().all(|&p| p == 0xdead_beef));
        assert_eq!(
            TestPattern::Horizontal.fill_row(&timing, 0, 4, &mut untouched[..2]),
            Err(FirstModeError::UnsupportedTiming)
        );
        assert_eq!(
            TestPattern::Vertical.fill_row(&timing, 0, u16::MAX, &mut untouched[..1]),
            Err(FirstModeError::UnsupportedTiming)
        );
        assert!(untouched.iter().all(|&p| p == 0xdead_beef));
        // Empty slice at the right edge is a no-op (x + 0 == width).
        let mut empty: [u32; 0] = [];
        assert_eq!(
            TestPattern::Vertical.fill_row(&timing, 0, 5, &mut empty),
            Ok(())
        );
    }
}
