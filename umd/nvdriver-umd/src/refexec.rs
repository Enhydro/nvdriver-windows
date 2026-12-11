//! Software reference executor for NVCS streams.
//!
//! Host only. The framebuffer, depth bytes, texture, vertex scratch, and index
//! scratch are caller-owned. This does not submit to a GPU. Coverage is a
//! fixed-function rasterizer: depth test, blend, point/bilinear sampling, and
//! indexed draws. **NOT-GPU-VERIFIED.**

use crate::cmdstream::{
    for_each, replay, StreamError, REC_BIND_SRV, REC_BLEND_STATE, REC_CLEAR_DSV, REC_CLEAR_RTV,
    REC_COPY_SUBRESOURCE, REC_CULL_STATE, REC_DEPTH_STATE, REC_DRAW, REC_DRAW_INDEXED,
    REC_FF_VERTICES, REC_INDEX_DATA, REC_PRIM_DEPTH, REC_UPDATE_SUBRESOURCE, REC_UV_VERTICES,
};
use crate::state::PipelineTracker;
use crate::surface::{clear, copy_rect_same, Format, Rect, Surface, SurfaceDesc, SurfaceError};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecError {
    Stream(StreamError),
    Surface(SurfaceError),
    ArenaTooSmall,
    UnsupportedFormat,
}

