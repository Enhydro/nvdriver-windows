use super::blend_depth::{blend_bytes, coverage_pass, fixed_scissor_allows, store_mrt};
use super::sampling::{pack, read_i32, read_u32, unpack};
use super::shader::eval_ps;
use super::state::{Pipe, VARYINGS};
use super::*;

#[derive(Clone, Copy)]
pub(super) struct ShaderView<'a> {
    pub(super) ps: &'a [crate::dxbc::Inst],
    pub(super) vs_out: &'a [[f32; 4]],
    pub(super) icb: &'a [[f32; 4]],
    pub(super) cb: [&'a [u8]; 4],
    pub(super) textures: [Option<&'a Surface<'a>>; 4],
    pub(super) filters: [u8; 4],
    pub(super) addresses: [u8; 4],
    pub(super) tex_on: [bool; 4],
    pub(super) samp_on: [bool; 4],
    pub(super) mip_bias: [f32; 4],
    pub(super) aniso: [u8; 4],
    pub(super) border: [[u8; 4]; 4],
    pub(super) srgb: [bool; 4],
    pub(super) mips: [u8; 4],
    pub(super) budget: u32,
}

pub(super) struct Paint<'color, 'data, 'depth, 'tex, 'pipe, 'sh, 'mrt> {
    pub(super) color: &'color mut Surface<'data>,
    pub(super) depth: Option<&'depth mut [u8]>,
    pub(super) texture: Option<&'tex Surface<'tex>>,
    pub(super) pipe: &'pipe Pipe,
    pub(super) scissor: Option<crate::state::Scissor>,
    pub(super) rgba: [u8; 4],
    pub(super) shader: Option<&'sh ShaderView<'sh>>,
    pub(super) mrt: &'mrt mut [[u8; 4]],
}

