//! CPU surfaces for a software present path.
//!
//! Views borrow caller memory. This module uses only `core`. Overlapping
//! `copy_rect` on one buffer is rejected (`SurfaceError::Overlap`) rather than
//! memmove'd; `copy_rect` between two borrows cannot alias in safe Rust, and
//! `copy_rect_same` is the same-buffer entry that tests the rejection.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    B8G8R8A8,
    R8G8B8A8,
    B8G8R8X8,
    R10G10B10A2,
    R16G16B16A16F,
    R8,
}

impl Format {
    pub const fn bytes_per_pixel(self) -> u32 {
        match self {
            Format::R8 => 1,
            Format::R16G16B16A16F => 8,
            Format::B8G8R8A8 | Format::R8G8B8A8 | Format::B8G8R8X8 | Format::R10G10B10A2 => 4,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SurfaceError {
    ZeroSize,
    PitchTooSmall,
    BufferTooSmall,
    Overflow,
    FormatMismatch,
    Overlap,
    FullyOutside,
    BadColor,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceDesc {
    pub width: u32,
    pub height: u32,
    pub pitch_bytes: u32,
    pub format: Format,
    pub byte_offset: usize,
}

pub struct Surface<'a> {
    pub width: u32,
    pub height: u32,
    pub pitch_bytes: u32,
    pub format: Format,
    pub data: &'a mut [u8],
}

pub fn bind<'a>(
    width: u32,
    height: u32,
    pitch_bytes: u32,
    format: Format,
    data: &'a mut [u8],
) -> Result<Surface<'a>, SurfaceError> {
    check_geometry(width, height, pitch_bytes, format, 0, data.len())?;
    Ok(Surface {
        width,
        height,
        pitch_bytes,
        format,
        data,
    })
}

fn check_geometry(
    width: u32,
    height: u32,
    pitch_bytes: u32,
    format: Format,
    byte_offset: usize,
    len: usize,
) -> Result<(), SurfaceError> {
    if width == 0 || height == 0 {
        return Err(SurfaceError::ZeroSize);
    }
    let row = (width as u64)
        .checked_mul(format.bytes_per_pixel() as u64)
        .ok_or(SurfaceError::Overflow)?;
    if row > u32::MAX as u64 {
        return Err(SurfaceError::Overflow);
    }
    if (pitch_bytes as u64) < row {
        return Err(SurfaceError::PitchTooSmall);
    }
    let body = (height as usize)
        .checked_mul(pitch_bytes as usize)
        .ok_or(SurfaceError::Overflow)?;
    let end = byte_offset
        .checked_add(body)
        .ok_or(SurfaceError::Overflow)?;
    if len < end {
        return Err(SurfaceError::BufferTooSmall);
    }
    Ok(())
}

fn check_surface(surface: &Surface<'_>) -> Result<(), SurfaceError> {
    check_geometry(
        surface.width,
        surface.height,
        surface.pitch_bytes,
        surface.format,
        0,
        surface.data.len(),
    )
}

struct Visible {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    clip_left: u32,
    clip_top: u32,
}

fn clip_rect(bounds_w: u32, bounds_h: u32, rect: Rect) -> Result<Visible, SurfaceError> {
    if rect.width == 0 || rect.height == 0 {
        return Err(SurfaceError::ZeroSize);
    }
    let x0 = i64::from(rect.x);
    let y0 = i64::from(rect.y);
    let x1 = x0 + i64::from(rect.width);
    let y1 = y0 + i64::from(rect.height);
    let left = x0.max(0);
    let top = y0.max(0);
    let right = x1.min(i64::from(bounds_w));
    let bottom = y1.min(i64::from(bounds_h));
    if left >= right || top >= bottom {
        return Err(SurfaceError::FullyOutside);
    }
    Ok(Visible {
        x: u32::try_from(left).map_err(|_| SurfaceError::Overflow)?,
        y: u32::try_from(top).map_err(|_| SurfaceError::Overflow)?,
        width: u32::try_from(right - left).map_err(|_| SurfaceError::Overflow)?,
        height: u32::try_from(bottom - top).map_err(|_| SurfaceError::Overflow)?,
        clip_left: u32::try_from(left - x0).map_err(|_| SurfaceError::Overflow)?,
        clip_top: u32::try_from(top - y0).map_err(|_| SurfaceError::Overflow)?,
    })
}

fn pixel_index(pitch: u32, bpp: u32, x: u32, y: u32) -> Result<usize, SurfaceError> {
    let row = (y as usize)
        .checked_mul(pitch as usize)
        .ok_or(SurfaceError::Overflow)?;
    let col = (x as usize)
        .checked_mul(bpp as usize)
        .ok_or(SurfaceError::Overflow)?;
    row.checked_add(col).ok_or(SurfaceError::Overflow)
}

pub fn clear(surface: &mut Surface<'_>, rect: Rect, color: &[u8]) -> Result<(), SurfaceError> {
    check_surface(surface)?;
    let bpp = surface.format.bytes_per_pixel();
    if color.len() != bpp as usize {
        return Err(SurfaceError::BadColor);
    }
    let visible = clip_rect(surface.width, surface.height, rect)?;
    let mut pixel = [0u8; 8];
    pixel[..color.len()].copy_from_slice(color);
    if surface.format == Format::B8G8R8X8 {
        pixel[3] = 0xff;
    }
    for row in 0..visible.height {
        for col in 0..visible.width {
            let index = pixel_index(surface.pitch_bytes, bpp, visible.x + col, visible.y + row)?;
            let end = index + bpp as usize;
            let dest = surface
                .data
                .get_mut(index..end)
                .ok_or(SurfaceError::BufferTooSmall)?;
            dest.copy_from_slice(&pixel[..bpp as usize]);
        }
    }
    Ok(())
}

fn formats_convertible(src: Format, dst: Format) -> bool {
    if src == dst {
        return true;
    }
    matches!(
        (src, dst),
        (Format::B8G8R8A8, Format::R8G8B8A8)
            | (Format::R8G8B8A8, Format::B8G8R8A8)
            | (Format::B8G8R8A8, Format::B8G8R8X8)
            | (Format::B8G8R8X8, Format::B8G8R8A8)
            | (Format::R8G8B8A8, Format::B8G8R8X8)
            | (Format::B8G8R8X8, Format::R8G8B8A8)
    )
}

fn write_converted(dst_fmt: Format, dst: &mut [u8], src_fmt: Format, src: &[u8]) {
    if dst_fmt == src_fmt && dst_fmt != Format::B8G8R8X8 {
        dst.copy_from_slice(src);
        return;
    }
    let (b, g, r, a) = match src_fmt {
        Format::B8G8R8A8 | Format::B8G8R8X8 => (src[0], src[1], src[2], src[3]),
        Format::R8G8B8A8 => (src[2], src[1], src[0], src[3]),
        _ => {
            dst.copy_from_slice(src);
            return;
        }
    };
    let a = if src_fmt == Format::B8G8R8X8 || dst_fmt == Format::B8G8R8X8 {
        0xff
    } else {
        a
    };
    match dst_fmt {
        Format::B8G8R8A8 | Format::B8G8R8X8 => {
            dst[0] = b;
            dst[1] = g;
            dst[2] = r;
            dst[3] = a;
        }
        Format::R8G8B8A8 => {
            dst[0] = r;
            dst[1] = g;
            dst[2] = b;
            dst[3] = a;
        }
        _ => dst.copy_from_slice(src),
    }
}

fn ranges_overlap(a0: usize, a1: usize, b0: usize, b1: usize) -> bool {
    a0 < b1 && b0 < a1
}

#[derive(Clone, Copy)]
struct CopyWindow {
    src_x: u32,
    src_y: u32,
    dst_x: u32,
    dst_y: u32,
    width: u32,
    height: u32,
}

fn clip_copy(
    src_w: u32,
    src_h: u32,
    dst_w: u32,
    dst_h: u32,
    dst_origin_x: i32,
    dst_origin_y: i32,
    src_rect: Rect,
) -> Result<CopyWindow, SurfaceError> {
    let src_vis = clip_rect(src_w, src_h, src_rect)?;
    let dst_x = i64::from(dst_origin_x) + i64::from(src_vis.clip_left);
    let dst_y = i64::from(dst_origin_y) + i64::from(src_vis.clip_top);
    let dst_x = i32::try_from(dst_x).map_err(|_| SurfaceError::Overflow)?;
    let dst_y = i32::try_from(dst_y).map_err(|_| SurfaceError::Overflow)?;
    let dst_vis = clip_rect(
        dst_w,
        dst_h,
        Rect {
            x: dst_x,
            y: dst_y,
            width: src_vis.width,
            height: src_vis.height,
        },
    )?;
    Ok(CopyWindow {
        src_x: src_vis
            .x
            .checked_add(dst_vis.clip_left)
            .ok_or(SurfaceError::Overflow)?,
        src_y: src_vis
            .y
            .checked_add(dst_vis.clip_top)
            .ok_or(SurfaceError::Overflow)?,
        dst_x: dst_vis.x,
        dst_y: dst_vis.y,
        width: dst_vis.width,
        height: dst_vis.height,
    })
}

fn row_abs(base: usize, start: usize, len: usize) -> Result<(usize, usize), SurfaceError> {
    let a = base.checked_add(start).ok_or(SurfaceError::Overflow)?;
    let b = a.checked_add(len).ok_or(SurfaceError::Overflow)?;
    Ok((a, b))
}

fn copy_window_overlaps(
    src_base: usize,
    src_pitch: u32,
    dst_base: usize,
    dst_pitch: u32,
    bpp: u32,
    window: CopyWindow,
) -> Result<bool, SurfaceError> {
    let len = (window.width as usize)
        .checked_mul(bpp as usize)
        .ok_or(SurfaceError::Overflow)?;
    for row in 0..window.height {
        let src = pixel_index(src_pitch, bpp, window.src_x, window.src_y + row)?;
        let dst = pixel_index(dst_pitch, bpp, window.dst_x, window.dst_y + row)?;
        let (s0, s1) = row_abs(src_base, src, len)?;
        let (d0, d1) = row_abs(dst_base, dst, len)?;
        if ranges_overlap(s0, s1, d0, d1) {
            return Ok(true);
        }
    }
    Ok(false)
}

#[derive(Clone, Copy)]
struct PlaneLoc {
    base: usize,
    pitch: u32,
    format: Format,
}

fn blit_planes(
    dst: &mut [u8],
    dst_plane: PlaneLoc,
    src: &[u8],
    src_plane: PlaneLoc,
    window: CopyWindow,
) -> Result<(), SurfaceError> {
    let bpp = dst_plane.format.bytes_per_pixel();
    if src_plane.format.bytes_per_pixel() != bpp {
        return Err(SurfaceError::FormatMismatch);
    }
    for row in 0..window.height {
        for col in 0..window.width {
            let s = plane_index(src_plane, window.src_x + col, window.src_y + row, bpp)?;
            let d = plane_index(dst_plane, window.dst_x + col, window.dst_y + row, bpp)?;
            let n = bpp as usize;
            let mut tmp = [0u8; 8];
            tmp[..n].copy_from_slice(src.get(s..s + n).ok_or(SurfaceError::BufferTooSmall)?);
            let dest = dst.get_mut(d..d + n).ok_or(SurfaceError::BufferTooSmall)?;
            write_converted(dst_plane.format, dest, src_plane.format, &tmp[..n]);
        }
    }
    Ok(())
}

fn plane_index(plane: PlaneLoc, x: u32, y: u32, bpp: u32) -> Result<usize, SurfaceError> {
    plane
        .base
        .checked_add(pixel_index(plane.pitch, bpp, x, y)?)
        .ok_or(SurfaceError::Overflow)
}

pub fn copy_rect(
    dst: &mut Surface<'_>,
    dst_x: i32,
    dst_y: i32,
    src: &Surface<'_>,
    src_rect: Rect,
) -> Result<(), SurfaceError> {
    check_surface(dst)?;
    check_surface(src)?;
    if !formats_convertible(src.format, dst.format) {
        return Err(SurfaceError::FormatMismatch);
    }
    let window = clip_copy(
        src.width, src.height, dst.width, dst.height, dst_x, dst_y, src_rect,
    )?;
    let bpp = dst.format.bytes_per_pixel();
    if copy_window_overlaps(
        src.data.as_ptr() as usize,
        src.pitch_bytes,
        dst.data.as_ptr() as usize,
        dst.pitch_bytes,
        bpp,
        window,
    )? {
        return Err(SurfaceError::Overlap);
    }
    blit_planes(
        dst.data,
        PlaneLoc {
            base: 0,
            pitch: dst.pitch_bytes,
            format: dst.format,
        },
        src.data,
        PlaneLoc {
            base: 0,
            pitch: src.pitch_bytes,
            format: src.format,
        },
        window,
    )
}

pub fn copy_rect_same(
    data: &mut [u8],
    dst: SurfaceDesc,
    dst_x: i32,
    dst_y: i32,
    src: SurfaceDesc,
    src_rect: Rect,
) -> Result<(), SurfaceError> {
    check_geometry(
        dst.width,
        dst.height,
        dst.pitch_bytes,
        dst.format,
        dst.byte_offset,
        data.len(),
    )?;
    check_geometry(
        src.width,
        src.height,
        src.pitch_bytes,
        src.format,
        src.byte_offset,
        data.len(),
    )?;
    if !formats_convertible(src.format, dst.format) {
        return Err(SurfaceError::FormatMismatch);
    }
    let window = clip_copy(
        src.width, src.height, dst.width, dst.height, dst_x, dst_y, src_rect,
    )?;
    let bpp = dst.format.bytes_per_pixel();
    if copy_window_overlaps(
        src.byte_offset,
        src.pitch_bytes,
        dst.byte_offset,
        dst.pitch_bytes,
        bpp,
        window,
    )? {
        return Err(SurfaceError::Overlap);
    }
    blit_same(
        data,
        PlaneLoc {
            base: dst.byte_offset,
            pitch: dst.pitch_bytes,
            format: dst.format,
        },
        PlaneLoc {
            base: src.byte_offset,
            pitch: src.pitch_bytes,
            format: src.format,
        },
        window,
    )
}

fn blit_same(
    data: &mut [u8],
    dst_plane: PlaneLoc,
    src_plane: PlaneLoc,
    window: CopyWindow,
) -> Result<(), SurfaceError> {
    let bpp = dst_plane.format.bytes_per_pixel();
    if src_plane.format.bytes_per_pixel() != bpp {
        return Err(SurfaceError::FormatMismatch);
    }
    for row in 0..window.height {
        for col in 0..window.width {
            let s = plane_index(src_plane, window.src_x + col, window.src_y + row, bpp)?;
            let d = plane_index(dst_plane, window.dst_x + col, window.dst_y + row, bpp)?;
            let n = bpp as usize;
            let mut tmp = [0u8; 8];
            tmp[..n].copy_from_slice(data.get(s..s + n).ok_or(SurfaceError::BufferTooSmall)?);
            let dest = data.get_mut(d..d + n).ok_or(SurfaceError::BufferTooSmall)?;
            write_converted(dst_plane.format, dest, src_plane.format, &tmp[..n]);
        }
    }
    Ok(())
}

pub fn blt_stretch_nearest(
    dst: &mut Surface<'_>,
    dst_rect: Rect,
    src: &Surface<'_>,
    src_rect: Rect,
) -> Result<(), SurfaceError> {
    check_surface(dst)?;
    check_surface(src)?;
    if dst.format != src.format {
        return Err(SurfaceError::FormatMismatch);
    }
    if src_rect.width == 0 || src_rect.height == 0 || dst_rect.width == 0 || dst_rect.height == 0 {
        return Err(SurfaceError::ZeroSize);
    }
    let visible = clip_rect(dst.width, dst.height, dst_rect)?;
    let bpp = dst.format.bytes_per_pixel();
    let mut wrote = false;
    for row in 0..visible.height {
        for col in 0..visible.width {
            let local_x = i64::from(visible.x + col) - i64::from(dst_rect.x);
            let local_y = i64::from(visible.y + row) - i64::from(dst_rect.y);
            if local_x < 0 || local_y < 0 {
                continue;
            }
            let src_local_x =
                (local_x as u64) * u64::from(src_rect.width) / u64::from(dst_rect.width);
            let src_local_y =
                (local_y as u64) * u64::from(src_rect.height) / u64::from(dst_rect.height);
            let abs_x = i64::from(src_rect.x) + src_local_x as i64;
            let abs_y = i64::from(src_rect.y) + src_local_y as i64;
            if abs_x < 0
                || abs_y < 0
                || abs_x >= i64::from(src.width)
                || abs_y >= i64::from(src.height)
            {
                continue;
            }
            let s = pixel_index(src.pitch_bytes, bpp, abs_x as u32, abs_y as u32)?;
            let d = pixel_index(dst.pitch_bytes, bpp, visible.x + col, visible.y + row)?;
            let n = bpp as usize;
            let mut tmp = [0u8; 8];
            tmp[..n].copy_from_slice(src.data.get(s..s + n).ok_or(SurfaceError::BufferTooSmall)?);
            let dest = dst
                .data
                .get_mut(d..d + n)
                .ok_or(SurfaceError::BufferTooSmall)?;
            write_converted(dst.format, dest, src.format, &tmp[..n]);
            wrote = true;
        }
    }
    if wrote {
        Ok(())
    } else {
        Err(SurfaceError::FullyOutside)
    }
}

fn mul_div_255(channel: u32, factor: u32) -> u32 {
    (channel * factor + 127) / 255
}

fn blend_8(src: &[u8], dst: &mut [u8], alpha_index: usize, force_opaque: bool) {
    let src_a = if force_opaque { 255 } else { src[alpha_index] };
    let inv = u32::from(255 - src_a);
    for i in 0..4 {
        let blended = src[i] as u32 + mul_div_255(dst[i] as u32, inv);
        dst[i] = blended.min(255) as u8;
    }
    if force_opaque {
        dst[3] = 0xff;
    }
}

fn unpack_r10(px: &[u8]) -> [u32; 4] {
    let v = u32::from_le_bytes([px[0], px[1], px[2], px[3]]);
    [v & 0x3ff, (v >> 10) & 0x3ff, (v >> 20) & 0x3ff, v >> 30]
}

fn pack_r10(c: [u32; 4]) -> [u8; 4] {
    let v = (c[0] & 0x3ff) | ((c[1] & 0x3ff) << 10) | ((c[2] & 0x3ff) << 20) | ((c[3] & 0x3) << 30);
    v.to_le_bytes()
}

fn f16_to_f32(h: u16) -> f32 {
    let sign = ((h as u32) & 0x8000) << 16;
    let exp = (h >> 10) & 0x1f;
    let mant = u32::from(h & 0x3ff);
    let bits = if exp == 0 {
        if mant == 0 {
            sign
        } else {
            let mut m = mant;
            let mut e: i32 = -14;
            for _ in 0..11 {
                if m >= 0x400 {
                    break;
                }
                m <<= 1;
                e -= 1;
            }
            m &= 0x3ff;
            sign | ((e + 127) as u32) << 23 | (m << 13)
        }
    } else if exp == 31 {
        sign | (0xff << 23) | (mant << 13)
    } else {
        sign | (u32::from(exp) + 112) << 23 | (mant << 13)
    };
    f32::from_bits(bits)
}

fn f32_to_f16(value: f32) -> u16 {
    let bits = value.to_bits();
    let sign = ((bits >> 16) & 0x8000) as u16;
    let exp = ((bits >> 23) & 0xff) as i32;
    let mant = bits & 0x7f_ffff;
    if exp == 255 {
        let nan = if mant == 0 { 0 } else { 0x200 };
        return sign | 0x7c00 | nan;
    }
    let exp_h = exp - 127 + 15;
    if exp_h >= 31 {
        return sign | 0x7c00;
    }
    if exp_h <= 0 {
        return sign;
    }
    let mut half = (mant >> 13) as u16;
    let rem = mant & 0x1fff;
    if rem > 0x1000 || (rem == 0x1000 && half & 1 == 1) {
        half += 1;
    }
    if half == 0x400 {
        let next = exp_h + 1;
        if next >= 31 {
            return sign | 0x7c00;
        }
        return sign | ((next as u16) << 10);
    }
    sign | ((exp_h as u16) << 10) | half
}

fn blend_f16(src: &[u8], dst: &mut [u8]) {
    let mut s = [0f32; 4];
    let mut d = [0f32; 4];
    for i in 0..4 {
        let so = i * 2;
        s[i] = f16_to_f32(u16::from_le_bytes([src[so], src[so + 1]]));
        d[i] = f16_to_f32(u16::from_le_bytes([dst[so], dst[so + 1]]));
    }
    let inv = 1.0 - s[3];
    for i in 0..4 {
        let out = s[i] + d[i] * inv;
        let bytes = f32_to_f16(out).to_le_bytes();
        dst[i * 2] = bytes[0];
        dst[i * 2 + 1] = bytes[1];
    }
}

pub fn blend_over(
    dst: &mut Surface<'_>,
    dst_x: i32,
    dst_y: i32,
    src: &Surface<'_>,
    src_rect: Rect,
) -> Result<(), SurfaceError> {
    check_surface(dst)?;
    check_surface(src)?;
    if dst.format != src.format || dst.format == Format::R8 {
        return Err(SurfaceError::FormatMismatch);
    }
    let window = clip_copy(
        src.width, src.height, dst.width, dst.height, dst_x, dst_y, src_rect,
    )?;
    let bpp = dst.format.bytes_per_pixel();
    for row in 0..window.height {
        for col in 0..window.width {
            let s = pixel_index(src.pitch_bytes, bpp, window.src_x + col, window.src_y + row)?;
            let d = pixel_index(dst.pitch_bytes, bpp, window.dst_x + col, window.dst_y + row)?;
            let n = bpp as usize;
            let mut tmp = [0u8; 8];
            tmp[..n].copy_from_slice(src.data.get(s..s + n).ok_or(SurfaceError::BufferTooSmall)?);
            let dest = dst
                .data
                .get_mut(d..d + n)
                .ok_or(SurfaceError::BufferTooSmall)?;
            match dst.format {
                Format::R8G8B8A8 | Format::B8G8R8A8 => blend_8(&tmp[..4], dest, 3, false),
                Format::B8G8R8X8 => blend_8(&tmp[..4], dest, 3, true),
                Format::R10G10B10A2 => {
                    let s = unpack_r10(&tmp[..4]);
                    let d = unpack_r10(dest);
                    let inv = 3 - s[3];
                    let mut out = [0u32; 4];
                    for i in 0..3 {
                        out[i] = s[i] + d[i] * inv / 3;
                    }
                    out[3] = s[3] + d[3] * inv / 3;
                    dest.copy_from_slice(&pack_r10(out));
                }
                Format::R16G16B16A16F => blend_f16(&tmp[..8], dest),
                Format::R8 => return Err(SurfaceError::FormatMismatch),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn clear_respects_pitch_and_clips() {
        let mut raw = [0x11u8; 16];
        let mut surface = bind(2, 1, 12, Format::B8G8R8A8, &mut raw).unwrap();
        clear(&mut surface, rect(0, 0, 2, 1), &[1, 2, 3, 4]).unwrap();
        assert_eq!(&surface.data[0..8], &[1, 2, 3, 4, 1, 2, 3, 4]);
        assert_eq!(&surface.data[8..12], &[0x11, 0x11, 0x11, 0x11]);
        clear(&mut surface, rect(-1, 0, 1, 1), &[9, 9, 9, 9]).unwrap_err();
        assert_eq!(
            clear(&mut surface, rect(-1, 0, 2, 1), &[7, 7, 7, 7]).unwrap(),
            ()
        );
        assert_eq!(&surface.data[0..4], &[7, 7, 7, 7]);
        assert_eq!(
            clear(&mut surface, rect(0, 0, 0, 1), &[0, 0, 0, 0]),
            Err(SurfaceError::ZeroSize)
        );
        assert_eq!(
            bind(u32::MAX, 1, u32::MAX, Format::B8G8R8A8, &mut [0u8; 1]).err(),
            Some(SurfaceError::Overflow)
        );
    }

    #[test]
    fn copy_swizzles_and_forces_x8_alpha() {
        let mut src_raw = [1u8, 2, 3, 4];
        let mut dst_raw = [0u8; 4];
        let src = bind(1, 1, 4, Format::R8G8B8A8, &mut src_raw).unwrap();
        let mut dst = bind(1, 1, 4, Format::B8G8R8A8, &mut dst_raw).unwrap();
        copy_rect(&mut dst, 0, 0, &src, rect(0, 0, 1, 1)).unwrap();
        assert_eq!(dst.data, &[3, 2, 1, 4]);

        let mut x_raw = [0u8; 4];
        let mut x = bind(1, 1, 4, Format::B8G8R8X8, &mut x_raw).unwrap();
        copy_rect(&mut x, 0, 0, &src, rect(0, 0, 1, 1)).unwrap();
        assert_eq!(x.data, &[3, 2, 1, 0xff]);
    }

    #[test]
    fn same_buffer_copy_rejects_overlap_and_allows_disjoint() {
        let mut raw = [1u8, 2, 3, 4, 5, 6, 7, 8];
        let plane = SurfaceDesc {
            width: 8,
            height: 1,
            pitch_bytes: 8,
            format: Format::R8,
            byte_offset: 0,
        };
        let err = copy_rect_same(&mut raw, plane, 2, 0, plane, rect(0, 0, 3, 1));
        assert_eq!(err, Err(SurfaceError::Overlap));
        assert_eq!(raw, [1, 2, 3, 4, 5, 6, 7, 8]);
        copy_rect_same(&mut raw, plane, 4, 0, plane, rect(0, 0, 2, 1)).unwrap();
        assert_eq!(raw, [1, 2, 3, 4, 1, 2, 7, 8]);
    }

    #[test]
    fn stretch_nearest_and_negative_dest() {
        let mut src_raw = [9u8, 8];
        let mut dst_raw = [0u8; 4];
        let src = bind(2, 1, 2, Format::R8, &mut src_raw).unwrap();
        let mut dst = bind(4, 1, 4, Format::R8, &mut dst_raw).unwrap();
        blt_stretch_nearest(&mut dst, rect(0, 0, 4, 1), &src, rect(0, 0, 2, 1)).unwrap();
        assert_eq!(dst.data, &[9, 9, 8, 8]);

        let mut src2 = [9u8, 8];
        let mut dst2 = [1u8, 1];
        let src = bind(2, 1, 2, Format::R8, &mut src2).unwrap();
        let mut dst = bind(2, 1, 2, Format::R8, &mut dst2).unwrap();
        blt_stretch_nearest(&mut dst, rect(-1, 0, 2, 1), &src, rect(0, 0, 2, 1)).unwrap();
        assert_eq!(dst.data, &[8, 1]);
        assert_eq!(
            blt_stretch_nearest(&mut dst, rect(10, 0, 1, 1), &src, rect(0, 0, 1, 1)),
            Err(SurfaceError::FullyOutside)
        );
    }

    #[test]
    fn premultiplied_over_8bit_and_half() {
        let mut src_raw = [128u8, 0, 0, 128];
        let mut dst_raw = [0u8, 255, 0, 255];
        let src = bind(1, 1, 4, Format::R8G8B8A8, &mut src_raw).unwrap();
        let mut dst = bind(1, 1, 4, Format::R8G8B8A8, &mut dst_raw).unwrap();
        blend_over(&mut dst, 0, 0, &src, rect(0, 0, 1, 1)).unwrap();
        assert_eq!(dst.data, &[128, 127, 0, 255]);

        let one = 0x3c00u16.to_le_bytes();
        let half = 0x3800u16.to_le_bytes();
        let zero = [0u8, 0];
        let mut src_f = [0u8; 8];
        src_f[0..2].copy_from_slice(&half);
        src_f[6..8].copy_from_slice(&half);
        let mut dst_f = [0u8; 8];
        dst_f[2..4].copy_from_slice(&one);
        dst_f[6..8].copy_from_slice(&one);
        let src = bind(1, 1, 8, Format::R16G16B16A16F, &mut src_f).unwrap();
        let mut dst = bind(1, 1, 8, Format::R16G16B16A16F, &mut dst_f).unwrap();
        blend_over(&mut dst, 0, 0, &src, rect(0, 0, 1, 1)).unwrap();
        assert_eq!(&dst.data[0..2], &half);
        assert_eq!(&dst.data[2..4], &half);
        assert_eq!(&dst.data[4..6], &zero);
        assert_eq!(&dst.data[6..8], &one);
    }
}
