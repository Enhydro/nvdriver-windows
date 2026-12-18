use super::raster::{raster, ShaderView};
use super::resources::cb_views;
use super::sampling::{read_i32, read_u32};
use super::shader::link_shaders;
use super::state::{CbBind, IbBind, Pipe, SampSlot, StageBind};
use super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_instanced<'a>(
    tracker: &PipelineTracker,
    color: &mut Surface<'a>,
    depth: Option<&mut [u8]>,
    texture: Option<&Surface<'a>>,
    scratch: &[f32],
    pipe: &mut Pipe,
    vert_count: u16,
    stride: u16,
    rgba: [u8; 4],
    payload: &[u8],
    vs_bind: &StageBind,
    ps_bind: &StageBind,
    cb_bind: &[CbBind; 4],
    srv_on: &[bool; 4],
    samp: &[SampSlot; 4],
    shaders: Option<&mut ShaderMem<'a>>,
) -> Result<(), ExecError> {
    if payload.len() != 16 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let vertices = read_u32(payload, 0);
    let instances = read_u32(payload, 4);
    let start_vertex = read_u32(payload, 8);
    let start_instance = read_u32(payload, 12);
    if instances == 0 || instances > 64 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let mut draw = [0u8; 8];
    draw[..4].copy_from_slice(&vertices.to_le_bytes());
    draw[4..].copy_from_slice(&start_vertex.to_le_bytes());
    let mut depth = depth;
    let mut shaders = shaders;
    let result = (|| {
        for index in 0..instances {
            pipe.instance_id = start_instance.checked_add(index).ok_or(ExecError::Shader)?;
            dispatch_draw(
                tracker,
                color,
                depth.as_deref_mut(),
                texture,
                scratch,
                &[],
                pipe,
                vert_count,
                stride,
                rgba,
                &draw,
                false,
                vs_bind,
                ps_bind,
                cb_bind,
                srv_on,
                samp,
                shaders.as_deref_mut(),
            )?;
        }
        Ok(())
    })();
    pipe.instance_id = 0;
    result
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_indexed_instanced<'a>(
    tracker: &PipelineTracker,
    color: &mut Surface<'a>,
    depth: Option<&mut [u8]>,
    texture: Option<&Surface<'a>>,
    scratch: &[f32],
    pipe: &mut Pipe,
    vert_count: u16,
    stride: u16,
    rgba: [u8; 4],
    payload: &[u8],
    ib: &IbBind,
    vs_bind: &StageBind,
    ps_bind: &StageBind,
    cb_bind: &[CbBind; 4],
    srv_on: &[bool; 4],
    samp: &[SampSlot; 4],
    shaders: Option<&mut ShaderMem<'a>>,
) -> Result<(), ExecError> {
    if payload.len() != 24 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let instances = read_u32(payload, 4);
    let topo = payload[20];
    if instances == 0 || instances > 64 || !matches!(topo, 4 | 5) {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    let mut inner = [0u8; 16];
    inner[..4].copy_from_slice(&read_u32(payload, 0).to_le_bytes());
    inner[4..8].copy_from_slice(&read_u32(payload, 8).to_le_bytes());
    inner[8..12].copy_from_slice(&read_i32(payload, 12).to_le_bytes());
    inner[12..16].copy_from_slice(&u32::from(topo).to_le_bytes());
    let start_instance = read_u32(payload, 16);
    let mut depth = depth;
    let mut shaders = shaders;
    let result = (|| {
        for index in 0..instances {
            pipe.instance_id = start_instance.checked_add(index).ok_or(ExecError::Shader)?;
            draw_indexed_topo(
                tracker,
                color,
                depth.as_deref_mut(),
                texture,
                scratch,
                pipe,
                vert_count,
                stride,
                rgba,
                &inner,
                ib,
                vs_bind,
                ps_bind,
                cb_bind,
                srv_on,
                samp,
                shaders.as_deref_mut(),
            )?;
        }
        Ok(())
    })();
    pipe.instance_id = 0;
    result
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_indexed_topo<'a>(
    tracker: &PipelineTracker,
    color: &mut Surface<'a>,
    depth: Option<&mut [u8]>,
    texture: Option<&Surface<'a>>,
    scratch: &[f32],
    pipe: &Pipe,
    vert_count: u16,
    stride: u16,
    rgba: [u8; 4],
    payload: &[u8],
    ib: &IbBind,
    vs_bind: &StageBind,
    ps_bind: &StageBind,
    cb_bind: &[CbBind; 4],
    srv_on: &[bool; 4],
    samp: &[SampSlot; 4],
    shaders: Option<&mut ShaderMem<'a>>,
) -> Result<(), ExecError> {
    if payload.len() != 16 {
        return Err(ExecError::Stream(StreamError::Corrupt));
    }
    if !ib.on {
        return Err(ExecError::Shader);
    }
    let Some(mem) = shaders else {
        return Err(ExecError::Shader);
    };
    let count = read_u32(payload, 0);
    let start = read_u32(payload, 4);
    let base = read_i32(payload, 8);
    let topo = read_u32(payload, 12);
    if !matches!(topo, 4 | 5) || count > 64 {
        return Err(ExecError::Shader);
    }
    let width = if ib.format == 57 { 2usize } else { 4 };
    let index_bytes = blob_range(mem.blob, ib.off, ib.len)?;
    let mut tris = [0u32; 192];
    let mut written = 0usize;
    let mut prim = 0u32;
    while prim + 2 < count {
        let mut slots = [0u32; 3];
        for lane in 0..3 {
            let which = if topo == 5 && prim % 2 == 1 && lane < 2 {
                prim + 1 - lane
            } else {
                prim + lane
            };
            let raw = read_ib(index_bytes, width, start, which)?;
            slots[lane as usize] = vertex_slot(raw, base, vert_count)?;
        }
        let degenerate = slots[0] == slots[1] || slots[1] == slots[2] || slots[2] == slots[0];
        if !degenerate {
            if written + 3 > tris.len() {
                return Err(ExecError::Shader);
            }
            tris[written] = slots[0];
            tris[written + 1] = slots[1];
            tris[written + 2] = slots[2];
            written += 3;
        }
        prim += if topo == 5 { 1 } else { 3 };
    }
    let mut draw = [0u8; 12];
    draw[..4].copy_from_slice(&(written as u32).to_le_bytes());
    dispatch_draw(
        tracker,
        color,
        depth,
        texture,
        scratch,
        &tris[..written],
        pipe,
        vert_count,
        stride,
        rgba,
        &draw,
        true,
        vs_bind,
        ps_bind,
        cb_bind,
        srv_on,
        samp,
        Some(mem),
    )
}

pub(super) fn read_ib(
    bytes: &[u8],
    width: usize,
    start: u32,
    which: u32,
) -> Result<u32, ExecError> {
    let index = (start as u64)
        .checked_add(which as u64)
        .ok_or(ExecError::Shader)?;
    let at = index.checked_mul(width as u64).ok_or(ExecError::Shader)?;
    let end = at.checked_add(width as u64).ok_or(ExecError::Shader)?;
    if end > bytes.len() as u64 {
        return Err(ExecError::Shader);
    }
    let at = at as usize;
    if width == 2 {
        let raw = bytes.get(at..at + 2).ok_or(ExecError::Shader)?;
        Ok(u32::from(u16::from_le_bytes([raw[0], raw[1]])))
    } else {
        Ok(read_u32(bytes, at))
    }
}

pub(super) fn vertex_slot(index: u32, base: i32, vert_count: u16) -> Result<u32, ExecError> {
    let sum = (index as i64)
        .checked_add(i64::from(base))
        .ok_or(ExecError::Shader)?;
    if sum < 0 || sum >= i64::from(vert_count) {
        return Err(ExecError::Shader);
    }
    Ok(sum as u32)
}

pub(super) fn blob_range(blob: &[u8], off: u32, len: u32) -> Result<&[u8], ExecError> {
    let start = off as usize;
    let end = start.checked_add(len as usize).ok_or(ExecError::Shader)?;
    blob.get(start..end).ok_or(ExecError::Shader)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn dispatch_draw<'a>(
    tracker: &PipelineTracker,
    color: &mut Surface<'a>,
    depth: Option<&mut [u8]>,
    texture: Option<&Surface<'a>>,
    scratch: &[f32],
    indices: &[u32],
    pipe: &Pipe,
    vert_count: u16,
    stride: u16,
    rgba: [u8; 4],
    payload: &[u8],
    indexed: bool,
    vs_bind: &StageBind,
    ps_bind: &StageBind,
    cb_bind: &[CbBind; 4],
    srv_on: &[bool; 4],
    samp: &[SampSlot; 4],
    shaders: Option<&mut ShaderMem<'a>>,
) -> Result<(), ExecError> {
    if vs_bind.on || ps_bind.on || cb_bind.iter().any(|slot| slot.on) {
        let Some(mem) = shaders else {
            return Err(ExecError::Shader);
        };
        let cb = cb_views(mem.blob, cb_bind)?;
        let ps_n = link_shaders(
            mem,
            vs_bind,
            ps_bind,
            scratch,
            vert_count,
            stride,
            cb,
            pipe.instance_id,
        )?;
        let mut textures = mem.tex;
        let mut tex_on = *srv_on;
        if !tex_on[0] {
            textures[0] = texture;
            tex_on[0] = texture.is_some();
        }
        let mut filters = [pipe.filter; 4];
        let mut addresses = [pipe.address; 4];
        let mut samp_on = [false; 4];
        for (index, slot) in samp.iter().enumerate() {
            if slot.on {
                filters[index] = slot.filter;
                addresses[index] = slot.address;
                samp_on[index] = true;
            }
        }
        if !samp_on[0] {
            samp_on[0] = true;
        }
        let view = ShaderView {
            ps: &mem.code[..ps_n],
            vs_out: mem.vs_out,
            icb: &[],
            cb,
            textures,
            filters,
            addresses,
            tex_on,
            samp_on,
            mip_bias: [samp[0].bias, samp[1].bias, samp[2].bias, samp[3].bias],
            aniso: [samp[0].aniso, samp[1].aniso, samp[2].aniso, samp[3].aniso],
            border: [
                samp[0].border,
                samp[1].border,
                samp[2].border,
                samp[3].border,
            ],
            srgb: [samp[0].srgb, samp[1].srgb, samp[2].srgb, samp[3].srgb],
            mips: [samp[0].mips, samp[1].mips, samp[2].mips, samp[3].mips],
            budget: ps_bind.budget.max(1),
        };
        return raster(
            tracker,
            color,
            depth,
            texture,
            scratch,
            indices,
            pipe,
            vert_count,
            stride,
            rgba,
            payload,
            indexed,
            Some(&view),
            mem.mrt,
        );
    }
    raster(
        tracker,
        color,
        depth,
        texture,
        scratch,
        indices,
        pipe,
        vert_count,
        stride,
        rgba,
        payload,
        indexed,
        None,
        &mut [],
    )
}
