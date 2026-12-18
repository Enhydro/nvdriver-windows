use super::sampling::{read_f32, read_i32, read_u32};
use super::state::Pipe;
use super::*;

pub(super) fn depth_bpp(format: u8) -> usize {
    match format {
        1 => 2,
        2 | 3 => 4,
        _ => 1,
    }
}

pub(super) fn encode_depth(format: u8, slot: &mut [u8], z: f32) {
    if !z.is_finite() {
        return;
    }
    let z = z.clamp(0.0, 1.0);
    match format {
        1 => {
            let q = (z * 65535.0).round() as u16;
            if let Some(dst) = slot.get_mut(..2) {
                dst.copy_from_slice(&q.to_le_bytes());
            }
        }
        2 => {
            let q = ((z * 16777215.0).round() as u32) & 0x00ff_ffff;
            let stencil = u32::from(slot.get(3).copied().unwrap_or(0));
            let packed = q | (stencil << 24);
            if let Some(dst) = slot.get_mut(..4) {
                dst.copy_from_slice(&packed.to_le_bytes());
            }
        }
        3 => {
            if let Some(dst) = slot.get_mut(..4) {
                dst.copy_from_slice(&z.to_le_bytes());
            }
        }
        _ => {}
    }
}

pub(super) fn decode_depth(format: u8, slot: &[u8]) -> f32 {
    match format {
        1 => {
            let raw = u16::from_le_bytes([
                slot.first().copied().unwrap_or(0),
                slot.get(1).copied().unwrap_or(0),
            ]);
            f32::from(raw) / 65535.0
        }
        2 => (read_u32(slot, 0) & 0x00ff_ffff) as f32 / 16777215.0,
        3 => read_f32(slot, 0),
        _ => 0.0,
    }
}

pub(super) fn store_mrt(
    mrt: &mut [[u8; 4]],
    width: u32,
    height: u32,
    x: u32,
    y: u32,
    extra: [[u8; 4]; 3],
) {
    let pixels = (width as usize).saturating_mul(height as usize);
    let index = (y as usize)
        .saturating_mul(width as usize)
        .saturating_add(x as usize);
    for (target, pixel) in extra.iter().enumerate() {
        let at = index.saturating_add(target.saturating_mul(pixels));
        if let Some(slot) = mrt.get_mut(at) {
            *slot = *pixel;
        }
    }
}

pub(super) fn clear_stencil(
    width: u32,
    height: u32,
    depth: Option<&mut [u8]>,
    payload: &[u8],
    format: u8,
) -> Result<(), ExecError> {
    if payload.len() != 20 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    if format != 2 {
        return Ok(());
    }
    let Some(depth) = depth else {
        return Ok(());
    };
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    let need = pixels
        .checked_mul(4)
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    if depth.len() < need {
        return Err(ExecError::Surface(SurfaceError::BufferTooSmall));
    }
    let x0 = read_i32(payload, 0).max(0) as u32;
    let y0 = read_i32(payload, 4).max(0) as u32;
    let x1 = x0.saturating_add(read_u32(payload, 8)).min(width);
    let y1 = y0.saturating_add(read_u32(payload, 12)).min(height);
    let value = payload[16];
    for y in y0..y1 {
        for x in x0..x1 {
            let index = (y as usize) * (width as usize) + (x as usize);
            let at = index * 4 + 3;
            if let Some(byte) = depth.get_mut(at) {
                *byte = value;
            }
        }
    }
    Ok(())
}

pub(super) fn coverage_pass(
    depth: Option<&mut [u8]>,
    width: u32,
    x: u32,
    y: u32,
    pipe: &Pipe,
) -> bool {
    if !(pipe.stencil_on && pipe.depth_fmt == 2) {
        return depth_pass(depth, width, x, y, pipe);
    }
    let Some(buf) = depth else {
        return false;
    };
    let index = (y as usize)
        .saturating_mul(width as usize)
        .saturating_add(x as usize);
    let at = index.saturating_mul(4);
    let Some(slot) = buf.get_mut(at..at + 4) else {
        return false;
    };
    let old_s = slot.get(3).copied().unwrap_or(0);
    let masked_ref = pipe.stencil_ref & pipe.stencil_read;
    let masked_s = old_s & pipe.stencil_read;
    if !cmp_mask(pipe.stencil_func, masked_ref, masked_s) {
        write_stencil(
            slot,
            old_s,
            pipe.stencil_fail,
            pipe.stencil_ref,
            pipe.stencil_write,
        );
        return false;
    }
    let depth_ok = if pipe.depth_on {
        if let Some(z) = depth_sample(pipe) {
            let old = decode_depth(pipe.depth_fmt, slot);
            let pass = cmp_depth(pipe.depth_func, z, old);
            if pass && pipe.depth_write {
                encode_depth(pipe.depth_fmt, slot, z);
            }
            pass
        } else {
            false
        }
    } else {
        true
    };
    let op = if depth_ok {
        pipe.stencil_pass
    } else {
        pipe.stencil_zfail
    };
    let current = slot.get(3).copied().unwrap_or(old_s);
    write_stencil(slot, current, op, pipe.stencil_ref, pipe.stencil_write);
    depth_ok
}

pub(super) fn write_stencil(slot: &mut [u8], old: u8, op: u8, reference: u8, write_mask: u8) {
    let computed = match op {
        2 => 0,
        3 => reference,
        4 => old.saturating_add(1),
        5 => old.saturating_sub(1),
        6 => !old,
        7 => old.wrapping_add(1),
        8 => old.wrapping_sub(1),
        _ => old,
    };
    let merged = (old & !write_mask) | (computed & write_mask);
    if let Some(byte) = slot.get_mut(3) {
        *byte = merged;
    }
}

