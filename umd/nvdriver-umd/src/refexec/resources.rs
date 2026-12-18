use super::sampling::{read_f32, read_i32, read_u32};
use super::state::{CbBind, IbBind, SampSlot, StageBind};
use super::*;

pub(super) fn bind_srv_slot(payload: &[u8], slots: &mut [bool; 4]) -> Result<(), ExecError> {
    if payload.len() != 4 || payload[0] > 3 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    slots[usize::from(payload[0])] = true;
    Ok(())
}

pub(super) fn bind_sampler_slot(
    payload: &[u8],
    slots: &mut [SampSlot; 4],
) -> Result<(), ExecError> {
    if payload.len() != 4 || payload[0] > 3 || payload[1] > 1 || payload[2] > 2 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    slots[usize::from(payload[0])] = SampSlot {
        on: true,
        filter: payload[1],
        address: payload[2],
        bias: 0.0,
        aniso: 1,
        border: [0; 4],
        srgb: false,
        mips: 1,
    };
    Ok(())
}

pub(super) fn create_sampler(payload: &[u8], slots: &mut [SampSlot; 4]) -> Result<(), ExecError> {
    if payload.len() != 16 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let slot = usize::from(payload[0]);
    let bias = read_f32(payload, 8);
    if slot > 3
        || payload[1] > 2
        || payload[2] > 3
        || !(1..=2).contains(&payload[3])
        || !bias.is_finite()
        || !(-16.0..=16.0).contains(&bias)
    {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let kept = slots[slot];
    slots[slot] = SampSlot {
        on: true,
        filter: payload[1],
        address: payload[2],
        bias,
        aniso: payload[3],
        border: [payload[4], payload[5], payload[6], payload[7]],
        srgb: kept.srgb,
        mips: kept.mips,
    };
    Ok(())
}

pub(super) fn set_srv(
    payload: &[u8],
    slots: &mut [SampSlot; 4],
    bound: &mut [bool; 4],
) -> Result<(), ExecError> {
    if payload.len() != 8 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let slot = usize::from(payload[0]);
    if slot > 3 || payload[1] > 1 || !(1..=4).contains(&payload[2]) {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    slots[slot].srgb = payload[1] != 0;
    slots[slot].mips = payload[2];
    bound[slot] = true;
    Ok(())
}

pub(super) fn map_upload(
    color: &mut Surface<'_>,
    payload: &[u8],
    shaders: Option<&ShaderMem<'_>>,
) -> Result<(), ExecError> {
    if payload.len() != 24 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let Some(mem) = shaders else {
        return Err(ExecError::Shader);
    };
    let x = read_i32(payload, 0);
    let y = read_i32(payload, 4);
    let w = read_u32(payload, 8);
    let h = read_u32(payload, 12);
    let offset = read_u32(payload, 16) as usize;
    let length = read_u32(payload, 20) as usize;
    let bpp = color.format.bytes_per_pixel() as usize;
    let need = (w as usize)
        .checked_mul(h as usize)
        .and_then(|pixels| pixels.checked_mul(bpp))
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    if length != need || x < 0 || y < 0 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let src = mem
        .blob
        .get(offset..offset.checked_add(length).ok_or(ExecError::Shader)?)
        .ok_or(ExecError::Shader)?;
    let x1 = (x as u32)
        .checked_add(w)
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    let y1 = (y as u32)
        .checked_add(h)
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    if x1 > color.width || y1 > color.height {
        return Err(ExecError::Surface(SurfaceError::FullyOutside));
    }
    for row in 0..h {
        for col in 0..w {
            let from = ((row as usize) * (w as usize) + col as usize) * bpp;
            let at = ((y as u32 + row) as usize) * (color.pitch_bytes as usize)
                + ((x as u32 + col) as usize) * bpp;
            let Some(dst) = color.data.get_mut(at..at + bpp) else {
                return Err(ExecError::Surface(SurfaceError::BufferTooSmall));
            };
            let Some(bytes) = src.get(from..from + bpp) else {
                return Err(ExecError::Shader);
            };
            dst.copy_from_slice(bytes);
        }
    }
    Ok(())
}

pub(super) fn present_flip(
    color: &Surface<'_>,
    payload: &[u8],
    shaders: Option<&mut ShaderMem<'_>>,
) -> Result<(), ExecError> {
    if payload.len() != 12 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let sub = read_u32(payload, 0);
    let sync = read_u32(payload, 4);
    let flags = read_u32(payload, 8);
    if sub != 0 || sync > 4 || flags != 0 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let bpp = color.format.bytes_per_pixel() as usize;
    let packed = (color.width as usize)
        .checked_mul(color.height as usize)
        .and_then(|pixels| pixels.checked_mul(bpp))
        .ok_or(ExecError::Surface(SurfaceError::Overflow))?;
    let Some(mem) = shaders else {
        return Ok(());
    };
    if mem.uav.len() < packed {
        return Ok(());
    }
    for row in 0..color.height {
        for col in 0..color.width {
            let from = (row as usize) * (color.pitch_bytes as usize) + (col as usize) * bpp;
            let to = ((row as usize) * (color.width as usize) + col as usize) * bpp;
            let Some(src) = color.data.get(from..from + bpp) else {
                return Err(ExecError::Surface(SurfaceError::BufferTooSmall));
            };
            let Some(dst) = mem.uav.get_mut(to..to + bpp) else {
                return Err(ExecError::Surface(SurfaceError::BufferTooSmall));
            };
            dst.copy_from_slice(src);
        }
    }
    Ok(())
}

pub(super) fn bind_ib(payload: &[u8], slot: &mut IbBind) -> Result<(), ExecError> {
    if payload.len() != 12 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let format = u16::from_le_bytes([payload[0], payload[1]]);
    let align = match format {
        57 => 2u32,
        42 => 4,
        _ => return Err(ExecError::Stream(StreamError::Corrupt)),
    };
    let off = read_u32(payload, 4);
    let len = read_u32(payload, 8);
    if !off.is_multiple_of(align) || !len.is_multiple_of(align) {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    *slot = IbBind {
        on: true,
        format,
        off,
        len,
    };
    Ok(())
}

pub(super) fn bind_cb(payload: &[u8], slots: &mut [CbBind; 4]) -> Result<(), ExecError> {
    if payload.len() != 16 || payload[0] > 3 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let len = read_u32(payload, 8);
    if !len.is_multiple_of(16) {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let slot = usize::from(payload[0]);
    slots[slot] = CbBind {
        on: true,
        off: read_u32(payload, 4),
        len,
    };
    Ok(())
}

pub(super) fn cb_views<'a>(
    blob: &'a [u8],
    slots: &[CbBind; 4],
) -> Result<[&'a [u8]; 4], ExecError> {
    let mut out = [&[][..]; 4];
    for (index, slot) in slots.iter().enumerate() {
        if !slot.on {
            continue;
        }
        let start = slot.off as usize;
        let end = start
            .checked_add(slot.len as usize)
            .ok_or(ExecError::Shader)?;
        let bytes = blob.get(start..end).ok_or(ExecError::Shader)?;
        if !bytes.len().is_multiple_of(16) {
            return Err(ExecError::Shader);
        }
        out[index] = bytes;
    }
    Ok(out)
}

pub(super) fn bind_shader(
    payload: &[u8],
    vs: &mut StageBind,
    ps: &mut StageBind,
    cs: &mut StageBind,
) -> Result<(), ExecError> {
    if payload.len() != 16 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let budget = u32::from(u16::from_le_bytes([payload[2], payload[3]]));
    let slot = StageBind {
        on: true,
        off: read_u32(payload, 4),
        len: read_u32(payload, 8),
        budget: if budget == 0 { 256 } else { budget },
    };
    match payload[0] {
        0 => *vs = slot,
        1 => *ps = slot,
        2 => *cs = slot,
        _ => return Err(ExecError::Stream(StreamError::Corrupt)),
    }
    Ok(())
}
