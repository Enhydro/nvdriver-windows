use super::blend_depth::{depth_bpp, encode_depth};
use super::sampling::{format_code, pack, read_f32, read_i32, read_u32};
use super::*;

pub(super) fn clear_rt_float(color: &mut Surface<'_>, payload: &[u8]) -> Result<(), ExecError> {
    if payload.len() != 36 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let kind = read_u32(payload, 0);
    let rgba = [
        read_f32(payload, 20),
        read_f32(payload, 24),
        read_f32(payload, 28),
        read_f32(payload, 32),
    ];
    let (pixel, len, format) = encode_clear(kind, rgba)?;
    if color.format != format {
        return Err(ExecError::UnsupportedFormat);
    }
    let rect = Rect {
        x: read_i32(payload, 4),
        y: read_i32(payload, 8),
        width: read_u32(payload, 12),
        height: read_u32(payload, 16),
    };
    clear(color, rect, &pixel[..len]).map_err(ExecError::Surface)
}

pub(super) fn encode_clear(
    kind: u32,
    rgba: [f32; 4],
) -> Result<([u8; 4], usize, Format), ExecError> {
    let unorm = |lane: usize| unorm8(rgba[lane]);
    match kind {
        0 => Ok((
            [unorm(2), unorm(1), unorm(0), unorm(3)],
            4,
            Format::B8G8R8A8,
        )),
        1 => Ok((
            [unorm(0), unorm(1), unorm(2), unorm(3)],
            4,
            Format::R8G8B8A8,
        )),
        2 => Ok(([unorm(0), 0, 0, 0], 1, Format::R8)),
        3 => Ok((
            [
                snorm8(rgba[0]) as u8,
                snorm8(rgba[1]) as u8,
                snorm8(rgba[2]) as u8,
                snorm8(rgba[3]) as u8,
            ],
            4,
            Format::R8G8B8A8,
        )),
        4 => Ok((
            [
                unorm8(linear_to_srgb(rgba[2])),
                unorm8(linear_to_srgb(rgba[1])),
                unorm8(linear_to_srgb(rgba[0])),
                unorm(3),
            ],
            4,
            Format::B8G8R8A8,
        )),
        _ => Err(ExecError::UnsupportedFormat),
    }
}

pub(super) fn round_even_positive(value: f32) -> u32 {
    if !value.is_finite() || value <= 0.0 {
        return 0;
    }
    let floor = value.floor();
    let frac = value - floor;
    let whole = floor as u32;
    if frac > 0.5 || (frac == 0.5 && !whole.is_multiple_of(2)) {
        whole.saturating_add(1)
    } else {
        whole
    }
}

pub(super) fn unorm8(value: f32) -> u8 {
    if value.is_nan() || value <= 0.0 {
        return 0;
    }
    if value >= 1.0 {
        return 255;
    }
    round_even_positive(value * 255.0).min(255) as u8
}

pub(super) fn snorm8(value: f32) -> i8 {
    if value.is_nan() {
        return 0;
    }
    if value <= -1.0 {
        return -127;
    }
    if value >= 1.0 {
        return 127;
    }
    let scaled = value * 127.0;
    let mag = round_even_positive(scaled.abs());
    let signed = if scaled < 0.0 {
        -(mag as i32)
    } else {
        mag as i32
    };
    signed.clamp(-127, 127) as i8
}