#[allow(clippy::too_many_arguments)]
pub(super) fn raster(
    tracker: &PipelineTracker,
    color: &mut Surface<'_>,
    depth: Option<&mut [u8]>,
    texture: Option<&Surface<'_>>,
    scratch: &[f32],
    indices: &[u32],
    pipe: &Pipe,
    vert_count: u16,
    stride: u16,
    rgba: [u8; 4],
    payload: &[u8],
    indexed: bool,
    shader: Option<&ShaderView<'_>>,
    mrt: &mut [[u8; 4]],
) -> Result<(), ExecError> {
    if !matches!(color.format, Format::B8G8R8A8 | Format::R8G8B8A8) {
        return Err(ExecError::UnsupportedFormat);
    }
    let (count, start, base) = if indexed {
        if payload.len() != 12 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        let count = read_u32(payload, 0);
        let start = read_u32(payload, 4);
        let base = read_i32(payload, 8);
        let end = (start as u64).saturating_add(count as u64);
        if end > indices.len() as u64 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        (count, start, base)
    } else {
        if payload.len() != 8 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        let count = read_u32(payload, 0);
        let start = read_u32(payload, 4);
        let end = (start as u64).saturating_add(count as u64);
        if end > u64::from(vert_count) {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        (count, start, 0)
    };
    let viewport = tracker.viewport(0).unwrap_or(crate::state::Viewport {
        x: 0.0,
        y: 0.0,
        width: color.width as f32,
        height: color.height as f32,
        min_depth: 0.0,
        max_depth: 1.0,
    });
    let mut paint = Paint {
        color,
        depth,
        texture,
        pipe,
        scissor: tracker.scissor(0),
        rgba,
        shader,
        mrt,
    };
    let outs = shader.map(|view| view.vs_out);
    let topo = tracker.topology();
    match topo {
        2 => {
            let mut i = 0u32;
            while i + 1 < count {
                if let (Some(a), Some(b)) = (
                    placed(
                        scratch, indices, vert_count, stride, start, base, i, indexed, &viewport,
                        outs,
                    ),
                    placed(
                        scratch,
                        indices,
                        vert_count,
                        stride,
                        start,
                        base,
                        i + 1,
                        indexed,
                        &viewport,
                        outs,
                    ),
                ) {
                    stroke(&mut paint, a.xy, b.xy);
                }
                i += 2;
            }
        }
        5 => {
            if count >= 3 {
                for i in 0..count - 2 {
                    emit_tri(
                        &mut paint, scratch, indices, vert_count, stride, start, base, i, indexed,
                        &viewport, outs,
                    )?;
                }
            }
        }
        _ => {
            let mut i = 0u32;
            while i + 2 < count {
                emit_tri(
                    &mut paint, scratch, indices, vert_count, stride, start, base, i, indexed,
                    &viewport, outs,
                )?;
                i += 3;
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct Vert {
    pub(super) xy: (f32, f32),
    pub(super) uv: (f32, f32),
    pub(super) slot: u32,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn placed(
    scratch: &[f32],
    indices: &[u32],
    vert_count: u16,
    stride: u16,
    start: u32,
    base: i32,
    slot: u32,
    indexed: bool,
    viewport: &crate::state::Viewport,
    outs: Option<&[[f32; 4]]>,
) -> Option<Vert> {
    let index = if indexed {
        let raw = *indices.get((start as usize).saturating_add(slot as usize))?;
        let shifted = (raw as i64).checked_add(base as i64)?;
        if shifted < 0 {
            return None;
        }
        shifted as u32
    } else {
        start.saturating_add(slot)
    };
    if index >= u32::from(vert_count) {
        return None;
    }
    let floats = stride as usize;
    let at = (index as usize).checked_mul(floats)?;
    let x = *scratch.get(at)?;
    let y = *scratch.get(at.saturating_add(1))?;
    let u = if floats >= 4 {
        scratch.get(at.saturating_add(2)).copied().unwrap_or(0.0)
    } else {
        0.0
    };
    let v = if floats >= 4 {
        scratch.get(at.saturating_add(3)).copied().unwrap_or(0.0)
    } else {
        0.0
    };
    let (sx, sy) = if let Some(table) = outs {
        let row = table.get(index as usize * VARYINGS)?;
        (row[0], row[1])
    } else {
        (x, y)
    };
    let xy = screen(sx, sy, viewport)?;
    Some(Vert {
        xy,
        uv: (u, v),
        slot: index,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_tri(
    paint: &mut Paint<'_, '_, '_, '_, '_, '_, '_>,
    scratch: &[f32],
    indices: &[u32],
    vert_count: u16,
    stride: u16,
    start: u32,
    base: i32,
    slot: u32,
    indexed: bool,
    viewport: &crate::state::Viewport,
    outs: Option<&[[f32; 4]]>,
) -> Result<(), ExecError> {
    let Some(a) = placed(
        scratch, indices, vert_count, stride, start, base, slot, indexed, viewport, outs,
    ) else {
        return Ok(());
    };
    let Some(b) = placed(
        scratch,
        indices,
        vert_count,
        stride,
        start,
        base,
        slot + 1,
        indexed,
        viewport,
        outs,
    ) else {
        return Ok(());
    };
    let Some(c) = placed(
        scratch,
        indices,
        vert_count,
        stride,
        start,
        base,
        slot + 2,
        indexed,
        viewport,
        outs,
    ) else {
        return Ok(());
    };
    if !facing_ok(a.xy, b.xy, c.xy, paint.pipe) {
        return Ok(());
    }
    fill_triangle(paint, a, b, c)
}

pub(super) fn screen(
    ndc_x: f32,
    ndc_y: f32,
    viewport: &crate::state::Viewport,
) -> Option<(f32, f32)> {
    if !ndc_x.is_finite() || !ndc_y.is_finite() {
        return None;
    }
    let x = viewport.x + (ndc_x + 1.0) * 0.5 * viewport.width;
    let y = viewport.y + (1.0 - ndc_y) * 0.5 * viewport.height;
    if x.is_finite() && y.is_finite() {
        Some((x, y))
    } else {
        None
    }
}

pub(super) fn facing_ok(a: (f32, f32), b: (f32, f32), c: (f32, f32), pipe: &Pipe) -> bool {
    let area = edge(a, b, c.0, c.1);
    if !area.is_finite() || area == 0.0 {
        return false;
    }
    let positive = area > 0.0;
    let front = if pipe.front_ccw { positive } else { !positive };
    match pipe.cull {
        1 => front,
        2 => !front,
        _ => true,
    }
}

pub(super) fn fill_triangle(
    paint: &mut Paint<'_, '_, '_, '_, '_, '_, '_>,
    a: Vert,
    b: Vert,
    c: Vert,
) -> Result<(), ExecError> {
    let width = paint.color.width;
    let height = paint.color.height;
    for y in 0..height {
        for x in 0..width {
            if let Some(rect) = paint.scissor
                && ((x as i32) < rect.left
                    || (y as i32) < rect.top
                    || (x as i32) >= rect.right
                    || (y as i32) >= rect.bottom)
            {
                continue;
            }
            if !fixed_scissor_allows(paint.pipe, x, y, width, height) {
                continue;
            }
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            if !covered(a.xy, b.xy, c.xy, px, py) {
                continue;
            }
            let uv = bary_uv(a, b, c, px, py);
            if let Some(view) = paint.shader {
                if view.ps.is_empty() {
                    shade(paint, x, y, uv);
                    continue;
                }
                match eval_ps(view, a, b, c, px, py)? {
                    None => continue,
                    Some((rgba, extra)) => {
                        shade_rgba(paint, x, y, rgba);
                        store_mrt(
                            paint.mrt,
                            paint.color.width,
                            paint.color.height,
                            x,
                            y,
                            extra,
                        );
                    }
                }
            } else {
                shade(paint, x, y, uv);
            }
        }
    }
    Ok(())
}

pub(super) fn stroke(paint: &mut Paint<'_, '_, '_, '_, '_, '_, '_>, a: (f32, f32), b: (f32, f32)) {
    if !a.0.is_finite() || !a.1.is_finite() || !b.0.is_finite() || !b.1.is_finite() {
        return;
    }
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    if !dx.is_finite() || !dy.is_finite() {
        return;
    }
    let span = dx.abs().max(dy.abs());
    let limit = paint
        .color
        .width
        .saturating_add(paint.color.height)
        .saturating_add(1);
    let steps = if span.is_finite() {
        let rounded = span.ceil();
        if rounded.is_finite() && rounded > 0.0 {
            (rounded as u32).min(limit).max(1)
        } else {
            1
        }
    } else {
        1
    };
    for i in 0..=steps {
        let t = (i as f32) / (steps as f32);
        let x = a.0 + dx * t;
        let y = a.1 + dy * t;
        if !x.is_finite() || !y.is_finite() {
            continue;
        }
        let px = x.floor();
        let py = y.floor();
        if !px.is_finite() || !py.is_finite() || px < 0.0 || py < 0.0 {
            continue;
        }
        let ix = px as u32;
        let iy = py as u32;
        if ix >= paint.color.width || iy >= paint.color.height {
            continue;
        }
        if rejected_by_scissor(paint.scissor, ix, iy)
            || !fixed_scissor_allows(paint.pipe, ix, iy, paint.color.width, paint.color.height)
        {
            continue;
        }
        shade(paint, ix, iy, None);
    }
}

pub(super) fn rejected_by_scissor(scissor: Option<crate::state::Scissor>, x: u32, y: u32) -> bool {
    let Some(rect) = scissor else {
        return false;
    };
    (x as i32) < rect.left
        || (y as i32) < rect.top
        || (x as i32) >= rect.right
        || (y as i32) >= rect.bottom
}

pub(super) fn shade(
    paint: &mut Paint<'_, '_, '_, '_, '_, '_, '_>,
    x: u32,
    y: u32,
    uv: Option<(f32, f32)>,
) {
    let src = if paint.pipe.textured {
        match (paint.texture, uv) {
            (Some(tex), Some((u, v))) => sample(tex, u, v, paint.pipe.filter, paint.pipe.address),
            _ => [0, 0, 0, 0],
        }
    } else {
        paint.rgba
    };
    shade_rgba(paint, x, y, src);
}

pub(super) fn shade_rgba(
    paint: &mut Paint<'_, '_, '_, '_, '_, '_, '_>,
    x: u32,
    y: u32,
    src: [u8; 4],
) {
    if !coverage_pass(
        paint.depth.as_deref_mut(),
        paint.color.width,
        x,
        y,
        paint.pipe,
    ) {
        return;
    }
    let bpp = paint.color.format.bytes_per_pixel() as usize;
    let pitch = paint.color.pitch_bytes as usize;
    let offset = (y as usize) * pitch + (x as usize) * bpp;
    let Some(dst) = paint.color.data.get_mut(offset..offset + bpp) else {
        return;
    };
    let current = unpack(paint.color.format, dst);
    let blended = blend_bytes(src, current, paint.pipe);
    let packed = pack(paint.color.format, blended);
    let Some(dst) = paint.color.data.get_mut(offset..offset + bpp) else {
        return;
    };
    if packed.len() >= bpp {
        dst.copy_from_slice(&packed[..bpp]);
    }
}

pub(super) fn covered(a: (f32, f32), b: (f32, f32), c: (f32, f32), px: f32, py: f32) -> bool {
    if !px.is_finite() || !py.is_finite() {
        return false;
    }
    let e0 = edge(a, b, px, py);
    let e1 = edge(b, c, px, py);
    let e2 = edge(c, a, px, py);
    if !e0.is_finite() || !e1.is_finite() || !e2.is_finite() {
        return false;
    }
    let area = edge(a, b, c.0, c.1);
    if !area.is_finite() || area == 0.0 {
        return false;
    }
    let positive = area > 0.0;
    edge_in(e0, a, b, positive) && edge_in(e1, b, c, positive) && edge_in(e2, c, a, positive)
}

pub(super) fn edge_in(value: f32, start: (f32, f32), end: (f32, f32), positive: bool) -> bool {
    let inside = if positive { value > 0.0 } else { value < 0.0 };
    inside || (value == 0.0 && top_left(start, end))
}

/// Y-down. A left edge walks downward. A top edge is horizontal and walks left.
pub(super) fn top_left(start: (f32, f32), end: (f32, f32)) -> bool {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    dy > 0.0 || (dy == 0.0 && dx < 0.0)
}

pub(super) fn edge(p: (f32, f32), q: (f32, f32), px: f32, py: f32) -> f32 {
    (q.0 - p.0) * (py - p.1) - (q.1 - p.1) * (px - p.0)
}

pub(super) fn bary_uv(a: Vert, b: Vert, c: Vert, px: f32, py: f32) -> Option<(f32, f32)> {
    let area = edge(a.xy, b.xy, c.xy.0, c.xy.1);
    if !area.is_finite() || area == 0.0 {
        return None;
    }
    let w0 = edge(b.xy, c.xy, px, py) / area;
    let w1 = edge(c.xy, a.xy, px, py) / area;
    let w2 = edge(a.xy, b.xy, px, py) / area;
    if !w0.is_finite() || !w1.is_finite() || !w2.is_finite() {
        return None;
    }
    Some((
        w0 * a.uv.0 + w1 * b.uv.0 + w2 * c.uv.0,
        w0 * a.uv.1 + w1 * b.uv.1 + w2 * c.uv.1,
    ))
}
