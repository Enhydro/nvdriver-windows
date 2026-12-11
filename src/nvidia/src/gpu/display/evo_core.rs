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