pub(super) fn cmp_mask(func: u8, new: u8, old: u8) -> bool {
    match func {
        1 => false,
        2 => new < old,
        3 => new == old,
        4 => new <= old,
        5 => new > old,
        6 => new != old,
        7 => new >= old,
        8 => true,
        _ => false,
    }
}

pub(super) fn depth_pass(
    depth: Option<&mut [u8]>,
    width: u32,
    x: u32,
    y: u32,
    pipe: &Pipe,
) -> bool {
    if !pipe.depth_on {
        return true;
    }
    let Some(z) = depth_sample(pipe) else {
        return false;
    };
    let Some(buf) = depth else {
        return false;
    };
    let bpp = depth_bpp(pipe.depth_fmt);
    let index = (y as usize)
        .saturating_mul(width as usize)
        .saturating_add(x as usize);
    let at = index.saturating_mul(bpp);
    let Some(slot) = buf.get_mut(at..at + bpp) else {
        return false;
    };
    let old = decode_depth(pipe.depth_fmt, slot);
    let pass = cmp_depth(pipe.depth_func, z, old);
    if pass && pipe.depth_write {
        encode_depth(pipe.depth_fmt, slot, z);
    }
    pass
}

pub(super) fn depth_sample(pipe: &Pipe) -> Option<f32> {
    if !pipe.prim_z.is_finite() {
        return None;
    }
    let units = (pipe.depth_bias as f32) * (1.0 / 16_777_216.0);
    let slope = if pipe.depth_slope.is_finite() {
        pipe.depth_slope
    } else {
        0.0
    };
    let mut offset = units + slope;
    if !offset.is_finite() {
        return None;
    }
    let limit = if pipe.depth_clamp.is_finite() {
        pipe.depth_clamp.clamp(0.0, 1.0)
    } else {
        0.0
    };
    offset = offset.clamp(-limit, limit);
    let z = pipe.prim_z + offset;
    if z.is_finite() {
        Some(z.clamp(0.0, 1.0))
    } else {
        None
    }
}

pub(super) fn cmp_depth(func: u8, new: f32, old: f32) -> bool {
    if !old.is_finite() {
        return func == 8;
    }
    match func {
        1 => false,
        2 => new < old,
        3 => new == old,
        4 => new <= old,
        5 => new > old,
        6 => new != old,
        7 => new >= old,
        8 => true,
        _ => false,
    }
}

pub(super) fn blend_bytes(src: [u8; 4], dst: [u8; 4], pipe: &Pipe) -> [u8; 4] {
    let mixed = if pipe.blend_on {
        let s = to_unit(src);
        let d = to_unit(dst);
        let mut out = [0u8; 4];
        for ch in 0..4 {
            let fs = factor(pipe.src_factor, ch, s, d, pipe.blend_const);
            let fd = factor(pipe.dst_factor, ch, s, d, pipe.blend_const);
            let value = match pipe.blend_op {
                2 => fs * s[ch] - fd * d[ch],
                3 => fd * d[ch] - fs * s[ch],
                4 => s[ch].min(d[ch]),
                5 => s[ch].max(d[ch]),
                _ => fs * s[ch] + fd * d[ch],
            };
            out[ch] = to_byte(value);
        }
        out
    } else {
        src
    };
    apply_mask(mixed, dst, pipe.write_mask)
}

pub(super) fn to_unit(px: [u8; 4]) -> [f32; 4] {
    [
        f32::from(px[0]) / 255.0,
        f32::from(px[1]) / 255.0,
        f32::from(px[2]) / 255.0,
        f32::from(px[3]) / 255.0,
    ]
}

pub(super) fn to_byte(v: f32) -> u8 {
    if !v.is_finite() {
        return 0;
    }
    let rounded = (v.clamp(0.0, 1.0) * 255.0).round();
    if rounded <= 0.0 {
        0
    } else if rounded >= 255.0 {
        255
    } else {
        rounded as u8
    }
}

pub(super) fn factor(kind: u8, ch: usize, src: [f32; 4], dst: [f32; 4], blend: [f32; 4]) -> f32 {
    let finite = |value: f32| {
        if value.is_finite() {
            value.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    match kind {
        1 => 0.0,
        2 => 1.0,
        3 => src[ch],
        4 => 1.0 - src[ch],
        5 => src[3],
        6 => 1.0 - src[3],
        7 => dst[3],
        8 => 1.0 - dst[3],
        9 => dst[ch],
        10 => 1.0 - dst[ch],
        11 => finite(blend[ch]),
        12 => 1.0 - finite(blend[ch]),
        _ => 1.0,
    }
}

pub(super) fn fixed_scissor_allows(pipe: &Pipe, x: u32, y: u32, width: u32, height: u32) -> bool {
    if !pipe.scissor_on {
        return true;
    }
    let left = pipe.sc_left.max(0);
    let top = pipe.sc_top.max(0);
    let right = pipe.sc_right.min(width as i32);
    let bottom = pipe.sc_bottom.min(height as i32);
    (x as i32) >= left && (x as i32) < right && (y as i32) >= top && (y as i32) < bottom
}

pub(super) fn apply_mask(src: [u8; 4], dst: [u8; 4], mask: u8) -> [u8; 4] {
    let mut out = dst;
    for ch in 0..4 {
        if mask & (1 << ch) != 0 {
            out[ch] = src[ch];
        }
    }
    out
}