pub fn checksum(bytes: &[u8]) -> u32 {
    let mut hash = 0x811c_9dc5u32;
    for byte in bytes {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// Execute `bytes` into `color`. `scratch` holds the fixed-function vertex
/// block (2 floats per vertex, or 4 when a UV block is loaded). `depth`, when
/// present, receives `ClearDSV`. A depth-state record selects D16, D24S8, or
/// D32F; without one, clear still writes one byte per pixel.
pub fn execute(
    bytes: &[u8],
    color: &mut Surface<'_>,
    depth: Option<&mut [u8]>,
    scratch: &mut [f32],
) -> Result<u32, ExecError> {
    let mut indices = [0u32; 12];
    execute_scene(bytes, color, depth, None, scratch, &mut indices)
}

/// Same as [`execute`], plus a caller-owned texture and index scratch.
/// Instancing is one instance. **NOT-GPU-VERIFIED.**
pub fn execute_scene<'a>(
    bytes: &[u8],
    color: &mut Surface<'a>,
    mut depth: Option<&mut [u8]>,
    texture: Option<&Surface<'a>>,
    scratch: &mut [f32],
    indices: &mut [u32],
) -> Result<u32, ExecError> {
    let mut tracker = PipelineTracker::new();
    replay(bytes, &mut tracker).map_err(ExecError::Stream)?;
    let mut vert_count = 0u16;
    let mut stride = 2u16;
    let mut rgba = [0u8, 0, 0, 255];
    let mut pipe = Pipe::default();
    let mut index_count = 0u16;
    let mut failed: Option<ExecError> = None;
    let walked = for_each(bytes, crate::cmdstream::VERSION_V2, |kind, payload| {
        let result = match kind {
            REC_CLEAR_RTV | REC_UPDATE_SUBRESOURCE => clear_rtv(color, payload),
            REC_CLEAR_DSV => clear_dsv(
                color.width,
                color.height,
                depth.as_deref_mut(),
                payload,
                pipe.depth_fmt,
            ),
            REC_COPY_SUBRESOURCE => copy_sub(color, payload),
            REC_FF_VERTICES => load_vertices(payload, scratch, &mut rgba, 2).map(|count| {
                vert_count = count;
                stride = 2;
            }),
            REC_UV_VERTICES => load_vertices(payload, scratch, &mut rgba, 4).map(|count| {
                vert_count = count;
                stride = 4;
            }),
            REC_DEPTH_STATE => pipe.set_depth(payload),
            REC_BLEND_STATE => pipe.set_blend(payload),
            REC_BIND_SRV => pipe.set_texture(payload),
            REC_CULL_STATE => pipe.set_cull(payload),
            REC_PRIM_DEPTH => pipe.set_depth_value(payload),
            REC_INDEX_DATA => load_indices(payload, indices).map(|count| index_count = count),
            REC_DRAW => raster(
                &tracker,
                color,
                depth.as_deref_mut(),
                texture,
                scratch,
                &[],
                &pipe,
                vert_count,
                stride,
                rgba,
                payload,
                false,
            ),
            REC_DRAW_INDEXED => raster(
                &tracker,
                color,
                depth.as_deref_mut(),
                texture,
                scratch,
                &indices[..index_count as usize],
                &pipe,
                vert_count,
                stride,
                rgba,
                payload,
                true,
            ),
            _ => Ok(()),
        };
        if let Err(err) = result {
            failed = Some(err);
            Err(StreamError::Corrupt)
        } else {
            Ok(())
        }
    });
    if let Some(err) = failed {
        return Err(err);
    }
    walked.map_err(ExecError::Stream)?;
    Ok(checksum(color.data))
}

struct Pipe {
    depth_on: bool,
    depth_write: bool,
    depth_func: u8,
    depth_fmt: u8,
    blend_on: bool,
    src_factor: u8,
    dst_factor: u8,
    blend_op: u8,
    write_mask: u8,
    filter: u8,
    address: u8,
    textured: bool,
    cull: u8,
    front_ccw: bool,
    prim_z: f32,
}

impl Default for Pipe {
    fn default() -> Self {
        Self {
            depth_on: false,
            depth_write: true,
            depth_func: 8,
            depth_fmt: 0,
            blend_on: false,
            src_factor: 2,
            dst_factor: 1,
            blend_op: 1,
            write_mask: 0x0f,
            filter: 0,
            address: 1,
            textured: false,
            cull: 0,
            front_ccw: true,
            prim_z: 0.0,
        }
    }
}

impl Pipe {
    fn set_depth(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 4 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        let func = payload[2];
        let fmt = payload[3];
        if payload[1] > 1 || !(1..=8).contains(&func) || !(1..=3).contains(&fmt) {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.depth_on = payload[0] != 0;
        self.depth_write = payload[1] != 0;
        self.depth_func = func;
        self.depth_fmt = fmt;
        Ok(())
    }

    fn set_blend(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 8 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        if !(1..=10).contains(&payload[1])
            || !(1..=10).contains(&payload[2])
            || !(1..=5).contains(&payload[3])
            || payload[4] > 0x0f
        {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.blend_on = payload[0] != 0;
        self.src_factor = payload[1];
        self.dst_factor = payload[2];
        self.blend_op = payload[3];
        self.write_mask = payload[4];
        Ok(())
    }

    fn set_texture(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 8 || payload[0] > 1 || payload[1] > 2 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.filter = payload[0];
        self.address = payload[1];
        self.textured = true;
        Ok(())
    }

    fn set_cull(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 4 || payload[0] > 2 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.cull = payload[0];
        self.front_ccw = payload[1] != 0;
        Ok(())
    }

    fn set_depth_value(&mut self, payload: &[u8]) -> Result<(), ExecError> {
        if payload.len() != 8 {
            return Err(ExecError::Stream(StreamError::Corrupt));
        }
        self.prim_z = read_f32(payload, 0);
        Ok(())
    }
}

fn clear_rtv(color: &mut Surface<'_>, payload: &[u8]) -> Result<(), ExecError> {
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

fn clear_dsv(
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

fn copy_sub(color: &mut Surface<'_>, payload: &[u8]) -> Result<(), ExecError> {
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

fn load_vertices(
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

fn load_indices(payload: &[u8], dst: &mut [u32]) -> Result<u16, ExecError> {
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

struct Paint<'color, 'data, 'depth, 'tex, 'pipe> {
    color: &'color mut Surface<'data>,
    depth: Option<&'depth mut [u8]>,
    texture: Option<&'tex Surface<'tex>>,
    pipe: &'pipe Pipe,
    scissor: Option<crate::state::Scissor>,
    rgba: [u8; 4],
}

#[allow(clippy::too_many_arguments)]
fn raster(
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
        if start as u16 > vert_count || count > u32::from(vert_count) - u32::from(start as u16) {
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
    };
    let topo = tracker.topology();
    match topo {
        2 => {
            let mut i = 0u32;
            while i + 1 < count {
                if let (Some(a), Some(b)) = (
                    placed(
                        scratch, indices, vert_count, stride, start, base, i, indexed, &viewport,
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
                        &viewport,
                    );
                }
            }
        }
        _ => {
            let mut i = 0u32;
            while i + 2 < count {
                emit_tri(
                    &mut paint, scratch, indices, vert_count, stride, start, base, i, indexed,
                    &viewport,
                );
                i += 3;
            }
        }
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Vert {
    xy: (f32, f32),
    uv: (f32, f32),
}

#[allow(clippy::too_many_arguments)]
fn placed(
    scratch: &[f32],
    indices: &[u32],
    vert_count: u16,
    stride: u16,
    start: u32,
    base: i32,
    slot: u32,
    indexed: bool,
    viewport: &crate::state::Viewport,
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
    let xy = screen(x, y, viewport)?;
    Some(Vert { xy, uv: (u, v) })
}

#[allow(clippy::too_many_arguments)]
fn emit_tri(
    paint: &mut Paint<'_, '_, '_, '_, '_>,
    scratch: &[f32],
    indices: &[u32],
    vert_count: u16,
    stride: u16,
    start: u32,
    base: i32,
    slot: u32,
    indexed: bool,
    viewport: &crate::state::Viewport,
) {
    let Some(a) = placed(
        scratch, indices, vert_count, stride, start, base, slot, indexed, viewport,
    ) else {
        return;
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
    ) else {
        return;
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
    ) else {
        return;
    };
    if !facing_ok(a.xy, b.xy, c.xy, paint.pipe) {
        return;
    }
    fill_triangle(paint, a, b, c);
}

fn screen(ndc_x: f32, ndc_y: f32, viewport: &crate::state::Viewport) -> Option<(f32, f32)> {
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

fn facing_ok(a: (f32, f32), b: (f32, f32), c: (f32, f32), pipe: &Pipe) -> bool {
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

fn fill_triangle(paint: &mut Paint<'_, '_, '_, '_, '_>, a: Vert, b: Vert, c: Vert) {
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
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            if !covered(a.xy, b.xy, c.xy, px, py) {
                continue;
            }
            let uv = bary_uv(a, b, c, px, py);
            shade(paint, x, y, uv);
        }
    }
}

fn stroke(paint: &mut Paint<'_, '_, '_, '_, '_>, a: (f32, f32), b: (f32, f32)) {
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
        if rejected_by_scissor(paint.scissor, ix, iy) {
            continue;
        }
        shade(paint, ix, iy, None);
    }
}

fn rejected_by_scissor(scissor: Option<crate::state::Scissor>, x: u32, y: u32) -> bool {
    let Some(rect) = scissor else {
        return false;
    };
    (x as i32) < rect.left
        || (y as i32) < rect.top
        || (x as i32) >= rect.right
        || (y as i32) >= rect.bottom
}

fn shade(paint: &mut Paint<'_, '_, '_, '_, '_>, x: u32, y: u32, uv: Option<(f32, f32)>) {
    if !depth_pass(
        paint.depth.as_deref_mut(),
        paint.color.width,
        x,
        y,
        paint.pipe,
    ) {
        return;
    }
    let src = if paint.pipe.textured {
        match (paint.texture, uv) {
            (Some(tex), Some((u, v))) => sample(tex, u, v, paint.pipe.filter, paint.pipe.address),
            _ => [0, 0, 0, 0],
        }
    } else {
        paint.rgba
    };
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

fn covered(a: (f32, f32), b: (f32, f32), c: (f32, f32), px: f32, py: f32) -> bool {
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

fn edge_in(value: f32, start: (f32, f32), end: (f32, f32), positive: bool) -> bool {
    let inside = if positive { value > 0.0 } else { value < 0.0 };
    inside || (value == 0.0 && top_left(start, end))
}

/// Y-down. A left edge walks downward. A top edge is horizontal and walks left.
fn top_left(start: (f32, f32), end: (f32, f32)) -> bool {
    let dx = end.0 - start.0;
    let dy = end.1 - start.1;
    dy > 0.0 || (dy == 0.0 && dx < 0.0)
}

fn edge(p: (f32, f32), q: (f32, f32), px: f32, py: f32) -> f32 {
    (q.0 - p.0) * (py - p.1) - (q.1 - p.1) * (px - p.0)
}

fn bary_uv(a: Vert, b: Vert, c: Vert, px: f32, py: f32) -> Option<(f32, f32)> {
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

fn depth_bpp(format: u8) -> usize {
    match format {
        1 => 2,
        2 | 3 => 4,
        _ => 1,
    }
}

fn encode_depth(format: u8, slot: &mut [u8], z: f32) {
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

fn decode_depth(format: u8, slot: &[u8]) -> f32 {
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

fn depth_pass(depth: Option<&mut [u8]>, width: u32, x: u32, y: u32, pipe: &Pipe) -> bool {
    if !pipe.depth_on {
        return true;
    }
    if !pipe.prim_z.is_finite() {
        return false;
    }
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
    let pass = cmp_depth(pipe.depth_func, pipe.prim_z, old);
    if pass && pipe.depth_write {
        encode_depth(pipe.depth_fmt, slot, pipe.prim_z);
    }
    pass
}

fn cmp_depth(func: u8, new: f32, old: f32) -> bool {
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

fn blend_bytes(src: [u8; 4], dst: [u8; 4], pipe: &Pipe) -> [u8; 4] {
    let mixed = if pipe.blend_on {
        let s = to_unit(src);
        let d = to_unit(dst);
        let mut out = [0u8; 4];
        for ch in 0..4 {
            let fs = factor(pipe.src_factor, ch, s, d);
            let fd = factor(pipe.dst_factor, ch, s, d);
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

fn to_unit(px: [u8; 4]) -> [f32; 4] {
    [
        f32::from(px[0]) / 255.0,
        f32::from(px[1]) / 255.0,
        f32::from(px[2]) / 255.0,
        f32::from(px[3]) / 255.0,
    ]
}

fn to_byte(v: f32) -> u8 {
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

fn factor(kind: u8, ch: usize, src: [f32; 4], dst: [f32; 4]) -> f32 {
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
        _ => 1.0,
    }
}

fn apply_mask(src: [u8; 4], dst: [u8; 4], mask: u8) -> [u8; 4] {
    let mut out = dst;
    for ch in 0..4 {
        if mask & (1 << ch) != 0 {
            out[ch] = src[ch];
        }
    }
    out
}

fn sample(tex: &Surface<'_>, u: f32, v: f32, filter: u8, address: u8) -> [u8; 4] {
    if tex.width == 0 || tex.height == 0 || !u.is_finite() || !v.is_finite() {
        return [0, 0, 0, 0];
    }
    if filter == 0 {
        return fetch(
            tex,
            map_texel(u, tex.width, address),
            map_texel(v, tex.height, address),
        );
    }
    let x = map_cont(u, tex.width, address) - 0.5;
    let y = map_cont(v, tex.height, address) - 0.5;
    if !x.is_finite() || !y.is_finite() {
        return [0, 0, 0, 0];
    }
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = (x - x0).clamp(0.0, 1.0);
    let fy = (y - y0).clamp(0.0, 1.0);
    let c00 = to_unit(fetch_mode(tex, x0 as i32, y0 as i32, address));
    let c10 = to_unit(fetch_mode(
        tex,
        (x0 as i32).saturating_add(1),
        y0 as i32,
        address,
    ));
    let c01 = to_unit(fetch_mode(
        tex,
        x0 as i32,
        (y0 as i32).saturating_add(1),
        address,
    ));
    let c11 = to_unit(fetch_mode(
        tex,
        (x0 as i32).saturating_add(1),
        (y0 as i32).saturating_add(1),
        address,
    ));
    let mut out = [0u8; 4];
    for ch in 0..4 {
        let top = c00[ch] * (1.0 - fx) + c10[ch] * fx;
        let bot = c01[ch] * (1.0 - fx) + c11[ch] * fx;
        out[ch] = to_byte(top * (1.0 - fy) + bot * fy);
    }
    out
}

fn map_texel(t: f32, size: u32, mode: u8) -> u32 {
    if size == 0 || !t.is_finite() {
        return 0;
    }
    let coord = map_cont(t, size, mode);
    let mut i = coord.floor() as i32;
    if !coord.is_finite() {
        return 0;
    }
    if coord >= size as f32 {
        i = size as i32 - 1;
    }
    index_mode(i, size, mode)
}

fn map_cont(t: f32, size: u32, mode: u8) -> f32 {
    let s = size as f32;
    match mode {
        0 => wrap01(t) * s,
        2 => mirror01(t) * s,
        _ => t.clamp(0.0, 1.0) * s,
    }
}

fn wrap01(t: f32) -> f32 {
    let x = t.rem_euclid(1.0);
    if x.is_finite() && (0.0..1.0).contains(&x) {
        x
    } else {
        0.0
    }
}

fn mirror01(t: f32) -> f32 {
    let m = t.rem_euclid(2.0);
    if !m.is_finite() {
        return 0.0;
    }
    let x = if m <= 1.0 { m } else { 2.0 - m };
    if x >= 1.0 {
        0.0
    } else {
        x
    }
}

fn fetch(tex: &Surface<'_>, x: u32, y: u32) -> [u8; 4] {
    let bpp = tex.format.bytes_per_pixel() as usize;
    let at = (y as usize) * (tex.pitch_bytes as usize) + (x as usize) * bpp;
    let mut raw = [0u8; 4];
    if let Some(src) = tex.data.get(at..at + bpp) {
        let n = bpp.min(4);
        raw[..n].copy_from_slice(&src[..n]);
    }
    unpack(tex.format, &raw)
}

fn fetch_mode(tex: &Surface<'_>, x: i32, y: i32, mode: u8) -> [u8; 4] {
    fetch(
        tex,
        index_mode(x, tex.width, mode),
        index_mode(y, tex.height, mode),
    )
}

fn index_mode(i: i32, size: u32, mode: u8) -> u32 {
    if size == 0 || size > i32::MAX as u32 {
        return 0;
    }
    let n = size as i32;
    match mode {
        0 => {
            let mut m = i % n;
            if m < 0 {
                m += n;
            }
            m as u32
        }
        2 => {
            let period = n.saturating_mul(2).max(1);
            let mut m = i % period;
            if m < 0 {
                m += period;
            }
            if m >= n {
                (period - 1 - m) as u32
            } else {
                m as u32
            }
        }
        _ => i.clamp(0, n - 1) as u32,
    }
}

fn unpack(format: Format, px: &[u8]) -> [u8; 4] {
    let b0 = px.first().copied().unwrap_or(0);
    let b1 = px.get(1).copied().unwrap_or(0);
    let b2 = px.get(2).copied().unwrap_or(0);
    let b3 = px.get(3).copied().unwrap_or(255);
    match format {
        Format::B8G8R8A8 => [b2, b1, b0, b3],
        _ => [b0, b1, b2, b3],
    }
}

fn pack(format: Format, rgba: [u8; 4]) -> [u8; 4] {
    match format {
        Format::B8G8R8A8 => [rgba[2], rgba[1], rgba[0], rgba[3]],
        _ => rgba,
    }
}

fn format_code(format: Format) -> u32 {
    match format {
        Format::B8G8R8A8 => 0,
        Format::R8G8B8A8 => 1,
        _ => 0xff,
    }
}

fn read_u32(bytes: &[u8], at: usize) -> u32 {
    let mut raw = [0u8; 4];
    if let Some(src) = bytes.get(at..at + 4) {
        raw.copy_from_slice(src);
    }
    u32::from_le_bytes(raw)
}

fn read_i32(bytes: &[u8], at: usize) -> i32 {
    read_u32(bytes, at) as i32
}

fn read_f32(bytes: &[u8], at: usize) -> f32 {
    f32::from_le_bytes(read_u32(bytes, at).to_le_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmdstream::{replay_limited, CmdStream, StreamError, VERSION_V2};
    use crate::surface::bind;

    fn fullscreen_pair() -> [f32; 12] {
        [
            -1.0, 1.0, 1.0, 1.0, -1.0, -1.0, 1.0, 1.0, 1.0, -1.0, -1.0, -1.0,
        ]
    }

    fn push_clear(stream: &mut CmdStream<512>, format: u32, rgba: [u8; 4], w: u32, h: u32) {
        let mut payload = [0u8; 24];
        payload[0..4].copy_from_slice(&format.to_le_bytes());
        payload[12..16].copy_from_slice(&w.to_le_bytes());
        payload[16..20].copy_from_slice(&h.to_le_bytes());
        payload[20..24].copy_from_slice(&rgba);
        stream.push(REC_CLEAR_RTV, &payload).unwrap();
    }

    fn push_viewport(stream: &mut CmdStream<512>, x: f32, y: f32, w: f32, h: f32) {
        let mut payload = [0u8; 26];
        payload[0..2].copy_from_slice(&1u16.to_le_bytes());
        payload[2..6].copy_from_slice(&x.to_le_bytes());
        payload[6..10].copy_from_slice(&y.to_le_bytes());
        payload[10..14].copy_from_slice(&w.to_le_bytes());
        payload[14..18].copy_from_slice(&h.to_le_bytes());
        payload[22..26].copy_from_slice(&1f32.to_le_bytes());
        stream
            .push(crate::cmdstream::REC_VIEWPORTS, &payload)
            .unwrap();
    }

    fn push_tris(stream: &mut CmdStream<512>, rgba: [u8; 4]) {
        let xy = fullscreen_pair();
        let mut payload = [0u8; 6 + 48];
        payload[0..4].copy_from_slice(&rgba);
        payload[4..6].copy_from_slice(&6u16.to_le_bytes());
        for (index, value) in xy.iter().enumerate() {
            let at = 6 + index * 4;
            payload[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        stream.push(REC_FF_VERTICES, &payload).unwrap();
        let mut draw = [0u8; 8];
        draw[0..4].copy_from_slice(&6u32.to_le_bytes());
        stream.push(crate::cmdstream::REC_DRAW, &draw).unwrap();
    }

    fn pixel(data: &[u8], x: usize, y: usize, pitch: usize) -> [u8; 4] {
        let at = y * pitch + x * 4;
        [data[at], data[at + 1], data[at + 2], data[at + 3]]
    }

    #[test]
    fn clear_and_triangle_pair_match_probe_pixels() {
        for (format, code, cleared, drawn) in [
            (Format::B8G8R8A8, 0, [0, 0, 255, 255], [0, 0, 255, 255]),
            (Format::R8G8B8A8, 1, [255, 0, 0, 255], [255, 0, 0, 255]),
        ] {
            let mut raw = [0u8; 16];
            let mut surface = bind(2, 2, 8, format, &mut raw).unwrap();
            let mut stream = CmdStream::<512>::new();
            push_clear(&mut stream, code, [255, 0, 0, 255], 2, 2);
            let mut scratch = [0f32; 12];
            let sum = execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
            assert_eq!(pixel(surface.data, 0, 0, 8), cleared);
            assert_eq!(pixel(surface.data, 1, 1, 8), cleared);
            assert_eq!(sum, checksum(surface.data));

            let mut raw = [0u8; 16];
            let mut surface = bind(2, 2, 8, format, &mut raw).unwrap();
            let mut stream = CmdStream::<512>::new();
            push_clear(&mut stream, code, [0, 0, 255, 255], 2, 2);
            push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
            push_tris(&mut stream, [255, 0, 0, 255]);
            execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
            assert_eq!(pixel(surface.data, 0, 0, 8), drawn);
            assert_eq!(pixel(surface.data, 1, 1, 8), drawn);
        }
    }

    #[test]
    fn scissor_and_viewport_leave_the_other_column_clear() {
        let mut scratch = [0f32; 12];
        let mut raw = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut raw).unwrap();
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        let mut scissors = [0u8; 18];
        scissors[0..2].copy_from_slice(&1u16.to_le_bytes());
        scissors[2..6].copy_from_slice(&1i32.to_le_bytes());
        scissors[10..14].copy_from_slice(&2i32.to_le_bytes());
        scissors[14..18].copy_from_slice(&2i32.to_le_bytes());
        stream
            .push(crate::cmdstream::REC_SCISSORS, &scissors)
            .unwrap();
        push_tris(&mut stream, [255, 0, 0, 255]);
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [0, 0, 255, 255]);
        assert_eq!(pixel(surface.data, 1, 0, 8), [255, 0, 0, 255]);

        let mut raw = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::B8G8R8A8, &mut raw).unwrap();
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 0, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 1.0, 0.0, 1.0, 2.0);
        push_tris(&mut stream, [255, 0, 0, 255]);
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(pixel(surface.data, 1, 1, 8), [0, 0, 255, 255]);
    }

    #[test]
    fn v1_decoder_rejects_v2_header_and_v2_types() {
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 0, [1, 2, 3, 4], 1, 1);
        assert_eq!(
            u16::from_le_bytes(stream.bytes()[4..6].try_into().unwrap()),
            VERSION_V2
        );
        assert_eq!(
            replay_limited(stream.bytes(), &mut PipelineTracker::new(), 1),
            Err(StreamError::BadVersion)
        );
        replay_limited(stream.bytes(), &mut PipelineTracker::new(), VERSION_V2).unwrap();

        let mut v1 = CmdStream::<64>::new();
        v1.push(crate::cmdstream::REC_TOPOLOGY, &4u32.to_le_bytes())
            .unwrap();
        let mut stuffed = [0u8; 64];
        let n = v1.bytes().len();
        stuffed[..n].copy_from_slice(v1.bytes());
        stuffed[n..n + 2].copy_from_slice(&REC_CLEAR_RTV.to_le_bytes());
        stuffed[n + 2..n + 4].copy_from_slice(&24u16.to_le_bytes());
        let total = (n + 4 + 24) as u32;
        stuffed[8..12].copy_from_slice(&total.to_le_bytes());
        assert_eq!(
            replay_limited(&stuffed[..total as usize], &mut PipelineTracker::new(), 1),
            Err(StreamError::Unsupported)
        );

        let mut newer = [0u8; 64];
        newer[..n].copy_from_slice(v1.bytes());
        newer[n..n + 2].copy_from_slice(&crate::cmdstream::REC_UV_VERTICES.to_le_bytes());
        newer[n + 2..n + 4].copy_from_slice(&6u16.to_le_bytes());
        let total = (n + 4 + 6) as u32;
        newer[8..12].copy_from_slice(&total.to_le_bytes());
        assert_eq!(
            replay_limited(&newer[..total as usize], &mut PipelineTracker::new(), 1),
            Err(StreamError::Unsupported)
        );
    }

    fn push_bytes(stream: &mut CmdStream<512>, kind: u16, payload: &[u8]) {
        stream.push(kind, payload).unwrap();
    }

    fn draw_list(stream: &mut CmdStream<512>, rgba: [u8; 4], xy: &[f32]) {
        let count = (xy.len() / 2) as u16;
        let mut payload = [0u8; 6 + 48];
        payload[0..4].copy_from_slice(&rgba);
        payload[4..6].copy_from_slice(&count.to_le_bytes());
        for (index, value) in xy.iter().enumerate() {
            let at = 6 + index * 4;
            payload[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        push_bytes(stream, REC_FF_VERTICES, &payload[..6 + xy.len() * 4]);
        let mut draw = [0u8; 8];
        draw[0..4].copy_from_slice(&(count as u32).to_le_bytes());
        push_bytes(stream, crate::cmdstream::REC_DRAW, &draw);
    }

    #[test]
    fn depth_test_keeps_the_nearer_pixel() {
        let cases = [(1u8, 2usize), (2, 4), (3, 4)];
        for (format, bpp) in cases {
            let mut color = [0u8; 16];
            let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
            let mut depth = [0u8; 16];
            let mut stream = CmdStream::<512>::new();
            push_bytes(
                &mut stream,
                crate::cmdstream::REC_DEPTH_STATE,
                &[1, 1, 2, format],
            );
            let mut clear = [0u8; 20];
            clear[8..12].copy_from_slice(&2u32.to_le_bytes());
            clear[12..16].copy_from_slice(&2u32.to_le_bytes());
            clear[16] = 255;
            push_bytes(&mut stream, REC_CLEAR_DSV, &clear);
            push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
            let mut z = [0u8; 8];
            z[..4].copy_from_slice(&0.25f32.to_le_bytes());
            push_bytes(&mut stream, crate::cmdstream::REC_PRIM_DEPTH, &z);
            push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
            draw_list(&mut stream, [255, 0, 0, 255], &fullscreen_pair());
            z[..4].copy_from_slice(&0.75f32.to_le_bytes());
            push_bytes(&mut stream, crate::cmdstream::REC_PRIM_DEPTH, &z);
            draw_list(&mut stream, [0, 255, 0, 255], &fullscreen_pair());
            let mut scratch = [0f32; 12];
            execute(stream.bytes(), &mut surface, Some(&mut depth), &mut scratch).unwrap();
            assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
            let stored = match format {
                1 => u32::from(u16::from_le_bytes([depth[0], depth[1]])),
                2 => u32::from_le_bytes(depth[..4].try_into().unwrap()) & 0x00ff_ffff,
                _ => u32::from_le_bytes(depth[..4].try_into().unwrap()),
            };
            let expect = if format == 1 {
                16384
            } else if format == 2 {
                4_194_304
            } else {
                0.25f32.to_bits()
            };
            assert_eq!(stored, expect, "format {format} bpp {bpp}");
        }
    }

    #[test]
    fn depth_write_mask_leaves_the_old_depth() {
        let mut color = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
        let mut depth = [0u8; 8];
        let mut stream = CmdStream::<512>::new();
        push_bytes(
            &mut stream,
            crate::cmdstream::REC_DEPTH_STATE,
            &[1, 0, 2, 1],
        );
        let mut clear = [0u8; 20];
        clear[8..12].copy_from_slice(&2u32.to_le_bytes());
        clear[12..16].copy_from_slice(&2u32.to_le_bytes());
        clear[16] = 255;
        push_bytes(&mut stream, REC_CLEAR_DSV, &clear);
        push_clear(&mut stream, 1, [0, 0, 0, 255], 2, 2);
        let mut z = [0u8; 8];
        z[..4].copy_from_slice(&0.25f32.to_le_bytes());
        push_bytes(&mut stream, crate::cmdstream::REC_PRIM_DEPTH, &z);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        draw_list(&mut stream, [255, 0, 0, 255], &fullscreen_pair());
        let mut scratch = [0f32; 12];
        execute(stream.bytes(), &mut surface, Some(&mut depth), &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(u16::from_le_bytes([depth[0], depth[1]]), 65535);
    }

    #[test]
    fn blend_factors_match_golden_pixels() {
        let samples = [
            (
                1u8,
                2u8,
                1u8,
                1u8,
                0x0fu8,
                [255, 0, 0, 255],
                [255, 0, 0, 255],
            ),
            (1, 5, 6, 1, 0x0f, [255, 0, 0, 128], [128, 0, 127, 191]),
            (1, 2, 2, 4, 0x0f, [255, 0, 0, 255], [0, 0, 0, 255]),
            (1, 2, 2, 5, 0x0f, [255, 0, 0, 255], [255, 0, 255, 255]),
            (1, 2, 2, 2, 0x0f, [255, 0, 0, 255], [255, 0, 0, 0]),
            (1, 2, 2, 3, 0x0f, [255, 0, 0, 255], [0, 0, 255, 0]),
            (0, 2, 1, 1, 0x01, [0, 255, 0, 255], [0, 0, 0, 255]),
        ];
        for (enable, src, dst, op, mask, rgba, expect) in samples {
            let mut color = [0u8; 16];
            let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
            let mut stream = CmdStream::<512>::new();
            let mut blend = [0u8; 8];
            blend[0] = enable;
            blend[1] = src;
            blend[2] = dst;
            blend[3] = op;
            blend[4] = mask;
            push_bytes(&mut stream, crate::cmdstream::REC_BLEND_STATE, &blend);
            let clear = if mask == 0x01 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            };
            push_clear(&mut stream, 1, clear, 2, 2);
            push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
            draw_list(&mut stream, rgba, &fullscreen_pair());
            let mut scratch = [0f32; 12];
            execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
            assert_eq!(pixel(surface.data, 0, 0, 8), expect);
            let pipe = Pipe {
                blend_on: enable != 0,
                src_factor: src,
                dst_factor: dst,
                blend_op: op,
                write_mask: mask,
                ..Pipe::default()
            };
            assert_eq!(blend_bytes(rgba, clear, &pipe), expect);
        }
    }

    #[test]
    fn textured_quad_point_and_bilinear_address_modes() {
        let mut texels = [0u8; 16];
        texels[0..4].copy_from_slice(&[255, 0, 0, 255]);
        texels[4..8].copy_from_slice(&[0, 255, 0, 255]);
        texels[8..12].copy_from_slice(&[0, 0, 255, 255]);
        texels[12..16].copy_from_slice(&[255, 255, 255, 255]);
        let texture = bind(2, 2, 8, Format::R8G8B8A8, &mut texels).unwrap();
        assert_eq!(sample(&texture, 0.5, 0.5, 1, 1), [128, 128, 128, 255]);
        assert_eq!(sample(&texture, 1.25, 0.25, 0, 0), [255, 0, 0, 255]);
        assert_eq!(sample(&texture, -0.25, 0.25, 0, 0), [0, 255, 0, 255]);
        assert_eq!(sample(&texture, -1.0, 2.0, 0, 1), [0, 0, 255, 255]);
        assert_eq!(sample(&texture, 1.25, 0.25, 0, 2), [0, 255, 0, 255]);

        let mut color = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
        let mut stream = CmdStream::<512>::new();
        push_bytes(
            &mut stream,
            crate::cmdstream::REC_BIND_SRV,
            &[0, 1, 0, 0, 0, 0, 0, 0],
        );
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        let xyuv: [f32; 24] = [
            -1.0, 1.0, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, -1.0, -1.0, 0.0, 1.0, 1.0, 1.0, 1.0, 0.0, 1.0,
            -1.0, 1.0, 1.0, -1.0, -1.0, 0.0, 1.0,
        ];
        let mut payload = [0u8; 6 + 96];
        payload[0..4].copy_from_slice(&[255, 255, 255, 255]);
        payload[4..6].copy_from_slice(&6u16.to_le_bytes());
        for (index, value) in xyuv.iter().enumerate() {
            let at = 6 + index * 4;
            payload[at..at + 4].copy_from_slice(&value.to_le_bytes());
        }
        push_bytes(
            &mut stream,
            crate::cmdstream::REC_UV_VERTICES,
            &payload[..6 + 96],
        );
        let mut draw = [0u8; 8];
        draw[0..4].copy_from_slice(&6u32.to_le_bytes());
        push_bytes(&mut stream, crate::cmdstream::REC_DRAW, &draw);
        let mut scratch = [0f32; 24];
        let mut indices = [0u32; 12];
        execute_scene(
            stream.bytes(),
            &mut surface,
            None,
            Some(&texture),
            &mut scratch,
            &mut indices,
        )
        .unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(pixel(surface.data, 1, 1, 8), [255, 255, 255, 255]);
    }

    #[test]
    fn indexed_list_strip_and_line_cover_the_right_pixels() {
        let tri: [f32; 6] = [-1.0, 1.0, 1.0, 1.0, -1.0, -1.0];
        for format in [57u16, 42u16] {
            let mut color = [0u8; 16];
            let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
            let mut stream = CmdStream::<512>::new();
            push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
            push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
            push_bytes(
                &mut stream,
                crate::cmdstream::REC_TOPOLOGY,
                &4u32.to_le_bytes(),
            );
            let count = (tri.len() / 2) as u16;
            let mut verts = [0u8; 6 + 24];
            verts[0..4].copy_from_slice(&[255, 0, 0, 255]);
            verts[4..6].copy_from_slice(&count.to_le_bytes());
            for (index, value) in tri.iter().enumerate() {
                let at = 6 + index * 4;
                verts[at..at + 4].copy_from_slice(&value.to_le_bytes());
            }
            push_bytes(&mut stream, REC_FF_VERTICES, &verts[..6 + tri.len() * 4]);
            let mut index = [0u8; 4 + 12];
            index[0..2].copy_from_slice(&format.to_le_bytes());
            index[2..4].copy_from_slice(&3u16.to_le_bytes());
            if format == 57 {
                for slot in 0..3u16 {
                    index[4 + slot as usize * 2..6 + slot as usize * 2]
                        .copy_from_slice(&slot.to_le_bytes());
                }
                push_bytes(&mut stream, crate::cmdstream::REC_INDEX_DATA, &index[..10]);
            } else {
                for slot in 0..3u32 {
                    index[4 + slot as usize * 4..8 + slot as usize * 4]
                        .copy_from_slice(&slot.to_le_bytes());
                }
                push_bytes(&mut stream, crate::cmdstream::REC_INDEX_DATA, &index[..16]);
            }
            let mut draw = [0u8; 12];
            draw[0..4].copy_from_slice(&3u32.to_le_bytes());
            push_bytes(&mut stream, crate::cmdstream::REC_DRAW_INDEXED, &draw);
            let mut scratch = [0f32; 12];
            execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
            assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
            assert_eq!(pixel(surface.data, 1, 1, 8), [0, 0, 255, 255]);
        }

        let mut color = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        push_bytes(
            &mut stream,
            crate::cmdstream::REC_TOPOLOGY,
            &5u32.to_le_bytes(),
        );
        draw_list(
            &mut stream,
            [255, 0, 0, 255],
            &[-1.0, 1.0, 1.0, 1.0, -1.0, -1.0, 1.0, -1.0],
        );
        let mut scratch = [0f32; 12];
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(pixel(surface.data, 1, 1, 8), [255, 0, 0, 255]);

        let mut color = [0u8; 16];
        let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
        let mut stream = CmdStream::<512>::new();
        push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
        push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
        push_bytes(
            &mut stream,
            crate::cmdstream::REC_TOPOLOGY,
            &2u32.to_le_bytes(),
        );
        draw_list(&mut stream, [255, 0, 0, 255], &[-1.0, 0.5, 1.0, 0.5]);
        execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
        assert_eq!(pixel(surface.data, 0, 0, 8), [255, 0, 0, 255]);
        assert_eq!(pixel(surface.data, 1, 0, 8), [255, 0, 0, 255]);
        assert_eq!(pixel(surface.data, 0, 1, 8), [0, 0, 255, 255]);
    }

    #[test]
    fn backface_cull_and_top_left_are_stable() {
        let front: [f32; 6] = [-1.0, 1.0, 1.0, 1.0, -1.0, -1.0];
        let back: [f32; 6] = [-1.0, 1.0, -1.0, -1.0, 1.0, 1.0];
        for (verts, drawn) in [(front.as_slice(), true), (back.as_slice(), false)] {
            let mut color = [0u8; 16];
            let mut surface = bind(2, 2, 8, Format::R8G8B8A8, &mut color).unwrap();
            let mut stream = CmdStream::<512>::new();
            push_clear(&mut stream, 1, [0, 0, 255, 255], 2, 2);
            push_viewport(&mut stream, 0.0, 0.0, 2.0, 2.0);
            push_bytes(&mut stream, crate::cmdstream::REC_CULL_STATE, &[1, 1, 0, 0]);
            draw_list(&mut stream, [255, 0, 0, 255], verts);
            let mut scratch = [0f32; 12];
            execute(stream.bytes(), &mut surface, None, &mut scratch).unwrap();
            let expect = if drawn {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            };
            assert_eq!(pixel(surface.data, 0, 0, 8), expect);
        }
        assert!(covered((0.5, 0.0), (0.5, 2.0), (2.0, 0.0), 0.5, 0.5));
        assert!(!covered((0.5, 2.0), (0.5, 0.0), (2.0, 2.0), 0.5, 0.5));
        assert!(covered((2.0, 0.5), (0.0, 0.5), (0.0, 2.0), 0.5, 0.5));
        assert!(!covered((0.0, 0.5), (2.0, 0.5), (2.0, 2.0), 0.5, 0.5));
    }

    #[test]
    fn random_triangles_stay_inside_the_framebuffer() {
        let mut raw = [0xA5u8; 80];
        {
            let mut surface = bind(4, 4, 16, Format::R8G8B8A8, &mut raw).unwrap();
            let pipe = Pipe::default();
            let mut paint = Paint {
                color: &mut surface,
                depth: None,
                texture: None,
                pipe: &pipe,
                scissor: None,
                rgba: [9, 8, 7, 255],
            };
            let mut state = 0x1234_5678u32;
            for n in 0..10_000u32 {
                let next = |state: &mut u32| {
                    *state = state.wrapping_mul(1664525).wrapping_add(1013904223);
                    if n.is_multiple_of(64) {
                        f32::INFINITY
                    } else if n % 64 == 1 {
                        f32::NAN
                    } else {
                        f32::from_bits(*state)
                    }
                };
                let a = Vert {
                    xy: (next(&mut state), next(&mut state)),
                    uv: (0.0, 0.0),
                };
                let b = Vert {
                    xy: (next(&mut state), next(&mut state)),
                    uv: (0.0, 0.0),
                };
                let c = Vert {
                    xy: (next(&mut state), next(&mut state)),
                    uv: (0.0, 0.0),
                };
                fill_triangle(&mut paint, a, b, c);
            }
        }
        assert!(raw[64..].iter().all(|byte| *byte == 0xA5));
    }
}