pub(super) fn linear_to_srgb(value: f32) -> f32 {
    if value.is_nan() || value <= 0.0 {
        0.0
    } else if value >= 1.0 {
        1.0
    } else if value <= 0.003_130_8 {
        12.92 * value
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

pub(super) fn clear_ds_float(
    width: u32,
    height: u32,
    depth: Option<&mut [u8]>,
    payload: &[u8],
) -> Result<(), ExecError> {
    if payload.len() != 24 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let flags = payload[16];
    let format = payload[17];
    let stencil = payload[18];
    let z = read_f32(payload, 20);
    if !matches!(flags, 1..=3)
        || !matches!(format, 1..=3)
        || (flags & 2 != 0 && format != 2)
        || !z.is_finite()
    {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let Some(depth) = depth else {
        return Ok(());
    };
    let bpp = depth_bpp(format);
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    let need = pixels
        .checked_mul(bpp)
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    if depth.len() < need {
        return Err(ExecError::Surface(SurfaceError::BufferTooSmall));
    }
    let x0 = read_i32(payload, 0).max(0) as u32;
    let y0 = read_i32(payload, 4).max(0) as u32;
    let x1 = x0.saturating_add(read_u32(payload, 8)).min(width);
    let y1 = y0.saturating_add(read_u32(payload, 12)).min(height);
    let stored = z.clamp(0.0, 1.0);
    for y in y0..y1 {
        for x in x0..x1 {
            let index = (y as usize) * (width as usize) + x as usize;
            let at = index * bpp;
            if let Some(slot) = depth.get_mut(at..at + bpp) {
                if flags & 1 != 0 {
                    encode_depth(format, slot, stored);
                }
                if flags & 2 != 0
                    && format == 2
                    && let Some(byte) = slot.get_mut(3)
                {
                    *byte = stencil;
                }
            }
        }
    }
    Ok(())
}

pub(super) fn resolve_sub(color: &mut Surface<'_>, payload: &[u8]) -> Result<(), ExecError> {
    if payload.len() != 28 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let samples = payload[24];
    if !matches!(samples, 1 | 4) {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let src = Rect {
        x: read_i32(payload, 0),
        y: read_i32(payload, 4),
        width: read_u32(payload, 8),
        height: read_u32(payload, 12),
    };
    let dst_x = read_i32(payload, 16);
    let dst_y = read_i32(payload, 20);
    if samples == 1 {
        let desc = SurfaceDesc {
            width: color.width,
            height: color.height,
            pitch_bytes: color.pitch_bytes,
            format: color.format,
            byte_offset: 0,
        };
        return copy_rect_same(color.data, desc, dst_x, dst_y, desc, src)
            .map_err(ExecError::Surface);
    }
    if !src.width.is_multiple_of(2) || !src.height.is_multiple_of(2) {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let dw = src.width / 2;
    let dh = src.height / 2;
    if rects_overlap(src, dst_x, dst_y, dw, dh) {
        return Err(ExecError::Surface(SurfaceError::Overlap));
    }
    let bpp = color.format.bytes_per_pixel() as usize;
    for y in 0..dh {
        for x in 0..dw {
            let dx = dst_x.saturating_add(x as i32);
            let dy = dst_y.saturating_add(y as i32);
            if dx < 0 || dy < 0 || dx as u32 >= color.width || dy as u32 >= color.height {
                continue;
            }
            for ch in 0..bpp {
                let mut samples = [0u8; 4];
                for (index, (ox, oy)) in [(0u32, 0u32), (1, 0), (0, 1), (1, 1)].iter().enumerate() {
                    let sx = src.x.saturating_add((x * 2 + ox) as i32);
                    let sy = src.y.saturating_add((y * 2 + oy) as i32);
                    samples[index] = pixel_byte(color, sx, sy, ch).unwrap_or(0);
                }
                let at = pixel_offset(color, dx as u32, dy as u32, ch)?;
                if let Some(slot) = color.data.get_mut(at) {
                    *slot = avg4(samples);
                }
            }
        }
    }
    Ok(())
}

pub(super) fn generate_mips(color: &mut Surface<'_>, payload: &[u8]) -> Result<(), ExecError> {
    if payload.len() != 4 || !(1..=4).contains(&payload[0]) {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let bpp = color.format.bytes_per_pixel() as usize;
    let row = (color.width as usize).saturating_mul(bpp);
    if color.pitch_bytes as usize != row {
        return Err(ExecError::UnsupportedFormat);
    }
    let mut width = color.width;
    let mut height = color.height;
    let mut src_off = 0usize;
    let mut dst_off = (width as usize)
        .checked_mul(height as usize)
        .and_then(|pixels| pixels.checked_mul(bpp))
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    for _ in 0..payload[0] {
        if width <= 1 && height <= 1 {
            break;
        }
        let dw = (width / 2).max(1);
        let dh = (height / 2).max(1);
        let bytes = (dw as usize)
            .checked_mul(dh as usize)
            .and_then(|pixels| pixels.checked_mul(bpp))
            .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
        if dst_off
            .checked_add(bytes)
            .ok_or(ExecError::Surface(SurfaceError::Overflow))?
            > color.data.len()
        {
            return Err(ExecError::Surface(SurfaceError::BufferTooSmall));
        }
        for y in 0..dh {
            for x in 0..dw {
                for ch in 0..bpp {
                    let sample = |ox: u32, oy: u32| -> u8 {
                        let sx = (x * 2 + ox).min(width.saturating_sub(1));
                        let sy = (y * 2 + oy).min(height.saturating_sub(1));
                        let at =
                            src_off + ((sy as usize) * (width as usize) + sx as usize) * bpp + ch;
                        color.data.get(at).copied().unwrap_or(0)
                    };
                    let avg = avg4([sample(0, 0), sample(1, 0), sample(0, 1), sample(1, 1)]);
                    let at = dst_off + ((y as usize) * (dw as usize) + x as usize) * bpp + ch;
                    if let Some(slot) = color.data.get_mut(at) {
                        *slot = avg;
                    }
                }
            }
        }
        src_off = dst_off;
        dst_off = dst_off.saturating_add(bytes);
        width = dw;
        height = dh;
    }
    Ok(())
}

pub(super) fn rects_overlap(src: Rect, dst_x: i32, dst_y: i32, dw: u32, dh: u32) -> bool {
    let src_r = src.x.saturating_add(src.width as i32);
    let src_b = src.y.saturating_add(src.height as i32);
    let dst_r = dst_x.saturating_add(dw as i32);
    let dst_b = dst_y.saturating_add(dh as i32);
    src.x < dst_r && dst_x < src_r && src.y < dst_b && dst_y < src_b
}

pub(super) fn pixel_offset(
    color: &Surface<'_>,
    x: u32,
    y: u32,
    channel: usize,
) -> Result<usize, ExecError> {
    let bpp = color.format.bytes_per_pixel() as usize;
    (y as usize)
        .checked_mul(color.pitch_bytes as usize)
        .and_then(|row| row.checked_add((x as usize).saturating_mul(bpp)))
        .and_then(|base| base.checked_add(channel))
        .ok_or(ExecError::Surface(SurfaceError::Overflow))
}

pub(super) fn pixel_byte(color: &Surface<'_>, x: i32, y: i32, channel: usize) -> Option<u8> {
    if x < 0 || y < 0 {
        return None;
    }
    let at = pixel_offset(color, x as u32, y as u32, channel).ok()?;
    color.data.get(at).copied()
}

pub(super) fn avg4(samples: [u8; 4]) -> u8 {
    let sum = u32::from(samples[0])
        + u32::from(samples[1])
        + u32::from(samples[2])
        + u32::from(samples[3]);
    let quot = sum / 4;
    let rem = sum % 4;
    let rounded = if rem > 2 || (rem == 2 && !quot.is_multiple_of(2)) {
        quot + 1
    } else {
        quot
    };
    rounded.min(255) as u8
}

pub(super) fn clear_rtv(color: &mut Surface<'_>, payload: &[u8]) -> Result<(), ExecError> {
    if payload.len() != 24 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let format = read_u32(payload, 0);
    if format_code(color.format) != format {
        return Err(ExecError::UnsupportedFormat);
    }
    let rect = Rect {
        x: read_i32(payload, 4),
        y: read_i32(payload, 8),
        width: read_u32(payload, 12),
        height: read_u32(payload, 16),
    };
    let rgba = [payload[20], payload[21], payload[22], payload[23]];
    let pixel = pack(color.format, rgba);
    clear(color, rect, &pixel).map_err(ExecError::Surface)
}

pub(super) fn clear_dsv(
    width: u32,
    height: u32,
    depth: Option<&mut [u8]>,
    payload: &[u8],
    format: u8,
) -> Result<(), ExecError> {
    if payload.len() != 20 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let Some(depth) = depth else {
        return Ok(());
    };
    let bpp = depth_bpp(format);
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    let need = pixels
        .checked_mul(bpp)
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    if depth.len() < need {
        return Err(ExecError::Surface(SurfaceError::BufferTooSmall));
    }
    let x0 = read_i32(payload, 0).max(0) as u32;
    let y0 = read_i32(payload, 4).max(0) as u32;
    let w = read_u32(payload, 8);
    let h = read_u32(payload, 12);
    let value = payload[16];
    let z = (value as f32) / 255.0;
    let x1 = x0.saturating_add(w).min(width);
    let y1 = y0.saturating_add(h).min(height);
    for y in y0..y1 {
        for x in x0..x1 {
            let index = (y as usize) * (width as usize) + x as usize;
            let at = index * bpp;
            if format == 0 {
                if let Some(byte) = depth.get_mut(index) {
                    *byte = value;
                }
            } else if let Some(slot) = depth.get_mut(at..at + bpp) {
                encode_depth(format, slot, z);
            }
        }
    }
    Ok(())
}

pub(super) fn copy_sub(color: &mut Surface<'_>, payload: &[u8]) -> Result<(), ExecError> {
    if payload.len() != 24 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let src = Rect {
        x: read_i32(payload, 0),
        y: read_i32(payload, 4),
        width: read_u32(payload, 8),
        height: read_u32(payload, 12),
    };
    let dst_x = read_i32(payload, 16);
    let dst_y = read_i32(payload, 20);
    let desc = SurfaceDesc {
        width: color.width,
        height: color.height,
        pitch_bytes: color.pitch_bytes,
        format: color.format,
        byte_offset: 0,
    };
    copy_rect_same(color.data, desc, dst_x, dst_y, desc, src).map_err(ExecError::Surface)
}

pub(super) fn load_vertices(
    payload: &[u8],
    scratch: &mut [f32],
    rgba: &mut [u8; 4],
    floats: usize,
) -> Result<u16, ExecError> {
    if payload.len() < 6 || floats == 0 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    *rgba = [payload[0], payload[1], payload[2], payload[3]];
    let count = u16::from_le_bytes([payload[4], payload[5]]);
    let width = floats * 4;
    let need = 6 + (count as usize) * width;
    if payload.len() != need || count > 6 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    if scratch.len() < (count as usize) * floats {
        return Err(ExecError::ArenaTooSmall);
    }
    for index in 0..count as usize {
        for lane in 0..floats {
            let at = 6 + index * width + lane * 4;
            let raw = payload.get(at..at + 4).unwrap_or(&[0, 0, 0, 0]);
            let mut bytes = [0u8; 4];
            bytes.copy_from_slice(raw);
            scratch[index * floats + lane] = f32::from_le_bytes(bytes);
        }
    }
    Ok(count)
}

pub(super) fn load_indices(payload: &[u8], dst: &mut [u32]) -> Result<u16, ExecError> {
    if payload.len() < 4 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let format = u16::from_le_bytes([payload[0], payload[1]]);
    let count = u16::from_le_bytes([payload[2], payload[3]]);
    let width = match format {
        57 => 2usize,
        42 => 4usize,
        _ => return Err(ExecError::Stream(StreamError::Corrupt)),
    };
    if count > 12 || payload.len() != 4 + (count as usize) * width {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    if dst.len() < count as usize {
        return Err(ExecError::ArenaTooSmall);
    }
    for (index, slot) in dst.iter_mut().enumerate().take(count as usize) {
        let at = 4 + index * width;
        *slot = if width == 2 {
            u32::from(u16::from_le_bytes([
                payload.get(at).copied().unwrap_or(0),
                payload.get(at + 1).copied().unwrap_or(0),
            ]))
        } else {
            read_u32(payload, at)
        };
    }
    Ok(count)
}
